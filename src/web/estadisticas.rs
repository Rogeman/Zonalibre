//! /b/{blog}/estadisticas: las visitas de un blog, para quienes lo escriben.
//! Los datos salen de visitas.rs (páginas vistas por personas con navegador, sin robots;
//! sin cookies ni IPs guardadas).

use super::monitor::barras;
use super::panel::{access, base};
use super::{page, AppError, AppState, Auth};
use crate::{db, generator};
use axum::extract::{Path, Query, State};
use axum::response::Response;
use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, Timelike, Weekday};
use minijinja::{context, value::{merge_maps, Serde}, Value};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

type R = Result<Response, AppError>;

/// Desde este día las visitas se cuentan con la baliza (antes se contaban también rastreadores)
pub const DESDE: (i32, u32, u32) = (2026, 11, 29);

fn desde() -> NaiveDate {
    NaiveDate::from_ymd_opt(DESDE.0, DESDE.1, DESDE.2).unwrap()
}

#[derive(Deserialize, Default)]
pub struct Periodo {
    dias: Option<i64>,
    /// "1": ver los robots disfrazados; "0" o sin parámetro: ocultarlos (casilla «Ocultar robots
    /// disfrazados», marcada por defecto; ver visitas::sql_sin_disfrazados)
    #[serde(default)]
    robots: String,
    /// "1" cuando llega del formulario: la casilla desmarcada no se envía, así que sin `robots`
    /// significa «verlos»
    #[serde(default)]
    filtro: String,
}

/// Una fila de lista: texto, enlace (opcional), número, porcentaje del total y un dato extra
#[derive(Serialize)]
struct Fila {
    t: String,
    url: Option<String>,
    n: i64,
    pct: f64,
    extra: String,
}

fn filas(v: Vec<(String, i64)>) -> Vec<Fila> {
    let total: i64 = v.iter().map(|x| x.1).sum::<i64>().max(1);
    v.into_iter().map(|(t, n)| Fila { t, url: None, n, pct: (n as f64 * 1000.0 / total as f64).round() / 10.0, extra: String::new() }).collect()
}

fn nombre_pais(c: &str) -> &str {
    match c {
        "ES" => "España", "US" => "Estados Unidos", "MX" => "México", "AR" => "Argentina", "CO" => "Colombia",
        "CL" => "Chile", "PE" => "Perú", "VE" => "Venezuela", "EC" => "Ecuador", "UY" => "Uruguay", "BO" => "Bolivia",
        "PY" => "Paraguay", "CR" => "Costa Rica", "DO" => "República Dominicana", "GT" => "Guatemala", "CU" => "Cuba",
        "SV" => "El Salvador", "HN" => "Honduras", "NI" => "Nicaragua", "PA" => "Panamá", "PR" => "Puerto Rico",
        "FR" => "Francia", "DE" => "Alemania", "GB" => "Reino Unido", "IT" => "Italia", "PT" => "Portugal",
        "NL" => "Países Bajos", "BE" => "Bélgica", "CH" => "Suiza", "AT" => "Austria", "IE" => "Irlanda",
        "SE" => "Suecia", "NO" => "Noruega", "DK" => "Dinamarca", "FI" => "Finlandia", "PL" => "Polonia",
        "LU" => "Luxemburgo", "RU" => "Rusia", "CN" => "China", "JP" => "Japón", "IN" => "India", "SG" => "Singapur",
        "BR" => "Brasil", "CA" => "Canadá", "AU" => "Australia", "AD" => "Andorra", "MA" => "Marruecos",
        "TR" => "Turquía", "GR" => "Grecia", "CZ" => "Chequia", "HU" => "Hungría", "UA" => "Ucrania", "RO" => "Rumanía",
        "BG" => "Bulgaria", "IL" => "Israel", "ZA" => "Sudáfrica", "KR" => "Corea del Sur", "TW" => "Taiwán", "HK" => "Hong Kong",
        "ID" => "Indonesia", "VN" => "Vietnam", "TH" => "Tailandia", "PH" => "Filipinas", "NZ" => "Nueva Zelanda", "EG" => "Egipto",
        "MY" => "Malasia", "PK" => "Pakistán", "BD" => "Bangladés", "NG" => "Nigeria", "KE" => "Kenia", "AE" => "Emiratos Árabes",
        "SA" => "Arabia Saudí", "IR" => "Irán", "SK" => "Eslovaquia", "SI" => "Eslovenia", "HR" => "Croacia", "RS" => "Serbia",
        "LT" => "Lituania", "LV" => "Letonia", "EE" => "Estonia", "IS" => "Islandia", "MT" => "Malta", "CY" => "Chipre",
        "GQ" => "Guinea Ecuatorial", "DZ" => "Argelia", "TN" => "Túnez", "LK" => "Sri Lanka", "NP" => "Nepal", "KH" => "Camboya",
        "GH" => "Ghana", "CI" => "Costa de Marfil", "CM" => "Camerún", "SN" => "Senegal", "ET" => "Etiopía", "TZ" => "Tanzania",
        "UG" => "Uganda", "BY" => "Bielorrusia", "KZ" => "Kazajistán", "UZ" => "Uzbekistán", "GE" => "Georgia", "AM" => "Armenia",
        "AZ" => "Azerbaiyán", "MD" => "Moldavia", "AL" => "Albania", "MK" => "Macedonia del Norte", "BA" => "Bosnia y Herzegovina",
        "ME" => "Montenegro", "IQ" => "Irak", "JO" => "Jordania", "LB" => "Líbano", "KW" => "Kuwait", "QA" => "Catar", "OM" => "Omán",
        "BH" => "Baréin", "MM" => "Birmania", "LA" => "Laos", "MN" => "Mongolia", "SC" => "Seychelles", "HT" => "Haití", "JM" => "Jamaica",
        "" => "Desconocido",
        x => x,
    }
}

/// Bandera y nombre de un país por su código
pub fn pais(c: &str) -> String {
    let bandera: String = if c.len() == 2 && c.bytes().all(|b| b.is_ascii_uppercase()) {
        c.chars().filter_map(|ch| char::from_u32(0x1F1E6 + (ch as u32 - 'A' as u32))).collect()
    } else {
        String::new()
    };
    format!("{bandera} {}", nombre_pais(c)).trim().to_string()
}

/// "es-MX" -> "Español (México)"
fn idioma(code: &str) -> String {
    let (lengua, region) = code.split_once('-').map(|(a, b)| (a, Some(b))).unwrap_or((code, None));
    let nombre = match lengua {
        "es" => "Español", "en" => "Inglés", "ca" => "Catalán", "gl" => "Gallego", "eu" => "Euskera", "pt" => "Portugués",
        "fr" => "Francés", "de" => "Alemán", "it" => "Italiano", "nl" => "Neerlandés", "ru" => "Ruso", "zh" => "Chino",
        "ja" => "Japonés", "ko" => "Coreano", "ar" => "Árabe", "pl" => "Polaco", "sv" => "Sueco", "ro" => "Rumano",
        "uk" => "Ucraniano", "tr" => "Turco", "ast" => "Asturiano", x => x,
    };
    match region {
        Some(r) => format!("{nombre} ({})", nombre_pais(r)),
        None => nombre.to_string(),
    }
}

/// Hora de España (peninsular) de una hora UTC
fn hora_espana(utc: NaiveDateTime) -> NaiveDateTime {
    let ultimo_domingo = |mes: u32| {
        let mut d = NaiveDate::from_ymd_opt(utc.year(), mes, 31).unwrap();
        while d.weekday() != Weekday::Sun {
            d -= Duration::days(1);
        }
        d.and_hms_opt(1, 0, 0).unwrap()
    };
    let verano = utc >= ultimo_domingo(3) && utc < ultimo_domingo(10);
    utc + Duration::hours(if verano { 2 } else { 1 })
}

/// Variación respecto al periodo anterior: "+12 %", "−3 %"; vacía si no hay con qué comparar
fn variacion(ahora: i64, antes: Option<i64>) -> String {
    match antes {
        Some(a) if a > 0 => {
            let p = ((ahora - a) as f64 * 100.0 / a as f64).round() as i64;
            if p >= 0 { format!("+{p} %") } else { format!("−{} %", -p) }
        }
        _ => String::new(),
    }
}

fn duracion(segundos: i64) -> String {
    if segundos <= 0 {
        "—".into()
    } else if segundos < 60 {
        format!("{segundos} s")
    } else {
        format!("{} min {} s", segundos / 60, segundos % 60)
    }
}

/// Datos ya calculados de un blog (por periodo y casilla): solo cambian cuando se lee el log de
/// visitas (cada 5 minutos), así que se guardan hasta la siguiente lectura y 5 minutos como mucho.
/// Solo se calculan los de los blogs que alguien mira.
type ClaveCache = (i64, i64, bool);
static CACHE: std::sync::LazyLock<std::sync::Mutex<HashMap<ClaveCache, (Option<NaiveDateTime>, std::time::Instant, Value)>>> =
    std::sync::LazyLock::new(Default::default);
const CACHE_DURA: std::time::Duration = std::time::Duration::from_secs(300);
const CACHE_MAX: usize = 300;

pub async fn estadisticas(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>, Query(q): Query<Periodo>) -> R {
    let (blog, role) = access(&st, &s, &name).await?;
    let dias_periodo = match q.dias { Some(d @ (7 | 30 | 90 | 365)) => d, _ => 30 };
    // Con la casilla, fuera los robots disfrazados de navegador (ver visitas::sql_sin_disfrazados)
    let sin_robots = !(q.robots == "1" || (q.filtro == "1" && q.robots != "0"));
    let ultima: Option<NaiveDateTime> = sqlx::query_scalar("SELECT updated_at FROM ingest_state WHERE id = 1").fetch_one(&st.db).await?;
    let clave = (blog.id, dias_periodo, sin_robots);
    let guardado = CACHE.lock().ok().and_then(|c| c.get(&clave).filter(|(u, t, _)| *u == ultima && t.elapsed() < CACHE_DURA).map(|e| e.2.clone()));
    let datos = match guardado {
        Some(d) => d,
        None => {
            let d = datos(&st, &blog, dias_periodo, sin_robots, ultima).await?;
            if let Ok(mut c) = CACHE.lock() {
                c.retain(|_, (_, t, _)| t.elapsed() < CACHE_DURA);
                if c.len() >= CACHE_MAX {
                    c.clear();
                }
                c.insert(clave, (ultima, std::time::Instant::now(), d.clone()));
            }
            d
        }
    };
    page("estadisticas.html", merge_maps([
        context! { ocupa => super::espacio::del_blog(&st, blog.id).await, blog => Serde(&blog), role => role },
        datos,
        base(&st, &s).await?,
    ]))
}

async fn datos(st: &AppState, blog: &crate::db::Blog, dias_periodo: i64, sin_robots: bool, ultima: Option<NaiveDateTime>) -> Result<Value, AppError> {
    let dbp = &st.db;
    let b = blog.name.clone();
    let ahora = db::now();
    let hoy = ahora.date();
    let ini = (hoy - Duration::days(dias_periodo - 1)).max(desde());
    // periodo anterior, del mismo largo (solo si hay datos fiables de entonces)
    let largo = (hoy - ini).num_days() + 1;
    let ini_ant = ini - Duration::days(largo);
    let hay_anterior = ini_ant >= desde();
    // Con la casilla, fuera los robots disfrazados en todo lo que se guarda por visitante.
    // Siempre lleva un parámetro (?) más: el primer día.
    let nd: String = if sin_robots { format!(" AND {}", crate::visitas::sql_sin_disfrazados()) } else { " AND ? IS NOT NULL".into() };
    let nd = nd.as_str();

    // --- cifras
    let vistas = |a: NaiveDate, z: NaiveDate| {
        let sql = if sin_robots {
            format!("SELECT CAST(SUM(views) AS SIGNED) FROM visit_visitors WHERE blog = ? AND day >= ? AND day <= ?{nd}")
        } else {
            format!("SELECT CAST(SUM(views) AS SIGNED) FROM visit_days WHERE blog = ? AND day >= ? AND day <= ?{nd}")
        };
        sqlx::query_scalar::<_, Option<i64>>(sqlx::AssertSqlSafe(sql)).bind(b.clone()).bind(a).bind(z).bind(a).fetch_one(dbp)
    };
    let visitantes = |a: NaiveDate, z: NaiveDate| {
        let sql = format!("SELECT COUNT(DISTINCT vhash) FROM visit_visitors WHERE blog = ? AND day >= ? AND day <= ? AND views > 0{nd}");
        sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(sql)).bind(b.clone()).bind(a).bind(z).bind(a).fetch_one(dbp)
    };
    let visitas = |a: NaiveDate, z: NaiveDate| {
        let sql = format!(
            "SELECT COUNT(*), CAST(SUM(pages) AS SIGNED), CAST(SUM(pages = 1) AS SIGNED) FROM visit_sessions WHERE blog = ? AND day >= ? AND day <= ?{nd}"
        );
        sqlx::query_as::<_, (i64, Option<i64>, Option<i64>)>(sqlx::AssertSqlSafe(sql)).bind(b.clone()).bind(a).bind(z).bind(a).fetch_one(dbp)
    };
    let fin_ant = ini - Duration::days(1);
    let v_vistas = vistas(ini, hoy).await?.unwrap_or(0);
    let v_visitantes = visitantes(ini, hoy).await?;
    let (v_visitas, v_paginas, v_rebote) = visitas(ini, hoy).await?;
    let (a_vistas, a_visitantes, a_visitas) = if hay_anterior {
        (Some(vistas(ini_ant, fin_ant).await?.unwrap_or(0)), Some(visitantes(ini_ant, fin_ant).await?), Some(visitas(ini_ant, fin_ant).await?.0))
    } else {
        (None, None, None)
    };
    let por_visita = if v_visitas > 0 { format!("{:.1}", v_paginas.unwrap_or(0) as f64 / v_visitas as f64).replace('.', ",") } else { "—".into() };
    let rebote = if v_visitas > 0 { format!("{} %", (v_rebote.unwrap_or(0) as f64 * 100.0 / v_visitas as f64).round() as i64) } else { "—".into() };
    let (segs, medidas): (Option<i64>, Option<i64>) =
        sqlx::query_as("SELECT CAST(SUM(secs) AS SIGNED), CAST(SUM(timed) AS SIGNED) FROM visit_pages WHERE blog = ? AND day >= ?")
            .bind(&b).bind(ini).fetch_one(dbp).await?;
    let lectura = duracion(segs.unwrap_or(0) / medidas.unwrap_or(0).max(1));
    // vuelven: visitantes del periodo que ya habían venido otro día antes
    let vuelven: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT COUNT(DISTINCT v.vhash) FROM visit_visitors v WHERE v.blog = ? AND v.day >= ? AND v.views > 0
         AND EXISTS (SELECT 1 FROM visit_visitors w WHERE w.vhash = v.vhash AND w.blog = v.blog AND w.views > 0 AND w.day < v.day){nd}"
    )))
    .bind(&b).bind(ini).bind(ini).fetch_one(dbp).await?;
    let vuelven_pct = if v_visitantes > 0 { (vuelven as f64 * 100.0 / v_visitantes as f64).round() as i64 } else { 0 };
    let ahora_mismo: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT COUNT(DISTINCT vhash) FROM visit_sessions WHERE blog = ? AND last_at >= ?{nd}")))
        .bind(&b).bind(ahora - Duration::minutes(30)).bind(hoy - Duration::days(1)).fetch_one(dbp).await?;
    let feeds: Vec<(String, i64)> = sqlx::query_as(
        "SELECT service, MAX(subscribers) FROM visit_feeds WHERE blog = ? AND day >= ? GROUP BY service ORDER BY 2 DESC",
    )
    .bind(&b).bind(hoy - Duration::days(6)).fetch_all(dbp).await?;
    let suscriptores: i64 = feeds.iter().map(|f| f.1).sum();

    // --- gráficos
    let dias: Vec<(NaiveDate, i64, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(if sin_robots {
        format!("SELECT day, CAST(SUM(views) AS SIGNED), COUNT(*) FROM visit_visitors WHERE blog = ? AND day >= ? AND views > 0{nd} GROUP BY day ORDER BY day")
    } else {
        format!("SELECT day, CAST(views AS SIGNED), CAST(visitors AS SIGNED) FROM visit_days WHERE blog = ? AND day >= ?{nd} ORDER BY day")
    }))
    .bind(&b).bind(ini).bind(ini).fetch_all(dbp).await?;
    let serie: Vec<(String, i64, i64, bool)> = (0..largo)
        .map(|i| {
            let d = ini + Duration::days(i);
            let f = dias.iter().find(|x| x.0 == d);
            (d.format("%d/%m").to_string(), f.map(|x| x.1).unwrap_or(0), f.map(|x| x.2).unwrap_or(0), d == hoy)
        })
        .collect();
    let horas_utc: Vec<(NaiveDateTime, i64)> =
        sqlx::query_as("SELECT hour, CAST(views AS SIGNED) FROM visit_hours WHERE blog = ? AND hour >= ? AND views > 0")
            .bind(&b).bind(ini.and_hms_opt(0, 0, 0).unwrap()).fetch_all(dbp).await?;
    let mut por_hora = [0i64; 24];
    let mut por_dia = [0i64; 7];
    for (h, v) in &horas_utc {
        let l = hora_espana(*h);
        por_hora[l.hour() as usize] += v;
        por_dia[l.weekday().num_days_from_monday() as usize] += v;
    }
    let horas: Vec<(String, i64, i64, bool)> = (0..24).map(|h| (format!("{h:02}"), por_hora[h], 0, h % 6 == 0)).collect();
    const DIAS: [&str; 7] = ["lunes", "martes", "miércoles", "jueves", "viernes", "sábado", "domingo"];
    let semana: Vec<(String, i64, i64, bool)> = (0..7).map(|d| (DIAS[d].to_string(), por_dia[d], 0, true)).collect();

    // --- listas
    let titulos: HashMap<String, String> = db::published_posts(dbp, blog.id)
        .await?
        .iter()
        .map(|p| (generator::post_path(p), crate::render::sin_etiquetas(&p.title)))
        .collect();
    let blog_url = st.cfg.blog_url(&blog.name);
    let titulo = |ruta: &str| {
        titulos.get(ruta).cloned().unwrap_or_else(|| match ruta {
            "/" => "Portada del blog".into(),
            "/archivo/" => "Archivo".into(),
            r if r.starts_with("/categoria/") => format!("Categoría: {}", r.trim_start_matches("/categoria/").trim_end_matches('/')),
            r => r.to_string(),
        })
    };
    let paginas_q: Vec<(String, i64, Option<i64>, Option<i64>)> = sqlx::query_as(
        "SELECT path, CAST(SUM(views) AS SIGNED), CAST(SUM(secs) AS SIGNED), CAST(SUM(timed) AS SIGNED) FROM visit_pages
         WHERE blog = ? AND day >= ? GROUP BY path HAVING SUM(views) > 0 ORDER BY 2 DESC LIMIT 25",
    )
    .bind(&b).bind(ini).fetch_all(dbp).await?;
    let mut paginas = filas(paginas_q.iter().map(|p| (titulo(&p.0), p.1)).collect());
    for (f, p) in paginas.iter_mut().zip(&paginas_q) {
        f.url = Some(format!("{blog_url}{}", p.0));
        let m = p.3.unwrap_or(0);
        if m > 0 {
            f.extra = duracion(p.2.unwrap_or(0) / m);
        }
    }
    let lista_rutas = |col: &'static str| {
        let sql = format!("SELECT {col}, COUNT(*) FROM visit_sessions WHERE blog = ? AND day >= ?{nd} GROUP BY {col} ORDER BY 2 DESC LIMIT 10");
        sqlx::query_as::<_, (String, i64)>(sqlx::AssertSqlSafe(sql)).bind(b.clone()).bind(ini).bind(ini).fetch_all(dbp)
    };
    let con_enlaces = |v: Vec<(String, i64)>| {
        let urls: Vec<String> = v.iter().map(|x| format!("{blog_url}{}", x.0)).collect();
        let mut f = filas(v.into_iter().map(|(r, n)| (titulo(&r), n)).collect());
        for (x, u) in f.iter_mut().zip(urls) {
            x.url = Some(u);
        }
        f
    };
    let entradas = con_enlaces(lista_rutas("entry_path").await?);
    let salidas = con_enlaces(lista_rutas("exit_path").await?);
    let suma_tabla = |tabla: &'static str, col: &'static str, n: i64| {
        let sql = format!("SELECT {col}, CAST(SUM(views) AS SIGNED) FROM {tabla} WHERE blog = ? AND day >= ? GROUP BY {col} ORDER BY 2 DESC LIMIT {n}");
        sqlx::query_as::<_, (String, i64)>(sqlx::AssertSqlSafe(sql)).bind(b.clone()).bind(ini).fetch_all(dbp)
    };
    let webs = filas(suma_tabla("visit_blog_refs", "host", 15).await?);
    let mut enlaces = filas(suma_tabla("visit_ref_urls", "url", 15).await?);
    for e in enlaces.iter_mut() {
        e.url = Some(format!("https://{}", e.t));
    }
    let dim = |d: &'static str, n: i64| {
        sqlx::query_as::<_, (String, i64)>(
            "SELECT value, CAST(SUM(views) AS SIGNED) FROM visit_dims WHERE blog = ? AND dim = ? AND day >= ? GROUP BY value ORDER BY 2 DESC LIMIT ?",
        )
        .bind(b.clone()).bind(d).bind(ini).bind(n).fetch_all(dbp)
    };
    let dispositivos = filas(dim("dispositivo", 5).await?);
    let pantallas = filas(dim("pantalla", 5).await?);
    let navegadores = filas(dim("navegador", 8).await?);
    let sistemas = filas(dim("sistema", 8).await?);
    let temas = filas(dim("tema", 2).await?);
    let idiomas = filas(dim("idioma", 10).await?.into_iter().map(|(c, n)| (idioma(&c), n)).collect());
    let campanas = filas(dim("campana", 10).await?);
    let robots = filas(dim("robot", 15).await?);
    let paises = filas(
        sqlx::query_as::<_, (String, i64)>(sqlx::AssertSqlSafe(format!(
            "SELECT country, COUNT(DISTINCT vhash) FROM visit_visitors WHERE blog = ? AND day >= ? AND views > 0{nd} GROUP BY country ORDER BY 2 DESC LIMIT 12"
        )))
        .bind(&b).bind(ini).bind(ini).fetch_all(dbp).await?
        .into_iter().map(|(c, n)| (pais(&c), n)).collect(),
    );
    let ciudades = filas(
        sqlx::query_as::<_, (String, String, i64)>(sqlx::AssertSqlSafe(format!(
            "SELECT city, country, COUNT(DISTINCT vhash) FROM visit_visitors WHERE blog = ? AND day >= ? AND views > 0 AND city <> ''{nd}
             GROUP BY city, country ORDER BY 3 DESC LIMIT 12"
        )))
        .bind(&b).bind(ini).bind(ini).fetch_all(dbp).await?
        .into_iter().map(|(c, p, n)| (format!("{c} ({})", nombre_pais(&p)), n)).collect(),
    );

    Ok(context! {
        blog_url => blog_url, dias_periodo => dias_periodo, sin_robots => sin_robots,
        disfraz_blogs => crate::visitas::DISFRAZ_BLOGS, disfraz_paginas => crate::visitas::DISFRAZ_PAGINAS,
        vistas => v_vistas, vistas_var => variacion(v_vistas, a_vistas),
        visitantes => v_visitantes, visitantes_var => variacion(v_visitantes, a_visitantes),
        visitas => v_visitas, visitas_var => variacion(v_visitas, a_visitas),
        por_visita => por_visita, rebote => rebote, lectura => lectura, vuelven => vuelven, vuelven_pct => vuelven_pct,
        ahora_mismo => ahora_mismo, suscriptores => suscriptores, feeds => Serde(filas(feeds)),
        dias => Serde(barras(&serie, 960.0)), n_dias => largo,
        horas => Serde(barras(&horas, 960.0)), semana => Serde(barras(&semana, 960.0)),
        paginas => Serde(paginas), entradas => Serde(entradas), salidas => Serde(salidas),
        webs => Serde(webs), enlaces => Serde(enlaces), campanas => Serde(campanas),
        paises => Serde(paises), ciudades => Serde(ciudades), idiomas => Serde(idiomas),
        dispositivos => Serde(dispositivos), pantallas => Serde(pantallas), navegadores => Serde(navegadores),
        sistemas => Serde(sistemas), temas => Serde(temas), robots => Serde(robots),
        desde => desde().format("%d/%m/%Y").to_string(), inicio => ini.format("%d/%m/%Y").to_string(),
        ultima => ultima.map(|t| t.format("%d/%m/%Y %H:%M").to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatos() {
        assert_eq!(idioma("es-MX"), "Español (México)");
        assert_eq!(idioma("ca"), "Catalán");
        assert_eq!(variacion(120, Some(100)), "+20 %");
        assert_eq!(variacion(80, Some(100)), "−20 %");
        assert_eq!(variacion(80, None), "");
        assert_eq!(duracion(95), "1 min 35 s");
        let invierno = NaiveDate::from_ymd_opt(2026, 11, 29).unwrap().and_hms_opt(23, 30, 0).unwrap();
        assert_eq!(hora_espana(invierno).hour(), 0);
        let verano = NaiveDate::from_ymd_opt(2026, 7, 1).unwrap().and_hms_opt(10, 0, 0).unwrap();
        assert_eq!(hora_espana(verano).hour(), 12);
        let f = filas(vec![("a".into(), 3), ("b".into(), 1)]);
        assert_eq!((f[0].pct, f[1].pct), (75.0, 25.0));
    }
}
