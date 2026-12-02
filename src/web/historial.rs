//! Historial del aspecto en el panel: lista de versiones, vista previa de cada una y volver a ella.

use super::panel::{base, owner_access, rebuild};
use super::{check_csrf, page, AppError, AppState, Auth};
use crate::db::Blog;
use crate::{generator, versiones};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use minijinja::context;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

type R = Result<Response, AppError>;

#[derive(Deserialize, Default)]
pub struct HistQ {
    #[serde(default)]
    ver: i64,
    #[serde(default)]
    ok: String,
}

/// GET /b/{blog}/historial[?ver=N]
pub async fn lista(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>, Query(q): Query<HistQ>) -> R {
    let blog = owner_access(&st, &s, &name).await?;
    // el aspecto de ahora tiene que estar en el historial (y ser la versión más nueva, la «actual»)
    versiones::al_dia(&st.db, blog.id).await;
    let vs = versiones::lista(&st.db, blog.id, versiones::MAXIMO + 1).await?;
    let actual = vs.first().map(|v| v.id).unwrap_or(0);
    let ver = if vs.iter().any(|v| v.id == q.ver) { q.ver } else { actual };
    let filas: Vec<_> = vs
        .iter()
        .map(|v| {
            let quien = match (&v.autor, v.via.as_str()) {
                (Some(a), "") => a.clone(),
                (Some(a), via) => format!("{a} · {via}"),
                (None, via) => via.to_string(),
            };
            context! {
                id => v.id, fecha => versiones::fecha(&v.created_at), resumen => &v.resumen, quien => quien,
                diseno => if v.design == "mt" { "Plantilla propia".to_string() } else { format!("Tema {}", crate::themes::theme(&v.theme).name) },
            }
        })
        .collect();
    page("historial.html", context! {
        blog => minijinja::value::Serde(&blog), role => "owner", versiones => filas, actual => actual, ver => ver, ok => q.ok,
        blog_url => st.cfg.blog_url(&blog.name),
        ..base(&st, &s).await?
    })
}

/// Vistas previas recientes (versiones del historial y borradores del editor): la página y su hoja de
/// estilo se piden por separado y no hace falta generar todo dos veces.
pub(super) type Ficheros = Arc<Vec<(String, String)>>;
fn cache() -> &'static Mutex<HashMap<String, (Instant, Ficheros)>> {
    static C: OnceLock<Mutex<HashMap<String, (Instant, Ficheros)>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

pub(super) fn cache_leer(clave: &str) -> Option<Ficheros> {
    let mut c = cache().lock().unwrap();
    c.retain(|_, (t, _)| t.elapsed() < Duration::from_secs(20 * 60));
    c.get(clave).map(|(_, f)| f.clone())
}

pub(super) fn cache_guardar(clave: String, f: Ficheros) {
    let mut c = cache().lock().unwrap();
    // como mucho 60: fuera las más viejas
    while c.len() >= 60 {
        let Some(k) = c.iter().min_by_key(|(_, (t, _))| *t).map(|(k, _)| k.clone()) else { break };
        c.remove(&k);
    }
    c.insert(clave, (Instant::now(), f));
}

pub(super) async fn ficheros_version(st: &AppState, blog: &Blog, id: i64, url_vista: &str) -> Result<Ficheros, AppError> {
    let clave = format!("v:{}:{id}:{url_vista}", blog.id);
    if let Some(f) = cache_leer(&clave) {
        return Ok(f);
    }
    let foto = versiones::foto_version(&st.db, blog.id, id).await?.ok_or(AppError::NotFound)?;
    let mut b = blog.clone();
    b.design = foto.design.clone();
    b.theme = foto.theme.clone();
    b.settings = foto.settings.clone();
    let plantillas = if b.design == "mt" {
        // tipo y fichero de salida, de las plantillas de hoy; el texto, el de la versión
        let hoy: Vec<(i64, String, String, Option<String>)> =
            sqlx::query_as("SELECT id, kind, name, out_file FROM mt_templates WHERE blog_id = ? ORDER BY id").bind(blog.id).fetch_all(&st.db).await?;
        Some(
            hoy.into_iter()
                .filter_map(|(tid, kind, name, outfile)| foto.plantillas.iter().find(|p| p.0 == tid).map(|p| crate::mt::Tpl { kind, name, outfile, text: p.2.clone() }))
                .collect(),
        )
    } else {
        None
    };
    let f = Arc::new(generator::vista_previa(&st.cfg, &st.db, &b, plantillas, url_vista, "portada", false).await?);
    cache_guardar(clave, f.clone());
    Ok(f)
}

/// Respuesta de una vista previa: sin scripts, sin formularios, solo dentro del panel.
pub(super) fn servir_vista(st: &AppState, blog: &Blog, files: &[(String, String)], ruta: &str) -> Response {
    let ruta = format!("/{}", ruta.trim_start_matches('/'));
    let encontrado = if ruta == "/" {
        files.iter().find(|(p, _)| p == "/" || p.trim_start_matches('/').to_ascii_lowercase().starts_with("index.")).or(files.first())
    } else {
        let r = ruta.to_ascii_lowercase();
        files.iter().find(|(p, _)| p.to_ascii_lowercase() == r || p.to_ascii_lowercase() == format!("{}index.html", r))
    };
    let Some((p, c)) = encontrado else {
        // lo que no es del aspecto (entradas, imágenes...) se ve en el blog de verdad
        return Redirect::to(&format!("{}{ruta}", st.cfg.blog_url(&blog.name))).into_response();
    };
    let ct = match p.rsplit('.').next().map(|e| e.to_ascii_lowercase()).as_deref() {
        Some("css") => "text/css; charset=utf-8",
        Some("xml") | Some("rdf") | Some("rss") | Some("atom") => "text/plain; charset=utf-8",
        Some("js") | Some("txt") | Some("json") => "text/plain; charset=utf-8",
        _ => "text/html; charset=utf-8",
    };
    let real = st.cfg.blog_url(&blog.name);
    let csp = format!(
        "default-src 'none'; style-src 'self' 'unsafe-inline' https: http:; img-src * data:; font-src * data:; media-src *; \
         frame-ancestors 'self'; form-action 'none'; base-uri 'self' {real}/; sandbox allow-same-origin allow-popups allow-popups-to-escape-sandbox"
    );
    let mut res = c.clone().into_response();
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(ct));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    h.insert("x-frame-options", HeaderValue::from_static("SAMEORIGIN"));
    if let Ok(v) = HeaderValue::from_str(&csp) {
        h.insert("content-security-policy", v);
    }
    res
}

/// GET /b/{blog}/historial/{id}/vista[/{*ruta}]
pub async fn vista(State(st): State<AppState>, Auth(s): Auth, Path((name, id)): Path<(String, i64)>) -> R {
    vista_ruta(State(st), Auth(s), Path((name, id, String::new()))).await
}

pub async fn vista_ruta(State(st): State<AppState>, Auth(s): Auth, Path((name, id, ruta)): Path<(String, i64, String)>) -> R {
    let blog = owner_access(&st, &s, &name).await?;
    let url_vista = format!("{}/b/{}/historial/{id}/vista", st.cfg.panel_url, blog.name);
    let files = ficheros_version(&st, &blog, id, &url_vista).await?;
    Ok(servir_vista(&st, &blog, &files, &ruta))
}

#[derive(Deserialize)]
pub struct VolverForm {
    csrf: String,
}

/// POST /b/{blog}/historial/{id}/volver
pub async fn volver(State(st): State<AppState>, Auth(s): Auth, Path((name, id)): Path<(String, i64)>, headers: HeaderMap, Form(f): Form<VolverForm>) -> R {
    check_csrf(&st, &s, &headers, &f.csrf)?;
    let blog = owner_access(&st, &s, &name).await?;
    // si el aspecto de ahora no estaba en el historial, que se guarde antes de cambiarlo
    versiones::al_dia(&st.db, blog.id).await;
    let fecha = versiones::volver(&st.db, blog.id, id).await?.ok_or(AppError::NotFound)?;
    rebuild(&st, blog.id).await?;
    let resumen = format!("Vuelta a la versión {id} ({})", versiones::fecha(&fecha));
    let nueva = versiones::despues(&st.db, blog.id, Some(s.user.id), "panel", Some(resumen.clone())).await;
    crate::actividad::registrar(&st.db, "aspecto_vuelta", Some(s.user.id), Some(blog.id), &resumen).await;
    let ok = if nueva.is_some() { "vuelta" } else { "igual" };
    Ok(Redirect::to(&format!("/b/{}/historial?ok={ok}", blog.name)).into_response())
}
