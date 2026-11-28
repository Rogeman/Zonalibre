//! Recepción de comentarios desde las páginas estáticas de los blogs.

use super::{client_ip, page, AppError, AppState};
use crate::db;
use crate::generator;
use axum::extract::{ConnectInfo, Path, State};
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
    let post = db::post_by_id(&st.db, post_id).await?.filter(|p| p.status == "published").ok_or(AppError::NotFound)?;
    let blog = db::blog_by_id(&st.db, post.blog_id).await?.ok_or(AppError::NotFound)?;
    let post_url = format!("{}{}", st.cfg.blog_url(&blog.name), generator::post_path(&post));

    // El formulario debe venir del propio blog.
    if let Some(origin) = headers.get(header::ORIGIN).and_then(|o| o.to_str().ok()) {
        if origin.trim_end_matches('/') != st.cfg.blog_url(&blog.name) {
            return Err(AppError::Forbidden);
        }
    }
    if !post.comments_enabled {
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
    let links = texto.matches("http").count();
    let status = if links > 3 {
        "spam"
    } else if blog.moderate_comments {
        "pending"
    } else {
        "approved"
    };
    sqlx::query("INSERT INTO comments (post_id, author_name, author_email, author_url, body, status, ip) VALUES (?, ?, ?, ?, ?, ?, ?)")
        .bind(post.id)
        .bind(nombre)
        .bind(f.email.trim().chars().take(120).collect::<String>())
        .bind(web)
        .bind(texto)
        .bind(status)
        .bind(ip.to_string())
        .execute(&st.db)
        .await?;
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
