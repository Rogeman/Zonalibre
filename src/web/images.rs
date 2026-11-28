//! Subida, listado y borrado de imágenes de un blog.

use super::panel::{access, base, CsrfOnly};
use super::{check_csrf, page, AppError, AppState, Auth};
use crate::media;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Json, Redirect, Response};
use axum::Form;
use minijinja::{context, value::Serde};
use serde::{Deserialize, Serialize};
use std::time::Duration;

type R = Result<Response, AppError>;

fn bad(m: impl Into<String>) -> AppError {
    AppError::BadRequest(m.into())
}

/// POST /b/{blog}/imagenes (multipart: csrf, archivo). Devuelve JSON con la URL.
pub async fn upload(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>, headers: HeaderMap, mut mp: Multipart) -> R {
    let (blog, _role) = access(&st, &s, &name).await?;
    let mut csrf = String::new();
    let mut data: Option<Vec<u8>> = None;
    while let Some(field) = mp.next_field().await.map_err(|_| bad("Subida incompleta."))? {
        match field.name() {
            Some("csrf") => csrf = field.text().await.map_err(|_| bad("Subida incompleta."))?,
            Some("archivo") => data = Some(field.bytes().await.map_err(|_| bad("La imagen pasa de 15 MB."))?.to_vec()),
            _ => {}
        }
    }
    check_csrf(&st, &s, &headers, &csrf)?;
    if !st.limiter.allow(&format!("subida-{}", s.user.id), std::net::Ipv4Addr::UNSPECIFIED.into(), 100, Duration::from_secs(3600)) {
        return Err(AppError::TooMany);
    }
    let data = data.ok_or_else(|| bad("No has elegido ninguna imagen."))?;
    // decodificar y recodificar fuera del hilo del servidor
    let processed = tokio::task::spawn_blocking(move || media::process(&data))
        .await
        .map_err(|e| AppError::Internal(e.into()))?
        .map_err(|e| bad(e.to_string()))?;

    let rel = media::new_rel_path(processed.ext);
    let file = st.cfg.uploads_dir.join(&blog.name).join(media::safe_rel(&rel)?);
    std::fs::create_dir_all(file.parent().unwrap())?;
    std::fs::write(&file, &processed.bytes)?;
    // enlazarla ya en el blog publicado, para poder verla antes de regenerar
    let live = st.cfg.sites_dir.join(&blog.name).join(&rel);
    if st.cfg.sites_dir.join(&blog.name).exists() {
        std::fs::create_dir_all(live.parent().unwrap())?;
        if std::fs::hard_link(&file, &live).is_err() {
            std::fs::copy(&file, &live)?;
        }
    }
    sqlx::query("INSERT INTO media (blog_id, user_id, path, width, height, bytes) VALUES (?, ?, ?, ?, ?, ?)")
        .bind(blog.id)
        .bind(s.user.id)
        .bind(&rel)
        .bind(processed.width as i32)
        .bind(processed.height as i32)
        .bind(processed.bytes.len() as i64)
        .execute(&st.db)
        .await?;
    crate::actividad::registrar(&st.db, "imagen_subida", Some(s.user.id), Some(blog.id), &rel).await;
    let url = format!("{}/{rel}", st.cfg.blog_url(&blog.name));
    Ok(Json(serde_json::json!({ "url": url, "width": processed.width, "height": processed.height })).into_response())
}

#[derive(Serialize, sqlx::FromRow)]
struct MediaRow {
    id: i64,
    user_id: Option<i64>,
    path: String,
    width: i32,
    height: i32,
    bytes: i64,
    uploader: Option<String>,
}

#[derive(Deserialize, Default)]
pub struct Flash {
    #[serde(default)]
    ok: String,
}

pub async fn list(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>, Query(f): Query<Flash>) -> R {
    let (blog, role) = access(&st, &s, &name).await?;
    let rows = sqlx::query_as::<_, MediaRow>(
        "SELECT m.id, m.user_id, m.path, m.width, m.height, m.bytes, u.display_name AS uploader
         FROM media m LEFT JOIN users u ON u.id = m.user_id WHERE m.blog_id = ? ORDER BY m.id DESC LIMIT 500",
    )
    .bind(blog.id)
    .fetch_all(&st.db)
    .await?;
    let blog_url = st.cfg.blog_url(&blog.name);
    let items: Vec<minijinja::Value> = rows
        .iter()
        .map(|m| {
            context! {
                url => format!("{blog_url}/{}", m.path),
                can_delete => role == "owner" || m.user_id == Some(s.user.id),
                kb => m.bytes / 1024,
                ..minijinja::Value::from(Serde(m))
            }
        })
        .collect();
    page("images.html", context! { blog => Serde(&blog), role => role, images => items, ok => f.ok, ..base(&st, &s).await? })
}

pub async fn delete(State(st): State<AppState>, Auth(s): Auth, Path((name, id)): Path<(String, i64)>, headers: HeaderMap, Form(f): Form<CsrfOnly>) -> R {
    check_csrf(&st, &s, &headers, &f.csrf)?;
    let (blog, role) = access(&st, &s, &name).await?;
    let row: Option<(String, Option<i64>)> = sqlx::query_as("SELECT path, user_id FROM media WHERE id = ? AND blog_id = ?")
        .bind(id)
        .bind(blog.id)
        .fetch_optional(&st.db)
        .await?;
    let (rel, owner) = row.ok_or(AppError::NotFound)?;
    if role != "owner" && owner != Some(s.user.id) {
        return Err(AppError::Forbidden);
    }
    let rel_path = media::safe_rel(&rel)?;
    for root in [&st.cfg.uploads_dir, &st.cfg.sites_dir] {
        let _ = std::fs::remove_file(root.join(&blog.name).join(rel_path));
    }
    sqlx::query("DELETE FROM media WHERE id = ?").bind(id).execute(&st.db).await?;
    Ok(Redirect::to(&format!("/b/{}/imagenes?ok=imagen-borrada", blog.name)).into_response())
}
