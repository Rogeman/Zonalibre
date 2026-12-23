//! Desde qué países se conectan los usuarios y los dueños de los blogs, para la administración.
//! Sale de lo que ya apunta la actividad (tabla events) al darse de alta, entrar en el panel y
//! crear un blog: país y ciudad aproximados, nunca la IP. Es solo una pista a la vista: no suma
//! puntos de spam (ver cuarentena.rs).

use crate::db::Db;
use crate::web::estadisticas::pais;
use anyhow::Result;
use serde::Serialize;
use sqlx::{MySql, QueryBuilder};
use std::collections::HashMap;

/// Un país desde el que se ha conectado alguien
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Lugar {
    /// bandera y nombre
    pub pais: String,
    /// la última ciudad vista en ese país (puede faltar)
    pub ciudad: String,
    /// «alta · 3 accesos · último 22/12/2026»
    pub detalle: String,
}

type Fila = (String, String, Option<String>, i64, i64, chrono::NaiveDateTime);

/// (clave, país, ciudad, altas, accesos, última vez), ya ordenadas -> lugares por clave
fn agrupar(filas: Vec<Fila>) -> HashMap<String, Vec<Lugar>> {
    let mut out: HashMap<String, Vec<Lugar>> = HashMap::new();
    for (clave, codigo, ciudad, altas, accesos, ultima) in filas {
        let mut partes = Vec::new();
        if altas > 0 {
            partes.push("alta".to_string());
        }
        if accesos > 0 {
            partes.push(format!("{accesos} acceso{}", if accesos == 1 { "" } else { "s" }));
        }
        partes.push(format!("último {}", ultima.format("%d/%m/%Y")));
        out.entry(clave).or_default().push(Lugar { pais: pais(&codigo), ciudad: ciudad.unwrap_or_default(), detalle: partes.join(" · ") });
    }
    out
}

async fn buscar(db: &Db, clave: &str, tablas: &str, valores: &[String]) -> Result<HashMap<String, Vec<Lugar>>> {
    if valores.is_empty() {
        return Ok(HashMap::new());
    }
    // `clave` y `tablas` son constantes de este módulo; los valores van como parámetros
    let mut qb: QueryBuilder<MySql> = QueryBuilder::new(format!(
        "SELECT {clave}, e.country, SUBSTRING_INDEX(GROUP_CONCAT(NULLIF(e.city, '') ORDER BY e.id DESC SEPARATOR '|'), '|', 1),
                CAST(SUM(e.kind = 'registro') AS SIGNED), CAST(SUM(e.kind <> 'registro') AS SIGNED), MAX(e.created_at)
         FROM {tablas}
         WHERE e.kind IN ('registro', 'login', 'blog_creado') AND e.country <> '' AND {clave} IN ("
    ));
    let mut sep = qb.separated(", ");
    for v in valores {
        sep.push_bind(v);
    }
    qb.push(format!(") GROUP BY {clave}, e.country ORDER BY SUM(e.kind = 'registro') > 0 DESC, MAX(e.id) DESC"));
    Ok(agrupar(qb.build_query_as().fetch_all(db).await?))
}

/// Países de cada usuario (por nombre de usuario): primero el del alta y luego los más recientes
pub async fn de_usuarios(db: &Db, usuarios: &[String]) -> Result<HashMap<String, Vec<Lugar>>> {
    buscar(db, "u.username", "events e JOIN users u ON u.id = e.user_id", usuarios).await
}

/// Países de los dueños de cada blog (por nombre del blog): primero el del alta y luego los más recientes
pub async fn de_blogs(db: &Db, blogs: &[String]) -> Result<HashMap<String, Vec<Lugar>>> {
    buscar(
        db,
        "b.name",
        "events e JOIN blog_members m ON m.user_id = e.user_id AND m.role = 'owner' JOIN blogs b ON b.id = m.blog_id",
        blogs,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lugares_por_clave() {
        let d = chrono::NaiveDate::from_ymd_opt(2026, 12, 22).unwrap().and_hms_opt(9, 0, 0).unwrap();
        let m = agrupar(vec![
            ("ana".into(), "IN".into(), Some("Bombay".into()), 1, 1, d),
            ("ana".into(), "ES".into(), None, 0, 3, d),
            ("luis".into(), "XX".into(), None, 1, 0, d),
        ]);
        assert_eq!(m["ana"].len(), 2);
        assert_eq!(m["ana"][0], Lugar { pais: "🇮🇳 India".into(), ciudad: "Bombay".into(), detalle: "alta · 1 acceso · último 22/12/2026".into() });
        assert_eq!(m["ana"][1].detalle, "3 accesos · último 22/12/2026");
        assert_eq!(m["luis"][0].detalle, "alta · último 22/12/2026");
    }
}
