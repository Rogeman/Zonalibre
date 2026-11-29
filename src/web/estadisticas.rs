//! /b/{blog}/estadisticas: las visitas de un blog, para quienes lo escriben.
//! Los datos salen de visitas.rs (páginas vistas por personas con navegador, sin robots).

use super::monitor::barras;
use super::panel::{access, base};
use super::{page, AppError, AppState, Auth};
use crate::{db, generator};
use axum::extract::{Path, State};
use axum::response::Response;
use chrono::{Duration, NaiveDate};
use minijinja::{context, value::Serde};
use std::collections::HashMap;

type R = Result<Response, AppError>;

/// Desde este día las visitas se cuentan con la baliza (antes se contaban también rastreadores)
pub const DESDE: (i32, u32, u32) = (2026, 11, 29);

fn desde() -> NaiveDate {
    NaiveDate::from_ymd_opt(DESDE.0, DESDE.1, DESDE.2).unwrap()
}

fn pais(c: &str) -> String {
    let nombre = match c {
        "ES" => "España", "US" => "Estados Unidos", "MX" => "México", "AR" => "Argentina", "CO" => "Colombia",
        "CL" => "Chile", "PE" => "Perú", "VE" => "Venezuela", "EC" => "Ecuador", "UY" => "Uruguay", "BO" => "Bolivia",
        "PY" => "Paraguay", "CR" => "Costa Rica", "DO" => "República Dominicana", "GT" => "Guatemala", "CU" => "Cuba",
        "SV" => "El Salvador", "HN" => "Honduras", "NI" => "Nicaragua", "PA" => "Panamá", "PR" => "Puerto Rico",
        "FR" => "Francia", "DE" => "Alemania", "GB" => "Reino Unido", "IT" => "Italia", "PT" => "Portugal",
        "NL" => "Países Bajos", "BE" => "Bélgica", "CH" => "Suiza", "AT" => "Austria", "IE" => "Irlanda",
        "SE" => "Suecia", "NO" => "Noruega", "DK" => "Dinamarca", "FI" => "Finlandia", "PL" => "Polonia",
        "LU" => "Luxemburgo", "RU" => "Rusia", "CN" => "China", "JP" => "Japón", "IN" => "India", "SG" => "Singapur",
        "BR" => "Brasil", "CA" => "Canadá", "AU" => "Australia", "" => "Desconocido",
        x => x,
    };
    let bandera: String = if c.len() == 2 && c.bytes().all(|b| b.is_ascii_uppercase()) {
        c.chars().filter_map(|ch| char::from_u32(0x1F1E6 + (ch as u32 - 'A' as u32))).collect()
    } else {
        String::new()
    };
    format!("{bandera} {nombre}").trim().to_string()
}

pub async fn estadisticas(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>) -> R {
    let (blog, role) = access(&st, &s, &name).await?;
    let dbp = &st.db;
    let hoy = db::now().date();
    let ini30 = (hoy - Duration::days(29)).max(desde());
    let ini7 = (hoy - Duration::days(6)).max(desde());

    let dias: Vec<(NaiveDate, i64, i64)> = sqlx::query_as(
        "SELECT day, CAST(views AS SIGNED), CAST(visitors AS SIGNED) FROM visit_days WHERE blog = ? AND day >= ? ORDER BY day",
    )
    .bind(&blog.name)
    .bind(ini30)
    .fetch_all(dbp)
    .await?;
    let suma = |desde: NaiveDate| dias.iter().filter(|d| d.0 >= desde).map(|d| d.1).sum::<i64>();
    // visitantes distintos en el periodo (la huella de la IP es la misma de un día a otro)
    let distintos = |desde: NaiveDate| {
        sqlx::query_scalar::<_, i64>("SELECT COUNT(DISTINCT vhash) FROM visit_visitors WHERE blog = ? AND day >= ? AND views > 0")
            .bind(blog.name.clone())
            .bind(desde)
            .fetch_one(dbp)
    };
    let (vis_hoy, vis_7, vis_30) = (distintos(hoy).await?, distintos(ini7).await?, distintos(ini30).await?);

    // gráfico: un día por barra, desde el primero con datos fiables
    let n = (hoy - ini30).num_days() + 1;
    let serie: Vec<(String, i64, i64, bool)> = (0..n)
        .map(|i| {
            let d = ini30 + Duration::days(i);
            let f = dias.iter().find(|x| x.0 == d);
            (d.format("%d/%m").to_string(), f.map(|x| x.1).unwrap_or(0), f.map(|x| x.2).unwrap_or(0), d == hoy)
        })
        .collect();

    // páginas más vistas, con el título de la entrada si lo es
    let paginas: Vec<(String, i64)> = sqlx::query_as(
        "SELECT path, CAST(SUM(views) AS SIGNED) FROM visit_pages WHERE blog = ? AND day >= ? GROUP BY path ORDER BY 2 DESC LIMIT 20",
    )
    .bind(&blog.name)
    .bind(ini30)
    .fetch_all(dbp)
    .await?;
    let titulos: HashMap<String, String> = db::published_posts(dbp, blog.id)
        .await?
        .iter()
        .map(|p| (generator::post_path(p), crate::render::sin_etiquetas(&p.title)))
        .collect();
    let blog_url = st.cfg.blog_url(&blog.name);
    let paginas: Vec<(String, String, i64)> = paginas
        .into_iter()
        .map(|(ruta, v)| {
            let t = titulos.get(&ruta).cloned().unwrap_or_else(|| match ruta.as_str() {
                "/" | "/index.html" => "Portada del blog".into(),
                "/archivo/" => "Archivo".into(),
                r if r.starts_with("/categoria/") => format!("Categoría: {}", r.trim_start_matches("/categoria/").trim_end_matches('/')),
                r => r.to_string(),
            });
            (format!("{blog_url}{ruta}"), t, v)
        })
        .collect();

    let refs: Vec<(String, i64)> = sqlx::query_as(
        "SELECT host, CAST(SUM(views) AS SIGNED) FROM visit_blog_refs WHERE blog = ? AND day >= ? GROUP BY host ORDER BY 2 DESC LIMIT 15",
    )
    .bind(&blog.name)
    .bind(ini30)
    .fetch_all(dbp)
    .await?;
    let paises: Vec<(String, i64)> = sqlx::query_as(
        "SELECT country, COUNT(DISTINCT vhash) FROM visit_visitors WHERE blog = ? AND day >= ? AND views > 0 GROUP BY country ORDER BY 2 DESC LIMIT 12",
    )
    .bind(&blog.name)
    .bind(ini30)
    .fetch_all(dbp)
    .await?;
    let paises: Vec<(String, i64)> = paises.into_iter().map(|(c, n)| (pais(&c), n)).collect();
    let ultima: Option<chrono::NaiveDateTime> = sqlx::query_scalar("SELECT updated_at FROM ingest_state WHERE id = 1").fetch_one(dbp).await?;

    page("estadisticas.html", context! {
        blog => Serde(&blog), role => role, blog_url => blog_url,
        vistas_hoy => suma(hoy), vistas_7 => suma(ini7), vistas_30 => suma(ini30),
        vis_hoy => vis_hoy, vis_7 => vis_7, vis_30 => vis_30,
        dias => Serde(barras(&serie, 960.0)), n_dias => n,
        paginas => Serde(paginas), refs => Serde(refs), paises => Serde(paises),
        desde => desde().format("%d/%m/%Y").to_string(),
        ultima => ultima.map(|t| t.format("%d/%m/%Y %H:%M").to_string()),
        ..base(&st, &s).await?
    })
}
