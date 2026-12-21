//! Vídeos que se arrastran (o se eligen) en el editor de entradas.
//!
//! Las fotos van por la subida de siempre (POST /b/{blog}/imagenes, ver images.rs). Los vídeos
//! pesan mucho más y desde el móvil se cortan, así que van a trozos de 8 MB, cada uno en su
//! petición, como la subida reanudable del importador (importar.rs): si se corta, el navegador
//! pregunta cuánto tiene ya el servidor y sigue por ahí; volver a soltar el mismo fichero (mismo
//! nombre, tamaño y fecha) también sigue donde se quedó.
//!
//! 1. `trozo`: los bytes van a <data>/subidas-editor/<blog>-<usuario>/<hash>.dat. El primero ya
//!    tiene que parecer un vídeo (cabecera MP4/MOV o WebM), para no recibir un giga de basura.
//! 2. `listo`: ffprobe confirma que es un vídeo de verdad y dice qué lleva. Se reserva su sitio en
//!    el blog (imagenes/AAAA/MM/<nombre>.mp4, fila en `media`), se hace el póster con ffmpeg y se
//!    responde ya con las dos direcciones, para que el editor pueda poner el <video>.
//! 3. En segundo plano, de uno en uno: un MP4/MOV en H.264 solo se reempaqueta en MP4 (segundos);
//!    un WebM que Chrome y Safari leen se queda tal cual; lo demás (el HEVC de los .mov del iPhone,
//!    que Chrome en Windows no ve) se convierte a MP4 H.264 de 1280 px de lado como mucho. Al
//!    acabar, el fichero aparece en su sitio y en el blog publicado. El editor pregunta `estado`.
//!    Si el servidor se reinicia a medias, al arrancar se retoma (lo pendiente está en disco).
//!
//! Entradas aún sin guardar: el vídeo queda suelto en imagenes/AAAA/MM/ (como las fotos) y al
//! guardar la entrada pasa a la carpeta de esta (images::ordenar_en_entrada), con su póster.

use super::panel::access;
use super::{check_csrf, AppError, AppState, Auth};
use crate::media;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path as FsPath, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;

type R = Result<Response, AppError>;

/// Mayor vídeo que se acepta
pub const MAX_VIDEO: u64 = 1024 * 1024 * 1024;
/// Mayor trozo por petición (el navegador manda 8 MB; Apache deja 16 MB en el panel)
pub const MAX_TROZO: usize = 12 * 1024 * 1024;
/// Lo que puede tener a medio subir cada usuario en cada blog
const MAX_PENDIENTE: u64 = 3 * 1024 * 1024 * 1024;
/// Los que hay que convertir (no solo reempaquetar), hasta esta duración
const MAX_MINUTOS_CONVERTIR: f64 = 30.0;
/// Lado mayor de los vídeos convertidos
const LADO_CONVERTIDO: u32 = 1280;

fn bad(m: impl Into<String>) -> AppError {
    AppError::BadRequest(m.into())
}

fn json(v: serde_json::Value) -> Response {
    axum::Json(v).into_response()
}

fn csrf_de_cabecera(headers: &HeaderMap) -> String {
    headers.get("x-csrf").and_then(|h| h.to_str().ok()).unwrap_or("").to_string()
}

fn raiz(st: &AppState) -> PathBuf {
    st.cfg.data_dir.join("subidas-editor")
}

fn carpeta(st: &AppState, blog_id: i64, uid: i64) -> PathBuf {
    raiz(st).join(format!("{blog_id}-{uid}"))
}

fn cola(st: &AppState) -> PathBuf {
    raiz(st).join("convertir")
}

/// ¿Parece un vídeo por sus primeros bytes? Devuelve el formato de ffmpeg con que leerlo
/// ("mov" para MP4/MOV, "matroska" para WebM). Las fotos HEIC también empiezan por ftyp: fuera.
pub fn formato_por_cabecera(cab: &[u8]) -> Option<&'static str> {
    if cab.len() >= 12 && &cab[4..8] == b"ftyp" && !media::es_heic(cab) && !matches!(&cab[8..12], b"avif" | b"avis" | b"crx ") {
        return Some("mov");
    }
    if cab.len() >= 4 && cab[..4] == [0x1A, 0x45, 0xDF, 0xA3] {
        return Some("matroska");
    }
    None
}

#[derive(Serialize, Deserialize, Clone)]
struct Recibido {
    nombre: String,
    tam: u64,
}

/// Un trozo cada vez (así dos pestañas no se pisan)
static ESCRIBIENDO: LazyLock<tokio::sync::Mutex<()>> = LazyLock::new(|| tokio::sync::Mutex::new(()));

fn ficheros_de(dir: &FsPath, clave: &str) -> (PathBuf, PathBuf) {
    use sha2::{Digest, Sha256};
    let h = hex::encode(Sha256::digest(clave.as_bytes()))[..32].to_string();
    (dir.join(format!("{h}.json")), dir.join(format!("{h}.dat")))
}

/// Huella (SHA-256, como images::huella) de un fichero, leyéndolo a trozos. Bloqueante.
fn huella_fichero(f: &FsPath) -> std::io::Result<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut h = Sha256::new();
    let mut fichero = std::fs::File::open(f)?;
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = fichero.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}

/// Borra las subidas a medias que llevan más de 2 días sin tocarse
fn limpiar_abandonadas(st: &AppState) {
    let viejo = |p: &FsPath| p.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|d| d > Duration::from_secs(2 * 86400));
    for d in std::fs::read_dir(raiz(st)).into_iter().flatten().flatten() {
        if d.file_name() == "convertir" {
            continue;
        }
        for f in std::fs::read_dir(d.path()).into_iter().flatten().flatten() {
            if viejo(&f.path()) {
                let _ = std::fs::remove_file(f.path());
            }
        }
        let _ = std::fs::remove_dir(d.path()); // si se quedó vacía
    }
}

#[derive(Deserialize)]
pub struct TrozoQ {
    clave: String,
    nombre: String,
    tam: u64,
    desde: u64,
}

fn validar_clave(clave: &str, nombre: &str) -> Result<(), AppError> {
    if clave.is_empty() || clave.len() > 600 || nombre.is_empty() || nombre.len() > 300 {
        return Err(bad("Fichero no válido."));
    }
    Ok(())
}

/// POST /b/{blog}/medios/trozo?clave=…&nombre=…&tam=…&desde=… (cabecera X-CSRF; cuerpo: los bytes).
/// Responde {"hay": bytes que tiene ya}; si `desde` no cuadra, 409 con lo que hay.
pub async fn trozo(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>, Query(q): Query<TrozoQ>, headers: HeaderMap, cuerpo: axum::body::Bytes) -> R {
    check_csrf(&st, &s, &headers, &csrf_de_cabecera(&headers))?;
    let (blog, _role) = access(&st, &s, &name).await?;
    validar_clave(&q.clave, &q.nombre)?;
    if q.tam > MAX_VIDEO {
        return Err(bad(format!("{} pasa de 1 GB, el máximo para un vídeo.", q.nombre)));
    }
    if q.tam == 0 || cuerpo.len() > MAX_TROZO || q.desde + cuerpo.len() as u64 > q.tam {
        return Err(bad("Trozo no válido."));
    }
    if q.desde == 0 && !cuerpo.is_empty() && formato_por_cabecera(&cuerpo).is_none() {
        return Err(bad(format!("{} no es un vídeo MP4, MOV o WebM.", q.nombre)));
    }
    let dir = carpeta(&st, blog.id, s.user.id);
    let (meta, datos) = ficheros_de(&dir, &q.clave);
    let _g = ESCRIBIENDO.lock().await;
    let ya: Option<Recibido> = std::fs::read(&meta).ok().and_then(|b| serde_json::from_slice(&b).ok());
    let mut hay = datos.metadata().map(|m| m.len()).unwrap_or(0);
    if ya.as_ref().is_some_and(|r| r.tam != q.tam) {
        let _ = std::fs::remove_file(&datos);
        hay = 0;
    }
    if ya.as_ref().is_none_or(|r| r.tam != q.tam) {
        if !st.limiter.allow(&format!("video-{}", s.user.id), std::net::Ipv4Addr::UNSPECIFIED.into(), 60, Duration::from_secs(3600)) {
            return Err(AppError::TooMany);
        }
        limpiar_abandonadas(&st);
        std::fs::create_dir_all(&dir)?;
        let pendiente: u64 = std::fs::read_dir(&dir).into_iter().flatten().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "dat")).filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum();
        if pendiente + q.tam > MAX_PENDIENTE {
            return Err(bad("Tienes demasiados vídeos a medio subir. Espera a que acaben."));
        }
        // sitio para él y para la copia convertida
        super::espacio::hay_sitio(&dir, 2 * q.tam).map_err(bad)?;
        std::fs::write(&meta, serde_json::to_vec(&Recibido { nombre: q.nombre.clone(), tam: q.tam })?)?;
    }
    if q.desde != hay {
        return Ok((axum::http::StatusCode::CONFLICT, axum::Json(serde_json::json!({ "hay": hay }))).into_response());
    }
    if !cuerpo.is_empty() || !datos.exists() {
        let mut f = tokio::fs::OpenOptions::new().create(true).append(true).open(&datos).await?;
        f.write_all(&cuerpo).await?;
        f.flush().await?;
        hay += cuerpo.len() as u64;
    }
    Ok(json(serde_json::json!({ "hay": hay })))
}

// ------------------------------------------------------------------ qué lleva el vídeo

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
enum Plan {
    /// MP4/MOV con H.264: se reempaqueta en MP4 (y con el índice al principio, para que empiece antes)
    Reempaquetar,
    /// WebM que leen los navegadores: tal cual
    TalCual,
    /// Lo demás: a MP4 H.264 + AAC
    Convertir,
}

struct Sonda {
    plan: Plan,
    ext: &'static str,
    ancho: u32,
    alto: u32,
}

/// ffprobe del fichero (con el formato fijado y solo el protocolo file, como en poster.rs)
fn sondear(f: &FsPath, fmt: &str) -> Result<Sonda, String> {
    let no_vale = "No parece un vídeo que se pueda ver (o está dañado).".to_string();
    let absoluta = std::fs::canonicalize(f).map_err(|_| no_vale.clone())?;
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-protocol_whitelist", "file", "-f", fmt, "-show_entries", "stream=codec_type,codec_name,width,height:stream_side_data=rotation:format=duration,format_name", "-of", "json"])
        .arg(format!("file:{}", absoluta.display()))
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|_| "Ahora mismo no se pueden procesar vídeos en el servidor.".to_string())?;
    let j: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|_| no_vale.clone())?;
    let streams = j["streams"].as_array().cloned().unwrap_or_default();
    let video = streams.iter().find(|s| s["codec_type"] == "video" && s["codec_name"] != "mjpeg" && s["codec_name"] != "png").ok_or(no_vale.clone())?;
    let audio = streams.iter().find(|s| s["codec_type"] == "audio");
    let vc = video["codec_name"].as_str().unwrap_or("");
    let ac = audio.and_then(|a| a["codec_name"].as_str());
    let (mut ancho, mut alto) = (video["width"].as_u64().unwrap_or(0) as u32, video["height"].as_u64().unwrap_or(0) as u32);
    if ancho == 0 || alto == 0 {
        return Err(no_vale);
    }
    let rot = video["side_data_list"].as_array().and_then(|l| l.iter().find_map(|d| d["rotation"].as_i64())).unwrap_or(0);
    if rot.abs() == 90 || rot.abs() == 270 {
        std::mem::swap(&mut ancho, &mut alto);
    }
    let duracion: f64 = j["format"]["duration"].as_str().and_then(|d| d.parse().ok()).unwrap_or(0.0);
    let webm = j["format"]["format_name"].as_str().unwrap_or("").contains("webm");
    let plan = if fmt == "mov" && vc == "h264" && ac.is_none_or(|a| matches!(a, "aac" | "mp3")) {
        Plan::Reempaquetar
    } else if fmt == "matroska" && webm && matches!(vc, "vp8" | "vp9" | "av1") && ac.is_none_or(|a| matches!(a, "opus" | "vorbis")) {
        Plan::TalCual
    } else {
        Plan::Convertir
    };
    if plan == Plan::Convertir && duracion > MAX_MINUTOS_CONVERTIR * 60.0 {
        return Err(format!("Este vídeo hay que convertirlo para que se vea en todos los navegadores y dura más de {} minutos. Súbelo más corto o en MP4 (H.264).", MAX_MINUTOS_CONVERTIR as u32));
    }
    if plan == Plan::Convertir {
        let (a, b) = (ancho.max(alto), ancho.min(alto));
        if a > LADO_CONVERTIDO {
            let c = (b as u64 * LADO_CONVERTIDO as u64 / a as u64) as u32 & !1;
            (ancho, alto) = if ancho >= alto { (LADO_CONVERTIDO, c) } else { (c, LADO_CONVERTIDO) };
        }
    }
    Ok(Sonda { plan, ext: if plan == Plan::TalCual { "webm" } else { "mp4" }, ancho, alto })
}

// ------------------------------------------------------------------ cola de trabajos

/// Un vídeo pendiente de dejar en su sitio (se guarda en disco junto al original)
#[derive(Serialize, Deserialize, Clone)]
struct Trabajo {
    media_id: i64,
    blog_id: i64,
    plan: Plan,
    /// formato de ffmpeg del original
    fmt: String,
}

#[derive(Clone)]
struct Estado {
    blog_id: i64,
    listo: bool,
    error: Option<String>,
}

static ESTADOS: LazyLock<Mutex<HashMap<i64, Estado>>> = LazyLock::new(Default::default);
/// De uno en uno: el servidor es pequeño
static CONVIRTIENDO: LazyLock<tokio::sync::Semaphore> = LazyLock::new(|| tokio::sync::Semaphore::new(1));

fn ficheros_trabajo(st: &AppState, media_id: i64) -> (PathBuf, PathBuf) {
    let c = cola(st);
    (c.join(format!("{media_id}.json")), c.join(format!("{media_id}.original")))
}

/// Retoma los vídeos que se quedaron a medias (al arrancar el servidor)
pub fn arrancar(st: AppState) {
    tokio::spawn(async move {
        for e in std::fs::read_dir(cola(&st)).into_iter().flatten().flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "json") {
                if let Some(t) = std::fs::read(&p).ok().and_then(|b| serde_json::from_slice::<Trabajo>(&b).ok()) {
                    tracing::info!("vídeo {} pendiente: se retoma", t.media_id);
                    lanzar(st.clone(), t);
                }
            }
        }
    });
}

fn lanzar(st: AppState, t: Trabajo) {
    ESTADOS.lock().unwrap().insert(t.media_id, Estado { blog_id: t.blog_id, listo: false, error: None });
    tokio::spawn(async move {
        let _turno = CONVIRTIENDO.acquire().await;
        let id = t.media_id;
        let r = hacer(&st, &t).await;
        let (json_t, original) = ficheros_trabajo(&st, id);
        let estado = match r {
            Ok(()) => Estado { blog_id: t.blog_id, listo: true, error: None },
            Err(e) => {
                tracing::warn!("vídeo {id}: {e:#}");
                // fuera la reserva y el póster: no queda nada que enseñar
                let fila: Option<(String, String)> = sqlx::query_as("SELECT m.path, b.name FROM media m JOIN blogs b ON b.id = m.blog_id WHERE m.id = ?").bind(id).fetch_optional(&st.db).await.ok().flatten();
                if let Some((rel, nombre)) = fila {
                    let rp = crate::poster::ruta(&format!("/{rel}"));
                    for r in [&st.cfg.uploads_dir, &st.cfg.sites_dir] {
                        let _ = std::fs::remove_file(r.join(&nombre).join(rp.trim_start_matches('/')));
                    }
                    let _ = sqlx::query("DELETE FROM media WHERE id = ?").bind(id).execute(&st.db).await;
                }
                Estado { blog_id: t.blog_id, listo: false, error: Some("No se pudo preparar el vídeo. Prueba con otro o en MP4.".into()) }
            }
        };
        let _ = std::fs::remove_file(&json_t);
        let _ = std::fs::remove_file(&original);
        ESTADOS.lock().unwrap().insert(id, estado);
    });
}

async fn hacer(st: &AppState, t: &Trabajo) -> anyhow::Result<()> {
    let (_, original) = ficheros_trabajo(st, t.media_id);
    // la ruta de ahora (por si se ha movido mientras esperaba)
    let rel: String = sqlx::query_scalar("SELECT path FROM media WHERE id = ? AND blog_id = ?")
        .bind(t.media_id)
        .bind(t.blog_id)
        .fetch_optional(&st.db)
        .await?
        .ok_or_else(|| anyhow::anyhow!("ya no está en media"))?;
    let blog = crate::db::blog_by_id(&st.db, t.blog_id).await?.ok_or_else(|| anyhow::anyhow!("el blog ya no está"))?;
    let nombre = blog.name.clone();
    let destino = st.cfg.uploads_dir.join(&nombre).join(media::safe_rel(&rel)?);
    let tmp = destino.with_file_name(format!(".{}.tmp", destino.file_name().unwrap().to_string_lossy()));
    std::fs::create_dir_all(destino.parent().unwrap())?;
    let (o, tm, plan, fmt) = (original.clone(), tmp.clone(), t.plan, t.fmt.clone());
    let r = tokio::task::spawn_blocking(move || preparar(&o, &tm, plan, &fmt)).await?;
    if let Err(e) = r {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    std::fs::rename(&tmp, &destino)?;
    let bytes = destino.metadata()?.len();
    sqlx::query("UPDATE media SET bytes = ? WHERE id = ?").bind(bytes as i64).bind(t.media_id).execute(&st.db).await?;
    super::images::enlazar_en_el_sitio(st, &blog, &rel, &destino)?;
    // el póster, del vídeo ya preparado (el que se hizo del original ya vale, pero así queda al día)
    let rp = crate::poster::ruta(&format!("/{rel}"));
    let pfile = st.cfg.uploads_dir.join(&nombre).join(rp.trim_start_matches('/'));
    let (d2, p2) = (destino.clone(), pfile.clone());
    if let Ok(Ok(_)) = tokio::task::spawn_blocking(move || crate::poster::generar(&d2, &p2)).await {
        let _ = super::images::enlazar_en_el_sitio(st, &blog, rp.trim_start_matches('/'), &pfile);
    }
    Ok(())
}

/// ffmpeg: del original al fichero final. Bloqueante.
fn preparar(original: &FsPath, salida: &FsPath, plan: Plan, fmt: &str) -> anyhow::Result<()> {
    if plan == Plan::TalCual {
        std::fs::copy(original, salida)?;
        return Ok(());
    }
    let absoluta = std::fs::canonicalize(original)?;
    let mut c = Command::new("ffmpeg");
    c.args(["-nostdin", "-hide_banner", "-loglevel", "error", "-protocol_whitelist", "file", "-f", fmt]);
    c.arg("-i").arg(format!("file:{}", absoluta.display()));
    c.args(["-map", "0:v:0", "-map", "0:a:0?", "-sn", "-dn", "-map_metadata", "-1"]);
    let tope = if plan == Plan::Reempaquetar {
        c.args(["-c", "copy"]);
        Duration::from_secs(600)
    } else {
        let l = LADO_CONVERTIDO;
        let escala = format!("scale=w='if(gte(iw,ih),min({l},iw),-2)':h='if(gte(iw,ih),-2,min({l},ih))'");
        c.args(["-threads", "2", "-vf", &escala, "-c:v", "libx264", "-preset", "veryfast", "-crf", "23", "-pix_fmt", "yuv420p", "-profile:v", "high", "-c:a", "aac", "-b:a", "128k", "-ac", "2"]);
        Duration::from_secs(3 * 3600)
    };
    c.args(["-movflags", "+faststart", "-f", "mp4", "-y"]);
    c.arg(format!("file:{}", salida.display()));
    let mut hijo = c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    let ini = Instant::now();
    loop {
        if let Some(s) = hijo.try_wait()? {
            anyhow::ensure!(s.success(), "ffmpeg falló ({s})");
            break;
        }
        if ini.elapsed() > tope {
            let _ = hijo.kill();
            let _ = hijo.wait();
            anyhow::bail!("ffmpeg tarda demasiado");
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    anyhow::ensure!(salida.metadata().map(|m| m.len()).unwrap_or(0) > 0, "ffmpeg no dejó nada");
    Ok(())
}

#[derive(Deserialize)]
pub struct ListoQ {
    clave: String,
}

/// POST /b/{blog}/medios/listo?clave=… (cabecera X-CSRF): el vídeo ya está entero.
/// → {id, url, poster, ancho, alto, listo}
pub async fn listo(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>, Query(q): Query<ListoQ>, headers: HeaderMap) -> R {
    check_csrf(&st, &s, &headers, &csrf_de_cabecera(&headers))?;
    let (blog, _role) = access(&st, &s, &name).await?;
    let dir = carpeta(&st, blog.id, s.user.id);
    let (meta, datos) = ficheros_de(&dir, &q.clave);
    let _g = ESCRIBIENDO.lock().await;
    let r: Recibido = std::fs::read(&meta).ok().and_then(|b| serde_json::from_slice(&b).ok()).ok_or_else(|| bad("No se ha recibido ese vídeo. Vuelve a soltarlo."))?;
    let hay = datos.metadata().map(|m| m.len()).unwrap_or(0);
    if hay != r.tam {
        return Err(bad("Al vídeo le falta un trozo. Vuelve a soltarlo y seguirá por donde iba."));
    }
    // se aparta del sitio de la subida a trozos (y se suelta el candado) antes de procesarlo
    let aparte = datos.with_extension(format!("listo-{}", std::process::id() as u64 ^ chrono::Utc::now().timestamp_micros() as u64));
    std::fs::rename(&datos, &aparte)?;
    let _ = std::fs::remove_file(&meta);
    drop(_g);
    match registrar(&st, &blog, s.user.id, &aparte, &r.nombre).await? {
        Ok(v) => Ok(json(v)),
        Err(m) => Err(bad(m)),
    }
}

/// Un vídeo que llega entero en una petición (el enlace de subida de los agentes, hasta
/// media::MAX_UPLOAD): se deja en disco y sigue como los del editor (registrar).
pub async fn registrar_bytes(st: &AppState, blog: &crate::db::Blog, uid: i64, bytes: &[u8], nombre: &str) -> anyhow::Result<Result<serde_json::Value, String>> {
    if formato_por_cabecera(bytes).is_none() {
        return Ok(Err(format!("{nombre} no es un vídeo MP4, MOV o WebM.")));
    }
    let dir = carpeta(st, blog.id, uid);
    std::fs::create_dir_all(&dir)?;
    if let Err(m) = super::espacio::hay_sitio(&dir, 2 * bytes.len() as u64) {
        return Ok(Err(m));
    }
    let mut r = [0u8; 8];
    getrandom::fill(&mut r).expect("sin fuente de aleatoriedad");
    let datos = dir.join(format!("agente-{}.dat", hex::encode(r)));
    tokio::fs::write(&datos, bytes).await?;
    registrar(st, blog, uid, &datos, nombre).await
}

/// Un vídeo entero ya en disco (`datos`, que se consume: se mueve a la cola o se borra) pasa a ser
/// del blog: se comprueba, se reserva su sitio, se hace el póster y se pone en la cola para dejarlo
/// listo. → Ok({id, url, poster, ancho, alto, convertir}) o Err(mensaje para el usuario).
/// Lo usan el editor (listo) y el enlace de subida de los agentes (mcp::subir).
pub async fn registrar(st: &AppState, blog: &crate::db::Blog, uid: i64, datos: &FsPath, nombre: &str) -> anyhow::Result<Result<serde_json::Value, String>> {
    let datos = datos.to_path_buf();
    let descartar = || {
        let _ = std::fs::remove_file(&datos);
    };
    let mut cab = [0u8; 16];
    {
        use std::io::Read;
        let _ = std::fs::File::open(&datos).and_then(|mut f| f.read_exact(&mut cab));
    }
    let Some(fmt) = formato_por_cabecera(&cab) else {
        descartar();
        return Ok(Err(format!("{nombre} no es un vídeo MP4, MOV o WebM.")));
    };
    // ¿Ya se subió este mismo vídeo a este blog? (volver a soltarlo tras un guardado fallido, un
    // reintento...) Entonces vale el que hay, con su póster, en vez de otra copia «-2», «-3».
    let d2 = datos.clone();
    let h = tokio::task::spawn_blocking(move || huella_fichero(&d2)).await??;
    if let Some((id, rel, ancho, alto)) = super::images::repetida(st, blog, &h).await? {
        let fichero = st.cfg.uploads_dir.join(&blog.name).join(media::safe_rel(&rel)?);
        // ya preparado, o aún en la cola (estado dirá cuándo está)
        if fichero.is_file() || ficheros_trabajo(st, id).0.is_file() {
            descartar();
            let rp = crate::poster::ruta(&format!("/{rel}"));
            let poster = st.cfg.uploads_dir.join(&blog.name).join(rp.trim_start_matches('/')).is_file().then(|| format!("{}{rp}", st.cfg.blog_url(&blog.name)));
            return Ok(Ok(serde_json::json!({
                "id": id,
                "url": format!("{}/{rel}", st.cfg.blog_url(&blog.name)),
                "poster": poster,
                "ancho": ancho,
                "alto": alto,
                "convertir": false,
            })));
        }
    }
    let d2 = datos.clone();
    let sonda = match tokio::task::spawn_blocking(move || sondear(&d2, fmt)).await? {
        Ok(x) => x,
        Err(m) => {
            descartar();
            return Ok(Err(m));
        }
    };
    let rel = super::images::ruta_libre(st, blog, &media::carpeta_del_mes(), &media::nombre_base(Some(nombre)), sonda.ext).await?;
    media::safe_rel(&rel)?;
    let id: i64 = sqlx::query_scalar("INSERT INTO media (blog_id, user_id, path, width, height, bytes, sha256) VALUES (?, ?, ?, ?, ?, 0, ?) RETURNING id")
        .bind(blog.id)
        .bind(uid)
        .bind(&rel)
        .bind(sonda.ancho as i32)
        .bind(sonda.alto as i32)
        .bind(&h)
        .fetch_one(&st.db)
        .await?;
    std::fs::create_dir_all(cola(st))?;
    let (json_t, original) = ficheros_trabajo(st, id);
    std::fs::rename(&datos, &original)?;
    let t = Trabajo { media_id: id, blog_id: blog.id, plan: sonda.plan, fmt: fmt.into() };
    std::fs::write(&json_t, serde_json::to_vec(&t)?)?;
    // el póster, ya, del original (con la extensión que poster.rs entiende)
    let rp = crate::poster::ruta(&format!("/{rel}"));
    let pfile = st.cfg.uploads_dir.join(&blog.name).join(rp.trim_start_matches('/'));
    let enlace = original.with_extension(if fmt == "mov" { "mov" } else { "webm" });
    let _ = std::fs::hard_link(&original, &enlace);
    let (e2, p2) = (enlace.clone(), pfile.clone());
    let poster = match tokio::task::spawn_blocking(move || crate::poster::generar(&e2, &p2)).await {
        Ok(Ok(_)) => {
            let _ = super::images::enlazar_en_el_sitio(st, blog, rp.trim_start_matches('/'), &pfile);
            Some(format!("{}{rp}", st.cfg.blog_url(&blog.name)))
        }
        _ => None,
    };
    let _ = std::fs::remove_file(&enlace);
    crate::actividad::registrar(&st.db, "imagen_subida", Some(uid), Some(blog.id), &format!("{rel} (vídeo)")).await;
    let plan = sonda.plan;
    lanzar(st.clone(), t);
    Ok(Ok(serde_json::json!({
        "id": id,
        "url": format!("{}/{rel}", st.cfg.blog_url(&blog.name)),
        "poster": poster,
        "ancho": sonda.ancho,
        "alto": sonda.alto,
        "convertir": plan == Plan::Convertir,
    })))
}

/// GET /b/{blog}/medios/{id}/estado → {listo, error}
pub async fn estado(State(st): State<AppState>, Auth(s): Auth, Path((name, id)): Path<(String, i64)>) -> R {
    let (blog, _role) = access(&st, &s, &name).await?;
    if let Some(e) = ESTADOS.lock().unwrap().get(&id).cloned().filter(|e| e.blog_id == blog.id) {
        return Ok(json(serde_json::json!({ "listo": e.listo, "error": e.error })));
    }
    let rel: Option<String> = sqlx::query_scalar("SELECT path FROM media WHERE id = ? AND blog_id = ?").bind(id).bind(blog.id).fetch_optional(&st.db).await?;
    let Some(rel) = rel else { return Err(AppError::NotFound) };
    let listo = st.cfg.uploads_dir.join(&blog.name).join(media::safe_rel(&rel)?).is_file();
    Ok(json(serde_json::json!({ "listo": listo, "error": null })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cabeceras() {
        assert_eq!(formato_por_cabecera(b"\0\0\0\x20ftypisom\0\0\x02\0"), Some("mov"));
        assert_eq!(formato_por_cabecera(b"\0\0\0\x14ftypqt  \0\0\0\0"), Some("mov"));
        assert_eq!(formato_por_cabecera(&[0x1A, 0x45, 0xDF, 0xA3, 1, 2]), Some("matroska"));
        assert_eq!(formato_por_cabecera(b"\0\0\0\x18ftypheic\0\0\0\0"), None);
        assert_eq!(formato_por_cabecera(b"\xFF\xD8\xFF\xE0JFIF"), None);
        assert_eq!(formato_por_cabecera(b"<?php echo 1; ?>"), None);
    }

    #[test]
    fn sonda_de_videos() {
        if !crate::poster::hay_ffmpeg() {
            eprintln!("sin ffmpeg: no se prueba");
            return;
        }
        let dir = std::env::temp_dir().join(format!("zl-medios-t-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let hacer = |nombre: &str, args: &[&str]| {
            let v = dir.join(nombre);
            let ok = Command::new("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i", "testsrc=s=1920x1080:d=1"]).args(args).arg("-y").arg(&v).status().unwrap().success();
            assert!(ok);
            v
        };
        let h264 = hacer("a.mov", &["-c:v", "libx264", "-pix_fmt", "yuv420p"]);
        let s = sondear(&h264, "mov").unwrap();
        assert_eq!((s.plan, s.ext, s.ancho, s.alto), (Plan::Reempaquetar, "mp4", 1920, 1080));
        let otro = hacer("b.mov", &["-c:v", "mpeg4"]);
        let s = sondear(&otro, "mov").unwrap();
        assert_eq!((s.plan, s.ancho, s.alto), (Plan::Convertir, 1280, 720));
        let salida = dir.join("b.mp4");
        preparar(&otro, &salida, Plan::Convertir, "mov").unwrap();
        let s = sondear(&salida, "mov").unwrap();
        assert_eq!((s.plan, s.ancho, s.alto), (Plan::Reempaquetar, 1280, 720));
        let falso = dir.join("c.mov");
        std::fs::write(&falso, b"\0\0\0\x20ftypisom\0\0\x02\0esto no es un video").unwrap();
        assert!(sondear(&falso, "mov").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
