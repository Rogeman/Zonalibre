//! Enlaces a fuera de **todos** los blogs, para el monitor: cuántos enlaces pone cada uno en sus
//! últimas `ENTRADAS` entradas publicadas, a cuántos dominios distintos y si casi todos van al
//! mismo sitio («muy sospechoso», ver `cuarentena::Enlaces`). Lo de los blogs en cuarentena se
//! calcula al momento (cuarentena.rs); esto recorre todos, así que lo hace una tarea de fondo cada
//! `CADA` y lo guarda en <data_dir>/enlaces.json para tenerlo al arrancar. Solo se muestra: no
//! cambia nada de los blogs ya aprobados.

use crate::config::Config;
use crate::cuarentena::Enlaces;
use crate::db::{self, Db};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};

/// Entradas publicadas (las últimas) que se miran de cada blog
pub const ENTRADAS: i64 = 50;
/// Cada cuánto se recorre todo
const CADA: std::time::Duration = std::time::Duration::from_secs(6 * 3600);
/// Cuántos «los que más enlazan» se enseñan (los muy sospechosos salen todos, hasta `MAX_MUY`)
const TOP: usize = 20;
const MAX_MUY: usize = 200;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Fila {
    pub nombre: String,
    pub titulo: String,
    pub url: String,
    pub cuarentena: bool,
    /// entradas miradas (como mucho ENTRADAS)
    pub vistas: usize,
    pub enlaces: usize,
    pub dominios: usize,
    pub principal: Option<String>,
    pub pct: usize,
    pub muy_sospechoso: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Analisis {
    pub hecho: Option<chrono::NaiveDateTime>,
    pub tardo_s: u64,
    pub blogs: usize,
    pub con_enlaces: usize,
    pub enlaces: usize,
    pub muy: Vec<Fila>,
    pub n_muy: usize,
    pub top: Vec<Fila>,
}

static ULTIMO: Mutex<Option<Analisis>> = Mutex::new(None);

fn fichero(cfg: &Config) -> std::path::PathBuf {
    cfg.data_dir.join("enlaces.json")
}

/// El último recorrido (None: todavía ninguno)
pub fn ultimo() -> Option<Analisis> {
    ULTIMO.lock().ok().and_then(|g| g.clone())
}

/// Ordena y recorta: muy sospechosos (más enlaces primero) y los que más enlazan
pub fn resumir(filas: Vec<Fila>) -> (Vec<Fila>, usize, Vec<Fila>) {
    let mut muy: Vec<Fila> = filas.iter().filter(|f| f.muy_sospechoso).cloned().collect();
    muy.sort_by(|a, b| b.enlaces.cmp(&a.enlaces).then(a.nombre.cmp(&b.nombre)));
    let n_muy = muy.len();
    muy.truncate(MAX_MUY);
    let mut top: Vec<Fila> = filas.into_iter().filter(|f| f.enlaces > 0).collect();
    top.sort_by(|a, b| b.enlaces.cmp(&a.enlaces).then(a.nombre.cmp(&b.nombre)));
    top.truncate(TOP);
    (muy, n_muy, top)
}

/// Recorre todos los blogs, uno a uno y con pausas para no cargar la base de datos
pub async fn analizar(cfg: &Config, db: &Db) -> Result<Analisis> {
    let t = std::time::Instant::now();
    let blogs: Vec<(i64, String, String, bool)> = sqlx::query_as("SELECT id, name, title, cuarentena FROM blogs ORDER BY id").fetch_all(db).await?;
    let mut filas = Vec::with_capacity(blogs.len());
    let (mut con_enlaces, mut total) = (0, 0);
    for (id, nombre, titulo, cuarentena) in &blogs {
        let htmls: Vec<String> = sqlx::query_scalar(
            "SELECT CONCAT(body_html, COALESCE(body_more_html, '')) FROM posts
             WHERE blog_id = ? AND status = 'published' ORDER BY published_at DESC, id DESC LIMIT ?",
        )
        .bind(id)
        .bind(ENTRADAS)
        .fetch_all(db)
        .await?;
        let e = Enlaces::de(htmls.iter().map(|h| h.as_str()), &cfg.base_domain);
        if e.enlaces > 0 {
            con_enlaces += 1;
        }
        total += e.enlaces;
        filas.push(Fila {
            url: cfg.blog_url(nombre),
            titulo: crate::render::sin_etiquetas(titulo),
            nombre: nombre.clone(),
            cuarentena: *cuarentena,
            vistas: htmls.len(),
            pct: e.pct(),
            enlaces: e.enlaces,
            dominios: e.dominios,
            principal: e.principal.map(|p| p.0),
            muy_sospechoso: e.muy_sospechoso,
        });
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    let (muy, n_muy, top) = resumir(filas);
    Ok(Analisis { hecho: Some(db::now()), tardo_s: t.elapsed().as_secs(), blogs: blogs.len(), con_enlaces, enlaces: total, muy, n_muy, top })
}

/// Tarea de fondo: el último recorrido de disco al arrancar y uno nuevo cada `CADA`
/// (el primero a los 3 minutos de arrancar, para no sumarse al arranque).
pub fn arrancar(cfg: Arc<Config>, db: Db) {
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
                    tracing::info!("enlaces: {} blogs en {} s, {} muy sospechosos", a.blogs, a.tardo_s, a.n_muy);
                    if let Ok(b) = serde_json::to_vec(&a) {
                        let tmp = fichero(&cfg).with_extension("json.tmp");
                        if let Err(e) = std::fs::write(&tmp, b).and_then(|_| std::fs::rename(&tmp, fichero(&cfg))) {
                            tracing::warn!("enlaces: no se pudo guardar: {e}");
                        }
                    }
                    if let Ok(mut g) = ULTIMO.lock() {
                        *g = Some(a);
                    }
                }
                Err(e) => tracing::warn!("enlaces: {e:#}"),
            }
            tokio::time::sleep(CADA).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fila(n: &str, enlaces: usize, muy: bool) -> Fila {
        Fila { nombre: n.into(), titulo: String::new(), url: String::new(), cuarentena: false, vistas: 1, enlaces, dominios: 1, principal: None, pct: 100, muy_sospechoso: muy }
    }

    #[test]
    fn resumen() {
        let (muy, n, top) = resumir(vec![fila("a", 5, false), fila("b", 0, false), fila("c", 9, true), fila("d", 3, true)]);
        assert_eq!(n, 2);
        assert_eq!(muy.iter().map(|f| f.nombre.as_str()).collect::<Vec<_>>(), ["c", "d"]);
        assert_eq!(top.iter().map(|f| f.nombre.as_str()).collect::<Vec<_>>(), ["c", "a", "d"]);
    }
}
