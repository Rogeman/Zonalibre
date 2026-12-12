//! Comentarios: el formulario vive en el panel (/comentar/{post}) con antispam (antispam.rs).
//! Las páginas estáticas de los blogs enlazan a él y, con JavaScript, lo abren dentro de la propia
//! entrada (templates/blog/comentar.js, que va en el mismo script que editar.js):
//! `GET /comentar/{post}/token` da el token del formulario y el POST con `ajax=1` contesta en JSON.
//! Las dos cosas solo con CORS para la dirección del blog de la entrada. Sin JavaScript, el enlace
//! lleva a la página del panel de siempre.

use super::{check_origin, client_ip, page, AppError, AppState};
use crate::antispam;
use crate::db;
use crate::generator;
use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use minijinja::context;
use serde::Deserialize;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::time::Duration;

#[derive(Deserialize, Default)]
pub struct CommentForm {
    #[serde(default)]
    nombre: String,
    #[serde(default)]
    email: String,
    #[serde(default)]
    web: String,
    #[serde(default)]
    texto: String,
    /// Campo trampa: está oculto, solo lo rellenan los bots.
    #[serde(default)]
    sitio: String,
    /// Token firmado del formulario (ver antispam.rs)
    #[serde(default)]
    token: String,
    /// Solución de la prueba de trabajo
    #[serde(default)]
    pow: String,
    /// "1": enviado desde la página del blog (comentar.js); se contesta en JSON
    #[serde(default)]
    ajax: String,
}

fn unix() -> i64 {
    chrono::Utc::now().timestamp()
}

/// Cuenta un envío rechazado por el antispam (se ve en /admin/monitor).
pub(super) async fn rechazado(st: &AppState, motivo: &str) {
    let r = sqlx::query("INSERT INTO comment_rejects (day, reason, n) VALUES (?, ?, 1) ON DUPLICATE KEY UPDATE n = n + 1")
        .bind(db::now().date())
        .bind(motivo)
        .execute(&st.db)
        .await;
    if let Err(e) = r {
        tracing::warn!("no se pudo contar el rechazo: {e}");
    }
}

/// Entrada publicada, su blog y la URL de la entrada
async fn entrada(st: &AppState, post_id: i64) -> Result<(db::Post, db::Blog, String), AppError> {
    let post = db::post_by_id(&st.db, post_id).await?.filter(|p| p.status == "published").ok_or(AppError::NotFound)?;
    let blog = db::blog_by_id(&st.db, post.blog_id).await?.ok_or(AppError::NotFound)?;
    let url = format!("{}{}", st.cfg.blog_url(&blog.name), generator::post_path(&post));
    Ok((post, blog, url))
}

fn cerrados(post_url: &str) -> Result<Response, AppError> {
    page("message.html", context! { title => "Comentarios cerrados", message => "Esta entrada ya no admite comentarios.", back => post_url })
}

/// Lo que se dice bajo el formulario según la moderación del blog
fn aviso_moderacion(modo: i8) -> &'static str {
    match modo {
        1 => "Tu comentario se revisará antes de publicarse.",
        2 => "Si es tu primer comentario aquí o lleva enlaces, se revisará antes de publicarse; si no, se publicará al momento.",
        _ => "Tu comentario se publicará al momento. Si parece publicidad o trae varios enlaces, se revisará antes.",
    }
}

fn formulario(st: &AppState, post: &db::Post, blog: &db::Blog, post_url: &str, huella: &str, f: &CommentForm, error: Option<&str>) -> Result<Response, AppError> {
    let token = antispam::token(&st.cfg.ip_key, post.id, unix(), huella);
    let mut res = page("comentar.html", context! {
        post_title => &post.title, blog_title => &blog.title, post_url => post_url, post_id => post.id,
        token => token, bits => antispam::POW_BITS, aviso => aviso_moderacion(blog.moderate_comments),
        nombre => &f.nombre, email => &f.email, web => &f.web, texto => &f.texto, error => error,
    })?;
    res.headers_mut().insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    Ok(res)
}

/// GET /comentar/{post}: formulario para comentar una entrada
pub async fn form(
    State(st): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(post_id): Path<i64>,
) -> Result<Response, AppError> {
    let (post, blog, post_url) = entrada(&st, post_id).await?;
    if !db::comentarios_abiertos(&blog, post.comments_enabled, post.published_at) {
        return cerrados(&post_url);
    }
    let ip = client_ip(&st, &headers, addr);
    if !st.limiter.allow("formulario_comentario", ip, 30, Duration::from_secs(600)) {
        return Err(AppError::TooMany);
    }
    let huella = crate::geo::huella(&ip.to_string());
    formulario(&st, &post, &blog, &post_url, &huella.hash, &CommentForm::default(), None)
}

/// JSON con CORS solo para `origen` (la dirección del blog)
fn json(code: StatusCode, origen: Option<&str>, cuerpo: Value) -> Response {
    super::editar::respuesta(code, origen, cuerpo)
}

/// GET /comentar/{post}/token: lo que necesita el formulario dentro de la página del blog
/// (token firmado, bits de la prueba de trabajo y el aviso de moderación). Igual que el GET del
/// formulario, cuenta para su límite.
pub async fn token(
    State(st): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(post_id): Path<i64>,
) -> Response {
    let (post, blog, _) = match entrada(&st, post_id).await {
        Ok(x) => x,
        Err(AppError::NotFound) => return json(StatusCode::NOT_FOUND, None, json!({ "error": "No encontrado." })),
        Err(e) => return e.into_response(),
    };
    let Some(origen) = super::editar::origen_del_blog(&st, &headers, &blog.name) else {
        return json(StatusCode::FORBIDDEN, None, json!({ "error": "No permitido." }));
    };
    let o = Some(origen.as_str());
    if !db::comentarios_abiertos(&blog, post.comments_enabled, post.published_at) {
        return json(StatusCode::OK, o, json!({ "cerrados": true, "error": "Esta entrada ya no admite comentarios." }));
    }
    let ip = client_ip(&st, &headers, addr);
    if !st.limiter.allow("formulario_comentario", ip, 30, Duration::from_secs(600)) {
        return json(StatusCode::TOO_MANY_REQUESTS, o, json!({ "error": "Demasiados intentos. Espera unos minutos." }));
    }
    let huella = crate::geo::huella(&ip.to_string());
    json(StatusCode::OK, o, json!({
        "token": antispam::token(&st.cfg.ip_key, post.id, unix(), &huella.hash),
        "bits": antispam::POW_BITS,
        "espera": antispam::MIN_SEGUNDOS,
        "aviso": aviso_moderacion(blog.moderate_comments),
    }))
}

pub async fn submit(
    State(st): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(post_id): Path<i64>,
    Form(f): Form<CommentForm>,
) -> Result<Response, AppError> {
    if f.ajax != "1" {
        return procesar(&st, addr, &headers, post_id, &f, None).await;
    }
    // desde la página del blog: solo su dirección, y todo en JSON
    let (_, blog, _) = match entrada(&st, post_id).await {
        Ok(x) => x,
        Err(AppError::NotFound) => return Ok(json(StatusCode::NOT_FOUND, None, json!({ "error": "Esta entrada no existe." }))),
        Err(e) => return Err(e),
    };
    let Some(origen) = super::editar::origen_del_blog(&st, &headers, &blog.name) else {
        return Ok(json(StatusCode::FORBIDDEN, None, json!({ "error": "No permitido." })));
    };
    let mut salida = Salida::default();
    match procesar(&st, addr, &headers, post_id, &f, Some(&mut salida)).await {
        Ok(_) => Ok(json(StatusCode::OK, Some(&origen), salida.0)),
        Err(AppError::TooMany) => Ok(json(StatusCode::TOO_MANY_REQUESTS, Some(&origen), json!({ "error": "Demasiados comentarios seguidos. Espera unos minutos." }))),
        Err(e) => {
            if let AppError::Internal(e) = &e {
                tracing::error!("comentario desde el blog: {e:#}");
            }
            Ok(json(StatusCode::INTERNAL_SERVER_ERROR, Some(&origen), json!({ "error": "Algo ha fallado. Vuelve a intentarlo." })))
        }
    }
}

/// La respuesta en JSON de un envío desde la página del blog (la rellena `procesar`)
#[derive(Default)]
struct Salida(Value);

/// Formulario de las plantillas de Movable Type (POST <CGIPath>mt-comments.cgi): solo interesa entry_id.
#[derive(Deserialize)]
pub struct MtCommentForm {
    #[serde(default)]
    entry_id: String,
}

/// entry_id de las plantillas (MTEntryID) -> id de la entrada
async fn post_de_mt(st: &AppState, entry_id: &str) -> Result<i64, AppError> {
    let n: i64 = entry_id.trim().parse().map_err(|_| AppError::NotFound)?;
    if n >= crate::mt::NEW_ID_OFFSET {
        return Ok(n - crate::mt::NEW_ID_OFFSET);
    }
    sqlx::query_scalar("SELECT id FROM posts WHERE legacy_mt_id = ?").bind(n).fetch_optional(&st.db).await?.ok_or(AppError::NotFound)
}

/// POST mt-comments.cgi: el formulario viejo de Movable Type ya no se acepta (casi todo
/// lo que llega así es spam). A una persona con una página vieja se le manda al nuevo.
pub async fn mt_submit(State(st): State<AppState>, Form(f): Form<MtCommentForm>) -> Result<Response, AppError> {
    rechazado(&st, "formulario_viejo").await;
    let post_id = post_de_mt(&st, &f.entry_id).await?;
    let mut res = page("message.html", context! {
        title => "Formulario antiguo",
        message => "Esta página usa un formulario de comentarios que ya no funciona. Vuelve a escribir tu comentario en el nuevo formulario.",
        back => format!("/comentar/{post_id}"),
    })?;
    *res.status_mut() = axum::http::StatusCode::GONE;
    Ok(res)
}

#[derive(Deserialize)]
pub struct MtQuery {
    #[serde(default)]
    entry_id: String,
    #[serde(default)]
    search: String,
    #[serde(default, rename = "IncludeBlogs")]
    include_blogs: String,
}

/// GET mt-comments.cgi?entry_id=N (los antiguos enlaces "Comentarios" en ventana): a la entrada
pub async fn mt_comments_get(State(st): State<AppState>, Query(q): Query<MtQuery>) -> Result<Response, AppError> {
    let post_id = post_de_mt(&st, &q.entry_id).await?;
    let post = db::post_by_id(&st.db, post_id).await?.filter(|p| p.status == "published").ok_or(AppError::NotFound)?;
    let blog = db::blog_by_id(&st.db, post.blog_id).await?.ok_or(AppError::NotFound)?;
    Ok(Redirect::to(&format!("{}{}#comments", st.cfg.blog_url(&blog.name), generator::post_path(&post))).into_response())
}

/// GET mt-search.cgi?search=...&IncludeBlogs=ID: los blogs son estáticos; se busca en DuckDuckGo dentro del blog
pub async fn mt_search(State(st): State<AppState>, Query(q): Query<MtQuery>) -> Result<Response, AppError> {
    let host = match q.include_blogs.split(',').next().and_then(|x| x.trim().parse::<i64>().ok()) {
        Some(id) => match db::blog_by_id(&st.db, id).await? {
            Some(b) => format!("{}.{}", b.name, st.cfg.base_domain),
            None => st.cfg.base_domain.clone(),
        },
        None => st.cfg.base_domain.clone(),
    };
    let consulta = format!("site:{host} {}", q.search.trim());
    let enc: String = consulta.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    Ok(Redirect::to(&format!("https://duckduckgo.com/?q={enc}")).into_response())
}

/// Procesa un envío. Con `ajax`, en vez de páginas deja ahí el JSON que se contesta:
/// `{"estado": "publicado", "comentario": {...}}`, `{"estado": "pendiente", "mensaje"}` o
/// `{"error", "token"?}` (con token nuevo cuando el que había ya no sirve).
async fn procesar(st: &AppState, addr: SocketAddr, headers: &HeaderMap, post_id: i64, f: &CommentForm, mut ajax: Option<&mut Salida>) -> Result<Response, AppError> {
    let (post, blog, post_url) = entrada(st, post_id).await?;
    // El formulario está en el propio panel (o en la página del blog, comprobado en `submit`).
    if ajax.is_none() {
        check_origin(st, headers)?;
    }
    let vacio = || -> Result<Response, AppError> { Ok(().into_response()) };
    if !db::comentarios_abiertos(&blog, post.comments_enabled, post.published_at) {
        if let Some(a) = ajax.as_deref_mut() {
            a.0 = json!({ "error": "Esta entrada ya no admite comentarios.", "cerrados": true });
            return vacio();
        }
        return cerrados(&post_url);
    }
    let ip = client_ip(st, headers, addr);
    let huella = crate::geo::huella(&ip.to_string());
    // el formulario otra vez con un aviso; desde el blog, el aviso (y un token nuevo si hace falta)
    let error = |a: Option<&mut Salida>, msg: &str, nuevo: bool| -> Result<Response, AppError> {
        match a {
            Some(a) => {
                a.0 = json!({ "error": msg });
                if nuevo {
                    a.0["token"] = json!(antispam::token(&st.cfg.ip_key, post.id, unix(), &huella.hash));
                }
                vacio()
            }
            None => formulario(st, &post, &blog, &post_url, &huella.hash, f, Some(msg)),
        }
    };
    if !f.sitio.is_empty() {
        // bot: fingimos que ha ido bien
        rechazado(st, "trampa").await;
        if let Some(a) = ajax.as_deref_mut() {
            a.0 = json!({ "estado": "pendiente", "mensaje": "Tu comentario se publicará cuando lo revise el autor del blog." });
            return vacio();
        }
        return Ok(Redirect::to(&format!("{post_url}#comentarios")).into_response());
    }
    let nonce = match antispam::verificar(&st.cfg.ip_key, &f.token, &f.pow, post.id, unix(), &huella.hash) {
        Ok(n) => n,
        Err(r) => {
            rechazado(st, r.clave()).await;
            let (msg, nuevo) = match r {
                antispam::Rechazo::Rapido => ("Has enviado el comentario demasiado deprisa. Espera unos segundos y vuelve a enviarlo.", false),
                antispam::Rechazo::Trabajo => ("Tu navegador no ha terminado de preparar el envío (hace falta JavaScript). Espera un momento y vuelve a enviarlo.", false),
                _ => ("El formulario ha caducado o no es válido. Vuelve a enviarlo desde aquí.", true),
            };
            return error(ajax, msg, nuevo);
        }
    };
    if !st.limiter.allow("comentario", ip, 5, Duration::from_secs(600)) {
        return Err(AppError::TooMany);
    }
    let nombre = f.nombre.trim();
    let texto = f.texto.trim();
    if nombre.is_empty() || nombre.chars().count() > 60 || texto.is_empty() || texto.chars().count() > 5000 {
        return error(ajax, "Hacen falta un nombre (máx. 60 caracteres) y un comentario (máx. 5000).", false);
    }
    // cada token sirve una sola vez
    let nuevo = sqlx::query("INSERT IGNORE INTO comment_tokens (nonce, used_at) VALUES (?, ?)").bind(&nonce).bind(db::now()).execute(&st.db).await?;
    if nuevo.rows_affected() == 0 {
        rechazado(st, "repetido").await;
        return error(ajax, "Este formulario ya se envió. Si quieres mandar otro comentario, envíalo de nuevo desde aquí.", true);
    }
    sqlx::query("DELETE FROM comment_tokens WHERE used_at < ?").bind(db::now() - chrono::Duration::seconds(antispam::MAX_SEGUNDOS + 3600)).execute(&st.db).await?;
    let web = normalizar_web(&f.web);
    let email = f.email.trim();
    // ¿Ha publicado ya algún comentario aprobado (mismo email o misma huella)?
    let conocido: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM comments WHERE status = 'approved' AND ((author_email <> '' AND author_email = ?) OR (ip <> '' AND ip = ?)))",
    )
    .bind(email)
    .bind(&huella.hash)
    .fetch_one(&st.db)
    .await?;
    let status = clasificar(nombre, &web, texto, conocido, blog.moderate_comments);
    let ins = sqlx::query("INSERT INTO comments (post_id, author_name, author_email, author_url, body, status, ip, country, city) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)")
        .bind(post.id)
        .bind(nombre)
        .bind(f.email.trim().chars().take(120).collect::<String>())
        .bind(&web)
        .bind(texto)
        .bind(status)
        .bind(&huella.hash)
        .bind(&huella.pais)
        .bind(&huella.ciudad)
        .execute(&st.db)
        .await?;
    crate::actividad::registrar_ip(&st.db, &format!("comentario_{status}"), None, Some(blog.id), &format!("{nombre} en «{}»", post.title), Some(&ip.to_string())).await;
    if status == "approved" {
        generator::actualizar_blog(&st.cfg, &st.db, blog.id).await?;
        if let Some(a) = ajax {
            // lo mismo que pinta post.html, para ponerlo en la página sin recargarla
            let id = ins.last_insert_id();
            let url = if web.starts_with("http://") || web.starts_with("https://") { web.clone() } else { String::new() };
            a.0 = json!({ "estado": "publicado", "comentario": {
                "id": id, "nombre": nombre, "url": url,
                "fecha": generator::fecha_larga(&db::now()), "html": crate::render::comment_html(texto),
            }});
            return vacio();
        }
        return Ok(Redirect::to(&format!("{post_url}#comentarios")).into_response());
    }
    if let Some(a) = ajax {
        a.0 = json!({ "estado": "pendiente", "mensaje": "¡Gracias! Tu comentario se publicará cuando lo revise el autor del blog." });
        return vacio();
    }
    page("message.html", context! {
        title => "¡Gracias!",
        message => "Tu comentario se publicará cuando lo revise el autor del blog.",
        back => post_url,
    })
}

fn cirilico(c: char) -> bool {
    ('\u{0400}'..='\u{04FF}').contains(&c)
}

/// Letras de alfabetos no latinos (griego, cirílico, hebreo, árabe, tailandés, chino, japonés,
/// coreano): los blogs son en español y casi todo lo que llega así es spam.
fn no_latino(c: char) -> bool {
    matches!(c, '\u{0370}'..='\u{052F}' | '\u{0590}'..='\u{06FF}' | '\u{0E00}'..='\u{0E7F}' | '\u{3040}'..='\u{30FF}' | '\u{3400}'..='\u{9FFF}' | '\u{AC00}'..='\u{D7AF}')
}

fn re(cell: &'static std::sync::OnceLock<regex::Regex>, patron: &str) -> &'static regex::Regex {
    cell.get_or_init(|| regex::Regex::new(patron).unwrap())
}

/// Enlaces: URLs completas o un dominio suelto con una terminación típica del spam.
fn re_enlace() -> &'static regex::Regex {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    re(&R, r#"(?i)(?:https?://|www\.)[^\s<>"']+|\b[a-z0-9-]+\.(?:com|net|org|ru|info|biz|xyz|top|online|site|store|shop|io|co|me|tk|pl|at|cc|to|app|live|markets?|exchange)\b"#)
}

/// Lo que anuncia el spam (farmacia, casinos y apuestas, porno, préstamos, SEO, imitaciones,
/// descargas...). Se busca en el nombre, en la web y en los enlaces del comentario.
fn re_anuncio() -> &'static regex::Regex {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    re(&R, r"(?i)viagra|\bcialis|levitra|pharmacy|\bpharma\b|apteka|\bpills?\b|casino|poker|holdem|blackjack|roulette|\bslots\b|betting|bet365|1xbet|1hbet|promokod|\bporn(?:hub|star|s|o)?\b|[a-z0-9]porn|porn[-.]|\bsex(?:y|[^a-z\u{00e0}-\u{00ff}]|$)|\brape\b|incest|bestiality|fetish|\bescorts?\b|shemale|\bnude\b|\bteens\b|cumshot|\bdebt\b|\bloans?\b|payday|mortgage|insurance|forex|crypto|bitcoin|\bseo\b|backlink|\breplicas?\b|\boutlet\b|moncler|belstaff|woolrich|barbour|peuterey|canada.?goose|\buggs?\b|louis.?vuitton|michael.?kors|ray.?ban|oakley|jordans|cheap|discount|wholesale|\bdating\b|webcam|essay|keygen|ringtone|phentermin|xanax|tramadol|valium|glucophage|lipitor|propecia|adipex|0day|kraken|tripscan")
}

/// Las mismas palabras, más estrictas, para el texto del comentario (en español se habla de
/// «poker» o de «outlet» sin ser spam: solo cuentan si además hay enlaces).
fn re_anuncio_texto() -> &'static regex::Regex {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    re(&R, r"(?i)\b(?:viagra|cialis|levitra|phentermine|adipex|xanax|tramadol|valium|propecia|fioricet|pharmacy|online casino|casino online|casinos? (?:bonus|games?|sites?)|poker online|online poker|texas hold.?em|blackjack|roulette|slots?|betting|bet9ja|1xbet|sportsbook|porn|pornhub|xnxx|xvideos|hentai|nude|escorts?|shemale|penis|enlargement|payday|loans?|mortgage|insurance|forex|bitcoins?|crypto|seo|backlinks?|link building|louis vuitton|uggs?|michael kors|ray ban|rayban|nike air|air max|oakley|cheap|discount|wholesale|weight loss|diet pills|promo ?code|promokod|essay writing|writing service|keygen|serial key|free download|ringtones?|online dating|webcams?|vpn|0daymusic|kraken|tripscan|megamarket|telegra\.ph)\b")
}

/// Frases de elogio genérico en inglés, las del spam de toda la vida («great post», «visit my site»...).
fn re_elogio() -> &'static regex::Regex {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    re(&R, r"(?i)great (?:post|article|blog|site|job|work)|nice (?:post|article|blog|site)|your (?:blog|site|website|web site|article|post|writing)|this (?:blog|site|website|web site|article|post|paragraph|piece of writing)|bookmark|rss feed|keep (?:it )?up|visit my|check out my|my (?:web ?site|web-site|webpage|blog|homepage|web page)|feel free to|look at my|i have joined|fastidious|very informative|well written|thanks for (?:sharing|the post|this)|i (?:really )?(?:like|love|enjoy(?:ed)?) (?:this|your|reading)|wonderful (?:post|blog|site)|awesome (?:post|blog|site)|informative|exchanging links|guest (?:post|writ)|this is (?:really|very|a) ")
}

const PALABRAS_ES: &[&str] = &[
    "de", "la", "que", "el", "en", "y", "los", "se", "del", "las", "un", "por", "con", "no", "una", "su", "para", "es", "al", "lo", "como", "más", "mas",
    "pero", "sus", "le", "ya", "este", "sí", "si", "porque", "esta", "muy", "sin", "sobre", "también", "tambien", "me", "hasta", "hay", "donde", "quien",
    "desde", "todo", "nos", "uno", "les", "ni", "ese", "eso", "ante", "ellos", "esto", "mí", "antes", "algunos", "qué", "unos", "yo", "otro", "él", "tanto",
    "esa", "estos", "mucho", "nada", "cual", "poco", "ella", "estar", "estas", "algo", "mi", "mis", "tú", "te", "ti", "tu", "tus", "os", "gracias", "hola",
    "pues", "bueno", "ha", "he", "has", "era", "fue", "son", "está", "estoy", "vez", "cuando", "así", "bien", "jaja", "jajaja", "jeje", "q", "xd", "pq", "tb", "ke",
];
const PALABRAS_EN: &[&str] = &[
    "the", "and", "you", "your", "is", "are", "this", "that", "it", "to", "of", "for", "with", "have", "was", "my", "on", "be", "will", "very", "post",
    "blog", "great", "article", "site", "website", "thanks", "really", "just", "more", "about", "what", "i'm", "it's", "can", "these", "thank", "would",
    "some", "here", "from", "i",
];

/// Cuántas palabras corrientes del español y del inglés tiene el texto.
fn idioma(texto: &str) -> (usize, usize) {
    let t = texto.to_lowercase();
    let palabras = t.split(|c: char| !(c.is_alphabetic() || c == '\'')).filter(|w| !w.is_empty());
    let (mut es, mut en) = (0, 0);
    for w in palabras {
        es += PALABRAS_ES.contains(&w) as usize;
        en += PALABRAS_EN.contains(&w) as usize;
    }
    (es, en)
}

/// Cómo se publican los comentarios de un blog (columna blogs.moderate_comments).
pub const PUBLICAR: i8 = 0;
pub const REVISAR_TODOS: i8 = 1;
pub const REVISAR_NUEVOS: i8 = 2;

/// Estado de un comentario nuevo: "spam", "pending" (a revisar) o "approved".
/// `conocido`: quien escribe ya tiene algún comentario publicado (mismo email o misma huella).
///
/// Es spam lo que anuncia algo (farmacia, casinos, porno, préstamos, SEO, imitaciones...) en el
/// nombre, la web o los enlaces; lo escrito en otro alfabeto (cirílico, chino...); lo que trae
/// muchos enlaces o BBCode; y el elogio genérico en inglés con enlace («great post, visit my site»).
/// Es dudoso (Pendientes) lo de alguien nuevo con varios enlaces, solo un enlace, palabras de
/// spam, HTML de enlaces o en inglés con enlace. Lo demás se publica, según el modo del blog.
pub fn clasificar(nombre: &str, web: &str, texto: &str, conocido: bool, modo: i8) -> &'static str {
    let t = texto.to_lowercase();
    let enlaces: Vec<&str> = re_enlace().find_iter(texto).map(|m| m.as_str()).collect();
    let n_enl = enlaces.len();
    let letras = texto.chars().filter(|c| c.is_alphabetic()).count();
    let cir = texto.chars().filter(|c| cirilico(*c)).count();
    let otras = texto.chars().filter(|c| no_latino(*c)).count();
    let (es, en) = idioma(texto);
    let ingles = en >= 2 && en > es;
    let con_web = !web.trim().is_empty();
    let web_ajena = {
        let w = web.to_ascii_lowercase();
        let host = w.split("://").nth(1).unwrap_or(&w).split(['/', '?', '#']).next().unwrap_or("").to_string();
        !(host == "zonalibre.org" || host.ends_with(".zonalibre.org"))
    };
    let html = t.contains("<a ") || t.contains("href=");
    let anuncio_texto = re_anuncio_texto().find_iter(texto).count() + re_anuncio_texto().find_iter(web).count();
    let elogio = re_elogio().is_match(texto);
    let resto_letras = re_enlace().replace_all(texto, " ").chars().filter(|c| c.is_alphabetic()).count();
    let solo_enlace = n_enl >= 1 && resto_letras < 20;
    let numero_delante = {
        let d = texto.trim_start().chars().take_while(|c| c.is_ascii_digit()).count();
        (3..=5).contains(&d) && texto.trim_start().chars().nth(d) == Some(' ') && es < 2
    };

    let spam = (n_enl > 3 && es < 3)
        || n_enl > 8
        || t.contains("[url")
        || t.contains("[link=")
        || (letras > 0 && cir * 100 / letras > 30)
        || (letras > 0 && otras * 100 / letras > 30)
        || nombre.chars().any(cirilico)
        || re_anuncio().is_match(nombre)
        || (web_ajena && re_anuncio().is_match(web))
        || enlaces.iter().any(|e| re_anuncio().is_match(e))
        || (solo_enlace && !conocido && es == 0)
        || (numero_delante && (con_web || n_enl > 0))
        || (anuncio_texto >= 2 && (con_web || n_enl > 0))
        || (ingles && (con_web || n_enl > 0) && (elogio || anuncio_texto > 0 || html))
        || (html && (n_enl > 0 || con_web) && es < 2);
    if spam {
        return "spam";
    }
    let dudoso = !conocido
        && (solo_enlace || n_enl >= 2 || anuncio_texto > 0 || html || re_enlace().is_match(nombre) || (ingles && (con_web || n_enl > 0 || elogio)));
    let revisar = match modo {
        REVISAR_TODOS => true,
        REVISAR_NUEVOS => !conocido || n_enl > 0,
        _ => dudoso,
    };
    if revisar {
        "pending"
    } else {
        "approved"
    }
}

/// La web que deja quien comenta: sin espacios, con `https://` si no trae esquema y solo
/// http/https con un host válido. Lo demás (`javascript:`, `data:`, sin host...) se queda vacío,
/// sin rechazar el comentario.
pub fn normalizar_web(web: &str) -> String {
    let w: String = web.chars().filter(|c| !c.is_whitespace() && !c.is_control()).collect();
    if w.is_empty() {
        return String::new();
    }
    let lower = w.to_ascii_lowercase();
    let con_esquema = if lower.starts_with("http://") || lower.starts_with("https://") {
        let i = w.find("://").unwrap();
        format!("{}{}", &lower[..i], &w[i..])
    } else if let Some(resto) = w.strip_prefix("//") {
        format!("https://{resto}")
    } else {
        // ¿trae otro esquema (javascript:, data:, ftp://...)? «host:8080» no cuenta como esquema
        if let Some(i) = w.find(':') {
            let esquema = &w[..i];
            let tras = &w[i + 1..];
            let parece_esquema = esquema.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
                && esquema.chars().all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c));
            if parece_esquema && !tras.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                return String::new();
            }
        }
        format!("https://{w}")
    };
    let resto = &con_esquema[con_esquema.find("://").unwrap() + 3..];
    let autoridad = resto.split(['/', '?', '#']).next().unwrap_or("");
    if autoridad.contains(['@', '\\']) {
        return String::new();
    }
    let (host, puerto) = match autoridad.rsplit_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (autoridad, None),
    };
    if let Some(p) = puerto {
        if p.is_empty() || p.len() > 5 || !p.chars().all(|c| c.is_ascii_digit()) {
            return String::new();
        }
    }
    let host = host.strip_suffix('.').unwrap_or(host);
    let etiquetas_ok = host.split('.').all(|e| {
        !e.is_empty() && e.len() <= 63 && !e.starts_with('-') && !e.ends_with('-') && e.chars().all(|c| c.is_alphanumeric() || c == '-')
    });
    let tld_ok = host.rsplit('.').next().is_some_and(|t| t.chars().any(|c| !c.is_ascii_digit()) || host.split('.').count() == 4);
    if host.len() > 253 || !host.contains('.') || !etiquetas_ok || !tld_ok || con_esquema.len() > 200 {
        return String::new();
    }
    con_esquema
}

#[cfg(test)]
mod tests {
    use super::{clasificar, normalizar_web};

    #[test]
    fn web_normalizada() {
        assert_eq!(normalizar_web("roge.zonalibre.org"), "https://roge.zonalibre.org");
        assert_eq!(normalizar_web("  roge.zonalibre.org/ "), "https://roge.zonalibre.org/");
        assert_eq!(normalizar_web("roge. zonalibre.org"), "https://roge.zonalibre.org");
        assert_eq!(normalizar_web("http://example.com/a?b=1#c"), "http://example.com/a?b=1#c");
        assert_eq!(normalizar_web("HTTPS://Example.com/Ruta"), "https://Example.com/Ruta");
        assert_eq!(normalizar_web("//example.com"), "https://example.com");
        assert_eq!(normalizar_web("example.com:8080/x"), "https://example.com:8080/x");
        assert_eq!(normalizar_web("www.ñandú.es"), "https://www.ñandú.es");
        assert_eq!(normalizar_web("192.168.1.10"), "https://192.168.1.10");
        assert_eq!(normalizar_web(""), "");
        assert_eq!(normalizar_web("   "), "");
    }

    #[test]
    fn web_descartada() {
        assert_eq!(normalizar_web("javascript:alert(1)"), "");
        assert_eq!(normalizar_web("JavaScript:alert(1)"), "");
        assert_eq!(normalizar_web("java\tscript:alert(1)"), "");
        assert_eq!(normalizar_web("data:text/html,<script>"), "");
        assert_eq!(normalizar_web("ftp://example.com"), "");
        assert_eq!(normalizar_web("mailto:a@example.com"), "");
        assert_eq!(normalizar_web("https://"), "");
        assert_eq!(normalizar_web("http:///x"), "");
        assert_eq!(normalizar_web("hola"), "");
        assert_eq!(normalizar_web("https://evil.com@example.com"), "");
        assert_eq!(normalizar_web("https://example.com:abc"), "");
        assert_eq!(normalizar_web("https://-mal.com"), "");
        assert_eq!(normalizar_web("https://a..com"), "");
        assert_eq!(normalizar_web("https://<b>.com"), "");
        assert_eq!(normalizar_web(&format!("https://example.com/{}", "x".repeat(200))), "");
    }

    use super::{PUBLICAR, REVISAR_NUEVOS, REVISAR_TODOS};

    fn c(nombre: &str, web: &str, texto: &str, conocido: bool) -> &'static str {
        clasificar(nombre, web, texto, conocido, PUBLICAR)
    }

    #[test]
    fn spam() {
        assert_eq!(c("Justincet", "", "Стоимость эвакуатора межгород https://x.ru", true), "spam");
        assert_eq!(c("Pepe", "", "Great work! [URL=http://x]cheap[/URL]", true), "spam");
        assert_eq!(c("Pepe", "", "a http://1.com http://2.com http://3.com http://4.com", true), "spam");
        assert_eq!(c("Иван", "", "hola", true), "spam");
        // anuncio en el nombre, en la web o en el enlace
        assert_eq!(c("cheap viagra", "", "Muy bueno", false), "spam");
        assert_eq!(c("Delmar", "https://realmoneyonlinecasinocanada.com/x.html", "What's up, I check your blogs on a regular basis.", false), "spam");
        assert_eq!(c("JamesPUp", "", "https://moipozvonochnik.ru/news/1xbet_promokod_bonus__4.html", false), "spam");
        // elogio genérico en inglés con web
        assert_eq!(c("Samara", "https://linktr.ee/x", "This is very interesting, You are a very skilled blogger. I have joined your feed.", false), "spam");
        // solo un enlace, sin nada en español
        assert_eq!(c("Jameswet", "", "https://cherwellcricketleague.com/", false), "spam");
        // chino o japonés
        assert_eq!(c("Ana", "", "東芝 パソコン 激安 通販 電動スク", false), "spam");
        // HTML de enlaces y casi nada en español
        assert_eq!(c("Tammi", "", r#"Very nice <a href="http://x.com">x</a>"#, false), "spam");
        // también se considera spam con el blog en «revisar todos»
        assert_eq!(clasificar("cheap viagra", "", "hola", false, REVISAR_TODOS), "spam");
    }

    #[test]
    fn dudosos() {
        assert_eq!(c("Ana", "", "Mira esto: https://elpais.com/x y esto https://elmundo.es/y", false), "pending");
        assert_eq!(c("Ana", "", "Si necesitas un préstamo con buen seguro, cheap y rápido, aquí está todo lo que quieres", false), "pending");
        assert_eq!(c("Helene", "http://blog.example.com", "Why viewers still make use of to read news papers when in this technological globe all is presented on the web?", false), "pending");
        // conocido: se publica
        assert_eq!(c("Ana", "", "Mira esto: https://elpais.com/x y esto https://elmundo.es/y", true), "approved");
    }

    #[test]
    fn legitimos() {
        assert_eq!(c("Ana", "", "¡Qué buena entrada! Me ha encantado.", false), "approved");
        assert_eq!(c("Ana", "https://ana.zonalibre.org", "¡Qué buena entrada! Me ha encantado.", false), "approved");
        assert_eq!(c("Ana", "", "Mira esto, que te va a gustar: https://elpais.com/x", false), "approved");
        assert_eq!(c("odyseo", "http://odyseo.zonalibre.org", "Pues yo creo que tiene razón, el sexo y el poker no tienen nada que ver", false), "approved");
        assert_eq!(c("Lobo", "http://www.houseofwere.com", "Nada, nada, por probar... ¿qué vamos a perder?", false), "approved");
        // una palabra rusa suelta en un texto en español no lo hace spam
        assert_eq!(c("Ana", "", "En Moscú dicen спасибо por todo, qué viaje tan bonito hicimos este verano", false), "approved");
    }

    #[test]
    fn modos() {
        let enlace = "Mira esto, que te va a gustar: https://elpais.com/x";
        assert_eq!(clasificar("Ana", "", "Hola", true, REVISAR_TODOS), "pending");
        assert_eq!(clasificar("Ana", "", "Hola", true, REVISAR_NUEVOS), "approved");
        assert_eq!(clasificar("Ana", "", "Hola", false, REVISAR_NUEVOS), "pending");
        assert_eq!(clasificar("Ana", "", enlace, true, REVISAR_NUEVOS), "pending");
        assert_eq!(clasificar("Ana", "", enlace, true, PUBLICAR), "approved");
    }
}
