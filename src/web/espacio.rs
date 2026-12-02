//! Espacio en disco del servidor, para que las importaciones no lo llenen.
//!
//! - Discos: total, usado y libre de cada sistema de ficheros donde vive zonalibre (statvfs, que
//!   no toca el disco; nunca `df`). Se mira cada minuto: por encima del 90 % (o con menos de 5 GB
//!   libres) sale un aviso arriba del panel para los administradores y se les manda un correo,
//!   uno al día como mucho (tabla espacio_alertas).
//! - Desglose y lo que ocupa cada blog: recorrer carpetas sí cuesta, así que lo hace una tarea en
//!   segundo plano cada pocas horas (o el botón «Recalcular ahora» de /admin/espacio) y lo guarda
//!   en espacio_partes y espacio_blogs. Las páginas solo leen esas tablas.
//! - Los importadores llaman a `hay_sitio` antes de aceptar una subida (ver importar.rs).
//!
//! El servicio corre con ProtectHome (no ve /root) y puede que no lea alguna carpeta de root: esas
//! salen «sin acceso», salvo que un cron de root deje su tamaño en <data_dir>/espacio-externo.tsv
//! (ver deploy/zonalibre-espacio.sh).

use super::panel::{base, CsrfOnly};
use super::{check_csrf, page, AppError, AppState, Auth};
use crate::config::Config;
use anyhow::Result;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::{Redirect, Response};
use axum::Form;
use chrono::NaiveDateTime;
use minijinja::{context, value::Serde};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

type R = Result<Response, AppError>;

const GB: u64 = 1024 * 1024 * 1024;
/// Barra ámbar desde aquí
pub const AMBAR_PCT: f64 = 80.0;
/// Barra roja, aviso y correo desde aquí...
pub const ROJO_PCT: f64 = 90.0;
/// ... o con menos de esto libre
pub const ROJO_LIBRE: u64 = 5 * GB;
/// Los importadores no aceptan una subida si después quedaría menos de esto libre
pub const RESERVA_IMPORTAR: u64 = 3 * GB;
/// Cada cuánto se recalcula el desglose y lo de cada blog
const CADA: std::time::Duration = std::time::Duration::from_secs(6 * 3600);

// ------------------------------------------------------------------ discos (statvfs)

/// (total, libre para usuarios normales) del sistema de ficheros de `p`
fn statvfs(p: &Path) -> Option<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(p.as_os_str().as_bytes()).ok()?;
    let mut v: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut v) } != 0 {
        return None;
    }
    let f = v.f_frsize as u64;
    Some((v.f_blocks as u64 * f, v.f_bavail as u64 * f))
}

/// Bytes libres en el disco de `p` (None si no se puede saber). Para los importadores.
pub fn espacio_libre(p: &Path) -> Option<u64> {
    statvfs(p).map(|(_, libre)| libre)
}

/// ¿Cabe una subida de `bytes` en el disco de `p` dejando libre RESERVA_IMPORTAR? Si no, el
/// mensaje para el usuario. Si no se puede medir, se deja pasar.
pub fn hay_sitio(p: &Path, bytes: u64) -> Result<(), String> {
    match espacio_libre(p) {
        Some(libre) if !cabe(libre, bytes) => Err(format!(
            "Ahora mismo no queda sitio en el servidor para subir esto ({} libres). Avisa a los administradores e inténtalo más tarde.",
            tam(libre as i64)
        )),
        _ => Ok(()),
    }
}

fn cabe(libre: u64, bytes: u64) -> bool {
    libre >= bytes.saturating_add(RESERVA_IMPORTAR)
}

/// "ok", "ambar" o "rojo"
fn nivel(pct: f64, libre: u64) -> &'static str {
    if pct >= ROJO_PCT || libre < ROJO_LIBRE {
        "rojo"
    } else if pct >= AMBAR_PCT {
        "ambar"
    } else {
        "ok"
    }
}

#[derive(Serialize, Clone)]
pub struct Disco {
    nombre: String,
    ruta: String,
    total: String,
    usado: String,
    libre: String,
    libre_bytes: u64,
    pct: f64,
    pct_txt: String,
    nivel: &'static str,
}

/// Los sistemas de ficheros de zonalibre: el raíz y los de datos, blogs e imágenes (sin repetir)
pub fn discos(cfg: &Config) -> Vec<Disco> {
    let rutas: [(&str, PathBuf); 4] = [
        ("Disco del sistema", PathBuf::from("/")),
        ("Datos del panel", cfg.data_dir.clone()),
        ("Blogs generados", cfg.sites_dir.clone()),
        ("Imágenes subidas", cfg.uploads_dir.clone()),
    ];
    let mut vistos = Vec::new();
    let mut v = Vec::new();
    for (nombre, ruta) in rutas {
        let Ok(m) = std::fs::metadata(&ruta) else { continue };
        if vistos.contains(&m.dev()) {
            continue;
        }
        vistos.push(m.dev());
        let Some((total, libre)) = statvfs(&ruta) else { continue };
        if total == 0 {
            continue;
        }
        // como df: usado = total - libre para usuarios (incluye lo reservado a root)
        let usado = total.saturating_sub(libre);
        let pct = (usado as f64 * 1000.0 / total as f64).round() / 10.0;
        let ruta = std::fs::canonicalize(&ruta).unwrap_or(ruta).to_string_lossy().into_owned();
        v.push(Disco {
            nombre: nombre.into(),
            ruta,
            total: tam(total as i64),
            usado: tam(usado as i64),
            libre: tam(libre as i64),
            libre_bytes: libre,
            pct,
            pct_txt: fmt_pct(pct),
            nivel: nivel(pct, libre),
        });
    }
    v
}

/// Última copia de seguridad a claudiobox: la apunta /usr/local/sbin/zonalibre-volcado en
/// <data_dir>/ultima-copia («<epoch> <fecha ISO> <resumen>») cuando acaba bien. Sin fichero, nunca
/// hubo copia. Más de 2 días: en rojo.
#[derive(Serialize)]
pub struct Copia {
    hace: Option<String>,
    fecha: String,
    resumen: String,
    rojo: bool,
}

const COPIA_VIEJA_SEG: i64 = 2 * 86400;

pub fn ultima_copia(cfg: &Config) -> Copia {
    let linea = std::fs::read_to_string(cfg.data_dir.join("ultima-copia")).unwrap_or_default();
    copia_de(linea.trim(), chrono::Utc::now().timestamp())
}

fn copia_de(linea: &str, ahora: i64) -> Copia {
    let mut p = linea.splitn(3, ' ');
    let Some(epoch) = p.next().and_then(|e| e.parse::<i64>().ok()) else {
        return Copia { hace: None, fecha: String::new(), resumen: String::new(), rojo: true };
    };
    let fecha = p.next().unwrap_or("").to_string();
    let resumen = p.next().unwrap_or("").trim().to_string();
    let t = chrono::DateTime::from_timestamp(epoch, 0).map(|d| d.naive_utc()).unwrap_or_default();
    let hace = hace(t);
    Copia { hace: Some(hace), fecha, resumen, rojo: ahora - epoch > COPIA_VIEJA_SEG }
}

/// Aviso para los administradores (arriba del panel), si algún disco está en rojo
static AVISO: Mutex<Option<String>> = Mutex::new(None);

pub fn aviso_admin() -> Option<String> {
    AVISO.lock().ok().and_then(|a| a.clone())
}

fn texto_aviso(ds: &[Disco]) -> Option<String> {
    let rojos: Vec<String> = ds.iter().filter(|d| d.nivel == "rojo").map(|d| format!("{} ({}) al {} %, quedan {}", d.nombre, d.ruta, fmt_pct(d.pct), d.libre)).collect();
    (!rojos.is_empty()).then(|| format!("Queda poco disco: {}.", rojos.join("; ")))
}

fn fmt_pct(p: f64) -> String {
    format!("{p:.1}").replace('.', ",")
}

// ------------------------------------------------------------------ tamaños legibles

/// 320 MB, 1,4 GB...
pub fn tam(b: i64) -> String {
    let b = b.max(0) as f64;
    let k = 1024.0;
    if b < k {
        format!("{b} B")
    } else if b < k * k {
        format!("{:.0} KB", b / k)
    } else if b < k * k * k {
        format!("{:.0} MB", b / (k * k))
    } else {
        format!("{:.1} GB", b / (k * k * k)).replace('.', ",")
    }
}

/// «hace 5 min», «hace 3 h», «hace 2 días»
pub fn hace(t: NaiveDateTime) -> String {
    let s = (crate::db::now() - t).num_seconds().max(0);
    match s {
        0..60 => "hace un momento".into(),
        60..3600 => format!("hace {} min", s / 60),
        3600..86400 => format!("hace {} h", s / 3600),
        _ if s < 2 * 86400 => "hace 1 día".into(),
        _ => format!("hace {} días", s / 86400),
    }
}

// ------------------------------------------------------------------ medir carpetas

/// Lo que ocupa de verdad una carpeta (bloques en disco), sin seguir enlaces.
/// Err si no se puede leer la propia carpeta.
fn du(p: &Path) -> std::io::Result<u64> {
    let m = std::fs::symlink_metadata(p)?;
    if !m.is_dir() {
        return Ok(m.blocks() * 512);
    }
    let mut total = m.blocks() * 512;
    let mut pila = vec![p.to_path_buf()];
    let mut primera = true;
    while let Some(d) = pila.pop() {
        let it = match std::fs::read_dir(&d) {
            Ok(it) => it,
            Err(e) if primera => return Err(e),
            Err(_) => continue,
        };
        primera = false;
        for e in it.flatten() {
            let Ok(m) = e.metadata() else { continue };
            total += m.blocks() * 512;
            if m.is_dir() {
                pila.push(e.path());
            }
        }
    }
    Ok(total)
}

/// Partes grandes que se miden además de las de zonalibre (si existen)
const EXTRA: &[(&str, &str, &str)] = &[
    ("mtzl37", "Copia del sitio antiguo (mtzl37)", "/opt/zonalibre/mtzl37"),
    ("mtzl38", "Copia del sitio antiguo (mtzl38)", "/opt/zonalibre/mtzl38"),
    ("opt_home", "Home del sitio antiguo", "/opt/zonalibre/home"),
    ("copias", "Copias de seguridad (/root)", "/root"),
];

/// Tamaños que deja un cron de root en <data_dir>/espacio-externo.tsv («clave<TAB>bytes»)
fn externos(cfg: &Config) -> HashMap<String, i64> {
    std::fs::read_to_string(cfg.data_dir.join("espacio-externo.tsv"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .filter_map(|(k, v)| Some((k.trim().to_string(), v.trim().parse().ok()?)))
        .collect()
}

struct Parte {
    clave: String,
    nombre: String,
    ruta: String,
    bytes: Option<i64>,
    nota: String,
}

fn medir_partes(cfg: &Config) -> Vec<Parte> {
    let ext = externos(cfg);
    let mut v = Vec::new();
    let mut medir = |clave: &str, nombre: &str, ruta: &Path, nota: &str, siempre: bool| {
        if !siempre && !ruta.exists() && !ext.contains_key(clave) {
            return;
        }
        let (bytes, nota) = match du(ruta) {
            Ok(b) if b > 4096 || !ext.contains_key(clave) => (Some(b as i64), nota.to_string()),
            Ok(_) | Err(_) if ext.contains_key(clave) => (ext.get(clave).copied(), "medido por el cron de root".into()),
            Ok(b) => (Some(b as i64), nota.to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Some(0), "todavía no existe".into()),
            Err(_) => (None, "sin acceso: el servicio no puede leerla (ver deploy/zonalibre-espacio.sh)".into()),
        };
        v.push(Parte { clave: clave.into(), nombre: nombre.into(), ruta: ruta.to_string_lossy().into_owned(), bytes, nota });
    };
    medir("html", "HTML generado de los blogs", &cfg.sites_dir, "", true);
    medir("media", "Imágenes y vídeos subidos", &cfg.uploads_dir, "", true);
    medir("importaciones", "Subidas de importaciones pendientes", &cfg.data_dir.join("importaciones"), "", true);
    for (clave, nombre, ruta) in EXTRA {
        medir(clave, nombre, Path::new(ruta), "", false);
    }
    v
}

// ------------------------------------------------------------------ cálculo en segundo plano

static CALCULANDO: AtomicBool = AtomicBool::new(false);

/// Tarea de fondo: discos cada minuto (aviso y correo) y el desglose cada pocas horas
pub fn arrancar(st: AppState) {
    let st2 = st.clone();
    tokio::spawn(async move {
        let mut t = tokio::time::interval(std::time::Duration::from_secs(60));
        loop {
            t.tick().await;
            vigilar(&st2).await;
        }
    });
    tokio::spawn(async move {
        // un poco después de arrancar, para no competir con el arranque
        tokio::time::sleep(std::time::Duration::from_secs(90)).await;
        loop {
            if let Err(e) = calcular(&st).await {
                tracing::error!("espacio: no se pudo calcular: {e:#}");
            }
            tokio::time::sleep(CADA).await;
        }
    });
}

async fn vigilar(st: &AppState) {
    let cfg = st.cfg.clone();
    let ds = tokio::task::spawn_blocking(move || discos(&cfg)).await.unwrap_or_default();
    let aviso = texto_aviso(&ds);
    if let Ok(mut a) = AVISO.lock() {
        *a = aviso.clone();
    }
    let Some(aviso) = aviso else { return };
    // un correo al día como mucho: lo manda quien consigue apuntar el día
    let hoy = crate::db::now().date();
    let nueva = sqlx::query("INSERT IGNORE INTO espacio_alertas (dia, enviada_at) VALUES (?, ?)")
        .bind(hoy)
        .bind(crate::db::now())
        .execute(&st.db)
        .await
        .map(|r| r.rows_affected() == 1)
        .unwrap_or(false);
    if !nueva {
        return;
    }
    let admins: Vec<String> = sqlx::query_scalar("SELECT email FROM users WHERE is_admin AND NOT disabled AND email <> ''")
        .fetch_all(&st.db)
        .await
        .unwrap_or_default();
    tracing::warn!("espacio: {aviso}");
    let cuerpo = format!(
        "{aviso}\n\nCon tanta importación el disco se está llenando. Mira qué ocupa más en:\n{}/admin/espacio\n\nLas importaciones dejan de aceptar subidas cuando quedarían menos de {} libres. Este aviso se manda una vez al día como mucho.\n",
        st.cfg.panel_url,
        tam(RESERVA_IMPORTAR as i64)
    );
    for a in admins {
        crate::mailer::send(&st.cfg, &a, "zonalibre: queda poco disco en el servidor", &cuerpo).await;
    }
}

/// Mide el desglose y lo de cada blog y lo guarda. Si ya hay un cálculo en marcha, no hace nada.
pub async fn calcular(st: &AppState) -> Result<()> {
    if CALCULANDO.swap(true, Ordering::SeqCst) {
        return Ok(());
    }
    let r = calcular_ya(st).await;
    CALCULANDO.store(false, Ordering::SeqCst);
    r
}

async fn calcular_ya(st: &AppState) -> Result<()> {
    let t = std::time::Instant::now();
    let ahora = crate::db::now();
    let blogs: Vec<(i64, String)> = sqlx::query_as("SELECT id, name FROM blogs").fetch_all(&st.db).await?;

    // carpetas, en un hilo aparte (puede tardar)
    let cfg = st.cfg.clone();
    let nombres = blogs.clone();
    let (partes, carpetas) = tokio::task::spawn_blocking(move || {
        let partes = medir_partes(&cfg);
        let carpetas: HashMap<i64, (u64, u64)> = nombres
            .iter()
            .filter(|(_, n)| !n.is_empty() && !n.contains('/') && !n.contains(".."))
            .map(|(id, n)| (*id, (du(&cfg.sites_dir.join(n)).unwrap_or(0), du(&cfg.uploads_dir.join(n)).unwrap_or(0))))
            .collect();
        (partes, carpetas)
    })
    .await?;

    let bd_total: i64 = sqlx::query_scalar("SELECT CAST(COALESCE(SUM(data_length + index_length), 0) AS SIGNED) FROM information_schema.tables WHERE table_schema = DATABASE()")
        .fetch_one(&st.db)
        .await?;
    let por_blog_bd = bd_por_blog(st, &blogs).await?;

    let mut tx = st.db.begin().await?;
    sqlx::query("DELETE FROM espacio_partes").execute(&mut *tx).await?;
    let mut todas: Vec<Parte> = partes;
    todas.insert(2, Parte { clave: "bd".into(), nombre: "Base de datos".into(), ruta: "MariaDB".into(), bytes: Some(bd_total), nota: "datos e índices (information_schema)".into() });
    for (i, p) in todas.iter().enumerate() {
        sqlx::query("INSERT INTO espacio_partes (clave, nombre, ruta, bytes, nota, orden, calculado_at) VALUES (?, ?, ?, ?, ?, ?, ?)")
            .bind(&p.clave)
            .bind(&p.nombre)
            .bind(&p.ruta)
            .bind(p.bytes)
            .bind(&p.nota)
            .bind(i as i64)
            .bind(ahora)
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("DELETE FROM espacio_blogs").execute(&mut *tx).await?;
    for (id, _) in &blogs {
        let (html, media) = carpetas.get(id).copied().unwrap_or((0, 0));
        let bd = por_blog_bd.get(id).copied().unwrap_or(0);
        let total = html as i64 + media as i64 + bd;
        sqlx::query("INSERT INTO espacio_blogs (blog_id, html, media, bd, total, calculado_at) VALUES (?, ?, ?, ?, ?, ?)")
            .bind(id)
            .bind(html as i64)
            .bind(media as i64)
            .bind(bd)
            .bind(total)
            .bind(ahora)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    tracing::info!("espacio: {} blogs medidos en {:.1?}", blogs.len(), t.elapsed());
    Ok(())
}

/// Lo que ocupa cada blog en la base, aproximado: filas suyas en cada tabla × tamaño medio de fila
/// de esa tabla (datos + índices / filas, de information_schema). Tablas con blog_id o con blog
/// (nombre), y los comentarios a través de sus entradas.
async fn bd_por_blog(st: &AppState, blogs: &[(i64, String)]) -> Result<HashMap<i64, i64>> {
    let por_nombre: HashMap<&str, i64> = blogs.iter().map(|(id, n)| (n.as_str(), *id)).collect();
    let medias: HashMap<String, f64> = sqlx::query_as::<_, (String, i64, i64)>(
        "SELECT CAST(table_name AS CHAR), CAST(COALESCE(data_length + index_length, 0) AS SIGNED), CAST(COALESCE(table_rows, 0) AS SIGNED) FROM information_schema.tables WHERE table_schema = DATABASE()",
    )
    .fetch_all(&st.db)
    .await?
    .into_iter()
    .map(|(t, b, n)| (t, b as f64 / n.max(1) as f64))
    .collect();
    let columnas: Vec<(String, String)> = sqlx::query_as(
        "SELECT CAST(table_name AS CHAR), CAST(column_name AS CHAR) FROM information_schema.columns WHERE table_schema = DATABASE() AND column_name IN ('blog_id', 'blog') AND table_name NOT LIKE 'espacio\\_%'",
    )
    .fetch_all(&st.db)
    .await?;
    let mut v: HashMap<i64, f64> = HashMap::new();
    let seguro = |t: &str| !t.is_empty() && t.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_');
    for (tabla, col) in columnas {
        if !seguro(&tabla) {
            continue;
        }
        let media = medias.get(&tabla).copied().unwrap_or(0.0);
        if media <= 0.0 {
            continue;
        }
        if col == "blog_id" {
            let filas: Vec<(i64, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT blog_id, COUNT(*) FROM `{tabla}` WHERE blog_id IS NOT NULL GROUP BY blog_id")))
                .fetch_all(&st.db)
                .await?;
            for (id, n) in filas {
                *v.entry(id).or_default() += n as f64 * media;
            }
        } else {
            let filas: Vec<(String, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT CAST(blog AS CHAR), COUNT(*) FROM `{tabla}` GROUP BY blog")))
                .fetch_all(&st.db)
                .await?;
            for (n, c) in filas {
                if let Some(id) = por_nombre.get(n.as_str()) {
                    *v.entry(*id).or_default() += c as f64 * media;
                }
            }
        }
    }
    if let Some(media) = medias.get("comments").copied().filter(|m| *m > 0.0) {
        let filas: Vec<(i64, i64)> = sqlx::query_as("SELECT p.blog_id, COUNT(*) FROM comments c JOIN posts p ON p.id = c.post_id GROUP BY p.blog_id").fetch_all(&st.db).await?;
        for (id, n) in filas {
            *v.entry(id).or_default() += n as f64 * media;
        }
    }
    Ok(v.into_iter().map(|(k, b)| (k, b.round() as i64)).collect())
}

// ------------------------------------------------------------------ lo que ven las páginas

/// «Tu blog ocupa 320 MB» (y cuándo se calculó), para el panel del blog
pub async fn del_blog(st: &AppState, blog_id: i64) -> Option<(String, String)> {
    let r: Option<(i64, NaiveDateTime)> = sqlx::query_as("SELECT total, calculado_at FROM espacio_blogs WHERE blog_id = ?").bind(blog_id).fetch_optional(&st.db).await.ok()?;
    r.map(|(t, c)| (tam(t), hace(c)))
}

#[derive(Deserialize, Default)]
pub struct EspacioQ {
    #[serde(default)]
    orden: String,
}

#[derive(Serialize)]
struct FilaBlog {
    name: String,
    title: String,
    html: String,
    media: String,
    bd: String,
    total: String,
    pct: f64,
}

/// GET /admin/espacio: discos, desglose y lo que ocupa cada blog
pub async fn pagina(State(st): State<AppState>, Auth(s): Auth, Query(q): Query<EspacioQ>) -> R {
    if !s.user.is_admin {
        return Err(AppError::Forbidden);
    }
    let cfg = st.cfg.clone();
    let ds = tokio::task::spawn_blocking(move || discos(&cfg)).await.unwrap_or_default();
    let partes: Vec<(String, String, Option<i64>, String, NaiveDateTime)> =
        sqlx::query_as("SELECT nombre, ruta, bytes, nota, calculado_at FROM espacio_partes ORDER BY orden").fetch_all(&st.db).await?;
    let calculado = partes.first().map(|p| p.4);
    let max_parte = partes.iter().filter_map(|p| p.2).max().unwrap_or(0).max(1);
    let partes: Vec<_> = partes
        .iter()
        .map(|(n, r, b, nota, _)| context! { nombre => n, ruta => r, tam => b.map(tam), pct => b.map(|b| (b as f64 * 100.0 / max_parte as f64).round()), nota => nota })
        .collect();
    let orden = match q.orden.as_str() {
        "html" => "e.html DESC",
        "media" => "e.media DESC",
        "bd" => "e.bd DESC",
        "nombre" => "b.name",
        _ => "e.total DESC",
    };
    let filas: Vec<(String, String, i64, i64, i64, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT b.name, b.title, e.html, e.media, e.bd, e.total FROM espacio_blogs e JOIN blogs b ON b.id = e.blog_id ORDER BY {orden}, b.name"
    )))
    .fetch_all(&st.db)
    .await?;
    let suma = |f: fn(&(String, String, i64, i64, i64, i64)) -> i64| filas.iter().map(f).sum::<i64>();
    let (s_html, s_media, s_bd, s_total) = (suma(|f| f.2), suma(|f| f.3), suma(|f| f.4), suma(|f| f.5));
    let max_blog = filas.iter().map(|f| f.5).max().unwrap_or(0).max(1);
    let blogs: Vec<FilaBlog> = filas
        .iter()
        .map(|(n, t, h, m, b, tot)| FilaBlog { name: n.clone(), title: t.clone(), html: tam(*h), media: tam(*m), bd: tam(*b), total: tam(*tot), pct: (*tot as f64 * 100.0 / max_blog as f64).round() })
        .collect();
    page("espacio.html", context! {
        discos => Serde(&ds), copia => Serde(ultima_copia(&st.cfg)), partes => partes, blogs => Serde(&blogs), orden => q.orden,
        n_blogs => blogs.len(), suma_html => tam(s_html), suma_media => tam(s_media), suma_bd => tam(s_bd), suma_total => tam(s_total),
        calculado => calculado.map(hace), calculando => CALCULANDO.load(Ordering::SeqCst),
        ambar_pct => AMBAR_PCT, rojo_pct => ROJO_PCT, rojo_libre => tam(ROJO_LIBRE as i64), reserva => tam(RESERVA_IMPORTAR as i64),
        ..base(&st, &s).await?
    })
}

/// POST /admin/espacio/recalcular: mide ya (espera a que acabe)
pub async fn recalcular(State(st): State<AppState>, Auth(s): Auth, headers: HeaderMap, Form(f): Form<CsrfOnly>) -> Result<Redirect, AppError> {
    if !s.user.is_admin {
        return Err(AppError::Forbidden);
    }
    check_csrf(&st, &s, &headers, &f.csrf)?;
    calcular(&st).await?;
    Ok(Redirect::to("/admin/espacio"))
}

/// Para la tarjeta del monitor
pub async fn para_monitor(cfg: std::sync::Arc<Config>) -> Vec<Disco> {
    tokio::task::spawn_blocking(move || discos(&cfg)).await.unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn niveles() {
        assert_eq!(nivel(50.0, 100 * GB), "ok");
        assert_eq!(nivel(80.0, 100 * GB), "ambar");
        assert_eq!(nivel(90.0, 100 * GB), "rojo");
        // poco libre aunque el porcentaje sea bajo (disco pequeño)
        assert_eq!(nivel(40.0, 4 * GB), "rojo");
    }

    #[test]
    fn reserva_de_las_importaciones() {
        assert!(cabe(10 * GB, 5 * GB));
        assert!(!cabe(10 * GB, 8 * GB));
        assert!(!cabe(2 * GB, 0));
    }

    #[test]
    fn tamanos() {
        assert_eq!(tam(500), "500 B");
        assert_eq!(tam(320 * 1024 * 1024), "320 MB");
        assert_eq!(tam(3 * GB as i64 / 2), "1,5 GB");
    }

    #[test]
    fn ultima_copia_de_claudiobox() {
        let ahora = 1_764_650_049;
        let c = copia_de("1764650049 2026-12-02T04:34:09+00:00 bd=120M medios-nuevos=35M", ahora + 3600);
        assert!(!c.rojo && c.resumen == "bd=120M medios-nuevos=35M" && c.hace.is_some());
        assert!(copia_de("1764650049 2026-12-02T04:34:09+00:00 bd=1M", ahora + 3 * 86400).rojo);
        // sin fichero (o roto): nunca hubo copia
        let c = copia_de("", ahora);
        assert!(c.rojo && c.hace.is_none());
    }

    #[test]
    fn aviso_solo_en_rojo() {
        let d = |nivel| Disco { nombre: "Disco".into(), ruta: "/".into(), total: "75,0 GB".into(), usado: "".into(), libre: "3,0 GB".into(), libre_bytes: 3 * GB, pct: 95.0, pct_txt: "95,0".into(), nivel };
        assert!(texto_aviso(&[d("ambar")]).is_none());
        assert!(texto_aviso(&[d("rojo")]).unwrap().contains("95,0 %"));
    }
}
