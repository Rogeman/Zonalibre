//! Antispam de blogs: cuarentena, puntuación de sospecha, aprobar y «Borrar como spam».
//!
//! El spam de blogs que llega es de enlaces para SEO (p. ej. qbitsenergy, 2/12/2026: alta, blog y
//! una entrada de 300 caracteres con un enlace a su web, todo en 20 minutos). Lo que buscan es la
//! autoridad de zonalibre.org, así que lo principal es que no les sirva de nada:
//!
//! - Los blogs de cuentas nuevas nacen en **cuarentena** (`blogs.cuarentena = 1`): sus páginas
//!   llevan `<meta name="robots" content="noindex">`, todos sus enlaces de fuera van con
//!   `rel="nofollow ugc"` y no salen en la portada de www ni en su listado de blogs.
//! - Salen de ella cuando un admin los aprueba (monitor) o solos, cuando tienen `DIAS` días y
//!   `ENTRADAS` entradas publicadas y no pasan el umbral de sospecha. Al salir se regeneran.
//! - Los que ya existían antes de esto quedaron aprobados (migración 0029).
//!
//! Cada blog en cuarentena se puntúa con `puntuar` y los que llegan a `UMBRAL` salen en el monitor
//! como «Blogs sospechosos», con el motivo y los botones «Aprobar» y «Borrar como spam».

use crate::config::Config;
use crate::db::{self, Db};
use anyhow::{Context, Result};
use serde::Serialize;
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Sale sola de la cuarentena: al menos estos días desde que se creó el blog...
pub const DIAS: i64 = 7;
/// ...y estas entradas publicadas, si no parece spam.
pub const ENTRADAS: i64 = 3;
/// Puntos a partir de los que un blog sale como sospechoso (y no se aprueba solo).
pub const UMBRAL: i32 = 4;
/// rel de los enlaces de fuera de un blog en cuarentena y de los de quien comenta
pub const REL: &str = "nofollow ugc noopener";
const META: &str = r#"<meta name="robots" content="noindex">"#;

// ------------------------------------------------------------ estado

/// Un blog nuevo nace en cuarentena salvo que lo cree un admin o alguien que ya está en un blog
/// aprobado (los de siempre).
pub async fn nace_en_cuarentena(db: &Db, user_id: i64, is_admin: bool) -> Result<bool> {
    if is_admin {
        return Ok(false);
    }
    let aprobados: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM blog_members m JOIN blogs b ON b.id = m.blog_id WHERE m.user_id = ? AND b.cuarentena = 0")
        .bind(user_id)
        .fetch_one(db)
        .await?;
    Ok(aprobados == 0)
}

pub async fn en_cuarentena(db: &Db, blog_id: i64) -> Result<bool> {
    let c: Option<bool> = sqlx::query_scalar("SELECT cuarentena FROM blogs WHERE id = ?").bind(blog_id).fetch_optional(db).await?;
    Ok(c.unwrap_or(false))
}

// ------------------------------------------------------------ HTML

fn re_a() -> &'static (regex::Regex, regex::Regex, regex::Regex, regex::Regex) {
    static RE: OnceLock<(regex::Regex, regex::Regex, regex::Regex, regex::Regex)> = OnceLock::new();
    RE.get_or_init(|| {
        (
            regex::Regex::new(r"(?is)<a\b[^>]*>").unwrap(),
            regex::Regex::new(r#"(?is)\shref\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>"']+))"#).unwrap(),
            regex::Regex::new(r#"(?is)\s+rel\s*=\s*(?:"[^"]*"|'[^']*'|[^\s>"']+)"#).unwrap(),
            regex::Regex::new(r"(?is)<head\b[^>]*>").unwrap(),
        )
    })
}

/// Host (en minúsculas, con puerto si lo lleva) de un enlace absoluto http(s) o «//host/...»
pub fn host_de(href: &str) -> Option<String> {
    let h = href.trim();
    let l = h.to_ascii_lowercase();
    let resto = l.strip_prefix("http://").or_else(|| l.strip_prefix("https://")).or_else(|| l.strip_prefix("//"))?;
    let host = resto.split(['/', '?', '#']).next()?.rsplit('@').next()?.to_string();
    (!host.is_empty()).then_some(host)
}

/// ¿Enlace a fuera de zonalibre? (los de los blogs y del panel no cuentan)
pub fn es_externo(href: &str, base_domain: &str) -> bool {
    let Some(host) = host_de(href) else { return false };
    let sin_puerto = |s: &str| s.split(':').next().unwrap_or(s).to_string();
    let (h, b) = (sin_puerto(&host), sin_puerto(&base_domain.to_ascii_lowercase()));
    !(h == b || h.ends_with(&format!(".{b}")))
}

/// Pone rel="nofollow ugc noopener" (quitando el rel que tuviera) a los <a> cuyo href cumpla `poner`.
pub fn con_nofollow(html: &str, poner: impl Fn(&str) -> bool) -> String {
    let (a, href, rel, _) = re_a();
    if !html.contains("<a") && !html.contains("<A") {
        return html.to_string();
    }
    a.replace_all(html, |c: &regex::Captures| {
        let tag = c.get(0).unwrap().as_str();
        let Some(m) = href.captures(tag) else { return tag.to_string() };
        let url = m.get(1).or(m.get(2)).or(m.get(3)).map(|x| x.as_str()).unwrap_or("");
        let url = url.replace("&amp;", "&");
        if !poner(&url) {
            return tag.to_string();
        }
        let limpio = rel.replace_all(tag, "");
        format!("{} rel=\"{REL}\"{}", &limpio[..2], &limpio[2..])
    })
    .into_owned()
}

/// Una página de un blog en cuarentena: noindex y enlaces de fuera con nofollow ugc.
pub fn filtrar_html(html: &str, base_domain: &str) -> String {
    let (_, _, _, head) = re_a();
    let con_meta = if html.contains(META) {
        html.to_string()
    } else if let Some(m) = head.find(html) {
        format!("{}\n{META}{}", &html[..m.end()], &html[m.end()..])
    } else {
        format!("{META}\n{html}")
    };
    con_nofollow(&con_meta, |u| es_externo(u, base_domain))
}

/// Aplica `filtrar_html` a todas las páginas de una carpeta generada (no sigue enlaces simbólicos:
/// las imágenes subidas se enlazan después y no se tocan).
pub fn filtrar_carpeta(dir: &Path, base_domain: &str) -> Result<usize> {
    let mut n = 0;
    let mut pila = vec![dir.to_path_buf()];
    while let Some(d) = pila.pop() {
        for e in std::fs::read_dir(&d)? {
            let e = e?;
            let meta = std::fs::symlink_metadata(e.path())?;
            let nombre = e.file_name().to_string_lossy().to_string();
            if meta.file_type().is_symlink() || nombre.starts_with('.') {
                continue;
            }
            if meta.is_dir() {
                pila.push(e.path());
                continue;
            }
            let ext = nombre.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
            if !matches!(ext.as_str(), "html" | "htm" | "php" | "shtml") {
                continue;
            }
            let Ok(html) = std::fs::read_to_string(e.path()) else { continue };
            let nuevo = filtrar_html(&html, base_domain);
            if nuevo != html {
                std::fs::write(e.path(), nuevo)?;
                n += 1;
            }
        }
    }
    Ok(n)
}

// ------------------------------------------------------------ puntuación

/// Lo que se mira de un blog para puntuarlo
pub struct Datos {
    pub nombre: String,
    pub titulo: String,
    pub usuario: String,
    pub nombre_usuario: String,
    pub alta_usuario: Option<chrono::NaiveDateTime>,
    /// entradas publicadas: (título, HTML, fecha)
    pub entradas: Vec<(String, String, Option<chrono::NaiveDateTime>)>,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct Puntos {
    pub puntos: i32,
    pub motivos: Vec<String>,
    /// enlaces a fuera en sus entradas publicadas (contando repetidos)
    pub enlaces: usize,
    /// dominios distintos a los que enlaza
    pub dominios: usize,
    /// el dominio al que más enlaza y cuántas veces
    pub principal: Option<(String, usize)>,
    /// casi todos sus enlaces (ver `CONCENTRACION`) van al mismo sitio
    pub muy_sospechoso: bool,
}

/// Enlaces a fuera a partir de los que se mira si van casi todos al mismo dominio...
pub const CONCENTRACION_MIN: usize = 3;
/// ...y qué parte (en %) tiene que llevarse ese dominio para ser «muy sospechoso».
pub const CONCENTRACION: usize = 80;
/// Sitios a los que la gente de verdad enlaza una y otra vez (vídeos, Wikipedia, redes...):
/// no cuentan para la señal de «siempre al mismo sitio».
const COMUNES: &[&str] = &[
    "youtube.com", "youtu.be", "wikipedia.org", "wikimedia.org", "twitter.com", "x.com", "instagram.com", "facebook.com", "google.com",
    "github.com", "flickr.com", "vimeo.com", "spotify.com", "bsky.app", "mastodon.social", "archive.org", "imdb.com", "goodreads.com",
];

/// Palabras de spam comercial (en minúsculas, palabra entera)
const COMERCIALES: &[&str] = &[
    "best", "buy", "cheap", "discount", "casino", "casinos", "poker", "betting", "crypto", "cryptocurrency", "bitcoin", "forex", "cbd",
    "loan", "loans", "préstamo", "préstamos", "prestamo", "prestamos", "viagra", "cialis", "escort", "escorts", "seo", "backlink",
    "backlinks", "essay", "essays", "pharmacy", "slots", "payday", "mortgage", "apuestas", "criptomonedas", "replica", "vape", "kratom",
];
const FRASES: &[&str] = &["our services", "our company", "contact us", "click here", "learn more", "visit our", "visit us"];
const INGLES: &[&str] = &["the", "and", "our", "we", "you", "your", "with", "is", "are", "of", "to", "that", "this", "it", "for", "provide", "offers"];
const ESPANOL: &[&str] = &["el", "la", "de", "que", "y", "los", "las", "en", "por", "con", "para", "una", "es", "lo", "se", "del", "al", "mi"];

fn alnum(s: &str) -> String {
    deunicode::deunicode(s).to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect()
}

fn texto_plano(html: &str) -> String {
    let t = crate::render::sin_etiquetas(html);
    let t = t.replace("&amp;", "&").replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'");
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Dominio «registrable» de un host: tienda.ejemplo.com → ejemplo.com, www.algo.co.uk → algo.co.uk
pub fn dominio_base(host: &str) -> String {
    let h = host.split(':').next().unwrap_or(host).trim_end_matches('.').to_ascii_lowercase();
    let partes: Vec<&str> = h.split('.').filter(|p| !p.is_empty()).collect();
    if partes.len() <= 2 || partes.iter().all(|p| p.bytes().all(|b| b.is_ascii_digit())) {
        return partes.join(".");
    }
    let n = partes.len();
    // com.es, co.uk, org.ar, gob.mx...: el dominio va una etiqueta más a la izquierda
    let segundo = partes[n - 2];
    let tres = partes[n - 1].len() == 2 && matches!(segundo, "com" | "co" | "org" | "net" | "gob" | "gov" | "edu" | "ac" | "nom");
    partes[n - if tres { 3 } else { 2 }..].join(".")
}

/// Dominio de cada enlace de fuera de un trozo de HTML (con repetidos, en orden)
pub fn enlaces_externos(html: &str, base_domain: &str) -> Vec<String> {
    let (a, href, _, _) = re_a();
    let mut out = Vec::new();
    for c in a.find_iter(html) {
        if let Some(m) = href.captures(c.as_str()) {
            let url = m.get(1).or(m.get(2)).or(m.get(3)).map(|x| x.as_str()).unwrap_or("").replace("&amp;", "&");
            if es_externo(&url, base_domain) {
                if let Some(h) = host_de(&url) {
                    out.push(dominio_base(&h));
                }
            }
        }
    }
    out
}

/// Hosts de los enlaces de fuera de un trozo de HTML
fn hosts_externos(html: &str, base_domain: &str) -> BTreeSet<String> {
    let (a, href, _, _) = re_a();
    let mut out = BTreeSet::new();
    for c in a.find_iter(html) {
        if let Some(m) = href.captures(c.as_str()) {
            let url = m.get(1).or(m.get(2)).or(m.get(3)).map(|x| x.as_str()).unwrap_or("");
            if es_externo(url, base_domain) {
                if let Some(h) = host_de(url) {
                    out.insert(h.split(':').next().unwrap_or(&h).trim_start_matches("www.").to_string());
                }
            }
        }
    }
    out
}

/// Enlaces a fuera de unas entradas: cuántos, a cuántos dominios y si casi todos van al mismo
#[derive(Serialize, serde::Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Enlaces {
    pub enlaces: usize,
    pub dominios: usize,
    /// dominio al que más enlaza y cuántas veces
    pub principal: Option<(String, usize)>,
    pub muy_sospechoso: bool,
}

impl Enlaces {
    pub fn de<'a>(htmls: impl IntoIterator<Item = &'a str>, base_domain: &str) -> Enlaces {
        let mut cuenta: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
        let mut enlaces = 0;
        for h in htmls {
            for dom in enlaces_externos(h, base_domain) {
                *cuenta.entry(dom).or_default() += 1;
                enlaces += 1;
            }
        }
        let principal = cuenta.iter().max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0))).map(|(d, n)| (d.clone(), *n));
        let muy_sospechoso = principal
            .as_ref()
            .is_some_and(|(dom, veces)| enlaces >= CONCENTRACION_MIN && veces * 100 >= enlaces * CONCENTRACION && !COMUNES.contains(&dom.as_str()));
        Enlaces { enlaces, dominios: cuenta.len(), principal, muy_sospechoso }
    }

    /// % de los enlaces que se lleva el dominio principal
    pub fn pct(&self) -> usize {
        self.principal.as_ref().map(|(_, n)| n * 100 / self.enlaces.max(1)).unwrap_or(0)
    }
}

/// Puntúa un blog. Señales (puntos):
/// - pocas entradas (1 a 3), todas cortas (< 800 letras) y con enlaces a fuera: 2
/// - texto comercial («About X», best, buy, casino, crypto, CBD, préstamos...): 2
/// - escrito en inglés: 1
/// - el nombre del blog, del usuario o el título coincide con el dominio enlazado (5 letras o más;
///   con menos, «ana» y ana.es, salen demasiadas personas de verdad): 3
/// - alta de la cuenta y primera entrada en menos de una hora: 1
/// - «muy sospechoso»: `CONCENTRACION_MIN` enlaces a fuera o más y el `CONCENTRACION` % o más van
///   al mismo dominio (que no sea de `COMUNES`): `UMBRAL`, así sale solo en sospechosos
pub fn puntuar_datos(d: &Datos, base_domain: &str) -> Puntos {
    let mut p = Puntos::default();
    let n = d.entradas.len();
    let textos: Vec<String> = d.entradas.iter().map(|(t, h, _)| format!("{} {}", texto_plano(t), texto_plano(h))).collect();
    let mut hosts = BTreeSet::new();
    for (_, h, _) in &d.entradas {
        hosts.extend(hosts_externos(h, base_domain));
    }
    let lista = |v: &BTreeSet<String>| v.iter().take(3).cloned().collect::<Vec<_>>().join(", ");

    // cuántos enlaces pone y a cuántos dominios distintos
    let e = Enlaces::de(d.entradas.iter().map(|(_, h, _)| h.as_str()), base_domain);
    (p.enlaces, p.dominios, p.principal, p.muy_sospechoso) = (e.enlaces, e.dominios, e.principal.clone(), e.muy_sospechoso);
    if let Some((dom, veces)) = &p.principal {
        if p.muy_sospechoso {
            p.puntos += UMBRAL;
            let que = if *veces == p.enlaces { format!("Los {} enlaces van a {dom}", p.enlaces) } else { format!("{veces} de {} enlaces van a {dom}", p.enlaces) };
            p.motivos.push(format!("Muy sospechoso: {que}"));
        }
    }

    if (1..=3).contains(&n) && textos.iter().all(|t| t.chars().count() < 800) && !hosts.is_empty() {
        p.puntos += 2;
        p.motivos.push(format!("{n} entrada{} corta{} con enlaces a fuera ({})", if n == 1 { "" } else { "s" }, if n == 1 { "" } else { "s" }, lista(&hosts)));
    }

    let todo = format!("{} {} {}", d.titulo, d.nombre, textos.join(" ")).to_lowercase();
    let palabras: Vec<&str> = todo.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let mut comerciales: BTreeSet<String> = palabras.iter().filter(|w| COMERCIALES.contains(w)).map(|w| w.to_string()).collect();
    for f in FRASES {
        if todo.contains(f) {
            comerciales.insert(f.to_string());
        }
    }
    for (t, _, _) in &d.entradas {
        let t = texto_plano(t);
        if t.to_lowercase().starts_with("about ") {
            comerciales.insert(format!("«{}»", t.chars().take(40).collect::<String>()));
            break;
        }
    }
    if !comerciales.is_empty() {
        p.puntos += 2;
        p.motivos.push(format!("Texto comercial: {}", comerciales.iter().take(5).cloned().collect::<Vec<_>>().join(", ")));
    }

    let en = palabras.iter().filter(|w| INGLES.contains(w)).count();
    let es = palabras.iter().filter(|w| ESPANOL.contains(w)).count();
    if en >= 5 && en > es * 2 {
        p.puntos += 1;
        p.motivos.push("Escrito en inglés".into());
    }

    let candidatos: Vec<String> = [&d.nombre, &d.usuario, &d.titulo, &d.nombre_usuario].iter().map(|s| alnum(s)).filter(|s| s.len() >= 5).collect();
    if let Some(h) = hosts.iter().find(|h| {
        let etiqueta = alnum(h.split('.').next().unwrap_or(""));
        etiqueta.len() >= 5 && candidatos.iter().any(|c| *c == etiqueta || (c.len() >= 5 && etiqueta.len() >= 5 && (c.contains(&etiqueta) || etiqueta.contains(c.as_str()))))
    }) {
        p.puntos += 3;
        p.motivos.push(format!("El nombre coincide con el dominio enlazado ({h})"));
    }

    if let (Some(alta), Some(primera)) = (d.alta_usuario, d.entradas.iter().filter_map(|e| e.2).min()) {
        let min = (primera - alta).num_minutes();
        if (0..60).contains(&min) {
            p.puntos += 1;
            p.motivos.push(format!("Alta de la cuenta y primera entrada en {min} min"));
        }
    }
    p
}

pub async fn datos(db: &Db, blog_id: i64) -> Result<Option<Datos>> {
    let Some((nombre, titulo)): Option<(String, String)> = sqlx::query_as("SELECT name, title FROM blogs WHERE id = ?").bind(blog_id).fetch_optional(db).await? else {
        return Ok(None);
    };
    let dueno: Option<(String, String, chrono::NaiveDateTime)> = sqlx::query_as(
        "SELECT u.username, u.display_name, u.created_at FROM blog_members m JOIN users u ON u.id = m.user_id
         WHERE m.blog_id = ? AND m.role = 'owner' ORDER BY u.id LIMIT 1",
    )
    .bind(blog_id)
    .fetch_optional(db)
    .await?;
    let entradas: Vec<(String, String, Option<chrono::NaiveDateTime>)> = sqlx::query_as(
        "SELECT title, CONCAT(body_html, COALESCE(body_more_html, '')), published_at FROM posts
         WHERE blog_id = ? AND status = 'published' ORDER BY published_at, id LIMIT 20",
    )
    .bind(blog_id)
    .fetch_all(db)
    .await?;
    let (usuario, nombre_usuario, alta) = dueno.map(|(a, b, c)| (a, b, Some(c))).unwrap_or_default();
    Ok(Some(Datos { nombre, titulo, usuario, nombre_usuario, alta_usuario: alta, entradas }))
}

pub async fn puntuar(cfg: &Config, db: &Db, blog_id: i64) -> Result<Puntos> {
    Ok(datos(db, blog_id).await?.map(|d| puntuar_datos(&d, &cfg.base_domain)).unwrap_or_default())
}

/// Un blog en cuarentena, para el monitor
#[derive(Serialize)]
pub struct Ficha {
    pub nombre: String,
    pub titulo: String,
    pub url: String,
    pub dueno: String,
    pub creado: String,
    pub entradas: i64,
    pub puntos: i32,
    pub motivos: Vec<String>,
    pub sospechoso: bool,
    pub muy_sospechoso: bool,
    pub enlaces: usize,
    pub dominios: usize,
    /// dominio al que más enlaza, veces y % del total
    pub principal: Option<(String, usize, usize)>,
}

/// Todos los blogs en cuarentena, los más sospechosos primero
pub async fn en_cuarentena_todos(cfg: &Config, db: &Db) -> Result<Vec<Ficha>> {
    let filas: Vec<(i64, String, String, chrono::NaiveDateTime, Option<String>, i64)> = sqlx::query_as(
        "SELECT b.id, b.name, b.title, b.created_at,
                (SELECT u.username FROM blog_members m JOIN users u ON u.id = m.user_id WHERE m.blog_id = b.id AND m.role = 'owner' ORDER BY u.id LIMIT 1),
                (SELECT COUNT(*) FROM posts p WHERE p.blog_id = b.id AND p.status = 'published')
         FROM blogs b WHERE b.cuarentena = 1 ORDER BY b.id DESC LIMIT 300",
    )
    .fetch_all(db)
    .await?;
    let mut out = Vec::new();
    for (id, nombre, titulo, creado, dueno, entradas) in filas {
        let p = puntuar(cfg, db, id).await?;
        out.push(Ficha {
            url: cfg.blog_url(&nombre),
            titulo: crate::render::sin_etiquetas(&titulo),
            nombre,
            dueno: dueno.unwrap_or_default(),
            creado: creado.format("%d/%m/%Y %H:%M").to_string(),
            entradas,
            sospechoso: p.puntos >= UMBRAL || p.muy_sospechoso,
            muy_sospechoso: p.muy_sospechoso,
            enlaces: p.enlaces,
            dominios: p.dominios,
            principal: p.principal.as_ref().map(|(d, n)| (d.clone(), *n, n * 100 / p.enlaces.max(1))),
            puntos: p.puntos,
            motivos: p.motivos,
        });
    }
    out.sort_by(|a, b| b.muy_sospechoso.cmp(&a.muy_sospechoso).then(b.puntos.cmp(&a.puntos)));
    Ok(out)
}

// ------------------------------------------------------------ aprobar

/// Saca un blog de la cuarentena y lo regenera (con la portada). `admin`: quién lo aprobó (None: solo).
pub async fn aprobar(cfg: &Config, db: &Db, blog_id: i64, admin: Option<i64>) -> Result<bool> {
    let r = sqlx::query("UPDATE blogs SET cuarentena = 0 WHERE id = ? AND cuarentena = 1").bind(blog_id).execute(db).await?;
    if r.rows_affected() == 0 {
        return Ok(false);
    }
    crate::generator::build_blog(cfg, db, blog_id).await?;
    let detalle = if admin.is_some() { "aprobado a mano" } else { "aprobado solo (días y entradas)" };
    crate::actividad::registrar(db, "blog_aprobado", admin, Some(blog_id), detalle).await;
    Ok(true)
}

/// Cada media hora: aprueba los blogs en cuarentena que ya cumplen (DIAS y ENTRADAS) y no son sospechosos.
pub fn arrancar(cfg: std::sync::Arc<Config>, db: Db) {
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(120)).await;
        loop {
            if let Err(e) = aprobar_los_que_cumplen(&cfg, &db).await {
                tracing::warn!("cuarentena: {e:#}");
            }
            tokio::time::sleep(std::time::Duration::from_secs(1800)).await;
        }
    });
}

pub async fn aprobar_los_que_cumplen(cfg: &Config, db: &Db) -> Result<usize> {
    let ahora = db::now();
    let ids: Vec<i64> = sqlx::query_scalar(
        "SELECT b.id FROM blogs b WHERE b.cuarentena = 1 AND b.created_at <= ?
           AND (SELECT COUNT(*) FROM posts p WHERE p.blog_id = b.id AND p.status = 'published' AND p.published_at <= ?) >= ?",
    )
    .bind(ahora - chrono::Duration::days(DIAS))
    .bind(ahora)
    .bind(ENTRADAS)
    .fetch_all(db)
    .await?;
    let mut n = 0;
    for id in ids {
        let p = puntuar(cfg, db, id).await?;
        if p.puntos < UMBRAL && !p.muy_sospechoso && aprobar(cfg, db, id, None).await? {
            n += 1;
        }
    }
    Ok(n)
}

// ------------------------------------------------------------ borrar como spam

/// Carpeta donde el programa deja la copia de lo que borra como spam. No puede escribir en
/// /var/backups/zonalibre-puntuales (es de root); el cron deploy/cron-zonalibre-copias-spam las
/// mueve allí y claudiobox las recoge como las demás copias puntuales.
pub fn carpeta_copias(cfg: &Config) -> PathBuf {
    cfg.data_dir.join("copias").join("spam")
}

/// Filas de una tabla como JSON (todas sus columnas). `donde` lo escribe este fichero, nunca viene de fuera.
async fn volcar(db: &Db, tabla: &str, donde: &str) -> Result<Vec<serde_json::Value>> {
    let cols: Vec<String> = sqlx::query_scalar(
        "SELECT CAST(COLUMN_NAME AS CHAR) FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ? ORDER BY ORDINAL_POSITION",
    )
    .bind(tabla)
    .fetch_all(db)
    .await?;
    if cols.is_empty() || !cols.iter().all(|c| c.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')) {
        return Ok(Vec::new());
    }
    let obj = cols.iter().map(|c| format!("'{c}', `{c}`")).collect::<Vec<_>>().join(", ");
    let filas: Vec<String> =
        sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT CAST(JSON_OBJECT({obj}) AS CHAR CHARACTER SET utf8mb4) FROM `{tabla}` WHERE {donde}")))
            .fetch_all(db)
            .await?;
    Ok(filas.iter().filter_map(|f| serde_json::from_str(f).ok()).collect())
}

fn lista_ids(ids: &[i64]) -> String {
    if ids.is_empty() { "NULL".into() } else { ids.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",") }
}

/// Copia JSON del blog (blog, entradas, comentarios, miembros, cuentas de sus dueños...). Devuelve la ruta.
async fn copia(cfg: &Config, db: &Db, blog: &db::Blog, duenos: &[i64]) -> Result<PathBuf> {
    let posts: Vec<i64> = sqlx::query_scalar("SELECT id FROM posts WHERE blog_id = ?").bind(blog.id).fetch_all(db).await?;
    let (b, p, u) = (blog.id, lista_ids(&posts), lista_ids(duenos));
    let mut todo = serde_json::Map::new();
    let partes: Vec<(&str, String)> = vec![
        ("blogs", format!("id = {b}")),
        ("blog_members", format!("blog_id = {b}")),
        ("posts", format!("blog_id = {b}")),
        ("comments", format!("post_id IN ({p})")),
        ("categories", format!("blog_id = {b}")),
        ("post_categories", format!("post_id IN ({p})")),
        ("media", format!("blog_id = {b}")),
        ("api_tokens", format!("blog_id = {b}")),
        ("users", format!("id IN ({u})")),
        ("events", format!("blog_id = {b} OR user_id IN ({u})")),
    ];
    for (tabla, donde) in partes {
        match volcar(db, tabla, &donde).await {
            Ok(filas) => {
                todo.insert(tabla.to_string(), serde_json::Value::Array(filas));
            }
            Err(e) => tracing::warn!("copia de spam: no se pudo volcar {tabla}: {e:#}"),
        }
    }
    let dir = carpeta_copias(cfg);
    std::fs::create_dir_all(&dir).with_context(|| format!("no se puede crear {}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    let f = dir.join(format!("zonalibre-spam-{}-{}.json", blog.name, chrono::Utc::now().format("%Y%m%d-%H%M%S")));
    let tmp = f.with_extension("json.parcial");
    std::fs::write(&tmp, serde_json::to_vec_pretty(&serde_json::Value::Object(todo))?)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    }
    std::fs::rename(&tmp, &f)?;
    Ok(f)
}

/// Lo que se hizo al borrar como spam (para el aviso en el monitor)
pub struct Borrado {
    pub copia: PathBuf,
    pub desactivados: Vec<String>,
}

/// «Borrar como spam»: lo mismo que se hizo a mano con qbitsenergy.
/// 1. copia del blog (ver `copia`); 2. DELETE FROM blogs (en cascada); 3. desactiva a sus dueños si
/// no están en ningún otro blog (nunca a un admin); 4. borra sus sesiones y tokens y veta su email;
/// 5. borra la carpeta del blog; 6. regenera la portada; 7. lo apunta en la actividad.
pub async fn borrar_como_spam(cfg: &Config, db: &Db, blog: &db::Blog, admin_id: i64) -> Result<Borrado> {
    let duenos: Vec<(i64, String, String, bool)> = sqlx::query_as(
        "SELECT u.id, u.username, u.email, u.is_admin FROM blog_members m JOIN users u ON u.id = m.user_id WHERE m.blog_id = ? AND m.role = 'owner'",
    )
    .bind(blog.id)
    .fetch_all(db)
    .await?;
    let ids: Vec<i64> = duenos.iter().map(|d| d.0).collect();
    let copia = copia(cfg, db, blog, &ids).await?;
    let legacy: Option<i64> = sqlx::query_scalar("SELECT legacy_mt_id FROM blogs WHERE id = ?").bind(blog.id).fetch_one(db).await?;

    let mut desactivados = Vec::new();
    let mut tx = db.begin().await?;
    sqlx::query("DELETE FROM blogs WHERE id = ?").bind(blog.id).execute(&mut *tx).await?;
    for (uid, usuario, email, es_admin) in &duenos {
        let otros: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM blog_members WHERE user_id = ?").bind(uid).fetch_one(&mut *tx).await?;
        if *es_admin || otros > 0 {
            continue;
        }
        sqlx::query("UPDATE users SET disabled = 1 WHERE id = ?").bind(uid).execute(&mut *tx).await?;
        for t in ["sessions", "email_tokens", "api_tokens", "oauth_codes"] {
            sqlx::query(sqlx::AssertSqlSafe(format!("DELETE FROM {t} WHERE user_id = ?"))).bind(uid).execute(&mut *tx).await?;
        }
        sqlx::query("INSERT IGNORE INTO emails_vetados (email, motivo) VALUES (?, ?)")
            .bind(crate::antispam::email_normalizado(email))
            .bind(format!("spam: blog {}", blog.name))
            .execute(&mut *tx)
            .await?;
        desactivados.push(usuario.clone());
    }
    tx.commit().await?;

    crate::generator::remove_blog_dir(cfg, &blog.name, legacy.is_some())?;
    if let Err(e) = crate::portada::generar(cfg, db).await {
        tracing::warn!("no se pudo generar la portada: {e:#}");
    }
    let nombre_copia = copia.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let detalle = format!(
        "{} · cuenta desactivada: {} · copia: {nombre_copia}",
        blog.name,
        if desactivados.is_empty() { "ninguna".into() } else { desactivados.join(", ") }
    );
    crate::actividad::registrar(db, "blog_spam", Some(admin_id), None, &detalle).await;
    Ok(Borrado { copia, desactivados })
}

/// ¿Email vetado (de una cuenta borrada como spam)?
pub async fn email_vetado(db: &Db, email: &str) -> Result<bool> {
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM emails_vetados WHERE email = ?").bind(crate::antispam::email_normalizado(email)).fetch_one(db).await?;
    Ok(n > 0)
}

/// Direcciones de quien ha comentado en un blog (para ponerles nofollow ugc en las plantillas de
/// Movable Type, que pueden enlazarlas con <$MTCommentURL$> sin rel)
pub async fn urls_de_comentarios(db: &Db, blog_id: i64) -> Result<HashSet<String>> {
    let v: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT c.author_url FROM comments c JOIN posts p ON p.id = c.post_id WHERE p.blog_id = ? AND c.status = 'approved' AND c.author_url <> ''",
    )
    .bind(blog_id)
    .fetch_all(db)
    .await?;
    Ok(v.into_iter().map(|u| u.trim().to_string()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn t(h: u32, m: u32) -> chrono::NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 12, 2).unwrap().and_hms_opt(h, m, 0).unwrap()
    }

    #[test]
    fn noindex_y_nofollow() {
        let h = r#"<html><head><title>x</title></head><body><a href="https://qbits.example/x">a</a> <a href="/2026/12/x.html">b</a> <a href="https://otro.zonalibre.org/">c</a> <A HREF='http://spam.example' rel="me">d</A></body></html>"#;
        let f = filtrar_html(h, "zonalibre.org");
        assert!(f.starts_with("<html><head>\n<meta name=\"robots\" content=\"noindex\"><title>"));
        assert!(f.contains(r#"<a rel="nofollow ugc noopener" href="https://qbits.example/x">a</a>"#));
        assert!(f.contains(r#"<a href="/2026/12/x.html">b</a>"#));
        assert!(f.contains(r#"<a href="https://otro.zonalibre.org/">c</a>"#));
        assert!(f.contains(r#"<A rel="nofollow ugc noopener" HREF='http://spam.example'>d</A>"#));
        // dos veces da lo mismo
        assert_eq!(filtrar_html(&f, "zonalibre.org"), f);
        assert!(!es_externo("http://prueba.localhost:8080/x", "localhost:8080"));
        assert!(es_externo("//evil.com/x", "zonalibre.org"));
    }

    #[test]
    fn qbitsenergy_es_sospechoso() {
        let d = Datos {
            nombre: "qbitsenergy".into(),
            titulo: "Qbits Energy".into(),
            usuario: "qbitsenergy".into(),
            nombre_usuario: "Qbits Energy".into(),
            alta_usuario: Some(t(10, 45)),
            entradas: vec![(
                "About Qbits Energy".into(),
                r#"<p>Qbits Energy is a leading provider of solar solutions. We offer the best energy storage for your home and business. Visit our <a href="https://www.qbitsenergy.com/">website</a> to learn more.</p>"#.into(),
                Some(t(11, 4)),
            )],
        };
        let p = puntuar_datos(&d, "zonalibre.org");
        assert!(p.puntos >= UMBRAL, "{p:?}");
        assert!(p.motivos.iter().any(|m| m.contains("qbitsenergy.com")));
        assert!(p.motivos.iter().any(|m| m.contains("19 min")));
    }

    #[test]
    fn un_blog_de_verdad_no_es_sospechoso() {
        // alguien que se da de alta y escribe enseguida una entrada corta con un enlace
        let d = Datos {
            nombre: "diariodeana".into(),
            titulo: "El diario de Ana".into(),
            usuario: "ana".into(),
            nombre_usuario: "Ana".into(),
            alta_usuario: Some(t(10, 0)),
            entradas: vec![("Hola de nuevo".into(), r#"<p>Vuelvo a escribir en zonalibre después de muchos años. Os dejo <a href="https://www.youtube.com/watch?v=x">esta canción</a> que me acompaña.</p>"#.into(), Some(t(10, 10)))],
        };
        let p = puntuar_datos(&d, "zonalibre.org");
        assert!(p.puntos < UMBRAL, "{p:?}");
    }

    fn blog(entradas: Vec<&str>) -> Datos {
        Datos {
            nombre: "cocinaencasa".into(),
            titulo: "Cocina en casa".into(),
            usuario: "marta".into(),
            nombre_usuario: "Marta".into(),
            alta_usuario: Some(t(9, 0)),
            entradas: entradas.into_iter().enumerate().map(|(i, h)| (format!("Receta {i}"), h.to_string(), Some(t(12, i as u32)))).collect(),
        }
    }

    #[test]
    fn siempre_al_mismo_sitio_es_muy_sospechoso() {
        let d = blog(vec![
            r#"<p>Hoy lentejas, las compré <a href="https://tienda.ollas-baratas.example/lentejas">aquí</a>.</p>"#,
            r#"<p>Y para la sopa, <a href="https://www.ollas-baratas.example/sopa">esta olla</a> y <a href='http://ollas-baratas.example/'>más</a>.</p>"#,
        ]);
        let p = puntuar_datos(&d, "zonalibre.org");
        assert_eq!((p.enlaces, p.dominios), (3, 1));
        assert_eq!(p.principal, Some(("ollas-baratas.example".into(), 3)));
        assert!(p.muy_sospechoso && p.puntos >= UMBRAL, "{p:?}");
        assert!(p.motivos.iter().any(|m| m.contains("Los 3 enlaces van a ollas-baratas.example")), "{p:?}");
    }

    #[test]
    fn enlaces_variados_o_a_youtube_no() {
        let d = blog(vec![r#"<a href="https://uno.example/">1</a> <a href="https://dos.example/">2</a> <a href="https://tres.example/">3</a> <a href="https://uno.example/b">4</a>"#]);
        let p = puntuar_datos(&d, "zonalibre.org");
        assert_eq!((p.enlaces, p.dominios), (4, 3));
        assert!(!p.muy_sospechoso);
        let d = blog(vec![r#"<a href="https://www.youtube.com/a">1</a> <a href="https://youtube.com/b">2</a> <a href="https://m.youtube.com/c">3</a> <a href="https://otro.zonalibre.org/">mío</a>"#]);
        let p = puntuar_datos(&d, "zonalibre.org");
        assert_eq!((p.enlaces, p.dominios), (3, 1));
        assert!(!p.muy_sospechoso, "{p:?}");
        assert_eq!(dominio_base("www.algo.co.uk"), "algo.co.uk");
        assert_eq!(dominio_base("tienda.ejemplo.com.es:8080"), "ejemplo.com.es");
    }

    #[test]
    fn nofollow_de_comentarios() {
        let urls: HashSet<String> = ["https://comenta.example/".to_string()].into();
        let h = r#"<a href="https://comenta.example/">Pepe</a> <a href="https://amigo.example/">blogroll</a>"#;
        let f = con_nofollow(h, |u| urls.contains(u.trim()));
        assert_eq!(f, r#"<a rel="nofollow ugc noopener" href="https://comenta.example/">Pepe</a> <a href="https://amigo.example/">blogroll</a>"#);
    }
}
