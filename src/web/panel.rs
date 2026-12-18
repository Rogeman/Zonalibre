//! Panel de los usuarios: cuenta, blogs, entradas, aspecto, comentarios.

use super::{check_csrf, check_origin, client_ip, page, AppError, AppState, Auth, MaybeAuth};
use crate::auth::{self, Session, SESSION_COOKIE, SESSION_DAYS};
use crate::db::{self, Blog, BlogWithRole, Post};
use minijinja::value::Serde;
use crate::generator;
use crate::mailer;
use crate::render;
use crate::themes::{self, Settings};
use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use minijinja::{context, Value};
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::time::Duration;

type R = Result<Response, AppError>;

#[derive(Deserialize, Default)]
pub struct Flash {
    #[serde(default)]
    ok: String,
}

pub(super) async fn my_blogs(st: &AppState, uid: i64) -> Result<Vec<BlogWithRole>, AppError> {
    Ok(db::blogs_del_usuario(&st.db, uid, false).await?)
}

/// Contexto común de todas las páginas del panel con sesión.
pub(super) async fn base(st: &AppState, s: &Session) -> Result<Value, AppError> {
    base_con(st, s, false).await
}

/// Como `base`; con `totales`, los blogs llevan también su total de comentarios (Mis blogs).
async fn base_con(st: &AppState, s: &Session, totales: bool) -> Result<Value, AppError> {
    Ok(context! {
        user => Serde(&s.user),
        csrf => &s.csrf,
        blogs => Serde(db::blogs_del_usuario(&st.db, s.user.id, totales).await?),
        base_domain => &st.cfg.base_domain,
        scheme => &st.cfg.scheme,
    })
}

/// Blog al que el usuario tiene acceso, con su rol ("owner" / "author").
pub(super) async fn access(st: &AppState, s: &Session, name: &str) -> Result<(Blog, String), AppError> {
    let blog = db::blog_by_name(&st.db, name).await?.ok_or(AppError::NotFound)?;
    let role = match db::role_in_blog(&st.db, s.user.id, blog.id).await? {
        Some(r) => r,
        None if s.user.is_admin => "owner".into(),
        None => return Err(AppError::Forbidden),
    };
    Ok((blog, role))
}

pub(super) async fn owner_access(st: &AppState, s: &Session, name: &str) -> Result<Blog, AppError> {
    let (b, role) = access(st, s, name).await?;
    if role != "owner" {
        return Err(AppError::Forbidden);
    }
    Ok(b)
}

pub(super) async fn rebuild(st: &AppState, blog_id: i64) -> Result<(), AppError> {
    generator::build_blog(&st.cfg, &st.db, blog_id).await?;
    Ok(())
}

/// Tras cambiar entradas o comentarios: solo lo que cambió del blog (ver `generator::actualizar_blog`)
pub(super) async fn actualizar(st: &AppState, blog_id: i64) -> Result<(), AppError> {
    generator::actualizar_blog(&st.cfg, &st.db, blog_id).await?;
    Ok(())
}

fn session_cookie(st: &AppState, token: String) -> Cookie<'static> {
    // Sin Domain: la cookie es solo de panel.zonalibre.org, los blogs no la ven.
    Cookie::build((SESSION_COOKIE, token))
        .path("/")
        .http_only(true)
        .secure(!st.cfg.dev)
        .same_site(SameSite::Lax)
        .max_age(time_days(SESSION_DAYS))
        .build()
}

fn time_days(d: i64) -> time::Duration {
    time::Duration::days(d)
}

// ===================== inicio, login, registro =====================

pub async fn home(State(st): State<AppState>, MaybeAuth(s): MaybeAuth, Query(f): Query<Flash>) -> R {
    let Some(s) = s else { return Ok(Redirect::to("/entrar").into_response()) };
    page("home.html", context! { ok => f.ok, ..base_con(&st, &s, true).await? })
}

#[derive(Deserialize, Default)]
pub struct SiguienteQ {
    #[serde(default)]
    siguiente: String,
}

/// Solo rutas del propio panel (p. ej. volver a /oauth/autorizar tras entrar)
fn siguiente_seguro(s: &str) -> &str {
    if s.starts_with('/') && !s.starts_with("//") && !s.contains('\\') && !s.contains("://") { s } else { "/" }
}

pub async fn login_form(MaybeAuth(s): MaybeAuth, Query(q): Query<SiguienteQ>) -> R {
    let sig = siguiente_seguro(&q.siguiente).to_string();
    if s.is_some() {
        return Ok(Redirect::to(&sig).into_response());
    }
    page("login.html", context! { siguiente => sig })
}

#[derive(Deserialize)]
pub struct LoginForm {
    usuario: String,
    password: String,
    #[serde(default)]
    siguiente: String,
}

pub async fn login(
    State(st): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    jar: CookieJar,
    Form(f): Form<LoginForm>,
) -> R {
    check_origin(&st, &headers)?;
    let ip = client_ip(&st, &headers, addr);
    if !st.limiter.allow("login", ip, 10, Duration::from_secs(600)) {
        return Err(AppError::TooMany);
    }
    let user = sqlx::query_as::<_, db::User>(sqlx::AssertSqlSafe(format!(
        "SELECT {} FROM users WHERE (username = ? OR email = ?) AND disabled = 0",
        db::USER_COLS
    )))
    .bind(f.usuario.trim())
    .bind(f.usuario.trim())
    .fetch_optional(&st.db)
    .await?;
    let ok = match &user {
        Some(u) => auth::verify_password(&f.password, &u.password_hash),
        None => {
            // mismo coste aunque el usuario no exista
            let _ = auth::verify_password(&f.password, "$argon2id$v=19$m=19456,t=2,p=1$c2FsdHNhbHRzYWx0$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA");
            false
        }
    };
    if !ok {
        crate::actividad::registrar_ip(&st.db, "login_fallido", None, None, &f.usuario, Some(&ip.to_string())).await;
        return page("login.html", context! { error => "Usuario o contraseña incorrectos.", usuario => f.usuario, siguiente => siguiente_seguro(&f.siguiente) });
    }
    let user = user.unwrap();
    crate::actividad::registrar_ip(&st.db, "login", Some(user.id), None, "", Some(&ip.to_string())).await;
    let token = auth::create_session(&st.db, user.id).await?;
    Ok((jar.add(session_cookie(&st, token)), Redirect::to(siguiente_seguro(&f.siguiente))).into_response())
}

#[derive(Deserialize)]
pub struct CsrfOnly {
    pub csrf: String,
}

pub async fn logout(State(st): State<AppState>, Auth(s): Auth, headers: HeaderMap, jar: CookieJar, Form(f): Form<CsrfOnly>) -> R {
    check_csrf(&st, &s, &headers, &f.csrf)?;
    auth::delete_session(&st.db, &s.token_hash).await?;
    Ok((jar.remove(Cookie::build(SESSION_COOKIE).path("/").build()), Redirect::to("/entrar")).into_response())
}

/// Token antispam para un formulario del panel sin sesión (ver antispam.rs)
fn token_formulario(st: &AppState, headers: &HeaderMap, addr: SocketAddr, form: i64) -> String {
    let ip = client_ip(st, headers, addr);
    let ahora = chrono::Utc::now().timestamp();
    crate::antispam::token(&st.cfg.ip_key, form, ahora, &crate::geo::huella(&ip.to_string()).hash)
}

/// Página con formulario antispam: que no se guarde en caché (cada token vale una vez)
fn pagina_antispam(tpl: &str, ctx: Value) -> R {
    let mut res = page(tpl, ctx)?;
    res.headers_mut().insert(axum::http::header::CACHE_CONTROL, axum::http::HeaderValue::from_static("no-store"));
    Ok(res)
}

/// Página con Cloudflare Turnstile (si está configurado): la CSP deja cargar su script y su marco.
fn con_turnstile(st: &AppState, mut res: Response) -> Response {
    if st.cfg.turnstile() {
        let csp = format!(
            "default-src 'self'; script-src 'self' https://challenges.cloudflare.com; frame-src 'self' https://challenges.cloudflare.com; connect-src 'self' https://challenges.cloudflare.com; img-src 'self' https: data: {}://*.{}; style-src 'self' 'unsafe-inline'; frame-ancestors 'none'; form-action 'self'",
            st.cfg.scheme, st.cfg.base_domain
        );
        if let Ok(v) = csp.parse() {
            res.headers_mut().insert(axum::http::header::CONTENT_SECURITY_POLICY, v);
        }
    }
    res
}

/// Clave pública de Turnstile para las plantillas (vacía: desactivado)
fn turnstile_site(st: &AppState) -> String {
    if st.cfg.turnstile() { st.cfg.turnstile_site.clone() } else { String::new() }
}

/// Altas desde una IP (su huella) en las últimas 24 horas: `kind` es «registro» o «blog_creado»
async fn altas_hoy(st: &AppState, kind: &str, ip: std::net::IpAddr) -> Result<i64, AppError> {
    let h = crate::geo::huella(&ip.to_string()).hash;
    if h.is_empty() {
        return Ok(0);
    }
    // lo que hacen los administradores no cuenta
    Ok(sqlx::query_scalar(
        "SELECT COUNT(*) FROM events e WHERE e.kind = ? AND e.ip_hash = ? AND e.created_at > ?
           AND NOT EXISTS (SELECT 1 FROM users u WHERE u.id = e.user_id AND u.is_admin = 1)",
    )
        .bind(kind)
        .bind(h)
        .bind(db::now() - chrono::Duration::hours(24))
        .fetch_one(&st.db)
        .await?)
}

/// Cuentas nuevas desde una misma IP en 24 horas; también blogs nuevos (salvo administradores)
pub const ALTAS_POR_IP_DIA: i64 = 3;

/// Comprueba el antispam de un formulario del panel y gasta su token. Devuelve el mensaje
/// para quien lo envía si se rechaza (y lo cuenta en el monitor como «{prefijo}_{motivo}»).
async fn antispam_formulario(st: &AppState, ip: std::net::IpAddr, form: i64, prefijo: &str, token: &str, pow: &str) -> Result<Option<&'static str>, AppError> {
    use crate::antispam::{verificar, Rechazo};
    let huella = crate::geo::huella(&ip.to_string());
    let nonce = match verificar(&st.cfg.ip_key, token, pow, form, chrono::Utc::now().timestamp(), &huella.hash) {
        Ok(n) => n,
        Err(r) => {
            super::comments::rechazado(st, &format!("{prefijo}_{}", r.clave())).await;
            return Ok(Some(match r {
                Rechazo::Rapido => "Has enviado el formulario demasiado deprisa. Espera unos segundos y vuelve a enviarlo.",
                Rechazo::Trabajo => "Tu navegador no ha terminado de preparar el envío (hace falta JavaScript). Espera un momento y vuelve a enviarlo.",
                _ => "El formulario ha caducado o no es válido. Vuelve a enviarlo desde aquí.",
            }));
        }
    };
    let nuevo = sqlx::query("INSERT IGNORE INTO comment_tokens (nonce, used_at) VALUES (?, ?)").bind(&nonce).bind(db::now()).execute(&st.db).await?;
    if nuevo.rows_affected() == 0 {
        super::comments::rechazado(st, &format!("{prefijo}_repetido")).await;
        return Ok(Some("Este formulario ya se envió. Vuelve a enviarlo desde aquí."));
    }
    Ok(None)
}

pub async fn register_form(State(st): State<AppState>, ConnectInfo(addr): ConnectInfo<SocketAddr>, headers: HeaderMap, MaybeAuth(s): MaybeAuth) -> R {
    if s.is_some() {
        return Ok(Redirect::to("/").into_response());
    }
    let token = token_formulario(&st, &headers, addr, crate::antispam::FORM_REGISTRO);
    Ok(con_turnstile(&st, pagina_antispam("register.html", context! { token => token, bits => crate::antispam::POW_BITS, turnstile => turnstile_site(&st) })?))
}

#[derive(Deserialize, Serialize)]
pub struct RegisterForm {
    usuario: String,
    email: String,
    nombre: String,
    password: String,
    #[serde(default)]
    sitio: String, // trampa para bots
    #[serde(default, skip_serializing)]
    token: String,
    #[serde(default, skip_serializing)]
    pow: String,
    #[serde(default, rename = "cf-turnstile-response", skip_serializing)]
    turnstile: String,
}

pub async fn register(
    State(st): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    jar: CookieJar,
    Form(f): Form<RegisterForm>,
) -> R {
    check_origin(&st, &headers)?;
    let ip = client_ip(&st, &headers, addr);
    if !f.sitio.is_empty() {
        super::comments::rechazado(&st, "registro_trampa").await;
        return Err(AppError::TooMany);
    }
    let err = |m: &str| {
        let token = token_formulario(&st, &headers, addr, crate::antispam::FORM_REGISTRO);
        Ok(con_turnstile(&st, pagina_antispam("register.html", context! { error => m, form => Serde(&f), token => token, bits => crate::antispam::POW_BITS, turnstile => turnstile_site(&st) })?))
    };
    if let Some(m) = antispam_formulario(&st, ip, crate::antispam::FORM_REGISTRO, "registro", &f.token, &f.pow).await? {
        return err(m);
    }
    if !st.limiter.allow("registro", ip, 5, Duration::from_secs(3600)) {
        return Err(AppError::TooMany);
    }
    if st.cfg.turnstile() && !crate::antispam::turnstile_ok(&st.cfg.turnstile_secret, &f.turnstile, &ip.to_string()).await {
        super::comments::rechazado(&st, "registro_turnstile").await;
        return err("No hemos podido comprobar que no eres un robot. Espera a que aparezca la marca verde y vuelve a enviarlo.");
    }
    // como mucho ALTAS_POR_IP_DIA cuentas al día desde la misma conexión (cuentan las que llegaron a crearse)
    if altas_hoy(&st, "registro", ip).await? >= ALTAS_POR_IP_DIA {
        super::comments::rechazado(&st, "registro_ip").await;
        return err("Desde tu conexión ya se han creado varias cuentas hoy. Vuelve a intentarlo mañana.");
    }
    let usuario = f.usuario.trim().to_string();
    let email = f.email.trim().to_lowercase();
    let nombre = f.nombre.trim().to_string();
    if crate::antispam::email_desechable(&email) {
        super::comments::rechazado(&st, "registro_desechable").await;
        return err("Ese email es de usar y tirar. Usa tu email de siempre: lo necesitas para recuperar la contraseña.");
    }
    if crate::cuarentena::email_vetado(&st.db, &email).await? {
        super::comments::rechazado(&st, "registro_vetado").await;
        return err("No se puede crear una cuenta con ese email.");
    }
    if let Err(m) = render::valid_username(&usuario) {
        return err(m);
    }
    if !email.contains('@') || email.len() > 120 || email.contains(char::is_whitespace) {
        return err("El email no parece válido.");
    }
    if f.password.chars().count() < 10 {
        return err("La contraseña debe tener al menos 10 caracteres.");
    }
    if nombre.is_empty() || nombre.chars().count() > 60 {
        return err("Pon un nombre para mostrar (máximo 60 caracteres).");
    }
    // Una cuenta nueva que nunca confirmó su email no bloquea ese email (ni el nombre de usuario)
    // para siempre: pasado el plazo del enlace de confirmación (y sin otro reenviado que siga vigente)
    // se borra y se puede registrar otra vez.
    // Nunca las importadas de Movable Type (siguen sin confirmar hasta que su dueño recupera la
    // contraseña), ni las que ya están en algún blog.
    let liberadas = sqlx::query(
        "DELETE FROM users WHERE (username = ? OR email = ?) AND email_verified = 0 AND legacy_mt_id IS NULL
           AND is_admin = 0 AND created_at < ? AND NOT EXISTS (SELECT 1 FROM blog_members m WHERE m.user_id = users.id)
           AND NOT EXISTS (SELECT 1 FROM email_tokens t WHERE t.user_id = users.id AND t.kind = 'verify' AND t.expires_at > ?)",
    )
    .bind(&usuario)
    .bind(&email)
    .bind(db::now() - chrono::Duration::hours(CADUCA_SIN_CONFIRMAR_HORAS))
    .bind(db::now())
    .execute(&st.db)
    .await?
    .rows_affected();
    if liberadas > 0 {
        tracing::info!("registro: borradas {liberadas} cuentas sin confirmar que ocupaban «{usuario}» o su email");
    }
    let exists: Option<i64> = sqlx::query_scalar("SELECT id FROM users WHERE username = ? OR email = ?")
        .bind(&usuario)
        .bind(&email)
        .fetch_optional(&st.db)
        .await?;
    if exists.is_some() {
        return err("Ese usuario o email ya está registrado. Si el email es tuyo, puedes recuperar la contraseña.");
    }
    let first: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users").fetch_one(&st.db).await?;
    let uid: i64 = sqlx::query_scalar(
        "INSERT INTO users (username, email, password_hash, display_name, is_admin) VALUES (?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(&usuario)
    .bind(&email)
    .bind(auth::hash_password(&f.password)?)
    .bind(&nombre)
    // En desarrollo el primer usuario es administrador; en producción nunca
    // (se nombra con `zonalibre make-admin <usuario>` en el servidor).
    .bind(first == 0 && st.cfg.dev)
    .fetch_one(&st.db)
    .await?;
    send_verification(&st, uid, &email).await?;
    crate::actividad::registrar_ip(&st.db, "registro", Some(uid), None, &usuario, Some(&ip.to_string())).await;
    let token = auth::create_session(&st.db, uid).await?;
    Ok((jar.add(session_cookie(&st, token)), Redirect::to("/?ok=registrado")).into_response())
}

/// Horas que dura el enlace de confirmación; pasadas, una cuenta sin confirmar se puede pisar al registrarse.
const CADUCA_SIN_CONFIRMAR_HORAS: i64 = 48;

async fn send_verification(st: &AppState, uid: i64, email: &str) -> Result<(), AppError> {
    let t = auth::create_email_token(&st.db, uid, "verify", CADUCA_SIN_CONFIRMAR_HORAS).await?;
    let link = format!("{}/verificar?t={t}", st.cfg.panel_url);
    mailer::send(&st.cfg, email, "Confirma tu email en zonalibre", &format!("Hola,\n\nPara confirmar tu email abre este enlace:\n{link}\n\nCaduca en 48 horas.")).await;
    Ok(())
}

#[derive(Deserialize)]
pub struct TokenQ {
    #[serde(default)]
    t: String,
}

pub async fn verify_email(State(st): State<AppState>, Query(q): Query<TokenQ>) -> R {
    match auth::take_email_token(&st.db, &q.t, "verify").await? {
        Some(uid) => {
            sqlx::query("UPDATE users SET email_verified = 1 WHERE id = ?").bind(uid).execute(&st.db).await?;
            crate::actividad::registrar(&st.db, "email_confirmado", Some(uid), None, "").await;
            Ok(Redirect::to("/?ok=verificado").into_response())
        }
        None => page("message.html", context! { title => "Enlace no válido", message => "El enlace ha caducado o ya se usó. Entra en tu cuenta y pide otro." }),
    }
}

pub async fn resend_verification(State(st): State<AppState>, Auth(s): Auth, headers: HeaderMap, Form(f): Form<CsrfOnly>) -> R {
    check_csrf(&st, &s, &headers, &f.csrf)?;
    // como mucho 3 por hora y cuenta: que no se pueda usar para bombardear un buzón
    if !st.limiter.allow(&format!("reenviar-{}", s.user.id), std::net::Ipv4Addr::UNSPECIFIED.into(), 3, Duration::from_secs(3600)) {
        return Err(AppError::TooMany);
    }
    if !s.user.email_verified {
        send_verification(&st, s.user.id, &s.user.email).await?;
    }
    Ok(Redirect::to("/?ok=reenviado").into_response())
}

pub async fn forgot_form(State(st): State<AppState>, ConnectInfo(addr): ConnectInfo<SocketAddr>, headers: HeaderMap) -> R {
    let token = token_formulario(&st, &headers, addr, crate::antispam::FORM_RECUPERAR);
    pagina_antispam("forgot.html", context! { token => token, bits => crate::antispam::POW_BITS })
}

#[derive(Deserialize)]
pub struct ForgotForm {
    email: String,
    #[serde(default)]
    sitio: String, // trampa para bots
    #[serde(default)]
    token: String,
    #[serde(default)]
    pow: String,
}

pub async fn forgot(
    State(st): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Form(f): Form<ForgotForm>,
) -> R {
    check_origin(&st, &headers)?;
    let ip = client_ip(&st, &headers, addr);
    if !f.sitio.is_empty() {
        super::comments::rechazado(&st, "recuperar_trampa").await;
        return Err(AppError::TooMany);
    }
    if let Some(m) = antispam_formulario(&st, ip, crate::antispam::FORM_RECUPERAR, "recuperar", &f.token, &f.pow).await? {
        let token = token_formulario(&st, &headers, addr, crate::antispam::FORM_RECUPERAR);
        return pagina_antispam("forgot.html", context! { error => m, email => f.email.trim(), token => token, bits => crate::antispam::POW_BITS });
    }
    if !st.limiter.allow("recuperar", ip, 5, Duration::from_secs(3600)) {
        return Err(AppError::TooMany);
    }
    let email = f.email.trim().to_lowercase();
    // y como mucho 3 enlaces por hora a un mismo email, vengan de donde vengan (sin decir nada:
    // la respuesta es la misma)
    let por_email = st.limiter.allow(&format!("recuperar-{email}"), std::net::Ipv4Addr::UNSPECIFIED.into(), 3, Duration::from_secs(3600));
    let uid: Option<i64> = if !por_email { None } else { sqlx::query_scalar("SELECT id FROM users WHERE email = ? AND disabled = 0")
        .bind(&email)
        .fetch_optional(&st.db)
        .await? };
    if let Some(uid) = uid {
        crate::actividad::registrar_ip(&st.db, "reseteo_pedido", Some(uid), None, "", Some(&ip.to_string())).await;
        let t = auth::create_email_token(&st.db, uid, "reset", 2).await?;
        let link = format!("{}/restablecer?t={t}", st.cfg.panel_url);
        mailer::send(&st.cfg, &email, "Cambiar tu contraseña de zonalibre", &format!("Hola,\n\nPara elegir una contraseña nueva abre este enlace:\n{link}\n\nCaduca en 2 horas. Si no lo has pedido tú, ignora este email.")).await;
    }
    // misma respuesta exista o no la cuenta
    page("message.html", context! { title => "Revisa tu correo", message => "Si ese email tiene cuenta, te hemos enviado un enlace para cambiar la contraseña." })
}

pub async fn reset_form(Query(q): Query<TokenQ>) -> R {
    page("reset.html", context! { t => q.t })
}

#[derive(Deserialize)]
pub struct ResetForm {
    t: String,
    password: String,
}

pub async fn reset(State(st): State<AppState>, headers: HeaderMap, Form(f): Form<ResetForm>) -> R {
    check_origin(&st, &headers)?;
    if f.password.chars().count() < 10 {
        return page("reset.html", context! { t => f.t, error => "La contraseña debe tener al menos 10 caracteres." });
    }
    let Some(uid) = auth::take_email_token(&st.db, &f.t, "reset").await? else {
        return page("message.html", context! { title => "Enlace no válido", message => "El enlace ha caducado o ya se usó. Pide otro." });
    };
    sqlx::query("UPDATE users SET password_hash = ?, email_verified = 1 WHERE id = ?")
        .bind(auth::hash_password(&f.password)?)
        .bind(uid)
        .execute(&st.db)
        .await?;
    // cerrar todas las sesiones abiertas
    sqlx::query("DELETE FROM sessions WHERE user_id = ?").bind(uid).execute(&st.db).await?;
    crate::actividad::registrar(&st.db, "clave_cambiada", Some(uid), None, "con enlace").await;
    Ok(Redirect::to("/entrar").into_response())
}

pub async fn account_form(State(st): State<AppState>, Auth(s): Auth, Query(f): Query<Flash>) -> R {
    page("account.html", context! { ok => f.ok, ..base(&st, &s).await? })
}

#[derive(Deserialize)]
pub struct AccountForm {
    csrf: String,
    nombre: String,
    #[serde(default)]
    actual: String,
    #[serde(default)]
    nueva: String,
}

pub async fn account(State(st): State<AppState>, Auth(s): Auth, headers: HeaderMap, Form(f): Form<AccountForm>) -> R {
    check_csrf(&st, &s, &headers, &f.csrf)?;
    let nombre = f.nombre.trim();
    if nombre.is_empty() || nombre.chars().count() > 60 {
        return page("account.html", context! { error => "Nombre no válido.", ..base(&st, &s).await? });
    }
    sqlx::query("UPDATE users SET display_name = ? WHERE id = ?").bind(nombre).bind(s.user.id).execute(&st.db).await?;
    if !f.nueva.is_empty() {
        if !auth::verify_password(&f.actual, &s.user.password_hash) {
            return page("account.html", context! { error => "La contraseña actual no es correcta.", ..base(&st, &s).await? });
        }
        if f.nueva.chars().count() < 10 {
            return page("account.html", context! { error => "La contraseña nueva debe tener al menos 10 caracteres.", ..base(&st, &s).await? });
        }
        sqlx::query("UPDATE users SET password_hash = ? WHERE id = ?")
            .bind(auth::hash_password(&f.nueva)?)
            .bind(s.user.id)
            .execute(&st.db)
            .await?;
        sqlx::query("DELETE FROM sessions WHERE user_id = ? AND token_hash != ?")
            .bind(s.user.id)
            .bind(&s.token_hash)
            .execute(&st.db)
            .await?;
    }
    // el nombre aparece en las entradas: regenerar sus blogs
    for b in my_blogs(&st, s.user.id).await? {
        rebuild(&st, b.id).await?;
    }
    Ok(Redirect::to("/cuenta?ok=guardado").into_response())
}

// ===================== blogs =====================

/// Marca de tiempo firmada del formulario de crear blog (ver antispam::marca)
fn marca_blog(st: &AppState, s: &Session) -> String {
    crate::antispam::marca(&st.cfg.ip_key, "nuevo-blog", s.user.id, chrono::Utc::now().timestamp())
}

pub async fn new_blog_form(State(st): State<AppState>, Auth(s): Auth) -> R {
    let res = page("new_blog.html", context! { marca => marca_blog(&st, &s), turnstile => turnstile_site(&st), ..base(&st, &s).await? })?;
    Ok(con_turnstile(&st, res))
}

#[derive(Deserialize, Serialize)]
pub struct NewBlogForm {
    #[serde(skip_serializing)]
    csrf: String,
    nombre: String,
    titulo: String,
    #[serde(default)]
    descripcion: String,
    /// trampa para bots (oculto)
    #[serde(default, skip_serializing)]
    web: String,
    #[serde(default, skip_serializing)]
    marca: String,
    #[serde(default, rename = "cf-turnstile-response", skip_serializing)]
    turnstile: String,
}

pub async fn new_blog(State(st): State<AppState>, Auth(s): Auth, ConnectInfo(addr): ConnectInfo<SocketAddr>, headers: HeaderMap, Form(f): Form<NewBlogForm>) -> R {
    check_csrf(&st, &s, &headers, &f.csrf)?;
    let ip = client_ip(&st, &headers, addr);
    let name = f.nombre.trim().to_lowercase();
    let titulo = f.titulo.trim();
    let (rst, rs, rf) = (&st, &s, &f);
    let err = |m: String| async move {
        let res = page("new_blog.html", context! { error => m, form => Serde(rf), marca => marca_blog(rst, rs), turnstile => turnstile_site(rst), ..base(rst, rs).await? })?;
        Ok::<Response, AppError>(con_turnstile(rst, res))
    };
    // antispam (los administradores no pasan por él): trampa, prisa, Turnstile y altas por IP
    if !s.user.is_admin {
        if !f.web.is_empty() {
            super::comments::rechazado(&st, "blog_trampa").await;
            return Err(AppError::TooMany);
        }
        use crate::antispam::{verificar_marca, Rechazo, MIN_SEGUNDOS_BLOG};
        if let Err(r) = verificar_marca(&st.cfg.ip_key, "nuevo-blog", s.user.id, &f.marca, chrono::Utc::now().timestamp(), MIN_SEGUNDOS_BLOG) {
            super::comments::rechazado(&st, &format!("blog_{}", r.clave())).await;
            return err(match r {
                Rechazo::Rapido => "Has enviado el formulario demasiado deprisa. Espera unos segundos y vuelve a enviarlo.".into(),
                _ => "El formulario ha caducado. Vuelve a enviarlo desde aquí.".into(),
            })
            .await;
        }
        if st.cfg.turnstile() && !crate::antispam::turnstile_ok(&st.cfg.turnstile_secret, &f.turnstile, &ip.to_string()).await {
            super::comments::rechazado(&st, "blog_turnstile").await;
            return err("No hemos podido comprobar que no eres un robot. Espera a que aparezca la marca verde y vuelve a enviarlo.".into()).await;
        }
        if altas_hoy(&st, "blog_creado", ip).await? >= ALTAS_POR_IP_DIA {
            super::comments::rechazado(&st, "blog_ip").await;
            return err("Desde tu conexión ya se han creado varios blogs hoy. Vuelve a intentarlo mañana.".into()).await;
        }
    }
    if let Err(m) = validate_new_blog(&st, &s, &name, titulo).await? {
        return err(m).await;
    }
    // las cuentas nuevas empiezan con el blog en cuarentena (ver cuarentena.rs)
    let cuarentena = crate::cuarentena::nace_en_cuarentena(&st.db, s.user.id, s.user.is_admin).await?;
    let mut tx = st.db.begin().await?;
    let bid: i64 = sqlx::query_scalar("INSERT INTO blogs (name, title, description, settings, cuarentena) VALUES (?, ?, ?, '{}', ?) RETURNING id")
        .bind(&name)
        .bind(titulo)
        .bind(f.descripcion.trim())
        .bind(cuarentena)
        .fetch_one(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO blog_members (blog_id, user_id, role) VALUES (?, ?, 'owner')")
        .bind(bid)
        .bind(s.user.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    rebuild(&st, bid).await?;
    crate::actividad::registrar_ip(&st.db, "blog_creado", Some(s.user.id), Some(bid), &name, Some(&ip.to_string())).await;
    Ok(Redirect::to(&format!("/b/{name}?ok=creado")).into_response())
}

#[derive(Serialize, sqlx::FromRow)]
struct PostRow {
    id: i64,
    title: String,
    status: String,
    published_at: Option<chrono::NaiveDateTime>,
    updated_at: chrono::NaiveDateTime,
    author: Option<String>,
    author_id: Option<i64>,
    comments_enabled: bool,
    #[serde(skip)]
    slug: String,
    #[serde(skip)]
    legacy_path: Option<String>,
}

/// Entradas por tanda en la lista del panel (luego, scroll infinito: ver lista.js).
const ENTRADAS_TANDA: i64 = 100;

#[derive(Deserialize, Default)]
pub struct ListaQuery {
    #[serde(default)]
    ok: String,
    /// cursor de la última fila ya vista: `<no publicada 0|1>_<AAAAMMDDhhmmss>_<id>`
    #[serde(default)]
    despues: String,
}

/// Cursor de la lista: los mismos campos del ORDER BY (grupo «no publicada», fecha, id).
/// Las fechas vacías van como la más antigua posible, que es donde las deja el ORDER BY.
type Cursor = (i64, chrono::NaiveDateTime, i64);

fn fecha_cursor(f: Option<chrono::NaiveDateTime>) -> chrono::NaiveDateTime {
    f.unwrap_or_else(|| chrono::NaiveDate::from_ymd_opt(1000, 1, 1).unwrap().and_hms_opt(0, 0, 0).unwrap())
}

fn leer_cursor(c: &str) -> Option<Cursor> {
    let mut it = c.trim().splitn(3, '_');
    let g: i64 = it.next()?.parse().ok()?;
    let f = chrono::NaiveDateTime::parse_from_str(it.next()?, "%Y%m%d%H%M%S").ok()?;
    let id: i64 = it.next()?.parse().ok()?;
    (g == 0 || g == 1).then_some((g, f, id))
}

fn escribir_cursor(p: &PostRow) -> String {
    format!("{}_{}_{}", (p.status != "published") as i64, fecha_cursor(p.published_at).format("%Y%m%d%H%M%S"), p.id)
}

/// Una tanda de entradas del blog (las no publicadas arriba, luego de la más nueva a la más antigua),
/// ya preparada para la plantilla, y el cursor de la siguiente si quedan más.
async fn tanda_entradas(st: &AppState, s: &Session, blog: &Blog, role: &str, despues: Option<Cursor>) -> Result<(Vec<Value>, Option<String>), AppError> {
    // keyset, no OFFSET: hay blogs con miles de entradas
    let (g, f, id) = despues.unwrap_or((2, fecha_cursor(None), 0));
    let mut posts = sqlx::query_as::<_, PostRow>(
        "SELECT p.id, p.title, p.status, p.published_at, p.updated_at, u.display_name AS author, p.author_id, p.comments_enabled,
                p.slug, p.legacy_path
         FROM posts p LEFT JOIN users u ON u.id = p.author_id
         WHERE p.blog_id = ?
           AND (? OR (p.status != 'published') < ?
                OR ((p.status != 'published') = ? AND (COALESCE(p.published_at, TIMESTAMP '1000-01-01 00:00:00') < ?
                    OR (COALESCE(p.published_at, TIMESTAMP '1000-01-01 00:00:00') = ? AND p.id < ?))))
         ORDER BY (p.status != 'published') DESC, COALESCE(p.published_at, TIMESTAMP '1000-01-01 00:00:00') DESC, p.id DESC LIMIT ?",
    )
    .bind(blog.id)
    .bind(despues.is_none())
    .bind(g)
    .bind(g)
    .bind(f)
    .bind(f)
    .bind(id)
    .bind(ENTRADAS_TANDA + 1)
    .fetch_all(&st.db)
    .await?;
    let siguiente = if posts.len() as i64 > ENTRADAS_TANDA {
        posts.truncate(ENTRADAS_TANDA as usize);
        posts.last().map(escribir_cursor)
    } else {
        None
    };
    let filas = posts
        .into_iter()
        .map(|p| {
            let date = p.published_at.as_ref().map(generator::fecha_larga).unwrap_or_default();
            let programada = (p.status == "scheduled").then(|| p.published_at.map(crate::programadas::corta).unwrap_or_default());
            let can_edit = role == "owner" || p.author_id == Some(s.user.id);
            // solo las publicadas: el enlace de un borrador aún no lleva a ninguna parte
            let compartir_x = (p.status == "published").then(|| {
                let url = format!("{}{}", st.cfg.blog_url(&blog.name), generator::ruta_entrada(&p.slug, p.published_at, p.legacy_path.as_deref()));
                generator::enlace_compartir_x(&p.title, &url)
            });
            context! { can_edit, date, compartir_x, programada, ..Value::from(Serde(&p)) }
        })
        .collect();
    Ok((filas, siguiente))
}

pub async fn blog_home(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>, Query(f): Query<ListaQuery>) -> R {
    let (blog, role) = access(&st, &s, &name).await?;
    // ?despues=: la página siguiente entera, para «Ver más» sin JS
    let despues = leer_cursor(&f.despues);
    let (posts, siguiente) = tanda_entradas(&st, &s, &blog, &role, despues).await?;
    let pending: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM comments c JOIN posts p ON p.id = c.post_id WHERE p.blog_id = ? AND c.status = 'pending'",
    )
    .bind(blog.id)
    .fetch_one(&st.db)
    .await?;
    let cuarentena = crate::cuarentena::en_cuarentena(&st.db, blog.id).await?;
    page("blog_home.html", context! {
        blog => Serde(&blog), role => role, posts => posts, pending => pending, ok => f.ok, cuarentena => cuarentena,
        cuarentena_dias => crate::cuarentena::DIAS, cuarentena_entradas => crate::cuarentena::ENTRADAS,
        blog_url => st.cfg.blog_url(&blog.name), siguiente => siguiente, continuacion => despues.is_some(),
        ..base(&st, &s).await?
    })
}

/// GET /b/{blog}/entradas/mas?despues=<cursor>: las filas siguientes de la lista, como fragmento
/// HTML (`<tbody data-siguiente>`), para el scroll infinito de lista.js.
pub async fn mas_entradas(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>, Query(f): Query<ListaQuery>) -> R {
    let (blog, role) = access(&st, &s, &name).await?;
    let despues = leer_cursor(&f.despues).ok_or_else(|| AppError::BadRequest("Falta el cursor".into()))?;
    let (posts, siguiente) = tanda_entradas(&st, &s, &blog, &role, Some(despues)).await?;
    page("entradas_filas.html", context! { blog => Serde(&blog), posts => posts, siguiente => siguiente, fragmento => true })
}

// ===================== entradas =====================

#[derive(Deserialize)]
pub struct PostForm {
    csrf: String,
    titulo: String,
    #[serde(default)]
    slug: String,
    formato: String,
    #[serde(default)]
    texto: String,
    #[serde(default)]
    comentarios: Option<String>,
    #[serde(default)]
    categorias: Option<String>,
    /// fecha de publicación en hora de Madrid (datetime-local); vacía = ahora (o la que ya tenía)
    #[serde(default)]
    fecha: Option<String>,
    accion: String, // "borrador" | "publicar"
    /// "1": se llegó desde «Editar» en la página del blog; al guardar publicada, se vuelve a ella
    #[serde(default)]
    volver: String,
}

#[derive(Deserialize, Default)]
pub struct EditarQ {
    #[serde(default)]
    ok: String,
    #[serde(default)]
    volver: String,
}

async fn post_form_page(st: &AppState, s: &Session, blog: &Blog, role: &str, post: Option<&Post>, error: Option<String>, ok: &str, volver: bool) -> R {
    let url = post.filter(|p| p.status == "published").map(|p| format!("{}{}", st.cfg.blog_url(&blog.name), generator::post_path(p)));
    let compartir_x = post.zip(url.as_deref()).map(|(p, u)| generator::enlace_compartir_x(&p.title, u));
    // el aviso grande, solo justo después de publicar (o guardar ya publicada) y si el blog lo quiere
    let ofrecer_x = ok == "publicado" && blog.share_x && compartir_x.is_some();
    let categorias_entrada = match post {
        Some(p) => crate::categorias::de_entrada(&st.db, p.id).await?,
        None => Vec::new(),
    };
    let categorias_blog = crate::categorias::del_blog(&st.db, blog.id).await?;
    // el editor carga el HTML guardado: comienzo + marca + continuación (si no, se perdería al guardar)
    let mas = post.and_then(|p| p.body_more_html.as_deref()).filter(|m| !m.trim().is_empty());
    let base_html = post.map(|p| p.body_html.as_str()).unwrap_or("");
    let contenido_visual = match mas {
        Some(m) => format!("{base_html}<hr id=\"seguir-leyendo\">{m}"),
        None => base_html.to_string(),
    };
    let contenido_html = match mas {
        Some(m) => format!("{base_html}\n\n<!--more-->\n\n{m}"),
        None => base_html.to_string(),
    };
    page("post_form.html", context! {
        blog => Serde(blog), role => role, post => Serde(post), error => error, post_url => url, ok => ok,
        compartir_x => compartir_x, ofrecer_x => ofrecer_x, volver => volver,
        categorias_entrada => categorias_entrada, categorias_blog => Serde(categorias_blog),
        contenido_visual => contenido_visual, contenido_html => contenido_html,
        comments_default => blog.comments_default,
        fecha => post.and_then(|p| p.published_at).map(crate::programadas::para_campo).unwrap_or_default(),
        programada => post.filter(|p| p.status == "scheduled").and_then(|p| p.published_at).map(crate::programadas::corta),
        ..base(st, s).await?
    })
}

pub async fn new_post_form(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>) -> R {
    let (blog, role) = access(&st, &s, &name).await?;
    post_form_page(&st, &s, &blog, &role, None, None, "", false).await
}

pub async fn edit_post_form(State(st): State<AppState>, Auth(s): Auth, Path((name, id)): Path<(String, i64)>, Query(f): Query<EditarQ>) -> R {
    let (blog, role) = access(&st, &s, &name).await?;
    let post = editable_post(&st, &s, &blog, &role, id).await?;
    post_form_page(&st, &s, &blog, &role, Some(&post), None, &f.ok, f.volver == "1").await
}

pub(super) async fn editable_post(st: &AppState, s: &Session, blog: &Blog, role: &str, id: i64) -> Result<Post, AppError> {
    let post = db::post_by_id(&st.db, id).await?.filter(|p| p.blog_id == blog.id).ok_or(AppError::NotFound)?;
    if role != "owner" && post.author_id != Some(s.user.id) {
        return Err(AppError::Forbidden);
    }
    Ok(post)
}

pub async fn save_new_post(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>, headers: HeaderMap, Form(f): Form<PostForm>) -> R {
    check_csrf(&st, &s, &headers, &f.csrf)?;
    let (blog, role) = access(&st, &s, &name).await?;
    store_post(&st, &s, &blog, &role, None, f).await
}

pub async fn save_post(State(st): State<AppState>, Auth(s): Auth, Path((name, id)): Path<(String, i64)>, headers: HeaderMap, Form(f): Form<PostForm>) -> R {
    check_csrf(&st, &s, &headers, &f.csrf)?;
    let (blog, role) = access(&st, &s, &name).await?;
    let post = editable_post(&st, &s, &blog, &role, id).await?;
    store_post(&st, &s, &blog, &role, Some(post), f).await
}

async fn store_post(st: &AppState, s: &Session, blog: &Blog, role: &str, existing: Option<Post>, f: PostForm) -> R {
    let fecha = match crate::programadas::leer(f.fecha.as_deref().unwrap_or("")) {
        Ok(d) => d,
        Err(msg) => return post_form_page(st, s, blog, role, existing.as_ref(), Some(msg), "", f.volver == "1").await,
    };
    let volver = f.volver == "1";
    let datos = DatosEntrada {
        fecha,
        titulo: f.titulo,
        slug: f.slug,
        formato: f.formato,
        texto: f.texto,
        comentarios: Some(f.comentarios.is_some()),
        categorias: f.categorias.as_deref().map(crate::categorias::separar),
        publicar: f.accion == "publicar",
    };
    match guardar_entrada(st, s.user.id, blog, role, existing.as_ref(), datos, "").await? {
        Ok((id, ok)) => {
            // desde «Editar» en el blog: de vuelta a la entrada, si está publicada
            if volver {
                if let Some(p) = db::post_by_id(&st.db, id).await?.filter(|p| p.status == "published") {
                    return Ok(Redirect::to(&format!("{}{}", st.cfg.blog_url(&blog.name), generator::post_path(&p))).into_response());
                }
            }
            Ok(Redirect::to(&format!("/b/{}/post/{id}?ok={ok}", blog.name)).into_response())
        }
        Err(msg) => post_form_page(st, s, blog, role, existing.as_ref(), Some(msg), "", volver).await,
    }
}

/// Datos de una entrada nueva o editada (panel y agentes de IA)
pub(super) struct DatosEntrada {
    pub titulo: String,
    pub slug: String,
    pub formato: String,
    pub texto: String,
    /// Solo cuenta si quien guarda es dueño del blog; None = el valor que ya tenía o el del blog
    pub comentarios: Option<bool>,
    /// None = no se tocan
    pub categorias: Option<Vec<String>>,
    pub publicar: bool,
    /// Fecha de publicación (UTC). En el pasado, la entrada sale en su sitio; en el futuro queda
    /// programada (ver programadas.rs). None = ahora, o la que ya tenía.
    pub fecha: Option<chrono::NaiveDateTime>,
}

/// Si la entrada tiene ya una dirección pública fijada (publicada, o publicada antes y ahora en
/// borrador). Las programadas aún no: hasta su hora pueden cambiar de dirección sin dejar rastro.
fn tiene_direccion(p: &Post) -> bool {
    p.published_at.is_some() && p.status != "scheduled"
}

static GUARDANDO: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<i64, std::sync::Arc<tokio::sync::Mutex<()>>>>> =
    std::sync::LazyLock::new(Default::default);

/// Guarda (y si toca, publica y regenera) una entrada. Devuelve (id, "publicado"|"despublicado"|"guardado")
/// o el mensaje de error para quien la escribe. `via` se añade al registro de actividad.
pub(super) async fn guardar_entrada(
    st: &AppState,
    user_id: i64,
    blog: &Blog,
    role: &str,
    existing: Option<&Post>,
    f: DatosEntrada,
    via: &str,
) -> Result<Result<(i64, &'static str), String>, AppError> {
    // Un guardado por blog a la vez: dos guardados seguidos (doble toque en Publicar, un reenvío, un
    // agente editando a la vez) no se pisan al mover las imágenes ni leen la entrada a medias.
    let cerrojo = {
        let mut m = GUARDANDO.lock().unwrap();
        m.entry(blog.id).or_default().clone()
    };
    let _guard = cerrojo.lock().await;
    // la entrada tal como está ahora (la que se leyó antes de esperar pudo cambiar)
    let fresca;
    let existing = match existing {
        Some(p) => {
            fresca = db::post_by_id(&st.db, p.id).await?.unwrap_or_else(|| p.clone());
            Some(&fresca)
        }
        None => None,
    };
    let titulo = f.titulo.trim().to_string();
    // La misma entrada nueva enviada dos veces en unos segundos (doble toque): la segunda actualiza
    // la primera en vez de crear otra igual.
    let duplicada;
    let existing = match existing {
        Some(p) => Some(p),
        None => {
            let texto = super::images::corregir_movidas(st, blog, &f.texto).await?;
            let id: Option<i64> = sqlx::query_scalar(
                "SELECT id FROM posts WHERE blog_id = ? AND author_id = ? AND title = ? AND body_source = ?
                 AND created_at >= NOW() - INTERVAL 30 SECOND ORDER BY id DESC LIMIT 1",
            )
            .bind(blog.id).bind(user_id).bind(&titulo).bind(&texto)
            .fetch_optional(&st.db)
            .await?;
            match id {
                Some(id) => {
                    duplicada = db::post_by_id(&st.db, id).await?;
                    duplicada.as_ref()
                }
                None => None,
            }
        }
    };
    let formato = if f.formato == "html" { "html" } else { "markdown" };
    if titulo.is_empty() || titulo.chars().count() > 200 || f.texto.len() > 1_000_000 {
        return Ok(Err("El título es obligatorio (máximo 200 caracteres) y el texto no puede pasar de 1 MB.".to_string()));
    }
    let mut slug = render::slugify(if f.slug.trim().is_empty() { &titulo } else { f.slug.trim() });
    if slug.is_empty() {
        slug = "entrada".into();
    }
    // slug único dentro del blog
    let base_slug = slug.clone();
    for i in 2.. {
        let clash: Option<i64> = sqlx::query_scalar("SELECT id FROM posts WHERE blog_id = ? AND slug = ? AND id != ?")
            .bind(blog.id)
            .bind(&slug)
            .bind(existing.map(|p| p.id).unwrap_or(0))
            .fetch_optional(&st.db)
            .await?;
        if clash.is_none() {
            break;
        }
        slug = format!("{base_slug}-{i}");
    }
    // Una entrada publicada solo cambia de dirección si quien la edita escribe otra distinta
    // (la vieja se queda redirigiendo a la nueva y los enlaces de zonalibre se actualizan)
    let muda_slug = existing.is_some_and(|p| tiene_direccion(p) && !f.slug.trim().is_empty() && f.slug.trim() != p.slug && slug != p.slug);
    // las imágenes sueltas que usa pasan a su carpeta
    let slug_final = match existing {
        Some(p) if tiene_direccion(p) && !muda_slug => p.slug.clone(),
        _ => slug.clone(),
    };
    let (texto, movidas) = super::images::ordenar_en_entrada(st, blog, existing.map(|p| p.id), &slug_final, &f.texto).await?;
    let f = DatosEntrada { texto, ..f };
    let (html, mas) = render::post_html_partido(formato, &f.texto);
    let publish = f.publicar;
    let now = db::now();
    // La fecha de publicación (y con ella la URL) se fija la primera vez que se publica, salvo que
    // se escriba otra. Una fecha futura deja la entrada programada; al guardar como borrador se
    // recuerda la que se escribió.
    let published_at = match (f.fecha, existing) {
        // un borrador que nunca se publicó no se queda con fecha (fijaría su dirección)
        (Some(_), None) if !publish => None,
        (Some(_), Some(p)) if !publish && p.published_at.is_none() => None,
        (Some(d), _) => Some(d),
        (None, Some(p)) if publish => p.published_at.or(Some(now)),
        (None, Some(p)) => p.published_at,
        (None, None) => publish.then_some(now),
    };
    let programada = publish && published_at.is_some_and(|d| d > now);
    let status = if programada { "scheduled" } else if publish { "published" } else { "draft" };
    // Una entrada publicada a la que se le cambia la fecha cambia de dirección (/AAAA/MM/) si no tiene
    // la de Movable Type: la vieja se queda llevando a la nueva, como al cambiarle el slug.
    let muda = muda_slug
        || existing.is_some_and(|p| {
            p.status == "published"
                && published_at != p.published_at
                && generator::ruta_entrada(&p.slug, p.published_at, p.legacy_path.as_deref())
                    != generator::ruta_entrada(&p.slug, published_at, p.legacy_path.as_deref())
        });
    // Solo el dueño decide si hay comentarios; los autores heredan el valor por defecto del blog.
    let anterior = existing.map(|p| p.comments_enabled).unwrap_or(blog.comments_default);
    let comments = if role == "owner" { f.comentarios.unwrap_or(anterior) } else { anterior };
    let id = match existing {
        Some(p) => {
            // si ya estaba publicado, el slug solo cambia si se pidió otra dirección
            let slug = if tiene_direccion(p) && !muda_slug { p.slug.clone() } else { slug };
            sqlx::query(
                "UPDATE posts SET title = ?, slug = ?, format = ?, body_source = ?, body_html = ?, body_more_html = ?, status = ?,
                 comments_enabled = ?, published_at = ?, updated_at = ? WHERE id = ?",
            )
            .bind(&titulo).bind(&slug).bind(formato).bind(&f.texto).bind(&html).bind(&mas).bind(status)
            .bind(comments).bind(published_at).bind(now).bind(p.id)
            .execute(&st.db)
            .await?;
            p.id
        }
        None => sqlx::query_scalar(
            "INSERT INTO posts (blog_id, author_id, title, slug, format, body_source, body_html, body_more_html, status, comments_enabled, published_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
        )
        .bind(blog.id).bind(user_id).bind(&titulo).bind(&slug).bind(formato).bind(&f.texto).bind(&html).bind(&mas)
        .bind(status).bind(comments).bind(published_at)
        .fetch_one(&st.db)
        .await?,
    };
    for m in movidas {
        sqlx::query("UPDATE media SET post_id = ? WHERE id = ? AND blog_id = ?").bind(id).bind(m).bind(blog.id).execute(&st.db).await?;
    }
    if let Some(c) = &f.categorias {
        crate::categorias::asignar(&st.db, blog.id, id, c).await?;
    }
    let mut otros_blogs = Vec::new();
    if let (true, Some(p)) = (muda, existing) {
        otros_blogs = mudar_direccion(st, blog, p).await?;
    }
    let was_published = existing.is_some_and(|p| p.status == "published");
    if status == "published" || was_published || muda {
        actualizar(st, blog.id).await?;
    }
    if !otros_blogs.is_empty() {
        let st2 = st.clone();
        tokio::spawn(async move {
            for b in otros_blogs {
                if let Err(e) = generator::build_blog(&st2.cfg, &st2.db, b).await {
                    tracing::warn!("no se pudo regenerar el blog {b} tras cambiar una dirección: {e:#}");
                }
            }
        });
    }
    let ok = if programada { "programado" } else if publish { "publicado" } else if was_published { "despublicado" } else { "guardado" };
    let kind = match ok { "publicado" if existing.is_some() => "entrada_actualizada", "publicado" => "entrada_publicada", "programado" => "entrada_programada", "despublicado" => "entrada_despublicada", _ => "borrador_guardado" };
    crate::actividad::registrar(&st.db, kind, Some(user_id), Some(blog.id), &format!("{titulo}{via}")).await;
    Ok(Ok((id, ok)))
}

/// Tras cambiar el slug de una entrada publicada: la dirección vieja redirige a la nueva y los enlaces
/// a la vieja en entradas de zonalibre pasan a la nueva. Devuelve los otros blogs que hay que regenerar.
async fn mudar_direccion(st: &AppState, blog: &Blog, antes: &Post) -> Result<Vec<i64>, AppError> {
    let vieja = generator::post_path(antes);
    // con la dirección nueva ya no vale la ruta importada de Movable Type
    sqlx::query("UPDATE posts SET legacy_path = NULL WHERE id = ?").bind(antes.id).execute(&st.db).await?;
    let Some(ahora) = db::post_by_id(&st.db, antes.id).await? else { return Ok(Vec::new()) };
    let nueva = generator::post_path(&ahora);
    if nueva == vieja {
        return Ok(Vec::new());
    }
    sqlx::query("DELETE FROM post_redirects WHERE blog_id = ? AND path = ?").bind(blog.id).bind(&nueva).execute(&st.db).await?;
    sqlx::query("INSERT INTO post_redirects (blog_id, path, post_id) VALUES (?, ?, ?) ON DUPLICATE KEY UPDATE post_id = VALUES(post_id)")
        .bind(blog.id).bind(&vieja).bind(antes.id).execute(&st.db).await?;
    // la vieja también pudo enlazarse como .php (blogs de Movable Type)
    if let Some(lp) = antes.legacy_path.as_deref().filter(|l| !l.is_empty()) {
        let lp = if lp.starts_with('/') { lp.to_string() } else { format!("/{lp}") };
        if lp != vieja {
            sqlx::query("INSERT INTO post_redirects (blog_id, path, post_id) VALUES (?, ?, ?) ON DUPLICATE KEY UPDATE post_id = VALUES(post_id)")
                .bind(blog.id).bind(&lp).bind(antes.id).execute(&st.db).await?;
        }
    }
    // enlaces internos: con la dirección completa (en cualquier blog) o relativa (en el mismo blog)
    let url = st.cfg.blog_url(&blog.name);
    let host = url.split_once("://").map(|(_, h)| h.to_string()).unwrap_or(url);
    let mut cambios: Vec<(String, String, Option<i64>)> = vec![(format!("//{host}{vieja}"), format!("//{host}{nueva}"), None)];
    for q in ["\"", "'"] {
        cambios.push((format!("href={q}{vieja}"), format!("href={q}{nueva}"), Some(blog.id)));
    }
    if let Some(lp) = antes.legacy_path.as_deref().filter(|l| l.to_ascii_lowercase().ends_with(".php")) {
        let lp = if lp.starts_with('/') { lp.to_string() } else { format!("/{lp}") };
        cambios.push((format!("//{host}{lp}"), format!("//{host}{nueva}"), None));
    }
    let mut blogs = std::collections::BTreeSet::new();
    for (de, a, solo) in cambios {
        let like = format!("%{}%", de.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
        let filtro = if solo.is_some() { "AND blog_id = ?" } else { "" };
        let mut q = sqlx::query_as::<_, (i64,)>(sqlx::AssertSqlSafe(format!(
            "SELECT DISTINCT blog_id FROM posts WHERE (body_source LIKE ? OR body_html LIKE ? OR body_more_html LIKE ?) {filtro}"
        )))
        .bind(&like).bind(&like).bind(&like);
        if let Some(b) = solo {
            q = q.bind(b);
        }
        let afectados = q.fetch_all(&st.db).await?;
        if afectados.is_empty() {
            continue;
        }
        let mut u = sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE posts SET body_source = REPLACE(body_source, ?, ?), body_html = REPLACE(body_html, ?, ?),
             body_more_html = REPLACE(body_more_html, ?, ?)
             WHERE (body_source LIKE ? OR body_html LIKE ? OR body_more_html LIKE ?) {filtro}"
        )))
        .bind(&de).bind(&a).bind(&de).bind(&a).bind(&de).bind(&a).bind(&like).bind(&like).bind(&like);
        if let Some(b) = solo {
            u = u.bind(b);
        }
        u.execute(&st.db).await?;
        blogs.extend(afectados.into_iter().map(|(b,)| b));
    }
    blogs.remove(&blog.id);
    Ok(blogs.into_iter().collect())
}

pub async fn delete_post(State(st): State<AppState>, Auth(s): Auth, Path((name, id)): Path<(String, i64)>, headers: HeaderMap, Form(f): Form<CsrfOnly>) -> R {
    check_csrf(&st, &s, &headers, &f.csrf)?;
    let (blog, role) = access(&st, &s, &name).await?;
    let post = editable_post(&st, &s, &blog, &role, id).await?;
    borrar_entrada(&st, s.user.id, &blog, &post).await?;
    Ok(Redirect::to(&format!("/b/{}?ok=borrado", blog.name)).into_response())
}

/// Borra una entrada (ya comprobados los permisos): sus direcciones dan 410 y se regenera el blog.
/// La usan el panel y «Borrar» en la página del blog (ver editar.rs).
pub(super) async fn borrar_entrada(st: &AppState, user_id: i64, blog: &Blog, post: &Post) -> Result<(), AppError> {
    if let Some(lp) = &post.legacy_path {
        sqlx::query("INSERT IGNORE INTO tombstones (blog_id, path) VALUES (?, ?)").bind(blog.id).bind(lp).execute(&st.db).await?;
    }
    // sus direcciones antiguas también dan 410
    sqlx::query("INSERT IGNORE INTO tombstones (blog_id, path) SELECT blog_id, path FROM post_redirects WHERE post_id = ?")
        .bind(post.id).execute(&st.db).await?;
    sqlx::query("DELETE FROM posts WHERE id = ?").bind(post.id).execute(&st.db).await?;
    actualizar(st, blog.id).await?;
    crate::actividad::registrar(&st.db, "entrada_borrada", Some(user_id), Some(blog.id), &post.title).await;
    Ok(())
}

// ===================== aspecto =====================

pub async fn appearance_form(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>, Query(f): Query<Flash>) -> R {
    let blog = owner_access(&st, &s, &name).await?;
    let settings = Settings::parse(&blog.settings);
    let themes: Vec<Value> = themes::THEMES
        .iter()
        .map(|t| {
            let g = &t.sugiere;
            context! {
                id => t.id, name => t.name, description => t.description, fondo => t.fondo, texto => t.texto, titulo => t.titulo, acento => t.acento,
                fuente => t.fuente, fuente_titulos => t.fuente_titulos, tiene_oscuro => t.oscuro.is_some(),
                oscuro_fondo => t.oscuro.map(|o| o[0]), oscuro_texto => t.oscuro.map(|o| o[1]),
                pila => themes::FONTS.iter().find(|f| f.0 == t.fuente).map(|f| f.2),
                pila_titulos => themes::FONTS.iter().find(|f| f.0 == if t.fuente_titulos.is_empty() { t.fuente } else { t.fuente_titulos }).map(|f| f.2),
                s_lateral => g.lateral, s_listado => g.listado, s_centrada => g.centrada, s_ancho => g.ancho, s_tamano => g.tamano, s_oscuro => g.oscuro,
            }
        })
        .collect();
    let fonts: Vec<Value> = themes::FONTS.iter().map(|f| context! { id => f.0, name => f.1, stack => f.2 }).collect();
    let tiene_plantillas = super::plantillas::tiene_plantillas(&st, blog.id).await?;
    let blog_url = st.cfg.blog_url(&blog.name);
    // imágenes del blog, para elegir la de la cabecera (las apaisadas primero)
    let imagenes: Vec<(String, i32, i32)> =
        sqlx::query_as("SELECT path, width, height FROM media WHERE blog_id = ? ORDER BY (width >= height * 1.4) DESC, id DESC LIMIT 60").bind(blog.id).fetch_all(&st.db).await?;
    let imagenes: Vec<Value> = imagenes.iter().map(|(p, w, h)| context! { path => p, url => format!("{blog_url}/{p}"), ancho => w, alto => h }).collect();
    let paletas: Vec<Value> = themes::PALETAS.iter().map(|p| context! { nombre => p.0, fondo => p.1, texto => p.2, titulo => p.3, acento => p.4 }).collect();
    let estilos: Vec<Value> = crate::texturas::ESTILOS
        .iter()
        .map(|e| {
            let p = e.paleta(e.es_oscuro());
            context! { id => e.id, nombre => e.nombre, textura => e.textura.nombre(), fondo => e.fondo(), texto => e.lectura().texto, oscuro => e.es_oscuro(),
                pagina => format!("{},{}", p.pagina, p.fondo), p_texto => p.texto, p_acento => p.acento }
        })
        .collect();
    let laterales: Vec<Value> = themes::LATERALES.iter().map(|l| context! { id => l.0, nombre => l.1 }).collect();
    let listados: Vec<Value> = themes::LISTADOS.iter().map(|l| context! { id => l.0, nombre => l.1, ayuda => l.2 }).collect();
    let lateral = settings.lateral_pos();
    let listado = if settings.listado.is_empty() { "completo".to_string() } else { settings.listado.clone() };
    page("appearance.html", context! {
        blog => Serde(&blog), role => "owner", settings => Serde(&settings), themes => themes, fonts => fonts, ok => f.ok, tiene_plantillas => tiene_plantillas,
        imagenes => imagenes, estilos => estilos, paletas => paletas, laterales => laterales, listados => listados, lateral => lateral, listado => listado,
        blog_url => blog_url,
        ..base(&st, &s).await?
    })
}

#[derive(Deserialize)]
pub struct AppearanceForm {
    pub(super) csrf: String,
    tema: String,
    #[serde(default)]
    fondo: String,
    #[serde(default)]
    texto: String,
    #[serde(default)]
    titulo: String,
    #[serde(default)]
    acento: String,
    #[serde(default)]
    fuente: String,
    #[serde(default)]
    fuente_titulos: String,
    #[serde(default)]
    tamano: u32,
    #[serde(default)]
    ancho: u32,
    /// "derecha", "izquierda", "ninguna" (o "on" del antiguo checkbox)
    #[serde(default)]
    lateral: String,
    #[serde(default)]
    cabecera_imagen: String,
    #[serde(default)]
    cabecera_estilo: String,
    /// icono de la pestaña: una imagen del blog, vacío = sin icono. Sin el campo (None), el que hubiera
    #[serde(default)]
    favicon: Option<String>,
    #[serde(default)]
    cabecera_alto: u32,
    #[serde(default)]
    cabecera_centrada: Option<String>,
    #[serde(default)]
    listado: String,
    #[serde(default)]
    sobre: String,
    #[serde(default)]
    css: String,
    #[serde(default)]
    por_pagina: u32,
    #[serde(default)]
    restaurar: Option<String>,
    /// solo vista previa: "portada" o "entrada"
    #[serde(default)]
    pub(super) pagina: String,
    /// solo vista previa: enseñar los colores oscuros
    #[serde(default)]
    pub(super) ver_oscuro: Option<String>,
    #[serde(default)]
    oscuro: Option<String>,
    #[serde(default)]
    scroll_continuo: Option<String>,
    #[serde(default)]
    lectores: Option<String>,
}

/// ¿Es `path` una imagen de este blog? (para la cabecera)
pub(super) async fn imagen_del_blog(st: &AppState, blog_id: i64, path: &str) -> Result<bool, AppError> {
    if path.is_empty() {
        return Ok(true);
    }
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM media WHERE blog_id = ? AND path = ?").bind(blog_id).bind(path).fetch_one(&st.db).await?;
    Ok(n > 0 && themes::ruta_imagen_valida(path))
}

/// Tema y ajustes que pide el formulario de Aspecto (para guardar o para la vista previa)
pub(super) async fn ajustes_del_form(st: &AppState, blog: &Blog, f: &AppearanceForm) -> Result<(&'static str, Settings), AppError> {
    let tema = themes::theme(&f.tema).id;
    let t = themes::theme(tema);
    let old = Settings::parse(&blog.settings);
    let restaurar = f.restaurar.is_some();
    // Si un color es igual al del tema, se guarda vacío: así al cambiar de tema se usan los suyos.
    let keep = |v: &str, d: &str| {
        let c = render::safe_color(v, d);
        if restaurar || c == d { String::new() } else { c }
    };
    let fuente = |v: &str, d: &str| if restaurar || v == d || !themes::FONTS.iter().any(|x| x.0 == v) { String::new() } else { v.to_string() };
    // la cabecera solo con imágenes del propio blog
    let imagen = f.cabecera_imagen.trim().trim_start_matches('/');
    let imagen = if imagen_del_blog(st, blog.id, imagen).await? { imagen.to_string() } else { old.cabecera_imagen.clone() };
    // el favicon, igual: una imagen del blog o nada (el que ya hubiera, p. ej. un data URI, se conserva)
    let favicon = match f.favicon.as_deref().map(|v| themes::limpiar_favicon(v, &st.cfg.blog_url(&blog.name))) {
        Some(v) if v == old.favicon => old.favicon.clone(),
        Some(v) if !v.starts_with("data:") && imagen_del_blog(st, blog.id, v).await? => v.to_string(),
        _ => old.favicon.clone(),
    };
    let mut settings = Settings {
        fondo: keep(&f.fondo, t.fondo),
        texto: keep(&f.texto, t.texto),
        titulo: keep(&f.titulo, t.titulo),
        acento: keep(&f.acento, t.acento),
        fuente: fuente(&f.fuente, t.fuente),
        fuente_titulos: fuente(&f.fuente_titulos, t.fuente_titulos),
        oscuro: f.oscuro.is_some(),
        tamano: f.tamano,
        ancho: f.ancho,
        lateral: if f.lateral == "on" { "derecha".into() } else if f.lateral.is_empty() { "ninguna".into() } else { f.lateral.clone() },
        sidebar: false,
        cabecera_imagen: imagen,
        cabecera_estilo: f.cabecera_estilo.trim().to_string(),
        cabecera_alto: f.cabecera_alto,
        cabecera_centrada: f.cabecera_centrada.is_some(),
        listado: f.listado.clone(),
        about: f.sobre.chars().take(5000).collect(),
        custom_css: if restaurar { old.custom_css } else { f.css.chars().take(20_000).collect() },
        posts_per_page: f.por_pagina,
        scroll_continuo: f.scroll_continuo.is_some(),
        lectores: f.lectores.is_some(),
        favicon,
    };
    settings.normalizar();
    Ok((tema, settings))
}

pub async fn appearance(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>, headers: HeaderMap, Form(f): Form<AppearanceForm>) -> R {
    check_csrf(&st, &s, &headers, &f.csrf)?;
    let blog = owner_access(&st, &s, &name).await?;
    let (tema, settings) = ajustes_del_form(&st, &blog, &f).await?;
    crate::versiones::al_dia(&st.db, blog.id).await;
    sqlx::query("UPDATE blogs SET theme = ?, settings = ? WHERE id = ?")
        .bind(tema)
        .bind(serde_json::to_string(&settings)?)
        .bind(blog.id)
        .execute(&st.db)
        .await?;
    rebuild(&st, blog.id).await?;
    super::lectores::olvidar(&blog.name);
    crate::versiones::despues(&st.db, blog.id, Some(s.user.id), "panel", None).await;
    crate::actividad::registrar(&st.db, "aspecto_cambiado", Some(s.user.id), Some(blog.id), tema).await;
    Ok(Redirect::to(&format!("/b/{}/aspecto?ok=guardado", blog.name)).into_response())
}

// ===================== ajustes y miembros =====================

#[derive(Serialize, sqlx::FromRow)]
struct MemberRow {
    id: i64,
    username: String,
    display_name: String,
    role: String,
}

pub async fn settings_form(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>, Query(f): Query<Flash>) -> R {
    let blog = owner_access(&st, &s, &name).await?;
    let members = sqlx::query_as::<_, MemberRow>(
        "SELECT u.id, u.username, u.display_name, m.role FROM blog_members m JOIN users u ON u.id = m.user_id
         WHERE m.blog_id = ? ORDER BY m.role DESC, u.username",
    )
    .bind(blog.id)
    .fetch_all(&st.db)
    .await?;
    let categorias = crate::categorias::del_blog(&st.db, blog.id).await?;
    page("settings.html", context! {
        blog => Serde(&blog), role => "owner", members => Serde(members), ok => f.ok, categorias => Serde(categorias),
        blog_url => st.cfg.blog_url(&blog.name), ..base(&st, &s).await?
    })
}

#[derive(Deserialize)]
pub struct CategoriaForm {
    csrf: String,
    #[serde(default)]
    nombre: String,
}

/// POST /b/{blog}/categorias/{id}/{renombrar|borrar}
pub async fn categoria(
    State(st): State<AppState>,
    Auth(s): Auth,
    Path((name, id, accion)): Path<(String, i64, String)>,
    headers: HeaderMap,
    Form(f): Form<CategoriaForm>,
) -> R {
    check_csrf(&st, &s, &headers, &f.csrf)?;
    let blog = owner_access(&st, &s, &name).await?;
    let ok = match accion.as_str() {
        "renombrar" => match crate::categorias::renombrar(&st.db, blog.id, id, &f.nombre).await? {
            Ok(()) => "categoria-renombrada",
            Err(m) => return Err(AppError::BadRequest(m)),
        },
        "borrar" => {
            if !crate::categorias::borrar(&st.db, blog.id, id).await? {
                return Err(AppError::NotFound);
            }
            "categoria-borrada"
        }
        _ => return Err(AppError::NotFound),
    };
    rebuild(&st, blog.id).await?;
    crate::actividad::registrar(&st.db, ok, Some(s.user.id), Some(blog.id), &f.nombre).await;
    Ok(Redirect::to(&format!("/b/{}/ajustes?ok={ok}#categorias", blog.name)).into_response())
}

#[derive(Deserialize)]
pub struct SettingsForm {
    csrf: String,
    titulo: String,
    #[serde(default)]
    descripcion: String,
    #[serde(default)]
    comentarios: Option<String>,
    #[serde(default)]
    moderar: Option<String>,
    #[serde(default)]
    aplicar_todos: Option<String>,
    #[serde(default)]
    dias: Option<String>,
    #[serde(default)]
    compartir_x: Option<String>,
}

pub async fn settings(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>, headers: HeaderMap, Form(f): Form<SettingsForm>) -> R {
    check_csrf(&st, &s, &headers, &f.csrf)?;
    let blog = owner_access(&st, &s, &name).await?;
    let titulo = f.titulo.trim();
    if titulo.is_empty() || titulo.chars().count() > 100 {
        return Err(AppError::BadRequest("Pon un título (máximo 100 caracteres).".into()));
    }
    let comments = f.comentarios.is_some();
    let modo: i8 = match f.moderar.as_deref().map(str::trim) {
        Some("1") | Some("on") => super::comments::REVISAR_TODOS,
        Some("2") => super::comments::REVISAR_NUEVOS,
        Some("0") => super::comments::PUBLICAR,
        _ => blog.moderate_comments,
    };
    let dias: i32 = match f.dias.as_deref().map(str::trim) {
        None => blog.comment_days,
        Some("") => 0,
        Some(d) => d.parse::<i32>().ok().filter(|d| (0..=36500).contains(d)).ok_or_else(|| AppError::BadRequest("Los días deben ser un número entre 0 y 36500.".into()))?,
    };
    sqlx::query("UPDATE blogs SET title = ?, description = ?, comments_default = ?, moderate_comments = ?, comment_days = ?, share_x = ? WHERE id = ?")
        .bind(titulo)
        .bind(f.descripcion.trim().chars().take(300).collect::<String>())
        .bind(comments)
        .bind(modo)
        .bind(dias)
        .bind(f.compartir_x.is_some())
        .bind(blog.id)
        .execute(&st.db)
        .await?;
    if f.aplicar_todos.is_some() {
        sqlx::query("UPDATE posts SET comments_enabled = ? WHERE blog_id = ?").bind(comments).bind(blog.id).execute(&st.db).await?;
    }
    rebuild(&st, blog.id).await?;
    crate::actividad::registrar(&st.db, "ajustes_cambiados", Some(s.user.id), Some(blog.id), "").await;
    Ok(Redirect::to(&format!("/b/{}/ajustes?ok=guardado", blog.name)).into_response())
}

#[derive(Deserialize)]
pub struct MemberForm {
    csrf: String,
    usuario: String,
}

pub async fn add_member(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>, headers: HeaderMap, Form(f): Form<MemberForm>) -> R {
    check_csrf(&st, &s, &headers, &f.csrf)?;
    let blog = owner_access(&st, &s, &name).await?;
    let uid: Option<i64> = sqlx::query_scalar("SELECT id FROM users WHERE username = ? AND disabled = 0")
        .bind(f.usuario.trim())
        .fetch_optional(&st.db)
        .await?;
    let Some(uid) = uid else { return Ok(Redirect::to(&format!("/b/{}/ajustes?ok=no-existe", blog.name)).into_response()) };
    sqlx::query("INSERT IGNORE INTO blog_members (blog_id, user_id, role) VALUES (?, ?, 'author')")
        .bind(blog.id)
        .bind(uid)
        .execute(&st.db)
        .await?;
    crate::actividad::registrar(&st.db, "autor_anadido", Some(s.user.id), Some(blog.id), f.usuario.trim()).await;
    Ok(Redirect::to(&format!("/b/{}/ajustes?ok=miembro", blog.name)).into_response())
}

pub async fn remove_member(State(st): State<AppState>, Auth(s): Auth, Path((name, uid)): Path<(String, i64)>, headers: HeaderMap, Form(f): Form<CsrfOnly>) -> R {
    check_csrf(&st, &s, &headers, &f.csrf)?;
    let blog = owner_access(&st, &s, &name).await?;
    // nunca dejar un blog sin dueño
    sqlx::query("DELETE FROM blog_members WHERE blog_id = ? AND user_id = ? AND role = 'author'")
        .bind(blog.id)
        .bind(uid)
        .execute(&st.db)
        .await?;
    Ok(Redirect::to(&format!("/b/{}/ajustes?ok=quitado", blog.name)).into_response())
}

#[derive(Deserialize)]
pub struct DeleteBlogForm {
    csrf: String,
    confirmar: String,
}

pub async fn delete_blog(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>, headers: HeaderMap, Form(f): Form<DeleteBlogForm>) -> R {
    check_csrf(&st, &s, &headers, &f.csrf)?;
    let blog = owner_access(&st, &s, &name).await?;
    if f.confirmar.trim() != blog.name {
        return Err(AppError::BadRequest("Para borrar el blog escribe su nombre exacto.".into()));
    }
    let legacy: Option<i64> = sqlx::query_scalar("SELECT legacy_mt_id FROM blogs WHERE id = ?").bind(blog.id).fetch_one(&st.db).await?;
    sqlx::query("DELETE FROM blogs WHERE id = ?").bind(blog.id).execute(&st.db).await?;
    generator::remove_blog_dir(&st.cfg, &blog.name, legacy.is_some())?;
    crate::actividad::registrar(&st.db, "blog_borrado", Some(s.user.id), None, &blog.name).await;
    if let Err(e) = crate::portada::generar(&st.cfg, &st.db).await {
        tracing::warn!("no se pudo generar la portada: {e:#}");
    }
    Ok(Redirect::to("/?ok=blog-borrado").into_response())
}

// ===================== comentarios =====================

#[derive(Serialize, sqlx::FromRow)]
struct CommentRow {
    id: i64,
    author_name: String,
    author_email: String,
    author_url: String,
    body: String,
    status: String,
    created_at: chrono::NaiveDateTime,
    ip: String,
    country: String,
    city: String,
    post_id: i64,
    post_title: String,
}

#[derive(Deserialize, Default)]
pub struct CommentsQ {
    #[serde(default)]
    estado: String,
    #[serde(default)]
    ok: String,
    /// cursor del último comentario ya visto: `<AAAAMMDDhhmmss>_<id>`
    #[serde(default)]
    despues: String,
}

/// Comentarios por tanda en la moderación (antes, solo los 200 más nuevos de cada estado).
const COMENTARIOS_TANDA: i64 = 100;

/// Una tanda de comentarios del blog en un estado, del más nuevo al más viejo, después del cursor
/// `<AAAAMMDDhhmmss>_<id>` (keyset por fecha e id), y el cursor de la siguiente si quedan más.
async fn tanda_comentarios(st: &AppState, blog: &Blog, estado: &str, despues: Option<(chrono::NaiveDateTime, i64)>) -> Result<(Vec<Value>, Option<String>), AppError> {
    let (f, id) = despues.unwrap_or((fecha_cursor(None), 0));
    let mut rows = sqlx::query_as::<_, CommentRow>(
        "SELECT c.id, c.author_name, c.author_email, c.author_url, c.body, c.status, c.created_at, c.ip, c.country, c.city, p.id AS post_id, p.title AS post_title
         FROM comments c JOIN posts p ON p.id = c.post_id WHERE p.blog_id = ? AND c.status = ?
           AND (? OR c.created_at < ? OR (c.created_at = ? AND c.id < ?))
         ORDER BY c.created_at DESC, c.id DESC LIMIT ?",
    )
    .bind(blog.id)
    .bind(estado)
    .bind(despues.is_none())
    .bind(f)
    .bind(f)
    .bind(id)
    .bind(COMENTARIOS_TANDA + 1)
    .fetch_all(&st.db)
    .await?;
    let siguiente = if rows.len() as i64 > COMENTARIOS_TANDA {
        rows.truncate(COMENTARIOS_TANDA as usize);
        rows.last().map(|c| format!("{}_{}", c.created_at.format("%Y%m%d%H%M%S"), c.id))
    } else {
        None
    };
    let rows = rows
        .into_iter()
        .map(|c| context! { date => generator::fecha_larga(&c.created_at), ..Value::from(Serde(&c)) })
        .collect();
    Ok((rows, siguiente))
}

fn leer_cursor_comentarios(c: &str) -> Option<(chrono::NaiveDateTime, i64)> {
    let (f, id) = c.trim().split_once('_')?;
    Some((chrono::NaiveDateTime::parse_from_str(f, "%Y%m%d%H%M%S").ok()?, id.parse().ok()?))
}

fn estado_comentarios(e: &str) -> String {
    match e {
        "approved" | "spam" => e.to_string(),
        _ => "pending".to_string(),
    }
}

pub async fn comments_list(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>, Query(q): Query<CommentsQ>) -> R {
    let blog = owner_access(&st, &s, &name).await?;
    // abrir los comentarios los deja leídos (antes de leerlos de la base: lo que se marca, sale aquí)
    let visto_hasta = db::marcar_comentarios_leidos(&st.db, s.user.id, blog.id).await?;
    let estado = estado_comentarios(&q.estado);
    // ?despues=: la página siguiente entera, para «Ver más» sin JS
    let despues = leer_cursor_comentarios(&q.despues);
    let (rows, siguiente) = tanda_comentarios(&st, &blog, &estado, despues).await?;
    let pending: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM comments c JOIN posts p ON p.id = c.post_id WHERE p.blog_id = ? AND c.status = 'pending'")
        .bind(blog.id)
        .fetch_one(&st.db)
        .await?;
    page("comments.html", context! { blog => Serde(&blog), role => "owner", comments => rows, estado => estado, ok => q.ok, pending => pending, siguiente => siguiente, continuacion => despues.is_some(), visto_hasta => visto_hasta, ..base(&st, &s).await? })
}

/// GET /b/{blog}/comentarios/mas?estado=…&despues=<cursor>: los comentarios siguientes, como
/// fragmento HTML (`<div data-siguiente>`), para el scroll infinito de lista.js.
pub async fn mas_comentarios(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>, Query(q): Query<CommentsQ>) -> R {
    let blog = owner_access(&st, &s, &name).await?;
    let estado = estado_comentarios(&q.estado);
    let despues = leer_cursor_comentarios(&q.despues).ok_or_else(|| AppError::BadRequest("Falta el cursor".into()))?;
    let (rows, siguiente) = tanda_comentarios(&st, &blog, &estado, Some(despues)).await?;
    page("comentarios_items.html", context! { blog => Serde(&blog), comments => rows, estado => estado, siguiente => siguiente, fragmento => true, ..base(&st, &s).await? })
}

pub async fn moderate_comment(
    State(st): State<AppState>,
    Auth(s): Auth,
    Path((name, id, accion)): Path<(String, i64, String)>,
    headers: HeaderMap,
    Form(f): Form<CsrfOnly>,
) -> R {
    check_csrf(&st, &s, &headers, &f.csrf)?;
    let blog = owner_access(&st, &s, &name).await?;
    let belongs: Option<String> = sqlx::query_scalar(
        "SELECT c.status FROM comments c JOIN posts p ON p.id = c.post_id WHERE c.id = ? AND p.blog_id = ?",
    )
    .bind(id)
    .bind(blog.id)
    .fetch_optional(&st.db)
    .await?;
    let Some(before) = belongs else { return Err(AppError::NotFound) };
    match accion.as_str() {
        "aprobar" => sqlx::query("UPDATE comments SET status = 'approved' WHERE id = ?").bind(id).execute(&st.db).await?,
        "spam" => sqlx::query("UPDATE comments SET status = 'spam' WHERE id = ?").bind(id).execute(&st.db).await?,
        "pendiente" => sqlx::query("UPDATE comments SET status = 'pending' WHERE id = ?").bind(id).execute(&st.db).await?,
        "borrar" => sqlx::query("DELETE FROM comments WHERE id = ?").bind(id).execute(&st.db).await?,
        _ => return Err(AppError::NotFound),
    };
    // la página cambia si el comentario estaba o pasa a estar publicado
    if before == "approved" || accion == "aprobar" {
        actualizar(&st, blog.id).await?;
    }
    crate::actividad::registrar(&st.db, &format!("comentario_{accion}"), Some(s.user.id), Some(blog.id), "").await;
    Ok(Redirect::to(&format!("/b/{}/comentarios?estado={before}&ok={accion}", blog.name)).into_response())
}

async fn validate_new_blog(st: &AppState, s: &Session, name: &str, titulo: &str) -> Result<Result<(), String>, AppError> {
    if !s.user.email_verified && !s.user.is_admin {
        return Ok(Err("Antes de crear un blog tienes que confirmar tu email.".into()));
    }
    if let Err(m) = render::valid_blog_name(name) {
        return Ok(Err(m.into()));
    }
    if titulo.is_empty() || titulo.chars().count() > 100 {
        return Ok(Err("Pon un título (máximo 100 caracteres).".into()));
    }
    let taken: Option<String> =
        sqlx::query_scalar("SELECT name FROM blogs WHERE name = ? UNION SELECT name FROM reserved_names WHERE name = ?")
            .bind(name)
            .bind(name)
            .fetch_optional(&st.db)
            .await?;
    if taken.is_some() {
        return Ok(Err(format!("{name}.{} ya está cogido.", st.cfg.base_domain)));
    }
    Ok(Ok(()))
}
