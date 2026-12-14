//! «✏️ Editar · 🗑 Borrar» en las páginas de los blogs, para quien puede editar la entrada.
//!
//! Las páginas son estáticas e iguales para todos (caché, Cloudflare, purgas al publicar): llevan
//! al final un <script> (editar.js, servido por el panel como el del scroll continuo) que pregunta
//! al panel con la cookie de sesión del panel (`credentials: 'include'`):
//!
//! - `GET /api/puedo-editar?blog=<blog>&posts=<ids>`: qué entradas de esas puede editar quien
//!   mira (dueño o autor, los mismos permisos que el panel). Solo contesta con CORS al propio blog
//!   (`Origin` = su dirección); a cualquier otro origen, `{}` sin CORS y sin mirar la sesión, así
//!   que nunca se sabe desde fuera si hay sesión. Sin cookie, `{}` sin tocar la base de datos.
//! - `POST /api/borrar-entrada` (blog, id, token): borra como el panel (mismas comprobaciones y
//!   mismo código). El token sale de `puedo-editar`: deriva del CSRF de la sesión y vale solo para
//!   ese blog. Además, `Origin` tiene que ser el del blog.
//!
//! La cookie del panel es SameSite=Lax y sin Domain: `<blog>.zonalibre.org` → `panel.zonalibre.org`
//! es el mismo sitio, así que el navegador la manda. Estas peticiones van al panel, no al blog: no
//! pasan por el log de los blogs y no cuentan como visitas.

use super::{panel, AppState, MaybeAuth};
use crate::auth::{self, SESSION_COOKIE};
use crate::db;
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Form;
use axum_extra::extract::cookie::CookieJar;
use serde::Deserialize;
use serde_json::{json, Value};

/// editar.js y, en el mismo fichero, comentar.js (comentar dentro de la propia entrada, ver
/// web/comments.rs) calculadora.js y diapositivas.js (la calculadora de SHA-256 y el pase de diapositivas de
/// las entradas, ver render.rs):
/// así las páginas llevan un solo <script> del panel.
pub const JS: &str = concat!(
    include_str!("../../templates/blog/editar.js"),
    "\n",
    include_str!("../../templates/blog/comentar.js"),
    "\n",
    include_str!("../../templates/blog/calculadora.js"),
    "\n",
    include_str!("../../templates/blog/diapositivas.js")
);

/// Ruta del JS en el panel, con su versión (cambia con el contenido)
pub fn js_ruta() -> String {
    let v = auth::sha(JS);
    format!("/static/editar.js?v={}", &v[..10])
}

/// El <script> de editar.js al final del <body> de una página del blog (`post`: la entrada de la
/// página, si es la de una entrada)
pub fn con_script(html: &str, panel_url: &str, blog: &str, post: Option<i64>) -> String {
    if html.contains("/static/editar.js") {
        return html.to_string();
    }
    let Some(p) = html.to_ascii_lowercase().rfind("</body") else { return html.to_string() };
    let post = post.map(|id| format!(" data-post=\"{id}\"")).unwrap_or_default();
    let etiqueta = format!(
        "<script src=\"{}{}\" data-blog=\"{}\"{post} defer></script>",
        panel_url.trim_end_matches('/'),
        js_ruta(),
        crate::render::escape(blog)
    );
    format!("{}{}{}", &html[..p], etiqueta, &html[p..])
}

/// El Origin de la petición, si es la dirección de ese blog
pub(super) fn origen_del_blog(st: &AppState, headers: &HeaderMap, blog: &str) -> Option<String> {
    if blog.is_empty() || !blog.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') {
        return None;
    }
    let origen = headers.get(header::ORIGIN)?.to_str().ok()?;
    (origen.eq_ignore_ascii_case(&st.cfg.blog_url(blog))).then(|| origen.to_string())
}

/// Token de «Borrar» desde las páginas de un blog: solo vale para ese blog y esa sesión
fn token_borrar(csrf: &str, blog_id: i64) -> String {
    auth::sha(&format!("borrar-desde-el-blog:{csrf}:{blog_id}"))
}

pub(super) fn respuesta(code: StatusCode, origen: Option<&str>, cuerpo: Value) -> Response {
    let mut r = (code, axum::Json(cuerpo)).into_response();
    let h = r.headers_mut();
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    h.insert(header::VARY, HeaderValue::from_static("Origin, Cookie"));
    if let Some(o) = origen.and_then(|o| HeaderValue::from_str(o).ok()) {
        h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, o);
        h.insert(header::ACCESS_CONTROL_ALLOW_CREDENTIALS, HeaderValue::from_static("true"));
    }
    r
}

#[derive(Deserialize)]
pub struct PuedoQ {
    #[serde(default)]
    blog: String,
    #[serde(default)]
    posts: String,
}

/// GET /api/puedo-editar
pub async fn puedo_editar(State(st): State<AppState>, headers: HeaderMap, Query(q): Query<PuedoQ>) -> Response {
    let Some(origen) = origen_del_blog(&st, &headers, &q.blog) else { return respuesta(StatusCode::OK, None, json!({})) };
    let nada = || respuesta(StatusCode::OK, Some(&origen), json!({}));
    let Some(tok) = CookieJar::from_headers(&headers).get(SESSION_COOKIE).map(|c| c.value().to_string()) else { return nada() };
    match permisos(&st, &tok, &q).await {
        Ok(Some(v)) => respuesta(StatusCode::OK, Some(&origen), v),
        Ok(None) => nada(),
        Err(e) => {
            tracing::warn!("puedo-editar: {e:#}");
            nada()
        }
    }
}

async fn permisos(st: &AppState, tok: &str, q: &PuedoQ) -> anyhow::Result<Option<Value>> {
    let Some(s) = auth::load_session(&st.db, tok).await? else { return Ok(None) };
    let Some(blog) = db::blog_by_name(&st.db, &q.blog).await? else { return Ok(None) };
    let role = match db::role_in_blog(&st.db, s.user.id, blog.id).await? {
        Some(r) => r,
        None if s.user.is_admin => "owner".into(),
        None => return Ok(None),
    };
    let todos = role == "owner";
    let ids: Vec<i64> = q.posts.split(',').filter_map(|x| x.trim().parse().ok()).take(100).collect();
    let mut editables: Vec<i64> = Vec::new();
    if !ids.is_empty() {
        let marcas = vec!["?"; ids.len()].join(",");
        let sql = format!(
            "SELECT id FROM posts WHERE blog_id = ? AND id IN ({marcas}){}",
            if todos { "" } else { " AND author_id = ?" }
        );
        let mut consulta = sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(sql)).bind(blog.id);
        for id in &ids {
            consulta = consulta.bind(id);
        }
        if !todos {
            consulta = consulta.bind(s.user.id);
        }
        editables = consulta.fetch_all(&st.db).await?;
    }
    Ok(Some(json!({ "todos": todos, "ids": editables, "token": token_borrar(&s.csrf, blog.id) })))
}

#[derive(Deserialize)]
pub struct BorrarF {
    blog: String,
    id: i64,
    token: String,
}

/// POST /api/borrar-entrada
pub async fn borrar(State(st): State<AppState>, MaybeAuth(s): MaybeAuth, headers: HeaderMap, Form(f): Form<BorrarF>) -> Response {
    let Some(origen) = origen_del_blog(&st, &headers, &f.blog) else {
        return respuesta(StatusCode::FORBIDDEN, None, json!({ "error": "origen no permitido" }));
    };
    let error = |code: StatusCode, msg: &str| respuesta(code, Some(&origen), json!({ "error": msg }));
    let Some(s) = s else { return error(StatusCode::FORBIDDEN, "no has entrado en el panel") };
    let (blog, role) = match panel::access(&st, &s, &f.blog).await {
        Ok(x) => x,
        Err(_) => return error(StatusCode::FORBIDDEN, "no tienes permiso en este blog"),
    };
    if !auth::ct_eq(&f.token, &token_borrar(&s.csrf, blog.id)) {
        return error(StatusCode::FORBIDDEN, "recarga la página y vuelve a intentarlo");
    }
    let post = match panel::editable_post(&st, &s, &blog, &role, f.id).await {
        Ok(p) => p,
        Err(super::AppError::NotFound) => return error(StatusCode::NOT_FOUND, "esa entrada ya no existe"),
        Err(_) => return error(StatusCode::FORBIDDEN, "no tienes permiso para borrar esta entrada"),
    };
    if let Err(e) = panel::borrar_entrada(&st, s.user.id, &blog, &post).await {
        if let super::AppError::Internal(e) = e {
            tracing::error!("borrar desde el blog: {e:#}");
        }
        return error(StatusCode::INTERNAL_SERVER_ERROR, "algo ha fallado");
    }
    respuesta(StatusCode::OK, Some(&origen), json!({ "ok": true, "portada": format!("{}/", st.cfg.blog_url(&blog.name)) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_al_final_del_body() {
        let h = con_script("<html><body><p>x</p></BODY></html>", "https://panel.zonalibre.org/", "roge", Some(42));
        assert!(h.contains("<p>x</p><script src=\"https://panel.zonalibre.org/static/editar.js?v="));
        assert!(h.ends_with("data-blog=\"roge\" data-post=\"42\" defer></script></BODY></html>"));
        // una vez
        assert_eq!(con_script(&h, "https://panel.zonalibre.org", "roge", Some(42)), h);
        // portada: sin data-post; sin </body>, nada
        assert!(!con_script("<body></body>", "p", "roge", None).contains("data-post"));
        assert_eq!(con_script("<p>sin body</p>", "p", "roge", None), "<p>sin body</p>");
    }

    #[test]
    fn token_por_blog() {
        assert_ne!(token_borrar("c", 1), token_borrar("c", 2));
        assert_ne!(token_borrar("c", 1), token_borrar("d", 1));
    }
}
