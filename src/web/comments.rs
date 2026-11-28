//! Recepción de comentarios desde las páginas estáticas de los blogs.

use super::{client_ip, page, AppError, AppState};
use crate::db;
use crate::generator;
use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::{header, HeaderMap};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use minijinja::context;
use serde::Deserialize;
use std::net::SocketAddr;
use std::time::Duration;

#[derive(Deserialize)]
pub struct CommentForm {
    #[serde(default)]
    nombre: String,
    #[serde(default)]
    email: String,
    #[serde(default)]
    web: String,
    #[serde(default)]
    texto: String,
    /// Campo trampa: está oculto, solo lo rellenan los bots.
    #[serde(default)]
    sitio: String,
}

pub async fn submit(
    State(st): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(post_id): Path<i64>,
    Form(f): Form<CommentForm>,
) -> Result<Response, AppError> {
    procesar(st, addr, headers, post_id, f).await
}

/// Formulario de las plantillas de Movable Type (POST <CGIPath>mt-comments.cgi):
/// entry_id, author, email, url, text.
#[derive(Deserialize)]
pub struct MtCommentForm {
    #[serde(default)]
    entry_id: String,
    #[serde(default)]
    author: String,
    #[serde(default)]
    email: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    text: String,
}

/// entry_id de las plantillas (MTEntryID) -> id de la entrada
async fn post_de_mt(st: &AppState, entry_id: &str) -> Result<i64, AppError> {
    let n: i64 = entry_id.trim().parse().map_err(|_| AppError::NotFound)?;
    if n >= crate::mt::NEW_ID_OFFSET {
        return Ok(n - crate::mt::NEW_ID_OFFSET);
    }
    sqlx::query_scalar("SELECT id FROM posts WHERE legacy_mt_id = ?").bind(n).fetch_optional(&st.db).await?.ok_or(AppError::NotFound)
}

pub async fn mt_submit(
    State(st): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Form(f): Form<MtCommentForm>,
) -> Result<Response, AppError> {
    let post_id = post_de_mt(&st, &f.entry_id).await?;
    let cf = CommentForm { nombre: f.author, email: f.email, web: f.url, texto: f.text, sitio: String::new() };
    procesar(st, addr, headers, post_id, cf).await
}

#[derive(Deserialize)]
pub struct MtQuery {
    #[serde(default)]
    entry_id: String,
    #[serde(default)]
    search: String,
    #[serde(default, rename = "IncludeBlogs")]
    include_blogs: String,
}

/// GET mt-comments.cgi?entry_id=N (los antiguos enlaces "Comentarios" en ventana): a la entrada
pub async fn mt_comments_get(State(st): State<AppState>, Query(q): Query<MtQuery>) -> Result<Response, AppError> {
    let post_id = post_de_mt(&st, &q.entry_id).await?;
    let post = db::post_by_id(&st.db, post_id).await?.filter(|p| p.status == "published").ok_or(AppError::NotFound)?;
    let blog = db::blog_by_id(&st.db, post.blog_id).await?.ok_or(AppError::NotFound)?;
    Ok(Redirect::to(&format!("{}{}#comments", st.cfg.blog_url(&blog.name), generator::post_path(&post))).into_response())
}

/// GET mt-search.cgi?search=...&IncludeBlogs=ID: los blogs son estáticos; se busca en DuckDuckGo dentro del blog
pub async fn mt_search(State(st): State<AppState>, Query(q): Query<MtQuery>) -> Result<Response, AppError> {
    let host = match q.include_blogs.split(',').next().and_then(|x| x.trim().parse::<i64>().ok()) {
        Some(id) => match db::blog_by_id(&st.db, id).await? {
            Some(b) => format!("{}.{}", b.name, st.cfg.base_domain),
            None => st.cfg.base_domain.clone(),
        },
        None => st.cfg.base_domain.clone(),
    };
    let consulta = format!("site:{host} {}", q.search.trim());
    let enc: String = consulta.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    Ok(Redirect::to(&format!("https://duckduckgo.com/?q={enc}")).into_response())
}

async fn procesar(st: AppState, addr: SocketAddr, headers: HeaderMap, post_id: i64, f: CommentForm) -> Result<Response, AppError> {
    let post = db::post_by_id(&st.db, post_id).await?.filter(|p| p.status == "published").ok_or(AppError::NotFound)?;
    let blog = db::blog_by_id(&st.db, post.blog_id).await?.ok_or(AppError::NotFound)?;
    let post_url = format!("{}{}", st.cfg.blog_url(&blog.name), generator::post_path(&post));

    // El formulario debe venir del propio blog.
    if let Some(origin) = headers.get(header::ORIGIN).and_then(|o| o.to_str().ok()) {
        if origin.trim_end_matches('/') != st.cfg.blog_url(&blog.name) {
            return Err(AppError::Forbidden);
        }
    }
    if !db::comentarios_abiertos(&blog, post.comments_enabled, post.published_at) {
        return page("message.html", context! { title => "Comentarios cerrados", message => "Esta entrada ya no admite comentarios.", back => post_url });
    }
    let ip = client_ip(&st, &headers, addr);
    if !f.sitio.is_empty() {
        // bot: fingimos que ha ido bien
        return Ok(Redirect::to(&format!("{post_url}#comentarios")).into_response());
    }
    if !st.limiter.allow("comentario", ip, 5, Duration::from_secs(600)) {
        return Err(AppError::TooMany);
    }
    let nombre = f.nombre.trim();
    let texto = f.texto.trim();
    let web = f.web.trim();
    if nombre.is_empty() || nombre.chars().count() > 60 || texto.is_empty() || texto.chars().count() > 5000 {
        return Err(AppError::BadRequest("Hacen falta un nombre (máx. 60 caracteres) y un comentario (máx. 5000).".into()));
    }
    let web = if (web.starts_with("http://") || web.starts_with("https://")) && web.len() <= 200 { web } else { "" };
    let huella = crate::geo::huella(&ip.to_string());
    let email = f.email.trim();
    // ¿Ha publicado ya algún comentario aprobado (mismo email o misma huella)?
    let conocido: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM comments WHERE status = 'approved' AND ((author_email <> '' AND author_email = ?) OR (ip <> '' AND ip = ?)))",
    )
    .bind(email)
    .bind(&huella.hash)
    .fetch_one(&st.db)
    .await?;
    let status = clasificar(nombre, texto, conocido, blog.moderate_comments);
    sqlx::query("INSERT INTO comments (post_id, author_name, author_email, author_url, body, status, ip, country, city) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)")
        .bind(post.id)
        .bind(nombre)
        .bind(f.email.trim().chars().take(120).collect::<String>())
        .bind(web)
        .bind(texto)
        .bind(status)
        .bind(&huella.hash)
        .bind(&huella.pais)
        .bind(&huella.ciudad)
        .execute(&st.db)
        .await?;
    crate::actividad::registrar_ip(&st.db, &format!("comentario_{status}"), None, Some(blog.id), &format!("{nombre} en «{}»", post.title), Some(&ip.to_string())).await;
    if status == "approved" {
        generator::build_blog(&st.cfg, &st.db, blog.id).await?;
        return Ok(Redirect::to(&format!("{post_url}#comentarios")).into_response());
    }
    page("message.html", context! {
        title => "¡Gracias!",
        message => "Tu comentario se publicará cuando lo apruebe el autor del blog.",
        back => post_url,
    })
}

fn cirilico(c: char) -> bool {
    ('\u{0400}'..='\u{04FF}').contains(&c)
}

/// Estado de un comentario nuevo: "spam", "pending" (a revisar) o "approved".
/// - spam: muchos enlaces, BBCode de enlaces ([url=...]) o escrito sobre todo en cirílico
///   (los blogs son en español; es casi todo el spam que llega).
/// - a revisar: el blog modera, o trae enlaces y quien escribe no ha comentado antes.
pub fn clasificar(nombre: &str, texto: &str, conocido: bool, moderar: bool) -> &'static str {
    let t = texto.to_lowercase();
    let enlaces = t.matches("http").count() + t.matches("www.").count();
    let letras = texto.chars().filter(|c| c.is_alphabetic()).count();
    let cir = texto.chars().filter(|c| cirilico(*c)).count();
    if enlaces > 3 || t.contains("[url") || t.contains("[link=") || (letras > 0 && cir * 100 / letras > 30) || nombre.chars().any(cirilico) {
        "spam"
    } else if moderar || (enlaces > 0 && !conocido) {
        "pending"
    } else {
        "approved"
    }
}

#[cfg(test)]
mod tests {
    use super::clasificar;

    #[test]
    fn spam() {
        assert_eq!(clasificar("Justincet", "Стоимость эвакуатора межгород https://x.ru", true, false), "spam");
        assert_eq!(clasificar("Pepe", "Great work! [URL=http://x]cheap[/URL]", true, false), "spam");
        assert_eq!(clasificar("Pepe", "a http://1 http://2 http://3 http://4", true, false), "spam");
        assert_eq!(clasificar("Иван", "hola", true, false), "spam");
    }

    #[test]
    fn legitimos() {
        assert_eq!(clasificar("Ana", "¡Qué buena entrada! Me ha encantado.", false, false), "approved");
        assert_eq!(clasificar("Ana", "Mira esto: https://elpais.com/x", false, false), "pending");
        assert_eq!(clasificar("Ana", "Mira esto: https://elpais.com/x", true, false), "approved");
        assert_eq!(clasificar("Ana", "Hola", true, true), "pending");
        // una palabra rusa suelta en un texto en español no lo hace spam
        assert_eq!(clasificar("Ana", "En Moscú dicen спасибо por todo, qué viaje tan bonito hicimos este verano", false, false), "approved");
    }
}
