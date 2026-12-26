//! Admin: «Aprobar» (sacar de la cuarentena) y «Borrar como spam», desde la lista de blogs en
//! cuarentena y sospechosos del monitor. Ver cuarentena.rs.

use super::{check_csrf, AppError, AppState, Auth};
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::Redirect;
use axum::Form;
use serde::Deserialize;

#[derive(Deserialize)]
pub struct AprobarF {
    csrf: String,
}

/// POST /admin/blogs/{blog}/aprobar
pub async fn aprobar(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>, headers: HeaderMap, Form(f): Form<AprobarF>) -> Result<Redirect, AppError> {
    if !s.user.is_admin {
        return Err(AppError::Forbidden);
    }
    check_csrf(&st, &s, &headers, &f.csrf)?;
    let blog = crate::db::blog_by_name(&st.db, &name).await?.ok_or(AppError::NotFound)?;
    crate::cuarentena::aprobar(&st.cfg, &st.db, blog.id, Some(s.user.id)).await?;
    Ok(Redirect::to(&format!("/admin/monitor?ok=aprobado&blog={}#cuarentena", blog.name)))
}

#[derive(Deserialize)]
pub struct SpamF {
    csrf: String,
    #[serde(default)]
    confirmar: String,
}

/// POST /admin/blogs/{blog}/spam: si está en cuarentena basta con el botón; si ya está aprobado hay
/// que escribir el nombre del blog para confirmar
pub async fn borrar(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>, headers: HeaderMap, Form(f): Form<SpamF>) -> Result<Redirect, AppError> {
    if !s.user.is_admin {
        return Err(AppError::Forbidden);
    }
    check_csrf(&st, &s, &headers, &f.csrf)?;
    let blog = crate::db::blog_by_name(&st.db, &name).await?.ok_or(AppError::NotFound)?;
    if f.confirmar.trim() != blog.name && !crate::cuarentena::en_cuarentena(&st.db, blog.id).await? {
        return Err(AppError::BadRequest("Este blog no está en cuarentena: para borrarlo como spam escribe el nombre exacto del blog.".into()));
    }
    let b = crate::cuarentena::borrar_como_spam(&st.cfg, &st.db, &blog, s.user.id).await?;
    tracing::info!("blog {} borrado como spam por {}; cuentas desactivadas: {:?}; copia en {}", blog.name, s.user.username, b.desactivados, b.copia.display());
    Ok(Redirect::to(&format!("/admin/monitor?ok=spam&blog={}#cuarentena", blog.name)))
}
