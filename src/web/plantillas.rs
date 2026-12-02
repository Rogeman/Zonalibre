//! Plantillas propias de Movable Type: editar, volver a la original y elegir el modo de diseño.

use super::panel::{base, CsrfOnly};
use super::{check_csrf, page, AppError, AppState, Auth};
use crate::auth::Session;
use crate::db::{self, Blog};
use crate::generator;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use minijinja::{context, value::Serde};
use serde::{Deserialize, Serialize};

type R = Result<Response, AppError>;

async fn owner(st: &AppState, s: &Session, name: &str) -> Result<Blog, AppError> {
    let blog = db::blog_by_name(&st.db, name).await?.ok_or(AppError::NotFound)?;
    let role = db::role_in_blog(&st.db, s.user.id, blog.id).await?;
    if role.as_deref() != Some("owner") && !s.user.is_admin {
        return Err(AppError::Forbidden);
    }
    Ok(blog)
}

#[derive(Serialize, sqlx::FromRow)]
struct TplFila {
    id: i64,
    kind: String,
    name: String,
    out_file: Option<String>,
    bytes: i64,
    cambiada: bool,
}

#[derive(Deserialize, Default)]
pub struct VerQ {
    #[serde(default)]
    id: i64,
    #[serde(default)]
    ok: String,
}

const ORDEN: &str = "FIELD(kind, 'index', 'individual', 'archive', 'module', 'widget', 'category', 'page'), name";

/// GET /b/{blog}/plantillas[?id=N]
pub async fn lista(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>, Query(q): Query<VerQ>) -> R {
    let blog = owner(&st, &s, &name).await?;
    let filas = sqlx::query_as::<_, TplFila>(sqlx::AssertSqlSafe(format!(
        "SELECT id, kind, name, out_file, LENGTH(text) AS bytes, (text <> original) AS cambiada FROM mt_templates WHERE blog_id = ? ORDER BY {ORDEN}"
    )))
    .bind(blog.id)
    .fetch_all(&st.db)
    .await?;
    let mut actual = None;
    let mut desconocidas: Vec<String> = Vec::new();
    if q.id > 0 {
        let t: Option<(i64, String, String, Option<String>, String)> =
            sqlx::query_as("SELECT id, kind, name, out_file, text FROM mt_templates WHERE id = ? AND blog_id = ?")
                .bind(q.id)
                .bind(blog.id)
                .fetch_optional(&st.db)
                .await?;
        if let Some(t) = t {
            // qué etiquetas de esta plantilla no entiende el intérprete
            desconocidas = {
                let data = crate::mt::load(&st.cfg, &st.db, &blog).await?;
                crate::mt::unknown_tags(&data, &t.4)
            };
            actual = Some(context! { id => t.0, kind => t.1, name => t.2, out_file => t.3, text => t.4 });
        }
    }
    page("plantillas.html", context! {
        blog => Serde(&blog), role => "owner", plantillas => Serde(&filas), actual => actual, desconocidas => desconocidas,
        ok => q.ok, blog_url => st.cfg.blog_url(&blog.name),
        ..base(&st, &s).await?
    })
}

#[derive(Deserialize)]
pub struct GuardarForm {
    csrf: String,
    #[serde(default)]
    texto: String,
    #[serde(default)]
    restaurar: Option<String>,
}

/// POST /b/{blog}/plantillas/{id}
pub async fn guardar(State(st): State<AppState>, Auth(s): Auth, Path((name, id)): Path<(String, i64)>, headers: HeaderMap, Form(f): Form<GuardarForm>) -> R {
    check_csrf(&st, &s, &headers, &f.csrf)?;
    let blog = owner(&st, &s, &name).await?;
    if f.texto.len() > 2_000_000 {
        return Err(AppError::BadRequest("La plantilla no puede pasar de 2 MB.".into()));
    }
    crate::versiones::al_dia(&st.db, blog.id).await;
    let q = if f.restaurar.is_some() {
        sqlx::query("UPDATE mt_templates SET text = original, updated_at = ? WHERE id = ? AND blog_id = ?").bind(db::now()).bind(id).bind(blog.id)
    } else {
        sqlx::query("UPDATE mt_templates SET text = ?, updated_at = ? WHERE id = ? AND blog_id = ?").bind(f.texto.replace("\r\n", "\n")).bind(db::now()).bind(id).bind(blog.id)
    };
    if q.execute(&st.db).await?.rows_affected() == 0 && f.restaurar.is_none() {
        // sin cambios o no existe: comprobar que existe
        let existe: Option<i64> = sqlx::query_scalar("SELECT id FROM mt_templates WHERE id = ? AND blog_id = ?").bind(id).bind(blog.id).fetch_optional(&st.db).await?;
        existe.ok_or(AppError::NotFound)?;
    }
    if blog.design == "mt" {
        generator::build_blog(&st.cfg, &st.db, blog.id).await?;
    }
    crate::versiones::despues(&st.db, blog.id, Some(s.user.id), "panel", None).await;
    let ok = if f.restaurar.is_some() { "plantilla-restaurada" } else { "plantilla-guardada" };
    crate::actividad::registrar(&st.db, ok, Some(s.user.id), Some(blog.id), "").await;
    Ok(Redirect::to(&format!("/b/{}/plantillas?id={id}&ok={ok}", blog.name)).into_response())
}

#[derive(Deserialize)]
pub struct DisenoForm {
    csrf: String,
    diseno: String,
    #[serde(default)]
    scroll_continuo: Option<String>,
}

/// POST /b/{blog}/diseno: 'mt' (plantilla propia) o 'zl' (temas de zonalibre)
pub async fn diseno(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>, headers: HeaderMap, Form(f): Form<DisenoForm>) -> R {
    check_csrf(&st, &s, &headers, &f.csrf)?;
    let blog = owner(&st, &s, &name).await?;
    let d = if f.diseno == "mt" { "mt" } else { "zl" };
    if d == "mt" {
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM mt_templates WHERE blog_id = ?").bind(blog.id).fetch_one(&st.db).await?;
        if n == 0 {
            return Err(AppError::BadRequest("Este blog no tiene plantillas propias.".into()));
        }
    }
    // el scroll continuo también vale con la plantilla propia (en las entradas)
    let mut ajustes = crate::themes::Settings::parse(&blog.settings);
    ajustes.scroll_continuo = f.scroll_continuo.is_some();
    crate::versiones::al_dia(&st.db, blog.id).await;
    sqlx::query("UPDATE blogs SET design = ?, settings = ? WHERE id = ?")
        .bind(d)
        .bind(serde_json::to_string(&ajustes)?)
        .bind(blog.id)
        .execute(&st.db)
        .await?;
    generator::build_blog(&st.cfg, &st.db, blog.id).await?;
    crate::versiones::despues(&st.db, blog.id, Some(s.user.id), "panel", None).await;
    crate::actividad::registrar(&st.db, "diseno_cambiado", Some(s.user.id), Some(blog.id), d).await;
    Ok(Redirect::to(&format!("/b/{}/aspecto?ok=diseno", blog.name)).into_response())
}

/// ¿Tiene el blog plantillas propias? (para mostrar las opciones en el panel)
pub async fn tiene_plantillas(st: &AppState, blog_id: i64) -> Result<bool, AppError> {
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM mt_templates WHERE blog_id = ?").bind(blog_id).fetch_one(&st.db).await?;
    Ok(n > 0)
}

#[allow(dead_code)]
fn _usa(_: CsrfOnly) {}
