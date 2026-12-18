//! Portada de www.zonalibre.org: «Últimos Post en Zonalibre» y «Cromos», como la antigua index.php,
//! pero en una página estática que se regenera cada vez que se genera un blog.
//! La hora relativa («hace 3 h») la calcula el navegador.

use crate::config::Config;
use crate::db::{self, Db, Post};
use crate::generator;
use anyhow::Result;
use chrono::Datelike;
use minijinja::{context, Environment};
use serde::Serialize;
use std::sync::OnceLock;

/// Blogs que la portada antigua no mostraba (ids de Movable Type). Tampoco salen los blogs en
/// cuarentena (ver cuarentena.rs).
const OCULTOS: [i64; 8] = [9022, 343, 537, 228, 750, 2762, 5014, 5495];
const CUANTOS: i64 = 50;
/// Solo lo publicado en el último año
const DIAS: i64 = 365;
const MAX_CROMOS: usize = 18;
const MESES: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

#[derive(Serialize)]
struct Fila {
    t: i64,
    dia: String,
    blog: String,
    blog_url: String,
    url: String,
    titulo: String,
    descripcion: String,
}

#[derive(Serialize)]
struct Cromo {
    nombre: String,
    url: String,
    img: String,
}

fn env() -> &'static Environment<'static> {
    static ENV: OnceLock<Environment<'static>> = OnceLock::new();
    ENV.get_or_init(|| {
        let mut e = Environment::new();
        e.set_formatter(crate::render::template_formatter);
        e.add_template("boton-crea.html", include_str!("../templates/www/boton-crea.html")).unwrap();
        e.add_template("portada.html", include_str!("../templates/www/portada.html")).unwrap();
        e.add_template("blogs.html", include_str!("../templates/www/blogs.html")).unwrap();
        e
    })
}

/// Corta a `n` caracteres con "..." (como la portada antigua)
fn cortar(s: &str, n: usize) -> String {
    if s.chars().count() > n { format!("{}...", s.chars().take(n).collect::<String>()) } else { s.to_string() }
}

/// Texto plano de un trozo de HTML, en una línea
fn texto(html: &str) -> String {
    let t = ammonia::Builder::empty().clean(html).to_string();
    let t = t.replace("&amp;", "&").replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'");
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub async fn generar(cfg: &Config, db: &Db) -> Result<()> {
    let Some(dir) = &cfg.portada_dir else { return Ok(()) };
    let ocultos = OCULTOS.map(|i| i.to_string()).join(",");
    let filas: Vec<(i64, String, String, Option<String>)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT p.id, b.name, b.title, b.legacy_dir FROM posts p JOIN blogs b ON b.id = p.blog_id
         WHERE p.status = 'published' AND p.published_at <= ? AND p.published_at > ? AND b.cuarentena = 0 AND (b.legacy_mt_id IS NULL OR b.legacy_mt_id NOT IN ({ocultos}))
         ORDER BY p.published_at DESC, p.id DESC LIMIT {CUANTOS}"
    )))
    .bind(db::now())
    .bind(db::now() - chrono::Duration::days(DIAS))
    .fetch_all(db)
    .await?;
    let ids = filas.iter().map(|f| f.0.to_string()).collect::<Vec<_>>().join(",");
    let todos: Vec<Post> = if ids.is_empty() {
        Vec::new()
    } else {
        sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT {} FROM posts WHERE id IN ({ids})", db::POST_COLS))).fetch_all(db).await?
    };
    let mut posts = Vec::new();
    let mut cromos: Vec<Cromo> = Vec::new();
    for (id, nombre, titulo_blog, legacy_dir) in filas {
        let Some(p) = todos.iter().find(|p| p.id == id) else { continue };
        let Some(fecha) = p.published_at else { continue };
        let blog_url = cfg.blog_url(&nombre);
        let titulo = crate::render::sin_etiquetas(&p.title);
        let titulo = if titulo.trim().is_empty() { "[Sin Titulo]".to_string() } else { cortar(&titulo.to_lowercase(), 40) };
        let blog = cortar(&crate::render::sin_etiquetas(&titulo_blog).to_lowercase(), 40);
        posts.push(Fila {
            t: fecha.and_utc().timestamp(),
            dia: format!("{}/{}", fecha.day(), MESES[fecha.month0() as usize]),
            url: format!("{blog_url}{}", generator::post_path(p)),
            descripcion: cortar(&texto(&p.body_html), 140),
            blog: if blog.trim().is_empty() { nombre.clone() } else { blog },
            blog_url: blog_url.clone(),
            titulo,
        });
        // el «cromo» (botón de 88x31) de los blogs que tenían uno
        if cromos.len() < MAX_CROMOS && !cromos.iter().any(|c| c.url == blog_url) {
            let antiguo = legacy_dir.map(|d| cfg.legacy_blogs_dir.join(d).join("archives/cromo.gif"));
            if cfg.sites_dir.join(&nombre).join("archives/cromo.gif").is_file() || antiguo.is_some_and(|a| a.is_file()) {
                cromos.push(Cromo { img: format!("{blog_url}/archives/cromo.gif"), url: blog_url, nombre });
            }
        }
    }
    // visitantes únicos del mes (los cuenta la lectura del log, ver visitas::actualizar_mes)
    let mes: Option<(i64, i64)> = sqlx::query_as("SELECT humans, robots FROM visit_months WHERE month = ?")
        .bind(db::now().format("%Y-%m").to_string())
        .fetch_optional(db)
        .await
        .unwrap_or(None);
    let visitas_mes = mes.map(|(h, r)| {
        format!("Este mes nos han visitado {} humanos distintos y {} robots.", crate::visitas::miles(h), crate::visitas::miles(r))
    });
    let html = env().get_template("portada.html")?.render(context! {
        visitas_mes,
        posts => minijinja::value::Serde(posts), cromos => minijinja::value::Serde(cromos),
        generada => db::now().format("%d/%m/%Y %H:%M UTC").to_string(),
        registro => format!("{}/registro", cfg.panel_url.trim_end_matches('/')),
    })?;
    // la portada de siempre es una tabla de 750 px: en el móvil, a una columna
    let html = crate::mt::adaptar_a_pantalla(&html);
    std::fs::create_dir_all(dir)?;
    escribir(dir, "index.html", &crate::visitas::con_baliza(&html, "/"))?;
    escribir(dir, "blogs.html", &crate::visitas::con_baliza(&listado(cfg, db).await?, "/blogs.html"))?;
    // la copia de Cloudflare (ver cdn.rs): solo estas páginas, no toda www (que es la copia antigua)
    for host in [format!("www.{}", cfg.base_domain), cfg.base_domain.clone()] {
        for ruta in ["/", "/index.html", "/index.php", "/blogs.html", "/blogs.php"] {
            crate::cdn::url_cambiada(&format!("{}://{host}{ruta}", cfg.scheme));
        }
    }
    Ok(())
}

fn escribir(dir: &std::path::Path, nombre: &str, html: &str) -> Result<()> {
    let tmp = dir.join(format!(".{nombre}.{}.tmp", &crate::auth::random_token()[..12]));
    std::fs::write(&tmp, html)?;
    std::fs::rename(&tmp, dir.join(nombre))?;
    Ok(())
}

#[derive(Serialize)]
struct BlogListado {
    nombre: String,
    titulo: String,
    url: String,
    entradas: i64,
    desde: i32,
    hasta: i32,
    vivo: bool,
}

#[derive(Serialize)]
struct Anio {
    anio: i32,
    blogs: Vec<BlogListado>,
}

/// «Listado de blogs» de www: todos los blogs con algo publicado, por el año en que empezaron
/// (`blogs.started_at`: la fecha que pone una entrada la podía cambiar su autor).
async fn listado(cfg: &Config, db: &Db) -> Result<String> {
    let ocultos = OCULTOS.map(|i| i.to_string()).join(",");
    let ahora = db::now();
    let filas: Vec<(String, String, i64, chrono::NaiveDateTime, chrono::NaiveDateTime)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT b.name, b.title, COUNT(*), COALESCE(b.started_at, MIN(p.published_at)) AS desde, MAX(p.published_at) FROM blogs b JOIN posts p ON p.blog_id = b.id
         WHERE p.status = 'published' AND p.published_at <= ? AND b.cuarentena = 0 AND (b.legacy_mt_id IS NULL OR b.legacy_mt_id NOT IN ({ocultos}))
         GROUP BY b.id, b.name, b.title, b.started_at ORDER BY desde, b.id"
    )))
    .bind(ahora)
    .fetch_all(db)
    .await?;
    let total = filas.len();
    let entradas: i64 = filas.iter().map(|f| f.2).sum();
    let mut anios: Vec<Anio> = Vec::new();
    for (nombre, titulo, n, desde, hasta) in filas {
        let titulo = crate::render::sin_etiquetas(&titulo);
        let b = BlogListado {
            url: cfg.blog_url(&nombre),
            titulo: if titulo.trim().is_empty() { nombre.clone() } else { cortar(titulo.trim(), 70) },
            nombre,
            entradas: n,
            desde: desde.year(),
            hasta: hasta.year().max(desde.year()),
            vivo: hasta > ahora - chrono::Duration::days(DIAS),
        };
        match anios.last_mut() {
            Some(a) if a.anio == b.desde => a.blogs.push(b),
            _ => anios.push(Anio { anio: b.desde, blogs: vec![b] }),
        }
    }
    let miles = |n: i64| {
        let s = n.to_string();
        let mut out = String::new();
        for (i, c) in s.chars().enumerate() {
            if i > 0 && (s.len() - i) % 3 == 0 {
                out.push('.');
            }
            out.push(c);
        }
        out
    };
    Ok(env().get_template("blogs.html")?.render(context! {
        anios => minijinja::value::Serde(anios), total => total, entradas => miles(entradas),
        generada => ahora.format("%d/%m/%Y a las %H:%M UTC").to_string(),
    })?)
}
