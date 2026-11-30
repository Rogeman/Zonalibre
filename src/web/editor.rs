//! Vista previa de lo que aún no se ha guardado: el editor visual de Aspecto (en vivo, mientras se
//! cambian colores, letra, disposición...) y el editor de plantillas de Movable Type.
//!
//! El panel genera la página en memoria, la deja un rato en la caché con un nombre al azar y la sirve
//! en /b/{blog}/borrador/{nombre}/vista/ con las mismas protecciones que las vistas del historial.

use super::historial::{cache_guardar, cache_leer, servir_vista};
use super::panel::{ajustes_del_form, owner_access, AppearanceForm};
use super::{check_csrf, AppError, AppState, Auth};
use crate::generator;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Form, Json};
use serde::Deserialize;
use std::sync::Arc;

type R = Result<Response, AppError>;

fn nuevo_nombre() -> String {
    crate::auth::random_token()[..24].to_string()
}

fn url_borrador(st: &AppState, blog: &str, nombre: &str) -> (String, String) {
    let ruta = format!("/b/{blog}/borrador/{nombre}/vista");
    (format!("{}{ruta}", st.cfg.panel_url), format!("{ruta}/"))
}

/// POST /b/{blog}/aspecto/vista: los ajustes del formulario, sin guardar → {"url": "..."}
pub async fn aspecto(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>, headers: HeaderMap, Form(f): Form<AppearanceForm>) -> R {
    check_csrf(&st, &s, &headers, &f.csrf)?;
    let blog = owner_access(&st, &s, &name).await?;
    let (tema, settings) = ajustes_del_form(&st, &blog, &f).await?;
    let mut b = blog.clone();
    // el editor enseña siempre el tema de zonalibre (en blogs con plantilla propia: «así se vería»)
    b.design = "zl".into();
    b.theme = tema.into();
    b.settings = serde_json::to_string(&settings)?;
    let nombre = nuevo_nombre();
    let (absoluta, relativa) = url_borrador(&st, &blog.name, &nombre);
    let pagina = if f.pagina == "entrada" { "entrada" } else { "portada" };
    let files = generator::vista_previa(&st.cfg, &st.db, &b, None, &absoluta, pagina, f.ver_oscuro.is_some()).await?;
    cache_guardar(format!("b:{}:{nombre}", blog.id), Arc::new(files));
    Ok(Json(serde_json::json!({ "url": relativa })).into_response())
}

#[derive(Deserialize)]
pub struct PlantillaForm {
    csrf: String,
    #[serde(default)]
    texto: String,
}

/// POST /b/{blog}/plantillas/{id}/vista: el blog con esta plantilla cambiada, sin guardarla
pub async fn plantilla(State(st): State<AppState>, Auth(s): Auth, Path((name, id)): Path<(String, i64)>, headers: HeaderMap, Form(f): Form<PlantillaForm>) -> R {
    check_csrf(&st, &s, &headers, &f.csrf)?;
    let blog = owner_access(&st, &s, &name).await?;
    if f.texto.len() > 2_000_000 {
        return Err(AppError::BadRequest("La plantilla no puede pasar de 2 MB.".into()));
    }
    let filas: Vec<(i64, String, String, Option<String>, String)> =
        sqlx::query_as("SELECT id, kind, name, out_file, text FROM mt_templates WHERE blog_id = ? ORDER BY id").bind(blog.id).fetch_all(&st.db).await?;
    if !filas.iter().any(|t| t.0 == id) {
        return Err(AppError::NotFound);
    }
    let texto = f.texto.replace("\r\n", "\n");
    let plantillas = filas
        .into_iter()
        .map(|(tid, kind, name, outfile, text)| crate::mt::Tpl { kind, name, outfile, text: if tid == id { texto.clone() } else { text } })
        .collect();
    let mut b = blog.clone();
    b.design = "mt".into();
    let nombre = nuevo_nombre();
    let (absoluta, relativa) = url_borrador(&st, &blog.name, &nombre);
    let files = generator::vista_previa(&st.cfg, &st.db, &b, Some(plantillas), &absoluta, "portada", false).await?;
    cache_guardar(format!("b:{}:{nombre}", blog.id), Arc::new(files));
    Ok(Redirect::to(&relativa).into_response())
}

/// GET /b/{blog}/borrador/{nombre}/vista[/{*ruta}]
pub async fn vista(State(st): State<AppState>, Auth(s): Auth, Path((name, nombre)): Path<(String, String)>) -> R {
    vista_ruta(State(st), Auth(s), Path((name, nombre, String::new()))).await
}

pub async fn vista_ruta(State(st): State<AppState>, Auth(s): Auth, Path((name, nombre, ruta)): Path<(String, String, String)>) -> R {
    let blog = owner_access(&st, &s, &name).await?;
    let Some(files) = cache_leer(&format!("b:{}:{nombre}", blog.id)) else {
        return Ok((axum::http::StatusCode::NOT_FOUND, axum::response::Html("<p style=\"font-family:system-ui;padding:20px\">Esta vista previa ya caducó. Vuelve a pedirla desde el panel.</p>")).into_response());
    };
    Ok(servir_vista(&st, &blog, &files, &ruta))
}
