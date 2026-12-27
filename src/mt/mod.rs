//! Modo de diseño "plantilla propia": genera un blog con sus plantillas originales de
//! Movable Type, interpretando sus etiquetas con los datos del sistema nuevo.
//!
//! Se genera lo mismo que generaba MT: los ficheros de salida de las plantillas índice
//! (index.html, styles-site.css, index.xml...), una página por entrada y los archivos
//! mensuales. Lo que el autor hizo a mano en su carpeta sigue sirviéndose de la copia antigua.

pub mod parse;

use crate::config::Config;
use crate::db::{self, Blog, Db};
use crate::generator;
use crate::render;
use anyhow::Result;
use chrono::{Datelike, NaiveDate, NaiveDateTime, Timelike};
use parse::{short, Attrs, Node};
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

/// Opciones de Movable Type del blog (blogs.mt_config, JSON)
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MtConfig {
    pub days_on_index: i64,
    pub entries_on_index: i64,
    pub language: String,
    /// Ruta de los archivos respecto al blog, p. ej. "archives/"
    pub archive_path: String,
    pub file_ext: String,
    /// Plantillas de ruta por tipo de archivo ("Monthly" -> "%y_%m%x")
    pub maps: HashMap<String, String>,
    pub monthly_template: Option<String>,
    pub individual_template: Option<String>,
    pub sort_posts: String,
    pub sort_comments: String,
    /// Columnas de MT4: layout-wtt, layout-twt, layout-wt, layout-tw
    pub page_layout: String,
    /// Tema de StyleCatcher (minimalist-red, cityscape-tokyo...), solo informativo
    pub theme: String,
    /// Descripción del blog tal cual en MT (puede llevar HTML, p. ej. un logo)
    pub description_html: String,
    /// Los enlaces a categorías y meses acaban en la carpeta, sin «index.html» (plantillas nuevas)
    pub enlaces_limpios: bool,
}

impl MtConfig {
    /// La de un blog que estrena plantillas propias en zonalibre: categorías en la misma dirección
    /// que con los temas (/categoria/<nombre>/), para que cambiar de diseño no rompa enlaces.
    pub fn nueva(entradas_en_portada: usize) -> Self {
        MtConfig {
            language: "es".into(),
            entries_on_index: entradas_en_portada as i64,
            maps: HashMap::from([
                ("Category".to_string(), "categoria/<MTCategoryBasename separator=\"-\">/%i".to_string()),
                ("Monthly".to_string(), "archivo/%y/%m/%i".to_string()),
            ]),
            enlaces_limpios: true,
            ..Default::default()
        }
    }
    pub fn parse(s: Option<&str>) -> Self {
        s.and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default()
    }
    fn es(&self) -> bool {
        !self.language.to_ascii_lowercase().starts_with("en")
    }
    fn ext(&self) -> String {
        // .php se publica como .html: las páginas son estáticas
        if self.file_ext.is_empty() || self.file_ext.eq_ignore_ascii_case("php") { "html".into() } else { self.file_ext.clone() }
    }
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Tpl {
    pub kind: String,
    pub name: String,
    #[sqlx(rename = "out_file")]
    pub outfile: Option<String>,
    pub text: String,
}

struct Entry {
    id: i64,
    out_id: i64,
    title: String,
    html: String,
    /// continuación (extended entry de MT, «Seguir leyendo»); vacía si no hay
    more: String,
    date: NaiveDateTime,
    author: String,
    url: String,
    path: String,
    comments_enabled: bool,
    slug: String,
}

/// Categoría del blog en el intérprete
struct MCat {
    id: i64,
    label: String,
    /// como el dirify de MT: «Kung fu» -> «kung_fu» (rutas de los archivos de categoría)
    base: String,
    /// el de su dirección con los temas de zonalibre: «kung-fu»
    slug: String,
    description: String,
    /// entradas (índices en Data::entries), de la más nueva a la más antigua
    entries: Vec<usize>,
}

struct Cmt {
    id: i64,
    author: String,
    url: String,
    html: String,
    date: NaiveDateTime,
}

pub struct Data {
    cfg: Config,
    blog: Blog,
    mt: MtConfig,
    blog_url: String,
    entries: Vec<Entry>, // de la más nueva a la más antigua
    comments: HashMap<i64, Vec<Cmt>>,
    months: Vec<(i32, u32)>, // meses con entradas, del más nuevo al más antiguo
    by_month: BTreeMap<(i32, u32), Vec<usize>>,
    by_day: BTreeMap<NaiveDate, Vec<usize>>,
    templates: Vec<Tpl>,
    modules: HashMap<String, Rc<Vec<Node>>>,
    widgetsets: HashMap<String, Vec<String>>,
    /// categorías del blog (por nombre) y las de cada entrada (índices en cats; la principal primero)
    cats: Vec<MCat>,
    entry_cats: Vec<Vec<usize>>,
    /// todos los comentarios publicados, del más nuevo al más antiguo: (entrada, índice)
    recent_comments: Vec<(usize, usize)>,
    pub unknown: RefCell<BTreeSet<String>>,
    /// Página de entrada hecha con una plantilla que no es de entrada (el blog no tiene):
    /// <MTEntries> sin lastn muestra solo esa entrada.
    solo_entrada: Cell<bool>,
    /// La página que se está generando ha mostrado la lista de comentarios (<MTComments>)
    comentarios_vistos: Cell<bool>,
    /// Se está generando HTML (no RSS/CSS/JS): los títulos llevan sus etiquetas de formato
    salida_html: Cell<bool>,
    /// La plantilla que se genera usa <MTEntryMore> / <MTEntryIfExtended> (si no, MTEntryBody se apaña)
    tpl_mas: Cell<bool>,
    tpl_ext: Cell<bool>,
    /// JavaScript propio permitido en este blog (blogs.js_propio): la marca al azar que llevan los
    /// <script> y <iframe> escritos en las plantillas, para no confundirlos con los que se colaran
    /// por una entrada o un comentario (esos se quitan siempre). None: no permitido.
    marca_js: Option<String>,
    /// los <script> escritos dentro de las páginas salen a ficheros aparte (la CSP no deja código en línea)
    js_sueltos: RefCell<BTreeMap<String, String>>,
    /// Plantillas nuevas sin JavaScript propio: tampoco formularios hacia fuera ni redirecciones
    restringido: bool,
    /// Lo que lleva gastado la página, y el blog entero (ver `gastar`)
    gasto: Cell<u64>,
    gasto_total: Cell<u64>,
    /// <MTEntries paginar="1">: página que se genera (desde 1), cuántas hay y la carpeta de la lista
    pagina: Cell<usize>,
    paginas: Cell<usize>,
    pagina_base: RefCell<String>,
}

/// Topes de una página y del blog entero: unos bucles dentro de otros (<MTEntries> en <MTEntries>...) no
/// pueden comerse la memoria ni la CPU del panel. Muy por encima de lo que gasta cualquier blog real.
const GASTO_PAGINA: u64 = 4_000_000;
const GASTO_TOTAL: u64 = 2_000_000_000;
const MAX_PAGINA: usize = 20 * 1024 * 1024;

fn marcar_js(texto: &str, marca: &Option<String>) -> String {
    use std::sync::OnceLock;
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    match marca {
        None => texto.to_string(),
        Some(m) => RE.get_or_init(|| regex::Regex::new(r"(?i)<(script|iframe)\b").unwrap()).replace_all(texto, format!("<$1 data-zl-ok=\"{m}\"").as_str()).into_owned(),
    }
}

impl Data {
    /// Plantilla -> nodos, con sus <script> marcados como del autor (si puede llevarlos)
    fn nodos(&self, texto: &str) -> Vec<Node> {
        parse::parse(&marcar_js(texto, &self.marca_js))
    }
    /// Apunta trabajo hecho; false si la página (o el blog) se pasa de los topes
    fn gastar(&self, n: u64) -> bool {
        self.gasto.set(self.gasto.get() + n);
        self.gasto_total.set(self.gasto_total.get() + n);
        let bien = self.gasto.get() < GASTO_PAGINA && self.gasto_total.get() < GASTO_TOTAL;
        if !bien {
            // a la cuarta página que se pasa, se deja de generar: no son despistes de una sola
            if self.gasto.get() < 2 * GASTO_PAGINA {
                self.gasto.set(2 * GASTO_PAGINA);
                self.gasto_total.set(self.gasto_total.get() + GASTO_TOTAL / 4);
            }
            self.unknown.borrow_mut().insert("(página cortada: demasiados bucles unos dentro de otros)".into());
        }
        bien
    }
    fn sin_marca(&self, s: String) -> String {
        match &self.marca_js {
            Some(m) => s.replace(&format!(" data-zl-ok=\"{m}\""), ""),
            None => s,
        }
    }
}

/// Identificador que ven las plantillas (MTEntryID): el de MT si se importó; si no, 10.000.000 + id.
pub const NEW_ID_OFFSET: i64 = 10_000_000;

pub async fn load(cfg: &Config, db: &Db, blog: &Blog) -> Result<Data> {
    load_con(cfg, db, blog, None, None).await
}

/// Como [`load`], pero con otras plantillas (las de una versión del historial, o sin guardar) y
/// otra dirección del blog (la de la vista previa), si se dan.
pub async fn load_con(cfg: &Config, db: &Db, blog: &Blog, plantillas: Option<Vec<Tpl>>, blog_url: Option<String>) -> Result<Data> {
    let (mt_json, js_propio, importado): (Option<String>, bool, bool) =
        sqlx::query_as("SELECT mt_config, js_propio, legacy_mt_id IS NOT NULL FROM blogs WHERE id = ?").bind(blog.id).fetch_one(db).await?;
    let marca_js = js_propio.then(crate::auth::random_token);
    let mt = MtConfig::parse(mt_json.as_deref());
    let templates = match plantillas {
        Some(t) => t,
        None => sqlx::query_as::<_, Tpl>("SELECT kind, name, out_file, text FROM mt_templates WHERE blog_id = ? ORDER BY id")
            .bind(blog.id)
            .fetch_all(db)
            .await?,
    };
    let posts = db::published_posts(db, blog.id).await?;
    // (antes de crear nada con Rc: el futuro tiene que ser Send)
    let del_blog = crate::categorias::del_blog(db, blog.id).await?;
    let por_entrada = crate::categorias::por_entrada(db, blog.id).await?;
    let authors: HashMap<i64, String> =
        sqlx::query_as::<_, (i64, String)>("SELECT u.id, u.display_name FROM users u JOIN posts p ON p.author_id = u.id WHERE p.blog_id = ? GROUP BY u.id, u.display_name")
            .bind(blog.id)
            .fetch_all(db)
            .await?
            .into_iter()
            .collect();
    let legacy: HashMap<i64, i64> = sqlx::query_as::<_, (i64, i64)>("SELECT id, legacy_mt_id FROM posts WHERE blog_id = ? AND legacy_mt_id IS NOT NULL")
        .bind(blog.id)
        .fetch_all(db)
        .await?
        .into_iter()
        .collect();
    let blog_url = blog_url.unwrap_or_else(|| cfg.blog_url(&blog.name));
    let mut entries: Vec<Entry> = posts
        .iter()
        .map(|p| {
            let path = generator::post_path(p);
            Entry {
                id: p.id,
                out_id: legacy.get(&p.id).copied().unwrap_or(NEW_ID_OFFSET + p.id),
                title: p.title.clone(),
                html: p.body_html.clone(),
                more: p.body_more_html.clone().unwrap_or_default(),
                date: p.published_at.unwrap_or(p.updated_at),
                author: p.author_id.and_then(|a| authors.get(&a).cloned()).unwrap_or_default(),
                url: format!("{blog_url}{path}"),
                path,
                comments_enabled: crate::db::comentarios_abiertos(blog, p.comments_enabled, p.published_at),
                slug: p.slug.clone(),
            }
        })
        .collect();
    entries.sort_by(|a, b| b.date.cmp(&a.date).then(b.id.cmp(&a.id)));
    let mut comments: HashMap<i64, Vec<Cmt>> = HashMap::new();
    for c in sqlx::query_as::<_, (i64, i64, String, String, String, NaiveDateTime)>(
        "SELECT c.id, c.post_id, c.author_name, c.author_url, c.body, c.created_at FROM comments c JOIN posts p ON p.id = c.post_id
         WHERE p.blog_id = ? AND c.status = 'approved' ORDER BY c.created_at, c.id",
    )
    .bind(blog.id)
    .fetch_all(db)
    .await?
    {
        comments.entry(c.1).or_default().push(Cmt {
            id: c.0,
            author: c.2,
            url: if c.3.starts_with("http://") || c.3.starts_with("https://") { c.3 } else { String::new() },
            html: render::comment_html(&c.4),
            date: c.5,
        });
    }
    let mut by_month: BTreeMap<(i32, u32), Vec<usize>> = BTreeMap::new();
    let mut by_day: BTreeMap<NaiveDate, Vec<usize>> = BTreeMap::new();
    for (i, e) in entries.iter().enumerate() {
        by_month.entry((e.date.year(), e.date.month())).or_default().push(i);
        by_day.entry(e.date.date()).or_default().push(i);
    }
    let months: Vec<(i32, u32)> = by_month.keys().rev().copied().collect();
    let modules = templates
        .iter()
        .filter(|t| t.kind == "module" || t.kind == "widget")
        .map(|t| (t.name.to_lowercase(), Rc::new(parse::parse(&marcar_js(&t.text, &marca_js)))))
        .collect();
    let widgetsets = templates
        .iter()
        .filter(|t| t.kind == "widgetset")
        .map(|t| (t.name.to_lowercase(), t.text.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()))
        .collect();
    let mut recent_comments: Vec<(usize, usize, NaiveDateTime)> = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        if let Some(cs) = comments.get(&e.id) {
            for (j, c) in cs.iter().enumerate() {
                recent_comments.push((i, j, c.date));
            }
        }
    }
    recent_comments.sort_by(|a, b| b.2.cmp(&a.2));
    let mut cats: Vec<MCat> = del_blog
        .iter()
        .map(|c| MCat { id: c.id, label: c.name.clone(), base: dirify(&c.name), slug: c.slug.clone(), description: c.description.clone().unwrap_or_default(), entries: Vec::new() })
        .collect();
    let mut entry_cats: Vec<Vec<usize>> = vec![Vec::new(); entries.len()];
    for (i, e) in entries.iter().enumerate() {
        for cid in por_entrada.get(&e.id).into_iter().flatten() {
            if let Some(ci) = cats.iter().position(|c| c.id == *cid) {
                entry_cats[i].push(ci);
                cats[ci].entries.push(i);
            }
        }
    }
    let recent_comments = recent_comments.into_iter().map(|(i, j, _)| (i, j)).collect();
    Ok(Data {
        cfg: cfg.clone(),
        blog: blog.clone(),
        mt,
        blog_url,
        entries,
        comments,
        months,
        by_month,
        by_day,
        templates,
        modules,
        widgetsets,
        recent_comments,
        cats,
        entry_cats,
        unknown: RefCell::new(BTreeSet::new()),
        solo_entrada: Cell::new(false),
        comentarios_vistos: Cell::new(false),
        salida_html: Cell::new(true),
        tpl_mas: Cell::new(true),
        tpl_ext: Cell::new(true),
        restringido: !js_propio && !importado,
        marca_js,
        js_sueltos: RefCell::new(BTreeMap::new()),
        gasto: Cell::new(0),
        gasto_total: Cell::new(0),
        pagina: Cell::new(1),
        paginas: Cell::new(1),
        pagina_base: RefCell::new("/".into()),
    })
}

/// Todos los ficheros del blog: (ruta relativa, contenido)
pub fn render_all(d: &Data) -> Vec<(String, String)> {
    let mut out = indices(d);
    out.extend(resto(d, usize::MAX));
    out.extend(js_sueltos(d));
    enlaces_sin_php(&d.blog_url, &mut out);
    out
}

/// Solo las plantillas índice (portada, hoja de estilo, feeds...): para la vista previa
pub fn render_indices(d: &Data) -> Vec<(String, String)> {
    let mut out = indices(d);
    out.extend(js_sueltos(d));
    enlaces_sin_php(&d.blog_url, &mut out);
    out
}

/// Una muestra navegable del blog, para la vista previa con dirección propia: las plantillas índice,
/// las `n` entradas más nuevas, los `n` últimos meses y las categorías.
pub fn render_muestra(d: &Data, n: usize) -> Vec<(String, String)> {
    let mut out = indices(d);
    out.extend(resto(d, n));
    out.extend(js_sueltos(d));
    enlaces_sin_php(&d.blog_url, &mut out);
    out
}

fn js_sueltos(d: &Data) -> Vec<(String, String)> {
    d.js_sueltos.borrow().iter().map(|(r, t)| (r.clone(), t.clone())).collect()
}

/// Una página o, si la plantilla lista con <MTEntries paginar="1">, todas las suyas: la primera en su
/// dirección y las demás en <carpeta>/pagina/N/, como con los temas de zonalibre.
fn paginado(d: &Data, texto: &str, page: Page, vars: &[&str], ruta: &str) -> Vec<(String, String)> {
    let nodes = d.nodos(texto);
    let usa = |t: &str| t.to_ascii_lowercase().contains("paginar");
    d.pagina.set(1);
    d.paginas.set(1);
    if !(usa(texto) || d.templates.iter().any(|t| t.kind == "module" && usa(&t.text))) {
        return vec![(ruta.to_string(), finish(d, ruta, render_page_vars(d, &nodes, page, vars)))];
    }
    let base = match ruta.strip_suffix("index.html") {
        Some(b) => b.to_string(),
        None => format!("{}/", ruta.rsplit_once('.').map(|x| x.0).unwrap_or(ruta)),
    };
    *d.pagina_base.borrow_mut() = base.clone();
    // la primera vez, solo para saber cuántas hay (los enlaces pueden ir antes que la lista)
    render_page_vars(d, &nodes, page, vars);
    let n = d.paginas.get().max(1);
    let mut out = Vec::new();
    for i in 1..=n {
        d.pagina.set(i);
        let r = if i == 1 { ruta.to_string() } else { format!("{base}pagina/{i}/index.html") };
        let h = finish(d, &r, render_page_vars(d, &nodes, page, vars));
        out.push((r, h));
    }
    d.pagina.set(1);
    d.paginas.set(1);
    out
}

fn enlace_pagina(d: &Data, i: usize) -> String {
    let base = d.pagina_base.borrow();
    if i <= 1 { format!("{}{base}", d.blog_url) } else { format!("{}{base}pagina/{i}/", d.blog_url) }
}

fn indices(d: &Data) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for t in d.templates.iter().filter(|t| t.kind == "index") {
        let Some(of) = t.outfile.as_deref().map(str::trim).filter(|o| !o.is_empty()) else { continue };
        let of = &generator::sin_php(of);
        // la portada puede llamarse "Main Index", "Principal", "Index"...: lo que cuenta es que genere index.*
        let portada = t.name.eq_ignore_ascii_case("Main Index") || of.trim_start_matches('/').to_ascii_lowercase().starts_with("index.");
        let vars: &[&str] = if portada { &["main_index"] } else { &["archive_index"] };
        let ext = of.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        d.salida_html.set(!matches!(ext.as_str(), "xml" | "rdf" | "rss" | "atom" | "css" | "js" | "txt" | "json" | "webmanifest"));
        marcar_plantilla(d, &t.text);
        out.extend(paginado(d, &t.text, Page::Index, vars, &format!("/{}", of.trim_start_matches('/'))));
    }
    out
}

/// Entradas, categorías y meses (como mucho `n` entradas y `n` meses)
fn resto(d: &Data, n_max: usize) -> Vec<(String, String)> {
    let mut out = Vec::new();
    // Páginas de entrada. Si el blog no tiene plantilla de entrada (comentaba en ventana emergente o
    // nunca la tuvo), se usa la de archivo o la portada mostrando solo esa entrada; sin ninguna, una página mínima.
    d.salida_html.set(true);
    let propia = find_tpl(d, "individual", d.mt.individual_template.as_deref());
    let prestada = propia.is_none().then(|| {
        find_tpl(d, "archive", d.mt.monthly_template.as_deref()).or_else(|| {
            d.templates.iter().find(|t| t.kind == "index" && t.outfile.as_deref().is_some_and(|o| o.trim_start_matches('/').to_ascii_lowercase().starts_with("index.")))
        })
    });
    let tpl_entrada = propia.or(prestada.flatten());
    marcar_plantilla(d, tpl_entrada.map(|t| t.text.as_str()).unwrap_or(""));
    let nodes = tpl_entrada.map(|t| d.nodos(&t.text));
    d.solo_entrada.set(propia.is_none());
    for (i, e) in d.entries.iter().enumerate().take(n_max) {
        d.comentarios_vistos.set(false);
        let html = match &nodes {
            Some(n) => finish(d, &e.path, render_page_vars(d, n, Page::Individual(i), &["entry_archive", "archive_template"])),
            None => pagina_minima(d, e),
        };
        out.push((e.path.clone(), completar_entrada(d, e, html)));
    }
    d.solo_entrada.set(false);
    // Archivos de categoría: su plantilla, o la de archivo/portada (mostrando las entradas de la categoría)
    if d.cats.iter().any(|c| !c.entries.is_empty()) {
        let tpl = find_tpl(d, "category", None).or_else(|| find_tpl(d, "archive", d.mt.monthly_template.as_deref())).or_else(|| {
            d.templates.iter().find(|t| t.kind == "index" && t.outfile.as_deref().is_some_and(|o| o.trim_start_matches('/').to_ascii_lowercase().starts_with("index.")))
        });
        if let Some(t) = tpl {
            marcar_plantilla(d, &t.text);
            for c in (0..d.cats.len()).filter(|&c| !d.cats[c].entries.is_empty()) {
                let path = category_path(d, c);
                out.extend(paginado(d, &t.text, Page::Category(c), &["archive_template", "category_archive", "archive_listing"], &path));
            }
        }
    }
    if let Some(t) = find_tpl(d, "archive", d.mt.monthly_template.as_deref()) {
        marcar_plantilla(d, &t.text);
        let nodes = d.nodos(&t.text);
        for &(y, m) in d.months.iter().take(n_max) {
            let path = monthly_path(d, y, m);
            out.push((path.clone(), finish(d, &path, render_page_vars(d, &nodes, Page::Monthly(y, m), &["archive_template", "datebased_archive", "monthly_archive", "archive_listing"]))));
        }
    }
    out
}

/// Plantillas antiguas en móviles y tablets: la etiqueta viewport y unas reglas que, solo en pantallas
/// de hasta 820 px, pasan la página a una columna (lateral debajo, nada más ancho que la pantalla, letra
/// legible, sin fondos pensados para columnas de escritorio). En ordenador se ve igual que siempre.
/// Si la plantilla ya trae su viewport, se entiende que ya es adaptable y no se toca.
pub fn adaptar_a_pantalla(html: &str) -> String {
    const CSS: &str = include_str!("../../templates/themes/movil-mt.css");
    let bajo = html.to_ascii_lowercase();
    if bajo.contains("name=\"viewport\"") || bajo.contains("name=viewport") || bajo.contains("name='viewport'") {
        return html.to_string();
    }
    let Some(p) = bajo.find("</head") else { return html.to_string() };
    let html = format!(
        "{}<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><style>{}</style>{}",
        &html[..p],
        CSS.split_whitespace().collect::<Vec<_>>().join(" "),
        &html[p..]
    );
    // tablas que ya caben en un móvil (marcos de imágenes troceadas, widgets): se quedan como están
    use std::sync::OnceLock;
    static RE: OnceLock<(regex::Regex, regex::Regex)> = OnceLock::new();
    let (tabla, ancho) = RE.get_or_init(|| {
        (
            regex::Regex::new(r"(?i)<table\b[^>]*>").unwrap(),
            regex::Regex::new(r#"(?i)\bwidth\s*=\s*["']?(\d+)(?:px)?["'\s>]"#).unwrap(),
        )
    });
    tabla
        .replace_all(&html, |c: &regex::Captures| {
            let t = &c[0];
            match ancho.captures(t).and_then(|m| m[1].parse::<u32>().ok()) {
                Some(w) if w <= 420 => format!("<table data-zl=\"fija\"{}", &t[6..]),
                _ => t.to_string(),
            }
        })
        .into_owned()
}

/// Las imágenes sin tamaño fijo (las de las entradas nuevas) no se salen de su columna.
/// Las que llevan height se dejan: muchas plantillas antiguas usan gifs de relleno con tamaño a mano.
fn imagenes_a_su_ancho(html: &str) -> String {
    const CSS: &str = "<style>img:not([height]){max-width:100%}</style>";
    let bajo = html.to_ascii_lowercase();
    match bajo.find("</head") {
        Some(p) => format!("{}{CSS}{}", &html[..p], &html[p..]),
        None => html.to_string(),
    }
}

/// En <title> no se ven las etiquetas: se quitan (los títulos con <b>, <u>... de las entradas)
fn titulo_sin_etiquetas(html: &str) -> String {
    use std::sync::OnceLock;
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"(?is)(<title\b[^>]*>)(.*?)(</title\s*>)").unwrap());
    re.replace(html, |c: &regex::Captures| format!("{}{}{}", &c[1], render::sin_etiquetas(&c[2]), &c[3])).to_string()
}

/// Enlaces internos a páginas .php que ahora se publican como .html: se cambian en todo el blog
/// (las plantillas tienen escritos a mano "archivos.php", "index.php"...).
fn enlaces_sin_php(blog_url: &str, out: &mut [(String, String)]) {
    use std::collections::HashSet;
    use std::sync::OnceLock;
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r#"(?i)\b(href|src|action)(\s*=\s*["']?)([^"'\s>]*?\.php)([?#"'\s>])"#).unwrap());
    let rutas: HashSet<String> = out.iter().map(|(p, _)| p.to_ascii_lowercase()).collect();
    for (ruta, html) in out.iter_mut() {
        let r = ruta.to_ascii_lowercase();
        if !(r.ends_with(".html") || r.ends_with(".htm")) || !html.to_ascii_lowercase().contains(".php") {
            continue;
        }
        let dir = ruta.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
        let nuevo = re.replace_all(html, |c: &regex::Captures| {
            let url = &c[3];
            let destino = resolver(blog_url, dir, url).map(|p| generator::sin_php(&p).to_ascii_lowercase());
            if destino.is_some_and(|p| rutas.contains(&p)) {
                format!("{}{}{}{}", &c[1], &c[2], generator::sin_php(url), &c[4])
            } else {
                c[0].to_string()
            }
        });
        if let std::borrow::Cow::Owned(n) = nuevo {
            *html = n;
        }
    }
}

/// Ruta dentro del blog ("/a/b.php") de un enlace hecho desde la carpeta `dir`, si es del propio blog
fn resolver(blog_url: &str, dir: &str, url: &str) -> Option<String> {
    let bu = blog_url.trim_end_matches('/');
    let sin_esquema = |u: &str| u.split_once("://").map(|(_, r)| r.to_string());
    let ruta = if let Some(r) = url.strip_prefix(bu) {
        r.to_string()
    } else if url.starts_with("//") || url.contains("://") {
        // otra forma de escribir la URL del blog (http/https)
        let (Some(a), Some(b)) = (sin_esquema(url).or(url.strip_prefix("//").map(String::from)), sin_esquema(bu)) else { return None };
        a.strip_prefix(&b)?.to_string()
    } else if url.starts_with('/') {
        url.to_string()
    } else if url.contains(':') {
        return None;
    } else {
        format!("{dir}/{url}")
    };
    let mut partes: Vec<&str> = Vec::new();
    for p in ruta.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                partes.pop();
            }
            x => partes.push(x),
        }
    }
    Some(format!("/{}", partes.join("/")))
}

/// ¿Usa la plantilla (o los módulos del blog) <MTEntryMore> / <MTEntryIfExtended>?
fn marcar_plantilla(d: &Data, texto: &str) {
    let modulos = |etiqueta: &str| d.templates.iter().any(|t| (t.kind == "module" || t.kind == "widget") && t.text.to_ascii_lowercase().contains(etiqueta));
    let t = texto.to_ascii_lowercase();
    let mas = t.contains("mtentrymore") || modulos("mtentrymore");
    d.tpl_mas.set(mas);
    d.tpl_ext.set(mas || t.contains("mtentryifextended") || modulos("mtentryifextended"));
}

/// Página de entrada sin plantilla ninguna: título, fecha y texto (los comentarios los añade completar_entrada)
fn pagina_minima(d: &Data, e: &Entry) -> String {
    let t = render::titulo_html(&e.title);
    format!(
        r#"<!doctype html><html lang="es"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>{} · {blog}</title>
<style>body{{font:17px/1.6 Georgia,serif;max-width:40em;margin:2em auto;padding:0 1em;color:#222;background:#fff}}a{{color:#a33}}</style></head>
<body><p><a href="{url}/">{blog}</a></p><h1>{t}</h1><p><small>{fecha}</small></p><div>{cuerpo}</div></body></html>"#,
        render::escape(&render::sin_etiquetas(&e.title)),
        blog = render::escape(&d.blog.title),
        url = d.blog_url,
        fecha = e.date.format("%d/%m/%Y"),
        cuerpo = sanitize_html_output(&format!("{}{}", e.html, e.more)),
    )
}

/// Asegura que la página de una entrada enseña sus comentarios y, si admite, el enlace para comentar:
/// muchas plantillas antiguas los tenían en una ventana emergente que ya no existe.
fn completar_entrada(d: &Data, e: &Entry, html: String) -> String {
    let lista = d.comments.get(&e.id).filter(|c| !c.is_empty() && !d.comentarios_vistos.get());
    let enlace = e.comments_enabled && !html.contains("zl-comentar");
    if lista.is_none() && !enlace {
        return html;
    }
    let mut s = String::from(r#"<div id="comments" class="zl-comentarios" style="max-width:40em;margin:2em auto;padding:0 1em;clear:both">"#);
    if let Some(cs) = lista {
        s.push_str(&format!("<h3>{} comentario{}</h3>", cs.len(), if cs.len() == 1 { "" } else { "s" }));
        for c in cs {
            let autor = render::escape(&c.author);
            let autor = if c.url.starts_with("http://") || c.url.starts_with("https://") {
                format!(r#"<a href="{}" rel="nofollow ugc noopener">{autor}</a>"#, render::escape(&c.url))
            } else {
                autor
            };
            s.push_str(&format!(r#"<div class="zl-comentario" id="c{:06}">{}<p><small>{autor} · {}</small></p></div>"#, c.id, c.html, c.date.format("%d/%m/%Y %H:%M")));
        }
    }
    if enlace {
        s.push_str(&format!(r#"<p class="zl-comentar"><a href="{}/comentar/{}" rel="nofollow">Escribe un comentario</a></p>"#, d.cfg.panel_url, e.id));
    }
    s.push_str("</div>");
    match html.to_ascii_lowercase().rfind("</body") {
        Some(p) => format!("{}{s}{}", &html[..p], &html[p..]),
        None => html + &s,
    }
}

/// Para el editor del panel: qué etiquetas de una plantilla no se reconocen.
pub fn unknown_tags(d: &Data, text: &str) -> Vec<String> {
    d.unknown.borrow_mut().clear();
    let nodes = parse::parse(text);
    let page = if d.entries.is_empty() { Page::Index } else { Page::Individual(0) };
    let _ = render_page(d, &nodes, page);
    d.unknown.borrow().iter().cloned().collect()
}

fn find_tpl<'a>(d: &'a Data, kind: &str, name: Option<&str>) -> Option<&'a Tpl> {
    name.and_then(|n| d.templates.iter().find(|t| t.kind == kind && t.name.eq_ignore_ascii_case(n)))
        .or_else(|| d.templates.iter().find(|t| t.kind == kind))
}

fn finish(d: &Data, path: &str, body: String) -> String {
    let p = path.to_ascii_lowercase();
    if p.ends_with(".css") {
        sanitize_css_output(&d.sin_marca(body))
    } else if [".xml", ".rdf", ".js", ".json", ".txt", ".webmanifest"].iter().any(|e| p.ends_with(e)) {
        d.sin_marca(body)
    } else {
        let (body, guardados) = guardar_js(d, body);
        let mut limpio = sanitize_html_output(&body);
        if d.restringido {
            limpio = sin_salidas(&limpio);
        }
        let html = formularios_comentarios(&d.cfg.panel_url, |id| d.entries.iter().find(|e| e.out_id == id).map(|e| (e.id, e.comments_enabled)), &limpio);
        let mut html = adaptar_a_pantalla(&imagenes_a_su_ancho(&titulo_sin_etiquetas(&html)));
        for (hueco, etiqueta) in guardados {
            html = html.replace(&hueco, &etiqueta);
        }
        d.sin_marca(html)
    }
}

/// Con JavaScript propio permitido: aparta los <script> y los <iframe> https escritos en las
/// plantillas (los que llevan la marca de esta generación) y deja en su sitio un hueco, que
/// `finish` rellena después de limpiar la página. Lo que no lleve la marca (algo colado en una
/// entrada, un título o un comentario) se queda, y la limpieza lo quita como en cualquier blog.
/// El código en línea pasa a un fichero /js/zl-<huella>.js: la CSP solo deja ficheros.
fn guardar_js(d: &Data, html: String) -> (String, Vec<(String, String)>) {
    let Some(marca) = &d.marca_js else { return (html, Vec::new()) };
    let ok = format!("data-zl-ok=\"{marca}\"");
    if !html.contains(&ok) {
        return (html, Vec::new());
    }
    use std::sync::OnceLock;
    static RE: OnceLock<(regex::Regex, regex::Regex, regex::Regex)> = OnceLock::new();
    let (re, src, tipo) = RE.get_or_init(|| {
        (
            regex::Regex::new(r#"(?is)<script (data-zl-ok="[0-9a-f]+")((?:"[^"]*"|'[^']*'|[^>"'])*)>(.*?)</script\s*>|<iframe (data-zl-ok="[0-9a-f]+")((?:"[^"]*"|'[^']*'|[^>"'])*)>.*?</iframe\s*>"#).unwrap(),
            regex::Regex::new(r#"(?is)\ssrc\s*=\s*["']?([^"'\s>]+)"#).unwrap(),
            regex::Regex::new(r#"(?is)\stype\s*=\s*["']?([^"'\s>]+)"#).unwrap(),
        )
    });
    let mut guardados = Vec::new();
    let out = re
        .replace_all(&html, |c: &regex::Captures| {
            let es_iframe = c.get(4).is_some();
            if c.get(1).or(c.get(4)).map(|m| m.as_str()) != Some(ok.as_str()) {
                return c[0].to_string();
            }
            let attrs = c.get(2).or(c.get(5)).map(|m| m.as_str()).unwrap_or("").trim_end().trim_end_matches('/');
            // los on* no valen con la CSP: fuera, para que no parezca que funcionan
            let etiqueta = if es_iframe {
                let u = src.captures(attrs).map(|m| m[1].to_ascii_lowercase()).unwrap_or_default();
                if !u.starts_with("https://") {
                    return c[0].to_string();
                }
                format!("<iframe{attrs}></iframe>")
            } else {
                let cuerpo = c.get(3).map(|m| m.as_str()).unwrap_or("");
                let t = tipo.captures(attrs).map(|m| m[1].to_ascii_lowercase()).unwrap_or_default();
                if src.is_match(attrs) {
                    format!("<script{attrs}></script>")
                } else if !(t.is_empty() || t == "module" || t.contains("javascript") || t.contains("ecmascript")) {
                    // datos (JSON-LD, plantillas...): no se ejecutan, se quedan en la página
                    format!("<script{attrs}>{cuerpo}</script>")
                } else {
                    let cuerpo = cuerpo.replace(&format!(" {ok}"), "");
                    let ruta = format!("/js/zl-{}.js", &crate::auth::sha(&cuerpo)[..12]);
                    let e = format!("<script{attrs} src=\"{}{ruta}\"></script>", d.blog_url);
                    d.js_sueltos.borrow_mut().insert(ruta, cuerpo);
                    e
                }
            };
            let hueco = format!("[[zl-{marca}-{}]]", guardados.len());
            guardados.push((hueco.clone(), etiqueta));
            hueco
        })
        .into_owned();
    (out, guardados)
}

/// Plantillas nuevas de blogs sin JavaScript propio: ni formularios que manden lo que se escriba a otra
/// web, ni campos de contraseña, ni redirecciones (lo que serviría para suplantar otra página).
fn sin_salidas(html: &str) -> String {
    use std::sync::OnceLock;
    static RE: OnceLock<(regex::Regex, regex::Regex, regex::Regex, regex::Regex)> = OnceLock::new();
    let (refresco, clave, form, accion) = RE.get_or_init(|| {
        (
            regex::Regex::new(r#"(?is)<meta\b[^>]*http-equiv\s*=\s*["']?\s*refresh[^>]*>"#).unwrap(),
            regex::Regex::new(r#"(?is)<input\b[^>]*type\s*=\s*["']?\s*password[^>]*>"#).unwrap(),
            regex::Regex::new(r"(?is)<(?:form|button|input)\b[^>]*>").unwrap(),
            regex::Regex::new(r#"(?is)\s(?:form)?action\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))"#).unwrap(),
        )
    });
    let s = refresco.replace_all(html, "");
    let s = clave.replace_all(&s, "");
    form.replace_all(&s, |c: &regex::Captures| {
        accion
            .replace_all(&c[0], |a: &regex::Captures| {
                let u = a.get(1).or(a.get(2)).or(a.get(3)).map(|m| m.as_str().trim().to_ascii_lowercase()).unwrap_or_default();
                let dentro = !u.contains(':') && !u.starts_with("//") && !u.starts_with('\\') && !u.contains('&') || u.starts_with("https://") && host_is_zonalibre(&u);
                if dentro { a[0].to_string() } else { " action=\"#\"".to_string() }
            })
            .into_owned()
    })
    .into_owned()
}

/// Cambia los formularios de comentarios de las plantillas (POST a mt-comments.cgi o /comentar/)
/// por un enlace al formulario del panel (con antispam), o los quita si la entrada no admite
/// comentarios ahora. Muchas plantillas de MT4 los ponen dentro de MTEntryIfAllowComments, que
/// solo mira si la entrada los tuvo activados, no si siguen abiertos.
/// `entrada(MTEntryID)` -> (id de la entrada, ¿admite comentarios?)
fn formularios_comentarios(panel_url: &str, entrada: impl Fn(i64) -> Option<(i64, bool)>, html: &str) -> String {
    let enlace = |id: i64| format!(r#"<p class="zl-comentar"><a href="{panel_url}/comentar/{id}" rel="nofollow">Escribe un comentario</a></p>"#);
    use std::sync::OnceLock;
    static RE: OnceLock<(regex::Regex, regex::Regex)> = OnceLock::new();
    let (form, entry) = RE.get_or_init(|| {
        (
            regex::Regex::new(r"(?is)<form\b[^>]*>.*?</form\s*>").unwrap(),
            regex::Regex::new(r#"(?is)name\s*=\s*["']?entry_id["']?[^>]*?value\s*=\s*["']?(\d+)|value\s*=\s*["']?(\d+)["']?[^>]*?name\s*=\s*["']?entry_id"#).unwrap(),
        )
    });
    if !html.to_ascii_lowercase().contains("<form") {
        return html.to_string();
    }
    let out = form.replace_all(html, |c: &regex::Captures| {
        let f = c.get(0).unwrap().as_str();
        let cabecera = f.split('>').next().unwrap_or("").to_ascii_lowercase();
        if !(cabecera.contains("mt-comments.cgi") || cabecera.contains("/comentar/")) {
            return f.to_string();
        }
        match entry
            .captures(f)
            .and_then(|m| m.get(1).or(m.get(2)))
            .and_then(|v| v.as_str().parse::<i64>().ok())
            .and_then(&entrada)
        {
            Some((id, true)) => enlace(id),
            _ => String::new(),
        }
    })
    .to_string();
    // Plantillas a las que les falta el </form>: se oculta el formulario, se le quita el destino y,
    // si la entrada admite comentarios, se pone delante el enlace
    static ABRE: OnceLock<regex::Regex> = OnceLock::new();
    let abre = ABRE.get_or_init(|| regex::Regex::new(r#"(?is)<form\b[^>]*(mt-comments\.cgi|/comentar/)[^>]*>"#).unwrap());
    let mut res = String::with_capacity(out.len());
    let mut ultimo = 0;
    for m in abre.find_iter(&out) {
        let resto = &out[m.end()..(m.end() + 3000).min(out.len())];
        let resto = &resto[..(0..=resto.len()).rev().find(|&i| resto.is_char_boundary(i)).unwrap_or(0)];
        let abierta = entry
            .captures(resto)
            .and_then(|c| c.get(1).or(c.get(2)))
            .and_then(|v| v.as_str().parse::<i64>().ok())
            .and_then(&entrada)
            .filter(|e| e.1);
        res.push_str(&out[ultimo..m.start()]);
        if let Some((id, _)) = abierta {
            res.push_str(&enlace(id));
        }
        res.push_str(r##"<form hidden style="display:none" action="#">"##);
        ultimo = m.end();
    }
    res.push_str(&out[ultimo..]);
    res
}

// ------------------------------------------------------------ rutas

fn file_tpl(fmt: &str, date: NaiveDateTime, id: i64, base: &str, ext: &str) -> String {
    let mut o = String::new();
    let mut it = fmt.chars().peekable();
    while let Some(c) = it.next() {
        if c != '%' {
            o.push(c);
            continue;
        }
        match it.next() {
            Some('y') | Some('Y') => o.push_str(&format!("{:04}", date.year())),
            Some('m') => o.push_str(&format!("{:02}", date.month())),
            Some('d') => o.push_str(&format!("{:02}", date.day())),
            Some('e') => o.push_str(&format!("{id:06}")),
            Some('x') => o.push_str(&format!(".{ext}")),
            Some('i') => o.push_str(&format!("index.{ext}")),
            Some('b') => o.push_str(base),
            Some('f') => o.push_str(&format!("{base}.{ext}")),
            Some('h') => o.push_str(&format!("{:02}", date.hour())),
            Some('n') => o.push_str(&format!("{:02}", date.minute())),
            Some('s') => o.push_str(&format!("{:02}", date.second())),
            Some('j') => o.push_str(&format!("{:03}", date.ordinal())),
            Some(x) => {
                o.push('%');
                o.push(x);
            }
            None => o.push('%'),
        }
    }
    // las categorías en la ruta (<MTCategoryLabel ...>) aún no existen
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"(?i)<\$?mt[^>]*>").unwrap());
    if o.contains('<') { re.replace_all(&o, "").to_string() } else { o }
}

/// «Kung fu» -> «kung_fu», como el dirify de MT
fn dirify(s: &str) -> String {
    render::slugify(s).replace('-', "_")
}

/// Ruta del archivo de una categoría: la del mapa "Category" del blog o la de MT por defecto (cat_<nombre>)
fn category_path(d: &Data, c: usize) -> String {
    use std::sync::OnceLock;
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"(?i)<\$?mt(?:categorylabel|categorybasename|subcategorypath|categorypath)([^>]*)>").unwrap());
    let fmt = d.mt.maps.get("Category").filter(|f| !f.trim().is_empty()).cloned().unwrap_or_else(|| "cat_<MTCategoryLabel dirify=\"1\">%x".into());
    let guion = |a: &str| a.contains("separator=\"-\"");
    let fmt = re.replace_all(&fmt, |m: &regex::Captures| if guion(&m[1]) { d.cats[c].slug.clone() } else { d.cats[c].base.clone() }).to_string();
    let fecha = NaiveDate::from_ymd_opt(2000, 1, 1).unwrap().and_hms_opt(0, 0, 0).unwrap();
    generator::sin_php(&format!("/{}{}", d.mt.archive_path.trim_start_matches('/'), file_tpl(&fmt, fecha, 0, &d.cats[c].base, &d.mt.ext())))
}

/// Dirección completa de un archivo de categoría o de mes
fn enlace_archivo(d: &Data, ruta: &str) -> String {
    let ruta = if d.mt.enlaces_limpios { ruta.strip_suffix("index.html").unwrap_or(ruta) } else { ruta };
    format!("{}{ruta}", d.blog_url)
}

fn monthly_path(d: &Data, y: i32, m: u32) -> String {
    let fmt = d.mt.maps.get("Monthly").cloned().unwrap_or_else(|| "%y/%m/%i".into());
    let date = NaiveDate::from_ymd_opt(y, m, 1).unwrap().and_hms_opt(0, 0, 0).unwrap();
    format!("/{}{}", d.mt.archive_path.trim_start_matches('/'), file_tpl(&fmt, date, 0, "", &d.mt.ext()))
}

// ------------------------------------------------------------ fechas

const MESES_ES: [&str; 12] = ["Enero", "Febrero", "Marzo", "Abril", "Mayo", "Junio", "Julio", "Agosto", "Septiembre", "Octubre", "Noviembre", "Diciembre"];
const MESES_EN: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const DIAS_ES: [&str; 7] = ["Domingo", "Lunes", "Martes", "Miércoles", "Jueves", "Viernes", "Sábado"];
const DIAS_EN: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

pub fn fmt_date(d: NaiveDateTime, fmt: &str, es: bool) -> String {
    let fmt = fmt.replace("%x", if es { "%e de %B %Y" } else { "%B %e, %Y" }).replace("%X", if es { "%H:%M" } else { "%I:%M %p" });
    let meses = if es { MESES_ES } else { MESES_EN };
    let dias = if es { DIAS_ES } else { DIAS_EN };
    let wd = d.weekday().num_days_from_sunday() as usize;
    let mut o = String::new();
    let mut it = fmt.chars();
    while let Some(c) = it.next() {
        if c != '%' {
            o.push(c);
            continue;
        }
        match it.next() {
            Some('Y') => o.push_str(&d.year().to_string()),
            Some('y') => o.push_str(&format!("{:02}", d.year() % 100)),
            Some('m') => o.push_str(&format!("{:02}", d.month())),
            Some('d') => o.push_str(&format!("{:02}", d.day())),
            Some('e') => o.push_str(&format!("{}", d.day())),
            Some('B') => o.push_str(meses[d.month0() as usize]),
            Some('b') => o.push_str(&meses[d.month0() as usize].chars().take(3).collect::<String>()),
            Some('A') => o.push_str(dias[wd]),
            Some('a') => o.push_str(&dias[wd].chars().take(3).collect::<String>()),
            Some('H') => o.push_str(&format!("{:02}", d.hour())),
            Some('k') => o.push_str(&format!("{}", d.hour())),
            Some('I') => o.push_str(&format!("{:02}", if d.hour12().1 == 0 { 12 } else { d.hour12().1 })),
            Some('l') => o.push_str(&format!("{}", d.hour12().1)),
            Some('M') => o.push_str(&format!("{:02}", d.minute())),
            Some('S') => o.push_str(&format!("{:02}", d.second())),
            Some('p') => o.push_str(if d.hour12().0 { "PM" } else { "AM" }),
            Some('j') => o.push_str(&format!("{:03}", d.ordinal())),
            Some('Z') => o.push_str("UTC"),
            Some('%') => o.push('%'),
            Some(x) => {
                o.push('%');
                o.push(x);
            }
            None => o.push('%'),
        }
    }
    o
}

// ------------------------------------------------------------ contexto

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Index,
    Individual(usize),
    Monthly(i32, u32),
    Category(usize),
}

#[derive(Clone)]
struct Ctx {
    page: Page,
    entry: Option<usize>,
    list: Option<Rc<Vec<usize>>>,
    pos: usize,
    comment: Option<(usize, usize)>, // (entrada, índice del comentario)
    cpos: (usize, usize),            // (posición, total) en la lista de comentarios
    month: Option<(i32, u32)>,
    arch_entry: Option<usize>,
    day: Option<NaiveDate>,
    cal_cell: usize,
    /// categoría actual (página de categoría, o dentro de <MTCategories>/<MTEntryCategories>)
    category: Option<usize>,
    /// dentro de un bucle de categorías: <MTEntries> lista las de esa categoría aunque lleve lastn
    cat_loop: bool,
    vars: Rc<RefCell<HashMap<String, String>>>,
    depth: usize,
}

fn render_page_vars(d: &Data, nodes: &[Node], page: Page, vars: &[&str]) -> String {
    let pre: HashMap<String, String> = vars.iter().map(|v| (v.to_string(), "1".to_string())).collect();
    render_page_with(d, nodes, page, pre)
}

fn render_page(d: &Data, nodes: &[Node], page: Page) -> String {
    render_page_with(d, nodes, page, HashMap::new())
}

fn render_page_with(d: &Data, nodes: &[Node], page: Page, pre: HashMap<String, String>) -> String {
    let ctx = Ctx {
        page,
        entry: match page { Page::Individual(i) => Some(i), _ => None },
        list: None,
        pos: 0,
        comment: None,
        cpos: (0, 0),
        month: match page { Page::Monthly(y, m) => Some((y, m)), _ => None },
        arch_entry: match page { Page::Individual(i) => Some(i), _ => None },
        day: None,
        cal_cell: 0,
        category: match page { Page::Category(c) => Some(c), _ => None },
        cat_loop: false,
        vars: Rc::new(RefCell::new(pre)),
        depth: 0,
    };
    d.gasto.set(0);
    let mut out = String::new();
    render(d, nodes, &ctx, &mut out);
    out
}

fn render(d: &Data, nodes: &[Node], ctx: &Ctx, out: &mut String) {
    for n in nodes {
        if !d.gastar(1) || out.len() > MAX_PAGINA {
            return;
        }
        match n {
            Node::Text(t) => out.push_str(t),
            Node::Func { name, attrs } => {
                if let Some(v) = func(d, short(name), attrs, ctx) {
                    d.gastar(v.len() as u64 / 64);
                    out.push_str(&modifiers(v, attrs));
                }
            }
            Node::Block { name, attrs, body, else_body } => block(d, short(name), attrs, body, else_body, ctx, out),
        }
    }
}

fn render_str(d: &Data, nodes: &[Node], ctx: &Ctx) -> String {
    let mut s = String::new();
    render(d, nodes, ctx, &mut s);
    s
}

fn unknown(d: &Data, name: &str) {
    d.unknown.borrow_mut().insert(format!("MT{name}"));
}

fn ref_date(d: &Data, ctx: &Ctx) -> NaiveDateTime {
    if let Some(i) = ctx.entry {
        return d.entries[i].date;
    }
    if let Some((y, m)) = ctx.month {
        return NaiveDate::from_ymd_opt(y, m, 1).unwrap().and_hms_opt(0, 0, 0).unwrap();
    }
    d.entries.first().map(|e| e.date).unwrap_or_else(db::now)
}

fn page_layout(d: &Data) -> String {
    if d.mt.page_layout.is_empty() { "layout-wtt".into() } else { d.mt.page_layout.clone() }
}

/// Variables que MT4 calcula solo si la plantilla no las pone
fn default_var(d: &Data, n: &str) -> String {
    match n {
        "page_layout" => page_layout(d),
        "page_columns" => if page_layout(d).ends_with("tt") || page_layout(d) == "layout-twt" { "3".into() } else { "2".into() },
        _ => String::new(),
    }
}

fn attr<'a>(a: &'a Attrs, k: &str) -> Option<&'a str> {
    a.get(k).map(|s| s.as_str())
}

fn truthy(a: &Attrs, k: &str) -> bool {
    matches!(attr(a, k), Some(v) if !v.is_empty() && v != "0")
}

// ------------------------------------------------------------ funciones

/// Título de entrada o de blog: en HTML se aplican sus etiquetas de formato (saneadas); en RSS, escapado
fn titulo(d: &Data, s: &str) -> String {
    if d.salida_html.get() { render::titulo_html(s) } else { escape_title(s) }
}

fn escape_title(s: &str) -> String {
    s.replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn cur_entry(ctx: &Ctx) -> Option<usize> {
    ctx.entry.or(match ctx.page { Page::Individual(i) => Some(i), _ => None })
}

fn func(d: &Data, name: &str, a: &Attrs, ctx: &Ctx) -> Option<String> {
    let es = d.mt.es();
    let e = cur_entry(ctx).map(|i| &d.entries[i]);
    let date_fmt = |dt: NaiveDateTime| match attr(a, "format_name").map(|f| f.to_ascii_lowercase()) {
        Some(f) if f == "iso8601" => dt.format("%Y-%m-%dT%H:%M:%S+00:00").to_string(),
        Some(f) if f == "rfc822" => dt.format("%a, %d %b %Y %H:%M:%S +0000").to_string(),
        _ => fmt_date(dt, attr(a, "format").unwrap_or(if es { "%x %X" } else { "%B %e, %Y %I:%M %p" }), es),
    };
    Some(match name {
        // blog
        "blogname" => titulo(d, &d.blog.title),
        "blogdescription" => {
            if d.mt.description_html.trim().is_empty() {
                render::escape(&d.blog.description)
            } else {
                render::sanitize_html(&d.mt.description_html)
            }
        }
        "blogurl" => format!("{}/", d.blog_url),
        "blogarchiveurl" => format!("{}/{}", d.blog_url, d.mt.archive_path.trim_start_matches('/')),
        "blogid" => d.blog.id.to_string(),
        "bloghost" => d.blog_url.split("://").nth(1).unwrap_or("").to_string(),
        "bloglanguage" => if es { "es".into() } else { "en".into() },
        "blogsitepath" | "blogrelativeurl" => "/".into(),
        "blogtemplatesetid" => "classic-blog".into(),
        "blogentrycount" => d.entries.len().to_string(),
        "blogcommentcount" => d.comments.values().map(|v| v.len()).sum::<usize>().to_string(),
        "publishcharset" => "UTF-8".into(),
        "defaultlanguage" => "es".into(),
        // los blogs los genera zonalibre, no Movable Type
        "version" | "productversion" => String::new(),
        "productname" => "zonalibre.org".into(),
        "cgipath" | "admincgipath" => format!("{}/", d.cfg.panel_url),
        "commentscript" => "mt-comments.cgi".into(),
        "trackbackscript" => "mt-tb.cgi".into(),
        "searchscript" => "mt-search.cgi".into(),
        "staticwebpath" | "publishurl" => "/MT/".into(),
        "searchstring" | "cclicenserdf" | "blogcclicenseurl" | "blogcclicenseimage" | "usersessionstate"
        | "entrytrackbackdata" | "entrytrackbacklink" | "commentemail" | "commentauthoridentity" | "commentparentid"
        | "entrykeywords" | "signinlink" | "signoutlink" | "remotesigninlink"
        | "commenternamethunk" | "commenterusernamethunk" | "entrytags" | "trackbackscripturl" | "blogtimezone" | "pagetitle" => String::new(),
        // categorías
        "categorylabel" | "categorybasename" | "categorydescription" | "categoryarchivelink" | "categoryarchiveurl" | "categorycount" | "categoryid" => {
            let Some(c) = ctx.category.map(|c| &d.cats[c]) else { return Some(String::new()) };
            match name {
                "categorylabel" => render::escape(&c.label),
                "categorybasename" => c.base.clone(),
                "categorydescription" => render::escape(&c.description),
                "categorycount" => c.entries.len().to_string(),
                "categoryid" => c.id.to_string(),
                _ => enlace_archivo(d, &category_path(d, ctx.category.unwrap())),
            }
        }
        // páginas de una lista (<MTEntries paginar="1">): «siguiente» es la de entradas más antiguas
        "nextlink" => if d.pagina.get() < d.paginas.get() { enlace_pagina(d, d.pagina.get() + 1) } else { String::new() },
        "previouslink" => if d.pagina.get() > 1 { enlace_pagina(d, d.pagina.get() - 1) } else { String::new() },
        "currentpage" => d.pagina.get().to_string(),
        "totalpages" => d.paginas.get().to_string(),
        // propias de zonalibre
        "entryzlid" => e?.id.to_string(),
        "entrycommenturl" => format!("{}/comentar/{}", d.cfg.panel_url, e?.id),
        "entryimage" => render::escape(&generator::primera_imagen(&e?.html)),
        "entrycategory" => cur_entry(ctx).and_then(|i| d.entry_cats[i].first()).map(|&c| render::escape(&d.cats[c].label)).unwrap_or_default(),
        "searchmaxresults" => "20".into(),
        "searchincludeblogs" => d.blog.id.to_string(),
        "entrytrackbackcount" | "entrytrackbackcounts" => "0".into(),
        "date" => date_fmt(ref_date(d, ctx)),
        "link" => {
            let t = attr(a, "template").unwrap_or("").to_ascii_lowercase();
            let want: &[&str] = match t.as_str() {
                "archive_index" | "archives" => &["master archive index", "archive index"],
                "rsd" => &["rsd"],
                "feed_recent" | "feed" | "atom" => &["feed - recent entries", "atom index", "atom"],
                "styles" | "stylesheet" => &["stylesheet", "styles"],
                "main_index" | "main index" => &["main index"],
                _ => &[],
            };
            let tpl = d.templates.iter().find(|x| x.kind == "index" && (x.name.eq_ignore_ascii_case(&t) || want.iter().any(|w| x.name.eq_ignore_ascii_case(w))));
            match tpl.and_then(|x| x.outfile.clone()) {
                Some(of) => format!("{}/{}", d.blog_url, of.trim_start_matches('/')),
                None => format!("{}/", d.blog_url),
            }
        }
        // variables
        "var" | "getvar" => {
            let n = attr(a, "name").unwrap_or("").to_string();
            if name == "var" {
                if let Some(v) = attr(a, "value") {
                    ctx.vars.borrow_mut().insert(n, v.to_string());
                    return Some(String::new());
                }
            }
            let v = ctx.vars.borrow().get(&n).cloned();
            v.unwrap_or_else(|| default_var(d, &n))
        }
        "blogpagelayout" => page_layout(d),
        "widgetset" => {
            let n = attr(a, "name").unwrap_or("").to_lowercase();
            let mut s = String::new();
            if ctx.depth < 8 {
                for w in d.widgetsets.get(&n).map(|v| v.as_slice()).unwrap_or(&[]) {
                    if let Some(nodes) = d.modules.get(&w.to_lowercase()) {
                        let mut c = ctx.clone();
                        c.depth += 1;
                        render(d, nodes, &c, &mut s);
                    }
                }
            }
            s
        }
        "entryauthoruserpic" | "entryauthoruserpicurl" | "authoruserpic" | "authoruserpicurl" | "entryauthorurl" | "authorurl"
        | "commenterauthiconurl" | "commentauthoruserpic" | "assetthumbnailurl" | "asseturl" | "assetlabel"
        | "categorylabel_" | "entryexcerptmore" | "blogsignin" | "blogcclicenseimage_" | "entrytrackbackid" => String::new(),
        "setvar" => {
            if let Some(n) = attr(a, "name") {
                ctx.vars.borrow_mut().insert(n.to_string(), attr(a, "value").unwrap_or("").to_string());
            }
            String::new()
        }
        "include" => {
            if ctx.depth > 8 {
                return Some(String::new());
            }
            let n = attr(a, "module").or(attr(a, "widget")).unwrap_or("").to_lowercase();
            match d.modules.get(&n) {
                Some(nodes) => {
                    let mut c = ctx.clone();
                    c.depth += 1;
                    render_str(d, nodes, &c)
                }
                None => String::new(),
            }
        }
        // entrada
        "entrytitle" => titulo(d, &e?.title),
        "entrybody" | "entrycontent" => {
            let e = e?;
            let en_su_pagina = matches!(ctx.page, Page::Individual(p) if cur_entry(ctx) == Some(p));
            if e.more.is_empty() || (en_su_pagina && d.tpl_mas.get()) || (!en_su_pagina && d.tpl_ext.get()) {
                e.html.clone()
            } else if en_su_pagina {
                // plantilla sin <MTEntryMore>: el texto completo
                format!("{}<a id=\"more\"></a>{}", e.html, e.more)
            } else {
                // plantilla sin «Continúa leyendo»: se añade el enlace
                format!("{}<p class=\"zl-seguir\"><a href=\"{}#more\">Seguir leyendo…</a></p>", e.html, e.url)
            }
        }
        "entrymore" => e?.more.clone(),
        "entryexcerpt" => {
            let words: usize = attr(a, "words").and_then(|w| w.parse().ok()).unwrap_or(40);
            let txt = ammonia::Builder::empty().clean(&e?.html).to_string();
            let w: Vec<&str> = txt.split_whitespace().collect();
            let mut s = w.iter().take(words).copied().collect::<Vec<_>>().join(" ");
            if w.len() > words {
                s.push_str("...");
            }
            s
        }
        "entrydate" | "entrycreateddate" | "entrymodifieddate" => date_fmt(e?.date),
        "entryid" => {
            let id = e?.out_id;
            if truthy(a, "pad") { format!("{id:06}") } else { id.to_string() }
        }
        "entrypermalink" | "entrylink" => e?.url.clone(),
        "entrybasename" => e?.slug.clone(),
        "entryauthor" | "entryauthordisplayname" | "entryauthornickname" | "entryauthorusername" | "entryauthorlink" | "authordisplayname" | "authorname" => render::escape(&e.map(|x| x.author.clone()).unwrap_or_default()),
        "entrycommentcount" => d.comments.get(&e?.id).map(|v| v.len()).unwrap_or(0).to_string(),
        "entryblogname" => titulo(d, &d.blog.title),
        "entryblogurl" => format!("{}/", d.blog_url),
        // comentario
        "commentbody" => cmt(d, ctx)?.html.clone(),
        "commentauthor" => render::escape(&cmt(d, ctx)?.author),
        "commentauthorlink" => {
            let c = cmt(d, ctx)?;
            if c.url.is_empty() {
                render::escape(&c.author)
            } else {
                format!("<a href=\"{}\" rel=\"nofollow ugc noopener\">{}</a>", render::escape(&c.url), render::escape(&c.author))
            }
        }
        "commentdate" => date_fmt(cmt(d, ctx)?.date),
        "commentid" => cmt(d, ctx)?.id.to_string(),
        "commenturl" => render::escape(&cmt(d, ctx)?.url),
        "commententryid" => ctx.comment.map(|(i, _)| d.entries[i].out_id.to_string())?,
        "commentordernumber" => (ctx.cpos.0 + 1).to_string(),
        "ifcommentsaccepted" | "ifcommentsactive" | "ifcommentsallowed" => "1".into(),
        "ifpingsaccepted" | "ifpingsactive" | "ifregistrationallowed" => String::new(),
        "commentlink" => {
            let (i, _) = ctx.comment?;
            format!("{}#comment-{}", d.entries[i].url, cmt(d, ctx)?.id)
        }
        "entryatomid" => {
            let e = e?;
            format!("tag:{},{}:/{}", d.blog_url.split("://").nth(1).unwrap_or(""), e.date.year(), e.out_id)
        }
        "adminscript" | "atomscript" | "xmlrpcscript" | "captchafields" | "commentreplytolink" | "httpcontenttype" | "templatecreatedon"
        | "usersessioncookiedomain" | "usersessioncookiename" | "usersessioncookiepath" | "usersessioncookietimeout" | "entryauthoremail" => String::new(),
        // archivo
        "archivetitle" => {
            if let Some(i) = ctx.arch_entry {
                titulo(d, &d.entries[i].title)
            } else if let Some((y, m)) = ctx.month {
                fmt_date(NaiveDate::from_ymd_opt(y, m, 1)?.and_hms_opt(0, 0, 0)?, "%B %Y", es)
            } else if let Some(c) = ctx.category {
                render::escape(&d.cats[c].label)
            } else {
                titulo(d, &d.blog.title)
            }
        }
        "archivelink" | "archiveurl" => {
            if let Some(i) = ctx.arch_entry {
                d.entries[i].url.clone()
            } else if let Some((y, m)) = ctx.month {
                enlace_archivo(d, &monthly_path(d, y, m))
            } else if let Some(c) = ctx.category {
                enlace_archivo(d, &category_path(d, c))
            } else {
                format!("{}/", d.blog_url)
            }
        }
        "archivecount" => match (ctx.month, ctx.category) {
            (Some(k), _) => d.by_month.get(&k).map(|v| v.len()).unwrap_or(0).to_string(),
            (None, Some(c)) => d.cats[c].entries.len().to_string(),
            _ => "0".into(),
        },
        "archivedate" => date_fmt(ref_date(d, ctx)),
        "archivetype" | "archivetypelabel" => match ctx.page {
            Page::Monthly(..) => "Monthly".into(),
            Page::Individual(_) => "Individual".into(),
            Page::Index => "Index".into(),
            Page::Category(_) => "Category".into(),
        },
        // calendario
        "calendarday" => ctx.day.map(|x| x.day().to_string())?,
        "calendarcellnumber" => (ctx.cal_cell + 1).to_string(),
        "calendardate" => date_fmt(ctx.day?.and_hms_opt(0, 0, 0)?),
        _ => {
            unknown(d, name);
            String::new()
        }
    })
}

fn cmt<'a>(d: &'a Data, ctx: &Ctx) -> Option<&'a Cmt> {
    let (i, j) = ctx.comment?;
    d.comments.get(&d.entries[i].id)?.get(j)
}

fn modifiers(mut v: String, a: &Attrs) -> String {
    if a.is_empty() {
        return v;
    }
    if v.is_empty() {
        if let Some(def) = attr(a, "default") {
            v = def.to_string();
        }
    }
    if truthy(a, "remove_html") {
        v = ammonia::Builder::empty().clean(&v).to_string().replace("&amp;", "&").replace("&nbsp;", " ");
    }
    if truthy(a, "decode_html") {
        v = v.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&amp;", "&");
    }
    if let Some(n) = attr(a, "words").and_then(|x| x.parse::<usize>().ok()) {
        v = v.split_whitespace().take(n).collect::<Vec<_>>().join(" ");
    }
    if let Some(n) = attr(a, "trim_to").and_then(|x| x.parse::<usize>().ok()) {
        v = v.chars().take(n).collect();
    }
    if truthy(a, "lower_case") {
        v = v.to_lowercase();
    }
    if truthy(a, "upper_case") {
        v = v.to_uppercase();
    }
    if truthy(a, "dirify") {
        v = render::slugify(&v).replace('-', "_");
    }
    if truthy(a, "strip_linefeeds") {
        v = v.replace(['\n', '\r'], "");
    }
    if truthy(a, "encode_html") || truthy(a, "encode_xml") {
        v = render::escape(&v.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\""));
    }
    if truthy(a, "encode_js") {
        v = v.replace('\\', "\\\\").replace('\'', "\\'").replace('"', "\\\"").replace('\n', "\\n");
    }
    if truthy(a, "encode_url") {
        v = v.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    }
    v
}

// ------------------------------------------------------------ bloques

fn entries_for(d: &Data, a: &Attrs, ctx: &Ctx) -> Vec<usize> {
    if attr(a, "tag").is_some() || attr(a, "tags").is_some() {
        return Vec::new(); // aún no hay etiquetas
    }
    // categoría: la indicada (category="A" o categories="A OR B"), la de la página o la del bucle
    let por_nombre = attr(a, "category").or(attr(a, "categories")).map(|l| {
        let nombres: Vec<String> = l.split(" OR ").flat_map(|x| x.split(" or ")).map(|x| x.trim().to_lowercase()).collect();
        (0..d.cats.len()).filter(|&c| nombres.contains(&d.cats[c].label.to_lowercase())).collect::<Vec<_>>()
    });
    if truthy(a, "paginar") {
        let todas: Vec<usize> = match (por_nombre, ctx.category) {
            (Some(cs), _) => {
                let mut v: Vec<usize> = cs.iter().flat_map(|&c| d.cats[c].entries.iter().copied()).collect();
                v.sort();
                v.dedup();
                v
            }
            (None, Some(c)) => d.cats[c].entries.clone(),
            _ => (0..d.entries.len()).collect(),
        };
        let n = attr(a, "lastn").and_then(|x| x.parse().ok()).unwrap_or(if d.mt.entries_on_index > 0 { d.mt.entries_on_index as usize } else { 10 }).max(1);
        d.paginas.set(d.paginas.get().max(todas.len().div_ceil(n)));
        return todas.into_iter().skip((d.pagina.get() - 1) * n).take(n).collect();
    }
    let de_categoria = match (por_nombre, ctx.category) {
        (Some(cs), _) => Some(cs),
        (None, Some(c)) if ctx.cat_loop || attr(a, "lastn").is_none() => Some(vec![c]),
        _ => None,
    };
    if let Some(cs) = de_categoria {
        let mut v: Vec<usize> = cs.iter().flat_map(|&c| d.cats[c].entries.iter().copied()).collect();
        v.sort();
        v.dedup();
        let off: usize = attr(a, "offset").and_then(|x| x.parse().ok()).unwrap_or(0);
        let n: usize = attr(a, "lastn").and_then(|x| x.parse().ok()).unwrap_or(usize::MAX);
        let mut v: Vec<usize> = v.into_iter().skip(off).take(n).collect();
        if attr(a, "sort_order").is_some_and(|s| s.eq_ignore_ascii_case("ascend")) {
            v.reverse();
        }
        return v;
    }
    if let (true, Page::Individual(i), None) = (d.solo_entrada.get(), ctx.page, attr(a, "lastn")) {
        return vec![i];
    }
    let mut v: Vec<usize> = if let Some(day) = ctx.day {
        d.by_day.get(&day).cloned().unwrap_or_default()
    } else if let (true, Page::Index, Some(k), None) = (d.mt.enlaces_limpios, ctx.page, ctx.month, attr(a, "lastn")) {
        // <MTEntries> dentro de <MTArchiveList archive_type="Monthly">: las de ese mes. Solo en las
        // plantillas nuevas: las importadas siguen saliendo como siempre.
        d.by_month.get(&k).cloned().unwrap_or_default()
    } else if let (Page::Monthly(y, m), None) = (ctx.page, attr(a, "lastn")) {
        d.by_month.get(&(y, m)).cloned().unwrap_or_default()
    } else if let Some(n) = attr(a, "lastn").and_then(|x| x.parse::<usize>().ok()) {
        let off: usize = attr(a, "offset").and_then(|x| x.parse().ok()).unwrap_or(0);
        (0..d.entries.len()).skip(off).take(n).collect()
    } else {
        let days: i64 = attr(a, "days").and_then(|x| x.parse().ok()).unwrap_or(d.mt.days_on_index);
        if days > 0 {
            // días contados desde la última entrada (no desde hoy): un blog parado no se queda vacío
            let last = d.entries.first().map(|e| e.date).unwrap_or_else(db::now);
            let from = last - chrono::Duration::days(days);
            (0..d.entries.len()).filter(|&i| d.entries[i].date >= from).collect()
        } else {
            let n = if d.mt.entries_on_index > 0 { d.mt.entries_on_index as usize } else { 10 };
            (0..d.entries.len().min(n)).collect()
        }
    };
    let asc = attr(a, "sort_order").map(|s| s.eq_ignore_ascii_case("ascend")).unwrap_or(d.mt.sort_posts.eq_ignore_ascii_case("ascend") && ctx.day.is_none());
    v.sort();
    // en el calendario (un día) también cuenta lastn: <MTEntries lastn="1"> enlaza una sola entrada
    if ctx.day.is_some() {
        if let Some(n) = attr(a, "lastn").and_then(|x| x.parse::<usize>().ok()) {
            v.truncate(n);
        }
    }
    if asc {
        v.reverse();
    }
    v
}

fn block(d: &Data, name: &str, a: &Attrs, body: &[Node], else_body: &[Node], ctx: &Ctx, out: &mut String) {
    let cond = |b: bool, out: &mut String| render(d, if b { body } else { else_body }, ctx, out);
    match name {
        "entries" => {
            let list = Rc::new(entries_for(d, a, ctx));
            if list.is_empty() {
                render(d, else_body, ctx, out);
            }
            for (pos, &i) in list.iter().enumerate() {
                let mut c = ctx.clone();
                c.entry = Some(i);
                c.arch_entry = None;
                c.list = Some(list.clone());
                c.pos = pos;
                render(d, body, &c, out);
            }
        }
        "dateheader" | "datefooter" => {
            let (Some(list), Some(i)) = (&ctx.list, ctx.entry) else { return };
            let day = d.entries[i].date.date();
            let show = if name == "dateheader" {
                ctx.pos == 0 || d.entries[list[ctx.pos - 1]].date.date() != day
            } else {
                ctx.pos + 1 == list.len() || d.entries[list[ctx.pos + 1]].date.date() != day
            };
            if show {
                render(d, body, ctx, out);
            }
        }
        "entryprevious" | "entrynext" => {
            let Some(i) = cur_entry(ctx) else { return };
            let j = if name == "entryprevious" { i.checked_add(1).filter(|&j| j < d.entries.len()) } else { i.checked_sub(1) };
            if let Some(j) = j {
                let mut c = ctx.clone();
                c.entry = Some(j);
                render(d, body, &c, out);
            }
        }
        "entryifallowpings" | "ifpingsactive" | "ifpingsallowed" | "blogifcclicense" | "ifregistrationallowed"
        | "ifallowcommenthtml" | "entryiftagged" | "iftagsearch" | "ifcommentparent" | "ifregistrationrequired" | "ifexternaluserregistrationallowed"
        | "ifcommenterregistrationallowed" | "ifnonempty_tags" | "ifisancestor" | "ifstraightsearch"
        | "ifdynamic" | "ifloggedin" | "ifcommentsmoderated" | "ifneedemail" | "blogifcommentsmoderated" | "iftypekeytoken" | "pageifnotvisible" => cond(false, out),
        "ifmoreresults" => cond(d.pagina.get() < d.paginas.get(), out),
        "ifpreviousresults" => cond(d.pagina.get() > 1, out),
        "blogifcommentsopen" | "ifcommentsactive" | "ifcommentsallowed" | "ifcommentsaccepted" | "ifblog" => cond(true, out),
        "entryifallowcomments" => {
            let i = cur_entry(ctx);
            cond(i.map(|i| d.entries[i].comments_enabled || d.comments.contains_key(&d.entries[i].id)).unwrap_or(false), out)
        }
        "entryifcommentsopen" => cond(cur_entry(ctx).map(|i| d.entries[i].comments_enabled).unwrap_or(false), out),
        "ifarchivetypeenabled" => {
            let t = attr(a, "archive_type").or(attr(a, "type")).unwrap_or("");
            cond(t.eq_ignore_ascii_case("Individual") || t.eq_ignore_ascii_case("Monthly") || (t.eq_ignore_ascii_case("Category") && !d.cats.is_empty()), out)
        }
        "entryifextended" => cond(cur_entry(ctx).is_some_and(|i| !d.entries[i].more.is_empty()), out),
        "entryifcategory" | "ifcategory" => {
            let etiqueta = attr(a, "label").or(attr(a, "category")).or(attr(a, "name"));
            let ok = if name == "entryifcategory" {
                cur_entry(ctx).is_some_and(|i| match etiqueta {
                    Some(l) => d.entry_cats[i].iter().any(|&c| d.cats[c].label.eq_ignore_ascii_case(l)),
                    None => !d.entry_cats[i].is_empty(),
                })
            } else {
                match (etiqueta, ctx.category) {
                    (Some(l), Some(c)) => d.cats[c].label.eq_ignore_ascii_case(l),
                    (Some(l), None) => cur_entry(ctx).is_some_and(|i| d.entry_cats[i].iter().any(|&c| d.cats[c].label.eq_ignore_ascii_case(l))),
                    (None, c) => c.is_some(),
                }
            };
            cond(ok, out)
        }
        "ifarchivetype" => {
            let t = attr(a, "archive_type").or(attr(a, "type")).unwrap_or("").to_ascii_lowercase();
            let ok = match ctx.page {
                Page::Monthly(..) => t == "monthly",
                Page::Individual(_) => t == "individual",
                Page::Category(_) => t == "category",
                Page::Index => false,
            };
            cond(ok, out)
        }
        "ifnonempty" | "ifnonzero" => {
            let t = attr(a, "tag").unwrap_or("").to_ascii_lowercase().replace(':', "");
            let t = t.strip_prefix("mt").unwrap_or(&t).to_string();
            let v = func(d, &t, &Attrs::new(), ctx).unwrap_or_default();
            let ok = if name == "ifnonzero" { !v.trim().is_empty() && v.trim() != "0" } else { !v.trim().is_empty() };
            cond(ok, out)
        }
        "if" | "unless" => {
            let v = if let Some(n) = attr(a, "name").or(attr(a, "var")) {
                let v = ctx.vars.borrow().get(n).cloned();
                v.unwrap_or_else(|| default_var(d, n))
            } else if let Some(t) = attr(a, "tag") {
                let t = t.to_ascii_lowercase().replace(':', "");
                func(d, t.strip_prefix("mt").unwrap_or(&t), &Attrs::new(), ctx).unwrap_or_default()
            } else {
                String::new()
            };
            let mut ok = if let Some(x) = attr(a, "eq") {
                v == x
            } else if let Some(x) = attr(a, "ne") {
                v != x
            } else {
                !v.is_empty() && v != "0"
            };
            if name == "unless" {
                ok = !ok;
            }
            cond(ok, out)
        }
        "widgetset" => {
            if let Some(v) = func(d, "widgetset", a, ctx) {
                out.push_str(&v);
            }
        }
        "categories" | "toplevelcategories" => {
            let mostrar_vacias = truthy(a, "show_empty");
            let lista: Vec<usize> = (0..d.cats.len()).filter(|&c| mostrar_vacias || !d.cats[c].entries.is_empty()).collect();
            let total = lista.len();
            for (pos, c) in lista.into_iter().enumerate() {
                let mut x = ctx.clone();
                x.category = Some(c);
                x.cat_loop = true;
                x.cpos = (pos, total);
                render(d, body, &x, out);
            }
        }
        "entrycategories" => {
            let Some(i) = cur_entry(ctx) else { return };
            let glue = attr(a, "glue").unwrap_or("");
            for (pos, &c) in d.entry_cats[i].iter().enumerate() {
                if pos > 0 {
                    out.push_str(glue);
                }
                let mut x = ctx.clone();
                x.category = Some(c);
                x.cat_loop = true;
                render(d, body, &x, out);
            }
        }
        "else" | "ignore" | "widgetmanager" | "subcategories" | "subcatsrecurse"
        | "pages" | "folders" | "toplevelfolders" | "tags" | "entrytags" | "assets" | "entryassets" | "pings"
        | "pingsentry" | "commentreplies" | "authors" | "entryauthorlinkif" | "blogs" | "otherblog" | "multiblog" => {}
        "setvarblock" => {
            if let Some(n) = attr(a, "name").or(attr(a, "var")) {
                let v = render_str(d, body, ctx);
                ctx.vars.borrow_mut().insert(n.to_string(), v);
            }
        }
        "comments" if cur_entry(ctx).is_none() => {
            // fuera de una entrada: los últimos comentarios de todo el blog (widget "Recent Comments")
            let n: usize = attr(a, "lastn").and_then(|x| x.parse().ok()).unwrap_or(10);
            let list: Vec<(usize, usize)> = d.recent_comments.iter().copied().take(n).collect();
            if list.is_empty() {
                render(d, else_body, ctx, out);
            }
            let total = list.len();
            for (pos, ij) in list.into_iter().enumerate() {
                let mut c = ctx.clone();
                c.comment = Some(ij);
                c.cpos = (pos, total);
                render(d, body, &c, out);
            }
        }
        "commententry" => {
            if let Some((i, _)) = ctx.comment {
                let mut c = ctx.clone();
                c.entry = Some(i);
                render(d, body, &c, out);
            }
        }
        "comments" => {
            let Some(i) = cur_entry(ctx) else { return };
            if matches!(ctx.page, Page::Individual(p) if p == i) {
                d.comentarios_vistos.set(true);
            }
            let list = d.comments.get(&d.entries[i].id).map(|v| v.len()).unwrap_or(0);
            let mut idx: Vec<usize> = (0..list).collect();
            let desc = attr(a, "sort_order").map(|s| s.eq_ignore_ascii_case("descend")).unwrap_or(d.mt.sort_comments.eq_ignore_ascii_case("descend"));
            if desc {
                idx.reverse();
            }
            if let Some(n) = attr(a, "lastn").and_then(|x| x.parse::<usize>().ok()) {
                idx.truncate(n);
            }
            if idx.is_empty() {
                render(d, else_body, ctx, out);
            }
            let total = idx.len();
            for (pos, j) in idx.into_iter().enumerate() {
                let mut c = ctx.clone();
                c.comment = Some((i, j));
                c.cpos = (pos, total);
                render(d, body, &c, out);
            }
        }
        "commentsheader" => {
            if ctx.comment.is_some() && ctx.cpos.0 == 0 {
                render(d, body, ctx, out)
            }
        }
        "commentsfooter" => {
            if ctx.comment.is_some() && ctx.cpos.0 + 1 == ctx.cpos.1 {
                render(d, body, ctx, out)
            }
        }
        "archivelist" => {
            let t = attr(a, "archive_type").or(attr(a, "type")).unwrap_or("Monthly").to_ascii_lowercase();
            let n: usize = attr(a, "lastn").and_then(|x| x.parse().ok()).unwrap_or(usize::MAX);
            let asc = attr(a, "sort_order").map(|s| s.eq_ignore_ascii_case("ascend")).unwrap_or(false);
            match t.as_str() {
                "monthly" => {
                    let mut ms: Vec<(i32, u32)> = d.months.iter().copied().take(n).collect();
                    if asc {
                        ms.reverse();
                    }
                    let total = ms.len();
                    for (pos, m) in ms.into_iter().enumerate() {
                        let mut c = ctx.clone();
                        c.month = Some(m);
                        c.arch_entry = None;
                        c.entry = None;
                        c.cpos = (pos, total);
                        render(d, body, &c, out);
                    }
                }
                "category" => {
                    let lista: Vec<usize> = (0..d.cats.len()).filter(|&c| !d.cats[c].entries.is_empty()).take(n).collect();
                    let total = lista.len();
                    for (pos, c) in lista.into_iter().enumerate() {
                        let mut x = ctx.clone();
                        x.category = Some(c);
                        x.month = None;
                        x.arch_entry = None;
                        x.entry = None;
                        x.cpos = (pos, total);
                        render(d, body, &x, out);
                    }
                }
                "individual" => {
                    let mut es: Vec<usize> = (0..d.entries.len()).take(n).collect();
                    if asc {
                        es.reverse();
                    }
                    let total = es.len();
                    for (pos, i) in es.into_iter().enumerate() {
                        let mut c = ctx.clone();
                        c.arch_entry = Some(i);
                        c.entry = Some(i);
                        c.month = None;
                        c.cpos = (pos, total);
                        render(d, body, &c, out);
                    }
                }
                _ => {}
            }
        }
        "archivelistheader" => {
            if ctx.cpos.0 == 0 {
                render(d, body, ctx, out)
            }
        }
        "archivelistfooter" => {
            if ctx.cpos.0 + 1 == ctx.cpos.1 {
                render(d, body, ctx, out)
            }
        }
        "archiveprevious" | "archivenext" => {
            let cur = match ctx.page {
                Page::Monthly(y, m) => Some((y, m)),
                Page::Individual(i) => Some((d.entries[i].date.year(), d.entries[i].date.month())),
                Page::Index | Page::Category(_) => None,
            };
            let Some(cur) = cur else { return };
            let Some(p) = d.months.iter().position(|&m| m == cur) else { return };
            let target = if name == "archiveprevious" { d.months.get(p + 1) } else { p.checked_sub(1).and_then(|q| d.months.get(q)) };
            if let Some(&m) = target {
                let mut c = ctx.clone();
                c.month = Some(m);
                c.arch_entry = None;
                render(d, body, &c, out);
            }
        }
        "calendar" => {
            let rd = ref_date(d, ctx);
            let (y, m) = match attr(a, "month") {
                Some(s) if s.len() == 6 && s.chars().all(|c| c.is_ascii_digit()) => (s[..4].parse().unwrap_or(rd.year()), s[4..].parse().unwrap_or(rd.month())),
                Some("last") => {
                    let p = NaiveDate::from_ymd_opt(rd.year(), rd.month(), 1).unwrap() - chrono::Duration::days(1);
                    (p.year(), p.month())
                }
                _ => (rd.year(), rd.month()),
            };
            let Some(first) = NaiveDate::from_ymd_opt(y, m, 1) else { return };
            let lead = first.weekday().num_days_from_sunday() as usize;
            let days = (1..=31).take_while(|&dd| NaiveDate::from_ymd_opt(y, m, dd).is_some()).count();
            let cells = (lead + days).div_ceil(7) * 7;
            for cell in 0..cells {
                let mut c = ctx.clone();
                c.cal_cell = cell;
                c.day = if cell >= lead && cell < lead + days { NaiveDate::from_ymd_opt(y, m, (cell - lead + 1) as u32) } else { None };
                c.month = Some((y, m));
                c.entry = None;
                c.list = None;
                render(d, body, &c, out);
            }
        }
        "calendarweekheader" => {
            if ctx.cal_cell % 7 == 0 {
                render(d, body, ctx, out)
            }
        }
        "calendarweekfooter" => {
            if ctx.cal_cell % 7 == 6 {
                render(d, body, ctx, out)
            }
        }
        "calendarifblank" => cond(ctx.day.is_none(), out),
        "calendarifentries" => cond(ctx.day.map(|x| d.by_day.contains_key(&x)).unwrap_or(false), out),
        "calendarifnoentries" => cond(ctx.day.map(|x| !d.by_day.contains_key(&x)).unwrap_or(false), out),
        "calendariftoday" => cond(false, out),
        _ => {
            unknown(d, name);
        }
    }
}

// ------------------------------------------------------------ seguridad del resultado

/// Quita lo ejecutable de una página generada con plantilla del autor: <script>, iframes de
/// fuera, objetos (flash), atributos on* y enlaces javascript:. Los iframes del propio blog
/// (p. ej. la portada de Penteo carga contenido.html) se conservan.
pub fn sanitize_html_output(html: &str) -> String {
    use std::sync::OnceLock;
    static RES: OnceLock<Vec<(regex::Regex, &'static str)>> = OnceLock::new();
    let res = RES.get_or_init(|| {
        vec![
            (regex::Regex::new(r"(?is)<script\b.*?</script\s*>").unwrap(), ""),
            (regex::Regex::new(r"(?is)<script\b[^>]*/?>").unwrap(), ""),
            (regex::Regex::new(r"(?is)<noscript\b.*?</noscript\s*>").unwrap(), ""),
            (regex::Regex::new(r"(?is)<(object|applet)\b.*?</(object|applet)\s*>").unwrap(), ""),
            (regex::Regex::new(r"(?is)<(embed|param|base)\b[^>]*>").unwrap(), ""),
            (regex::Regex::new(r#"(?is)\s+on[a-z]+\s*=\s*("[^"]*"|'[^']*'|[^\s>]+)"#).unwrap(), ""),
            (regex::Regex::new(r#"(?i)(href|src|action)\s*=\s*(["']?)\s*(javascript|vbscript|data):[^"'>\s]*"#).unwrap(), "$1=$2#"),
        ]
    });
    let mut s = html.to_string();
    for (re, rep) in res {
        s = re.replace_all(&s, *rep).to_string();
    }
    // iframes: solo los que apuntan al propio blog (rutas relativas o *.zonalibre.org)
    static IFR: OnceLock<(regex::Regex, regex::Regex)> = OnceLock::new();
    let (ifr, src) = IFR.get_or_init(|| {
        (
            regex::Regex::new(r#"(?is)<iframe\b[^>]*>.*?</iframe\s*>|<iframe\b[^>]*/?>"#).unwrap(),
            regex::Regex::new(r#"(?is)\bsrc\s*=\s*["']?([^"'\s>]+)"#).unwrap(),
        )
    });
    if !s.to_ascii_lowercase().contains("<iframe") {
        return s;
    }
    ifr.replace_all(&s, |c: &regex::Captures| {
        let tag = c.get(0).unwrap().as_str();
        // vídeos de YouTube y Vimeo: reescritos por zonalibre
        if let Some(v) = src.captures(tag).and_then(|m| render::video_incrustado(m.get(1).unwrap().as_str())) {
            return v;
        }
        let ok = src.captures(tag).map(|m| {
            let u = m.get(1).unwrap().as_str().to_ascii_lowercase();
            !u.contains("://") && !u.starts_with("//") || u.starts_with("https://") && host_is_zonalibre(&u) || u.starts_with("http://") && host_is_zonalibre(&u)
        });
        if ok == Some(true) { tag.to_string() } else { String::new() }
    })
    .to_string()
}

fn host_is_zonalibre(url: &str) -> bool {
    let rest = url.split("://").nth(1).unwrap_or("");
    let host = rest.split(['/', '?', '#', ':']).next().unwrap_or("");
    host == "zonalibre.org" || host.ends_with(".zonalibre.org")
}

fn sanitize_css_output(css: &str) -> String {
    let mut s = css.to_string();
    for bad in ["expression(", "javascript:", "behavior:", "-moz-binding", "vbscript:"] {
        while let Some(i) = s.to_ascii_lowercase().find(bad) {
            s.replace_range(i..i + bad.len(), "");
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fechas_mt() {
        let d = NaiveDate::from_ymd_opt(2011, 11, 21).unwrap().and_hms_opt(23, 45, 0).unwrap();
        assert_eq!(fmt_date(d, "%x", true), "21 de Noviembre 2011");
        assert_eq!(fmt_date(d, "%B %Y", true), "Noviembre 2011");
        assert_eq!(fmt_date(d, "%x", false), "November 21, 2011");
        assert_eq!(fmt_date(d, "%X", false), "11:45 PM");
        assert_eq!(fmt_date(d, "%A %d/%m/%y", true), "Lunes 21/11/11");
    }

    #[test]
    fn rutas_de_archivo() {
        let d = NaiveDate::from_ymd_opt(2005, 8, 14).unwrap().and_hms_opt(0, 0, 0).unwrap();
        assert_eq!(file_tpl("%y_%m%x", d, 0, "", "html"), "2005_08.html");
        assert_eq!(file_tpl("%e%x", d, 123, "", "php"), "000123.php");
        assert_eq!(file_tpl("%y/%m/%i", d, 0, "", "html"), "2005/08/index.html");
        assert_eq!(file_tpl("cat_<MTCategoryLabel dirify=\"1\">%x", d, 0, "", "html"), "cat_.html");
    }

    #[test]
    fn enlaces_php_a_html() {
        let mut out = vec![
            ("/index.html".to_string(), r#"<a href="archivos.php">a</a> <a href="https://b.zonalibre.org/archives/001.php#c">e</a> <a href="http://otro.com/x.php">o</a> <a href="/nada.php">n</a> <a href='archives/001.php?x=1'>q</a>"#.to_string()),
            ("/archivos.html".to_string(), String::new()),
            ("/archives/001.html".to_string(), r#"<a href="../index.php">i</a>"#.to_string()),
        ];
        enlaces_sin_php("https://b.zonalibre.org", &mut out);
        assert_eq!(out[0].1, r#"<a href="archivos.html">a</a> <a href="https://b.zonalibre.org/archives/001.html#c">e</a> <a href="http://otro.com/x.php">o</a> <a href="/nada.php">n</a> <a href='archives/001.html?x=1'>q</a>"#);
        assert_eq!(out[2].1, r#"<a href="../index.html">i</a>"#);
        assert_eq!(crate::generator::sin_php("/archives/025148.php"), "/archives/025148.html");
        assert_eq!(crate::generator::sin_php("/a.PHP"), "/a.html");
        assert_eq!(crate::generator::sin_php("/a.html"), "/a.html");
    }

    #[test]
    fn formularios_de_comentarios() {
        let entrada = |id: i64| match id {
            100 => Some((1, true)),
            200 => Some((2, false)),
            _ => None,
        };
        let f = |id: i64| format!(r#"<form method="post" action="https://panel.x/mt-comments.cgi"><input type="hidden" name="entry_id" value="{id}"><textarea name="text"></textarea></form>"#);
        let abierta = formularios_comentarios("https://panel.x", entrada, &format!("<div>{}</div>", f(100)));
        assert_eq!(abierta, r#"<div><p class="zl-comentar"><a href="https://panel.x/comentar/1" rel="nofollow">Escribe un comentario</a></p></div>"#);
        assert_eq!(formularios_comentarios("https://panel.x", entrada, &format!("<div>{}</div>", f(200))), "<div></div>");
        assert_eq!(formularios_comentarios("https://panel.x", entrada, &f(999)), "");
        let buscar = r#"<form action="/buscar"><input name="q"></form>"#;
        assert_eq!(formularios_comentarios("https://panel.x", entrada, buscar), buscar);
        // sin </form>
        let sin_cierre = formularios_comentarios("https://panel.x", entrada, r#"<form action="mt-comments.cgi" method="post"><input name="entry_id" value="100"><textarea></textarea>"#);
        assert!(sin_cierre.starts_with(r#"<p class="zl-comentar"><a href="https://panel.x/comentar/1""#));
        assert!(sin_cierre.contains(r##"<form hidden style="display:none" action="#">"##) && !sin_cierre.contains("mt-comments"));
    }

    #[test]
    fn plantillas_nuevas_sin_salidas() {
        let h = sin_salidas(r#"<meta http-equiv="refresh" content="0;url=//x"><form action="https://evil.com/a"><input type=password name=p><button formaction='//evil.com'>x</button></form><form action="/buscar"><form action="https://panel.zonalibre.org/mt-search.cgi"><form action="javas&#99;ript:x()">"#);
        assert!(!h.contains("refresh") && !h.contains("password") && !h.contains("evil") && !h.contains("javas"));
        assert!(h.contains("<form action=\"/buscar\">") && h.contains("panel.zonalibre.org/mt-search.cgi"));
    }

    #[test]
    fn marca_solo_lo_escrito_en_la_plantilla() {
        assert_eq!(marcar_js("<Script src=a></script><iframe>", &Some("m".into())), "<Script data-zl-ok=\"m\" src=a></script><iframe data-zl-ok=\"m\">");
        assert_eq!(marcar_js("<script>", &None), "<script>");
    }

    #[test]
    fn limpia_lo_ejecutable() {
        let h = sanitize_html_output(r#"<p onclick="x()">a</p><script>alert(1)</script><script src="https://evil/x.js"></script><a href="javascript:alert(1)">b</a><iframe src="contenido.html"></iframe><iframe src="https://evil.com/x"></iframe><embed src="x.swf"><object data="x"><param name="a"></object>"#);
        assert!(!h.contains("script"));
        assert!(!h.contains("onclick"));
        assert!(!h.contains("javascript"));
        assert!(h.contains(r#"<iframe src="contenido.html">"#));
        assert!(!h.contains("evil.com"));
        assert!(!h.contains("embed") && !h.contains("object"));
    }
}
