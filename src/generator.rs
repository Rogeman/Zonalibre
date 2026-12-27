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
        e.add_template("lateral.html", include_str!("../templates/blog/lateral.html")).unwrap();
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
    let content = pagina_final(url_path, content, og);
    std::fs::write(&f, content.as_bytes()).with_context(|| format!("escribiendo {}", f.display()))
}

/// Lo que se escribe de una página: con Open Graph, baliza de visitas y «Editar / Borrar» (ver `write_og`)
fn pagina_final<'a>(url_path: &str, content: &'a str, og: Option<&crate::og::Blog>) -> std::borrow::Cow<'a, str> {
    // las páginas llevan la baliza de visitas (ver visitas.rs); la 404 y las redirecciones no
    let pagina = (url_path.ends_with('/') || url_path.ends_with(".html") || url_path.ends_with(".htm")) && url_path != "/404.html";
    if pagina && !content.contains("http-equiv=\"refresh\"") {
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
    }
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
    categorias: Vec<CatRef>,
}

/// Categoría de una entrada (sin el número de entradas: así la página de una entrada no cambia
/// cuando se publica otra en la misma categoría)
#[derive(Serialize, Clone)]
struct CatRef {
    name: String,
    url: String,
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
pub(crate) fn primera_imagen(html: &str) -> String {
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
    let enlace = |id: i64| cats.iter().find(|c| c.id == id).map(|c| CatRef { name: c.name.clone(), url: categoria_path(&c.slug) });
    let vista = |p: &Post| {
        let pd = p.published_at;
        let imagen = primera_imagen(&p.body_html);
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
            // lo pone `con_resumenes`, solo en las vistas que se van a usar (y no entra en las huellas)
            excerpt: String::new(),
            imagen_video: es_video(&imagen),
            video_crudo: es_video(&imagen),
            imagen,
            imagen_estilo: String::new(),
            comments_enabled: db::comentarios_abiertos(&blog, p.comments_enabled, p.published_at),
            comment_count: *counts.get(&p.id).unwrap_or(&0),
            categorias: cats_de.get(&p.id).map(|v| v.iter().filter_map(|&c| enlace(c)).collect()).unwrap_or_default(),
        }
    };
    // entre varios hilos (los blogs grandes tienen miles de entradas)
    let hilos = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2).clamp(1, 8);
    let trozo = posts.len().div_ceil(hilos).max(1);
    let views: Vec<PostView> = std::thread::scope(|sc| {
        let tareas: Vec<_> = posts.chunks(trozo).map(|t| sc.spawn(|| t.iter().map(vista).collect::<Vec<_>>())).collect();
        tareas.into_iter().flat_map(|t| t.join().expect("vistas de las entradas")).collect()
    });
    Ok((posts, views, cats))
}

/// Los resúmenes de estas vistas (`cuales`, índices en `views` y `posts`). Es lo que más cuesta de las
/// vistas (ammonia): entre varios hilos, solo de las que salen en las páginas que se escriben, y los
/// que ya se hicieron con el mismo texto se sacan de `hechos` (dirección → (huella del texto, resumen)),
/// donde quedan los nuevos.
fn con_resumenes(posts: &[Post], views: &mut [PostView], cuales: &[usize], hechos: &mut HashMap<String, (u64, String)>) {
    let hilos = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2).clamp(1, 8);
    let trozo = cuales.len().div_ceil(hilos).max(1);
    let hechos_ref = &*hechos;
    let nuevos: Vec<(usize, u64, Option<String>)> = std::thread::scope(|sc| {
        let tareas: Vec<_> = cuales
            .chunks(trozo)
            .map(|t| {
                let vs = &*views;
                sc.spawn(move || {
                    t.iter()
                        .map(|&i| {
                            let h = huella(&posts[i].body_html);
                            match hechos_ref.get(&vs[i].url) {
                                Some((hh, _)) if *hh == h => (i, h, None),
                                _ => (i, h, Some(excerpt(&posts[i].body_html))),
                            }
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        tareas.into_iter().flat_map(|t| t.join().expect("resúmenes de las entradas")).collect()
    });
    for (i, h, r) in nuevos {
        let v = &mut views[i];
        match r {
            Some(r) => {
                v.excerpt = r.clone();
                hechos.insert(v.url.clone(), (h, r));
            }
            None => v.excerpt = hechos[&v.url].1.clone(),
        }
    }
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
        favicon => settings.favicon_href(),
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
    let usadas: Vec<usize> = (0..settings.per_page().max(1).min(views.len())).collect();
    con_resumenes(&posts, &mut views, &usadas, &mut HashMap::new());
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
/// `posts`: las entradas cuyas páginas se van a escribir; `con_videos`: las que salen en alguna de las
/// páginas que se van a escribir (sus vídeos llevan póster). En el blog entero, todas en las dos.
async fn og_del_blog(cfg: &Config, blog: &Blog, settings: &Settings, posts: &[&Post], con_videos: &[&Post]) -> crate::og::Blog {
    use crate::og;
    // los pósteres de los vídeos (ffmpeg, la primera vez): para las tarjetas, el <video> y compartir
    let paginas: Vec<(String, String)> = con_videos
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
            // las del comienzo y, detrás, las de la continuación (tras «Seguir leyendo»): si el
            // comienzo no trae ninguna que sirva, la vista previa usa la primera de la continuación
            let mut todas = og::imagenes(&p.body_html);
            todas.extend(og::imagenes(p.body_more_html.as_deref().unwrap_or_default()));
            let candidatas = todas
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

/// Lo que queda en la vista de una tarjeta: (imagen, es un vídeo, estilo, vídeo sin póster)
type Tarjeta = (String, bool, String, bool);

/// Las tarjetas de estas (dirección de la entrada, imagen) (ver `og::tarjeta`). Disco y CPU: en otro hilo.
async fn tarjetas_de(cfg: &Config, nombre: &str, posteres: &crate::og::Posteres, pares: Vec<(String, String)>) -> Option<Vec<Option<(String, bool, String)>>> {
    let (c, n, pos) = (cfg.clone(), nombre.to_string(), posteres.clone());
    tokio::task::spawn_blocking(move || pares.iter().map(|(url, src)| if src.is_empty() { None } else { crate::og::tarjeta(&c, &n, url, src, &pos) }).collect::<Vec<_>>())
        .await
        .ok()
}

/// La imagen de la tarjeta, la que se puede enseñar (ver `og::tarjeta`); sin ella, ninguna
fn con_tarjeta(v: &mut PostView, n: Option<(String, bool, String)>) {
    // sin ffmpeg en el servidor no hay pósteres: el vídeo se queda como estaba
    if n.is_none() && v.video_crudo && !crate::poster::hay_ffmpeg() {
        return;
    }
    v.video_crudo = false;
    v.imagen_video = n.as_ref().is_some_and(|x| x.1);
    v.imagen_estilo = n.as_ref().map(|x| x.2.clone()).unwrap_or_default();
    v.imagen = n.map(|x| x.0).unwrap_or_default();
}

fn tarjeta_de(v: &PostView) -> Tarjeta {
    (v.imagen.clone(), v.imagen_video, v.imagen_estilo.clone(), v.video_crudo)
}

/// La imagen de cada tarjeta (ver `con_tarjeta`)
async fn con_tarjetas(cfg: &Config, nombre: &str, posteres: &crate::og::Posteres, mut views: Vec<PostView>) -> Vec<PostView> {
    let pares: Vec<(String, String)> = views.iter().map(|v| (v.url.clone(), v.imagen.clone())).collect();
    if let Some(nuevas) = tarjetas_de(cfg, nombre, posteres, pares).await {
        for (v, n) in views.iter_mut().zip(nuevas) {
            con_tarjeta(v, n);
        }
    }
    views
}

// ===================== páginas de un blog con tema de zonalibre =====================
//
// Cada página tiene una «huella»: un hash de todo lo que sale en ella salvo la barra lateral y lo
// que es igual en todo el blog (diseño, ajustes, versión del programa: ver `clave_global`). El
// blog entero guarda las huellas (ver `Estado`) y, al guardar una entrada, `actualizar_blog`
// rehace solo las páginas cuya huella cambió; en las demás, si cambió la barra lateral (últimas
// entradas, categorías), cambia solo ese trozo.

/// Una página de un blog con tema de zonalibre
#[derive(Clone, Copy, Debug)]
enum Trabajo {
    /// página i de la portada
    Indice(usize),
    /// (categoría en `Sitio::de_cat`, página)
    Categoria(usize, usize),
    /// entrada i (en `posts` y `views`)
    Entrada(usize),
    Archivo,
    Galeria(usize),
    Galerias,
    NoEncontrada,
}

struct Pagina {
    ruta: String,
    huella: u64,
    trabajo: Trabajo,
}

/// Un blog listo para generar sus páginas
struct Sitio {
    posts: Vec<Post>,
    views: Vec<PostView>,
    cats: Vec<crate::categorias::Categoria>,
    /// comentarios aprobados de cada entrada publicada (vacío en los blogs con plantilla de MT)
    comentarios: HashMap<i64, Vec<CommentView>>,
    albums: Vec<crate::galerias::Album>,
    per_page: usize,
    scroll: bool,
    /// cada categoría con entradas (su índice en `cats`) con sus entradas (índices en `views`)
    de_cat: Vec<(usize, Vec<usize>)>,
}

async fn cargar_sitio(cfg: &Config, db: &db::Db, blog: &Blog, settings: &Settings, con_comentarios: bool) -> Result<Sitio> {
    let (posts, views, cats) = preparar(db, blog).await?;
    let mut comentarios: HashMap<i64, Vec<CommentView>> = HashMap::new();
    if con_comentarios {
        // todos de una vez (antes, una consulta por entrada)
        let filas: Vec<db::Comment> = sqlx::query_as(
            "SELECT c.id, c.post_id, c.author_name, c.author_url, c.body, c.status, c.created_at FROM comments c JOIN posts p ON p.id = c.post_id
             WHERE p.blog_id = ? AND p.status = 'published' AND c.status = 'approved' ORDER BY c.created_at, c.id",
        )
        .bind(blog.id)
        .fetch_all(db)
        .await?;
        for c in filas {
            comentarios.entry(c.post_id).or_default().push(CommentView {
                id: c.id,
                name: c.author_name,
                url: if c.author_url.starts_with("http://") || c.author_url.starts_with("https://") { c.author_url } else { String::new() },
                date: fecha_larga(&c.created_at),
                html: render::comment_html(&c.body),
            });
        }
    }
    let de_cat = cats
        .iter()
        .enumerate()
        .filter(|(_, c)| c.n > 0)
        .map(|(i, c)| (i, views.iter().enumerate().filter(|(_, v)| v.categorias.iter().any(|x| x.name == c.name)).map(|(j, _)| j).collect()))
        .collect();
    Ok(Sitio {
        posts,
        views,
        cats,
        comentarios,
        albums: if blog.design == "mt" { Vec::new() } else { crate::galerias::leer(&cfg.uploads_dir.join(&blog.name)) },
        per_page: settings.per_page(),
        scroll: settings.scroll_continuo,
        de_cat,
    })
}

/// Hash de lo que se serializa (estable mientras no cambie el programa, ver `clave_global`)
fn huella<T: Serialize + ?Sized>(t: &T) -> u64 {
    use std::hash::Hasher;
    struct H(std::collections::hash_map::DefaultHasher);
    impl std::io::Write for H {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.write(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut h = H(Default::default());
    let _ = serde_json::to_writer(&mut h, t);
    h.0.finish()
}

fn url_indice(i: usize) -> String {
    if i == 0 { "/".to_string() } else { format!("/pagina/{}/", i + 1) }
}

fn url_categoria(slug: &str, i: usize) -> String {
    let base = categoria_path(slug);
    if i == 0 { base } else { format!("{base}pagina/{}/", i + 1) }
}

/// Las páginas del blog con su huella, en el orden en que se escriben (si dos dan el mismo fichero,
/// queda la última, como cuando se escribían una tras otra)
fn planear(s: &Sitio) -> Vec<Pagina> {
    let hv: Vec<u64> = s.views.iter().map(huella).collect();
    let pp = s.per_page;
    let mut out = Vec::new();
    let nv = s.views.len();
    let n = if nv == 0 { 1 } else { nv.div_ceil(pp) };
    for i in 0..n {
        let r = (i * pp).min(nv)..((i + 1) * pp).min(nv);
        let h = huella(&("indice", &hv[r], (i > 0).then(|| url_indice(i - 1)), (i + 1 < n).then(|| url_indice(i + 1))));
        out.push(Pagina { ruta: url_indice(i), huella: h, trabajo: Trabajo::Indice(i) });
    }
    for (k, (ci, suyas)) in s.de_cat.iter().enumerate() {
        let c = &s.cats[*ci];
        let trozos: Vec<&[usize]> = suyas.chunks(pp).collect();
        for (i, t) in trozos.iter().enumerate() {
            let hs: Vec<u64> = t.iter().map(|&j| hv[j]).collect();
            let h = huella(&("categoria", &c.name, &c.description, hs, (i > 0).then(|| url_categoria(&c.slug, i - 1)), (i + 1 < trozos.len()).then(|| url_categoria(&c.slug, i + 1))));
            out.push(Pagina { ruta: url_categoria(&c.slug, i), huella: h, trabajo: Trabajo::Categoria(k, i) });
        }
    }
    let vecina = |j: Option<usize>| j.and_then(|j| s.views.get(j)).filter(|_| s.scroll).map(|w| (&w.url, &w.title));
    for (i, (p, v)) in s.posts.iter().zip(s.views.iter()).enumerate() {
        let h = huella(&("entrada", hv[i], s.comentarios.get(&p.id), p.published_at, vecina(Some(i + 1)), vecina(i.checked_sub(1))));
        out.push(Pagina { ruta: v.url.clone(), huella: h, trabajo: Trabajo::Entrada(i) });
    }
    let cats: Vec<(&str, &str, i64)> = s.cats.iter().filter(|c| c.n > 0).map(|c| (c.name.as_str(), c.slug.as_str(), c.n)).collect();
    let lista: Vec<_> = s.posts.iter().zip(s.views.iter()).map(|(p, v)| (p.published_at, &v.url, &v.title, &v.fecha_corta, v.comment_count)).collect();
    out.push(Pagina { ruta: "/archivo/".into(), huella: huella(&("archivo", cats, lista)), trabajo: Trabajo::Archivo });
    if !s.albums.is_empty() {
        for (i, a) in s.albums.iter().enumerate() {
            out.push(Pagina { ruta: a.url.clone(), huella: huella(&("galeria", a)), trabajo: Trabajo::Galeria(i) });
        }
        out.push(Pagina { ruta: "/galerias/".into(), huella: huella(&("galerias", &s.albums)), trabajo: Trabajo::Galerias });
    }
    out.push(Pagina { ruta: "/404.html".into(), huella: huella("404"), trabajo: Trabajo::NoEncontrada });
    // si dos dan el mismo fichero, queda la última
    let mut vistas = std::collections::HashSet::new();
    let mut out: Vec<Pagina> = out.into_iter().rev().filter(|p| vistas.insert(safe_file(Path::new(""), &p.ruta).ok())).collect();
    out.reverse();
    out
}

/// Lo que comparten todas las páginas al generar el blog
fn contexto_paginas(cfg: &Config, blog: &Blog, settings: &Settings, s: &Sitio, css_version: &str) -> minijinja::Value {
    context! {
        // scroll continuo: el JS lo sirve el panel (la CSP de los blogs solo deja ese fichero)
        scroll_js => settings.scroll_continuo.then(|| format!("{}{}", cfg.panel_url, scroll_js_ruta())),
        // lectores de cada entrada: un hueco junto a la fecha que rellena este JS (ver web/lectores.rs)
        lectores_js => settings.lectores.then(|| format!("{}{}", cfg.panel_url, crate::web::lectores::js_ruta())),
        ..contexto_base(cfg, blog, settings, &s.views, &s.cats, css_version)
    }
}

/// El HTML de una página (sin Open Graph ni baliza: eso lo pone `pagina_final`)
fn renderizar(cfg: &Config, blog: &Blog, s: &Sitio, base_ctx: &minijinja::Value, t: Trabajo) -> Result<String> {
    let pp = s.per_page;
    let views = &s.views;
    Ok(match t {
        Trabajo::Indice(i) => {
            let nv = views.len();
            let n = if nv == 0 { 1 } else { nv.div_ceil(pp) };
            let chunk = &views[(i * pp).min(nv)..((i + 1) * pp).min(nv)];
            env().get_template("index.html")?.render(context! {
                ..base_ctx.clone(),
                ..context! {
                    posts => Serde(chunk),
                    prev_url => if i > 0 { Some(url_indice(i - 1)) } else { None },
                    next_url => if i + 1 < n { Some(url_indice(i + 1)) } else { None },
                }
            })?
        }
        Trabajo::Categoria(k, i) => {
            let (ci, suyas) = &s.de_cat[k];
            let c = &s.cats[*ci];
            let suyas: Vec<&PostView> = suyas.iter().map(|&j| &views[j]).collect();
            let trozos: Vec<&[&PostView]> = suyas.chunks(pp).collect();
            env().get_template("index.html")?.render(context! {
                ..base_ctx.clone(),
                ..context! {
                    posts => Serde(trozos[i]), categoria => &c.name, categoria_desc => &c.description,
                    prev_url => if i > 0 { Some(url_categoria(&c.slug, i - 1)) } else { None },
                    next_url => if i + 1 < trozos.len() { Some(url_categoria(&c.slug, i + 1)) } else { None },
                }
            })?
        }
        Trabajo::Entrada(i) => {
            let (p, v) = (&s.posts[i], &views[i]);
            // con scroll continuo, enlaces a la entrada anterior (más antigua) y la siguiente: sin JS se
            // navega con ellos y el JS va cargando debajo la anterior
            let vecina = |j: Option<usize>| j.and_then(|j| views.get(j)).filter(|_| s.scroll).map(|w| context! { url => &w.url, title => &w.title });
            let sin: Vec<CommentView> = Vec::new();
            env().get_template("post.html")?.render(context! {
                ..base_ctx.clone(),
                ..context! {
                    post => Serde(v),
                    comments => Serde(s.comentarios.get(&p.id).unwrap_or(&sin)),
                    moderated => blog.moderate_comments == 1,
                    comment_action => format!("{}/comentar/{}", cfg.panel_url, p.id),
                    entrada_anterior => vecina(Some(i + 1)),
                    entrada_siguiente => vecina(i.checked_sub(1)),
                }
            })?
        }
        Trabajo::Archivo => {
            // Archivo por meses
            #[derive(Serialize)]
            struct Month<'a> {
                label: String,
                posts: Vec<&'a PostView>,
            }
            let mut months: Vec<Month> = Vec::new();
            for (p, v) in s.posts.iter().zip(views.iter()) {
                use chrono::Datelike;
                let label = p.published_at.map(|d| format!("{} de {}", MESES[d.month0() as usize], d.year())).unwrap_or_default();
                match months.last_mut() {
                    Some(m) if m.label == label => m.posts.push(v),
                    _ => months.push(Month { label, posts: vec![v] }),
                }
            }
            env().get_template("archive.html")?.render(context! { ..base_ctx.clone(), ..context! { months => Serde(months) } })?
        }
        // Álbumes de fotos (ver galerias.rs): una página por álbum y un índice
        Trabajo::Galeria(i) => env().get_template("galeria.html")?.render(context! { ..base_ctx.clone(), ..context! { album => Serde(&s.albums[i]) } })?,
        Trabajo::Galerias => env().get_template("galerias.html")?.render(context! { ..base_ctx.clone(), ..context! { albums => Serde(&s.albums) } })?,
        Trabajo::NoEncontrada => env().get_template("404.html")?.render(base_ctx.clone())?,
    })
}

/// Lo que se recuerda de la última vez que se generó un blog (ver `actualizar_blog`).
/// En <data_dir>/generado/<blog>.json, fuera de lo que se sirve.
#[derive(Serialize, serde::Deserialize, Default)]
struct Estado {
    /// lo que es igual en todo el blog (ver `clave_global`): si cambia, se hace entero
    clave: String,
    /// la barra lateral tal como está en las páginas
    lateral: String,
    /// huella de cada página (ruta en el blog)
    paginas: HashMap<String, u64>,
    /// páginas que llevan a la dirección nueva de una entrada (ruta → huella del contenido)
    mudadas: HashMap<String, u64>,
    /// direcciones que dan 410 (.borrados/<ruta>)
    borrados: Vec<String>,
    /// huella de lo que el blog pone en la portada de www
    portada: u64,
    /// tarjeta de cada entrada (dirección → (imagen de la que sale, tarjeta)), para no volver a mirar
    /// las imágenes de todas cuando se corren las páginas de la portada
    tarjetas: HashMap<String, (String, Tarjeta)>,
    /// resumen de cada entrada (dirección → (huella del texto, resumen)), por lo mismo
    resumenes: HashMap<String, (u64, String)>,
}

/// Cambia con el formato del estado (si se toca `Estado` o las huellas, subirlo)
const ESTADO_VERSION: u32 = 2;

fn ruta_estado(cfg: &Config, nombre: &str) -> PathBuf {
    cfg.data_dir.join("generado").join(format!("{nombre}.json"))
}

fn leer_estado(cfg: &Config, nombre: &str) -> Option<Estado> {
    serde_json::from_slice(&std::fs::read(ruta_estado(cfg, nombre)).ok()?).ok()
}

/// Sin estado, la próxima vez se hace el blog entero (así, si algo se corta a medias, se arregla solo)
fn borrar_estado(cfg: &Config, nombre: &str) {
    let _ = std::fs::remove_file(ruta_estado(cfg, nombre));
}

fn guardar_estado(cfg: &Config, nombre: &str, e: &Estado) {
    let r = serde_json::to_vec(e).map_err(anyhow::Error::from).and_then(|b| escribir_atomico(&ruta_estado(cfg, nombre), &b));
    if let Err(e) = r {
        tracing::warn!("blog {nombre}: no se guarda el estado de la generación: {e:#}");
    }
}

/// Lo que es igual en todas las páginas de un blog: el blog (diseño, ajustes...), la versión del
/// programa (plantillas, código) y la configuración. Si cambia, el blog se hace entero.
fn clave_global(cfg: &Config, blog: &Blog, cuarentena: bool, legacy: Option<i64>, carpeta_vieja: Option<&str>) -> String {
    let exe = std::env::current_exe()
        .ok()
        .and_then(|e| std::fs::metadata(e).ok())
        .map(|m| (m.len(), m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos() as u64)));
    let h = huella(&(
        ESTADO_VERSION,
        blog,
        exe,
        &cfg.panel_url,
        &cfg.scheme,
        &cfg.base_domain,
        &cfg.websub_hub,
        cuarentena,
        legacy,
        carpeta_vieja,
        crate::poster::hay_ffmpeg(),
    ));
    format!("{h:016x}")
}

/// (legacy_mt_id, legacy_dir) del blog: las marcas .nuevo y .desde-html
async fn marcas(db: &db::Db, blog_id: i64) -> Result<(Option<i64>, Option<String>)> {
    Ok(sqlx::query_as("SELECT legacy_mt_id, legacy_dir FROM blogs WHERE id = ?").bind(blog_id).fetch_one(db).await?)
}

/// Huella de lo que el blog pone en la portada de www (sus últimas entradas, ver portada.rs)
fn huella_portada(posts: &[Post]) -> u64 {
    let v: Vec<_> = posts.iter().take(50).map(|p| (p.id, &p.title, post_path(p), &p.body_html, p.published_at)).collect();
    huella(&v)
}

/// Lápidas (direcciones que dan 410) y direcciones antiguas de entradas que cambiaron de dirección
async fn lapidas_y_mudadas(db: &db::Db, blog_id: i64) -> Result<(Vec<String>, Vec<(String, i64)>)> {
    // URLs antiguas de entradas importadas que ya no se publican.
    // Apache responde 410 si existe .borrados/<ruta>, en vez de servir la copia vieja.
    let mut gone: Vec<String> = sqlx::query_scalar("SELECT path FROM tombstones WHERE blog_id = ?").bind(blog_id).fetch_all(db).await?;
    gone.extend(
        sqlx::query_scalar::<_, String>("SELECT legacy_path FROM posts WHERE blog_id = ? AND status = 'draft' AND legacy_path IS NOT NULL")
            .bind(blog_id)
            .fetch_all(db)
            .await?,
    );
    // Direcciones antiguas de entradas que cambiaron de dirección: una página que lleva a la actual
    // (si la entrada ya no se publica, la dirección vieja da 410 como las borradas)
    // (las de entradas programadas, aún no: 404 hasta su hora, nunca 410)
    let mudadas: Vec<(String, i64)> = sqlx::query_as(
        "SELECT r.path, r.post_id FROM post_redirects r JOIN posts p ON p.id = r.post_id WHERE r.blog_id = ? AND p.status != 'scheduled'",
    )
    .bind(blog_id)
    .fetch_all(db)
    .await?;
    Ok((gone, mudadas))
}

/// Escribe un fichero sin que nadie lo vea a medias: en uno temporal al lado y luego se cambia por él
fn escribir_atomico(f: &Path, datos: &[u8]) -> Result<()> {
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = f.with_file_name(format!(".{}.zl-tmp", f.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()));
    std::fs::write(&tmp, datos).with_context(|| format!("escribiendo {}", tmp.display()))?;
    std::fs::rename(&tmp, f).with_context(|| format!("escribiendo {}", f.display()))?;
    Ok(())
}

/// Quita las carpetas que se quedaron vacías, de `dir` hacia arriba (sin llegar a `raiz`)
fn quitar_vacias(raiz: &Path, dir: Option<&Path>) {
    let mut d = dir;
    while let Some(x) = d {
        if x == raiz || !x.starts_with(raiz) || std::fs::remove_dir(x).is_err() {
            break;
        }
        d = x.parent();
    }
}

/// Cambia la barra lateral de una página ya escrita. false si no está una sola vez (entonces se rehace).
fn cambiar_lateral(root: &Path, ruta: &str, vieja: &str, nueva: &str) -> Result<bool> {
    let f = safe_file(root, ruta)?;
    let Ok(html) = std::fs::read_to_string(&f) else { return Ok(false) };
    let mut m = html.match_indices(vieja);
    let (Some((i, _)), None) = (m.next(), m.next()) else { return Ok(false) };
    escribir_atomico(&f, format!("{}{nueva}{}", &html[..i], &html[i + vieja.len()..]).as_bytes())?;
    Ok(true)
}

/// %20 → espacio, etc. (las direcciones de las copias reducidas van así, ver og::en_url)
fn sin_porcentajes(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(a), Some(c)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((a * 16 + c) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Ficheros del propio blog que usa una página (imágenes, pósteres, copias para compartir...)
fn ficheros_usados(html: &str, blog_url: &str, out: &mut std::collections::HashSet<String>) {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r#"(?i)\s(?:src|poster|content|href)\s*=\s*["']([^"'<>]+)["']"#).unwrap());
    for c in re.captures_iter(html) {
        let v = c[1].replace("&amp;", "&");
        let ruta = match v.strip_prefix(blog_url) {
            Some(r) if r.starts_with('/') => r,
            Some(_) => continue,
            None if v.starts_with('/') && !v.starts_with("//") => v.as_str(),
            None => continue,
        };
        let ruta = ruta.split(['#', '?']).next().unwrap_or("");
        if ruta.ends_with('/') || ruta.ends_with(".html") {
            continue;
        }
        out.insert(sin_porcentajes(ruta));
    }
}

/// Pone en el blog publicado los ficheros subidos (o hechos al generar: copias para compartir,
/// tarjetas, pósteres) que usan las páginas que se acaban de escribir, si no están ya.
fn enlazar_usados(cfg: &Config, nombre: &str, root: &Path, usados: &std::collections::HashSet<String>) -> Result<usize> {
    let subidas = cfg.uploads_dir.join(nombre);
    // lo que se hace al generar va en compartir/ con sus ficheros de al lado (.franjas...): también
    let mut usados = usados.clone();
    let carpetas: std::collections::HashSet<String> =
        usados.iter().filter(|r| r.starts_with("/compartir/")).filter_map(|r| r.rsplit_once('/').map(|x| x.0.to_string())).collect();
    for c in carpetas {
        let Ok(rel) = crate::media::safe_rel(c.trim_start_matches('/')) else { continue };
        for f in std::fs::read_dir(subidas.join(rel)).into_iter().flatten().flatten() {
            usados.insert(format!("{c}/{}", f.file_name().to_string_lossy()));
        }
    }
    let mut n = 0;
    for r in &usados {
        let Ok(rel) = crate::media::safe_rel(r.trim_start_matches('/')) else { continue };
        let origen = subidas.join(rel);
        let Ok(m) = std::fs::metadata(&origen) else { continue };
        if !m.is_file() {
            continue;
        }
        let destino = root.join(rel);
        if std::fs::metadata(&destino).is_ok_and(|d| d.len() == m.len()) {
            continue;
        }
        if let Some(d) = destino.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = destino.with_file_name(format!(".{}.zl-tmp", destino.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()));
        let _ = std::fs::remove_file(&tmp);
        if std::fs::hard_link(&origen, &tmp).is_err() {
            std::fs::copy(&origen, &tmp)?;
        }
        std::fs::rename(&tmp, &destino)?;
        n += 1;
    }
    Ok(n)
}

/// Regenera un blog completo.
pub async fn build_blog(cfg: &Config, db: &db::Db, blog_id: i64) -> Result<()> {
    let candado = candado(blog_id);
    let _guard = candado.lock().await;
    let blog = db::blog_by_id(db, blog_id).await?.context("blog no existe")?;
    construir(cfg, db, &blog).await
}

/// Regenera lo que cambió de un blog desde la última vez que se generó: al guardar, publicar o
/// borrar una entrada. Las páginas cuya huella no cambió se quedan como están (si cambió la barra
/// lateral, se cambia solo ella); se escriben sobre el blog publicado, cada fichero en uno temporal
/// que luego se cambia por el bueno. Si no se puede saber con seguridad qué cambió (blogs con
/// plantilla de MT o en cuarentena, otro diseño u otra versión del programa, sin estado), o algo
/// falla, el blog entero, como `build_blog`.
pub async fn actualizar_blog(cfg: &Config, db: &db::Db, blog_id: i64) -> Result<()> {
    let candado = candado(blog_id);
    let _guard = candado.lock().await;
    let blog = db::blog_by_id(db, blog_id).await?.context("blog no existe")?;
    match actualizar(cfg, db, &blog).await {
        Ok(true) => Ok(()),
        Ok(false) => construir(cfg, db, &blog).await,
        Err(e) => {
            tracing::warn!("blog {}: no se pudo regenerar solo lo cambiado, se hace entero: {e:#}", blog.name);
            construir(cfg, db, &blog).await
        }
    }
}

/// Ver `actualizar_blog`. false: hay que hacer el blog entero.
async fn actualizar(cfg: &Config, db: &db::Db, blog: &Blog) -> Result<bool> {
    let started = std::time::Instant::now();
    let root = cfg.sites_dir.join(&blog.name);
    if blog.design == "mt" || !root.is_dir() {
        return Ok(false);
    }
    let cuarentena = crate::cuarentena::en_cuarentena(db, blog.id).await?;
    if cuarentena {
        return Ok(false);
    }
    let (legacy, carpeta_vieja) = marcas(db, blog.id).await?;
    let clave = clave_global(cfg, blog, cuarentena, legacy, carpeta_vieja.as_deref());
    let Some(viejo) = leer_estado(cfg, &blog.name).filter(|e| e.clave == clave) else { return Ok(false) };
    borrar_estado(cfg, &blog.name);
    let settings = Settings::parse(&blog.settings);
    let mut sitio = cargar_sitio(cfg, db, blog, &settings, true).await?;
    let plan = planear(&sitio);
    let t_datos = started.elapsed();

    let css = themes::blog_css(&blog.theme, &settings);
    let css_version = &hex::encode(<sha2::Sha256 as sha2::Digest>::digest(css.as_bytes()))[..10];
    let base_ctx = contexto_paginas(cfg, blog, &settings, &sitio, css_version);
    let lateral = env().get_template("lateral.html")?.render(base_ctx.clone())?;

    let mut rehacer: Vec<bool> = plan.iter().map(|p| viejo.paginas.get(&p.ruta) != Some(&p.huella)).collect();
    // la barra lateral está en todas las páginas: en las que no cambia nada más, se cambia solo ella
    let mut con_lateral = 0;
    if lateral != viejo.lateral {
        let otras: Vec<usize> = (0..plan.len()).filter(|&i| !rehacer[i]).collect();
        if viejo.lateral.is_empty() {
            otras.iter().for_each(|&i| rehacer[i] = true);
        } else {
            // son miles de ficheros: entre varios hilos
            let hilos = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2).clamp(1, 8);
            let trozo = otras.len().div_ceil(hilos).max(1);
            let hechas: Vec<(usize, bool)> = std::thread::scope(|sc| {
                let tareas: Vec<_> = otras
                    .chunks(trozo)
                    .map(|t| {
                        let (root, plan, vieja, nueva) = (&root, &plan, &viejo.lateral, &lateral);
                        sc.spawn(move || t.iter().map(|&i| (i, cambiar_lateral(root, &plan[i].ruta, vieja, nueva).unwrap_or(false))).collect::<Vec<_>>())
                    })
                    .collect();
                tareas.into_iter().flat_map(|t| t.join().unwrap_or_default()).collect()
            });
            for (i, bien) in hechas {
                if bien {
                    con_lateral += 1;
                } else {
                    rehacer[i] = true;
                }
            }
        }
    }
    let t_lateral = started.elapsed();

    // Open Graph y tarjetas, solo de lo que sale en las páginas que se rehacen
    let mut entradas = Vec::new();
    let mut en_listas = std::collections::BTreeSet::new();
    for (p, _) in plan.iter().zip(&rehacer).filter(|x| *x.1) {
        match p.trabajo {
            Trabajo::Entrada(j) => entradas.push(j),
            Trabajo::Indice(i) => en_listas.extend((i * sitio.per_page).min(sitio.views.len())..((i + 1) * sitio.per_page).min(sitio.views.len())),
            Trabajo::Categoria(k, i) => en_listas.extend(sitio.de_cat[k].1.chunks(sitio.per_page).nth(i).unwrap_or(&[]).iter().copied()),
            _ => {}
        }
    }
    let posts_og: Vec<&Post> = entradas.iter().map(|&j| &sitio.posts[j]).collect();
    let mut con_videos = posts_og.clone();
    con_videos.extend(en_listas.iter().filter(|j| !entradas.contains(j)).map(|&j| &sitio.posts[j]));
    let og = og_del_blog(cfg, blog, &settings, &posts_og, &con_videos).await;
    let usadas: Vec<usize> = entradas.iter().copied().chain(en_listas.iter().copied().filter(|j| !entradas.contains(j))).collect();
    let mut resumenes = viejo.resumenes;
    con_resumenes(&sitio.posts, &mut sitio.views, &usadas, &mut resumenes);
    let mut tarjetas = viejo.tarjetas;
    let mut calcular = Vec::new();
    for &j in &en_listas {
        let v = &mut sitio.views[j];
        match tarjetas.get(&v.url) {
            Some((src, t)) if *src == v.imagen => {
                (v.imagen, v.imagen_video, v.imagen_estilo, v.video_crudo) = t.clone();
            }
            _ => calcular.push(j),
        }
    }
    if !calcular.is_empty() {
        let pares = calcular.iter().map(|&j| (sitio.views[j].url.clone(), sitio.views[j].imagen.clone())).collect();
        let nuevas = tarjetas_de(cfg, &blog.name, &og.posteres, pares).await.context("tarjetas")?;
        for (&j, n) in calcular.iter().zip(nuevas) {
            let v = &mut sitio.views[j];
            let src = v.imagen.clone();
            con_tarjeta(v, n);
            tarjetas.insert(v.url.clone(), (src, tarjeta_de(v)));
        }
    }
    let urls: std::collections::HashSet<&str> = sitio.views.iter().map(|v| v.url.as_str()).collect();
    tarjetas.retain(|u, _| urls.contains(u.as_str()));
    resumenes.retain(|u, _| urls.contains(u.as_str()));
    let t_og = started.elapsed();

    // primero las entradas y luego lo que las enlaza
    let mut orden: Vec<usize> = (0..plan.len()).filter(|&i| rehacer[i]).collect();
    orden.sort_by_key(|&i| !matches!(plan[i].trabajo, Trabajo::Entrada(_)));
    let blog_url = cfg.blog_url(&blog.name);
    let mut usados = std::collections::HashSet::new();
    for &i in &orden {
        let p = &plan[i];
        let html = renderizar(cfg, blog, &sitio, &base_ctx, p.trabajo)?;
        let html = pagina_final(&p.ruta, &html, (!matches!(p.trabajo, Trabajo::NoEncontrada)).then_some(&og));
        ficheros_usados(&html, &blog_url, &mut usados);
        escribir_atomico(&safe_file(&root, &p.ruta)?, html.as_bytes())?;
    }
    let t_paginas = started.elapsed();

    // Feeds
    let feeds = crate::feeds::generar(cfg, blog, &sitio.posts);
    let feed_cambia = std::fs::read_to_string(root.join("feed.xml")).ok().as_deref() != Some(feeds[0].1.as_str());
    for (ruta, xml) in &feeds {
        let f = safe_file(&root, ruta)?;
        if std::fs::read_to_string(&f).ok().as_deref() != Some(xml.as_str()) {
            escribir_atomico(&f, xml.as_bytes())?;
        }
    }

    // lo que ya existe en el blog entero cuando se miran las direcciones antiguas (ver `construir`)
    let mut generados: std::collections::HashSet<PathBuf> = plan.iter().filter_map(|p| safe_file(Path::new(""), &p.ruta).ok()).collect();
    generados.extend(feeds.iter().filter_map(|(r, _)| safe_file(Path::new(""), r).ok()));
    generados.insert(PathBuf::from("estilo.css"));
    for id in themes::fuentes_usadas(&blog.theme, &settings) {
        for f in themes::FICHEROS.iter().filter(|f| f.0 == id) {
            generados.insert(Path::new("fuentes").join(f.2));
        }
    }
    let (mut gone, viejas) = lapidas_y_mudadas(db, blog.id).await?;
    let mut mudadas = HashMap::new();
    for (vieja, post_id) in viejas {
        match sitio.posts.iter().find(|p| p.id == post_id) {
            Some(p) => {
                let nueva = post_path(p);
                let Ok(rel) = safe_file(Path::new(""), &vieja) else { continue };
                if nueva == sin_php(&vieja) || generados.contains(&rel) {
                    continue;
                }
                let html = pagina_mudada(&format!("{blog_url}{nueva}"), &p.title);
                let h = huella(&html);
                if viejo.mudadas.get(&vieja) != Some(&h) || !root.join(&rel).is_file() {
                    escribir_atomico(&root.join(&rel), html.as_bytes())?;
                }
                generados.insert(rel);
                mudadas.insert(vieja, h);
            }
            None => gone.push(vieja),
        }
    }
    // lo que ya no está: fuera
    let ahora: std::collections::HashSet<&str> = plan.iter().map(|p| p.ruta.as_str()).chain(mudadas.keys().map(|k| k.as_str())).collect();
    let mut quitadas = 0;
    for ruta in viejo.paginas.keys().chain(viejo.mudadas.keys()) {
        if ahora.contains(ruta.as_str()) {
            continue;
        }
        let Ok(f) = safe_file(&root, ruta) else { continue };
        if generados.contains(f.strip_prefix(&root).unwrap_or(&f)) {
            continue;
        }
        if std::fs::remove_file(&f).is_ok() {
            quitadas += 1;
        }
        quitar_vacias(&root, f.parent());
    }
    let borrados = root.join(".borrados");
    for g in &gone {
        if let Ok(f) = safe_file(&borrados, g) {
            if !f.exists() {
                escribir_atomico(&f, b"")?;
            }
        }
    }
    let siguen: std::collections::HashSet<&str> = gone.iter().map(|g| g.as_str()).collect();
    for g in viejo.borrados.iter().filter(|g| !siguen.contains(g.as_str())) {
        if let Ok(f) = safe_file(&borrados, g) {
            let _ = std::fs::remove_file(&f);
            quitar_vacias(&root, f.parent());
        }
    }
    let enlazados = enlazar_usados(cfg, &blog.name, &root, &usados)?;

    let portada = huella_portada(&sitio.posts);
    let portada_cambia = portada != viejo.portada;
    guardar_estado(cfg, &blog.name, &Estado {
        clave,
        lateral,
        paginas: plan.iter().map(|p| (p.ruta.clone(), p.huella)).collect(),
        mudadas,
        borrados: gone,
        portada,
        tarjetas,
        resumenes,
    });
    let s = |d: std::time::Duration| d.as_secs_f64();
    tracing::info!(
        "blog {} actualizado (incremental): {} páginas rehechas, {} con la barra lateral nueva, {} quitadas, {} ficheros enlazados, de {} en {:.2}s (datos {:.2}s, lateral {:.2}s, og {:.2}s, paginas {:.2}s, resto {:.2}s)",
        blog.name,
        orden.len(),
        con_lateral,
        quitadas,
        enlazados,
        plan.len(),
        s(started.elapsed()),
        s(t_datos),
        s(t_lateral - t_datos),
        s(t_og - t_lateral),
        s(t_paginas - t_og),
        s(started.elapsed() - t_paginas),
    );
    crate::cdn::blog_cambiado(cfg, &blog.name);
    if feed_cambia {
        crate::feeds::avisar_hub(cfg, &blog.name);
    }
    // la portada de www, solo si cambió lo que el blog pone en ella
    if portada_cambia && !SIN_PORTADA.load(std::sync::atomic::Ordering::Relaxed) {
        let t = std::time::Instant::now();
        match crate::portada::generar(cfg, db).await {
            Ok(()) => tracing::info!("portada generada en {:.1}s", t.elapsed().as_secs_f64()),
            Err(e) => tracing::warn!("no se pudo generar la portada: {e:#}"),
        }
    }
    Ok(true)
}

/// Regenera un blog completo (con el candado ya cogido).
async fn construir(cfg: &Config, db: &db::Db, blog: &Blog) -> Result<()> {
    let blog = blog.clone();
    borrar_estado(cfg, &blog.name);
    let started = std::time::Instant::now();
    // tiempos por fase, para el log (saber dónde se va el tiempo al publicar)
    let mut fases: Vec<(&str, std::time::Duration)> = Vec::new();
    let mut marca = std::time::Instant::now();
    let mut fase = |n: &'static str, fases: &mut Vec<(&str, std::time::Duration)>| {
        fases.push((n, marca.elapsed()));
        marca = std::time::Instant::now();
    };
    let settings = Settings::parse(&blog.settings);
    let mut sitio = cargar_sitio(cfg, db, &blog, &settings, blog.design != "mt").await?;
    // las huellas, de las vistas sin tarjetas
    let plan = if blog.design == "mt" { Vec::new() } else { planear(&sitio) };
    let todas: Vec<usize> = (0..sitio.views.len()).collect();
    let mut resumenes = HashMap::new();
    con_resumenes(&sitio.posts, &mut sitio.views, &todas, &mut resumenes);
    fase("datos", &mut fases);
    let todos: Vec<&Post> = sitio.posts.iter().collect();
    let og = og_del_blog(cfg, &blog, &settings, &todos, &todos).await;
    fase("og", &mut fases);
    let srcs: Vec<String> = sitio.views.iter().map(|v| v.imagen.clone()).collect();
    sitio.views = con_tarjetas(cfg, &blog.name, &og.posteres, std::mem::take(&mut sitio.views)).await;
    let tarjetas: HashMap<String, (String, Tarjeta)> = sitio.views.iter().zip(srcs).map(|(v, src)| (v.url.clone(), (src, tarjeta_de(v)))).collect();
    fase("tarjetas", &mut fases);
    let posts = &sitio.posts;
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
    let mut lateral = String::new();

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
        // tipografías de zonalibre que usan sus hojas de estilo (/fuentes/x.woff2): van con el blog
        crate::nuevas::poner_fuentes(&tmp, &files)?;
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
        let base_ctx = contexto_paginas(cfg, &blog, &settings, &sitio, css_version);
        lateral = env().get_template("lateral.html")?.render(base_ctx.clone())?;
        for p in &plan {
            let html = renderizar(cfg, &blog, &sitio, &base_ctx, p.trabajo)?;
            match p.trabajo {
                Trabajo::NoEncontrada => write(&tmp, &p.ruta, &html)?,
                _ => write_og(&tmp, &p.ruta, &html, og)?,
            }
        }
    } // fin del modo de temas de zonalibre
    fase("paginas", &mut fases);

    // Feeds (los de siempre y las direcciones de Movable Type), también en los blogs con plantillas
    // de MT: sustituyen a los que hicieran sus plantillas. Ver feeds.rs.
    let feeds = crate::feeds::generar(cfg, &blog, posts);
    let feed_cambia = std::fs::read_to_string(root.join("feed.xml")).ok().as_deref() != Some(feeds[0].1.as_str());
    for (ruta, xml) in &feeds {
        write(&tmp, ruta, xml)?;
    }

    // Lápidas y direcciones antiguas (ver `lapidas_y_mudadas`)
    let (mut gone, viejas) = lapidas_y_mudadas(db, blog.id).await?;
    let mut mudadas = HashMap::new();
    for (vieja, post_id) in viejas {
        match posts.iter().find(|p| p.id == post_id) {
            Some(p) => {
                let nueva = post_path(p);
                let Ok(f) = safe_file(&tmp, &vieja) else { continue };
                if nueva == sin_php(&vieja) || f.exists() {
                    continue;
                }
                let html = pagina_mudada(&format!("{}{}", cfg.blog_url(&blog.name), nueva), &p.title);
                write(&tmp, &vieja, &html)?;
                mudadas.insert(vieja, huella(&html));
            }
            None => gone.push(vieja),
        }
    }
    for g in &gone {
        if let Ok(f) = safe_file(&tmp.join(".borrados"), g) {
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
    let (legacy, carpeta_vieja) = marcas(db, blog.id).await?;
    if legacy.is_none() {
        std::fs::write(tmp.join(".nuevo"), "")?;
    }
    // Blogs recuperados del HTML de la copia antigua (importar-html-mt): tienen carpeta antigua pero
    // no venían de la base de MT. Con esta marca, Apache lleva www.zonalibre.org/blog/<nombre>/...
    // al blog nuevo en vez de servir la copia vieja (con su publicidad).
    // JavaScript propio permitido (lo activa quien administra zonalibre): con esta marca, Apache pone a
    // este blog la CSP que deja sus ficheros .js (deploy/apache-zonalibre-blogs-nuevos.conf)
    if sqlx::query_scalar::<_, bool>("SELECT js_propio FROM blogs WHERE id = ?").bind(blog.id).fetch_one(db).await? {
        std::fs::write(tmp.join(".con-js"), "")?;
    }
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

    // las vistas previas de plantillas que siguen vivas (ver nuevas.rs)
    crate::nuevas::conservar_vistas(&root, &tmp);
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
    // lo que hace falta para que la próxima vez se rehaga solo lo que cambie (ver `actualizar_blog`)
    if blog.design != "mt" && !cuarentena {
        guardar_estado(cfg, &blog.name, &Estado {
            clave: clave_global(cfg, &blog, cuarentena, legacy, carpeta_vieja.as_deref()),
            lateral,
            paginas: plan.iter().map(|p| (p.ruta.clone(), p.huella)).collect(),
            mudadas,
            borrados: gone,
            portada: huella_portada(posts),
            tarjetas,
            resumenes,
        });
    }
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
    fn piezas_del_incremental() {
        assert_eq!(sin_porcentajes("/compartir/a%20b%C3%B1.jpg"), "/compartir/a bñ.jpg");
        assert_eq!(sin_porcentajes("/x%2"), "/x%2");
        let mut u = std::collections::HashSet::new();
        ficheros_usados(
            r#"<img src="/imagenes/a.jpg?v=1"> <meta property="og:image" content="https://b.zonalibre.org/compartir/x%20y.jpg"> <a href="/2024/01/e.html"> <img src="https://otro.org/z.jpg"> <video poster="//c.org/p.jpg">"#,
            "https://b.zonalibre.org",
            &mut u,
        );
        let mut u: Vec<_> = u.into_iter().collect();
        u.sort();
        assert_eq!(u, vec!["/compartir/x y.jpg", "/imagenes/a.jpg"]);
        let d = std::env::temp_dir().join(format!("zl-lateral-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("a")).unwrap();
        std::fs::write(d.join("a/index.html"), "<main>x</main><aside>vieja</aside>").unwrap();
        assert!(cambiar_lateral(&d, "/a/", "<aside>vieja</aside>", "<aside>nueva</aside>").unwrap());
        assert_eq!(std::fs::read_to_string(d.join("a/index.html")).unwrap(), "<main>x</main><aside>nueva</aside>");
        // si no está (o está dos veces), no se toca: se rehace la página
        assert!(!cambiar_lateral(&d, "/a/", "<aside>vieja</aside>", "<aside>otra</aside>").unwrap());
        assert!(!cambiar_lateral(&d, "/no/", "x", "y").unwrap());
        quitar_vacias(&d, Some(&d.join("b/c")));
        std::fs::create_dir_all(d.join("b/c")).unwrap();
        quitar_vacias(&d, Some(&d.join("b/c")));
        assert!(!d.join("b").exists() && d.exists());
        std::fs::remove_dir_all(&d).unwrap();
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
