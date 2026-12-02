//! Administración (solo usuarios con is_admin): todos los blogs y todos los usuarios.

use super::panel::{base, CsrfOnly};
use super::{check_csrf, page, AppError, AppState, Auth};
use crate::auth::{self, Session};
use crate::generator;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::Form;
use minijinja::{context, value::Serde, Value};
use serde::{Deserialize, Serialize};

type R = Result<Response, AppError>;
const POR_PAGINA: i64 = 50;

fn solo_admin(s: &Session) -> Result<(), AppError> {
    if s.user.is_admin { Ok(()) } else { Err(AppError::Forbidden) }
}

/// Texto de búsqueda -> patrón LIKE (escapando % y _)
fn patron(q: &str) -> String {
    let esc = q.trim().replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
    format!("%{esc}%")
}

#[derive(Deserialize, Default)]
pub struct ListaQ {
    #[serde(default)]
    q: String,
    #[serde(default)]
    orden: String,
    #[serde(default)]
    pagina: i64,
}

#[derive(Serialize, sqlx::FromRow)]
struct BlogFila {
    name: String,
    title: String,
    importado: bool,
    design: String,
    entradas: i64,
    ultima: Option<chrono::NaiveDateTime>,
    duenos: Option<String>,
}

/// GET /admin: todos los blogs
pub async fn blogs(State(st): State<AppState>, Auth(s): Auth, Query(q): Query<ListaQ>) -> R {
    solo_admin(&s)?;
    let orden = match q.orden.as_str() {
        "entradas" => "entradas DESC, b.name",
        "nombre" => "b.name",
        "nuevos" => "b.id DESC",
        _ => "ultima IS NULL, ultima DESC, b.name",
    };
    let pagina = q.pagina.max(1);
    let filtro = patron(&q.q);
    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM blogs b WHERE b.name LIKE ? OR b.title LIKE ?")
        .bind(&filtro)
        .bind(&filtro)
        .fetch_one(&st.db)
        .await?;
    let filas = sqlx::query_as::<_, BlogFila>(sqlx::AssertSqlSafe(format!(
        "SELECT b.name, b.title, (b.legacy_mt_id IS NOT NULL) AS importado, b.design,
                (SELECT COUNT(*) FROM posts p WHERE p.blog_id = b.id AND p.status = 'published') AS entradas,
                (SELECT MAX(p.published_at) FROM posts p WHERE p.blog_id = b.id AND p.status = 'published') AS ultima,
                (SELECT GROUP_CONCAT(u.username ORDER BY u.username SEPARATOR ', ') FROM blog_members m JOIN users u ON u.id = m.user_id
                  WHERE m.blog_id = b.id AND m.role = 'owner') AS duenos
         FROM blogs b WHERE b.name LIKE ? OR b.title LIKE ?
         ORDER BY {orden} LIMIT {POR_PAGINA} OFFSET ?"
    )))
    .bind(&filtro)
    .bind(&filtro)
    .bind((pagina - 1) * POR_PAGINA)
    .fetch_all(&st.db)
    .await?;
    let filas: Vec<Value> = filas
        .iter()
        .map(|b| {
            context! {
                url => st.cfg.blog_url(&b.name),
                fecha => b.ultima.as_ref().map(generator::fecha_larga).unwrap_or_default(),
                ..Value::from(Serde(b))
            }
        })
        .collect();
    let paginas = (total + POR_PAGINA - 1) / POR_PAGINA;
    page("admin_blogs.html", context! {
        filas => filas, total => total, q => q.q, orden => q.orden, pagina => pagina, paginas => paginas,
        ..base(&st, &s).await?
    })
}

#[derive(Serialize, sqlx::FromRow)]
struct UsuarioFila {
    id: i64,
    username: String,
    display_name: String,
    email: String,
    is_admin: bool,
    email_verified: bool,
    disabled: bool,
    importado: bool,
    sin_clave: bool,
    blogs: Option<String>,
}

#[derive(Deserialize, Default)]
pub struct UsuariosQ {
    #[serde(default)]
    q: String,
    #[serde(default)]
    pagina: i64,
}

async fn usuarios_pagina(st: &AppState, s: &Session, q: &UsuariosQ, enlace: Option<(String, String)>) -> R {
    let pagina = q.pagina.max(1);
    let filtro = patron(&q.q);
    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE username LIKE ? OR email LIKE ? OR display_name LIKE ?")
        .bind(&filtro)
        .bind(&filtro)
        .bind(&filtro)
        .fetch_one(&st.db)
        .await?;
    let filas = sqlx::query_as::<_, UsuarioFila>(sqlx::AssertSqlSafe(format!(
        "SELECT u.id, u.username, u.display_name, u.email, u.is_admin, u.email_verified, u.disabled,
                (u.legacy_mt_id IS NOT NULL) AS importado, (u.password_hash = '!') AS sin_clave,
                (SELECT GROUP_CONCAT(CONCAT(b.name, IF(m.role = 'owner', '', ' (autor)')) ORDER BY m.role DESC, b.name SEPARATOR ', ')
                   FROM blog_members m JOIN blogs b ON b.id = m.blog_id WHERE m.user_id = u.id) AS blogs
         FROM users u WHERE u.username LIKE ? OR u.email LIKE ? OR u.display_name LIKE ?
         ORDER BY u.username LIMIT {POR_PAGINA} OFFSET ?"
    )))
    .bind(&filtro)
    .bind(&filtro)
    .bind(&filtro)
    .bind((pagina - 1) * POR_PAGINA)
    .fetch_all(&st.db)
    .await?;
    let paginas = (total + POR_PAGINA - 1) / POR_PAGINA;
    let filas: Vec<Value> = filas
        .iter()
        .map(|u| {
            // "blog1, blog2 (autor)" -> [{nombre, texto}]
            let lista: Vec<Value> = u
                .blogs
                .as_deref()
                .unwrap_or("")
                .split(", ")
                .filter(|x| !x.is_empty())
                .map(|x| context! { nombre => x.split(' ').next().unwrap_or(x), texto => x })
                .collect();
            context! { lista_blogs => lista, ..Value::from(Serde(u)) }
        })
        .collect();
    page("admin_users.html", context! {
        filas => filas, total => total, q => &q.q, pagina => pagina, paginas => paginas,
        enlace_para => enlace.as_ref().map(|e| e.0.clone()), enlace => enlace.map(|e| e.1),
        ..base(st, s).await?
    })
}

/// GET /admin/usuarios
pub async fn usuarios(State(st): State<AppState>, Auth(s): Auth, Query(q): Query<UsuariosQ>) -> R {
    solo_admin(&s)?;
    usuarios_pagina(&st, &s, &q, None).await
}

/// POST /admin/usuarios/{id}/enlace: genera un enlace de un solo uso para que ese usuario
/// elija contraseña (para mandárselo a mano mientras no haya correo).
pub async fn enlace_clave(State(st): State<AppState>, Auth(s): Auth, Path(id): Path<i64>, headers: HeaderMap, Form(f): Form<CsrfOnly>) -> R {
    solo_admin(&s)?;
    check_csrf(&st, &s, &headers, &f.csrf)?;
    let user: Option<(String, bool)> = sqlx::query_as("SELECT username, disabled FROM users WHERE id = ?").bind(id).fetch_optional(&st.db).await?;
    let Some((username, disabled)) = user else { return Err(AppError::NotFound) };
    if disabled {
        return Err(AppError::BadRequest("Esa cuenta está desactivada (no tiene un email válido).".into()));
    }
    let t = auth::create_email_token(&st.db, id, "reset", 72).await?;
    tracing::info!("admin {} genera enlace de contraseña para {username}", s.user.username);
    crate::actividad::registrar(&st.db, "admin_enlace_clave", Some(s.user.id), None, &username).await;
    let enlace = format!("{}/restablecer?t={t}", st.cfg.panel_url);
    let q = UsuariosQ { q: username.clone(), pagina: 1 };
    usuarios_pagina(&st, &s, &q, Some((username, enlace))).await
}

#[cfg(test)]
mod tests {
    #[test]
    fn patron_escapa_comodines() {
        assert_eq!(super::patron(" a_b%c "), "%a\\_b\\%c%");
        assert_eq!(super::patron(""), "%%");
    }
}

#[derive(Deserialize)]
pub struct ProgramadasF {
    csrf: String,
    /// hora de Madrid «AAAA-MM-DD HH:MM» como si fuera ya (solo en desarrollo, para las pruebas)
    #[serde(default)]
    reloj: String,
}

/// POST /admin/programadas: publica ya las entradas programadas a las que les llegó la hora (lo mismo
/// que hace sola la tarea de cada minuto, ver programadas.rs). `reloj` solo vale en desarrollo.
pub async fn publicar_programadas(State(st): State<AppState>, Auth(s): Auth, headers: HeaderMap, Form(f): Form<ProgramadasF>) -> R {
    solo_admin(&s)?;
    check_csrf(&st, &s, &headers, &f.csrf)?;
    let reloj = if st.cfg.dev { crate::programadas::leer(&f.reloj).map_err(AppError::BadRequest)? } else { None };
    let n = crate::programadas::publicar_las_que_tocan(&st.cfg, &st.db, reloj).await?;
    Ok(axum::response::IntoResponse::into_response(format!("{n} entradas programadas publicadas\n")))
}
