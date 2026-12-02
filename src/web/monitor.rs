//! /admin/monitor: qué pasa en zonalibre (visitantes, editores, comentaristas). Solo administradores.

use super::panel::base;
use super::{page, AppError, AppState, Auth};
use crate::db;
use axum::extract::{Query, State};
use axum::response::Response;
use chrono::{Duration, NaiveDate, NaiveDateTime, Timelike};
use minijinja::{context, value::Serde, Value};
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

pub async fn monitor(State(st): State<AppState>, Auth(s): Auth, Query(q): Query<MonitorQ>) -> R {
    if !s.user.is_admin {
        return Err(AppError::Forbidden);
    }
    let ahora = db::now();
    let hoy = ahora.date();
    let hace = |h: i64| ahora - Duration::hours(h);
    let dbp = &st.db;
    // Las páginas vistas, visitantes, blogs, páginas, procedencias y países cuentan las peticiones
    // a la baliza (ver visitas.rs), así que los robots que se presentan como tales no entran.
    // La casilla quita además los robots declarados del gráfico por horas y de los visitantes, y
    // los robots disfrazados de navegador (muchos blogs o páginas en un día, ver
    // visitas::sql_sin_disfrazados) de todo lo que se puede recalcular por visitante.
    // Por defecto se ocultan; se ven con ?robots=1 o al desmarcar la casilla (filtro=1 sin robots).
    let sin_robots = !(q.robots == "1" || (q.filtro == "1" && q.robots != "0"));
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

    // --- actividad
    let filtro = match q.tipo.as_str() {
        "editores" => "AND e.kind NOT LIKE 'comentario%' AND e.kind NOT IN ('login', 'login_fallido', 'registro', 'email_confirmado', 'reseteo_pedido', 'clave_cambiada')",
        "comentarios" => "AND e.kind LIKE 'comentario%'",
        "accesos" => "AND e.kind IN ('login', 'login_fallido', 'registro', 'email_confirmado', 'reseteo_pedido', 'clave_cambiada', 'admin_enlace_clave')",
        _ => "",
    };
    let eventos = sqlx::query_as::<_, Evento>(sqlx::AssertSqlSafe(format!(
        "SELECT e.created_at, e.kind, u.username, b.name AS blog, e.detail, e.ip_hash, e.country, e.city FROM events e
         LEFT JOIN users u ON u.id = e.user_id LEFT JOIN blogs b ON b.id = e.blog_id
         WHERE 1=1 {filtro} ORDER BY e.id DESC LIMIT 100"
    )))
    .fetch_all(dbp)
    .await?;

    let n = |v: Option<i64>| v.unwrap_or(0);
    page("monitor.html", context! {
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
        eventos => Serde(eventos.iter().map(|e| context! { cuando => e.created_at.format("%d/%m %H:%M").to_string(), ..Value::from(Serde(e)) }).collect::<Vec<_>>()),
        tipo => q.tipo, sin_robots => sin_robots, discos => Serde(super::espacio::para_monitor(st.cfg.clone()).await), copia => Serde(super::espacio::ultima_copia(&st.cfg)),
        disfraz_blogs => crate::visitas::DISFRAZ_BLOGS, disfraz_paginas => crate::visitas::DISFRAZ_PAGINAS, base_domain => &st.cfg.base_domain,
        ..base(&st, &s).await?
    })
}
