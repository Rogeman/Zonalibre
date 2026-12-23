//! Administración (solo usuarios con is_admin): todos los blogs y todos los usuarios.

use super::panel::{base, CsrfOnly};
use super::{check_csrf, page, AppError, AppState, Auth};
use crate::auth::{self, Session};
use crate::generator;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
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
    /// aviso tras «Archivar» (ver archivar.rs)
    #[serde(default)]
    ok: String,
    #[serde(default)]
    blog: String,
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
    ult_titulo: Option<String>,
    ult_slug: Option<String>,
    ult_legacy: Option<String>,
}

/// Fecha y enlace público de la última entrada (o el último post de un usuario)
fn ultima(blog_url: &str, fecha: Option<chrono::NaiveDateTime>, titulo: Option<&str>, slug: Option<&str>, legacy: Option<&str>) -> Value {
    let Some(f) = fecha else { return Value::from(()) };
    let url = slug.map(|sl| format!("{blog_url}{}", generator::ruta_entrada(sl, Some(f), legacy)));
    let titulo = titulo.map(crate::render::sin_etiquetas).map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    context! { fecha => f.format("%d/%m/%Y").to_string(), titulo => titulo.unwrap_or_else(|| "(sin título)".into()), url => url }
}

/// GET /admin: todos los blogs
pub async fn blogs(State(st): State<AppState>, Auth(s): Auth, Query(q): Query<ListaQ>) -> R {
    solo_admin(&s)?;
    let orden = match q.orden.as_str() {
        "entradas" => "{a}entradas DESC, {t}name",
        "nombre" => "{t}name",
        "nuevos" => "{t}id DESC",
        // predeterminado: por la última entrada publicada (las programadas no cuentan);
        // los blogs sin entradas, al final y de más nuevo a más viejo
        _ => "{a}ultima IS NULL, {a}ultima DESC, {t}created_at DESC, {t}id DESC",
    };
    // el mismo orden dentro (columnas de blogs b y alias calculados) y fuera (todo en la página t)
    let orden_b = orden.replace("{t}", "b.").replace("{a}", "");
    let orden_t = orden.replace("{t}", "t.").replace("{a}", "t.");
    let pagina = q.pagina.max(1);
    let filtro = patron(&q.q);
    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM blogs b WHERE b.name LIKE ? OR b.title LIKE ?")
        .bind(&filtro)
        .bind(&filtro)
        .fetch_one(&st.db)
        .await?;
    // Primero la página (subconsultas agregadas por blog, sobre el índice posts_blog_published)
    // y luego, solo para esas 50 filas, el título de la última entrada.
    let filas = sqlx::query_as::<_, BlogFila>(sqlx::AssertSqlSafe(format!(
        "SELECT t.name, t.title, t.importado, t.design, t.entradas, t.ultima, t.duenos,
                lp.title AS ult_titulo, lp.slug AS ult_slug, lp.legacy_path AS ult_legacy
         FROM (SELECT b.id, b.name, b.title, (b.legacy_mt_id IS NOT NULL) AS importado, b.design, b.created_at,
                (SELECT COUNT(*) FROM posts p WHERE p.blog_id = b.id AND p.status = 'published') AS entradas,
                (SELECT MAX(p.published_at) FROM posts p WHERE p.blog_id = b.id AND p.status = 'published'
                  AND p.published_at <= NOW()) AS ultima,
                (SELECT GROUP_CONCAT(u.username ORDER BY u.username SEPARATOR ', ') FROM blog_members m JOIN users u ON u.id = m.user_id
                  WHERE m.blog_id = b.id AND m.role = 'owner') AS duenos
               FROM blogs b WHERE b.name LIKE ? OR b.title LIKE ?
               ORDER BY {orden_b} LIMIT {POR_PAGINA} OFFSET ?) t
         LEFT JOIN posts lp ON lp.id = (SELECT p.id FROM posts p WHERE p.blog_id = t.id AND p.status = 'published'
                                         AND p.published_at = t.ultima ORDER BY p.id DESC LIMIT 1)
         ORDER BY {orden_t}"
    )))
    .bind(&filtro)
    .bind(&filtro)
    .bind((pagina - 1) * POR_PAGINA)
    .fetch_all(&st.db)
    .await?;
    let lugares = crate::conexiones::de_blogs(&st.db, &filas.iter().map(|b| b.name.clone()).collect::<Vec<_>>()).await?;
    let filas: Vec<Value> = filas
        .iter()
        .map(|b| {
            let url = st.cfg.blog_url(&b.name);
            context! {
                ultima_entrada => ultima(&url, b.ultima, b.ult_titulo.as_deref(), b.ult_slug.as_deref(), b.ult_legacy.as_deref()),
                url => url,
                lugares => Serde(lugares.get(&b.name)),
                ..Value::from(Serde(b))
            }
        })
        .collect();
    let paginas = (total + POR_PAGINA - 1) / POR_PAGINA;
    page("admin_blogs.html", context! {
        filas => filas, total => total, q => q.q, orden => q.orden, pagina => pagina, paginas => paginas,
        ok => q.ok, ok_blog => q.blog,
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
    ultimo: Option<chrono::NaiveDateTime>,
    ult_titulo: Option<String>,
    ult_slug: Option<String>,
    ult_legacy: Option<String>,
    ult_blog: Option<String>,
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
    // Orden: por su último post como autor (índice posts_autor_publicadas; las programadas no
    // cuentan); los que no tienen, al final y por fecha de alta, de más nuevo a más viejo.
    let filas = sqlx::query_as::<_, UsuarioFila>(sqlx::AssertSqlSafe(format!(
        "SELECT t.id, t.username, t.display_name, t.email, t.is_admin, t.email_verified, t.disabled, t.importado,
                t.sin_clave, t.blogs, t.ultimo, lp.title AS ult_titulo, lp.slug AS ult_slug,
                lp.legacy_path AS ult_legacy, lb.name AS ult_blog
         FROM (SELECT u.id, u.username, u.display_name, u.email, u.is_admin, u.email_verified, u.disabled, u.created_at,
                (u.legacy_mt_id IS NOT NULL) AS importado, (u.password_hash = '!') AS sin_clave,
                (SELECT GROUP_CONCAT(CONCAT(b.name, IF(m.role = 'owner', '', ' (autor)')) ORDER BY m.role DESC, b.name SEPARATOR ', ')
                   FROM blog_members m JOIN blogs b ON b.id = m.blog_id WHERE m.user_id = u.id) AS blogs,
                (SELECT MAX(p.published_at) FROM posts p WHERE p.author_id = u.id AND p.status = 'published'
                   AND p.published_at <= NOW()) AS ultimo
               FROM users u WHERE u.username LIKE ? OR u.email LIKE ? OR u.display_name LIKE ?
               ORDER BY ultimo IS NULL, ultimo DESC, u.created_at DESC, u.id DESC LIMIT {POR_PAGINA} OFFSET ?) t
         LEFT JOIN posts lp ON lp.id = (SELECT p.id FROM posts p WHERE p.author_id = t.id AND p.status = 'published'
                                         AND p.published_at = t.ultimo ORDER BY p.id DESC LIMIT 1)
         LEFT JOIN blogs lb ON lb.id = lp.blog_id
         ORDER BY t.ultimo IS NULL, t.ultimo DESC, t.created_at DESC, t.id DESC"
    )))
    .bind(&filtro)
    .bind(&filtro)
    .bind(&filtro)
    .bind((pagina - 1) * POR_PAGINA)
    .fetch_all(&st.db)
    .await?;
    let paginas = (total + POR_PAGINA - 1) / POR_PAGINA;
    let lugares = crate::conexiones::de_usuarios(&st.db, &filas.iter().map(|u| u.username.clone()).collect::<Vec<_>>()).await?;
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
            let ult = match &u.ult_blog {
                Some(blog) => ultima(&st.cfg.blog_url(blog), u.ultimo, u.ult_titulo.as_deref(), u.ult_slug.as_deref(), u.ult_legacy.as_deref()),
                None => ultima("", u.ultimo, None, None, None),
            };
            context! { lugares => Serde(lugares.get(&u.username)), lista_blogs => lista, ultimo_post => ult, ..Value::from(Serde(u)) }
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

#[derive(Deserialize)]
pub struct ArchivarF {
    csrf: String,
    #[serde(default)]
    confirmar: String,
}

/// POST /admin/blogs/{blog}/archivar: guarda copia y quita el blog (410); hay que escribir su
/// nombre para confirmar. No toca la cuenta del dueño. Ver archivar.rs.
pub async fn archivar(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>, headers: HeaderMap, Form(f): Form<ArchivarF>) -> R {
    solo_admin(&s)?;
    check_csrf(&st, &s, &headers, &f.csrf)?;
    let blog = crate::db::blog_by_name(&st.db, &name).await?.ok_or(AppError::NotFound)?;
    if f.confirmar.trim() != blog.name {
        return Err(AppError::BadRequest("Para archivarlo escribe el nombre exacto del blog.".into()));
    }
    let nombre = blog.name.clone();
    crate::archivar::lanzar(st.cfg.clone(), st.db.clone(), blog, s.user.id, s.user.username.clone())
        .map_err(|e| AppError::BadRequest(e.to_string()))?;
    tracing::info!("admin {} archiva el blog {nombre}", s.user.username);
    Ok(axum::response::Redirect::to(&format!("/admin?ok=archivando&blog={nombre}")).into_response())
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
