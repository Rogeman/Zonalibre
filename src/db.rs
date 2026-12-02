use anyhow::Result;
use chrono::NaiveDateTime;
use serde::Serialize;
use sqlx::mysql::{MySqlConnectOptions, MySqlPoolOptions};
use sqlx::FromRow;
use std::str::FromStr;

/// Conexión a MariaDB. Todas las fechas se guardan en UTC.
pub type Db = sqlx::MySqlPool;

pub async fn connect(url: &str) -> Result<Db> {
    let opts = MySqlConnectOptions::from_str(url)?
        .charset("utf8mb4")
        .collation("utf8mb4_unicode_ci")
        .timezone(Some("+00:00".to_string()));
    let pool = MySqlPoolOptions::new()
        .max_connections(10)
        .acquire_timeout(std::time::Duration::from_secs(10))
        .connect_with(opts)
        .await?;
    sqlx::migrate!("./migrations").run(&pool).await?;
    Ok(pool)
}

/// Hora actual en UTC, sin fracciones de segundo.
pub fn now() -> NaiveDateTime {
    use chrono::Timelike;
    chrono::Utc::now().naive_utc().with_nanosecond(0).unwrap()
}

#[derive(Debug, Clone, FromRow, Serialize)]
pub struct User {
    pub id: i64,
    pub username: String,
    pub email: String,
    #[serde(skip)]
    pub password_hash: String,
    pub display_name: String,
    pub is_admin: bool,
    pub email_verified: bool,
    pub disabled: bool,
}

#[derive(Debug, Clone, FromRow, Serialize)]
pub struct Blog {
    pub id: i64,
    pub name: String,
    pub title: String,
    pub description: String,
    pub theme: String,
    pub settings: String,
    pub comments_default: bool,
    /// Comentarios: 0 publicar al momento lo que no sea spam, 1 revisar todos,
    /// 2 revisar los de personas nuevas o con enlaces (ver web/comments.rs)
    pub moderate_comments: i8,
    /// 'zl' (temas de zonalibre) o 'mt' (plantillas propias de Movable Type)
    pub design: String,
    /// Días tras publicar en que una entrada admite comentarios (0 = siempre)
    pub comment_days: i32,
    /// Tras publicar, ofrecer «Compartir en X» (intención web de X, sin API)
    pub share_x: bool,
}

/// Interruptor general de comentarios (ZL_COMENTARIOS=0 los detiene en todos los blogs)
static COMENTARIOS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub fn configurar_comentarios(activos: bool) {
    COMENTARIOS.store(activos, std::sync::atomic::Ordering::Relaxed);
}

/// ¿Admite comentarios ahora una entrada? (comentarios activos en zonalibre, activados en la
/// entrada y, si el blog lo limita, no demasiado antigua)
pub fn comentarios_abiertos(blog: &Blog, activados: bool, publicada: Option<NaiveDateTime>) -> bool {
    COMENTARIOS.load(std::sync::atomic::Ordering::Relaxed) && activados && (blog.comment_days <= 0 || publicada.is_none_or(|p| p > now() - chrono::Duration::days(blog.comment_days as i64)))
}

#[derive(Debug, Clone, FromRow, Serialize)]
pub struct BlogWithRole {
    pub id: i64,
    pub name: String,
    pub title: String,
    pub role: String,
    /// Comentarios esperando revisión (Pendientes; el spam no cuenta)
    pub pendientes: i64,
}

#[derive(Debug, Clone, FromRow, Serialize)]
pub struct Post {
    pub id: i64,
    pub blog_id: i64,
    pub author_id: Option<i64>,
    pub title: String,
    pub slug: String,
    pub format: String,
    pub body_source: String,
    pub body_html: String,
    /// continuación («Seguir leyendo»), ya saneada
    pub body_more_html: Option<String>,
    pub status: String,
    pub comments_enabled: bool,
    pub published_at: Option<NaiveDateTime>,
    pub legacy_path: Option<String>,
    pub updated_at: NaiveDateTime,
}

#[derive(Debug, Clone, FromRow, Serialize)]
pub struct Comment {
    pub id: i64,
    pub post_id: i64,
    pub author_name: String,
    pub author_url: String,
    pub body: String,
    pub status: String,
    pub created_at: NaiveDateTime,
}

pub const USER_COLS: &str =
    "id, username, email, password_hash, display_name, is_admin, email_verified, disabled";
pub const BLOG_COLS: &str =
    "id, name, title, description, theme, settings, comments_default, moderate_comments, design, comment_days, share_x";
pub const POST_COLS: &str = "id, blog_id, author_id, title, slug, format, body_source, body_html, body_more_html, status, comments_enabled, published_at, legacy_path, updated_at";

pub async fn blog_by_name(db: &Db, name: &str) -> Result<Option<Blog>> {
    Ok(sqlx::query_as::<_, Blog>(sqlx::AssertSqlSafe(format!("SELECT {BLOG_COLS} FROM blogs WHERE name = ?")))
        .bind(name)
        .fetch_optional(db)
        .await?)
}

pub async fn blog_by_id(db: &Db, id: i64) -> Result<Option<Blog>> {
    Ok(sqlx::query_as::<_, Blog>(sqlx::AssertSqlSafe(format!("SELECT {BLOG_COLS} FROM blogs WHERE id = ?")))
        .bind(id)
        .fetch_optional(db)
        .await?)
}

pub async fn post_by_id(db: &Db, id: i64) -> Result<Option<Post>> {
    Ok(sqlx::query_as::<_, Post>(sqlx::AssertSqlSafe(format!("SELECT {POST_COLS} FROM posts WHERE id = ?")))
        .bind(id)
        .fetch_optional(db)
        .await?)
}

pub async fn published_posts(db: &Db, blog_id: i64) -> Result<Vec<Post>> {
    Ok(sqlx::query_as::<_, Post>(sqlx::AssertSqlSafe(format!(
        "SELECT {POST_COLS} FROM posts WHERE blog_id = ? AND status = 'published' ORDER BY published_at DESC, id DESC"
    )))
    .bind(blog_id)
    .fetch_all(db)
    .await?)
}

pub async fn approved_comments(db: &Db, post_id: i64) -> Result<Vec<Comment>> {
    Ok(sqlx::query_as::<_, Comment>(
        "SELECT id, post_id, author_name, author_url, body, status, created_at FROM comments
         WHERE post_id = ? AND status = 'approved' ORDER BY created_at, id",
    )
    .bind(post_id)
    .fetch_all(db)
    .await?)
}

/// Rol del usuario en el blog: Some("owner") / Some("author") / None.
pub async fn role_in_blog(db: &Db, user_id: i64, blog_id: i64) -> Result<Option<String>> {
    Ok(sqlx::query_scalar("SELECT role FROM blog_members WHERE user_id = ? AND blog_id = ?")
        .bind(user_id)
        .bind(blog_id)
        .fetch_optional(db)
        .await?)
}
