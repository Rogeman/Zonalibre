//! Posibles blogs de spam entre **todos** los blogs, para el monitor. A cada blog (aprobados y
//! antiguos incluidos) se le aplica la misma puntuación que a los de cuarentena
//! (`cuarentena::puntuar`, con sus últimas `cuarentena::ENTRADAS_MIRADAS` entradas publicadas).
//! Recorre todos, así que lo hace una tarea de fondo cada `CADA` y lo guarda en
//! <data_dir>/revision-spam.json para tenerlo al arrancar. Solo se muestra: a los blogs ya
//! aprobados no se les cambia nada.

use crate::config::Config;
use crate::cuarentena::{self, UMBRAL};
use crate::db::{self, Db};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};

/// Cada cuánto se recorre todo
const CADA: std::time::Duration = std::time::Duration::from_secs(6 * 3600);
/// Puntos desde los que un blog sale «a vigilar» (por debajo del umbral de sospechoso)
pub const VIGILAR: i32 = 2;
/// Cuántos «a vigilar» se enseñan, y cuántos sospechosos como mucho
const TOP_VIGILAR: usize = 20;
const MAX_SOSPECHOSOS: usize = 200;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Fila {
    pub nombre: String,
    pub titulo: String,
    pub url: String,
    pub cuarentena: bool,
    /// entradas miradas
    pub vistas: usize,
    pub enlaces: usize,
    pub dominios: usize,
    pub principal: Option<String>,
    pub pct: usize,
    pub puntos: i32,
    pub motivos: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Analisis {
    pub hecho: Option<chrono::NaiveDateTime>,
    pub tardo_s: u64,
    pub blogs: usize,
    pub sospechosos: Vec<Fila>,
    pub n_sospechosos: usize,
    pub vigilar: Vec<Fila>,
    pub n_vigilar: usize,
}

static ULTIMO: Mutex<Option<Analisis>> = Mutex::new(None);

fn fichero(cfg: &Config) -> std::path::PathBuf {
    cfg.data_dir.join("revision-spam.json")
}

/// El último recorrido (None: todavía ninguno)
pub fn ultimo() -> Option<Analisis> {
    ULTIMO.lock().ok().and_then(|g| g.clone())
}

/// Sospechosos (UMBRAL o más) y a vigilar (VIGILAR o más), los de más puntos primero
pub fn resumir(filas: Vec<Fila>) -> (Vec<Fila>, usize, Vec<Fila>, usize) {
    let mut filas: Vec<Fila> = filas.into_iter().filter(|f| f.puntos >= VIGILAR).collect();
    filas.sort_by(|a, b| b.puntos.cmp(&a.puntos).then(b.enlaces.cmp(&a.enlaces)).then(a.nombre.cmp(&b.nombre)));
    let (mut sos, mut vig): (Vec<Fila>, Vec<Fila>) = filas.into_iter().partition(|f| f.puntos >= UMBRAL);
    let (ns, nv) = (sos.len(), vig.len());
    sos.truncate(MAX_SOSPECHOSOS);
    vig.truncate(TOP_VIGILAR);
    (sos, ns, vig, nv)
}

/// Recorre todos los blogs, uno a uno y con pausas para no cargar la base de datos
pub async fn analizar(cfg: &Config, db: &Db) -> Result<Analisis> {
    let t = std::time::Instant::now();
    let blogs: Vec<(i64, String, String, bool)> = sqlx::query_as("SELECT id, name, title, cuarentena FROM blogs ORDER BY id").fetch_all(db).await?;
    let mut filas = Vec::with_capacity(blogs.len());
    for (id, nombre, titulo, en_cuarentena) in &blogs {
        let Some(d) = cuarentena::datos(db, *id).await? else { continue };
        let p = cuarentena::puntuar_datos(&d, &cfg.base_domain);
        let e = cuarentena::Enlaces { enlaces: p.enlaces, dominios: p.dominios, principal: p.principal.clone() };
        filas.push(Fila {
            url: cfg.blog_url(nombre),
            titulo: crate::render::sin_etiquetas(titulo),
            nombre: nombre.clone(),
            cuarentena: *en_cuarentena,
            vistas: d.entradas.len(),
            pct: e.pct(),
            enlaces: p.enlaces,
            dominios: p.dominios,
            principal: p.principal.map(|p| p.0),
            puntos: p.puntos,
            motivos: p.motivos,
        });
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    let (sospechosos, n_sospechosos, vigilar, n_vigilar) = resumir(filas);
    Ok(Analisis { hecho: Some(db::now()), tardo_s: t.elapsed().as_secs(), blogs: blogs.len(), sospechosos, n_sospechosos, vigilar, n_vigilar })
}

/// Tarea de fondo: el último recorrido de disco al arrancar y uno nuevo cada `CADA`
/// (el primero a los 3 minutos de arrancar, para no sumarse al arranque).
pub fn arrancar(cfg: Arc<Config>, db: Db) {
    let _ = std::fs::remove_file(cfg.data_dir.join("enlaces.json")); // el de antes (solo enlaces)
    if let Some(a) = std::fs::read(fichero(&cfg)).ok().and_then(|b| serde_json::from_slice::<Analisis>(&b).ok()) {
        if let Ok(mut g) = ULTIMO.lock() {
            *g = Some(a);
        }
    }
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(180)).await;
        loop {
            match analizar(&cfg, &db).await {
                Ok(a) => {
                    tracing::info!("revisión de spam: {} blogs en {} s, {} sospechosos, {} a vigilar", a.blogs, a.tardo_s, a.n_sospechosos, a.n_vigilar);
                    if let Ok(b) = serde_json::to_vec(&a) {
                        let tmp = fichero(&cfg).with_extension("json.tmp");
                        if let Err(e) = std::fs::write(&tmp, b).and_then(|_| std::fs::rename(&tmp, fichero(&cfg))) {
                            tracing::warn!("revisión de spam: no se pudo guardar: {e}");
                        }
                    }
                    if let Ok(mut g) = ULTIMO.lock() {
                        *g = Some(a);
                    }
                }
                Err(e) => tracing::warn!("revisión de spam: {e:#}"),
            }
            tokio::time::sleep(CADA).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fila(n: &str, puntos: i32) -> Fila {
        Fila { nombre: n.into(), titulo: String::new(), url: String::new(), cuarentena: false, vistas: 1, enlaces: 1, dominios: 1, principal: None, pct: 100, puntos, motivos: vec![] }
    }

    #[test]
    fn resumen() {
        let (s, ns, v, nv) = resumir(vec![fila("a", 2), fila("b", 0), fila("c", 9), fila("d", 4), fila("e", 1)]);
        assert_eq!((ns, nv), (2, 1));
        assert_eq!(s.iter().map(|f| f.nombre.as_str()).collect::<Vec<_>>(), ["c", "d"]);
        assert_eq!(v[0].nombre, "a");
    }
}
