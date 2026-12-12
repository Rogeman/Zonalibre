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
    /// Comentarios nuevos desde la última vez que el dueño abrió los comentarios del blog
    /// (publicados o pendientes, sin spam ni sus propias respuestas). Solo para el dueño.
    pub sin_leer: i64,
    /// Comentarios publicados o pendientes del blog (solo con `blogs_del_usuario(.., true)`; si no, 0)
    pub total: i64,
    /// 1 si el dueño aún no tiene punto de partida en comment_reads
    #[serde(skip)]
    pub sin_registro: i64,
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

/// Comentarios que cuentan como «sin leer» (alias c): publicados o pendientes, ni las respuestas
/// del propio blog (las de responder_comentario se guardan sin IP, igual que los importados de
/// HTML) ni los importados de Movable Type (legacy_mt_id), aunque lleguen con id nuevo.
const COMENTARIO_NUEVO: &str = "c.status IN ('approved', 'pending') AND c.ip <> '' AND c.legacy_mt_id IS NULL";

/// Los blogs del usuario con su papel, los comentarios pendientes y los sin leer, en una sola
/// consulta. Con `totales`, también el total de comentarios de cada blog (cuesta más: solo en
/// Mis blogs, no en la barra de cada página).
///
/// Sin leer, solo en los blogs de los que es dueño: comentarios con id mayor que el último visto
/// (comment_reads). Se recorren por id a partir del menor «último visto» del usuario, así que se
/// leen solo los comentarios recientes de zonalibre, no todos los de sus blogs.
/// Si a algún blog suyo le falta el punto de partida, se crea con el último comentario que hay:
/// lo anterior cuenta como leído.
pub async fn blogs_del_usuario(db: &Db, uid: i64, totales: bool) -> Result<Vec<BlogWithRole>> {
    let total = if totales {
        "COALESCE(tc.n, 0)"
    } else {
        "0"
    };
    let join_total = if totales {
        "LEFT JOIN (SELECT p.blog_id, COUNT(*) AS n FROM comments c JOIN posts p ON p.id = c.post_id
                    JOIN blog_members mm ON mm.blog_id = p.blog_id AND mm.user_id = ?
                    WHERE c.status IN ('approved', 'pending') GROUP BY p.blog_id) tc ON tc.blog_id = b.id"
    } else {
        ""
    };
    let sql = format!(
        "SELECT b.id, b.name, b.title, m.role, COALESCE(pc.n, 0) AS pendientes, COALESCE(nl.n, 0) AS sin_leer,
                {total} AS total, CAST(m.role = 'owner' AND r.user_id IS NULL AS SIGNED) AS sin_registro
         FROM blogs b JOIN blog_members m ON m.blog_id = b.id
         LEFT JOIN comment_reads r ON r.user_id = m.user_id AND r.blog_id = b.id
         LEFT JOIN (SELECT p.blog_id, COUNT(*) AS n FROM comments c JOIN posts p ON p.id = c.post_id
                    JOIN blog_members mm ON mm.blog_id = p.blog_id AND mm.user_id = ?
                    WHERE c.status = 'pending' GROUP BY p.blog_id) pc ON pc.blog_id = b.id
         LEFT JOIN (SELECT p.blog_id, COUNT(*) AS n FROM comments c JOIN posts p ON p.id = c.post_id
                    JOIN comment_reads rr ON rr.user_id = ? AND rr.blog_id = p.blog_id AND c.id > rr.last_seen_id
                    JOIN blog_members mm ON mm.blog_id = p.blog_id AND mm.user_id = rr.user_id AND mm.role = 'owner'
                    WHERE c.id > (SELECT COALESCE(MIN(last_seen_id), 0) FROM comment_reads WHERE user_id = ?)
                      AND {COMENTARIO_NUEVO}
                    GROUP BY p.blog_id) nl ON nl.blog_id = b.id
         {join_total}
         WHERE m.user_id = ? ORDER BY b.title"
    );
    let mut q = sqlx::query_as::<_, BlogWithRole>(sqlx::AssertSqlSafe(sql)).bind(uid).bind(uid).bind(uid);
    if totales {
        q = q.bind(uid);
    }
    let blogs = q.bind(uid).fetch_all(db).await?;
    if blogs.iter().any(|b| b.sin_registro != 0) {
        sqlx::query(
            "INSERT IGNORE INTO comment_reads (user_id, blog_id, last_seen_id, updated_at)
             SELECT m.user_id, m.blog_id, (SELECT COALESCE(MAX(id), 0) FROM comments), ?
             FROM blog_members m WHERE m.user_id = ? AND m.role = 'owner'",
        )
        .bind(now())
        .bind(uid)
        .execute(db)
        .await?;
    }
    Ok(blogs)
}

/// Al abrir los comentarios de un blog en el panel: todo lo que hay hasta ahora queda leído.
/// Devuelve el último visto de antes (para señalar los nuevos en la página), o None si no había
/// punto de partida. Solo para dueños (los autores no ven los comentarios); un administrador que
/// entra en un blog ajeno no deja rastro.
pub async fn marcar_comentarios_leidos(db: &Db, uid: i64, blog_id: i64) -> Result<Option<i64>> {
    let antes: Option<i64> = sqlx::query_scalar("SELECT last_seen_id FROM comment_reads WHERE user_id = ? AND blog_id = ?")
        .bind(uid)
        .bind(blog_id)
        .fetch_optional(db)
        .await?;
    sqlx::query(
        "INSERT INTO comment_reads (user_id, blog_id, last_seen_id, updated_at)
         SELECT m.user_id, m.blog_id, (SELECT COALESCE(MAX(id), 0) FROM comments), ?
         FROM blog_members m WHERE m.user_id = ? AND m.blog_id = ? AND m.role = 'owner'
         ON DUPLICATE KEY UPDATE last_seen_id = GREATEST(last_seen_id, VALUES(last_seen_id)), updated_at = VALUES(updated_at)",
    )
    .bind(now())
    .bind(uid)
    .bind(blog_id)
    .execute(db)
    .await?;
    Ok(antes)
}

#[cfg(test)]
mod tests_sin_leer {
    //! Contra una MariaDB de pruebas (ZL_TEST_DATABASE_URL=mysql://…/zonalibre_test). Sin ella,
    //! el test se salta. Crea sus propios usuarios y blogs (con un sufijo al azar) y los borra.
    use super::*;

    async fn insertar(db: &Db, post: i64, estado: &str, ip: &str, mt: Option<i64>) -> i64 {
        sqlx::query_scalar("INSERT INTO comments (post_id, author_name, body, status, ip, legacy_mt_id) VALUES (?, 'x', 'x', ?, ?, ?) RETURNING id")
            .bind(post)
            .bind(estado)
            .bind(ip)
            .bind(mt)
            .fetch_one(db)
            .await
            .unwrap()
    }

    async fn usuario(db: &Db, nombre: &str) -> i64 {
        sqlx::query_scalar("INSERT INTO users (username, email, password_hash, display_name) VALUES (?, ?, 'x', ?) RETURNING id")
            .bind(nombre)
            .bind(format!("{nombre}@example.invalid"))
            .bind(nombre)
            .fetch_one(db)
            .await
            .unwrap()
    }

    /// Blog con una entrada publicada; devuelve (blog, entrada)
    async fn blog(db: &Db, nombre: &str, miembros: &[(i64, &str)]) -> (i64, i64) {
        let b: i64 = sqlx::query_scalar("INSERT INTO blogs (name, title, settings) VALUES (?, ?, '{}') RETURNING id")
            .bind(nombre)
            .bind(nombre)
            .fetch_one(db)
            .await
            .unwrap();
        for (u, rol) in miembros {
            sqlx::query("INSERT INTO blog_members (blog_id, user_id, role) VALUES (?, ?, ?)").bind(b).bind(u).bind(rol).execute(db).await.unwrap();
        }
        let p: i64 = sqlx::query_scalar("INSERT INTO posts (blog_id, title, slug, body_source, body_html, status, published_at) VALUES (?, 't', 't', '', '', 'published', ?) RETURNING id")
            .bind(b)
            .bind(now())
            .fetch_one(db)
            .await
            .unwrap();
        (b, p)
    }

    fn de(blogs: &[BlogWithRole], id: i64) -> &BlogWithRole {
        blogs.iter().find(|b| b.id == id).unwrap()
    }

    #[tokio::test]
    async fn comentarios_sin_leer() {
        let Ok(url) = std::env::var("ZL_TEST_DATABASE_URL") else {
            eprintln!("ZL_TEST_DATABASE_URL sin definir: me salto el test de comentarios sin leer");
            return;
        };
        let db = connect(&url).await.unwrap();
        let sufijo = crate::auth::random_token()[..8].to_string();
        let duenyo = usuario(&db, &format!("d{sufijo}")).await;
        let autor = usuario(&db, &format!("a{sufijo}")).await;
        let (b1, p1) = blog(&db, &format!("uno{sufijo}"), &[(duenyo, "owner"), (autor, "author")]).await;
        let (b2, p2) = blog(&db, &format!("dos{sufijo}"), &[(duenyo, "owner")]).await;

        // lo que ya había antes del primer cálculo cuenta como leído
        insertar(&db, p1, "approved", "192.0.2.1", None).await;
        insertar(&db, p1, "pending", "192.0.2.1", None).await;
        insertar(&db, p2, "approved", "192.0.2.1", None).await;
        let v = blogs_del_usuario(&db, duenyo, true).await.unwrap();
        assert_eq!((de(&v, b1).sin_leer, de(&v, b1).pendientes, de(&v, b1).total), (0, 1, 2));
        assert_eq!((de(&v, b2).sin_leer, de(&v, b2).total), (0, 1));
        let filas: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM comment_reads WHERE user_id = ?").bind(duenyo).fetch_one(&db).await.unwrap();
        assert_eq!(filas, 2, "punto de partida en los dos blogs");
        // sin totales, total = 0 (la barra de cada página no los cuenta)
        assert_eq!(de(&blogs_del_usuario(&db, duenyo, false).await.unwrap(), b1).total, 0);

        // nuevos: cuentan publicados y pendientes; no el spam, ni las respuestas del blog
        // (sin IP), ni los importados de Movable Type
        insertar(&db, p1, "approved", "192.0.2.2", None).await;
        insertar(&db, p1, "pending", "192.0.2.3", None).await;
        insertar(&db, p1, "spam", "192.0.2.4", None).await;
        insertar(&db, p1, "approved", "", None).await;
        let mt = i64::from_str_radix(&sufijo, 16).unwrap() + 4_000_000_000;
        insertar(&db, p1, "approved", "192.0.2.5", Some(mt)).await;
        insertar(&db, p2, "approved", "192.0.2.6", None).await;
        let v = blogs_del_usuario(&db, duenyo, true).await.unwrap();
        assert_eq!((de(&v, b1).sin_leer, de(&v, b1).pendientes, de(&v, b1).total), (2, 2, 6));
        assert_eq!(de(&v, b2).sin_leer, 1);

        // el autor no ve comentarios: ni sin leer ni punto de partida
        let va = blogs_del_usuario(&db, autor, false).await.unwrap();
        assert_eq!(de(&va, b1).sin_leer, 0);
        assert_eq!(marcar_comentarios_leidos(&db, autor, b1).await.unwrap(), None);
        let filas: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM comment_reads WHERE user_id = ?").bind(autor).fetch_one(&db).await.unwrap();
        assert_eq!(filas, 0);

        // abrir los comentarios del blog uno los deja leídos; el dos sigue igual
        let antes = marcar_comentarios_leidos(&db, duenyo, b1).await.unwrap();
        assert!(antes.is_some());
        let v = blogs_del_usuario(&db, duenyo, false).await.unwrap();
        assert_eq!((de(&v, b1).sin_leer, de(&v, b1).pendientes), (0, 2), "lo pendiente sigue a la vista");
        assert_eq!(de(&v, b2).sin_leer, 1);

        // otro nuevo después: vuelve a contar; y marcar dos veces no retrocede
        insertar(&db, p1, "approved", "192.0.2.7", None).await;
        assert_eq!(de(&blogs_del_usuario(&db, duenyo, false).await.unwrap(), b1).sin_leer, 1);
        let visto = marcar_comentarios_leidos(&db, duenyo, b1).await.unwrap().unwrap();
        assert!(visto >= antes.unwrap());
        marcar_comentarios_leidos(&db, duenyo, b1).await.unwrap();
        assert_eq!(de(&blogs_del_usuario(&db, duenyo, false).await.unwrap(), b1).sin_leer, 0);

        sqlx::query("DELETE FROM blogs WHERE id IN (?, ?)").bind(b1).bind(b2).execute(&db).await.unwrap();
        sqlx::query("DELETE FROM users WHERE id IN (?, ?)").bind(duenyo).bind(autor).execute(&db).await.unwrap();
    }
}
