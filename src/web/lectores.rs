//! Lectores de cada entrada: cuántas personas distintas la han visto (opción de Aspecto «Mostrar
//! cuántos lectores ha tenido cada entrada»).
//!
//! El número no va en el HTML (habría que regenerar el blog con cada visita): las páginas llevan
//! un hueco vacío (<span class="lectores" data-ruta="...">) y un JS pequeño (lectores.js, servido
//! por el panel como el del scroll continuo) lo rellena con <blog>.zonalibre.org/_lectores.json,
//! que Apache pasa a /_lectores/<blog> (deploy/apache-zonalibre-blogs-nuevos.conf).
//!
//! Lector = huella distinta (visit_readers, ver visitas.rs) que pidió la baliza de la página, sin
//! robots (no piden la baliza o se declaran) ni robots disfrazados (los que algún día leyeron
//! páginas de muchos blogs o demasiadas, ver visitas::DISFRAZ_*). Hay datos desde que existe la
//! tabla (o desde los logs que se rellenaron con `zonalibre rellenar-lectores`), no de antes.
//!
//! Se calcula como mucho cada 5 minutos por blog y Cloudflare lo guarda otros 5 (Cache-Control).

use super::AppState;
use axum::extract::{Path, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const VIGENCIA: Duration = Duration::from_secs(300);

pub const JS: &str = include_str!("../../templates/blog/lectores.js");

/// Ruta del JS en el panel, con su versión (cambia con el contenido)
pub fn js_ruta() -> String {
    let v = crate::auth::sha(JS);
    format!("/static/lectores.js?v={}", &v[..10])
}

/// blog -> (cuándo, JSON; None si el blog no existe o no tiene la opción)
type Cache = Mutex<HashMap<String, (Instant, Option<Arc<String>>)>>;

fn cache() -> &'static Cache {
    static C: OnceLock<Cache> = OnceLock::new();
    C.get_or_init(Default::default)
}

/// Huellas de los robots disfrazados (de cualquier día), recalculadas cada 5 minutos
async fn disfrazados(db: &crate::db::Db) -> anyhow::Result<Arc<HashSet<String>>> {
    static C: OnceLock<Mutex<Option<(Instant, Arc<HashSet<String>>)>>> = OnceLock::new();
    let c = C.get_or_init(Default::default);
    if let Some((t, s)) = c.lock().unwrap().as_ref() {
        if t.elapsed() < VIGENCIA {
            return Ok(s.clone());
        }
    }
    let desde: Option<chrono::NaiveDate> = sqlx::query_scalar("SELECT MIN(day) FROM visit_readers").fetch_one(db).await?;
    let Some(desde) = desde else { return Ok(Arc::default()) };
    let q = format!(
        "SELECT DISTINCT vhash FROM (SELECT vhash FROM visit_visitors WHERE day >= ? GROUP BY day, vhash HAVING COUNT(*) >= {} OR SUM(views) >= {}) d",
        crate::visitas::DISFRAZ_BLOGS,
        crate::visitas::DISFRAZ_PAGINAS
    );
    let v: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(q)).bind(desde).fetch_all(db).await?;
    let s = Arc::new(v.into_iter().collect::<HashSet<_>>());
    *c.lock().unwrap() = Some((Instant::now(), s.clone()));
    Ok(s)
}

/// {ruta: lectores} de un blog con la opción activada (solo las rutas con alguno)
async fn calcular(st: &AppState, blog: &str) -> anyhow::Result<Option<Arc<String>>> {
    let Some(b) = crate::db::blog_by_name(&st.db, blog).await? else { return Ok(None) };
    if !crate::themes::Settings::parse(&b.settings).lectores {
        return Ok(None);
    }
    let fuera = disfrazados(&st.db).await?;
    let filas: Vec<(String, String)> = sqlx::query_as("SELECT path, vhash FROM visit_readers WHERE blog = ?").bind(&b.name).fetch_all(&st.db).await?;
    let mut n: BTreeMap<String, u64> = BTreeMap::new();
    for (ruta, h) in filas {
        if !fuera.contains(&h) {
            *n.entry(ruta).or_default() += 1;
        }
    }
    Ok(Some(Arc::new(serde_json::to_string(&n)?)))
}

/// GET /_lectores/{blog} (en los blogs, <blog>.zonalibre.org/_lectores.json)
pub async fn lectores(State(st): State<AppState>, Path(blog): Path<String>) -> Response {
    responder(&st, &blog).await
}

pub async fn responder(st: &AppState, blog: &str) -> Response {
    let blog = blog.to_ascii_lowercase();
    if blog.is_empty() || blog.len() > 63 || !blog.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return StatusCode::NOT_FOUND.into_response();
    }
    let guardado = cache().lock().unwrap().get(&blog).filter(|(t, _)| t.elapsed() < VIGENCIA).map(|(_, j)| j.clone());
    let json = match guardado {
        Some(j) => j,
        None => match calcular(st, &blog).await {
            Ok(j) => {
                let mut c = cache().lock().unwrap();
                if c.len() > 5000 {
                    c.retain(|_, (t, _)| t.elapsed() < VIGENCIA);
                }
                c.insert(blog.clone(), (Instant::now(), j.clone()));
                j
            }
            Err(e) => {
                tracing::error!("lectores de {blog}: {e:#}");
                return (StatusCode::SERVICE_UNAVAILABLE, [(header::CACHE_CONTROL, "no-store")]).into_response();
            }
        },
    };
    let cabeceras = |ct: &'static str| [(header::CONTENT_TYPE, ct), (header::CACHE_CONTROL, "public, max-age=300, s-maxage=300"), (header::HeaderName::from_static("x-robots-tag"), "noindex")];
    match json {
        Some(j) => (cabeceras("application/json"), j.as_str().to_owned()).into_response(),
        None => (StatusCode::NOT_FOUND, cabeceras("text/plain; charset=utf-8"), "no").into_response(),
    }
}

/// Olvida lo calculado de un blog (al cambiar la opción en Aspecto)
pub fn olvidar(blog: &str) {
    cache().lock().unwrap().remove(&blog.to_ascii_lowercase());
}
