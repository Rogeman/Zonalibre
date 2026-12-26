//! /admin/monitor: qué pasa en zonalibre (visitantes, editores, comentaristas). Solo administradores.

use super::panel::base;
use super::{page, AppError, AppState, Auth};
use crate::db;
use axum::extract::{Query, State};
use axum::response::{IntoResponse, Response};
use chrono::{Duration, NaiveDate, NaiveDateTime, Timelike};
use minijinja::{context, value::{merge_maps, Serde}, Value};
use serde::{Deserialize, Serialize};

type R = Result<Response, AppError>;

#[derive(Deserialize, Default)]
pub struct MonitorQ {
    #[serde(default)]
    tipo: String,
    /// "1": ver los robots; "0" o sin parámetro: ocultarlos (casilla «Ocultar robots», marcada
    /// por defecto)
    #[serde(default)]
    robots: String,
    /// "1" cuando llega del formulario: la casilla desmarcada no se envía, así que sin `robots`
    /// significa «ver los robots»
    #[serde(default)]
    filtro: String,
    /// aviso tras «Aprobar» o «Borrar como spam» (con el nombre del blog)
    #[serde(default)]
    ok: String,
    #[serde(default)]
    blog: String,
}

#[derive(Serialize)]
pub(super) struct Barra {
    x: f64,
    w: f64,
    h: f64,
    y: f64,
    hb: f64,
    yb: f64,
    etiqueta: String,
    valor: i64,
    bots: i64,
    marca: bool,
}

/// Barras de un gráfico SVG (alto 120) a partir de (etiqueta, valor, bots)
pub(super) fn barras(datos: &[(String, i64, i64, bool)], ancho: f64) -> Vec<Barra> {
    let max = datos.iter().map(|d| d.1.max(d.2)).max().unwrap_or(0).max(1) as f64;
    let n = datos.len().max(1) as f64;
    let w = ancho / n;
    datos
        .iter()
        .enumerate()
        .map(|(i, (et, v, b, marca))| {
            let h = (*v as f64 / max) * 110.0;
            let hb = (*b as f64 / max) * 110.0;
            Barra { x: i as f64 * w, w: (w - 1.5).max(1.0), h, y: 120.0 - h, hb, yb: 120.0 - hb, etiqueta: et.clone(), valor: *v, bots: *b, marca: *marca }
        })
        .collect()
}

#[derive(Serialize, sqlx::FromRow)]
struct Evento {
    created_at: NaiveDateTime,
    kind: String,
    username: Option<String>,
    blog: Option<String>,
    detail: String,
    ip_hash: Option<String>,
    country: String,
    city: String,
}

/// Motivos de rechazo del antispam, legibles («registro: sin token» para los del registro...)
fn motivo(r: &str) -> String {
    for f in ["registro", "recuperar"] {
        if let Some(m) = r.strip_prefix(f).and_then(|m| m.strip_prefix('_')) {
            return format!("{f}: {}", motivo_simple(m));
        }
    }
    motivo_simple(r).to_string()
}

fn motivo_simple(r: &str) -> &str {
    match r {
        "formulario_viejo" => "formulario viejo",
        "sin_token" => "sin token",
        "firma" => "token falso u otra IP",
        "otra_entrada" => "token de otro formulario",
        "rapido" => "demasiado rápido",
        "caducado" => "caducado",
        "trabajo" => "sin prueba de trabajo",
        "repetido" => "token repetido",
        "trampa" => "campo trampa",
        x => x,
    }
}

/// Las cifras, gráficos y listas del monitor para una vista (con o sin robots). Es lo que cuesta:
/// lo calcula la tarea de fondo cada 5 minutos (ver `arrancar`) y la página sirve la copia.
async fn calcular_vista(st: &AppState, sin_robots: bool) -> Result<Value, AppError> {
    let ahora = db::now();
    let hoy = ahora.date();
    let hace = |h: i64| ahora - Duration::hours(h);
    let dbp = &st.db;
    // Las páginas vistas, visitantes, blogs, páginas, procedencias y países cuentan las peticiones
    // a la baliza (ver visitas.rs), así que los robots que se presentan como tales no entran.
    // La casilla quita además los robots declarados del gráfico por horas y de los visitantes, y
    // los robots disfrazados de navegador (muchos blogs o páginas en un día, ver
    // visitas::sql_sin_disfrazados) de todo lo que se puede recalcular por visitante.
    let desde30 = hoy - Duration::days(29);
    let nd = crate::visitas::sql_sin_disfrazados();

    // --- resumen
    let (vistas_hoy, visitantes_hoy): (Option<i64>, Option<i64>) = if sin_robots {
        sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT CAST(SUM(views) AS SIGNED), COUNT(*) FROM visit_visitors WHERE day = ? AND views > 0 AND {nd}"
        )))
        .bind(hoy)
        .bind(hoy)
        .fetch_one(dbp)
        .await?
    } else {
        sqlx::query_as("SELECT CAST(SUM(views) AS SIGNED), CAST(SUM(visitors) AS SIGNED) FROM visit_days WHERE day = ?").bind(hoy).fetch_one(dbp).await?
    };
    let bots_hoy: Option<i64> = sqlx::query_scalar("SELECT CAST(SUM(bots) AS SIGNED) FROM visit_hours WHERE hour >= ?").bind(hoy.and_hms_opt(0, 0, 0)).fetch_one(dbp).await?;
    let (vistas_7, visitantes_7): (Option<i64>, Option<i64>) = if sin_robots {
        sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT CAST(SUM(views) AS SIGNED), COUNT(*) FROM visit_visitors WHERE day > ? AND views > 0 AND {nd}"
        )))
        .bind(hoy - Duration::days(7))
        .bind(hoy - Duration::days(7))
        .fetch_one(dbp)
        .await?
    } else {
        sqlx::query_as("SELECT CAST(SUM(views) AS SIGNED), CAST(SUM(visitors) AS SIGNED) FROM visit_days WHERE day > ?").bind(hoy - Duration::days(7)).fetch_one(dbp).await?
    };
    let pendientes: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM comments WHERE status = 'pending'").fetch_one(dbp).await?;
    let por_tipo: Vec<(String, i64)> = sqlx::query_as("SELECT kind, COUNT(*) FROM events WHERE created_at >= ? GROUP BY kind").bind(hace(24)).fetch_all(dbp).await?;
    let cuenta = |k: &str| por_tipo.iter().filter(|(t, _)| t == k || (k.ends_with('*') && t.starts_with(&k[..k.len() - 1]))).map(|(_, n)| n).sum::<i64>();
    let editores_7: i64 = sqlx::query_scalar(
        "SELECT COUNT(DISTINCT user_id) FROM events WHERE created_at >= ? AND user_id IS NOT NULL AND kind NOT IN ('login', 'login_fallido', 'registro', 'email_confirmado', 'reseteo_pedido', 'clave_cambiada')",
    )
    .bind(hace(24 * 7))
    .fetch_one(dbp)
    .await?;
    let rechazos: Vec<(String, i64)> =
        sqlx::query_as("SELECT reason, CAST(n AS SIGNED) FROM comment_rejects WHERE day = ? ORDER BY n DESC").bind(hoy).fetch_all(dbp).await?;
    let ultima_lectura: Option<NaiveDateTime> = sqlx::query_scalar("SELECT updated_at FROM ingest_state WHERE id = 1").fetch_one(dbp).await?;

    // --- gráficos
    let desde48 = hace(47).with_minute(0).and_then(|t| t.with_second(0)).unwrap_or(ahora);
    let horas: Vec<(NaiveDateTime, Option<i64>, Option<i64>)> =
        sqlx::query_as("SELECT hour, CAST(SUM(views) AS SIGNED), CAST(SUM(bots) AS SIGNED) FROM visit_hours WHERE hour >= ? GROUP BY hour").bind(desde48).fetch_all(dbp).await?;
    let horas_datos: Vec<(String, i64, i64, bool)> = (0..48)
        .map(|i| {
            let h = desde48 + Duration::hours(i);
            let fila = horas.iter().find(|r| r.0 == h);
            let bots = if sin_robots { 0 } else { fila.and_then(|r| r.2).unwrap_or(0) };
            (h.format("%d %H:00").to_string(), fila.and_then(|r| r.1).unwrap_or(0), bots, h.hour() == 0)
        })
        .collect();
    let dias: Vec<(NaiveDate, Option<i64>, Option<i64>)> = if sin_robots {
        sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT day, CAST(SUM(views) AS SIGNED), COUNT(*) FROM visit_visitors WHERE day >= ? AND views > 0 AND {nd} GROUP BY day"
        )))
        .bind(desde30)
        .bind(desde30)
        .fetch_all(dbp)
        .await?
    } else {
        sqlx::query_as("SELECT day, CAST(SUM(views) AS SIGNED), CAST(SUM(visitors) AS SIGNED) FROM visit_days WHERE day >= ? GROUP BY day").bind(desde30).fetch_all(dbp).await?
    };
    let dias_datos: Vec<(String, i64, i64, bool)> = (0..30)
        .map(|i| {
            let d = desde30 + Duration::days(i);
            let fila = dias.iter().find(|r| r.0 == d);
            (d.format("%d/%m").to_string(), fila.and_then(|r| r.1).unwrap_or(0), fila.and_then(|r| r.2).unwrap_or(0), d.format("%u").to_string() == "1")
        })
        .collect();

    // --- tops
    let top_blogs: Vec<(String, i64, i64)> = if sin_robots {
        sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT blog, CAST(SUM(views) AS SIGNED), COUNT(*) FROM visit_visitors WHERE day = ? AND views > 0 AND {nd} GROUP BY blog ORDER BY 2 DESC LIMIT 15"
        )))
        .bind(hoy)
        .bind(hoy)
        .fetch_all(dbp)
        .await?
    } else {
        sqlx::query_as("SELECT blog, views, visitors FROM visit_days WHERE day = ? ORDER BY views DESC LIMIT 15").bind(hoy).fetch_all(dbp).await?
    };
    let top_paginas: Vec<(String, String, i64)> =
        sqlx::query_as("SELECT blog, path, views FROM visit_pages WHERE day = ? ORDER BY views DESC LIMIT 15").bind(hoy).fetch_all(dbp).await?;
    let top_refs: Vec<(String, Option<i64>)> =
        sqlx::query_as("SELECT host, CAST(SUM(views) AS SIGNED) FROM visit_refs WHERE day > ? GROUP BY host ORDER BY 2 DESC LIMIT 15").bind(hoy - Duration::days(7)).fetch_all(dbp).await?;
    // sin robots: solo quien pidió la baliza (views > 0) y no se presenta como robot
    let (donde, orden, limite) = if sin_robots { (format!("AND views > 0 AND {nd}"), "SUM(views)", 40) } else { ("AND ? IS NOT NULL".to_string(), "SUM(views) + SUM(bots)", 20) };
    let mut top_ips: Vec<(String, Option<i64>, Option<i64>, Option<String>, Option<String>, Option<String>, Option<String>)> =
        sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT vhash, CAST(SUM(views) AS SIGNED), CAST(SUM(bots) AS SIGNED), MAX(ua), SUBSTRING(GROUP_CONCAT(DISTINCT blog ORDER BY blog SEPARATOR ', '), 1, 120),
                    MAX(country), MAX(city)
             FROM visit_visitors WHERE day = ? {donde} GROUP BY vhash ORDER BY {orden} DESC LIMIT {limite}"
        )))
        .bind(hoy)
        .bind(hoy)
        .fetch_all(dbp)
        .await?;
    if sin_robots {
        top_ips.retain(|v| !crate::visitas::es_bot(v.3.as_deref().unwrap_or("")));
        top_ips.truncate(20);
    }
    let paises: Vec<(String, i64, Option<i64>)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT country, COUNT(DISTINCT vhash), CAST(SUM(views) AS SIGNED) FROM visit_visitors WHERE day = ? AND views > 0 AND {} GROUP BY country ORDER BY 2 DESC LIMIT 15",
        if sin_robots { nd.as_str() } else { "? IS NOT NULL" }
    )))
    .bind(hoy)
    .bind(hoy)
    .fetch_all(dbp)
    .await?;
    let fallidos: Vec<(Option<String>, i64, Option<String>, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT ip_hash, COUNT(*), SUBSTRING(GROUP_CONCAT(DISTINCT detail SEPARATOR ', '), 1, 120), MAX(country), MAX(city) FROM events
         WHERE kind = 'login_fallido' AND created_at >= ? GROUP BY ip_hash ORDER BY 2 DESC LIMIT 10",
    )
    .bind(hace(24))
    .fetch_all(dbp)
    .await?;

    let n = |v: Option<i64>| v.unwrap_or(0);
    Ok(context! {
        vistas_hoy => n(vistas_hoy), visitantes_hoy => n(visitantes_hoy), bots_hoy => n(bots_hoy),
        vistas_7 => n(vistas_7), visitantes_7 => n(visitantes_7),
        comentarios_24 => cuenta("comentario_approved") + cuenta("comentario_pending") + cuenta("comentario_spam"),
        spam_24 => cuenta("comentario_spam"), pendientes => pendientes,
        rechazos_hoy => rechazos.iter().map(|r| r.1).sum::<i64>(),
        rechazos => rechazos.iter().map(|(r, n)| format!("{} {n}", motivo(r))).collect::<Vec<_>>().join(" · "),
        logins_24 => cuenta("login"), fallidos_24 => cuenta("login_fallido"), registros_24 => cuenta("registro"),
        publicadas_24 => cuenta("entrada_publicada"), editores_7 => editores_7,
        ultima_lectura => ultima_lectura.map(|t| t.format("%d/%m/%Y %H:%M").to_string()),
        horas => Serde(barras(&horas_datos, 960.0)), dias => Serde(barras(&dias_datos, 960.0)),
        top_blogs => Serde(top_blogs), top_paginas => Serde(top_paginas), top_refs => Serde(top_refs),
        top_ips => Serde(top_ips), fallidos => Serde(fallidos), paises => Serde(paises),
    })
}

// ------------------------------------------------------------------ copia precalculada

/// Las dos vistas ya calculadas (sin robots, la de por defecto, y con robots) y cuándo.
/// Se guarda también en <data_dir>/monitor.json (privado) para tenerla nada más arrancar.
#[derive(Serialize, Deserialize, Clone)]
struct Instantanea {
    hecha: NaiveDateTime,
    tardo_ms: u64,
    sin: serde_json::Value,
    con: serde_json::Value,
}

static INSTANTANEA: std::sync::Mutex<Option<Instantanea>> = std::sync::Mutex::new(None);
/// Nunca dos cálculos a la vez
static CALCULANDO: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
const CADA: std::time::Duration = std::time::Duration::from_secs(300);

fn fichero(st: &AppState) -> std::path::PathBuf {
    st.cfg.data_dir.join("monitor.json")
}

/// Calcula las dos vistas y las deja listas. Si ya hay un cálculo en marcha, espera a que acabe
/// y no repite. Si falla, se queda la copia anterior.
async fn recalcular_copia(st: &AppState) -> Result<(), AppError> {
    let antes = INSTANTANEA.lock().ok().and_then(|i| i.as_ref().map(|i| i.hecha));
    let _g = CALCULANDO.lock().await;
    // mientras se esperaba, otro la ha hecho
    if INSTANTANEA.lock().ok().and_then(|i| i.as_ref().map(|i| i.hecha)) != antes {
        return Ok(());
    }
    let t = std::time::Instant::now();
    let sin = serde_json::to_value(calcular_vista(st, true).await?)?;
    let con = serde_json::to_value(calcular_vista(st, false).await?)?;
    let i = Instantanea { hecha: db::now(), tardo_ms: t.elapsed().as_millis() as u64, sin, con };
    // al disco, solo legible por el servicio (no se publica en ningún sitio)
    let tmp = fichero(st).with_extension("json.tmp");
    let escrito = (|| -> std::io::Result<()> {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::create_dir_all(&st.cfg.data_dir)?;
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
        f.write_all(&serde_json::to_vec(&i)?)?;
        std::fs::rename(&tmp, fichero(st))
    })();
    if let Err(e) = escrito {
        tracing::warn!("monitor: no se pudo guardar la copia: {e}");
    }
    tracing::info!("monitor: copia calculada en {} ms", i.tardo_ms);
    if let Ok(mut g) = INSTANTANEA.lock() {
        *g = Some(i);
    }
    Ok(())
}

/// Tarea de fondo: la copia de disco al arrancar y una nueva cada 5 minutos
pub fn arrancar(st: AppState) {
    if let Some(i) = std::fs::read(fichero(&st)).ok().and_then(|b| serde_json::from_slice::<Instantanea>(&b).ok()) {
        if let Ok(mut g) = INSTANTANEA.lock() {
            *g = Some(i);
        }
    }
    tokio::spawn(async move {
        loop {
            if let Err(AppError::Internal(e)) = recalcular_copia(&st).await {
                tracing::error!("monitor: no se pudo calcular la copia (queda la anterior): {e:#}");
            }
            tokio::time::sleep(CADA).await;
        }
    });
}

pub async fn monitor(State(st): State<AppState>, Auth(s): Auth, Query(q): Query<MonitorQ>) -> R {
    if !s.user.is_admin {
        return Err(AppError::Forbidden);
    }
    // los enlaces viejos a la actividad del monitor (?tipo=...) van a su página
    if !q.tipo.is_empty() {
        return Ok(axum::response::Redirect::to(&format!("/admin/actividad{}", tipo_q(&q.tipo))).into_response());
    }
    // Por defecto se ocultan; se ven con ?robots=1 o al desmarcar la casilla (filtro=1 sin robots).
    let sin_robots = !(q.robots == "1" || (q.filtro == "1" && q.robots != "0"));
    // sin copia todavía (recién arrancado y sin fichero): se calcula ahora
    if INSTANTANEA.lock().map(|i| i.is_none()).unwrap_or(true) {
        recalcular_copia(&st).await?;
    }
    let Some(copia_monitor) = INSTANTANEA.lock().ok().and_then(|i| i.clone()) else { return Err(AppError::NotFound) };
    let vista = Value::from(Serde(if sin_robots { copia_monitor.sin.clone() } else { copia_monitor.con.clone() }));
    let dbp = &st.db;

    // blogs en cuarentena (pocos): al momento, con su puntuación de sospecha
    let (sospechosos, en_cuarentena): (Vec<_>, Vec<_>) = crate::cuarentena::en_cuarentena_todos(&st.cfg, dbp).await?.into_iter().partition(|f| f.sospechoso);
    // desde qué países se conectan los dueños de los blogs que salen en las tablas
    let todos = crate::enlaces::ultimo();
    let mut nombres: Vec<String> = sospechosos.iter().chain(&en_cuarentena).map(|f| f.nombre.clone()).collect();
    // la revisión de todos es de hace unas horas: quién sigue en cuarentena, según la lista de ahora
    let en_cuarentena_ahora = nombres.clone();
    nombres.extend(todos.iter().flat_map(|a| a.sospechosos.iter().chain(&a.vigilar)).map(|f| f.nombre.clone()));
    let lugares = crate::conexiones::de_blogs(dbp, &nombres).await?;

    page("monitor.html", merge_maps([
        context! {
            sospechosos => Serde(sospechosos), en_cuarentena => Serde(en_cuarentena), umbral => crate::cuarentena::UMBRAL,
            en_cuarentena_ahora => en_cuarentena_ahora,
            lugares => Serde(lugares), todos_hace => todos.as_ref().and_then(|a| a.hecho).map(super::espacio::hace), todos => Serde(todos), todos_entradas => crate::cuarentena::ENTRADAS_MIRADAS, vigilar => crate::enlaces::VIGILAR,
            cuarentena_dias => crate::cuarentena::DIAS, cuarentena_entradas => crate::cuarentena::ENTRADAS,
            ok => &q.ok, ok_blog => &q.blog,
            sin_robots => sin_robots, discos => Serde(super::espacio::para_monitor(st.cfg.clone()).await), copia => Serde(super::espacio::ultima_copia(&st.cfg)),
            disfraz_blogs => crate::visitas::DISFRAZ_BLOGS, disfraz_paginas => crate::visitas::DISFRAZ_PAGINAS, base_domain => &st.cfg.base_domain,
            actualizado => super::espacio::hace(copia_monitor.hecha), tardo => format!("{:.1}", copia_monitor.tardo_ms as f64 / 1000.0).replace('.', ","),
            recalculando => CALCULANDO.try_lock().is_err(), volver => q_volver(&q),
        },
        vista,
        base(&st, &s).await?,
    ]))
}

/// «?tipo=...» si es uno de los filtros de la actividad
fn tipo_q(t: &str) -> String {
    if matches!(t, "editores" | "comentarios" | "accesos") { format!("?tipo={t}") } else { String::new() }
}

#[derive(Deserialize, Default)]
pub struct ActividadQ {
    #[serde(default)]
    tipo: String,
}

/// GET /admin/actividad: lo último que ha pasado (las últimas 100 por id, al momento), con
/// filtros Todo · Editores · Comentarios · Accesos y cuentas. Solo administradores.
pub async fn actividad(State(st): State<AppState>, Auth(s): Auth, Query(q): Query<ActividadQ>) -> R {
    if !s.user.is_admin {
        return Err(AppError::Forbidden);
    }
    let filtro = match q.tipo.as_str() {
        "editores" => "AND e.kind NOT LIKE 'comentario%' AND e.kind NOT IN ('login', 'login_fallido', 'registro', 'email_confirmado', 'reseteo_pedido', 'clave_cambiada')",
        "comentarios" => "AND e.kind LIKE 'comentario%'",
        "accesos" => "AND e.kind IN ('login', 'login_fallido', 'registro', 'email_confirmado', 'reseteo_pedido', 'clave_cambiada', 'admin_enlace_clave')",
        _ => "",
    };
    let tipo = if filtro.is_empty() { "" } else { q.tipo.as_str() };
    let eventos = sqlx::query_as::<_, Evento>(sqlx::AssertSqlSafe(format!(
        "SELECT e.created_at, e.kind, u.username, b.name AS blog, e.detail, e.ip_hash, e.country, e.city FROM events e
         LEFT JOIN users u ON u.id = e.user_id LEFT JOIN blogs b ON b.id = e.blog_id
         WHERE 1=1 {filtro} ORDER BY e.id DESC LIMIT 100"
    )))
    .fetch_all(&st.db)
    .await?;
    page("actividad.html", merge_maps([
        context! {
            eventos => Serde(eventos.iter().map(|e| context! { cuando => e.created_at.format("%d/%m %H:%M").to_string(), ..Value::from(Serde(e)) }).collect::<Vec<_>>()),
            tipo => tipo,
        },
        base(&st, &s).await?,
    ]))
}

/// La misma vista al volver de «Recalcular ahora»
fn q_volver(q: &MonitorQ) -> String {
    if q.robots == "1" || (q.filtro == "1" && q.robots != "0") { "robots=1".into() } else { String::new() }
}

#[derive(Deserialize)]
pub struct RecalcularF {
    csrf: String,
    #[serde(default)]
    volver: String,
}

/// POST /admin/monitor/recalcular: calcula la copia ya (espera hasta 20 s; si tarda más, sigue
/// en segundo plano y la página lo dice)
pub async fn recalcular(State(st): State<AppState>, Auth(s): Auth, headers: axum::http::HeaderMap, axum::Form(f): axum::Form<RecalcularF>) -> Result<axum::response::Redirect, AppError> {
    if !s.user.is_admin {
        return Err(AppError::Forbidden);
    }
    super::check_csrf(&st, &s, &headers, &f.csrf)?;
    let st2 = st.clone();
    let tarea = tokio::spawn(async move {
        if let Err(AppError::Internal(e)) = recalcular_copia(&st2).await {
            tracing::error!("monitor: no se pudo calcular la copia (queda la anterior): {e:#}");
        }
    });
    let _ = tokio::time::timeout(std::time::Duration::from_secs(20), tarea).await;
    // solo vuelve a una vista del monitor (nada de redirecciones a otro sitio)
    let volver = if f.volver.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'=' || c == b'&') && !f.volver.is_empty() { format!("?{}", f.volver) } else { String::new() };
    Ok(axum::response::Redirect::to(&format!("/admin/monitor{volver}")))
}
