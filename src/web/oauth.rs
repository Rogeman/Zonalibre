//! OAuth 2.1 para el servidor MCP: los agentes de IA (claude.ai, ChatGPT...) se conectan con
//! «Conectar» y la cuenta de zonalibre, sin copiar tokens. Lo que pide la especificación de MCP:
//! - metadatos del recurso protegido (RFC 9728) y del servidor de autorización (RFC 8414)
//! - registro dinámico de clientes (RFC 7591): clientes públicos, sin secreto
//! - código de autorización con PKCE S256 obligatorio, y tokens de renovación que rotan
//!
//! Cada conexión es una fila de api_tokens (un blog y unos permisos, como los tokens a mano),
//! con caducidad de una hora y token de renovación de 90 días. Se revoca en «Conecta tu IA».

use super::agentes::{permitido, PERMISOS};
use super::panel::{base, my_blogs};
use super::{check_csrf, page, AppError, AppState, MaybeAuth};
use crate::{auth, db};
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Form, Json};
use minijinja::{context, value::Serde};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::net::SocketAddr;
use std::time::Duration;

const ACCESO_SEGUNDOS: i64 = 3600;
const RENOVACION_DIAS: i64 = 90;
const CODIGO_MINUTOS: i64 = 10;

fn cors(mut r: Response) -> Response {
    let h = r.headers_mut();
    h.insert("access-control-allow-origin", HeaderValue::from_static("*"));
    h.insert("access-control-allow-methods", HeaderValue::from_static("GET, POST, OPTIONS"));
    h.insert("access-control-allow-headers", HeaderValue::from_static("Content-Type, Authorization, MCP-Protocol-Version"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

pub async fn preflight() -> Response {
    cors(StatusCode::NO_CONTENT.into_response())
}

fn emisor(st: &AppState) -> String {
    st.cfg.panel_url.trim_end_matches('/').to_string()
}

pub fn recurso(st: &AppState) -> String {
    format!("{}/mcp", emisor(st))
}

pub fn metadatos_url(st: &AppState) -> String {
    format!("{}/.well-known/oauth-protected-resource", emisor(st))
}

/// GET /.well-known/oauth-protected-resource[/mcp]
pub async fn recurso_protegido(State(st): State<AppState>) -> Response {
    cors(Json(json!({
        "resource": recurso(&st),
        "authorization_servers": [emisor(&st)],
        "bearer_methods_supported": ["header"],
        "scopes_supported": PERMISOS.iter().map(|p| p.0).collect::<Vec<_>>(),
        "resource_name": "zonalibre.org",
        "resource_documentation": format!("{}/", emisor(&st)),
    }))
    .into_response())
}

/// GET /.well-known/oauth-authorization-server (y openid-configuration, que algunos clientes miran)
pub async fn servidor(State(st): State<AppState>) -> Response {
    let e = emisor(&st);
    cors(Json(json!({
        "issuer": e,
        "authorization_endpoint": format!("{e}/oauth/autorizar"),
        "token_endpoint": format!("{e}/oauth/token"),
        "registration_endpoint": format!("{e}/oauth/registro"),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": ["none"],
        "scopes_supported": PERMISOS.iter().map(|p| p.0).collect::<Vec<_>>(),
        "service_documentation": format!("{e}/"),
    }))
    .into_response())
}

fn error_json(code: StatusCode, error: &str, desc: &str) -> Response {
    cors((code, Json(json!({ "error": error, "error_description": desc }))).into_response())
}

/// Destinos permitidos: https, o http solo en el propio ordenador (clientes de escritorio)
fn destino_valido(u: &str) -> bool {
    if u.len() > 500 || u.contains('#') || u.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    if let Some(r) = u.strip_prefix("https://") {
        let host = r.split(['/', '?']).next().unwrap_or("");
        return !host.is_empty() && !host.contains('@');
    }
    if let Some(r) = u.strip_prefix("http://") {
        let host = r.split(['/', '?']).next().unwrap_or("");
        let sin_puerto = if host.starts_with('[') { host.split(']').next().map(|h| format!("{h}]")).unwrap_or_default() } else { host.split(':').next().unwrap_or("").to_string() };
        return matches!(sin_puerto.as_str(), "localhost" | "127.0.0.1" | "[::1]");
    }
    false
}

/// Origen (esquema://host[:puerto]) de un destino, para la CSP de la pantalla de autorización
fn origen(u: &str) -> String {
    let (esq, resto) = u.split_once("://").unwrap_or(("https", u));
    format!("{esq}://{}", resto.split(['/', '?']).next().unwrap_or(""))
}

/// POST /oauth/registro (RFC 7591)
pub async fn registro(State(st): State<AppState>, ConnectInfo(addr): ConnectInfo<SocketAddr>, headers: HeaderMap, body: axum::body::Bytes) -> Response {
    let ip = super::client_ip(&st, &headers, addr);
    if !st.limiter.allow("oauth-registro", ip, 30, Duration::from_secs(3600)) {
        return error_json(StatusCode::TOO_MANY_REQUESTS, "slow_down", "Demasiados registros desde esta dirección.");
    }
    let Ok(v) = serde_json::from_slice::<Value>(&body) else {
        return error_json(StatusCode::BAD_REQUEST, "invalid_client_metadata", "JSON no válido");
    };
    let uris: Vec<String> = v.get("redirect_uris").and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
    if uris.is_empty() || uris.len() > 10 || !uris.iter().all(|u| destino_valido(u)) {
        return error_json(StatusCode::BAD_REQUEST, "invalid_redirect_uri", "redirect_uris: entre 1 y 10, https (o http a localhost).");
    }
    if let Some(m) = v.get("token_endpoint_auth_method").and_then(Value::as_str) {
        if m != "none" {
            return error_json(StatusCode::BAD_REQUEST, "invalid_client_metadata", "Solo clientes públicos: token_endpoint_auth_method = none (con PKCE).");
        }
    }
    let nombre: String = v.get("client_name").and_then(Value::as_str).unwrap_or("Agente de IA").trim().chars().filter(|c| !c.is_control()).take(100).collect();
    let nombre = if nombre.is_empty() { "Agente de IA".to_string() } else { nombre };
    let id = format!("zlc_{}", &auth::random_token()[..32]);
    let r = sqlx::query("INSERT INTO oauth_clients (id, name, redirect_uris) VALUES (?, ?, ?)")
        .bind(&id)
        .bind(&nombre)
        .bind(serde_json::to_string(&uris).unwrap_or_default())
        .execute(&st.db)
        .await;
    if let Err(e) = r {
        tracing::error!("oauth registro: {e}");
        return error_json(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "Error interno");
    }
    cors((StatusCode::CREATED, Json(json!({
        "client_id": id,
        "client_name": nombre,
        "redirect_uris": uris,
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
        "client_id_issued_at": chrono::Utc::now().timestamp(),
    })))
    .into_response())
}

async fn cliente(st: &AppState, id: &str) -> Result<Option<(String, Vec<String>)>, AppError> {
    let f: Option<(String, String)> = sqlx::query_as("SELECT name, redirect_uris FROM oauth_clients WHERE id = ?").bind(id).fetch_optional(&st.db).await?;
    Ok(f.map(|(n, u)| (n, serde_json::from_str(&u).unwrap_or_default())))
}

#[derive(Deserialize, Default, Clone)]
pub struct AutorizarQ {
    #[serde(default)]
    response_type: String,
    #[serde(default)]
    client_id: String,
    #[serde(default)]
    redirect_uri: String,
    #[serde(default)]
    code_challenge: String,
    #[serde(default)]
    code_challenge_method: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    scope: String,
    #[serde(default)]
    resource: String,
}

/// Valor del desplegable de blogs para una conexión que vale para todos (no es un nombre de blog válido)
pub const TODOS: &str = "*";

fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Vuelta al cliente: redirect_uri?code=...&state=... (o error=...)
fn volver(redirect_uri: &str, params: &[(&str, &str)]) -> Response {
    let sep = if redirect_uri.contains('?') { '&' } else { '?' };
    let q: Vec<String> = params.iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| format!("{k}={}", enc(v))).collect();
    Redirect::to(&format!("{redirect_uri}{sep}{}", q.join("&"))).into_response()
}

fn mensaje(titulo: &str, texto: &str) -> Result<Response, AppError> {
    let mut r = page("message.html", context! { title => titulo, message => texto })?;
    *r.status_mut() = StatusCode::BAD_REQUEST;
    Ok(r)
}

/// Comprueba la petición de autorización. Err(respuesta) si no se puede seguir.
async fn validar(st: &AppState, q: &AutorizarQ) -> Result<Result<String, Response>, AppError> {
    let Some((nombre, uris)) = cliente(st, &q.client_id).await? else {
        return Ok(Err(mensaje("Conexión no válida", "La aplicación que te ha traído aquí no está registrada. Vuelve a intentarlo desde ella.")?));
    };
    if !uris.iter().any(|u| *u == q.redirect_uri) {
        return Ok(Err(mensaje("Conexión no válida", "La dirección de vuelta no coincide con la registrada por la aplicación.")?));
    }
    // a partir de aquí los errores vuelven a la aplicación
    if q.response_type != "code" {
        return Ok(Err(volver(&q.redirect_uri, &[("error", "unsupported_response_type"), ("state", &q.state)])));
    }
    if q.code_challenge_method != "S256" || q.code_challenge.len() < 43 || q.code_challenge.len() > 128 {
        return Ok(Err(volver(&q.redirect_uri, &[("error", "invalid_request"), ("error_description", "PKCE S256 obligatorio"), ("state", &q.state)])));
    }
    if !q.resource.is_empty() && q.resource.trim_end_matches('/') != recurso(st) {
        return Ok(Err(volver(&q.redirect_uri, &[("error", "invalid_target"), ("state", &q.state)])));
    }
    Ok(Ok(nombre))
}

/// GET /oauth/autorizar: pantalla «X quiere trabajar con tu blog»
pub async fn autorizar(State(st): State<AppState>, MaybeAuth(s): MaybeAuth, uri: axum::http::Uri, Query(q): Query<AutorizarQ>) -> Result<Response, AppError> {
    let nombre = match validar(&st, &q).await? {
        Ok(n) => n,
        Err(r) => return Ok(r),
    };
    let Some(s) = s else {
        let aqui = uri.path_and_query().map(|p| p.as_str()).unwrap_or("/oauth/autorizar");
        return Ok(Redirect::to(&format!("/entrar?siguiente={}", enc(aqui))).into_response());
    };
    let blogs = my_blogs(&st, s.user.id).await?;
    let pedidos: Vec<&str> = q.scope.split_whitespace().collect();
    let permisos: Vec<_> = PERMISOS
        .iter()
        .map(|p| context! { id => p.0, texto => p.1, marcado => pedidos.is_empty() || pedidos.contains(&p.0), solo_duenos => p.0 != "entradas" })
        .collect();
    let mut r = page("oauth.html", context! {
        cliente => nombre, destino => origen(&q.redirect_uri), q => context! {
            client_id => &q.client_id, redirect_uri => &q.redirect_uri, code_challenge => &q.code_challenge,
            state => &q.state, scope => &q.scope, resource => &q.resource,
        },
        mis_blogs => Serde(blogs), permisos => permisos,
        ..base(&st, &s).await?
    })?;
    // tras aceptar, el formulario redirige a la aplicación: la CSP tiene que permitirlo
    let csp = format!("default-src 'self'; style-src 'self' 'unsafe-inline'; frame-ancestors 'none'; form-action 'self' {}", origen(&q.redirect_uri));
    if let Ok(v) = csp.parse() {
        r.headers_mut().insert("content-security-policy", v);
    }
    Ok(r)
}

#[derive(Deserialize)]
pub struct AutorizarForm {
    csrf: String,
    #[serde(default)]
    accion: String,
    #[serde(default)]
    blog: String,
    #[serde(default)]
    p_entradas: Option<String>,
    #[serde(default)]
    p_comentarios: Option<String>,
    #[serde(default)]
    p_aspecto: Option<String>,
    #[serde(default)]
    client_id: String,
    #[serde(default)]
    redirect_uri: String,
    #[serde(default)]
    code_challenge: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    scope: String,
    #[serde(default)]
    resource: String,
}

/// POST /oauth/autorizar: aceptar o cancelar
pub async fn decidir(State(st): State<AppState>, MaybeAuth(s): MaybeAuth, headers: HeaderMap, Form(f): Form<AutorizarForm>) -> Result<Response, AppError> {
    let Some(s) = s else { return Ok(Redirect::to("/entrar").into_response()) };
    check_csrf(&st, &s, &headers, &f.csrf)?;
    let q = AutorizarQ {
        response_type: "code".into(),
        client_id: f.client_id.clone(),
        redirect_uri: f.redirect_uri.clone(),
        code_challenge: f.code_challenge.clone(),
        code_challenge_method: "S256".into(),
        state: f.state.clone(),
        scope: f.scope.clone(),
        resource: f.resource.clone(),
    };
    let nombre = match validar(&st, &q).await? {
        Ok(n) => n,
        Err(r) => return Ok(r),
    };
    if f.accion != "autorizar" {
        return Ok(volver(&f.redirect_uri, &[("error", "access_denied"), ("state", &f.state)]));
    }
    // TODOS: la conexión vale para todos los blogs de los que es miembro (blog_id NULL), con su
    // rol en cada uno; los permisos se guardan tal cual y el MCP los recorta blog a blog
    let (blog, role) = if f.blog == TODOS {
        let blogs = super::panel::my_blogs(&st, s.user.id).await?;
        if blogs.is_empty() {
            return Err(AppError::BadRequest("Todavía no tienes ningún blog.".into()));
        }
        let role = if blogs.iter().any(|b| b.role == "owner") { "owner" } else { "author" };
        (None, role.to_string())
    } else {
        let Some(blog) = db::blog_by_name(&st.db, &f.blog).await? else { return Err(AppError::BadRequest("Elige uno de tus blogs.".into())) };
        let role = match db::role_in_blog(&st.db, s.user.id, blog.id).await? {
            Some(r) => r,
            None if s.user.is_admin => "owner".into(),
            None => return Err(AppError::Forbidden),
        };
        (Some(blog), role)
    };
    let marcados = [("entradas", f.p_entradas.is_some()), ("comentarios", f.p_comentarios.is_some()), ("aspecto", f.p_aspecto.is_some())];
    let scopes: Vec<&str> = marcados.iter().filter(|(p, m)| *m && permitido(&role, p)).map(|(p, _)| *p).collect();
    if scopes.is_empty() {
        return Err(AppError::BadRequest("Marca al menos un permiso que tengas en ese blog.".into()));
    }
    let blog_id = blog.as_ref().map(|b| b.id);
    let codigo = auth::random_token();
    sqlx::query("INSERT INTO oauth_codes (code_hash, client_id, user_id, blog_id, scopes, redirect_uri, challenge, expires_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)")
        .bind(auth::sha(&codigo))
        .bind(&f.client_id)
        .bind(s.user.id)
        .bind(blog_id)
        .bind(scopes.join(","))
        .bind(&f.redirect_uri)
        .bind(&f.code_challenge)
        .bind(db::now() + chrono::Duration::minutes(CODIGO_MINUTOS))
        .execute(&st.db)
        .await?;
    sqlx::query("DELETE FROM oauth_codes WHERE expires_at < ?").bind(db::now()).execute(&st.db).await?;
    let donde = if blog.is_none() { ", todos tus blogs" } else { "" };
    crate::actividad::registrar(&st.db, "agente_conectado", Some(s.user.id), blog_id, &format!("{nombre} ({}{donde})", scopes.join(", "))).await;
    Ok(volver(&f.redirect_uri, &[("code", &codigo), ("state", &f.state)]))
}

fn b64url(b: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut o = String::new();
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..=c.len() {
            o.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    o
}

pub fn pkce_s256(verifier: &str) -> String {
    b64url(&Sha256::digest(verifier.as_bytes()))
}

#[derive(Deserialize)]
pub struct TokenForm {
    #[serde(default)]
    grant_type: String,
    #[serde(default)]
    code: String,
    #[serde(default)]
    redirect_uri: String,
    #[serde(default)]
    client_id: String,
    #[serde(default)]
    code_verifier: String,
    #[serde(default)]
    refresh_token: String,
}

fn tokens_nuevos() -> (String, String) {
    (format!("zl_{}", &auth::random_token()[..40]), format!("zlr_{}", auth::random_token()))
}

fn respuesta_tokens(acceso: &str, renovacion: &str, scopes: &str) -> Response {
    cors(Json(json!({
        "access_token": acceso, "token_type": "Bearer", "expires_in": ACCESO_SEGUNDOS,
        "refresh_token": renovacion, "scope": scopes.replace(',', " "),
    }))
    .into_response())
}

/// POST /oauth/token
pub async fn token(State(st): State<AppState>, ConnectInfo(addr): ConnectInfo<SocketAddr>, headers: HeaderMap, Form(f): Form<TokenForm>) -> Response {
    let ip = super::client_ip(&st, &headers, addr);
    if !st.limiter.allow("oauth-token", ip, 60, Duration::from_secs(600)) {
        return error_json(StatusCode::TOO_MANY_REQUESTS, "slow_down", "Demasiadas peticiones.");
    }
    match token_r(&st, f).await {
        Ok(r) => r,
        Err(e) => {
            tracing::error!("oauth token: {e:#}");
            error_json(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "Error interno")
        }
    }
}

async fn token_r(st: &AppState, f: TokenForm) -> anyhow::Result<Response> {
    let ahora = db::now();
    match f.grant_type.as_str() {
        "authorization_code" => {
            let fila: Option<(String, i64, Option<i64>, String, String, String, chrono::NaiveDateTime)> = sqlx::query_as(
                "SELECT client_id, user_id, blog_id, scopes, redirect_uri, challenge, expires_at FROM oauth_codes WHERE code_hash = ?",
            )
            .bind(auth::sha(&f.code))
            .fetch_optional(&st.db)
            .await?;
            let Some((client_id, user_id, blog_id, scopes, redirect_uri, challenge, caduca)) = fila else {
                return Ok(error_json(StatusCode::BAD_REQUEST, "invalid_grant", "Código no válido o ya usado."));
            };
            // un solo uso, pase lo que pase
            sqlx::query("DELETE FROM oauth_codes WHERE code_hash = ?").bind(auth::sha(&f.code)).execute(&st.db).await?;
            if caduca < ahora || client_id != f.client_id || redirect_uri != f.redirect_uri {
                return Ok(error_json(StatusCode::BAD_REQUEST, "invalid_grant", "Código caducado o de otra aplicación."));
            }
            if f.code_verifier.len() < 43 || f.code_verifier.len() > 128 || !auth::ct_eq(&pkce_s256(&f.code_verifier), &challenge) {
                return Ok(error_json(StatusCode::BAD_REQUEST, "invalid_grant", "code_verifier no coincide (PKCE)."));
            }
            let nombre = cliente_nombre(st, &client_id).await?;
            let (acceso, renovacion) = tokens_nuevos();
            sqlx::query(
                "INSERT INTO api_tokens (user_id, blog_id, name, token_hash, prefix, scopes, client_id, expires_at, refresh_hash, refresh_expires_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(user_id)
            .bind(blog_id)
            .bind(format!("{nombre} (conectado)"))
            .bind(auth::sha(&acceso))
            .bind(&acceso[..9])
            .bind(&scopes)
            .bind(&client_id)
            .bind(ahora + chrono::Duration::seconds(ACCESO_SEGUNDOS))
            .bind(auth::sha(&renovacion))
            .bind(ahora + chrono::Duration::days(RENOVACION_DIAS))
            .execute(&st.db)
            .await?;
            Ok(respuesta_tokens(&acceso, &renovacion, &scopes))
        }
        "refresh_token" => {
            let fila: Option<(i64, String, Option<String>, Option<chrono::NaiveDateTime>)> = sqlx::query_as(
                "SELECT id, scopes, client_id, refresh_expires_at FROM api_tokens WHERE refresh_hash = ? AND revoked_at IS NULL",
            )
            .bind(auth::sha(&f.refresh_token))
            .fetch_optional(&st.db)
            .await?;
            let Some((id, scopes, client_id, caduca)) = fila else {
                return Ok(error_json(StatusCode::BAD_REQUEST, "invalid_grant", "Token de renovación no válido o revocado."));
            };
            if client_id.as_deref() != Some(f.client_id.as_str()) || caduca.is_none_or(|c| c < ahora) {
                return Ok(error_json(StatusCode::BAD_REQUEST, "invalid_grant", "Token de renovación caducado o de otra aplicación."));
            }
            // rotación: el token de renovación anterior deja de valer
            let (acceso, renovacion) = tokens_nuevos();
            sqlx::query("UPDATE api_tokens SET token_hash = ?, prefix = ?, expires_at = ?, refresh_hash = ?, refresh_expires_at = ? WHERE id = ?")
                .bind(auth::sha(&acceso))
                .bind(&acceso[..9])
                .bind(ahora + chrono::Duration::seconds(ACCESO_SEGUNDOS))
                .bind(auth::sha(&renovacion))
                .bind(ahora + chrono::Duration::days(RENOVACION_DIAS))
                .bind(id)
                .execute(&st.db)
                .await?;
            Ok(respuesta_tokens(&acceso, &renovacion, &scopes))
        }
        "" => Ok(error_json(StatusCode::BAD_REQUEST, "invalid_request", "Falta grant_type.")),
        _ => Ok(error_json(StatusCode::BAD_REQUEST, "unsupported_grant_type", "Solo authorization_code y refresh_token.")),
    }
}

async fn cliente_nombre(st: &AppState, id: &str) -> anyhow::Result<String> {
    Ok(sqlx::query_scalar::<_, String>("SELECT name FROM oauth_clients WHERE id = ?").bind(id).fetch_optional(&st.db).await?.unwrap_or_else(|| "Agente de IA".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_rfc7636() {
        // ejemplo del apéndice B de la RFC 7636
        assert_eq!(pkce_s256("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    }

    #[test]
    fn destinos() {
        assert!(destino_valido("https://claude.ai/api/mcp/auth_callback"));
        assert!(destino_valido("https://chatgpt.com/connector_platform_oauth_redirect"));
        assert!(destino_valido("http://localhost:6274/oauth/callback"));
        assert!(destino_valido("http://127.0.0.1:33418/callback"));
        assert!(!destino_valido("http://evil.com/cb"));
        assert!(!destino_valido("http://localhost.evil.com/cb"));
        assert!(!destino_valido("javascript:alert(1)"));
        assert!(!destino_valido("https://claude.ai/cb#x"));
        assert!(!destino_valido("https://user@evil.com/cb"));
        assert_eq!(origen("https://claude.ai/api/mcp/auth_callback"), "https://claude.ai");
        assert_eq!(origen("http://localhost:6274/cb?x=1"), "http://localhost:6274");
    }
}
