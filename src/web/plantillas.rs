//! Plantillas propias (importadas de Movable Type o hechas aquí): crear, editar, borrar, volver a la
//! original, ver antes de publicar, elegir el modo de diseño y, quien administra, permitir JavaScript.

use super::panel::{base, CsrfOnly};
use super::{check_csrf, page, AppError, AppState, Auth};
use crate::auth::Session;
use crate::db::{self, Blog};
use crate::{generator, nuevas};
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

impl From<nuevas::Error> for AppError {
    fn from(e: nuevas::Error) -> Self {
        match e {
            nuevas::Error::No(m) => AppError::BadRequest(m),
            nuevas::Error::Interno(e) => AppError::Internal(e),
        }
    }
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
        js_propio => nuevas::js_propio(&st.db, blog.id).await?,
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
    nuevas::permitido(&st.db, &blog).await?;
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
        nuevas::activable(&st.db, &blog).await?;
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

#[derive(Deserialize)]
pub struct NuevaForm {
    csrf: String,
    accion: String,
    #[serde(default)]
    id: i64,
    #[serde(default)]
    tipo: String,
    #[serde(default)]
    nombre: String,
    #[serde(default)]
    fichero: String,
    #[serde(default)]
    permitir: Option<String>,
}

/// POST /b/{blog}/plantillas: empezar (desde el tema), crear, borrar, vista (con dirección propia) o
/// js (permitir JavaScript propio: solo quien administra zonalibre)
pub async fn accion(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>, headers: HeaderMap, Form(f): Form<NuevaForm>) -> R {
    check_csrf(&st, &s, &headers, &f.csrf)?;
    let blog = owner(&st, &s, &name).await?;
    let mut ver = 0;
    let (ok, detalle) = match f.accion.as_str() {
        "vista" => {
            let v = nuevas::vista(&st.cfg, &st.db, &blog, &[]).await?;
            return Ok(Redirect::to(&v.url).into_response());
        }
        "js" => {
            if !s.user.is_admin {
                return Err(AppError::Forbidden);
            }
            let si = f.permitir.is_some();
            sqlx::query("UPDATE blogs SET js_propio = ? WHERE id = ?").bind(si).bind(blog.id).execute(&st.db).await?;
            generator::build_blog(&st.cfg, &st.db, blog.id).await?;
            crate::actividad::registrar(&st.db, "js_propio", Some(s.user.id), Some(blog.id), if si { "permitido" } else { "quitado" }).await;
            return Ok(Redirect::to(&format!("/b/{}/plantillas?ok=js", blog.name)).into_response());
        }
        "empezar" => {
            crate::versiones::al_dia(&st.db, blog.id).await;
            nuevas::empezar(&st.cfg, &st.db, &blog).await?;
            ("plantilla-empezada", "empezada desde el tema".to_string())
        }
        "crear" => {
            crate::versiones::al_dia(&st.db, blog.id).await;
            ver = nuevas::crear(&st.db, &blog, &f.tipo, &f.nombre, Some(&f.fichero), "").await?;
            ("plantilla-creada", format!("creada «{}»", f.nombre.trim()))
        }
        "borrar" => {
            crate::versiones::al_dia(&st.db, blog.id).await;
            ("plantilla-borrada", format!("borrada «{}»", nuevas::borrar(&st.db, &blog, f.id).await?))
        }
        _ => return Err(AppError::BadRequest("Acción desconocida.".into())),
    };
    if blog.design == "mt" {
        generator::build_blog(&st.cfg, &st.db, blog.id).await?;
    }
    crate::versiones::despues(&st.db, blog.id, Some(s.user.id), "panel", None).await;
    crate::actividad::registrar(&st.db, "plantilla-guardada", Some(s.user.id), Some(blog.id), &detalle).await;
    let id = if ver > 0 { format!("id={ver}&") } else { String::new() };
    Ok(Redirect::to(&format!("/b/{}/plantillas?{id}ok={ok}", blog.name)).into_response())
}

/// ¿Tiene el blog plantillas propias? (para mostrar las opciones en el panel)
pub async fn tiene_plantillas(st: &AppState, blog_id: i64) -> Result<bool, AppError> {
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM mt_templates WHERE blog_id = ?").bind(blog_id).fetch_one(&st.db).await?;
    Ok(n > 0)
}

#[allow(dead_code)]
fn _usa(_: CsrfOnly) {}
