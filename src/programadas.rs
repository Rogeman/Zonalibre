//! Entradas programadas: las que se publican con una fecha futura quedan con status 'scheduled'.
//! No salen en el blog estático, ni en feeds, sitemap, portada de www ni en el MCP público (todos
//! filtran por status = 'published'), y su dirección da 404 (nunca 410) hasta su hora.
//!
//! Una tarea dentro del propio servicio mira cada minuto si a alguna ya le ha llegado la hora: la
//! pasa a 'published' y regenera su blog. `generator::actualizar_blog` hace el resto como al publicar a
//! mano: portada de www, feeds, purga de Cloudflare y aviso a WebSub. Va dentro del servicio y no en
//! un timer de systemd porque así no hace falta instalar nada más, comparte la conexión a la base y
//! el candado de generación de cada blog, y si el servicio estuvo parado, al arrancar publica lo
//! atrasado. También se puede forzar con `zonalibre publicar-programadas`.
//!
//! Las fechas se guardan en UTC (como `db::now`); en el panel se escriben y se enseñan en hora de
//! Madrid (`a_madrid` / `desde_madrid`).

use crate::config::Config;
use crate::db::{self, Db};
use anyhow::Result;
use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, Weekday};

/// Último domingo de un mes, a la 01:00 UTC (cuando cambia la hora en la UE)
fn cambio_hora(anio: i32, mes: u32) -> NaiveDateTime {
    let mut d = NaiveDate::from_ymd_opt(anio, mes + 1, 1).unwrap() - Duration::days(1);
    while d.weekday() != Weekday::Sun {
        d -= Duration::days(1);
    }
    d.and_hms_opt(1, 0, 0).unwrap()
}

/// Diferencia de Madrid con UTC en ese instante UTC: +2 en verano, +1 en invierno
fn desfase(utc: NaiveDateTime) -> Duration {
    let y = utc.year();
    if utc >= cambio_hora(y, 3) && utc < cambio_hora(y, 10) { Duration::hours(2) } else { Duration::hours(1) }
}

/// UTC → hora de Madrid
pub fn a_madrid(utc: NaiveDateTime) -> NaiveDateTime {
    utc + desfase(utc)
}

/// Hora de Madrid → UTC (en la hora que se repite en octubre, la primera)
pub fn desde_madrid(local: NaiveDateTime) -> NaiveDateTime {
    let verano = local - Duration::hours(2);
    if desfase(verano) == Duration::hours(2) { verano } else { local - Duration::hours(1) }
}

/// Lee una fecha escrita en hora de Madrid: «2026-12-05T10:00» (datetime-local), «2026-12-05 10:00»,
/// con segundos o solo el día (a las 00:00). Devuelve UTC. Vacía = None.
pub fn leer(texto: &str) -> Result<Option<NaiveDateTime>, String> {
    let t = texto.trim();
    if t.is_empty() {
        return Ok(None);
    }
    let t = t.replacen(' ', "T", 1);
    let local = ["%Y-%m-%dT%H:%M", "%Y-%m-%dT%H:%M:%S"]
        .iter()
        .find_map(|f| NaiveDateTime::parse_from_str(&t, f).ok())
        .or_else(|| NaiveDate::parse_from_str(&t, "%Y-%m-%d").ok().and_then(|d| d.and_hms_opt(0, 0, 0)))
        .ok_or_else(|| format!("La fecha «{}» no se entiende: escríbela como 2026-12-05 10:00.", texto.trim()))?;
    if local.year() < 1990 || local.year() > 2100 {
        return Err("La fecha tiene que estar entre 1990 y 2100.".into());
    }
    Ok(Some(desde_madrid(local)))
}

/// Para el campo datetime-local del editor: «2026-12-05T10:00» en hora de Madrid
pub fn para_campo(utc: NaiveDateTime) -> String {
    a_madrid(utc).format("%Y-%m-%dT%H:%M").to_string()
}

/// Para enseñar: «5/12/2026 10:00» en hora de Madrid
pub fn corta(utc: NaiveDateTime) -> String {
    let m = a_madrid(utc);
    format!("{}/{}/{} {}", m.day(), m.month(), m.year(), m.format("%H:%M"))
}

/// Publica las programadas cuya hora ya pasó (con `reloj` se hace como si fuera esa hora; sirve para
/// las pruebas). Devuelve cuántas.
pub async fn publicar_las_que_tocan(cfg: &Config, db: &Db, reloj: Option<NaiveDateTime>) -> Result<usize> {
    let ahora = reloj.unwrap_or_else(db::now);
    let filas: Vec<(i64, i64, String)> =
        sqlx::query_as("SELECT id, blog_id, title FROM posts WHERE status = 'scheduled' AND published_at <= ? ORDER BY published_at, id")
            .bind(ahora)
            .fetch_all(db)
            .await?;
    let mut blogs = std::collections::BTreeSet::new();
    for (id, blog_id, titulo) in &filas {
        let hecho = sqlx::query("UPDATE posts SET status = 'published' WHERE id = ? AND status = 'scheduled'").bind(id).execute(db).await?;
        if hecho.rows_affected() > 0 {
            blogs.insert(*blog_id);
            crate::actividad::registrar(db, "entrada_publicada", None, Some(*blog_id), &format!("{titulo} (programada)")).await;
        }
    }
    for b in blogs {
        if let Err(e) = crate::generator::actualizar_blog(cfg, db, b).await {
            tracing::warn!("programadas: no se pudo regenerar el blog {b}: {e:#}");
        }
    }
    Ok(filas.len())
}

/// La tarea del servicio: cada minuto (y nada más arrancar, por si se pasó alguna con el servicio parado)
pub fn arrancar(cfg: std::sync::Arc<Config>, db: Db) {
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        loop {
            match publicar_las_que_tocan(&cfg, &db, None).await {
                Ok(n) if n > 0 => tracing::info!("programadas: {n} entradas publicadas"),
                Ok(_) => {}
                Err(e) => tracing::warn!("programadas: {e:#}"),
            }
            // al empezar cada minuto, para que una programada a las 10:00 salga a las 10:00
            let seg = 60 - chrono::Timelike::second(&db::now()) as u64;
            tokio::time::sleep(std::time::Duration::from_secs(seg.clamp(1, 60))).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    fn f(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }
    #[test]
    fn hora_de_madrid() {
        // invierno: +1; verano: +2
        assert_eq!(a_madrid(f("2026-12-05 09:00")), f("2026-12-05 10:00"));
        assert_eq!(a_madrid(f("2026-07-01 08:00")), f("2026-07-01 10:00"));
        assert_eq!(desde_madrid(f("2026-12-05 10:00")), f("2026-12-05 09:00"));
        assert_eq!(desde_madrid(f("2026-07-01 10:00")), f("2026-07-01 08:00"));
        // cambios de 2026: 29 de marzo y 25 de octubre
        assert_eq!(a_madrid(f("2026-03-29 00:59")), f("2026-03-29 01:59"));
        assert_eq!(a_madrid(f("2026-03-29 01:00")), f("2026-03-29 03:00"));
        assert_eq!(a_madrid(f("2026-10-25 00:59")), f("2026-10-25 02:59"));
        assert_eq!(a_madrid(f("2026-10-25 01:00")), f("2026-10-25 02:00"));
        assert_eq!(leer("2026-12-05T10:00").unwrap(), Some(f("2026-12-05 09:00")));
        assert_eq!(leer(" 2003-02-28 23:30 ").unwrap(), Some(f("2003-02-28 22:30")));
        assert_eq!(leer("").unwrap(), None);
        assert!(leer("mañana").is_err());
        assert_eq!(para_campo(f("2026-12-05 09:00")), "2026-12-05T10:00");
        assert_eq!(corta(f("2026-12-05 09:00")), "5/12/2026 10:00");
    }
}
