//! Plantillas propias hechas en zonalibre (no importadas de Movable Type): crearlas, partir del tema
//! del blog, borrarlas y verlas antes de publicarlas. Las usan el panel (web/plantillas.rs) y los
//! agentes de IA (web/mcp.rs). El intérprete es el mismo que el de las importadas (ver mt/mod.rs).
//!
//! Qué puede llevar una plantilla:
//! - HTML y CSS, sin límites de estructura: cualquier dueño de un blog fuera de la cuarentena.
//! - JavaScript e iframes de fuera: solo los blogs a los que se lo ha permitido quien administra
//!   zonalibre (blogs.js_propio). Un blog es el mismo «sitio» que el panel para el navegador, así
//!   que no se abre a todo el mundo; ni siquiera entonces lo puede activar un agente.

use crate::config::Config;
use crate::db::{self, Blog, Db};
use crate::mt::{MtConfig, Tpl};
use crate::themes::{self, Settings};
use anyhow::Result;
use std::path::Path;
use std::time::Duration;

pub const MAX_TEXTO: usize = 2_000_000;
pub const MAX_PLANTILLAS: i64 = 200;
/// (tipo que ven las personas y los agentes, tipo en mt_templates)
pub const TIPOS: [(&str, &str); 5] = [("pagina", "index"), ("entrada", "individual"), ("categoria", "category"), ("mes", "archive"), ("modulo", "module")];
const EXTENSIONES: [&str; 9] = ["html", "htm", "css", "js", "json", "txt", "xml", "webmanifest", "md"];
/// Carpeta de las vistas previas dentro del blog publicado
pub const VISTAS: &str = "_vista";
const DURA_VISTA: Duration = Duration::from_secs(24 * 3600);
const MAX_VISTAS: usize = 10;

/// Lo que no se puede hacer, dicho para quien lo pidió
#[derive(Debug)]
pub enum Error {
    No(String),
    Interno(anyhow::Error),
}

impl<E: Into<anyhow::Error>> From<E> for Error {
    fn from(e: E) -> Self {
        Error::Interno(e.into())
    }
}

fn no<T>(m: impl Into<String>) -> Result<T, Error> {
    Err(Error::No(m.into()))
}

pub fn tipo_interno(t: &str) -> Option<&'static str> {
    TIPOS.iter().find(|x| x.0 == t || x.1 == t).map(|x| x.1)
}

pub fn tipo_visible(t: &str) -> &str {
    TIPOS.iter().find(|x| x.1 == t).map(|x| x.0).unwrap_or(t)
}

/// «/en//index.html» -> «en/index.html»; error si no es una ruta que pueda generar una plantilla
pub fn fichero_valido(f: &str) -> Result<String, Error> {
    let f = f.trim().trim_start_matches('/');
    let f = if f.is_empty() || f.ends_with('/') { format!("{f}index.html") } else { f.to_string() };
    let partes: Vec<&str> = f.split('/').collect();
    let letras = f.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_./".contains(&b));
    if f.len() > 200 || !letras || partes.iter().any(|p| p.is_empty() || p.starts_with('.')) {
        return no("fichero: una ruta dentro del blog con letras sin acentos, números, guiones y puntos (p. ej. index.html, en/index.html, js/menu.js).");
    }
    let ext = f.rsplit_once('.').map(|x| x.1.to_ascii_lowercase()).unwrap_or_default();
    if !EXTENSIONES.contains(&ext.as_str()) {
        return no(format!("fichero: tiene que acabar en {}.", EXTENSIONES.map(|e| format!(".{e}")).join(", ")));
    }
    // lo que pone zonalibre en cada blog
    if [VISTAS, "imagenes", "fuentes", "compartir"].contains(&partes[0]) || ["feed.xml", "atom.xml", "index.xml"].contains(&f.as_str()) {
        return no(format!("fichero: «{f}» lo usa zonalibre, elige otro nombre."));
    }
    Ok(f)
}

/// Comprueba una plantilla suelta; devuelve (tipo interno, nombre, fichero)
pub fn validar(tipo: &str, nombre: &str, fichero: Option<&str>, texto: &str) -> Result<(&'static str, String, Option<String>), Error> {
    let Some(kind) = tipo_interno(tipo) else {
        return no(format!("tipo: {}.", TIPOS.map(|t| t.0).join(", ")));
    };
    let nombre = nombre.trim().to_string();
    if nombre.is_empty() || nombre.chars().count() > 100 || nombre.contains(['"', '<', '>', '\n']) {
        return no("nombre: entre 1 y 100 caracteres, sin comillas ni < >.");
    }
    if texto.len() > MAX_TEXTO {
        return no("La plantilla no puede pasar de 2 MB.");
    }
    let fichero = match (kind, fichero.map(str::trim).filter(|f| !f.is_empty())) {
        ("index", Some(f)) => Some(fichero_valido(f)?),
        ("index", None) => return no("Una plantilla de tipo «pagina» necesita fichero: la ruta donde se publica (index.html es la portada; en/index.html, estilo.css, js/menu.js...)."),
        _ => None,
    };
    Ok((kind, nombre, fichero))
}

/// ¿Puede este blog estrenar o cambiar plantillas? (en cuarentena, no)
pub async fn permitido(db: &Db, blog: &Blog) -> Result<(), Error> {
    if crate::cuarentena::en_cuarentena(db, blog.id).await? {
        return no("El blog es nuevo y todavía está en revisión: podrá tener plantillas propias cuando la pase.");
    }
    Ok(())
}

pub async fn js_propio(db: &Db, blog_id: i64) -> Result<bool> {
    Ok(sqlx::query_scalar("SELECT js_propio FROM blogs WHERE id = ?").bind(blog_id).fetch_one(db).await?)
}

/// La configuración del intérprete de un blog que nunca tuvo plantillas
async fn estrenar(db: &Db, blog: &Blog) -> Result<()> {
    let c = MtConfig::nueva(Settings::parse(&blog.settings).per_page());
    sqlx::query("UPDATE blogs SET mt_config = ? WHERE id = ? AND mt_config IS NULL").bind(serde_json::to_string(&c)?).bind(blog.id).execute(db).await?;
    Ok(())
}

async fn repetida(db: &Db, blog_id: i64, kind: &str, nombre: &str, fichero: Option<&str>, menos: i64) -> Result<(), Error> {
    let otra: Option<(i64, String)> = sqlx::query_as(
        "SELECT id, name FROM mt_templates WHERE blog_id = ? AND id <> ? AND ((kind = ? AND name = ?) OR (kind = 'index' AND ? = 'index' AND TRIM(LEADING '/' FROM LOWER(out_file)) = LOWER(?))) LIMIT 1",
    )
    .bind(blog_id)
    .bind(menos)
    .bind(kind)
    .bind(nombre)
    .bind(kind)
    .bind(fichero.unwrap_or(""))
    .fetch_optional(db)
    .await?;
    match otra {
        Some((id, n)) => no(format!("Ya hay una plantilla con ese nombre o ese fichero: «{n}» (id {id}). Cámbiala con guardar_plantilla o elige otro.")),
        None => Ok(()),
    }
}

/// Crea una plantilla (sin regenerar el blog). Quien llama guarda la versión.
pub async fn crear(db: &Db, blog: &Blog, tipo: &str, nombre: &str, fichero: Option<&str>, texto: &str) -> Result<i64, Error> {
    permitido(db, blog).await?;
    let (kind, nombre, fichero) = validar(tipo, nombre, fichero, texto)?;
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM mt_templates WHERE blog_id = ?").bind(blog.id).fetch_one(db).await?;
    if n >= MAX_PLANTILLAS {
        return no(format!("Un blog puede tener {MAX_PLANTILLAS} plantillas como mucho."));
    }
    repetida(db, blog.id, kind, &nombre, fichero.as_deref(), 0).await?;
    estrenar(db, blog).await?;
    insertar(db, blog.id, kind, &nombre, fichero.as_deref(), texto).await
}

async fn insertar(db: &Db, blog_id: i64, kind: &str, nombre: &str, fichero: Option<&str>, texto: &str) -> Result<i64, Error> {
    let texto = texto.replace("\r\n", "\n");
    Ok(sqlx::query("INSERT INTO mt_templates (blog_id, kind, name, out_file, text, original, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?)")
        .bind(blog_id)
        .bind(kind)
        .bind(nombre)
        .bind(fichero)
        .bind(&texto)
        .bind(&texto)
        .bind(db::now())
        .execute(db)
        .await?
        .last_insert_id() as i64)
}

/// Cambia el nombre o el fichero de una plantilla
pub async fn renombrar(db: &Db, blog: &Blog, id: i64, nombre: Option<&str>, fichero: Option<&str>) -> Result<(), Error> {
    let f: Option<(String, String, Option<String>)> = sqlx::query_as("SELECT kind, name, out_file FROM mt_templates WHERE id = ? AND blog_id = ?").bind(id).bind(blog.id).fetch_optional(db).await?;
    let Some((kind, n0, f0)) = f else { return no(format!("No existe la plantilla {id} en este blog.")) };
    let nombre = nombre.map(str::trim).unwrap_or(&n0).to_string();
    // el fichero que ya tenía vale aunque sea de los de antes (index.php...)
    let fichero = match fichero {
        Some(f) if kind == "index" => validar(&kind, &nombre, Some(f), "")?.2,
        _ => f0,
    };
    if nombre != n0 {
        validar("modulo", &nombre, None, "")?;
    }
    repetida(db, blog.id, &kind, &nombre, fichero.as_deref(), id).await?;
    sqlx::query("UPDATE mt_templates SET name = ?, out_file = ?, updated_at = ? WHERE id = ? AND blog_id = ?")
        .bind(&nombre)
        .bind(&fichero)
        .bind(db::now())
        .bind(id)
        .bind(blog.id)
        .execute(db)
        .await?;
    Ok(())
}

fn es_portada(kind: &str, fichero: Option<&str>) -> bool {
    kind == "index" && fichero.is_some_and(|f| f.trim_start_matches('/').to_ascii_lowercase().starts_with("index."))
}

/// Borra una plantilla. La portada no se puede borrar mientras el blog usa su plantilla.
pub async fn borrar(db: &Db, blog: &Blog, id: i64) -> Result<String, Error> {
    let f: Option<(String, String, Option<String>)> = sqlx::query_as("SELECT kind, name, out_file FROM mt_templates WHERE id = ? AND blog_id = ?").bind(id).bind(blog.id).fetch_optional(db).await?;
    let Some((kind, nombre, fichero)) = f else { return no(format!("No existe la plantilla {id} en este blog.")) };
    if blog.design == "mt" && es_portada(&kind, fichero.as_deref()) {
        return no("Es la portada y el blog está usando esta plantilla: se quedaría sin página de inicio. Cámbiala, o pasa antes el blog a un tema de zonalibre.");
    }
    sqlx::query("DELETE FROM mt_templates WHERE id = ? AND blog_id = ?").bind(id).bind(blog.id).execute(db).await?;
    Ok(nombre)
}

/// ¿Se puede pasar el blog a su plantilla? Tiene que haber alguna y, si es nueva, con portada.
pub async fn activable(db: &Db, blog: &Blog) -> Result<(), Error> {
    let filas: Vec<(String, Option<String>)> = sqlx::query_as("SELECT kind, out_file FROM mt_templates WHERE blog_id = ?").bind(blog.id).fetch_all(db).await?;
    if filas.is_empty() {
        return no("Este blog no tiene plantilla propia: créala primero (empezar_plantilla o crear_plantilla; en el panel, en «Plantillas»).");
    }
    let importado: bool = sqlx::query_scalar("SELECT legacy_mt_id IS NOT NULL FROM blogs WHERE id = ?").bind(blog.id).fetch_one(db).await?;
    if !importado {
        permitido(db, blog).await?;
        if !filas.iter().any(|f| es_portada(&f.0, f.1.as_deref())) {
            return no("A la plantilla le falta la portada: una plantilla de tipo «pagina» con fichero index.html.");
        }
    }
    Ok(())
}

/// Las plantillas de partida: el tema que usa ahora el blog, con sus colores, letra, cabecera y
/// columna, escrito como plantilla. (tipo, nombre, fichero, texto)
pub fn del_tema(cfg: &Config, blog: &Blog) -> Vec<(&'static str, &'static str, Option<&'static str>, String)> {
    let a = Settings::parse(&blog.settings);
    let css = themes::blog_css(&blog.theme, &a);
    let lateral = a.lateral_pos();
    let mut clases = String::new();
    if !a.cabecera_imagen.is_empty() {
        clases.push_str(" con-imagen");
    } else if !a.cabecera_estilo.is_empty() {
        clases.push_str(" con-estilo");
    }
    if a.cabecera_centrada {
        clases.push_str(" centrada");
    }
    let sobre = match a.about.trim() {
        "" => String::new(),
        t => format!("  <section class=\"caja\"><h3>Sobre este blog</h3>{}</section>\n", crate::render::post_html("markdown", t)),
    };
    let poner = |t: &str| {
        t.replace("{{TEMA}}", themes::theme(&blog.theme).id)
            .replace("{{VERSION}}", &crate::auth::sha(&css)[..8])
            .replace("{{CLASES_CABECERA}}", &clases)
            .replace("{{CLASES_CONTENEDOR}}", &if lateral == "ninguna" { String::new() } else { format!(" con-lateral lateral-{lateral}") })
            .replace("{{FAVICON}}", &a.favicon_href().map(|f| format!("<link rel=\"icon\" href=\"{}\">\n", crate::render::escape(&f))).unwrap_or_default())
            .replace("{{LATERAL}}", if lateral == "ninguna" { "" } else { "<$MTInclude module=\"Lateral\"$>\n" })
            .replace("{{WWW}}", &cfg.blog_url("www"))
            .replace("{{SOBRE}}", &sobre)
    };
    let lista = match a.listado.as_str() {
        "resumen" => include_str!("../templates/plantilla/lista_resumen.mtml"),
        "titulos" => include_str!("../templates/plantilla/lista_titulos.mtml"),
        _ => include_str!("../templates/plantilla/lista_completo.mtml"),
    };
    let mut v = vec![
        ("index", "Portada", Some("index.html"), include_str!("../templates/plantilla/portada.mtml")),
        ("index", "Archivo", Some("archivo/index.html"), include_str!("../templates/plantilla/archivo.mtml")),
        ("index", "No encontrada", Some("404.html"), include_str!("../templates/plantilla/404.mtml")),
        ("individual", "Entrada", None, include_str!("../templates/plantilla/entrada.mtml")),
        ("category", "Categoría", None, include_str!("../templates/plantilla/categoria.mtml")),
        ("module", "Cabecera", None, include_str!("../templates/plantilla/cabecera.mtml")),
        ("module", "Lista de entradas", None, lista),
        ("module", "Páginas", None, include_str!("../templates/plantilla/paginas.mtml")),
        ("module", "Pie", None, include_str!("../templates/plantilla/pie.mtml")),
    ];
    if lateral != "ninguna" {
        v.push(("module", "Lateral", None, include_str!("../templates/plantilla/lateral.mtml")));
    }
    let mut v: Vec<_> = v.into_iter().map(|(k, n, f, t)| (k, n, f, poner(t))).collect();
    v.insert(1, ("index", "Estilos", Some("estilo.css"), css));
    v
}

/// Crea de una vez las plantillas de partida (el blog no puede tener ninguna)
pub async fn empezar(cfg: &Config, db: &Db, blog: &Blog) -> Result<usize, Error> {
    permitido(db, blog).await?;
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM mt_templates WHERE blog_id = ?").bind(blog.id).fetch_one(db).await?;
    if n > 0 {
        return no("Este blog ya tiene plantillas: míralas con listar_plantillas y cámbialas, o crea las que falten con crear_plantilla.");
    }
    estrenar(db, blog).await?;
    let v = del_tema(cfg, blog);
    for (kind, nombre, fichero, texto) in &v {
        insertar(db, blog.id, kind, nombre, *fichero, texto).await?;
    }
    Ok(v.len())
}

/// Una plantilla cambiada o nueva que solo se usa en la vista previa
pub struct Cambio {
    pub tipo: String,
    pub nombre: String,
    pub fichero: Option<String>,
    pub texto: String,
}

/// Escribe las tipografías de zonalibre que piden las hojas de estilo generadas (url("/fuentes/x.woff2"))
pub fn poner_fuentes(raiz: &Path, files: &[(String, String)]) -> Result<()> {
    for f in themes::FICHEROS {
        let ruta = format!("/fuentes/{}", f.2);
        if files.iter().any(|(_, c)| c.contains(&ruta)) {
            if let Some(b) = themes::fuente_bytes(f.2) {
                std::fs::create_dir_all(raiz.join("fuentes"))?;
                std::fs::write(raiz.join("fuentes").join(f.2), b)?;
            }
        }
    }
    Ok(())
}

pub struct Vista {
    pub url: String,
    pub paginas: Vec<String>,
    /// etiquetas que no existen, bucles sin fin...
    pub avisos: Vec<String>,
}

/// Genera el blog con sus plantillas (y `cambios`, sin guardarlos) en una dirección aparte y difícil de
/// adivinar del propio blog, <blog>/_vista/<al azar>/: se ve sin entrar en el panel, con el mismo Apache,
/// las mismas imágenes y el mismo JavaScript que tendrá de verdad. No sale en buscadores, no cuenta visitas
/// y se borra al día siguiente. Lleva la portada y demás páginas, las 10 últimas entradas y las categorías;
/// los enlaces a lo demás van al blog publicado.
pub async fn vista(cfg: &Config, db: &Db, blog: &Blog, cambios: &[Cambio]) -> Result<Vista, Error> {
    permitido(db, blog).await?;
    let mut tpls: Vec<Tpl> = sqlx::query_as("SELECT kind, name, out_file, text FROM mt_templates WHERE blog_id = ? ORDER BY id").bind(blog.id).fetch_all(db).await?;
    for c in cambios {
        let (kind, nombre, fichero) = validar(&c.tipo, &c.nombre, c.fichero.as_deref().or_else(|| {
            tpls.iter().find(|t| tipo_interno(&c.tipo) == Some(t.kind.as_str()) && t.name.to_lowercase() == c.nombre.trim().to_lowercase()).and_then(|t| t.outfile.as_deref())
        }), &c.texto)?;
        let nueva = Tpl { kind: kind.into(), name: nombre, outfile: fichero, text: c.texto.replace("\r\n", "\n") };
        match tpls.iter_mut().find(|t| t.kind == nueva.kind && t.name.to_lowercase() == nueva.name.to_lowercase()) {
            Some(t) => *t = nueva,
            None => tpls.push(nueva),
        }
    }
    if !tpls.iter().any(|t| es_portada(&t.kind, t.outfile.as_deref())) {
        return no("Falta la portada: una plantilla de tipo «pagina» con fichero index.html. Con empezar_plantilla tienes una de partida completa.");
    }
    estrenar(db, blog).await?;
    let raiz = cfg.sites_dir.join(&blog.name);
    if !raiz.is_dir() {
        return no("El blog aún no está publicado.");
    }
    let nombre = crate::auth::random_token()[..24].to_string();
    let real = cfg.blog_url(&blog.name);
    let base = format!("/{VISTAS}/{nombre}");
    let (files, avisos) = {
        let data = crate::mt::load_con(cfg, db, blog, Some(tpls), Some(format!("{real}{base}"))).await?;
        let files = crate::mt::render_muestra(&data, 10);
        let avisos: Vec<String> = data.unknown.borrow().iter().cloned().collect();
        (files, avisos)
    };
    let carpeta = raiz.join(VISTAS);
    limpiar(&carpeta, MAX_VISTAS - 1);
    let dir = carpeta.join(&nombre);
    poner_fuentes(&dir, &files)?;
    let rutas: std::collections::HashSet<&str> = files.iter().map(|f| f.0.as_str()).collect();
    for (ruta, texto) in &files {
        let rel = crate::media::safe_rel(ruta.trim_start_matches('/'))?;
        let f = dir.join(rel);
        if let Some(d) = f.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(f, a_la_vista(ruta, texto, &real, &base, &rutas))?;
    }
    let mut paginas: Vec<String> = files.iter().map(|f| f.0.clone()).filter(|r| r.ends_with(".html")).map(|r| format!("{real}{base}{}", r.strip_suffix("index.html").unwrap_or(&r))).collect();
    paginas.truncate(12);
    Ok(Vista { url: format!("{real}{base}/"), paginas, avisos })
}

/// Un fichero de la vista previa: lo generado se enlaza dentro de la vista y lo demás, en el blog de verdad
fn a_la_vista(ruta: &str, texto: &str, real: &str, base: &str, rutas: &std::collections::HashSet<&str>) -> String {
    use std::sync::OnceLock;
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let texto = texto.replace("(\"/fuentes/", &format!("(\"{base}/fuentes/")).replace("('/fuentes/", &format!("('{base}/fuentes/")).replace("(/fuentes/", &format!("({base}/fuentes/"));
    if !(ruta.ends_with(".html") || ruta.ends_with(".htm")) {
        return texto;
    }
    let re = RE.get_or_init(|| regex::Regex::new(r#"(?i)(\s(?:href|src)\s*=\s*["'])([^"']*)"#).unwrap());
    let esta = |r: &str| {
        let r = r.split(['?', '#']).next().unwrap_or("");
        rutas.contains(r) || r.ends_with('/') && rutas.contains(format!("{r}index.html").as_str())
    };
    let vista = format!("{real}{base}");
    let html = re.replace_all(&texto, |c: &regex::Captures| {
        let u = &c[2];
        if let Some(r) = u.strip_prefix(&vista) {
            if !r.starts_with('/') || esta(r) { c[0].to_string() } else { format!("{}{real}{r}", &c[1]) }
        } else if u.starts_with('/') && !u.starts_with("//") && esta(u) {
            format!("{}{base}{u}", &c[1])
        } else {
            c[0].to_string()
        }
    });
    let marca = "<meta name=\"robots\" content=\"noindex,nofollow\">";
    match html.to_ascii_lowercase().find("<head").and_then(|i| html[i..].find('>').map(|j| i + j + 1)) {
        Some(p) => format!("{}{marca}{}", &html[..p], &html[p..]),
        None => format!("{marca}{html}"),
    }
}

/// Borra las vistas caducadas y deja como mucho `n`
fn limpiar(carpeta: &Path, n: usize) {
    let mut v: Vec<(std::time::SystemTime, std::path::PathBuf)> = std::fs::read_dir(carpeta)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    v.sort_by(|a, b| b.0.cmp(&a.0));
    for (i, (t, p)) in v.iter().enumerate() {
        if i >= n || t.elapsed().is_ok_and(|d| d > DURA_VISTA) {
            let _ = std::fs::remove_dir_all(p);
        }
    }
}

/// Al regenerar el blog su carpeta se cambia por otra: las vistas previas vivas pasan a la nueva
pub fn conservar_vistas(vieja: &Path, nueva: &Path) {
    let de = vieja.join(VISTAS);
    if de.is_dir() {
        limpiar(&de, MAX_VISTAS);
        let _ = std::fs::rename(&de, nueva.join(VISTAS));
    }
}

/// La CSP de las páginas de un blog, igual que la de Apache (para el modo de desarrollo)
pub fn csp(panel_url: &str, con_js: bool) -> String {
    if con_js {
        format!("script-src 'self' https: {panel_url}/static/; object-src 'none'; base-uri 'self'; frame-src 'self' https:")
    } else {
        let s = ["scroll-continuo.js", "lectores.js", "editar.js"].map(|f| format!("{panel_url}/static/{f}")).join(" ");
        format!("script-src {s}; object-src 'none'; base-uri 'self'; frame-src 'self' https://*.zonalibre.org https://www.youtube-nocookie.com https://player.vimeo.com")
    }
}

/// Cómo se escribe una plantilla (guia_plantillas del MCP; el panel enlaza lo mismo)
pub const GUIA: &str = include_str!("../templates/plantilla/GUIA.md");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ficheros() {
        let f = |x: &str| fichero_valido(x).ok();
        assert_eq!(f("/en/").as_deref(), Some("en/index.html"));
        assert_eq!(f("js/menu.js").as_deref(), Some("js/menu.js"));
        for malo in ["../x.html", ".con-js", "a/.b/x.html", "x.php", "x.svg", "imagenes/x.html", "_vista/x.html", "a//b.html", "año.html", "feed.xml", "a\\b.html"] {
            assert!(f(malo).is_none(), "{malo}");
        }
    }

    #[test]
    fn enlaces_de_la_vista() {
        let rutas = ["/index.html", "/estilo.css", "/2026/12/a.html"].into_iter().collect();
        let h = a_la_vista(
            "/index.html",
            r#"<head></head><a href="https://b.zonalibre.org/_vista/t/2026/12/a.html#x">a</a><a href="https://b.zonalibre.org/_vista/t/2020/01/b.html">b</a><link href="/estilo.css?v=1"><img src="/imagenes/x.png"><a href="/">p</a>"#,
            "https://b.zonalibre.org",
            "/_vista/t",
            &rutas,
        );
        assert!(h.contains("noindex"));
        assert!(h.contains("https://b.zonalibre.org/_vista/t/2026/12/a.html#x"));
        assert!(h.contains("\"https://b.zonalibre.org/2020/01/b.html\""));
        assert!(h.contains("\"/_vista/t/estilo.css?v=1\""));
        assert!(h.contains("\"/imagenes/x.png\""));
        assert!(h.contains("href=\"/_vista/t/\""));
    }
}
