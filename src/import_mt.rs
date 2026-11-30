//! Importación de la instalación antigua de Movable Type 4 (base ZL_MT_37).
//!
//! - Solo se importan los blogs que tienen alguna entrada.
//! - Los autores se agrupan por email: quien controle el email recibe todos sus blogs
//!   y entra pidiendo una contraseña nueva ("¿Has olvidado la contraseña?").
//!   Las contraseñas antiguas no se importan.
//! - Cada entrada conserva su URL antigua (legacy_path) para no romper enlaces.
//! - El texto está guardado como UTF-8 dentro de columnas latin1: se lee en binario
//!   y se decodifica aquí (con alternativa cp1252 y arreglo de doble codificación).

use crate::db::{self, Db};
use crate::render;
use anyhow::{bail, Context, Result};
use chrono::NaiveDateTime;
use sqlx::mysql::{MySqlConnectOptions, MySqlPoolOptions};
use sqlx::{FromRow, MySql, MySqlPool, QueryBuilder};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::str::FromStr;

pub struct Opts {
    pub source: String,
    /// Carpeta de los blogs antiguos (para comprobar que la URL antigua existe).
    pub legacy_root: Option<PathBuf>,
    /// Importar solo estas carpetas de blog (pruebas).
    pub only: Vec<String>,
    /// Borrar antes todo lo importado previamente.
    pub reset: bool,
    /// Carpeta de blogs generados (para limpiarla con --reset).
    pub sites_dir: Option<PathBuf>,
}

// ------------------------------------------------------------ texto

/// Bytes de la base antigua -> String. Casi todo es UTF-8; si no, cp1252.
pub fn dec(b: &[u8]) -> String {
    let s = match std::str::from_utf8(b) {
        Ok(s) => s.to_string(),
        Err(_) => b.iter().map(|&c| cp1252(c)).collect(),
    };
    fix_mojibake(&s)
}

fn cp1252(c: u8) -> char {
    const HI: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘',
        '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
    ];
    if (0x80..0xa0).contains(&c) { HI[(c - 0x80) as usize] } else { c as char }
}

/// "calificaciÃ³n" (UTF-8 leído como latin1 y vuelto a guardar) -> "calificación".
fn fix_mojibake(s: &str) -> String {
    if !(s.contains('Ã') || s.contains('Â')) || s.chars().any(|c| (c as u32) > 0xff) {
        return s.to_string();
    }
    let bytes: Vec<u8> = s.chars().map(|c| c as u32 as u8).collect();
    match std::str::from_utf8(&bytes) {
        Ok(fixed) => fixed.to_string(),
        Err(_) => s.to_string(),
    }
}

fn opt_dec(b: &Option<Vec<u8>>) -> String {
    b.as_deref().map(dec).unwrap_or_default()
}

/// HTML de un texto de MT según su formato ("convert_breaks" de la entrada o del blog)
fn mt_html(fmt: &str, raw: &str) -> String {
    match fmt {
        "richtext" | "0" | "" => raw.to_string(),
        f if f.starts_with("markdown") => render::post_html("markdown", raw),
        _ => convert_breaks(raw), // "1", "__default__", textile...
    }
}

/// Conversión de saltos de línea al estilo de Movable Type ("convert_breaks").
pub fn convert_breaks(s: &str) -> String {
    let s = s.replace("\r\n", "\n").replace('\r', "\n");
    let block = |p: &str| {
        let l = p.trim_start().to_ascii_lowercase();
        ["<p", "<div", "<ul", "<ol", "<h1", "<h2", "<h3", "<h4", "<h5", "<h6", "<blockquote", "<pre", "<table", "<dl", "<form", "<hr", "<object", "<iframe", "<center"]
            .iter()
            .any(|t| l.starts_with(t))
    };
    s.split("\n\n")
        .map(|p| p.trim_matches('\n'))
        .filter(|p| !p.trim().is_empty())
        .map(|p| if block(p) { p.to_string() } else { format!("<p>{}</p>", p.replace('\n', "<br />\n")) })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// HTML de un comentario antiguo -> texto plano (nuestros comentarios son texto).
pub fn html_to_text(html: &str) -> String {
    let mut s = html.replace("\r\n", "\n");
    for (a, b) in [("<br />", "\n"), ("<br/>", "\n"), ("<br>", "\n"), ("<BR>", "\n"), ("</p>", "\n\n"), ("</P>", "\n\n")] {
        s = s.replace(a, b);
    }
    let stripped = ammonia::Builder::empty().clean(&s).to_string();
    let text = unescape(&stripped);
    let lines: Vec<&str> = text.lines().map(|l| l.trim_end()).collect();
    let mut out = lines.join("\n");
    while out.contains("\n\n\n") {
        out = out.replace("\n\n\n", "\n\n");
    }
    out.trim().to_string()
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest.as_bytes().iter().take(12).position(|&b| b == b';'); // ; es ASCII: siempre en frontera de carácter
        let decoded = end.and_then(|e| {
            let ent = &rest[1..e];
            let c = match ent {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" | "#39" => Some('\''),
                "nbsp" => Some(' '),
                _ if ent.starts_with("#x") || ent.starts_with("#X") => u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32),
                _ if ent.starts_with('#') => ent[1..].parse().ok().and_then(char::from_u32),
                _ => None,
            };
            c.map(|c| (c, e))
        });
        match decoded {
            Some((c, e)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Los enlaces a zonalibre pasan a https (el certificado cubre todos los subdominios).
pub fn https_zonalibre(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(i) = rest.find("http://") {
        out.push_str(&rest[..i]);
        let after = &rest[i + 7..];
        let host_end = after.find(|c: char| c == '/' || c == '"' || c == '\'' || c == '>' || c.is_whitespace()).unwrap_or(after.len());
        let host = after[..host_end].to_ascii_lowercase();
        if host == "zonalibre.org" || host.ends_with(".zonalibre.org") {
            out.push_str("https://");
        } else {
            out.push_str("http://");
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

/// Carpeta antigua -> nombre de subdominio válido.
/// La carpeta que da nombre a un blog: la última de su ruta en Movable Type, saltando las genéricas
/// de los alojamientos (/opt/kungfulife/public_html → kungfulife). `www` no se salta: en zonalibre
/// blog/www/ era una carpeta de verdad.
pub fn carpeta_del_blog(site_path: &str) -> String {
    const GENERICAS: &[&str] = &["public_html", "public-html", "htdocs", "httpdocs", "html", "public", "web", "site"];
    site_path
        .split(['/', '\\'])
        .filter(|c| !c.is_empty())
        .rev()
        .find(|c| !GENERICAS.iter().any(|g| g.eq_ignore_ascii_case(c)))
        .unwrap_or("")
        .to_string()
}

pub fn blog_name_from_dir(dir: &str) -> String {
    let mut n: String = deunicode::deunicode(dir)
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    while n.contains("--") {
        n = n.replace("--", "-");
    }
    let n = n.trim_matches('-').to_string();
    let mut n: String = n.chars().take(30).collect();
    while n.ends_with('-') {
        n.pop();
    }
    if n.len() < 3 {
        n = format!("blog-{n}");
    }
    n
}

fn username_from(name: &str) -> String {
    let u: String = deunicode::deunicode(name.trim())
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
        .take(30)
        .collect();
    let u = u.trim_matches('_').to_string();
    if u.len() < 3 { format!("usuario_{u}") } else { u }
}

fn valid_email(e: &str) -> bool {
    let e = e.trim();
    let Some((user, dom)) = e.split_once('@') else { return false };
    !user.is_empty() && dom.contains('.') && !dom.starts_with('.') && !dom.ends_with('.') && e.len() <= 120 && !e.contains(char::is_whitespace) && !dom.contains('@')
}

/// Ruta antigua segura: empieza por /, sin .., solo componentes normales.
fn safe_legacy_path(p: &str) -> Option<String> {
    let p = p.trim();
    if !p.starts_with('/') || p.len() > 500 || p.contains('\\') || p.contains("//") {
        return None;
    }
    let ok = Path::new(&p[1..]).components().all(|c| matches!(c, std::path::Component::Normal(_)));
    let ext_ok = [".html", ".htm", ".php", ".shtml"].iter().any(|e| p.to_ascii_lowercase().ends_with(e));
    if ok && ext_ok { Some(p.to_string()) } else { None }
}

// ------------------------------------------------------------ filas de origen

#[derive(FromRow)]
struct MtBlog {
    blog_id: i32,
    name: Option<Vec<u8>>,
    description: Option<Vec<u8>>,
    blog_site_path: Option<String>,
    blog_allow_comments_default: Option<i8>,
    blog_convert_paras: Option<String>,
    blog_server_offset: Option<f32>,
    #[allow(dead_code)] // solo para ordenar en la consulta
    n: i64,
}

#[derive(FromRow)]
struct MtAuthor {
    author_id: i32,
    name: Option<Vec<u8>>,
    nickname: Option<Vec<u8>>,
    email: Option<Vec<u8>>,
}

#[derive(FromRow)]
struct MtEntry {
    entry_id: i32,
    entry_status: Option<i16>,
    entry_author_id: Option<i32>,
    entry_allow_comments: Option<i8>,
    entry_convert_breaks: Option<String>,
    title: Option<Vec<u8>>,
    text: Option<Vec<u8>>,
    text_more: Option<Vec<u8>>,
    basename: Option<Vec<u8>>,
    entry_authored_on: Option<String>,
    entry_modified_on: Option<String>,
}

#[derive(FromRow)]
struct MtComment {
    comment_id: i32,
    comment_entry_id: Option<i32>,
    author: Option<Vec<u8>>,
    email: Option<Vec<u8>>,
    url: Option<Vec<u8>>,
    text: Option<Vec<u8>>,
    comment_ip: Option<String>,
    comment_created_on: Option<String>,
    comment_visible: Option<i8>,
    comment_junk_status: Option<i16>,
}

#[derive(Default, Debug)]
pub struct Stats {
    pub blogs: usize,
    pub users_new: usize,
    pub users_existing: usize,
    pub users_without_email: usize,
    pub posts: usize,
    pub posts_with_legacy_url: usize,
    pub comments: usize,
}

/// Fechas de MT como texto: tolera "0000-00-00", días o meses a 0 y horas imposibles.
pub fn parse_mt_date(s: &str) -> Option<NaiveDateTime> {
    let s = s.trim();
    let (date, time) = s.split_once(' ').unwrap_or((s, "00:00:00"));
    let mut d = date.split('-').map(|x| x.parse::<u32>().unwrap_or(0));
    let (y, m, day) = (d.next()?, d.next().unwrap_or(1), d.next().unwrap_or(1));
    if y < 1990 || y > 2100 {
        return None;
    }
    let mut t = time.split(':').map(|x| x.parse::<u32>().unwrap_or(0));
    let (h, mi, se) = (t.next().unwrap_or(0), t.next().unwrap_or(0), t.next().unwrap_or(0));
    let m = m.clamp(1, 12);
    let date = (1..=day.clamp(1, 31)).rev().find_map(|dd| chrono::NaiveDate::from_ymd_opt(y as i32, m, dd))?;
    date.and_hms_opt(h.min(23), mi.min(59), se.min(59))
}

fn shift(d: &Option<String>, offset_h: f32) -> Option<NaiveDateTime> {
    d.as_deref().and_then(parse_mt_date).map(|d| d - chrono::Duration::minutes((offset_h * 60.0) as i64))
}

// ------------------------------------------------------------ importación

pub async fn run(db: &Db, opts: &Opts) -> Result<Stats> {
    let src: MySqlPool = MySqlPoolOptions::new()
        .max_connections(4)
        .connect_with(MySqlConnectOptions::from_str(&opts.source)?)
        .await
        .context("conectando a la base antigua")?;
    let mut st = Stats::default();

    // --- limpieza / protección contra doble importación
    let already: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM blogs WHERE legacy_mt_id IS NOT NULL").fetch_one(db).await?;
    if already > 0 {
        if !opts.reset {
            bail!("Ya hay {already} blogs importados. Usa --reset para borrarlos y volver a importar.");
        }
        tracing::warn!("--reset: borrando {already} blogs importados y sus usuarios sin otros blogs");
        if let Some(sites) = &opts.sites_dir {
            for name in sqlx::query_scalar::<_, String>("SELECT name FROM blogs WHERE legacy_mt_id IS NOT NULL").fetch_all(db).await? {
                if render::valid_blog_name(&name).is_ok() || name.starts_with("blog-") {
                    let _ = std::fs::remove_dir_all(sites.join(&name));
                }
            }
        }
        sqlx::query("DELETE FROM blogs WHERE legacy_mt_id IS NOT NULL").execute(db).await?;
        sqlx::query("DELETE FROM users WHERE legacy_mt_id IS NOT NULL AND id NOT IN (SELECT user_id FROM blog_members)").execute(db).await?;
    }

    // --- blogs con entradas
    let mut blogs: Vec<MtBlog> = sqlx::query_as(
        "SELECT b.blog_id, CAST(b.blog_name AS BINARY) AS name, CAST(b.blog_description AS BINARY) AS description,
                b.blog_site_path, b.blog_allow_comments_default, b.blog_convert_paras, b.blog_server_offset,
                (SELECT COUNT(*) FROM mt_entry e WHERE e.entry_blog_id = b.blog_id) AS n
         FROM mt_blog b WHERE EXISTS (SELECT 1 FROM mt_entry e WHERE e.entry_blog_id = b.blog_id)
         ORDER BY n DESC, b.blog_id",
    )
    .fetch_all(&src)
    .await?;
    let dir_of = |b: &MtBlog| carpeta_del_blog(b.blog_site_path.as_deref().unwrap_or(""));
    if !opts.only.is_empty() {
        blogs.retain(|b| opts.only.iter().any(|o| o.eq_ignore_ascii_case(&dir_of(b))));
    }
    tracing::info!("{} blogs con entradas para importar", blogs.len());

    // nombres: el blog con más entradas se queda el nombre "limpio"
    let mut used: HashSet<String> = sqlx::query_scalar::<_, String>("SELECT name FROM blogs").fetch_all(db).await?.into_iter().collect();
    let mut names: HashMap<i32, (String, String)> = HashMap::new(); // blog_id -> (nombre, carpeta antigua)
    for b in &blogs {
        let dir = dir_of(b);
        let base = blog_name_from_dir(if dir.is_empty() { "blog" } else { &dir });
        let mut name = base.clone();
        let mut i = 2;
        while used.contains(&name) || render::RESERVED.contains(&name.as_str()) {
            name = format!("{base}-{i}");
            i += 1;
        }
        used.insert(name.clone());
        names.insert(b.blog_id, (name, dir));
    }
    let blog_ids: Vec<i32> = blogs.iter().map(|b| b.blog_id).collect();
    if blog_ids.is_empty() {
        return Ok(st);
    }
    let id_list = blog_ids.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");

    // --- quién es quién en cada blog (asociaciones de MT: rol 1 = administrador del blog, 8 = comentarista)
    let assoc: Vec<(i32, i32, i32)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT association_blog_id, association_author_id, association_role_id FROM mt_association
         WHERE association_type = 1 AND association_blog_id IN ({id_list}) AND association_role_id <> 8"
    )))
    .fetch_all(&src)
    .await?;
    let entry_authors: Vec<(i32, i32, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT entry_blog_id, entry_author_id, COUNT(*) FROM mt_entry WHERE entry_blog_id IN ({id_list}) AND entry_author_id IS NOT NULL
         GROUP BY entry_blog_id, entry_author_id ORDER BY COUNT(*) DESC"
    )))
    .fetch_all(&src)
    .await?;
    let mut members: HashMap<i32, Vec<(i32, &'static str)>> = HashMap::new();
    for b in &blog_ids {
        let mut owners: Vec<i32> = assoc.iter().filter(|a| a.0 == *b && a.2 == 1).map(|a| a.1).collect();
        if owners.is_empty() {
            if let Some(top) = entry_authors.iter().find(|e| e.0 == *b) {
                owners.push(top.1);
            } else if let Some(a) = assoc.iter().find(|a| a.0 == *b) {
                owners.push(a.1);
            }
        }
        let mut list: Vec<(i32, &'static str)> = owners.iter().map(|o| (*o, "owner")).collect();
        // autores: solo quien escribió alguna entrada. Los demás permisos de MT (diseñador,
        // colaborador, roles a medida, la cuenta de administración) no hacen suyo el blog.
        for a in entry_authors.iter().filter(|e| e.0 == *b).map(|e| e.1) {
            if !list.iter().any(|(x, _)| *x == a) {
                list.push((a, "author"));
            }
        }
        members.insert(*b, list);
    }

    // --- autores -> usuarios (agrupados por email)
    let author_ids: HashSet<i32> = members.values().flatten().map(|(a, _)| *a).collect();
    let mut author_user: HashMap<i32, i64> = HashMap::new();
    if !author_ids.is_empty() {
        let list = author_ids.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
        let authors: Vec<MtAuthor> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT author_id, CAST(author_name AS BINARY) AS name, CAST(author_nickname AS BINARY) AS nickname,
                    CAST(author_email AS BINARY) AS email FROM mt_author WHERE author_id IN ({list}) ORDER BY author_id"
        )))
        .fetch_all(&src)
        .await?;
        let mut by_email: HashMap<String, i64> = HashMap::new();
        for a in &authors {
            let email = opt_dec(&a.email).trim().to_lowercase();
            let name = opt_dec(&a.name);
            let display: String = {
                let n = opt_dec(&a.nickname);
                let n = if n.trim().is_empty() { name.clone() } else { n };
                n.trim().chars().take(100).collect()
            };
            let display = if display.is_empty() { format!("autor {}", a.author_id) } else { display };
            let has_email = valid_email(&email);
            if has_email {
                if let Some(uid) = by_email.get(&email) {
                    author_user.insert(a.author_id, *uid);
                    continue;
                }
                // ¿ya existe una cuenta nueva con ese email *confirmado*? Entonces es suya.
                // (Sin confirmar no: cualquiera podría haberse registrado con el email de otro.)
                let existing: Option<i64> = sqlx::query_scalar("SELECT id FROM users WHERE email = ? AND email_verified = 1").bind(&email).fetch_optional(db).await?;
                let unverified: Option<i64> = sqlx::query_scalar("SELECT id FROM users WHERE email = ? AND email_verified = 0").bind(&email).fetch_optional(db).await?;
                if let Some(uid) = unverified {
                    // la cuenta sin confirmar pierde el email: el dueño real lo recupera pidiendo contraseña
                    sqlx::query("UPDATE users SET email = CONCAT('sin-confirmar-', id, '@invalid.zonalibre.org'), disabled = 1 WHERE id = ?").bind(uid).execute(db).await?;
                    tracing::warn!("cuenta {uid} sin confirmar con el email de un autor antiguo: desactivada");
                }
                if let Some(uid) = existing {
                    by_email.insert(email.clone(), uid);
                    author_user.insert(a.author_id, uid);
                    st.users_existing += 1;
                    continue;
                }
            }
            // usuario nuevo con nombre único
            let base = username_from(&name);
            let mut username = base.clone();
            let mut i = 2;
            loop {
                let taken: Option<i64> = sqlx::query_scalar("SELECT id FROM users WHERE username = ?").bind(&username).fetch_optional(db).await?;
                if taken.is_none() {
                    break;
                }
                let suffix = format!("_{i}");
                username = format!("{}{suffix}", base.chars().take(30 - suffix.len()).collect::<String>());
                i += 1;
            }
            let (email_db, disabled) = if has_email {
                (email.clone(), false)
            } else {
                st.users_without_email += 1;
                (format!("sin-email-{}@invalid.zonalibre.org", a.author_id), true)
            };
            // contraseña inutilizable: se entra pidiendo una nueva por email
            let uid: i64 = sqlx::query_scalar(
                "INSERT INTO users (username, email, password_hash, display_name, disabled, legacy_mt_id) VALUES (?, ?, '!', ?, ?, ?) RETURNING id",
            )
            .bind(&username)
            .bind(&email_db)
            .bind(&display)
            .bind(disabled)
            .bind(a.author_id as i64)
            .fetch_one(db)
            .await?;
            if has_email {
                by_email.insert(email, uid);
            }
            author_user.insert(a.author_id, uid);
            st.users_new += 1;
        }
    }

    // --- blog a blog
    for (n, b) in blogs.iter().enumerate() {
        let (name, dir) = names[&b.blog_id].clone();
        let offset = b.blog_server_offset.unwrap_or(0.0);
        let title: String = {
            let t = opt_dec(&b.name);
            let t = t.trim();
            if t.is_empty() { name.clone() } else { t.chars().take(255).collect() }
        };
        let description: String = html_to_text(&opt_dec(&b.description)).replace('\n', " ").chars().take(300).collect();
        let blog_default = b.blog_convert_paras.clone().unwrap_or_else(|| "__default__".into());

        let mut tx = db.begin().await?;
        let bid: i64 = sqlx::query_scalar(
            "INSERT INTO blogs (name, title, description, settings, comments_default, moderate_comments, legacy_mt_id, legacy_dir)
             VALUES (?, ?, ?, '{}', ?, 1, ?, ?) RETURNING id",
        )
        .bind(&name)
        .bind(&title)
        .bind(&description)
        .bind(b.blog_allow_comments_default.unwrap_or(1) == 1)
        .bind(b.blog_id as i64)
        .bind(&dir)
        .fetch_one(&mut *tx)
        .await?;
        for (author, role) in members.get(&b.blog_id).map(|v| v.as_slice()).unwrap_or(&[]) {
            if let Some(uid) = author_user.get(author) {
                sqlx::query("INSERT IGNORE INTO blog_members (blog_id, user_id, role) VALUES (?, ?, ?)")
                    .bind(bid)
                    .bind(uid)
                    .bind(role)
                    .execute(&mut *tx)
                    .await?;
            }
        }

        // URLs antiguas de cada entrada (la última registrada gana)
        let urls: Vec<(i32, String)> = sqlx::query_as(
            "SELECT fileinfo_entry_id, fileinfo_url FROM mt_fileinfo
             WHERE fileinfo_blog_id = ? AND fileinfo_archive_type IN ('Individual', 'Page') AND fileinfo_entry_id IS NOT NULL
             ORDER BY fileinfo_id",
        )
        .bind(b.blog_id)
        .fetch_all(&src)
        .await?;
        let urls: HashMap<i32, String> = urls.into_iter().collect();
        let legacy_dir: Option<PathBuf> = opts.legacy_root.as_ref().map(|r| r.join(&dir));
        let exists = |p: &str| legacy_dir.as_ref().map(|d| d.join(&p[1..]).is_file());

        let entries: Vec<MtEntry> = sqlx::query_as(
            "SELECT entry_id, entry_status, entry_author_id, entry_allow_comments, entry_convert_breaks,
                    CAST(entry_title AS BINARY) AS title, CAST(entry_text AS BINARY) AS text,
                    CAST(entry_text_more AS BINARY) AS text_more, CAST(entry_basename AS BINARY) AS basename,
                    CAST(entry_authored_on AS CHAR) AS entry_authored_on, CAST(entry_modified_on AS CHAR) AS entry_modified_on
             FROM mt_entry WHERE entry_blog_id = ? ORDER BY entry_id",
        )
        .bind(b.blog_id)
        .fetch_all(&src)
        .await?;

        let mut slugs: HashSet<String> = HashSet::new();
        let mut legacy_seen: HashSet<String> = HashSet::new();
        let mut rows = Vec::with_capacity(entries.len());
        for e in &entries {
            let mut slug = render::slugify(&{
                let bn = opt_dec(&e.basename);
                if bn.trim().is_empty() { opt_dec(&e.title) } else { bn }
            });
            if slug.len() > 90 {
                slug.truncate(90);
            }
            let base = slug.clone();
            let mut i = 2;
            while !slugs.insert(slug.clone()) {
                slug = format!("{base}-{i}");
                i += 1;
            }
            let published = e.entry_status == Some(2);
            // URL antigua: la de MT si existe el fichero (o si no podemos comprobarlo); si no, /archives/000123.html
            let mut legacy = urls.get(&e.entry_id).and_then(|u| safe_legacy_path(u)).filter(|p| exists(p).unwrap_or(true));
            if legacy.is_none() {
                let guess = format!("/archives/{:06}.html", e.entry_id);
                if exists(&guess) == Some(true) {
                    legacy = Some(guess);
                }
            }
            if let Some(l) = &legacy {
                if !legacy_seen.insert(l.to_lowercase()) {
                    legacy = None;
                }
            }
            let fmt = match e.entry_convert_breaks.as_deref() {
                None | Some("__default__") => blog_default.as_str(),
                Some(x) => x,
            };
            // texto y continuación (extended entry), separados por <!--more-->
            let a = https_zonalibre(&mt_html(fmt, &opt_dec(&e.text)));
            let more = opt_dec(&e.text_more);
            let (html, clean, clean_more) = if more.trim().is_empty() {
                (a.clone(), render::sanitize_html(&a), None)
            } else {
                let m = https_zonalibre(&mt_html(fmt, &more));
                (format!("{a}\n<!--more-->\n{m}"), render::sanitize_html(&a), Some(render::sanitize_html(&m)))
            };
            let mut title: String = opt_dec(&e.title).trim().chars().take(255).collect();
            if title.is_empty() {
                title = "(sin título)".into();
            }
            let authored = shift(&e.entry_authored_on, offset);
            let modified = shift(&e.entry_modified_on, offset).or(authored).unwrap_or_else(db::now);
            if published && legacy.is_some() {
                st.posts_with_legacy_url += 1;
            }
            rows.push((
                e.entry_id,
                e.entry_author_id.and_then(|a| author_user.get(&a).copied()),
                title,
                slug,
                html,
                clean,
                if published { "published" } else { "draft" },
                e.entry_allow_comments.unwrap_or(1) == 1,
                if published { Some(authored.unwrap_or(modified)) } else { None },
                legacy,
                modified,
                clean_more,
            ));
        }
        for chunk in rows.chunks(200) {
            let mut qb: QueryBuilder<MySql> = QueryBuilder::new(
                "INSERT INTO posts (legacy_mt_id, blog_id, author_id, title, slug, format, body_source, body_html, body_more_html, status, comments_enabled, published_at, legacy_path, created_at, updated_at) ",
            );
            qb.push_values(chunk, |mut q, r| {
                q.push_bind(r.0 as i64)
                    .push_bind(bid)
                    .push_bind(r.1)
                    .push_bind(&r.2)
                    .push_bind(&r.3)
                    .push_bind("html")
                    .push_bind(&r.4)
                    .push_bind(&r.5)
                    .push_bind(&r.11)
                    .push_bind(r.6)
                    .push_bind(r.7)
                    .push_bind(r.8)
                    .push_bind(&r.9)
                    .push_bind(r.8.unwrap_or(r.10))
                    .push_bind(r.10);
            });
            qb.build().execute(&mut *tx).await?;
        }
        st.posts += rows.len();

        // comentarios
        let post_ids: HashMap<i64, i64> = sqlx::query_as::<_, (i64, i64)>("SELECT legacy_mt_id, id FROM posts WHERE blog_id = ?")
            .bind(bid)
            .fetch_all(&mut *tx)
            .await?
            .into_iter()
            .collect();
        let comments: Vec<MtComment> = sqlx::query_as(
            "SELECT comment_id, comment_entry_id, CAST(comment_author AS BINARY) AS author, CAST(comment_email AS BINARY) AS email,
                    CAST(comment_url AS BINARY) AS url, CAST(comment_text AS BINARY) AS text, comment_ip,
                    CAST(comment_created_on AS CHAR) AS comment_created_on, comment_visible, comment_junk_status
             FROM mt_comment WHERE comment_blog_id = ? ORDER BY comment_id",
        )
        .bind(b.blog_id)
        .fetch_all(&src)
        .await?;
        let crow: Vec<_> = comments
            .iter()
            .filter_map(|c| {
                let pid = *post_ids.get(&(c.comment_entry_id? as i64))?;
                let body = html_to_text(&opt_dec(&c.text));
                if body.is_empty() {
                    return None;
                }
                let name: String = {
                    let n = html_to_text(&opt_dec(&c.author));
                    let n = n.trim();
                    if n.is_empty() { "Anónimo".into() } else { n.chars().take(100).collect() }
                };
                let url = opt_dec(&c.url).trim().to_string();
                let url = if (url.starts_with("http://") || url.starts_with("https://")) && url.len() <= 255 { url } else { String::new() };
                let status = if c.comment_junk_status == Some(-1) {
                    "spam"
                } else if c.comment_visible == Some(1) {
                    "approved"
                } else {
                    "pending"
                };
                Some((
                    c.comment_id as i64,
                    pid,
                    name,
                    opt_dec(&c.email).trim().chars().take(120).collect::<String>(),
                    url,
                    body.chars().take(60_000).collect::<String>(),
                    status,
                    c.comment_ip.clone().unwrap_or_default().chars().take(45).collect::<String>(),
                    shift(&c.comment_created_on, offset).unwrap_or_else(db::now),
                ))
            })
            .collect();
        for chunk in crow.chunks(500) {
            let mut qb: QueryBuilder<MySql> = QueryBuilder::new(
                "INSERT INTO comments (legacy_mt_id, post_id, author_name, author_email, author_url, body, status, ip, created_at) ",
            );
            qb.push_values(chunk, |mut q, r| {
                q.push_bind(r.0).push_bind(r.1).push_bind(&r.2).push_bind(&r.3).push_bind(&r.4).push_bind(&r.5).push_bind(r.6).push_bind(&r.7).push_bind(r.8);
            });
            qb.build().execute(&mut *tx).await?;
        }
        st.comments += crow.len();
        tx.commit().await?;
        st.blogs += 1;
        if (n + 1) % 100 == 0 || n + 1 == blogs.len() {
            tracing::info!("importados {}/{} blogs ({} entradas, {} comentarios)", n + 1, blogs.len(), st.posts, st.comments);
        }
    }
    Ok(st)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodifica_texto_antiguo() {
        assert_eq!(dec("calificación".as_bytes()), "calificación");
        assert_eq!(dec(b"caf\xe9"), "café"); // latin1 suelto
        assert_eq!(dec(b"\x93hola\x94"), "“hola”"); // cp1252
        assert_eq!(dec("calificaciÃ³n".as_bytes()), "calificación"); // doble codificación
        assert_eq!(dec("Árbol ñandú".as_bytes()), "Árbol ñandú");
    }

    #[test]
    fn saltos_de_linea_mt() {
        assert_eq!(convert_breaks("hola\nque tal\n\nadios"), "<p>hola<br />\nque tal</p>\n\n<p>adios</p>");
        assert_eq!(convert_breaks("<ul><li>x</li></ul>\n\nfin"), "<ul><li>x</li></ul>\n\n<p>fin</p>");
    }

    #[test]
    fn comentarios_a_texto() {
        assert_eq!(html_to_text("Hola <b>tú</b><br />¿qué tal? &amp; <a href=\"http://x\">enlace</a>"), "Hola tú\n¿qué tal? & enlace");
        assert_eq!(html_to_text("&lt;script&gt;"), "<script>");
        assert_eq!(html_to_text("mañana & año &x"), "mañana & año &x");
    }

    #[test]
    fn carpetas_de_los_blogs() {
        assert_eq!(carpeta_del_blog("/opt/kungfulife/public_html"), "kungfulife");
        assert_eq!(carpeta_del_blog("/opt/kungfulife/public_html/"), "kungfulife");
        assert_eq!(carpeta_del_blog("/var/www/foo/htdocs"), "foo");
        assert_eq!(carpeta_del_blog("/opt/zonalibre/produccion/www/html/blog/lagranota/"), "lagranota");
        assert_eq!(carpeta_del_blog("/opt/zonalibre/produccion/www/html/blog/www/"), "www");
        assert_eq!(carpeta_del_blog(""), "");
        assert_eq!(blog_name_from_dir(&carpeta_del_blog("/home/x/Public_HTML")), "blog-x");
    }

    #[test]
    fn nombres() {
        assert_eq!(blog_name_from_dir("lagranota"), "lagranota");
        assert_eq!(blog_name_from_dir("el_lobo_estepario"), "el-lobo-estepario");
        assert_eq!(blog_name_from_dir("Burdon"), "burdon");
        assert_eq!(blog_name_from_dir("garusi.27032013"), "garusi-27032013");
        assert_eq!(blog_name_from_dir("x"), "blog-x");
        assert_eq!(username_from("José Pérez"), "Jose_Perez");
        assert_eq!(username_from("ab"), "usuario_ab");
    }

    #[test]
    fn rutas_antiguas() {
        assert_eq!(safe_legacy_path("/archives/2009/04/a.html").as_deref(), Some("/archives/2009/04/a.html"));
        assert!(safe_legacy_path("/../etc/x.html").is_none());
        assert!(safe_legacy_path("archives/a.html").is_none());
        assert!(safe_legacy_path("/archives/a.cgi").is_none());
    }

    #[test]
    fn enlaces_https() {
        assert_eq!(
            https_zonalibre(r#"<img src="http://lagranota.zonalibre.org/a.jpg"> <a href="http://otro.com/">"#),
            r#"<img src="https://lagranota.zonalibre.org/a.jpg"> <a href="http://otro.com/">"#
        );
    }

    #[test]
    fn fechas_raras() {
        let f = |s| parse_mt_date(s).map(|d| d.to_string());
        assert_eq!(f("2009-04-07 10:20:30").as_deref(), Some("2009-04-07 10:20:30"));
        assert_eq!(f("2003-07-00 00:00:00").as_deref(), Some("2003-07-01 00:00:00"));
        assert_eq!(f("2003-00-00 12:00:00").as_deref(), Some("2003-01-01 12:00:00"));
        assert_eq!(f("2005-02-31 00:00:00").as_deref(), Some("2005-02-28 00:00:00"));
        assert_eq!(f("0000-00-00 00:00:00"), None);
        assert_eq!(f("basura"), None);
    }

    #[test]
    fn emails() {
        assert!(valid_email("a@b.es"));
        assert!(!valid_email("sin arroba"));
        assert!(!valid_email("a@b"));
        assert!(!valid_email("a b@c.es"));
    }
}

// ------------------------------------------------------------ categorías

/// Importa las categorías de Movable Type (mt_category) y sus entradas (mt_placement) de los blogs
/// ya importados. Se puede repetir: lo ya importado se reaprovecha. Devuelve (categorías, asignaciones).
pub async fn categorias(db: &Db, source: &str) -> Result<(usize, usize)> {
    let src = sqlx::mysql::MySqlPoolOptions::new().max_connections(2).connect_with(MySqlConnectOptions::from_str(source)?).await?;
    let blogs: HashMap<i64, i64> = sqlx::query_as::<_, (i64, i64)>("SELECT legacy_mt_id, id FROM blogs WHERE legacy_mt_id IS NOT NULL").fetch_all(db).await?.into_iter().collect();
    let filas: Vec<(i64, i64, Vec<u8>, Option<Vec<u8>>)> = sqlx::query_as(
        "SELECT CAST(category_id AS SIGNED), CAST(category_blog_id AS SIGNED), CAST(category_label AS BINARY), CAST(category_description AS BINARY) FROM mt_category
         WHERE category_class = 'category' OR category_class IS NULL ORDER BY category_id",
    )
    .fetch_all(&src)
    .await?;
    let mut mapa: HashMap<i64, i64> = HashMap::new();
    let mut nuevas = 0;
    for (mt_id, mt_blog, label, desc) in filas {
        let Some(&blog_id) = blogs.get(&mt_blog) else { continue };
        let nombre: String = dec(&label).split_whitespace().collect::<Vec<_>>().join(" ").chars().take(crate::categorias::MAX_NOMBRE).collect();
        let Some(slug) = crate::categorias::slug(&nombre) else { continue };
        let ya: Option<i64> = sqlx::query_scalar("SELECT id FROM categories WHERE (blog_id = ? AND slug = ?) OR legacy_mt_id = ? LIMIT 1")
            .bind(blog_id)
            .bind(&slug)
            .bind(mt_id)
            .fetch_optional(db)
            .await?;
        let id = match ya {
            Some(i) => i,
            None => {
                nuevas += 1;
                let d = desc.as_deref().map(dec).filter(|d| !d.trim().is_empty());
                sqlx::query_scalar("INSERT INTO categories (blog_id, name, slug, description, legacy_mt_id) VALUES (?, ?, ?, ?, ?) RETURNING id")
                    .bind(blog_id)
                    .bind(&nombre)
                    .bind(&slug)
                    .bind(d)
                    .bind(mt_id)
                    .fetch_one(db)
                    .await?
            }
        };
        mapa.insert(mt_id, id);
    }
    let posts: HashMap<i64, i64> = sqlx::query_as::<_, (i64, i64)>("SELECT legacy_mt_id, id FROM posts WHERE legacy_mt_id IS NOT NULL").fetch_all(db).await?.into_iter().collect();
    let lugares: Vec<(i64, i64, i64)> = sqlx::query_as(
        "SELECT CAST(placement_entry_id AS SIGNED), CAST(placement_category_id AS SIGNED), CAST(placement_is_primary AS SIGNED) FROM mt_placement ORDER BY placement_id",
    )
    .fetch_all(&src)
    .await?;
    let mut asignadas = 0;
    for (entrada, cat, principal) in lugares {
        let (Some(&post), Some(&c)) = (posts.get(&entrada), mapa.get(&cat)) else { continue };
        let r = sqlx::query("INSERT IGNORE INTO post_categories (post_id, category_id, is_primary) VALUES (?, ?, ?)").bind(post).bind(c).bind(principal != 0).execute(db).await?;
        asignadas += r.rows_affected() as usize;
    }
    Ok((nuevas, asignadas))
}

// ------------------------------------------------------------ continuaciones

/// Vuelve a separar el texto y la continuación («Continúa leyendo») de las entradas importadas, que la
/// primera importación juntó. Solo toca las que no se han editado desde entonces. Devuelve (separadas, saltadas).
pub async fn separar_continuaciones(db: &Db, source: &str) -> Result<(usize, usize)> {
    let src = sqlx::mysql::MySqlPoolOptions::new().max_connections(2).connect_with(MySqlConnectOptions::from_str(source)?).await?;
    let filas: Vec<(i64, Option<String>, Option<String>, Option<Vec<u8>>, Option<Vec<u8>>)> = sqlx::query_as(
        "SELECT CAST(e.entry_id AS SIGNED), e.entry_convert_breaks, b.blog_convert_paras, CAST(e.entry_text AS BINARY), CAST(e.entry_text_more AS BINARY)
         FROM mt_entry e JOIN mt_blog b ON b.blog_id = e.entry_blog_id WHERE e.entry_text_more IS NOT NULL AND e.entry_text_more <> ''",
    )
    .fetch_all(&src)
    .await?;
    let (mut hechas, mut saltadas) = (0, 0);
    for (mt_id, conv, def, text, more) in filas {
        let fila: Option<(i64, String)> = sqlx::query_as("SELECT id, body_source FROM posts WHERE legacy_mt_id = ? AND body_more_html IS NULL")
            .bind(mt_id)
            .fetch_optional(db)
            .await?;
        let Some((id, actual)) = fila else { continue };
        let def = def.unwrap_or_else(|| "__default__".into());
        let fmt = match conv.as_deref() {
            None | Some("__default__") => def.as_str(),
            Some(x) => x,
        };
        let a = opt_dec(&text);
        let m = opt_dec(&more);
        if m.trim().is_empty() {
            continue;
        }
        // tal cual lo dejó la importación: si no coincide, se ha editado y no se toca
        if actual != https_zonalibre(&mt_html(fmt, &format!("{a}\n\n{m}"))) {
            saltadas += 1;
            continue;
        }
        let intro = https_zonalibre(&mt_html(fmt, &a));
        let resto = https_zonalibre(&mt_html(fmt, &m));
        sqlx::query("UPDATE posts SET body_source = ?, body_html = ?, body_more_html = ? WHERE id = ?")
            .bind(format!("{intro}\n<!--more-->\n{resto}"))
            .bind(render::sanitize_html(&intro))
            .bind(render::sanitize_html(&resto))
            .bind(id)
            .execute(db)
            .await?;
        hechas += 1;
    }
    Ok((hechas, saltadas))
}
