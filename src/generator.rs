//! Genera cada blog como ficheros HTML estáticos en <sites_dir>/<nombre>/.
//!
//! Se reconstruye el blog entero en una carpeta temporal y luego se cambia por la
//! anterior, así nunca se sirve un blog a medio generar y lo que se borra desaparece.

use crate::config::Config;
use crate::db::{self, Blog, Post};
use crate::render;
use crate::themes::{self, Settings};
use anyhow::{bail, Context, Result};
use minijinja::{context, value::Serde, Environment};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;
use tokio::sync::Mutex;

/// Un build a la vez por blog (blogs distintos se generan en paralelo).
fn candado(blog_id: i64) -> std::sync::Arc<Mutex<()>> {
    static CANDADOS: OnceLock<std::sync::Mutex<HashMap<i64, std::sync::Arc<Mutex<()>>>>> = OnceLock::new();
    CANDADOS.get_or_init(Default::default).lock().unwrap().entry(blog_id).or_default().clone()
}

/// Al regenerar todos los blogs la portada se hace una vez al final, no tras cada blog
pub static SIN_PORTADA: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn env() -> &'static Environment<'static> {
    static ENV: OnceLock<Environment<'static>> = OnceLock::new();
    ENV.get_or_init(|| {
        let mut e = Environment::new();
        e.set_formatter(crate::render::template_formatter);
        // títulos con etiquetas de formato (<b>, <u>...): se aplican en la página y se quitan en <title>
        e.add_filter("titulo", |s: String| minijinja::Value::from_safe_string(crate::render::titulo_html(&s)));
        e.add_filter("sin_html", |s: String| crate::render::sin_etiquetas(&s));
        e.add_template("base.html", include_str!("../templates/blog/base.html")).unwrap();
        e.add_template("index.html", include_str!("../templates/blog/index.html")).unwrap();
        e.add_template("post.html", include_str!("../templates/blog/post.html")).unwrap();
        e.add_template("archive.html", include_str!("../templates/blog/archive.html")).unwrap();
        e.add_template("404.html", include_str!("../templates/blog/404.html")).unwrap();
        e.add_template("galeria-estilo.html", include_str!("../templates/blog/galeria-estilo.html")).unwrap();
        e.add_template("galeria.html", include_str!("../templates/blog/galeria.html")).unwrap();
        e.add_template("galerias.html", include_str!("../templates/blog/galerias.html")).unwrap();
        e
    })
}

const MESES: [&str; 12] = [
    "enero", "febrero", "marzo", "abril", "mayo", "junio", "julio", "agosto", "septiembre",
    "octubre", "noviembre", "diciembre",
];

pub fn fecha_larga(d: &chrono::NaiveDateTime) -> String {
    use chrono::Datelike;
    format!("{} de {} de {}", d.day(), MESES[d.month0() as usize], d.year())
}

/// Fecha compacta para listas (el archivo): «28 ene 2003»
pub fn fecha_corta(d: &chrono::NaiveDateTime) -> String {
    use chrono::Datelike;
    let mes: String = MESES[d.month0() as usize].chars().take(3).collect();
    format!("{} {mes} {}", d.day(), d.year())
}

/// Fecha para Atom: 2024-05-01T10:00:00Z
pub(crate) fn rfc3339(d: &chrono::NaiveDateTime) -> String {
    d.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// URL relativa del post dentro de su blog: la antigua si se importó, si no /AAAA/MM/slug.html
/// Las páginas son estáticas: lo que antes era .php se publica como .html (Apache redirige las URLs viejas)
pub fn sin_php(p: &str) -> String {
    match p.len().checked_sub(4) {
        Some(i) if p.is_char_boundary(i) && p[i..].eq_ignore_ascii_case(".php") => format!("{}.html", &p[..i]),
        _ => p.to_string(),
    }
}

pub fn post_path(p: &Post) -> String {
    ruta_entrada(&p.slug, p.published_at, p.legacy_path.as_deref())
}

/// Ruta de una entrada a partir de sus datos sueltos (ver `post_path`)
pub fn ruta_entrada(slug: &str, published_at: Option<chrono::NaiveDateTime>, legacy_path: Option<&str>) -> String {
    if let Some(lp) = legacy_path {
        if !lp.is_empty() {
            let lp = sin_php(lp);
            return if lp.starts_with('/') { lp } else { format!("/{lp}") };
        }
    }
    let (y, m) = published_at
        .map(|d| (d.format("%Y").to_string(), d.format("%m").to_string()))
        .unwrap_or_else(|| ("borrador".into(), "00".into()));
    format!("/{y}/{m}/{slug}.html")
}

/// Enlace a la intención web de X con el tuit ya escrito (título + enlace); gratis, sin API ni cuentas
pub fn enlace_compartir_x(titulo: &str, url: &str) -> String {
    let cod = |t: &str| {
        let mut o = String::new();
        for b in t.bytes() {
            if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                o.push(b as char);
            } else {
                o.push_str(&format!("%{b:02X}"));
            }
        }
        o
    };
    format!("https://x.com/intent/post?text={}&url={}", cod(titulo.trim()), cod(url))
}

/// Convierte una URL del blog en fichero dentro de `root`, rechazando "..", rutas absolutas raras, etc.
fn safe_file(root: &Path, url_path: &str) -> Result<PathBuf> {
    let mut rel = url_path.trim_start_matches('/').to_string();
    if rel.is_empty() || rel.ends_with('/') {
        rel.push_str("index.html");
    }
    let p = Path::new(&rel);
    for c in p.components() {
        if !matches!(c, Component::Normal(_)) {
            bail!("ruta no permitida: {url_path}");
        }
    }
    Ok(root.join(p))
}

/// Página que se queda en la dirección antigua de una entrada y lleva a la nueva.
fn pagina_mudada(url: &str, titulo: &str) -> String {
    let u = render::escape(url);
    let t = render::escape(&render::sin_etiquetas(titulo));
    let js = serde_json::to_string(url).unwrap_or_default().replace('<', "\\u003c");
    format!(
        "<!doctype html>\n<html lang=\"es\"><head><meta charset=\"utf-8\"><title>{t}</title>\n<link rel=\"canonical\" href=\"{u}\">\n<meta name=\"robots\" content=\"noindex\">\n<meta http-equiv=\"refresh\" content=\"0; url={u}\">\n<script>location.replace({js} + location.hash)</script>\n</head><body><p>Esta entrada ha cambiado de dirección: <a href=\"{u}\">{t}</a></p></body></html>\n"
    )
}

fn write(root: &Path, url_path: &str, content: &str) -> Result<()> {
    write_og(root, url_path, content, None)
}

/// Como `write`, y las páginas llevan además las etiquetas Open Graph del blog (ver og.rs)
fn write_og(root: &Path, url_path: &str, content: &str, og: Option<&crate::og::Blog>) -> Result<()> {
    let f = safe_file(root, url_path)?;
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d)?;
    }
    // las páginas llevan la baliza de visitas (ver visitas.rs); la 404 y las redirecciones no
    let pagina = (url_path.ends_with('/') || url_path.ends_with(".html") || url_path.ends_with(".htm")) && url_path != "/404.html";
    let content = if pagina && !content.contains("http-equiv=\"refresh\"") {
        let c = match og {
            Some(og) => og.en_pagina(url_path, content),
            None => content.to_string(),
        };
        let c = crate::visitas::con_baliza(&c, url_path);
        // «Editar / Borrar» para quien puede (lo decide el panel, ver web/editar.rs): igual para todos
        let c = match og {
            Some(og) => crate::web::editar::con_script(&c, &og.cfg.panel_url, &og.nombre, og.entradas.get(url_path).map(|e| e.id)),
            None => c,
        };
        std::borrow::Cow::Owned(c)
    } else {
        std::borrow::Cow::Borrowed(content)
    };
    std::fs::write(&f, content.as_bytes()).with_context(|| format!("escribiendo {}", f.display()))
}

#[derive(Serialize)]
struct PostView {
    id: i64,
    title: String,
    url: String,
    date: String,
    /// fecha compacta («28 ene 2003»), para el archivo
    fecha_corta: String,
    /// fecha en números («29/11/2026»), en la línea de fecha, autor, lectores y comentarios
    fecha_num: String,
    /// fecha ISO («2026-11-29») para <time datetime>
    fecha_iso: String,
    author: String,
    html: String,
    /// continuación («Seguir leyendo»): solo en la página de la entrada
    more_html: Option<String>,
    excerpt: String,
    /// primera imagen de la entrada (para la portada en tarjetas)
    imagen: String,
    /// la «imagen» es el póster de un vídeo (la tarjeta lleva «▶»)
    imagen_video: bool,
    /// estilo del <img> de la tarjeta que deja fuera las franjas negras de los bordes
    imagen_estilo: String,
    /// la «imagen» es el propio vídeo (no hay ffmpeg para hacer su póster): como antes, <video>
    video_crudo: bool,
    comments_enabled: bool,
    comment_count: i64,
    categorias: Vec<CatLink>,
}

#[derive(Serialize, Clone)]
struct CatLink {
    name: String,
    url: String,
    n: i64,
}

/// /categoria/<slug>/ (página de una categoría en los blogs con tema de zonalibre)
pub fn categoria_path(slug: &str) -> String {
    format!("/categoria/{slug}/")
}

#[derive(Serialize)]
struct CommentView {
    id: i64,
    name: String,
    url: String,
    date: String,
    html: String,
}

/// Imagen para la tarjeta de una entrada, de su HTML ya saneado (vacío si no hay): lo primero que
/// aparezca de una imagen, un vídeo subido (la tarjeta enseña su primer fotograma) o un vídeo de
/// YouTube incrustado (su miniatura).
fn primera_imagen(html: &str) -> String {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(r#"(?i)<(?:img|video)\b[^>]*?\ssrc\s*=\s*["']([^"']+)["']|<iframe\b[^>]*?\ssrc\s*=\s*["'](?:https?:)?//(?:www\.)?youtube(?:-nocookie)?\.com/embed/([A-Za-z0-9_-]{6,20})"#).unwrap()
    });
    for c in re.captures_iter(html) {
        if let Some(id) = c.get(2) {
            return format!("https://i.ytimg.com/vi/{}/hqdefault.jpg", id.as_str());
        }
        let src = c[1].replace("&amp;", "&");
        if !src.starts_with("data:") {
            return src;
        }
    }
    String::new()
}

/// Texto con entidades HTML (&amp;, &nbsp;, &#39;, &#x2019;...) → texto normal
pub(crate) fn sin_entidades(t: &str) -> String {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"&(#[0-9]{1,7}|#[xX][0-9a-fA-F]{1,6}|[a-zA-Z]{2,8});").unwrap());
    re.replace_all(t, |c: &regex::Captures| {
        let e = &c[1];
        let n = if let Some(h) = e.strip_prefix("#x").or_else(|| e.strip_prefix("#X")) {
            u32::from_str_radix(h, 16).ok()
        } else if let Some(d) = e.strip_prefix('#') {
            d.parse().ok()
        } else {
            match e {
                "amp" => Some(38), "lt" => Some(60), "gt" => Some(62), "quot" => Some(34), "apos" => Some(39),
                "nbsp" => Some(32), "hellip" => Some(0x2026), "mdash" => Some(0x2014), "ndash" => Some(0x2013),
                "laquo" => Some(0xab), "raquo" => Some(0xbb), "iexcl" => Some(0xa1), "iquest" => Some(0xbf),
                _ => None,
            }
        };
        n.and_then(char::from_u32).map(|ch| ch.to_string()).unwrap_or_else(|| c[0].to_string())
    })
    .into_owned()
}

/// ¿La imagen de la tarjeta es un vídeo subido? (por la extensión, sin el #t=… del final)
pub(crate) fn es_video(url: &str) -> bool {
    let sin = url.split(['#', '?']).next().unwrap_or("").to_ascii_lowercase();
    [".mp4", ".webm", ".mov", ".m4v", ".ogv"].iter().any(|e| sin.ends_with(e))
}

pub(crate) fn excerpt(html: &str) -> String {
    let text = ammonia::Builder::empty().clean(html).to_string();
    // ammonia devuelve entidades HTML; el título/descripción se vuelve a escapar en la plantilla
    let text = sin_entidades(&text);
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = text.chars().take(160).collect();
    if text.chars().count() > 160 {
        out.push('…');
    }
    out
}

/// Entradas publicadas, sus vistas para las plantillas y las categorías del blog
async fn preparar(db: &db::Db, blog: &Blog) -> Result<(Vec<Post>, Vec<PostView>, Vec<crate::categorias::Categoria>)> {
    let posts = db::published_posts(db, blog.id).await?;

    let authors: HashMap<i64, String> =
        sqlx::query_as::<_, (i64, String)>("SELECT u.id, u.display_name FROM users u JOIN blog_members m ON m.user_id = u.id WHERE m.blog_id = ?")
            .bind(blog.id)
            .fetch_all(db)
            .await?
            .into_iter()
            .collect();
    let counts: HashMap<i64, i64> = sqlx::query_as::<_, (i64, i64)>(
        "SELECT c.post_id, COUNT(*) FROM comments c JOIN posts p ON p.id = c.post_id
         WHERE p.blog_id = ? AND c.status = 'approved' GROUP BY c.post_id",
    )
    .bind(blog.id)
    .fetch_all(db)
    .await?
    .into_iter()
    .collect();

    let cats = crate::categorias::del_blog(db, blog.id).await?;
    let cats_de = crate::categorias::por_entrada(db, blog.id).await?;
    let enlace = |id: i64| cats.iter().find(|c| c.id == id).map(|c| CatLink { name: c.name.clone(), url: categoria_path(&c.slug), n: c.n });
    let views: Vec<PostView> = posts
        .iter()
        .map(|p| {
            let pd = p.published_at;
            PostView {
                id: p.id,
                title: p.title.clone(),
                url: post_path(p),
                date: p.published_at.as_ref().map(fecha_larga).unwrap_or_default(),
                fecha_corta: pd.as_ref().map(fecha_corta).unwrap_or_default(),
                fecha_num: pd.map(|d| d.format("%d/%m/%Y").to_string()).unwrap_or_default(),
                fecha_iso: pd.map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default(),
                author: p.author_id.and_then(|a| authors.get(&a).cloned()).unwrap_or_default(),
                html: p.body_html.clone(),
                more_html: p.body_more_html.clone().filter(|m| !m.trim().is_empty()),
                excerpt: excerpt(&p.body_html),
                imagen: primera_imagen(&p.body_html),
                imagen_video: es_video(&primera_imagen(&p.body_html)),
                imagen_estilo: String::new(),
                video_crudo: es_video(&primera_imagen(&p.body_html)),
                comments_enabled: db::comentarios_abiertos(&blog, p.comments_enabled, p.published_at),
                comment_count: *counts.get(&p.id).unwrap_or(&0),
                categorias: cats_de.get(&p.id).map(|v| v.iter().filter_map(|&c| enlace(c)).collect()).unwrap_or_default(),
            }
        })
        .collect();
    Ok((posts, views, cats))
}

/// Lo que comparten todas las páginas de un blog con tema de zonalibre
fn contexto_base(cfg: &Config, blog: &Blog, settings: &Settings, views: &[PostView], cats: &[crate::categorias::Categoria], css_version: &str) -> minijinja::Value {
    let about_html = if settings.about.trim().is_empty() {
        String::new()
    } else {
        render::post_html("markdown", &settings.about)
    };
    let recent: Vec<&PostView> = views.iter().take(8).collect();
    let home_url = format!("{}://www.{}", cfg.scheme, cfg.base_domain);
    context! {
        blog => Serde(blog),
        settings => Serde(settings),
        css_version => css_version,
        about_html => about_html,
        recent => Serde(recent),
        home_url => home_url,
        lateral => settings.lateral_pos(),
        categorias => Serde(cats.iter().filter(|c| c.n > 0).map(|c| CatLink { name: c.name.clone(), url: categoria_path(&c.slug), n: c.n }).collect::<Vec<_>>()),
    }
}

/// Vista previa de un aspecto sin publicarlo: los ficheros de la portada del blog con el diseño, tema,
/// ajustes y plantillas de `blog` y `plantillas` (que no tienen por qué ser los guardados).
/// - Temas de zonalibre: solo "/" con el CSS dentro y `<base>` al blog real (imágenes, enlaces).
/// - Plantillas de Movable Type: las plantillas índice (portada, hoja de estilo...), con las
///   direcciones del blog cambiadas por `url_vista`, para que la portada use la hoja de estilo de la vista.
/// `pagina`: "entrada" para ver la última entrada en vez de la portada (solo temas de zonalibre).
/// `oscuro`: enseñar los colores del modo oscuro (si el blog lo tiene activado).
pub async fn vista_previa(cfg: &Config, db: &db::Db, blog: &Blog, plantillas: Option<Vec<crate::mt::Tpl>>, url_vista: &str, pagina: &str, oscuro: bool) -> Result<Vec<(String, String)>> {
    let real = cfg.blog_url(&blog.name);
    if blog.design == "mt" {
        let files = {
            let data = crate::mt::load_con(cfg, db, blog, plantillas, Some(url_vista.to_string())).await?;
            crate::mt::render_indices(&data)
        };
        let rutas: Vec<String> = files.iter().map(|f| f.0.clone()).collect();
        let sin_esquema = real.split_once("://").map(|x| x.1).unwrap_or(&real).to_string();
        return Ok(files
            .into_iter()
            .map(|(p, mut c)| {
                // plantillas que escriben a mano la dirección del blog en vez de <$MTBlogURL$>
                for r in &rutas {
                    for pre in [format!("https://{sin_esquema}"), format!("http://{sin_esquema}")] {
                        c = c.replace(&format!("{pre}{r}"), &format!("{url_vista}{r}"));
                    }
                }
                if p.ends_with(".html") || p.ends_with(".htm") || p.ends_with('/') {
                    c = con_base(&c, "<base target=\"_blank\">");
                }
                (p, c)
            })
            .collect());
    }
    let (posts, mut views, cats) = preparar(db, blog).await?;
    let settings = Settings::parse(&blog.settings);
    // las tarjetas de la primera página, como en el blog (fotos reducidas, pósteres de los vídeos)
    let n = settings.per_page().min(views.len());
    let paginas: Vec<(String, String)> = posts.iter().take(n).map(|p| (post_path(p), p.body_html.clone())).filter(|(_, h)| h.contains("<video")).collect();
    let (c, nombre) = (cfg.clone(), blog.name.clone());
    let posteres = tokio::task::spawn_blocking(move || crate::og::posteres(&c, &nombre, &paginas)).await.unwrap_or_default();
    let resto = views.split_off(n);
    let mut views = con_tarjetas(cfg, &blog.name, &posteres, views).await;
    views.extend(resto);
    // las fuentes, del panel (las del blog no se pueden pedir desde otra dirección)
    let css = themes::blog_css_con(&blog.theme, &settings, &format!("{}/static/fuentes/", cfg.panel_url), Some(oscuro));
    let ctx = contexto_base(cfg, blog, &settings, &views, &cats, "vista");
    let per_page = settings.per_page();
    let html = match (pagina, posts.first(), views.first()) {
        ("entrada", Some(p), Some(v)) => {
            let comments: Vec<CommentView> = db::approved_comments(db, p.id)
                .await?
                .into_iter()
                .map(|c| CommentView { id: c.id, name: c.author_name, url: String::new(), date: fecha_larga(&c.created_at), html: render::comment_html(&c.body) })
                .collect();
            env().get_template("post.html")?.render(context! {
                ..ctx,
                ..context! { post => Serde(v), comments => Serde(comments), moderated => blog.moderate_comments == 1, comment_action => format!("{}/comentar/{}", cfg.panel_url, p.id) }
            })?
        }
        _ => {
            let primeras: Vec<&PostView> = views.iter().take(per_page).collect();
            env().get_template("index.html")?.render(context! {
                ..ctx,
                ..context! { posts => Serde(primeras), prev_url => None::<String>, next_url => (views.len() > per_page).then(|| "/pagina/2/".to_string()) }
            })?
        }
    };
    let html = html.replace("<link rel=\"stylesheet\" href=\"/estilo.css?v=vista\">", &format!("<style>{}</style>", css.replace("</", "<\\/")));
    Ok(vec![("/".into(), con_base(&html, &format!("<base href=\"{}/\" target=\"_blank\">", real.trim_end_matches('/'))))])
}

/// Mete `tag` justo después de <head> (o al principio si no hay)
fn con_base(html: &str, tag: &str) -> String {
    let bajo = html.to_ascii_lowercase();
    match bajo.find("<head").and_then(|i| bajo[i..].find('>').map(|j| i + j + 1)) {
        Some(p) => format!("{}{tag}{}", &html[..p], &html[p..]),
        None => format!("{tag}{html}"),
    }
}

/// Las etiquetas Open Graph del blog: título, resumen e imagen de cada entrada (la primera que
/// sirva, en copia reducida), y la imagen del resto de páginas (la cabecera o la de zonalibre).
async fn og_del_blog(cfg: &Config, blog: &Blog, settings: &Settings, posts: &[Post]) -> crate::og::Blog {
    use crate::og;
    // los pósteres de los vídeos (ffmpeg, la primera vez): para las tarjetas, el <video> y compartir
    let paginas: Vec<(String, String)> = posts
        .iter()
        .flat_map(|p| {
            let ruta = post_path(p);
            [(ruta.clone(), p.body_html.clone()), (ruta, p.body_more_html.clone().unwrap_or_default())]
        })
        .filter(|(_, h)| h.contains("<video") || h.contains("<VIDEO"))
        .collect();
    let (c, nombre) = (cfg.clone(), blog.name.clone());
    let posteres = tokio::task::spawn_blocking(move || og::posteres(&c, &nombre, &paginas)).await.unwrap_or_default();
    let mut pedidos: Vec<og::Pedido> = posts
        .iter()
        .map(|p| {
            let ruta = post_path(p);
            let candidatas = og::imagenes(&p.body_html)
                .into_iter()
                .filter_map(|(src, alt)| {
                    let o = if es_video(&src) {
                        og::origen_video(cfg, &blog.name, &ruta, &src).and_then(|r| posteres.get(&r)).map(|i| og::Origen::Hecha(i.clone()))
                    } else {
                        og::origen(cfg, &blog.name, &ruta, &src)
                    };
                    o.map(|o| (o, alt))
                })
                .collect();
            og::Pedido { clave: ruta, candidatas }
        })
        .collect();
    if !settings.cabecera_imagen.is_empty() {
        pedidos.push(og::Pedido { clave: String::new(), candidatas: vec![(og::Origen::Local { ruta: format!("/{}", settings.cabecera_imagen), www: false }, String::new())] });
    }
    let (c, nombre) = (cfg.clone(), blog.name.clone());
    let mut imagenes = tokio::task::spawn_blocking(move || og::resolver(&c, &nombre, pedidos)).await.unwrap_or_default();
    let titulo = render::sin_etiquetas(&blog.title);
    let imagen = match imagenes.remove("") {
        Some(mut i) => {
            i.alt = format!("Cabecera de {}", if titulo.trim().is_empty() { &blog.name } else { titulo.trim() });
            i
        }
        None => og::imagen_zl(cfg),
    };
    og::Blog {
        url: cfg.blog_url(&blog.name),
        titulo: if titulo.trim().is_empty() { blog.name.clone() } else { blog.title.clone() },
        descripcion: blog.description.clone(),
        imagen,
        entradas: posts
            .iter()
            .map(|p| {
                let ruta = post_path(p);
                let imagen = imagenes.remove(&ruta).map(|mut i| {
                    if i.alt.trim().is_empty() {
                        i.alt = render::sin_etiquetas(&p.title);
                    }
                    i
                });
                (ruta, og::Entrada { id: p.id, titulo: p.title.clone(), resumen: excerpt(&p.body_html), publicada: p.published_at.as_ref().map(rfc3339), imagen })
            })
            .collect(),
        posteres,
        cfg: cfg.clone(),
        nombre: blog.name.clone(),
    }
}

pub const SCROLL_JS: &str = include_str!("../templates/blog/scroll-continuo.js");

/// Ruta del JS de scroll continuo en el panel, con su versión (cambia con el contenido: sin cachés viejas)
fn scroll_js_ruta() -> String {
    let v = crate::auth::sha(SCROLL_JS);
    format!("/static/scroll-continuo.js?v={}", &v[..10])
}

/// ¿La página enlaza a la entrada anterior con rel="prev"? (lo que busca el JS en las plantillas de MT)
fn enlaza_anterior(html: &str) -> bool {
    let h = html.to_ascii_lowercase();
    h.contains("rel=\"prev") || h.contains("rel='prev") || h.contains("rel=prev")
}

/// El JS de scroll continuo al final del <body> de una entrada con plantilla de MT
fn con_script_mt(html: &str, js: &str) -> String {
    let etiqueta = format!("<script src=\"{js}\" data-modo=\"mt\" defer></script>");
    match html.to_ascii_lowercase().rfind("</body") {
        Some(p) => format!("{}{}{}", &html[..p], etiqueta, &html[p..]),
        None => format!("{html}{etiqueta}"),
    }
}

/// La imagen de cada tarjeta, la que se puede enseñar (ver `og::tarjeta`); sin ella, ninguna
async fn con_tarjetas(cfg: &Config, nombre: &str, posteres: &crate::og::Posteres, mut views: Vec<PostView>) -> Vec<PostView> {
    let (c, n, pos) = (cfg.clone(), nombre.to_string(), posteres.clone());
    let pares: Vec<(String, String)> = views.iter().map(|v| (v.url.clone(), v.imagen.clone())).collect();
    let nuevas = tokio::task::spawn_blocking(move || {
        pares.iter().map(|(url, src)| if src.is_empty() { None } else { crate::og::tarjeta(&c, &n, url, src, &pos) }).collect::<Vec<_>>()
    })
    .await;
    if let Ok(nuevas) = nuevas {
        for (v, n) in views.iter_mut().zip(nuevas) {
            // sin ffmpeg en el servidor no hay pósteres: el vídeo se queda como estaba
            if n.is_none() && v.video_crudo && !crate::poster::hay_ffmpeg() {
                continue;
            }
            v.video_crudo = false;
            v.imagen_video = n.as_ref().is_some_and(|x| x.1);
            v.imagen_estilo = n.as_ref().map(|x| x.2.clone()).unwrap_or_default();
            v.imagen = n.map(|x| x.0).unwrap_or_default();
        }
    }
    views
}

/// Regenera un blog completo.
pub async fn build_blog(cfg: &Config, db: &db::Db, blog_id: i64) -> Result<()> {
    let candado = candado(blog_id);
    let _guard = candado.lock().await;
    let blog = db::blog_by_id(db, blog_id).await?.context("blog no existe")?;
    let started = std::time::Instant::now();
    // tiempos por fase, para el log (saber dónde se va el tiempo al publicar)
    let mut fases: Vec<(&str, std::time::Duration)> = Vec::new();
    let mut marca = std::time::Instant::now();
    let mut fase = |n: &'static str, fases: &mut Vec<(&str, std::time::Duration)>| {
        fases.push((n, marca.elapsed()));
        marca = std::time::Instant::now();
    };
    let (posts, views, cats) = preparar(db, &blog).await?;
    fase("datos", &mut fases);
    let settings = Settings::parse(&blog.settings);
    let og = og_del_blog(cfg, &blog, &settings, &posts).await;
    fase("og", &mut fases);
    let views = con_tarjetas(cfg, &blog.name, &og.posteres, views).await;
    fase("tarjetas", &mut fases);
    let og = Some(&og);

    let root = cfg.sites_dir.join(&blog.name);
    let tmp = cfg.sites_dir.join(format!(".tmp-{}", blog.name));
    if tmp.exists() {
        std::fs::remove_dir_all(&tmp)?;
    }
    std::fs::create_dir_all(&tmp)?;
    // Cuarentena (blogs nuevos de cuentas nuevas, ver cuarentena.rs): noindex y enlaces de fuera con
    // nofollow ugc en todas sus páginas, y sin avisar al hub de feeds
    let cuarentena = crate::cuarentena::en_cuarentena(db, blog.id).await?;
    // con plantillas de MT los enlaces de quien comenta (<$MTCommentURL$>) pueden ir sin rel
    let urls_comentarios = if blog.design == "mt" && !cuarentena { crate::cuarentena::urls_de_comentarios(db, blog.id).await? } else { Default::default() };

    if blog.design == "mt" {
        // Plantilla propia de Movable Type (los datos del intérprete no cruzan ningún await)
        let (files, unknown) = {
            let data = crate::mt::load(cfg, db, &blog).await?;
            let files = crate::mt::render_all(&data);
            let unknown: Vec<String> = data.unknown.borrow().iter().cloned().collect();
            (files, unknown)
        };
        // scroll continuo en las entradas (las que enlazan a la anterior con rel="prev")
        let entradas: std::collections::HashSet<String> = if settings.scroll_continuo { posts.iter().map(post_path).collect() } else { Default::default() };
        let js = format!("{}{}", cfg.panel_url, scroll_js_ruta());
        for (path, content) in &files {
            let con_js;
            let content = if entradas.contains(path) && enlaza_anterior(content) {
                con_js = con_script_mt(content, &js);
                &con_js
            } else {
                content
            };
            let con_rel;
            let content = if !urls_comentarios.is_empty() && urls_comentarios.iter().any(|u| content.contains(u.as_str())) {
                con_rel = crate::cuarentena::con_nofollow(content, |u| urls_comentarios.contains(u.trim()));
                &con_rel
            } else {
                content
            };
            if let Err(e) = write_og(&tmp, path, content, og) {
                tracing::warn!("blog {}: no se escribe {path}: {e:#}", blog.name);
            }
        }
        if !unknown.is_empty() {
            tracing::debug!("blog {}: etiquetas MT sin soporte: {}", blog.name, unknown.join(", "));
        }
    } else {
    let css = themes::blog_css(&blog.theme, &settings);
    let css_version = &hex::encode(<sha2::Sha256 as sha2::Digest>::digest(css.as_bytes()))[..10];
    write(&tmp, "/estilo.css", &css)?;
    // las tipografías propias que usa (van con el blog: los lectores no se conectan a nadie más)
    for id in themes::fuentes_usadas(&blog.theme, &settings) {
        for f in themes::FICHEROS.iter().filter(|f| f.0 == id) {
            if let Some(b) = themes::fuente_bytes(f.2) {
                std::fs::create_dir_all(tmp.join("fuentes"))?;
                std::fs::write(tmp.join("fuentes").join(f.2), b)?;
            }
        }
    }

    let base_ctx = context! {
        // scroll continuo: el JS lo sirve el panel (la CSP de los blogs solo deja ese fichero)
        scroll_js => settings.scroll_continuo.then(|| format!("{}{}", cfg.panel_url, scroll_js_ruta())),
        // lectores de cada entrada: un hueco junto a la fecha que rellena este JS (ver web/lectores.rs)
        lectores_js => settings.lectores.then(|| format!("{}{}", cfg.panel_url, crate::web::lectores::js_ruta())),
        ..contexto_base(cfg, &blog, &settings, &views, &cats, css_version)
    };

    // Portada y paginación
    let per_page = settings.per_page();
    let pages: Vec<&[PostView]> = if views.is_empty() { vec![&[]] } else { views.chunks(per_page).collect() };
    let n = pages.len();
    let page_url = |i: usize| if i == 0 { "/".to_string() } else { format!("/pagina/{}/", i + 1) };
    for (i, chunk) in pages.iter().enumerate() {
        let html = env().get_template("index.html")?.render(context! {
            ..base_ctx.clone(),
            ..context! {
                posts => Serde(chunk),
                prev_url => if i > 0 { Some(page_url(i - 1)) } else { None },
                next_url => if i + 1 < n { Some(page_url(i + 1)) } else { None },
            }
        })?;
        write_og(&tmp, &page_url(i), &html, og)?;
    }

    // Una página por categoría (con sus páginas, como la portada)
    for c in cats.iter().filter(|c| c.n > 0) {
        let suyas: Vec<&PostView> = views.iter().filter(|v| v.categorias.iter().any(|x| x.name == c.name)).collect();
        let trozos: Vec<&[&PostView]> = suyas.chunks(per_page).collect();
        let base = categoria_path(&c.slug);
        let url = |i: usize| if i == 0 { base.clone() } else { format!("{base}pagina/{}/", i + 1) };
        for (i, chunk) in trozos.iter().enumerate() {
            let html = env().get_template("index.html")?.render(context! {
                ..base_ctx.clone(),
                ..context! {
                    posts => Serde(chunk), categoria => &c.name, categoria_desc => &c.description,
                    prev_url => if i > 0 { Some(url(i - 1)) } else { None },
                    next_url => if i + 1 < trozos.len() { Some(url(i + 1)) } else { None },
                }
            })?;
            write_og(&tmp, &url(i), &html, og)?;
        }
    }

    // Una página por entrada
    let post_tpl = env().get_template("post.html")?;
    for (i, (p, v)) in posts.iter().zip(views.iter()).enumerate() {
        // con scroll continuo, enlaces a la entrada anterior (más antigua) y la siguiente: sin JS se
        // navega con ellos y el JS va cargando debajo la anterior
        let vecina = |j: Option<usize>| j.and_then(|j| views.get(j)).filter(|_| settings.scroll_continuo).map(|w| context! { url => &w.url, title => &w.title });
        let comments: Vec<CommentView> = db::approved_comments(db, p.id)
            .await?
            .into_iter()
            .map(|c| CommentView {
                id: c.id,
                name: c.author_name,
                url: if c.author_url.starts_with("http://") || c.author_url.starts_with("https://") { c.author_url } else { String::new() },
                date: fecha_larga(&c.created_at),
                html: render::comment_html(&c.body),
            })
            .collect();
        let html = post_tpl.render(context! {
            ..base_ctx.clone(),
            ..context! {
                post => Serde(v),
                comments => Serde(comments),
                moderated => blog.moderate_comments == 1,
                comment_action => format!("{}/comentar/{}", cfg.panel_url, p.id),
                entrada_anterior => vecina(Some(i + 1)),
                entrada_siguiente => vecina(i.checked_sub(1)),
            }
        })?;
        write_og(&tmp, &v.url, &html, og)?;
    }

    // Archivo por meses
    #[derive(Serialize)]
    struct Month<'a> {
        label: String,
        posts: Vec<&'a PostView>,
    }
    let mut months: Vec<Month> = Vec::new();
    for (p, v) in posts.iter().zip(views.iter()) {
        use chrono::Datelike;
        let label = p
            .published_at
            .map(|d| format!("{} de {}", MESES[d.month0() as usize], d.year()))
            .unwrap_or_default();
        match months.last_mut() {
            Some(m) if m.label == label => m.posts.push(v),
            _ => months.push(Month { label, posts: vec![v] }),
        }
    }
    let html = env().get_template("archive.html")?.render(context! { ..base_ctx.clone(), ..context! { months => Serde(months) } })?;
    write_og(&tmp, "/archivo/", &html, og)?;
    // Álbumes de fotos (ver galerias.rs): una página por álbum y un índice
    let albums = crate::galerias::leer(&cfg.uploads_dir.join(&blog.name));
    if !albums.is_empty() {
        for a in &albums {
            let html = env().get_template("galeria.html")?.render(context! { ..base_ctx.clone(), ..context! { album => Serde(a) } })?;
            write_og(&tmp, &a.url, &html, og)?;
        }
        let html = env().get_template("galerias.html")?.render(context! { ..base_ctx.clone(), ..context! { albums => Serde(&albums) } })?;
        write_og(&tmp, "/galerias/", &html, og)?;
    }
    let html = env().get_template("404.html")?.render(base_ctx.clone())?;
    write(&tmp, "/404.html", &html)?;

    } // fin del modo de temas de zonalibre
    fase("paginas", &mut fases);

    // Feeds (los de siempre y las direcciones de Movable Type), también en los blogs con plantillas
    // de MT: sustituyen a los que hicieran sus plantillas. Ver feeds.rs.
    let feeds = crate::feeds::generar(cfg, &blog, &posts);
    let feed_cambia = std::fs::read_to_string(root.join("feed.xml")).ok().as_deref() != Some(feeds[0].1.as_str());
    for (ruta, xml) in &feeds {
        write(&tmp, ruta, xml)?;
    }

    // Lápidas: URLs antiguas de entradas importadas que ya no se publican.
    // Apache responde 410 si existe .borrados/<ruta>, en vez de servir la copia vieja.
    let mut gone: Vec<String> = sqlx::query_scalar("SELECT path FROM tombstones WHERE blog_id = ?").bind(blog.id).fetch_all(db).await?;
    gone.extend(
        sqlx::query_scalar::<_, String>("SELECT legacy_path FROM posts WHERE blog_id = ? AND status = 'draft' AND legacy_path IS NOT NULL")
            .bind(blog.id)
            .fetch_all(db)
            .await?,
    );
    // Direcciones antiguas de entradas que cambiaron de dirección: una página que lleva a la actual
    // (si la entrada ya no se publica, la dirección vieja da 410 como las borradas)
    // (las de entradas programadas, aún no: 404 hasta su hora, nunca 410)
    let mudadas: Vec<(String, i64)> = sqlx::query_as(
        "SELECT r.path, r.post_id FROM post_redirects r JOIN posts p ON p.id = r.post_id WHERE r.blog_id = ? AND p.status != 'scheduled'",
    )
    .bind(blog.id)
    .fetch_all(db)
    .await?;
    for (vieja, post_id) in mudadas {
        match posts.iter().find(|p| p.id == post_id) {
            Some(p) => {
                let nueva = post_path(p);
                let Ok(f) = safe_file(&tmp, &vieja) else { continue };
                if nueva == sin_php(&vieja) || f.exists() {
                    continue;
                }
                write(&tmp, &vieja, &pagina_mudada(&format!("{}{}", cfg.blog_url(&blog.name), nueva), &p.title))?;
            }
            None => gone.push(vieja),
        }
    }
    for g in gone {
        if let Ok(f) = safe_file(&tmp.join(".borrados"), &g) {
            if let Some(d) = f.parent() {
                std::fs::create_dir_all(d)?;
            }
            std::fs::write(f, "")?;
        }
    }

    // la imagen de la baliza de visitas
    std::fs::write(tmp.join(crate::visitas::BALIZA.trim_start_matches('/')), crate::visitas::BALIZA_GIF)?;

    // Blogs creados en el sistema nuevo: marca .nuevo para que Apache no sirva nunca páginas
    // de la copia antigua (aunque el nombre perteneciera antes a otro blog de Movable Type).
    let legacy: Option<i64> = sqlx::query_scalar("SELECT legacy_mt_id FROM blogs WHERE id = ?").bind(blog.id).fetch_one(db).await?;
    if legacy.is_none() {
        std::fs::write(tmp.join(".nuevo"), "")?;
    }
    // Blogs recuperados del HTML de la copia antigua (importar-html-mt): tienen carpeta antigua pero
    // no venían de la base de MT. Con esta marca, Apache lleva www.zonalibre.org/blog/<nombre>/...
    // al blog nuevo en vez de servir la copia vieja (con su publicidad).
    let carpeta_vieja: Option<String> = sqlx::query_scalar("SELECT legacy_dir FROM blogs WHERE id = ?").bind(blog.id).fetch_one(db).await?;
    if legacy.is_none() && carpeta_vieja.as_deref() == Some(blog.name.as_str()) {
        std::fs::write(tmp.join(".desde-html"), "")?;
    }

    if cuarentena {
        crate::cuarentena::filtrar_carpeta(&tmp, &cfg.base_domain)?;
    }

    fase("feeds", &mut fases);
    // Imágenes subidas (viven aparte; aquí solo se enlazan)
    crate::media::link_tree(&cfg.uploads_dir.join(&blog.name), &tmp, Some(&root))?;
    // Imágenes que pasaron a la carpeta de su entrada: la dirección vieja (enlazada fuera, o en un
    // texto guardado antes de moverlas) sigue sirviendo la imagen
    let movidas: Vec<(String, String)> = sqlx::query_as("SELECT prev_path, path FROM media WHERE blog_id = ? AND prev_path IS NOT NULL").bind(blog.id).fetch_all(db).await?;
    for (antes, ahora) in movidas {
        let (Ok(viejo), Ok(nuevo)) = (safe_file(&tmp, &antes), safe_file(&tmp, &ahora)) else { continue };
        if viejo.exists() || !nuevo.is_file() {
            continue;
        }
        if let Some(d) = viejo.parent() {
            std::fs::create_dir_all(d)?;
        }
        if std::fs::hard_link(&nuevo, &viejo).is_err() {
            let _ = std::fs::copy(&nuevo, &viejo);
        }
    }
    fase("imagenes", &mut fases);

    // Cambiar la carpeta vieja por la nueva
    let old = cfg.sites_dir.join(format!(".old-{}", blog.name));
    if old.exists() {
        std::fs::remove_dir_all(&old)?;
    }
    if root.exists() {
        std::fs::rename(&root, &old)?;
    }
    std::fs::rename(&tmp, &root)?;
    if old.exists() {
        std::fs::remove_dir_all(&old)?;
    }
    fase("cambio", &mut fases);
    let detalle = fases.iter().map(|(n, d)| format!("{n} {:.1}s", d.as_secs_f64())).collect::<Vec<_>>().join(", ");
    tracing::info!("blog {} generado ({}): {} entradas en {:?} ({detalle})", blog.name, blog.design, posts.len(), started.elapsed());
    // la copia de Cloudflare ya no vale (ver cdn.rs)
    crate::cdn::blog_cambiado(cfg, &blog.name);
    if feed_cambia && !cuarentena {
        crate::feeds::avisar_hub(cfg, &blog.name);
    }
    // la portada de www enseña los últimos posts de todos los blogs
    if SIN_PORTADA.load(std::sync::atomic::Ordering::Relaxed) {
        return Ok(());
    }
    let t = std::time::Instant::now();
    match crate::portada::generar(cfg, db).await {
        Ok(()) => tracing::info!("portada generada en {:.1}s", t.elapsed().as_secs_f64()),
        Err(e) => tracing::warn!("no se pudo generar la portada: {e:#}"),
    }
    Ok(())
}

/// Borra la carpeta generada de un blog (al eliminar el blog).
/// Si el blog venía de la instalación antigua, deja una marca `.borrado` para que
/// Apache responda 410 en vez de volver a servir la copia vieja.
pub fn remove_blog_dir(cfg: &Config, name: &str, legacy: bool) -> Result<()> {
    render::valid_blog_name(name).map_err(|e| anyhow::anyhow!(e))?;
    for root in [cfg.sites_dir.join(name), cfg.uploads_dir.join(name)] {
        if root.exists() {
            std::fs::remove_dir_all(root)?;
        }
    }
    if legacy {
        let d = cfg.sites_dir.join(name);
        std::fs::create_dir_all(&d)?;
        std::fs::write(d.join(".borrado"), "")?;
    }
    crate::cdn::blog_cambiado(cfg, name);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scroll_continuo_en_plantillas_mt() {
        let h = "<html><head><LINK REL=\"prev\" href=\"/a.html\"></head><body><p>x</p></BODY></html>";
        assert!(enlaza_anterior(h) && enlaza_anterior("<a rel='prev bookmark' href=x>") && !enlaza_anterior("<a href=x>anterior</a>"));
        let c = con_script_mt(h, "https://panel.zonalibre.org/static/scroll-continuo.js?v=1");
        assert!(c.ends_with("<p>x</p><script src=\"https://panel.zonalibre.org/static/scroll-continuo.js?v=1\" data-modo=\"mt\" defer></script></BODY></html>"));
        assert!(con_script_mt("<p>sin body</p>", "j").ends_with("data-modo=\"mt\" defer></script>"));
        // activado por defecto en los ajustes vacíos (blogs nuevos y de plantilla propia), no en los guardados sin él
        assert!(Settings::parse("{}").scroll_continuo && Settings::parse("").scroll_continuo && !Settings::parse("{\"listado\":\"resumen\"}").scroll_continuo);
    }
    #[test]
    fn rutas_seguras() {
        let r = Path::new("/x");
        assert!(safe_file(r, "/2024/01/a.html").is_ok());
        assert_eq!(safe_file(r, "/").unwrap(), Path::new("/x/index.html"));
        assert!(safe_file(r, "/../etc/passwd").is_err());
        assert!(safe_file(r, "/a/../../b").is_err());
    }
    #[test]
    fn fecha_corta_del_archivo() {
        let d = chrono::NaiveDate::from_ymd_opt(2003, 1, 8).unwrap().and_hms_opt(10, 0, 0).unwrap();
        assert_eq!(fecha_corta(&d), "8 ene 2003");
        let d = chrono::NaiveDate::from_ymd_opt(2003, 9, 28).unwrap().and_hms_opt(0, 0, 0).unwrap();
        assert_eq!(fecha_corta(&d), "28 sep 2003");
    }
    #[test]
    fn resumen_sin_entidades() {
        assert_eq!(excerpt("<p>Llevo 13 años trabajando en&nbsp;<a href=\"x\">Lledias</a> &amp; más: it&#39;s, it&#x2019;s &copy;</p>"), "Llevo 13 años trabajando en Lledias & más: it's, it’s ©");
    }

    #[test]
    fn primera_imagen_de_la_entrada() {
        assert_eq!(primera_imagen(r#"<p>hola</p><img alt="x" src="/imagenes/2026/11/a.jpg"><img src="b.png">"#), "/imagenes/2026/11/a.jpg");
        assert_eq!(primera_imagen("<p>sin</p>"), "");
        assert_eq!(primera_imagen(r#"<img src="data:image/png;base64,xx">"#), "");
        // vídeo de YouTube: su miniatura, salvo que antes haya una imagen
        let video = r#"<iframe src="https://www.youtube-nocookie.com/embed/gLQnHg616Qc" title="Vídeo de YouTube"></iframe>"#;
        assert_eq!(primera_imagen(&format!("<p>mira</p>{video}<img src=\"/a.jpg\">")), "https://i.ytimg.com/vi/gLQnHg616Qc/hqdefault.jpg");
        assert_eq!(primera_imagen(&format!("<img src=\"/a.jpg\">{video}")), "/a.jpg");
        assert_eq!(primera_imagen(&format!("<img src=\"data:image/png;base64,xx\">{video}")), "https://i.ytimg.com/vi/gLQnHg616Qc/hqdefault.jpg");
        assert_eq!(primera_imagen(r#"<iframe src="https://player.vimeo.com/video/1"></iframe>"#), "");
        // enlace de YouTube pegado solo en su línea: ya sale como vídeo, con su miniatura (portada y OG)
        let pegado = render::post_html("html", "<p>mira</p><p>https://youtu.be/gLQnHg616Qc?t=30</p>");
        assert_eq!(primera_imagen(&pegado), "https://i.ytimg.com/vi/gLQnHg616Qc/hqdefault.jpg");
        assert_eq!(crate::og::imagenes(&pegado), vec![("https://i.ytimg.com/vi/gLQnHg616Qc/hqdefault.jpg".to_string(), String::new())]);
        // vídeo subido: la tarjeta lo usa (y sabe que es un vídeo)
        let v = primera_imagen(r#"<p>a</p><video preload="metadata" controls="" src="https://b.zonalibre.org/imagenes/2023/04/x/liftpot.mp4#t=0.001"></video><img src="/a.jpg">"#);
        assert_eq!(v, "https://b.zonalibre.org/imagenes/2023/04/x/liftpot.mp4#t=0.001");
        assert!(es_video(&v) && es_video("/v/A.MOV") && !es_video("/a.jpg") && !es_video(""));
    }

    #[test]
    fn fechas() {
        let d = chrono::NaiveDate::from_ymd_opt(2009, 4, 7).unwrap().and_hms_opt(10, 0, 0).unwrap();
        assert_eq!(fecha_larga(&d), "7 de abril de 2009");
        assert_eq!(rfc3339(&d), "2009-04-07T10:00:00Z");
    }
}
