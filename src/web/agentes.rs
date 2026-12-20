//! «Conecta tu IA»: /ia (sin blog) y /b/{blog}/agentes, con los pasos para conectar Claude o ChatGPT
//! por OAuth, los agentes conectados y, plegados, los tokens para agentes que se configuran a mano
//! (servidor MCP en /mcp).

use super::panel::{access, base};
use super::{check_csrf, page, AppError, AppState, Auth};
use crate::auth;
use crate::db;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use minijinja::{context, value::Serde};
use serde::{Deserialize, Serialize};

type R = Result<Response, AppError>;

/// Permisos que puede tener un token. "entradas" vale para dueños y autores; el resto, solo dueños.
pub const PERMISOS: [(&str, &str); 3] = [
    ("entradas", "Escribir y editar entradas, subir imágenes"),
    ("comentarios", "Ver, moderar y responder comentarios"),
    ("aspecto", "Cambiar el aspecto y las plantillas"),
];

pub fn permitido(role: &str, permiso: &str) -> bool {
    permiso == "entradas" || role == "owner"
}

#[derive(Serialize, sqlx::FromRow)]
struct TokenFila {
    id: i64,
    name: String,
    prefix: String,
    scopes: String,
    created_at: chrono::NaiveDateTime,
    last_used_at: Option<chrono::NaiveDateTime>,
}

#[derive(Serialize, sqlx::FromRow)]
struct Accion {
    created_at: chrono::NaiveDateTime,
    kind: String,
    detail: String,
}

async fn pagina(st: &AppState, s: &crate::auth::Session, name: &str, nuevo: Option<String>, error: Option<&str>, ok: &str) -> R {
    let (blog, role) = access(st, s, name).await?;
    let tokens = sqlx::query_as::<_, TokenFila>(
        "SELECT id, name, prefix, scopes, created_at, last_used_at FROM api_tokens WHERE blog_id = ? AND user_id = ? AND revoked_at IS NULL ORDER BY id DESC",
    )
    .bind(blog.id)
    .bind(s.user.id)
    .fetch_all(&st.db)
    .await?;
    let acciones = sqlx::query_as::<_, Accion>(
        "SELECT created_at, kind, detail FROM events WHERE blog_id = ? AND user_id = ? AND detail LIKE '%· vía agente%' ORDER BY id DESC LIMIT 30",
    )
    .bind(blog.id)
    .bind(s.user.id)
    .fetch_all(&st.db)
    .await?;
    let permisos: Vec<_> = PERMISOS.iter().filter(|p| permitido(&role, p.0)).map(|p| context! { id => p.0, texto => p.1 }).collect();
    let acciones: Vec<_> = acciones
        .iter()
        .map(|a| context! { cuando => a.created_at.format("%d/%m %H:%M").to_string(), kind => &a.kind, detail => &a.detail })
        .collect();
    page("agentes.html", context! {
        blog => Serde(&blog), role => role, tokens => Serde(tokens), permisos => permisos, acciones => acciones,
        nuevo => nuevo, error => error, ok => ok, mcp_url => format!("{}/mcp", st.cfg.panel_url),
        ..base(st, s).await?
    })
}

#[derive(Serialize, sqlx::FromRow)]
struct Conexion {
    id: i64,
    name: String,
    scopes: String,
    /// None: conexión para todos los blogs del usuario
    blog: Option<String>,
    blog_title: Option<String>,
    last_used_at: Option<chrono::NaiveDateTime>,
}

/// GET /ia: «Conecta tu IA» desde la portada del panel, con lo conectado en todos tus blogs.
pub async fn ia(State(st): State<AppState>, Auth(s): Auth) -> R {
    let conexiones = sqlx::query_as::<_, Conexion>(
        "SELECT t.id, t.name, t.scopes, b.name AS blog, b.title AS blog_title, t.last_used_at
         FROM api_tokens t LEFT JOIN blogs b ON b.id = t.blog_id
         WHERE t.user_id = ? AND t.revoked_at IS NULL AND (t.blog_id IS NULL OR b.id IS NOT NULL) ORDER BY t.id DESC",
    )
    .bind(s.user.id)
    .fetch_all(&st.db)
    .await?;
    page("ia.html", context! {
        conexiones => Serde(conexiones), mcp_url => format!("{}/mcp", st.cfg.panel_url),
        ..base(&st, &s).await?
    })
}

pub async fn lista(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>) -> R {
    pagina(&st, &s, &name, None, None, "").await
}

#[derive(Deserialize)]
pub struct CrearForm {
    csrf: String,
    #[serde(default)]
    nombre: String,
    #[serde(default)]
    p_entradas: Option<String>,
    #[serde(default)]
    p_comentarios: Option<String>,
    #[serde(default)]
    p_aspecto: Option<String>,
}

pub async fn crear(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>, headers: HeaderMap, Form(f): Form<CrearForm>) -> R {
    check_csrf(&st, &s, &headers, &f.csrf)?;
    let (blog, role) = access(&st, &s, &name).await?;
    let nombre = f.nombre.trim();
    let marcados = [("entradas", f.p_entradas.is_some()), ("comentarios", f.p_comentarios.is_some()), ("aspecto", f.p_aspecto.is_some())];
    let scopes: Vec<&str> = marcados.iter().filter(|(p, m)| *m && permitido(&role, p)).map(|(p, _)| *p).collect();
    if nombre.is_empty() || nombre.chars().count() > 80 {
        return pagina(&st, &s, &name, None, Some("Ponle un nombre al token (máximo 80 caracteres), por ejemplo «Claude en mi portátil»."), "").await;
    }
    if scopes.is_empty() {
        return pagina(&st, &s, &name, None, Some("Marca al menos un permiso."), "").await;
    }
    let activos: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM api_tokens WHERE user_id = ? AND revoked_at IS NULL").bind(s.user.id).fetch_one(&st.db).await?;
    if activos >= 20 {
        return pagina(&st, &s, &name, None, Some("Tienes ya 20 tokens activos: revoca alguno antes de crear otro."), "").await;
    }
    let token = format!("zl_{}", &auth::random_token()[..40]);
    sqlx::query("INSERT INTO api_tokens (user_id, blog_id, name, token_hash, prefix, scopes) VALUES (?, ?, ?, ?, ?, ?)")
        .bind(s.user.id)
        .bind(blog.id)
        .bind(nombre)
        .bind(auth::sha(&token))
        .bind(&token[..9])
        .bind(scopes.join(","))
        .execute(&st.db)
        .await?;
    crate::actividad::registrar(&st.db, "token_creado", Some(s.user.id), Some(blog.id), &format!("{nombre} ({})", scopes.join(", "))).await;
    pagina(&st, &s, &name, Some(token), None, "").await
}

#[derive(Deserialize)]
pub struct RevocarForm {
    csrf: String,
    /// "ia": volver a /ia en vez de a la página del blog
    #[serde(default)]
    volver: String,
}

pub async fn revocar(State(st): State<AppState>, Auth(s): Auth, Path((name, id)): Path<(String, i64)>, headers: HeaderMap, Form(f): Form<RevocarForm>) -> R {
    check_csrf(&st, &s, &headers, &f.csrf)?;
    let (blog, _) = access(&st, &s, &name).await?;
    let r = sqlx::query("UPDATE api_tokens SET revoked_at = ? WHERE id = ? AND blog_id = ? AND user_id = ? AND revoked_at IS NULL")
        .bind(db::now())
        .bind(id)
        .bind(blog.id)
        .bind(s.user.id)
        .execute(&st.db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    crate::actividad::registrar(&st.db, "token_revocado", Some(s.user.id), Some(blog.id), "").await;
    if f.volver == "ia" {
        return Ok(Redirect::to("/ia").into_response());
    }
    Ok(Redirect::to(&format!("/b/{}/agentes", blog.name)).into_response())
}

/// POST /ia/{id}/revocar: desconectar una conexión de todos los blogs (no es de ningún blog)
pub async fn revocar_todos(State(st): State<AppState>, Auth(s): Auth, Path(id): Path<i64>, headers: HeaderMap, Form(f): Form<RevocarForm>) -> R {
    check_csrf(&st, &s, &headers, &f.csrf)?;
    let r = sqlx::query("UPDATE api_tokens SET revoked_at = ? WHERE id = ? AND blog_id IS NULL AND user_id = ? AND revoked_at IS NULL")
        .bind(db::now())
        .bind(id)
        .bind(s.user.id)
        .execute(&st.db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    crate::actividad::registrar(&st.db, "token_revocado", Some(s.user.id), None, "todos los blogs").await;
    Ok(Redirect::to("/ia").into_response())
}
