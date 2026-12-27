//! Servidor HTTP: el panel (dinámico) y, en desarrollo, también los blogs estáticos.

mod admin;
mod agentes;
mod bajas;
mod comments;
pub(crate) mod editar;
mod editor;
pub(crate) mod espacio;
pub mod estadisticas;
mod historial;
pub(crate) mod images;
mod importar;
mod medios;
pub mod lectores;
mod mcp;
mod oauth;
mod monitor;
mod panel;
mod plantillas;
mod spam;

use crate::auth::{self, Session, SESSION_COOKIE};
use crate::config::Config;
use anyhow::Result;
use axum::extract::{FromRequestParts, Request, State};
use axum::http::{header, request::Parts, HeaderMap, HeaderValue, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::Router;
use axum_extra::extract::cookie::CookieJar;
use minijinja::Environment;
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Clone)]
pub struct AppState {
    pub cfg: Arc<Config>,
    pub db: crate::db::Db,
    pub limiter: Arc<RateLimiter>,
}

pub async fn serve(cfg: Config, db: crate::db::Db) -> Result<()> {
    // al publicar desde el panel se avisa al hub WebSub (ver feeds.rs)
    crate::feeds::AVISAR_HUB.store(cfg.websub_avisar, std::sync::atomic::Ordering::Relaxed);
    // el logo del panel lleva a la portada pública (www), sacada de la configuración
    let _ = WWW_URL.set(format!("{}/", cfg.blog_url("www")));
    let _ = BLOGS_URL.set((cfg.scheme.clone(), cfg.base_domain.clone()));
    let state = AppState { cfg: Arc::new(cfg.clone()), db, limiter: Arc::new(RateLimiter::default()) };
    let panel = Router::new()
        .route("/", get(panel::home))
        .route("/entrar", get(panel::login_form).post(panel::login))
        .route("/salir", post(panel::logout))
        .route("/registro", get(panel::register_form).post(panel::register))
        .route("/verificar", get(panel::verify_email))
        .route("/verificar/reenviar", post(panel::resend_verification))
        .route("/recuperar", get(panel::forgot_form).post(panel::forgot))
        .route("/restablecer", get(panel::reset_form).post(panel::reset))
        .route("/baja", get(bajas::form).post(bajas::baja))
        .route("/cuenta", get(panel::account_form).post(panel::account))
        .route("/blogs/nuevo", get(panel::new_blog_form).post(panel::new_blog))
        .route("/b/{blog}", get(panel::blog_home))
        .route("/b/{blog}/entradas/mas", get(panel::mas_entradas))
        .route("/b/{blog}/post/nuevo", get(panel::new_post_form).post(panel::save_new_post))
        .route("/b/{blog}/post/{id}", get(panel::edit_post_form).post(panel::save_post))
        .route("/b/{blog}/post/{id}/borrar", post(panel::delete_post))
        .route("/b/{blog}/aspecto", get(panel::appearance_form).post(panel::appearance))
        .route("/b/{blog}/aspecto/vista", post(editor::aspecto))
        .route("/b/{blog}/borrador/{nombre}/vista", get(editor::vista))
        .route("/b/{blog}/borrador/{nombre}/vista/", get(editor::vista))
        .route("/b/{blog}/borrador/{nombre}/vista/{*ruta}", get(editor::vista_ruta))
        .route("/b/{blog}/plantillas/{id}/vista", post(editor::plantilla).layer(axum::extract::DefaultBodyLimit::max(3 * 1024 * 1024)))
        .route("/b/{blog}/diseno", post(plantillas::diseno))
        .route("/b/{blog}/historial", get(historial::lista))
        .route("/b/{blog}/historial/{id}/vista", get(historial::vista))
        .route("/b/{blog}/historial/{id}/vista/", get(historial::vista))
        .route("/b/{blog}/historial/{id}/vista/{*ruta}", get(historial::vista_ruta))
        .route("/b/{blog}/historial/{id}/volver", post(historial::volver))
        .route("/b/{blog}/plantillas", get(plantillas::lista).post(plantillas::accion))
        .route("/b/{blog}/plantillas/{id}", post(plantillas::guardar).layer(axum::extract::DefaultBodyLimit::max(3 * 1024 * 1024)))
        .route("/b/{blog}/ajustes", get(panel::settings_form).post(panel::settings))
        .route("/b/{blog}/categorias/{id}/{accion}", post(panel::categoria))
        .route("/b/{blog}/miembros", post(panel::add_member))
        .route("/b/{blog}/miembros/{uid}/quitar", post(panel::remove_member))
        .route("/b/{blog}/borrar", post(panel::delete_blog))
        .route("/b/{blog}/agentes", get(agentes::lista).post(agentes::crear))
        .route("/b/{blog}/agentes/{id}/revocar", post(agentes::revocar))
        // «Conecta tu IA» sin blog elegido (botón de la portada del panel)
        .route("/ia", get(agentes::ia))
        .route("/ia/{id}/revocar", post(agentes::revocar_todos))
        // servidor MCP para los agentes de IA (las imágenes llegan en base64: hasta ~14 MB)
        // OAuth 2.1 para conectar agentes sin copiar tokens (claude.ai, ChatGPT...)
        .route("/.well-known/oauth-protected-resource", get(oauth::recurso_protegido).options(oauth::preflight))
        .route("/.well-known/oauth-protected-resource/mcp", get(oauth::recurso_protegido).options(oauth::preflight))
        .route("/.well-known/oauth-authorization-server", get(oauth::servidor).options(oauth::preflight))
        .route("/.well-known/openid-configuration", get(oauth::servidor).options(oauth::preflight))
        .route("/oauth/registro", post(oauth::registro).options(oauth::preflight))
        .route("/oauth/autorizar", get(oauth::autorizar).post(oauth::decidir))
        .route("/oauth/token", post(oauth::token).options(oauth::preflight))
        .route("/mcp", get(mcp::get_mcp).post(mcp::mcp).layer(axum::extract::DefaultBodyLimit::max(16 * 1024 * 1024)))
        .route("/mcp/subir/{enlace}", post(mcp::subir_con_enlace).put(mcp::subir_con_enlace).layer(axum::extract::DefaultBodyLimit::max(crate::media::MAX_UPLOAD)))
        .route("/mcp/subir/{enlace}/{nombre}", post(mcp::subir_con_enlace_y_nombre).put(mcp::subir_con_enlace_y_nombre).layer(axum::extract::DefaultBodyLimit::max(crate::media::MAX_UPLOAD)))
        .route("/b/{blog}/comentarios", get(panel::comments_list))
        .route("/b/{blog}/comentarios/mas", get(panel::mas_comentarios))
        .route("/b/{blog}/comentarios/{id}/{accion}", post(panel::moderate_comment))
        .route("/b/{blog}/imagenes", get(images::list).post(images::upload).layer(axum::extract::DefaultBodyLimit::max(crate::media::MAX_UPLOAD + 64 * 1024)))
        .route("/b/{blog}/imagenes/mas", get(images::mas))
        .route("/b/{blog}/imagenes/{id}/borrar", post(images::delete))
        .route("/b/{blog}/medios/trozo", post(medios::trozo).layer(axum::extract::DefaultBodyLimit::max(medios::MAX_TROZO + 1024)))
        .route("/b/{blog}/medios/listo", post(medios::listo))
        .route("/b/{blog}/medios/{id}/estado", get(medios::estado))
        .route("/b/{blog}/importar", get(importar::inicio))
        .route("/b/{blog}/importar/{red}", get(importar::pagina))
        .route("/b/{blog}/importar/{red}/subir", post(importar::subir).layer(axum::extract::DefaultBodyLimit::disable()))
        .route("/b/{blog}/importar/{red}/importar", post(importar::importar))
        .route("/b/{blog}/importar/{red}/cancelar", post(importar::cancelar))
        .route("/b/{blog}/importar/{red}/ficheros", get(importar::ficheros))
        .route("/b/{blog}/importar/{red}/trozo", post(importar::trozo).layer(axum::extract::DefaultBodyLimit::max(importar::MAX_TROZO + 1024)))
        .route("/b/{blog}/importar/{red}/listo", post(importar::listo))
        .route("/b/{blog}/importar/{red}/miniatura/{parte}/{indice}", get(importar::miniatura))
        .route("/admin", get(admin::blogs))
        .route("/admin/usuarios", get(admin::usuarios))
        .route("/admin/monitor", get(monitor::monitor))
        .route("/admin/actividad", get(monitor::actividad))
        .route("/admin/monitor/recalcular", post(monitor::recalcular))
        .route("/admin/programadas", post(admin::publicar_programadas))
        .route("/admin/blogs/{blog}/aprobar", post(spam::aprobar))
        .route("/admin/blogs/{blog}/spam", post(spam::borrar))
        .route("/admin/blogs/{blog}/archivar", post(admin::archivar))
        .route("/admin/espacio", get(espacio::pagina))
        .route("/admin/espacio/recalcular", post(espacio::recalcular))
        .route("/b/{blog}/estadisticas", get(estadisticas::estadisticas))
        .route("/admin/usuarios/{id}/enlace", post(admin::enlace_clave))
        .route("/comentar/{post_id}", get(comments::form).post(comments::submit))
        .route("/comentar/{post_id}/token", get(comments::token))
        // compatibilidad con los formularios de las plantillas de Movable Type
        .route("/mt-comments.cgi", get(comments::mt_comments_get).post(comments::mt_submit))
        .route("/mt-search.cgi", get(comments::mt_search))
        .route("/static/panel.css", get(|| async { static_file("text/css", include_str!("../../templates/panel/panel.css")) }))
        .route("/static/comentar.js", get(|| async { static_file("application/javascript", include_str!("../../templates/panel/comentar.js")) }))
        .route("/static/editor.js", get(|| async { static_file("application/javascript", include_str!("../../templates/panel/editor.js")) }))
        .route("/static/fecha.js", get(|| async { static_file("application/javascript", include_str!("../../templates/panel/fecha.js")) }))
        .route("/static/lista.js", get(|| async { static_file("application/javascript", include_str!("../../templates/panel/lista.js")) }))
        .route("/static/fuentes.css", get(|| async { static_file("text/css", fuentes_css()) }))
        .route("/static/marca-claro.png", get(|| async { imagen_estatica(include_bytes!("../../templates/panel/marca-claro.png")) }))
        .route("/static/marca-oscuro.png", get(|| async { imagen_estatica(include_bytes!("../../templates/panel/marca-oscuro.png")) }))
        .route("/static/fuentes/{fichero}", get(fuente))
        .route("/static/importar.js", get(|| async { static_file("application/javascript", include_str!("../../templates/panel/importar.js")) }))
        .route("/static/lectores.js", get(|| async { static_file("application/javascript", lectores::JS) }))
        // en los blogs, <blog>.zonalibre.org/_lectores.json (Apache lo pasa aquí)
        .route("/_lectores/{blog}", get(lectores::lectores))
        // «Editar / Borrar» en las páginas de los blogs (ver editar.rs)
        .route("/static/editar.js", get(|| async { static_file("application/javascript", editar::JS) }))
        .route("/api/puedo-editar", get(editar::puedo_editar))
        .route("/api/borrar-entrada", post(editar::borrar))
        .route("/static/scroll-continuo.js", get(|| async { static_file("application/javascript", crate::generator::SCROLL_JS) }))
        .route("/static/conecta.js", get(|| async { static_file("application/javascript", include_str!("../../templates/panel/conecta.js")) }))
        .route("/static/conecta-tu-ia.vtt", get(|| async { static_file("text/vtt; charset=utf-8", include_str!("../../templates/panel/conecta-tu-ia.vtt")) }))
        .route("/static/aspecto.js", get(|| async { static_file("application/javascript", include_str!("../../templates/panel/aspecto.js")) }))
        .layer(axum::extract::DefaultBodyLimit::max(2 * 1024 * 1024));

    // Cloudflare: purgas de la caché al regenerar (ver cdn.rs). Al arrancar (tras desplegar),
    // fuera la copia de los estáticos del panel que no llevan versión.
    crate::cdn::arrancar();
    crate::cdn::host_cambiado(&cfg.panel_host());

    // espacio en disco: aviso a los administradores y lo que ocupa cada blog (ver espacio.rs)
    espacio::arrancar(state.clone());
    // el monitor se sirve de una copia que se calcula cada 5 minutos (ver monitor.rs)
    monitor::arrancar(state.clone());
    // blogs en cuarentena que ya cumplen: fuera de ella solos (ver cuarentena.rs)
    crate::cuarentena::arrancar(state.cfg.clone(), state.db.clone());
    crate::enlaces::arrancar(state.cfg.clone(), state.db.clone());
    // entradas programadas a las que ya les llegó la hora: se publican solas (ver programadas.rs)
    crate::programadas::arrancar(state.cfg.clone(), state.db.clone());
    // vídeos del editor que se quedaron a medio preparar (ver medios.rs)
    medios::arrancar(state.clone());

    let app = Router::new()
        .merge(panel)
        .layer(axum::middleware::from_fn_with_state(state.clone(), host_router))
        .with_state(state.clone());

    let listener = tokio::net::TcpListener::bind(&cfg.bind).await?;
    tracing::info!("panel en {} (escuchando en {})", cfg.panel_url, cfg.bind);
    if cfg.dev {
        tracing::info!("modo desarrollo: los blogs se sirven en {}://<nombre>.{}", cfg.scheme, cfg.base_domain);
    }
    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await?;
    Ok(())
}

/// @font-face de todas las tipografías propias, para ver cómo es cada una en el editor de aspecto
fn fuentes_css() -> &'static str {
    static CSS: OnceLock<String> = OnceLock::new();
    CSS.get_or_init(|| {
        let ids: Vec<&str> = crate::themes::FICHEROS.iter().map(|f| f.0).collect();
        crate::themes::css_fuentes(&ids, "/static/fuentes/")
    })
}

/// GET /static/fuentes/{fichero}: las tipografías, para el editor y las vistas previas
async fn fuente(axum::extract::Path(fichero): axum::extract::Path<String>) -> Response {
    match crate::themes::fuente_bytes(&fichero) {
        Some(b) => ([(header::CONTENT_TYPE, "font/woff2"), (header::CACHE_CONTROL, "public, max-age=31536000, immutable")], b).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Una imagen PNG que va dentro del binario (la marca del panel)
fn imagen_estatica(b: &'static [u8]) -> Response {
    ([(header::CONTENT_TYPE, "image/png"), (header::CACHE_CONTROL, "public, max-age=86400")], b).into_response()
}

fn static_file(ct: &'static str, body: &'static str) -> Response {
    ([(header::CONTENT_TYPE, ct), (header::CACHE_CONTROL, "public, max-age=3600")], body).into_response()
}

/// Enruta por cabecera Host: el panel va a las rutas de arriba; en desarrollo,
/// <blog>.<dominio> sirve los ficheros generados. En producción eso lo hace Apache.
async fn host_router(State(st): State<AppState>, req: Request, next: axum::middleware::Next) -> Response {
    let host = req.headers().get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("").to_lowercase();
    if host == st.cfg.panel_host() || !st.cfg.dev {
        // estáticos con versión (?v=asset_v, que sale de su contenido, ver panel_env): cambian de URL al
        // cambiar, se pueden guardar para siempre
        const CON_VERSION: [&str; 9] = ["/static/panel.css", "/static/lista.js", "/static/editor.js", "/static/fecha.js", "/static/comentar.js", "/static/aspecto.js", "/static/importar.js", "/static/conecta.js", "/static/conecta-tu-ia.vtt"];
        let versionado = CON_VERSION.contains(&req.uri().path()) && req.uri().query().is_some_and(|q| q.split('&').any(|p| p.starts_with("v=")));
        let mut res = next.run(req).await;
        let ok = res.status().is_success();
        let h = res.headers_mut();
        // Caché (Cloudflare delante, ver cdn.rs): lo del panel depende de la sesión y no se guarda
        // nunca en ningún sitio, salvo lo que diga lo contrario (estáticos, tipografías...)
        if versionado && ok && h.get(header::CACHE_CONTROL).is_some_and(|v| v.as_bytes().starts_with(b"public")) {
            h.insert(header::CACHE_CONTROL, HeaderValue::from_static("public, max-age=31536000, immutable"));
        }
        if !h.contains_key(header::CACHE_CONTROL) {
            h.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
        }
        // las vistas previas del aspecto se ven dentro del panel (ponen SAMEORIGIN)
        if !h.contains_key("x-frame-options") {
            h.insert("x-frame-options", "DENY".parse().unwrap());
        }
        h.insert("x-content-type-options", "nosniff".parse().unwrap());
        h.insert("referrer-policy", "same-origin".parse().unwrap());
        // las imágenes y los vídeos de los blogs se ven en el editor del panel.
        // form-action incluye los blogs: tras guardar desde «Editar» en el blog (o comentar) el panel
        // redirige a la entrada, y los navegadores aplican form-action también a esa redirección; con
        // solo 'self' la entrada se guardaba pero la página se quedaba en «Guardando…» sin avanzar.
        let csp = format!(
            "default-src 'self'; img-src 'self' https: data: {0}://*.{1}; media-src 'self' https: {0}://*.{1}; frame-src 'self' https://www.youtube-nocookie.com https://player.vimeo.com; style-src 'self' 'unsafe-inline'; frame-ancestors 'none'; form-action 'self' {0}://*.{1}",
            st.cfg.scheme, st.cfg.base_domain
        );
        // la pantalla de autorización OAuth pone la suya (form-action con el destino del cliente)
        if !h.contains_key("content-security-policy") {
            h.insert("content-security-policy", csp.parse().unwrap());
        }
        return res;
    }
    let suffix = format!(".{}", st.cfg.base_domain);
    match host.strip_suffix(&suffix) {
        Some(name) if !name.is_empty() && req.uri().path() == "/_lectores.json" => lectores::responder(&st, name).await,
        Some(name) if !name.is_empty() => serve_blog_file(&st.cfg, name, req.uri().path()).await,
        _ => (StatusCode::NOT_FOUND, "host desconocido").into_response(),
    }
}

/// Solo desarrollo: sirve <sites_dir>/<blog>/<ruta>.
async fn serve_blog_file(cfg: &Config, blog: &str, path: &str) -> Response {
    use std::path::Component;
    let root = cfg.sites_dir.join(blog);
    let mut rel = path.trim_start_matches('/').to_string();
    if rel.is_empty() || rel.ends_with('/') {
        rel.push_str("index.html");
    }
    let rel_path = std::path::Path::new(&rel);
    if blog.contains('/') || blog.contains("..") || rel_path.components().any(|c| !matches!(c, Component::Normal(_))) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    // mismas reglas que Apache: blog borrado o entrada borrada -> 410
    if root.join(".borrado").exists() || root.join(".borrados").join(rel_path).is_file() || rel.starts_with('.') || rel.contains("/.") {
        return (StatusCode::GONE, "Esta página ya no existe.").into_response();
    }
    let mut file = root.join(rel_path);
    if file.is_dir() {
        file = file.join("index.html");
    }
    // feeds: los mismos tipos que da Apache (deploy/apache-zonalibre-blogs-nuevos.conf)
    let nombre = file.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let ct = match file.extension().and_then(|e| e.to_str()) {
        _ if nombre == "feed.xml" || nombre == "atom.xml" => "application/atom+xml; charset=utf-8",
        _ if nombre == "index.xml" || nombre == "index.rdf" => "application/rss+xml; charset=utf-8",
        Some("html") | Some("htm") | Some("php") | Some("shtml") => "text/html; charset=utf-8",
        Some("css") => "text/css",
        Some("xml") => "application/xml",
        Some("js") => "application/javascript",
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("woff2") => "font/woff2",
        _ => "application/octet-stream",
    };
    match tokio::fs::read(&file).await {
        Ok(b) => ([(header::CONTENT_TYPE, ct.to_string()), (header::CONTENT_SECURITY_POLICY, crate::nuevas::csp(&cfg.panel_url, root.join(".con-js").exists()))], b).into_response(),
        Err(_) => match tokio::fs::read(root.join("404.html")).await {
            Ok(b) => (StatusCode::NOT_FOUND, [(header::CONTENT_TYPE, "text/html; charset=utf-8")], b).into_response(),
            Err(_) => (StatusCode::NOT_FOUND, "no encontrado").into_response(),
        },
    }
}

// ---------- plantillas del panel ----------

/// Portada pública (www); se fija al arrancar el servidor.
static WWW_URL: OnceLock<String> = OnceLock::new();
/// Esquema y dominio base de los blogs (`https`, `zonalibre.org`), para `url_del_blog()` en las plantillas.
static BLOGS_URL: OnceLock<(String, String)> = OnceLock::new();

pub fn panel_env() -> &'static Environment<'static> {
    static ENV: OnceLock<Environment<'static>> = OnceLock::new();
    ENV.get_or_init(|| {
        let mut e = Environment::new();
        e.set_formatter(crate::render::template_formatter);
        // en formularios vacíos `form.x` no debe romper la página
        e.set_undefined_behavior(minijinja::UndefinedBehavior::Chainable);
        // versión de los ficheros estáticos: cambia cuando cambia su contenido (evita cachés viejas)
        let v = crate::auth::sha(concat!(include_str!("../../templates/panel/panel.css"), include_str!("../../templates/panel/editor.js"), include_str!("../../templates/panel/fecha.js"), include_str!("../../templates/panel/lista.js"), include_str!("../../templates/panel/comentar.js"), include_str!("../../templates/panel/aspecto.js"), include_str!("../../templates/panel/importar.js"), include_str!("../../templates/panel/conecta.js"), include_str!("../../templates/panel/conecta-tu-ia.vtt")));
        e.add_global("asset_v", v[..10].to_string());
        e.add_global("www_url", WWW_URL.get().cloned().unwrap_or_else(|| "https://www.zonalibre.org/".into()));
        // dirección pública de un blog (la usa la barra de pestañas, pestanas.html)
        e.add_function("url_del_blog", |name: String| {
            let (esquema, dominio) = BLOGS_URL.get().cloned().unwrap_or_else(|| ("https".into(), "zonalibre.org".into()));
            format!("{esquema}://{name}.{dominio}")
        });
        // aviso de disco casi lleno, arriba del panel para los administradores (layout.html)
        e.add_function("aviso_disco", || espacio::aviso_admin().unwrap_or_default());
        macro_rules! t {
            ($($n:literal),*) => { $( e.add_template($n, include_str!(concat!("../../templates/panel/", $n))).unwrap(); )* };
        }
        t!(
            "layout.html", "pestanas.html", "home.html", "login.html", "register.html", "message.html", "forgot.html",
            "reset.html", "account.html", "new_blog.html", "blog_home.html", "entradas_filas.html", "imagenes_items.html", "comentarios_items.html", "post_form.html",
            "appearance.html", "settings.html", "comments.html", "images.html", "importar.html", "importar_inicio.html", "importar_ayuda.html",
            "admin_blogs.html", "admin_users.html", "plantillas.html", "monitor.html", "actividad.html", "comentar.html", "agentes.html", "conecta_ia.html", "ia.html", "oauth.html", "estadisticas.html", "historial.html", "baja.html", "espacio.html", "lugares.html"
        );
        e
    })
}

pub fn page(name: &str, ctx: minijinja::Value) -> Result<Response, AppError> {
    let html = panel_env().get_template(name)?.render(ctx)?;
    Ok(Html(html).into_response())
}

// ---------- errores ----------

pub enum AppError {
    Internal(anyhow::Error),
    NotFound,
    Forbidden,
    BadRequest(String),
    TooMany,
}

impl<E: Into<anyhow::Error>> From<E> for AppError {
    fn from(e: E) -> Self {
        AppError::Internal(e.into())
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (code, msg) = match self {
            AppError::Internal(e) => {
                tracing::error!("error interno: {e:#}");
                (StatusCode::INTERNAL_SERVER_ERROR, "Algo ha fallado. Vuelve a intentarlo.".to_string())
            }
            AppError::NotFound => (StatusCode::NOT_FOUND, "No encontrado.".into()),
            AppError::Forbidden => (StatusCode::FORBIDDEN, "No tienes permiso para hacer esto.".into()),
            AppError::BadRequest(m) => (StatusCode::BAD_REQUEST, m),
            AppError::TooMany => (StatusCode::TOO_MANY_REQUESTS, "Demasiados intentos. Espera unos minutos.".into()),
        };
        let body = panel_env()
            .get_template("message.html")
            .and_then(|t| t.render(minijinja::context! { title => "Ups", message => msg }))
            .unwrap_or_else(|_| "Error".into());
        (code, Html(body)).into_response()
    }
}

// ---------- sesión ----------

/// Extractor: usuario con sesión iniciada (si no, redirige a /entrar).
pub struct Auth(pub Session);

impl FromRequestParts<AppState> for Auth {
    type Rejection = Response;
    async fn from_request_parts(parts: &mut Parts, st: &AppState) -> Result<Self, Self::Rejection> {
        match MaybeAuth::from_request_parts(parts, st).await? {
            MaybeAuth(Some(s)) => Ok(Auth(s)),
            MaybeAuth(None) => Err(Redirect::to("/entrar").into_response()),
        }
    }
}

pub struct MaybeAuth(pub Option<Session>);

impl FromRequestParts<AppState> for MaybeAuth {
    type Rejection = Response;
    async fn from_request_parts(parts: &mut Parts, st: &AppState) -> Result<Self, Self::Rejection> {
        let jar = CookieJar::from_headers(&parts.headers);
        let Some(tok) = jar.get(SESSION_COOKIE).map(|c| c.value().to_string()) else { return Ok(MaybeAuth(None)) };
        match auth::load_session(&st.db, &tok).await {
            Ok(s) => Ok(MaybeAuth(s)),
            Err(e) => Err(AppError::from(e).into_response()),
        }
    }
}

/// Comprueba el token CSRF del formulario y, si viene, que Origin sea el panel.
/// Imprescindible: los blogs son subdominios del mismo sitio, así que el navegador
/// enviaría la cookie del panel en un POST que saliera de una página de blog.
pub fn check_csrf(st: &AppState, s: &Session, headers: &HeaderMap, token: &str) -> Result<(), AppError> {
    if let Some(origin) = headers.get(header::ORIGIN).and_then(|o| o.to_str().ok()) {
        if origin.trim_end_matches('/') != st.cfg.panel_url.trim_end_matches('/') {
            return Err(AppError::Forbidden);
        }
    }
    if !auth::ct_eq(token, &s.csrf) {
        return Err(AppError::BadRequest("El formulario ha caducado. Recarga la página y vuelve a intentarlo.".into()));
    }
    Ok(())
}

/// Para formularios sin sesión (login, registro): basta con que Origin, si viene, sea el panel.
pub fn check_origin(st: &AppState, headers: &HeaderMap) -> Result<(), AppError> {
    if let Some(origin) = headers.get(header::ORIGIN).and_then(|o| o.to_str().ok()) {
        if origin.trim_end_matches('/') != st.cfg.panel_url.trim_end_matches('/') {
            return Err(AppError::Forbidden);
        }
    }
    Ok(())
}

pub fn client_ip(st: &AppState, headers: &HeaderMap, addr: SocketAddr) -> IpAddr {
    if st.cfg.trust_proxy && addr.ip().is_loopback() {
        if let Some(ip) = headers
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(',').next_back())
            .and_then(|v| v.trim().parse().ok())
        {
            return ip;
        }
    }
    addr.ip()
}

// ---------- límite de intentos ----------

#[derive(Default)]
pub struct RateLimiter {
    hits: Mutex<HashMap<(String, IpAddr), Vec<Instant>>>,
}

impl RateLimiter {
    /// true si se permite; como mucho `max` intentos de `kind` por IP en `window`.
    pub fn allow(&self, kind: &str, ip: IpAddr, max: usize, window: Duration) -> bool {
        let mut m = self.hits.lock().unwrap();
        let now = Instant::now();
        if m.len() > 50_000 {
            m.retain(|_, v| v.last().is_some_and(|t| now.duration_since(*t) < Duration::from_secs(3600)));
        }
        let v = m.entry((kind.to_string(), ip)).or_default();
        v.retain(|t| now.duration_since(*t) < window);
        if v.len() >= max {
            return false;
        }
        v.push(now);
        true
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn plantillas_del_panel_compilan() {
        // add_template hace unwrap: una plantilla rota saldría aquí y no en producción
        let e = super::panel_env();
        assert!(e.get_template("appearance.html").is_ok());
        // la comprobación del favicon en Aspecto (data URI o imagen del blog)
        let html = |f: &str| {
            e.render_str(r#"{% if settings.favicon and settings.favicon[:5] == "data:" %}data{% elif settings.favicon %}img{% else %}nada{% endif %}"#, minijinja::context! { settings => minijinja::context! { favicon => f } })
                .unwrap()
        };
        assert_eq!(html("data:image/png;base64,AAAA"), "data");
        assert_eq!(html("imagenes/2026/12/i.png"), "img");
        assert_eq!(html(""), "nada");
    }
}
