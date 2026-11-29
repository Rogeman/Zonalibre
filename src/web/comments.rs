//! Comentarios: el formulario vive en el panel (/comentar/{post}) con antispam (antispam.rs);
//! las páginas estáticas de los blogs solo enlazan a él.

use super::{check_origin, client_ip, page, AppError, AppState};
use crate::antispam;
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

#[derive(Deserialize, Default)]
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
    /// Token firmado del formulario (ver antispam.rs)
    #[serde(default)]
    token: String,
    /// Solución de la prueba de trabajo
    #[serde(default)]
    pow: String,
}

fn unix() -> i64 {
    chrono::Utc::now().timestamp()
}

/// Cuenta un envío rechazado por el antispam (se ve en /admin/monitor).
pub(super) async fn rechazado(st: &AppState, motivo: &str) {
    let r = sqlx::query("INSERT INTO comment_rejects (day, reason, n) VALUES (?, ?, 1) ON DUPLICATE KEY UPDATE n = n + 1")
        .bind(db::now().date())
        .bind(motivo)
        .execute(&st.db)
        .await;
    if let Err(e) = r {
        tracing::warn!("no se pudo contar el rechazo: {e}");
    }
}

/// Entrada publicada, su blog y la URL de la entrada
async fn entrada(st: &AppState, post_id: i64) -> Result<(db::Post, db::Blog, String), AppError> {
    let post = db::post_by_id(&st.db, post_id).await?.filter(|p| p.status == "published").ok_or(AppError::NotFound)?;
    let blog = db::blog_by_id(&st.db, post.blog_id).await?.ok_or(AppError::NotFound)?;
    let url = format!("{}{}", st.cfg.blog_url(&blog.name), generator::post_path(&post));
    Ok((post, blog, url))
}

fn cerrados(post_url: &str) -> Result<Response, AppError> {
    page("message.html", context! { title => "Comentarios cerrados", message => "Esta entrada ya no admite comentarios.", back => post_url })
}

fn formulario(st: &AppState, post: &db::Post, blog: &db::Blog, post_url: &str, huella: &str, f: &CommentForm, error: Option<&str>) -> Result<Response, AppError> {
    let token = antispam::token(&st.cfg.ip_key, post.id, unix(), huella);
    let mut res = page("comentar.html", context! {
        post_title => &post.title, blog_title => &blog.title, post_url => post_url, post_id => post.id,
        token => token, bits => antispam::POW_BITS, moderado => blog.moderate_comments,
        nombre => &f.nombre, email => &f.email, web => &f.web, texto => &f.texto, error => error,
    })?;
    res.headers_mut().insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    Ok(res)
}

/// GET /comentar/{post}: formulario para comentar una entrada
pub async fn form(
    State(st): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(post_id): Path<i64>,
) -> Result<Response, AppError> {
    let (post, blog, post_url) = entrada(&st, post_id).await?;
    if !db::comentarios_abiertos(&blog, post.comments_enabled, post.published_at) {
        return cerrados(&post_url);
    }
    let ip = client_ip(&st, &headers, addr);
    if !st.limiter.allow("formulario_comentario", ip, 30, Duration::from_secs(600)) {
        return Err(AppError::TooMany);
    }
    let huella = crate::geo::huella(&ip.to_string());
    formulario(&st, &post, &blog, &post_url, &huella.hash, &CommentForm::default(), None)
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

/// Formulario de las plantillas de Movable Type (POST <CGIPath>mt-comments.cgi): solo interesa entry_id.
#[derive(Deserialize)]
pub struct MtCommentForm {
    #[serde(default)]
    entry_id: String,
}

/// entry_id de las plantillas (MTEntryID) -> id de la entrada
async fn post_de_mt(st: &AppState, entry_id: &str) -> Result<i64, AppError> {
    let n: i64 = entry_id.trim().parse().map_err(|_| AppError::NotFound)?;
    if n >= crate::mt::NEW_ID_OFFSET {
        return Ok(n - crate::mt::NEW_ID_OFFSET);
    }
    sqlx::query_scalar("SELECT id FROM posts WHERE legacy_mt_id = ?").bind(n).fetch_optional(&st.db).await?.ok_or(AppError::NotFound)
}

/// POST mt-comments.cgi: el formulario viejo de Movable Type ya no se acepta (casi todo
/// lo que llega así es spam). A una persona con una página vieja se le manda al nuevo.
pub async fn mt_submit(State(st): State<AppState>, Form(f): Form<MtCommentForm>) -> Result<Response, AppError> {
    rechazado(&st, "formulario_viejo").await;
    let post_id = post_de_mt(&st, &f.entry_id).await?;
    let mut res = page("message.html", context! {
        title => "Formulario antiguo",
        message => "Esta página usa un formulario de comentarios que ya no funciona. Vuelve a escribir tu comentario en el nuevo formulario.",
        back => format!("/comentar/{post_id}"),
    })?;
    *res.status_mut() = axum::http::StatusCode::GONE;
    Ok(res)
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
    let (post, blog, post_url) = entrada(&st, post_id).await?;
    // El formulario está en el propio panel.
    check_origin(&st, &headers)?;
    if !db::comentarios_abiertos(&blog, post.comments_enabled, post.published_at) {
        return cerrados(&post_url);
    }
    let ip = client_ip(&st, &headers, addr);
    let huella = crate::geo::huella(&ip.to_string());
    if !f.sitio.is_empty() {
        // bot: fingimos que ha ido bien
        rechazado(&st, "trampa").await;
        return Ok(Redirect::to(&format!("{post_url}#comentarios")).into_response());
    }
    let nonce = match antispam::verificar(&st.cfg.ip_key, &f.token, &f.pow, post.id, unix(), &huella.hash) {
        Ok(n) => n,
        Err(r) => {
            rechazado(&st, r.clave()).await;
            let msg = match r {
                antispam::Rechazo::Rapido => "Has enviado el comentario demasiado deprisa. Espera unos segundos y vuelve a enviarlo.",
                antispam::Rechazo::Trabajo => "Tu navegador no ha terminado de preparar el envío (hace falta JavaScript). Espera un momento y vuelve a enviarlo.",
                _ => "El formulario ha caducado o no es válido. Vuelve a enviarlo desde aquí.",
            };
            return formulario(&st, &post, &blog, &post_url, &huella.hash, &f, Some(msg));
        }
    };
    if !st.limiter.allow("comentario", ip, 5, Duration::from_secs(600)) {
        return Err(AppError::TooMany);
    }
    let nombre = f.nombre.trim();
    let texto = f.texto.trim();
    let web = f.web.trim();
    if nombre.is_empty() || nombre.chars().count() > 60 || texto.is_empty() || texto.chars().count() > 5000 {
        return formulario(&st, &post, &blog, &post_url, &huella.hash, &f, Some("Hacen falta un nombre (máx. 60 caracteres) y un comentario (máx. 5000)."));
    }
    // cada token sirve una sola vez
    let nuevo = sqlx::query("INSERT IGNORE INTO comment_tokens (nonce, used_at) VALUES (?, ?)").bind(&nonce).bind(db::now()).execute(&st.db).await?;
    if nuevo.rows_affected() == 0 {
        rechazado(&st, "repetido").await;
        return formulario(&st, &post, &blog, &post_url, &huella.hash, &f, Some("Este formulario ya se envió. Si quieres mandar otro comentario, envíalo de nuevo desde aquí."));
    }
    sqlx::query("DELETE FROM comment_tokens WHERE used_at < ?").bind(db::now() - chrono::Duration::seconds(antispam::MAX_SEGUNDOS + 3600)).execute(&st.db).await?;
    let web = if (web.starts_with("http://") || web.starts_with("https://")) && web.len() <= 200 { web } else { "" };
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
