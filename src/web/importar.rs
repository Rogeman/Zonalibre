//! Sección «Importar» del panel de cada blog: el mismo flujo para Facebook, Twitter/X, WordPress y LinkedIn.
//! Subir el zip (o sus partes, o el .xml de WordPress) → vista previa con casillas → importar las
//! elegidas como borradores, publicadas o (WordPress) como estaban. El trabajo va en segundo plano
//! y la página enseña cómo va. Cada red es solo un lector: src/importar/.
//!
//! Subida reanudable (la que usa el navegador con JS): cada fichero (el zip, o los que se escogen de
//! una carpeta ya descomprimida) va a trozos de pocos MB, cada uno en su petición, a
//! importaciones/<clave>/recibiendo/. Si se corta, el navegador pregunta qué tiene ya el servidor y
//! sigue por ahí. Al acabar («listo»), un zip o .xml suelto pasa a ser una parte; una carpeta se
//! empaqueta aquí en un zip. Sin JS queda la subida de siempre, de una vez (`subir`).

use super::panel::{access, base, CsrfOnly};
use super::{check_csrf, page, AppError, AppState, Auth};
use crate::db::Blog;
use crate::importar::{self as imp, wordpress, MedioGuardado, Publicacion, Red, Tipo};
use crate::{generator, media, render};
use axum::extract::{Multipart, Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use minijinja::{context, value::Serde};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;
use tokio::io::AsyncWriteExt;

type R = Result<Response, AppError>;

/// Mayor zip (o parte) que se acepta en una subida
pub const MAX_PARTE: u64 = 4 * 1024 * 1024 * 1024;
/// Entre todas las partes
const MAX_LOTE: u64 = 12 * 1024 * 1024 * 1024;
const MAX_PARTES: usize = 10;
/// Imágenes de fuera (WordPress, LinkedIn) que se bajan por entrada
const MAX_DESCARGAS_POR_ENTRADA: usize = 60;

fn bad(m: impl Into<String>) -> AppError {
    AppError::BadRequest(m.into())
}

fn red_de(id: &str) -> Result<Red, AppError> {
    Red::de(id).ok_or(AppError::NotFound)
}

/// Cómo va una importación (en memoria: si el servidor se reinicia, se vuelve a lanzar y las ya
/// importadas no se repiten).
#[derive(Clone, Serialize, Default)]
struct Progreso {
    activo: bool,
    total: usize,
    hechas: usize,
    importadas: usize,
    repetidas: usize,
    medios: usize,
    medios_fallidos: usize,
    comentarios: usize,
    publicar: String,
    error: Option<String>,
    /// imágenes de fuera que no se pudieron bajar (se quedan con su dirección de antes)
    avisos: Vec<String>,
    /// dirección antigua -> nueva (WordPress)
    mudanzas: Vec<(String, String)>,
}

static TRABAJOS: LazyLock<Mutex<HashMap<String, Progreso>>> = LazyLock::new(Default::default);

fn clave_trabajo(blog: &Blog, uid: i64, red: Red) -> String {
    format!("{}-{uid}-{}", blog.id, red.id())
}

fn progreso(k: &str) -> Option<Progreso> {
    TRABAJOS.lock().unwrap().get(k).cloned()
}

fn actualizar(k: &str, f: impl FnOnce(&mut Progreso)) {
    if let Some(p) = TRABAJOS.lock().unwrap().get_mut(k) {
        f(p);
    }
}

/// Carpeta con lo subido por este usuario a este blog desde esta red
fn carpeta(st: &AppState, blog: &Blog, uid: i64, red: Red) -> PathBuf {
    st.cfg.data_dir.join("importaciones").join(clave_trabajo(blog, uid, red))
}

/// Las partes subidas, en orden (parte-1.zip, parte-2.xml…)
fn partes(dir: &std::path::Path) -> Vec<PathBuf> {
    let mut v: Vec<(u32, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            let resto = n.strip_prefix("parte-")?;
            let num = resto.strip_suffix(".zip").or_else(|| resto.strip_suffix(".xml"))?.parse().ok()?;
            Some((num, e.path()))
        })
        .collect();
    v.sort();
    v.into_iter().map(|x| x.1).collect()
}

fn numero(p: &std::path::Path) -> u32 {
    p.file_stem().and_then(|s| s.to_str()).and_then(|s| s.strip_prefix("parte-")).and_then(|n| n.parse().ok()).unwrap_or(0)
}

fn tamano(ps: &[PathBuf]) -> u64 {
    ps.iter().filter_map(|p| p.metadata().ok()).map(|m| m.len()).sum()
}

/// Borra las importaciones abandonadas (más de 3 días sin tocar, contando la subida a medias).
fn limpiar_abandonadas(st: &AppState) {
    let raiz = st.cfg.data_dir.join("importaciones");
    let hace = |p: &std::path::Path| p.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
    for e in std::fs::read_dir(&raiz).into_iter().flatten().flatten() {
        let quieto = [hace(&e.path()), hace(&e.path().join(RECIBIENDO))].into_iter().flatten().min();
        let viejo = quieto.is_some_and(|d| d > Duration::from_secs(3 * 86400));
        let activo = TRABAJOS.lock().unwrap().get(&e.file_name().to_string_lossy().to_string()).is_some_and(|p| p.activo);
        if viejo && !activo {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// GET /b/{blog}/importar: las opciones
pub async fn inicio(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>) -> R {
    let (blog, role) = access(&st, &s, &name).await?;
    // blogs que vinieron del zonalibre antiguo (Movable Type): ya están importados
    let de_mt: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM posts WHERE blog_id = ? AND legacy_mt_id IS NOT NULL").bind(blog.id).fetch_one(&st.db).await?;
    page("importar_inicio.html", context! { blog => Serde(&blog), role => role, de_mt => de_mt, ..base(&st, &s).await? })
}

/// Publicaciones por página en la vista previa (el resto, con «Ver más»)
const POR_PAGINA: usize = 50;

#[derive(Serialize)]
struct Fila {
    /// número de la publicación en la lista (para los id de las casillas)
    n: usize,
    clave: String,
    fecha: String,
    /// título: el suyo (WordPress, artículos) o, si no hay texto, uno que la describa; si no, None
    /// (el título saldría de las primeras palabras y se repetiría)
    titulo: Option<String>,
    /// el texto entero
    texto: String,
    /// «Con foto», «Con vídeo», «Enlace» o «Texto»
    tipo: &'static str,
    /// miniaturas (dirección, es vídeo) de hasta 4 fotos o vídeos, y cuántos más hay
    minis: Vec<(String, bool)>,
    mas: usize,
    fotos: usize,
    videos: usize,
    faltan: usize,
    /// tarjeta del primer enlace: dominio y título
    enlace: Option<(String, String)>,
    enlaces: usize,
    comentarios: usize,
    categorias: String,
    borrador: bool,
    ya: bool,
    /// entra con el filtro elegido
    entra: bool,
    /// por qué no entra
    motivo: Option<String>,
}

/// Para la URL: todo lo que no es letra o número ASCII, en %XX
fn cod(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// El filtro en la URL (para «Ver más»), acabado en «&» si hay algo
fn consulta(f: &imp::filtro::Filtro) -> String {
    let mut q = String::new();
    for (k, v) in [("filtro", &f.filtro), ("foto", &f.foto), ("enlace", &f.enlace), ("texto", &f.texto)] {
        if v.is_some() {
            q.push_str(&format!("{k}=1&"));
        }
    }
    for (k, v) in [("excluir", &f.excluir), ("solo", &f.solo), ("desde", &f.desde), ("hasta", &f.hasta)] {
        if !v.trim().is_empty() {
            q.push_str(&format!("{k}={}&", cod(v.trim())));
        }
    }
    q
}

/// «https://www.ejemplo.org/x» -> «ejemplo.org»
fn dominio(url: &str) -> String {
    let h = url.split_once("://").map(|x| x.1).unwrap_or(url).split(['/', '?', '#']).next().unwrap_or("");
    h.strip_prefix("www.").unwrap_or(h).chars().take(80).collect()
}

fn fila(n: usize, p: &Publicacion, blog: &Blog, red: Red, v: u64, ya: bool, fuera: Option<imp::filtro::Fuera>) -> Fila {
    let fotos_zip = p.medios.iter().filter(|m| m.tipo == Tipo::Foto).count();
    let videos = p.medios.len() - fotos_zip;
    let t = imp::filtro::tipos(p);
    let tipo = if t.foto && fotos_zip == 0 && p.fotos.is_empty() && videos > 0 {
        "Con vídeo"
    } else if t.foto {
        "Con foto"
    } else if t.enlace {
        "Enlace"
    } else {
        "Texto"
    };
    let texto: String = imp::texto_plano(p).trim().chars().take(20_000).collect();
    let propio = p.titulo.as_deref().is_some_and(|t| !t.trim().is_empty());
    let titulo = (propio || texto.is_empty()).then(|| imp::titulo(p));
    let con_zip: Vec<_> = p.medios.iter().filter_map(|m| m.ubicacion.map(|u| (url_miniatura(blog, red, u, v), m.tipo == Tipo::Video))).collect();
    let minis: Vec<(String, bool)> = con_zip.into_iter().take(6).collect();
    let total_medios = p.medios.len() + p.fotos.len();
    Fila {
        n,
        clave: p.clave.clone(),
        fecha: generator::fecha_larga(&p.fecha),
        titulo,
        texto,
        tipo,
        mas: total_medios.saturating_sub(minis.len()),
        minis,
        fotos: fotos_zip + p.fotos.len(),
        videos,
        faltan: p.medios.iter().filter(|m| m.ubicacion.is_none()).count(),
        enlace: p.enlaces.first().map(|e| (dominio(&e.url), e.nombre.clone())),
        enlaces: p.enlaces.len(),
        comentarios: p.comentarios.len(),
        categorias: p.categorias.join(", "),
        borrador: p.borrador,
        ya,
        entra: fuera.is_none(),
        motivo: fuera.map(|f| f.motivo),
    }
}

/// 1320 -> «1.320»
fn miles(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push('.');
        }
        out.push(c);
    }
    out
}

/// Resumen del filtro para la vista previa
#[derive(Serialize, Default)]
struct Resumen {
    total: String,
    entran: String,
    n_entran: usize,
    /// candidatas de cada tipo (sin las ya importadas ni las que no tienen contenido propio)
    n_foto: usize,
    n_enlace: usize,
    n_texto: usize,
    /// (motivo, cuántas) de las que se quedan fuera
    grupos: Vec<(String, usize)>,
    /// (título, tipo) de algunas que entran
    si: Vec<(String, String)>,
    /// (título, motivo) de algunas que no entran (primero las que quita el filtro)
    no: Vec<(String, String)>,
}

/// GET /b/{blog}/importar/{red}
pub async fn pagina(
    State(st): State<AppState>,
    Auth(s): Auth,
    Path((name, red)): Path<(String, String)>,
    axum::extract::Query(filtro): axum::extract::Query<imp::filtro::Filtro>,
) -> R {
    let red = red_de(&red)?;
    let (blog, role) = access(&st, &s, &name).await?;
    let k = clave_trabajo(&blog, s.user.id, red);
    let dir = carpeta(&st, &blog, s.user.id, red);
    let ps = partes(&dir);
    let prog = progreso(&k);
    let mut filas = Vec::new();
    let mut avisos: Vec<String> = Vec::new();
    let mut resumen = Resumen::default();
    let mut otras_fuera: Vec<(String, String)> = Vec::new();
    let (mut total, mut propuestas, mut faltan) = (0usize, 0usize, 0usize);
    let pagina_n = filtro.pagina.unwrap_or(1).clamp(1, 100_000);
    let inicio = (pagina_n - 1) * POR_PAGINA;
    if !ps.is_empty() && !prog.as_ref().is_some_and(|p| p.activo) {
        let ps2 = ps.clone();
        let leido = tokio::task::spawn_blocking(move || -> anyhow::Result<_> { red.leer(&mut imp::abrir(&ps2)?) }).await?;
        match leido {
            Err(e) => {
                tracing::warn!("importar de {} ({name}): {e:#}", red.nombre());
                avisos.push("No se puede leer lo que has subido. ¿Está completo? Bórralo y vuelve a subirlo.".into());
            }
            Ok(exp) => {
                avisos = exp.avisos;
                let ya: HashSet<String> = sqlx::query_scalar("SELECT import_key FROM posts WHERE blog_id = ? AND import_key LIKE ?")
                    .bind(blog.id)
                    .bind(format!("{}%", red.prefijo()))
                    .fetch_all(&st.db)
                    .await?
                    .into_iter()
                    .collect();
                let criterio = filtro.criterio();
                // lo subido, por su tamaño y fecha: cambia si se sube otra cosa
                let version = ps
                    .iter()
                    .filter_map(|x| x.metadata().ok())
                    .map(|m| m.len() ^ m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs()))
                    .fold(0u64, |a, b| a.rotate_left(7) ^ b);
                for p in &exp.publicaciones {
                    let es_ya = ya.contains(&p.clave);
                    let fuera = criterio.fuera(p, es_ya);
                    if !es_ya && p.descartar.is_none() {
                        let t = imp::filtro::tipos(p);
                        resumen.n_foto += t.foto as usize;
                        resumen.n_enlace += t.enlace as usize;
                        resumen.n_texto += t.texto as usize;
                    }
                    match &fuera {
                        None => {
                            resumen.n_entran += 1;
                            if resumen.si.len() < 5 {
                                resumen.si.push((imp::titulo(p), imp::filtro::descripcion(imp::filtro::tipos(p)).to_string()));
                            }
                        }
                        Some(f) => {
                            match resumen.grupos.iter_mut().find(|g| g.0 == f.grupo) {
                                Some(g) => g.1 += 1,
                                None => resumen.grupos.push((f.grupo.clone(), 1)),
                            }
                            if !es_ya && p.descartar.is_none() && resumen.no.len() < 6 {
                                resumen.no.push((imp::titulo(p), f.motivo.clone()));
                            } else {
                                otras_fuera.push((imp::titulo(p), f.motivo.clone()));
                            }
                        }
                    }
                    total += 1;
                    propuestas += (p.descartar.is_none() && !es_ya) as usize;
                    faltan += p.medios.iter().filter(|m| m.ubicacion.is_none()).count();
                    if total > inicio && filas.len() < POR_PAGINA {
                        filas.push(fila(total - 1, p, &blog, red, version, es_ya, fuera));
                    }
                }
            }
        }
    }
    // ejemplos de fuera: primero los que quita el filtro, luego los demás
    for x in otras_fuera.into_iter().filter(|x| x.1 != "ya importada") {
        if resumen.no.len() >= 6 {
            break;
        }
        resumen.no.push(x);
    }
    resumen.grupos.sort_by(|a, b| b.1.cmp(&a.1));
    resumen.total = miles(total);
    resumen.entran = miles(resumen.n_entran);
    let c = filtro.criterio();
    let q = consulta(&filtro);
    page("importar.html", context! {
        blog => Serde(&blog), role => role, red => red.id(), red_nombre => red.nombre(), admite_xml => red.admite_xml(),
        filas => Serde(&filas), propuestas => propuestas, faltan => faltan, resumen => Serde(&resumen),
        f_foto => c.tipos.foto, f_enlace => c.tipos.enlace, f_texto => c.tipos.texto,
        f_excluir => filtro.excluir, f_solo => filtro.solo, f_desde => c.desde.map(|d| d.to_string()), f_hasta => c.hasta.map(|d| d.to_string()),
        filtrado => filtro.filtro.is_some(), total => total, pagina => pagina_n,
        siguiente => (inicio + filas.len() < total).then_some(pagina_n + 1), desde_n => inicio, consulta => q,
        partes => ps.len(), mb => tamano(&ps) / (1024 * 1024),
        a_medias => recibidos(&dir).iter().map(|x| x.2).sum::<u64>() / (1024 * 1024), avisos => avisos, progreso => Serde(&prog),
        max_gb => MAX_PARTE / (1024 * 1024 * 1024), puede_mas => ps.len() < MAX_PARTES,
        ..base(&st, &s).await?
    })
}

/// Miniaturas que se hacen a la vez (el resto espera)
static HACIENDO_MINIATURAS: LazyLock<tokio::sync::Semaphore> = LazyLock::new(|| tokio::sync::Semaphore::new(3));

/// Dirección de la miniatura de un medio de lo subido
/// (`v`: cambia con lo subido, para que el navegador no enseñe la miniatura de una subida anterior)
fn url_miniatura(blog: &Blog, red: Red, (parte, i): (usize, usize), v: u64) -> String {
    format!("/b/{}/importar/{}/miniatura/{parte}/{i}?v={v}-{}", blog.name, red.id(), imp::LADO_MINIATURA)
}

/// GET /b/{blog}/importar/{red}/miniatura/{parte}/{indice}: miniatura de una foto o vídeo de lo subido,
/// solo para quien lo subió (la carpeta es suya). Se hace una vez y se guarda junto a lo subido, así
/// que se borra con ello (al importar, al cancelar o a los 3 días de abandono).
pub async fn miniatura(
    State(st): State<AppState>,
    Auth(s): Auth,
    Path((name, red, parte, indice)): Path<(String, String, usize, usize)>,
) -> R {
    let red = red_de(&red)?;
    let (blog, _role) = access(&st, &s, &name).await?;
    let dir = carpeta(&st, &blog, s.user.id, red);
    let ps = partes(&dir);
    if parte >= ps.len() || ps.iter().any(|p| p.extension().is_some_and(|e| e == "xml")) {
        return Err(AppError::NotFound);
    }
    let cache = dir.join("miniaturas");
    let fichero = cache.join(format!("{parte}-{indice}-{}.jpg", imp::LADO_MINIATURA));
    let fallo = cache.join(format!("{parte}-{indice}-{}.fallo", imp::LADO_MINIATURA));
    let servir = |b: Vec<u8>| {
        ([(axum::http::header::CONTENT_TYPE, "image/jpeg"), (axum::http::header::CACHE_CONTROL, "private, max-age=86400")], b).into_response()
    };
    if let Ok(b) = tokio::fs::read(&fichero).await {
        return Ok(servir(b));
    }
    if fallo.exists() {
        return Err(AppError::NotFound);
    }
    let _turno = HACIENDO_MINIATURAS.acquire().await?;
    if let Ok(b) = tokio::fs::read(&fichero).await {
        return Ok(servir(b));
    }
    let (c2, f2, x2) = (cache.clone(), fichero.clone(), fallo.clone());
    let hecha = tokio::task::spawn_blocking(move || -> anyhow::Result<Vec<u8>> {
        std::fs::create_dir_all(&c2)?;
        let mut f = imp::abrir(&ps)?;
        match imp::miniatura(&mut f.zips, (parte, indice), &c2) {
            Ok(b) => {
                let tmp = f2.with_extension("tmp");
                std::fs::write(&tmp, &b)?;
                std::fs::rename(&tmp, &f2)?;
                Ok(b)
            }
            Err(e) => {
                let _ = std::fs::write(&x2, b"");
                Err(e)
            }
        }
    })
    .await?;
    match hecha {
        Ok(b) => Ok(servir(b)),
        Err(_) => Err(AppError::NotFound),
    }
}

/// POST /b/{blog}/importar/{red}/subir (multipart: csrf, archivo). Se escribe en disco a trozos.
pub async fn subir(State(st): State<AppState>, Auth(s): Auth, Path((name, red)): Path<(String, String)>, headers: HeaderMap, mut mp: Multipart) -> R {
    let red = red_de(&red)?;
    let (blog, _role) = access(&st, &s, &name).await?;
    if progreso(&clave_trabajo(&blog, s.user.id, red)).is_some_and(|p| p.activo) {
        return Err(bad("Hay una importación en marcha. Espera a que termine."));
    }
    let dir = carpeta(&st, &blog, s.user.id, red);
    let mut csrf: Option<String> = None;
    let mut subido = false;
    while let Some(mut field) = mp.next_field().await.map_err(|_| bad("La subida se ha cortado. Vuelve a intentarlo."))? {
        match field.name() {
            Some("csrf") => csrf = Some(field.text().await.map_err(|_| bad("Subida incompleta."))?),
            Some("archivo") if !subido => {
                // el CSRF va antes que el fichero: se comprueba antes de escribir nada
                check_csrf(&st, &s, &headers, csrf.as_deref().unwrap_or(""))?;
                limpiar_abandonadas(&st);
                // sin JS no se sabe el tamaño antes: al menos que quede la reserva (ver espacio.rs)
                super::espacio::hay_sitio(&st.cfg.data_dir, 0).map_err(bad)?;
                std::fs::create_dir_all(&dir)?;
                let ps = partes(&dir);
                if ps.len() >= MAX_PARTES {
                    return Err(bad("Ya has subido demasiadas partes."));
                }
                let ocupado = tamano(&ps);
                let mut b = [0u8; 8];
                getrandom::fill(&mut b).map_err(|e| anyhow::anyhow!("{e}"))?;
                let tmp = dir.join(format!("subiendo-{}.tmp", hex::encode(b)));
                let mut f = tokio::fs::File::create(&tmp).await?;
                let mut total: u64 = 0;
                let r: Result<(), AppError> = async {
                    while let Some(trozo) = field.chunk().await.map_err(|_| bad("La subida se ha cortado. Vuelve a intentarlo."))? {
                        total += trozo.len() as u64;
                        if total > MAX_PARTE || ocupado + total > MAX_LOTE {
                            return Err(bad(format!("Es demasiado grande (máximo {} GB por zip). Pide la descarga en partes más pequeñas.", MAX_PARTE >> 30)));
                        }
                        f.write_all(&trozo).await?;
                    }
                    f.flush().await?;
                    Ok(())
                }
                .await;
                drop(f);
                if let Err(e) = r {
                    let _ = std::fs::remove_file(&tmp);
                    return Err(e);
                }
                let t2 = tmp.clone();
                let ext = tokio::task::spawn_blocking(move || {
                    if imp::es_zip(&t2) {
                        Some("zip")
                    } else if red.admite_xml() && imp::es_wxr(&t2) {
                        Some("xml")
                    } else {
                        None
                    }
                })
                .await?;
                let Some(ext) = ext else {
                    let _ = std::fs::remove_file(&tmp);
                    return Err(bad(if red.admite_xml() { "Eso no es un fichero .xml de WordPress ni un zip (o llegó incompleto)." } else { "Eso no es un fichero zip (o llegó incompleto)." }));
                };
                let n = ps.iter().map(|p| numero(p)).max().unwrap_or(0) + 1;
                std::fs::rename(&tmp, dir.join(format!("parte-{n}.{ext}")))?;
                subido = true;
                crate::actividad::registrar(&st.db, "importacion_subida", Some(s.user.id), Some(blog.id), &format!("{}: {} MB", red.id(), total >> 20)).await;
            }
            _ => {}
        }
    }
    if !subido {
        check_csrf(&st, &s, &headers, csrf.as_deref().unwrap_or(""))?;
        return Err(bad("No has elegido ningún fichero."));
    }
    // si quedó un resultado de una importación anterior, ya no vale
    TRABAJOS.lock().unwrap().remove(&clave_trabajo(&blog, s.user.id, red));
    Ok(Redirect::to(&format!("/b/{}/importar/{}", blog.name, red.id())).into_response())
}

// ------------------------------------------------------------ subida reanudable

const RECIBIENDO: &str = "recibiendo";
/// Mayor trozo por petición (Apache deja 16 MB en el panel)
pub const MAX_TROZO: usize = 12 * 1024 * 1024;
const MAX_FICHEROS: usize = 100_000;
/// Lo que se deja libre en el disco, como poco
const RESERVA_DISCO: u64 = super::espacio::RESERVA_IMPORTAR;
/// Un trozo cada vez (son pocos MB y así dos pestañas no se pisan)
static ESCRIBIENDO: LazyLock<tokio::sync::Mutex<()>> = LazyLock::new(|| tokio::sync::Mutex::new(()));

/// Espacio libre en el disco de `p`
fn libre(p: &std::path::Path) -> u64 {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(p.as_os_str().as_bytes()) else { return 0 };
    let mut v: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut v) } != 0 {
        return 0;
    }
    v.f_bavail as u64 * v.f_frsize as u64
}

#[derive(Serialize, Deserialize, Clone)]
struct Recibido {
    nombre: String,
    tam: u64,
}

/// Ficheros a medio subir o ya subidos: (datos, lo que dicen ser, bytes que hay)
fn recibidos(dir: &std::path::Path) -> Vec<(PathBuf, Recibido, u64)> {
    let mut v = Vec::new();
    for e in std::fs::read_dir(dir.join(RECIBIENDO)).into_iter().flatten().flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("json") {
            continue;
        }
        let Some(r) = std::fs::read(&p).ok().and_then(|b| serde_json::from_slice::<Recibido>(&b).ok()) else { continue };
        let datos = p.with_extension("dat");
        let hay = datos.metadata().map(|m| m.len()).unwrap_or(0);
        v.push((datos, r, hay));
    }
    v
}

fn json(v: serde_json::Value) -> Response {
    axum::Json(v).into_response()
}

fn csrf_de_cabecera(headers: &HeaderMap) -> String {
    headers.get("x-csrf").and_then(|h| h.to_str().ok()).unwrap_or("").to_string()
}

/// GET /b/{blog}/importar/{red}/ficheros: qué tiene ya el servidor ({nombre: bytes})
pub async fn ficheros(State(st): State<AppState>, Auth(s): Auth, Path((name, red)): Path<(String, String)>) -> R {
    let red = red_de(&red)?;
    let (blog, _role) = access(&st, &s, &name).await?;
    let dir = carpeta(&st, &blog, s.user.id, red);
    let m: serde_json::Map<String, serde_json::Value> = recibidos(&dir).into_iter().map(|(_, r, hay)| (r.nombre, serde_json::json!({ "tam": r.tam, "hay": hay }))).collect();
    Ok(json(serde_json::json!({ "ficheros": m, "max_trozo": MAX_TROZO })))
}

#[derive(Deserialize)]
pub struct TrozoQuery {
    nombre: String,
    tam: u64,
    desde: u64,
}

/// POST /b/{blog}/importar/{red}/trozo?nombre=…&tam=…&desde=… (cabecera X-CSRF; cuerpo: los bytes).
/// Responde {"hay": bytes que tiene ya de ese fichero}; si `desde` no cuadra, 409 con lo que hay.
pub async fn trozo(
    State(st): State<AppState>,
    Auth(s): Auth,
    Path((name, red)): Path<(String, String)>,
    axum::extract::Query(q): axum::extract::Query<TrozoQuery>,
    headers: HeaderMap,
    cuerpo: axum::body::Bytes,
) -> R {
    check_csrf(&st, &s, &headers, &csrf_de_cabecera(&headers))?;
    let red = red_de(&red)?;
    let (blog, _role) = access(&st, &s, &name).await?;
    if progreso(&clave_trabajo(&blog, s.user.id, red)).is_some_and(|p| p.activo) {
        return Err(bad("Hay una importación en marcha. Espera a que termine."));
    }
    let nombre = q.nombre.trim_start_matches("./").to_string();
    if nombre.len() > 400 || !imp::nombre_seguro(&nombre) {
        return Err(bad("Nombre de fichero no válido."));
    }
    if q.tam > MAX_PARTE {
        return Err(bad(format!("{nombre} es demasiado grande (máximo {} GB por fichero).", MAX_PARTE >> 30)));
    }
    if cuerpo.len() > MAX_TROZO || q.desde + cuerpo.len() as u64 > q.tam {
        return Err(bad("Trozo no válido."));
    }
    let dir = carpeta(&st, &blog, s.user.id, red);
    let rec = dir.join(RECIBIENDO);
    let h = {
        use sha2::{Digest, Sha256};
        hex::encode(Sha256::digest(nombre.as_bytes()))[..32].to_string()
    };
    let (meta, datos) = (rec.join(format!("{h}.json")), rec.join(format!("{h}.dat")));
    let _g = ESCRIBIENDO.lock().await;
    let ya: Option<Recibido> = std::fs::read(&meta).ok().and_then(|b| serde_json::from_slice(&b).ok());
    let mut hay = datos.metadata().map(|m| m.len()).unwrap_or(0);
    // otro fichero con el mismo nombre (otro tamaño): se empieza de cero
    if ya.as_ref().is_some_and(|r| r.tam != q.tam) {
        let _ = std::fs::remove_file(&datos);
        hay = 0;
    }
    if ya.is_none() || hay == 0 && q.desde == 0 {
        // fichero nuevo: límites del lote y sitio en el disco
        if ya.is_none() {
            limpiar_abandonadas(&st);
            std::fs::create_dir_all(&rec)?;
            let todos = recibidos(&dir);
            if todos.len() >= MAX_FICHEROS {
                return Err(bad("Son demasiados ficheros."));
            }
            let ocupado: u64 = todos.iter().map(|(_, r, _)| r.tam).sum::<u64>() + tamano(&partes(&dir));
            if ocupado + q.tam > MAX_LOTE {
                return Err(bad(format!("Entre todo pasa de {} GB.", MAX_LOTE >> 30)));
            }
        }
        // sitio para él y para empaquetarlo luego
        if libre(&rec) < 2 * q.tam + RESERVA_DISCO {
            tracing::warn!("importar: no queda sitio en el disco para {} MB", q.tam >> 20);
            return Err(bad("Ahora mismo no queda sitio en el servidor para esto. Avisa a quien lo administra."));
        }
        std::fs::write(&meta, serde_json::to_vec(&Recibido { nombre: nombre.clone(), tam: q.tam })?)?;
    }
    if q.desde != hay {
        return Ok((axum::http::StatusCode::CONFLICT, axum::Json(serde_json::json!({ "hay": hay }))).into_response());
    }
    if !cuerpo.is_empty() || !datos.exists() {
        let mut f = tokio::fs::OpenOptions::new().create(true).append(true).open(&datos).await?;
        f.write_all(&cuerpo).await?;
        f.flush().await?;
        hay += cuerpo.len() as u64;
    }
    Ok(json(serde_json::json!({ "hay": hay })))
}

/// POST /b/{blog}/importar/{red}/listo (cabecera X-CSRF): lo recibido pasa a ser una parte
pub async fn listo(State(st): State<AppState>, Auth(s): Auth, Path((name, red)): Path<(String, String)>, headers: HeaderMap) -> R {
    check_csrf(&st, &s, &headers, &csrf_de_cabecera(&headers))?;
    let red = red_de(&red)?;
    let (blog, _role) = access(&st, &s, &name).await?;
    let k = clave_trabajo(&blog, s.user.id, red);
    if progreso(&k).is_some_and(|p| p.activo) {
        return Err(bad("Hay una importación en marcha. Espera a que termine."));
    }
    let dir = carpeta(&st, &blog, s.user.id, red);
    let _g = ESCRIBIENDO.lock().await;
    let todos = recibidos(&dir);
    if todos.is_empty() {
        // un reintento de «listo» cuando el primero ya lo dejó hecho
        if !partes(&dir).is_empty() {
            return Ok(json(serde_json::json!({ "ir": format!("/b/{}/importar/{}", blog.name, red.id()) })));
        }
        return Err(bad("No ha llegado nada."));
    }
    let faltan = todos.iter().filter(|(_, r, hay)| *hay != r.tam).count();
    if faltan > 0 {
        return Err(bad(format!("Faltan {faltan} ficheros por terminar de subir.")));
    }
    let ps = partes(&dir);
    if ps.len() >= MAX_PARTES {
        return Err(bad("Ya has subido demasiadas partes."));
    }
    let total: u64 = todos.iter().map(|(_, r, _)| r.tam).sum();
    let n = ps.iter().map(|p| numero(p)).max().unwrap_or(0) + 1;
    let d2 = dir.clone();
    let ext = tokio::task::spawn_blocking(move || -> anyhow::Result<Option<&'static str>> {
        // un zip o un .xml suelto: tal cual
        if let [(datos, r, _)] = todos.as_slice() {
            if !r.nombre.contains('/') {
                let ext = if imp::es_zip(datos) {
                    Some("zip")
                } else if red.admite_xml() && imp::es_wxr(datos) {
                    Some("xml")
                } else {
                    None
                };
                if let Some(ext) = ext {
                    std::fs::rename(datos, d2.join(format!("parte-{n}.{ext}")))?;
                    return Ok(Some(ext));
                }
            }
        }
        // una carpeta (o un fichero suelto que no es zip): se empaqueta
        if libre(&d2) < total + RESERVA_DISCO {
            anyhow::bail!("sin sitio en el disco");
        }
        let tmp = d2.join("empaquetando.tmp");
        let mut z = zip::ZipWriter::new(std::fs::File::create(&tmp)?);
        for (datos, r, _) in &todos {
            let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored).large_file(r.tam >= 0xffff_0000);
            z.start_file(r.nombre.as_str(), o)?;
            std::io::copy(&mut std::fs::File::open(datos)?, &mut z)?;
        }
        z.finish()?;
        std::fs::rename(&tmp, d2.join(format!("parte-{n}.zip")))?;
        Ok(Some("zip"))
    })
    .await?;
    if ext.is_err() {
        tracing::warn!("importar de {} ({}): al empaquetar: {:#}", red.nombre(), blog.name, ext.as_ref().err().unwrap());
        return Err(bad("No se ha podido preparar lo subido. Vuelve a intentarlo dentro de un rato."));
    }
    let _ = std::fs::remove_dir_all(dir.join(RECIBIENDO));
    TRABAJOS.lock().unwrap().remove(&k);
    crate::actividad::registrar(&st.db, "importacion_subida", Some(s.user.id), Some(blog.id), &format!("{}: {} MB", red.id(), total >> 20)).await;
    Ok(json(serde_json::json!({ "ir": format!("/b/{}/importar/{}", blog.name, red.id()) })))
}

/// POST /b/{blog}/importar/{red}/cancelar: borra lo subido
pub async fn cancelar(State(st): State<AppState>, Auth(s): Auth, Path((name, red)): Path<(String, String)>, headers: HeaderMap, Form(f): Form<CsrfOnly>) -> R {
    check_csrf(&st, &s, &headers, &f.csrf)?;
    let red = red_de(&red)?;
    let (blog, _role) = access(&st, &s, &name).await?;
    let k = clave_trabajo(&blog, s.user.id, red);
    if progreso(&k).is_some_and(|p| p.activo) {
        return Err(bad("Hay una importación en marcha. Espera a que termine."));
    }
    TRABAJOS.lock().unwrap().remove(&k);
    let _ = std::fs::remove_dir_all(carpeta(&st, &blog, s.user.id, red));
    Ok(Redirect::to(&format!("/b/{}/importar/{}", blog.name, red.id())).into_response())
}

#[derive(Deserialize)]
pub struct ImportarForm {
    csrf: String,
    #[serde(default)]
    estado: String,
    /// casillas marcadas
    #[serde(default)]
    p: Vec<String>,
    /// «1»: se importan las que pasan el filtro (abajo), más las marcadas a mano en `p` y menos las
    /// que se vieron (`visto`) y se dejaron sin marcar. Así vale aunque la lista vaya por páginas.
    #[serde(default)]
    por_filtro: Option<String>,
    #[serde(default)]
    visto: Vec<String>,
    #[serde(default)]
    filtro: Option<String>,
    #[serde(default)]
    foto: Option<String>,
    #[serde(default)]
    enlace: Option<String>,
    #[serde(default)]
    texto: Option<String>,
    #[serde(default)]
    excluir: String,
    #[serde(default)]
    solo: String,
    #[serde(default)]
    desde: String,
    #[serde(default)]
    hasta: String,
}

/// POST /b/{blog}/importar/{red}/importar (csrf, estado=borrador|publicar|original, p=clave…)
pub async fn importar(
    State(st): State<AppState>,
    Auth(s): Auth,
    Path((name, red)): Path<(String, String)>,
    headers: HeaderMap,
    axum_extra::extract::Form(f): axum_extra::extract::Form<ImportarForm>,
) -> R {
    check_csrf(&st, &s, &headers, &f.csrf)?;
    let red = red_de(&red)?;
    let (blog, _role) = access(&st, &s, &name).await?;
    let dir = carpeta(&st, &blog, s.user.id, red);
    if partes(&dir).is_empty() {
        return Err(bad("Primero sube el fichero."));
    }
    let vale = |c: &String| c.starts_with(red.prefijo()) && c.len() <= 64;
    let marcadas: HashSet<String> = f.p.into_iter().filter(vale).collect();
    let claves: HashSet<String> = if f.por_filtro.is_some() {
        let filtro = imp::filtro::Filtro {
            filtro: f.filtro,
            foto: f.foto,
            enlace: f.enlace,
            texto: f.texto,
            excluir: f.excluir,
            solo: f.solo,
            desde: f.desde,
            hasta: f.hasta,
            pagina: None,
        };
        let ps = partes(&dir);
        let exp = tokio::task::spawn_blocking(move || red.leer(&mut imp::abrir(&ps)?)).await??;
        let ya: HashSet<String> = sqlx::query_scalar("SELECT import_key FROM posts WHERE blog_id = ? AND import_key LIKE ?")
            .bind(blog.id)
            .bind(format!("{}%", red.prefijo()))
            .fetch_all(&st.db)
            .await?
            .into_iter()
            .collect();
        let c = filtro.criterio();
        let quitadas: HashSet<String> = f.visto.into_iter().filter(|v| vale(v) && !marcadas.contains(v)).collect();
        exp.publicaciones
            .iter()
            .filter(|p| c.fuera(p, ya.contains(&p.clave)).is_none() && !quitadas.contains(&p.clave))
            .map(|p| p.clave.clone())
            .chain(marcadas)
            .collect()
    } else {
        marcadas
    };
    if claves.is_empty() {
        return Err(bad("No has marcado ninguna publicación."));
    }
    let estado = match f.estado.as_str() {
        "publicar" => "publicar",
        "original" if red == Red::WordPress => "original",
        _ => "borrador",
    };
    let k = clave_trabajo(&blog, s.user.id, red);
    {
        let mut t = TRABAJOS.lock().unwrap();
        if t.get(&k).is_some_and(|p| p.activo) {
            return Err(bad("Hay una importación en marcha. Espera a que termine."));
        }
        t.insert(k.clone(), Progreso { activo: true, total: claves.len(), publicar: estado.into(), ..Default::default() });
    }
    let st2 = st.clone();
    let uid = s.user.id;
    tokio::spawn(async move {
        let r = trabajo(&st2, &blog, uid, red, &dir, claves, estado, &k).await;
        match &r {
            Ok(()) => {
                let _ = std::fs::remove_dir_all(&dir); // lo subido ya no hace falta
            }
            Err(e) => tracing::warn!("importar de {} ({}): {e:#}", red.nombre(), blog.name),
        }
        actualizar(&k, |p| {
            p.activo = false;
            p.error = r.err().map(|_| "La importación se ha detenido por un error. Puedes volver a lanzarla: las ya importadas no se repiten.".to_string());
        });
    });
    Ok(Redirect::to(&format!("/b/{name}/importar/{}", red.id())).into_response())
}

#[allow(clippy::too_many_arguments)]
async fn trabajo(st: &AppState, blog: &Blog, uid: i64, red: Red, dir: &std::path::Path, claves: HashSet<String>, estado: &str, k: &str) -> anyhow::Result<()> {
    let ps = partes(dir);
    let (zips, exp) = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
        let mut f = imp::abrir(&ps)?;
        let exp = red.leer(&mut f)?;
        Ok((f.zips, exp))
    })
    .await??;
    let zips = Arc::new(Mutex::new(zips));
    let mut elegidas: Vec<Publicacion> = exp.publicaciones.into_iter().filter(|p| claves.contains(&p.clave)).collect();
    elegidas.sort_by(|a, b| a.fecha.cmp(&b.fecha));
    actualizar(k, |p| p.total = elegidas.len());
    let mut publicadas = 0;
    let mut importadas = 0;
    for p in &elegidas {
        let ya: Option<i64> = sqlx::query_scalar("SELECT id FROM posts WHERE blog_id = ? AND import_key = ?").bind(blog.id).bind(&p.clave).fetch_optional(&st.db).await?;
        if ya.is_some() {
            actualizar(k, |x| {
                x.repetidas += 1;
                x.hechas += 1;
            });
            continue;
        }
        let titulo = imp::titulo(p);
        let slug = slug_libre(st, blog.id, p.slug.as_deref().unwrap_or(&titulo)).await?;
        let sitio = format!("imagenes/{}/{slug}", p.fecha.format("%Y/%m"));
        let mut guardados = Vec::new();
        let mut ids = Vec::new();
        // fotos y vídeos del zip
        for m in &p.medios {
            let g = match m.ubicacion {
                None => None,
                Some(loc) => match guardar_medio(st, blog, uid, &zips, m.tipo, &m.uri, loc, &sitio, dir).await {
                    Ok(g) => g,
                    Err(e) => {
                        tracing::warn!("importar de {} ({}): {}: {e:#}", red.nombre(), blog.name, m.uri);
                        None
                    }
                },
            };
            match g {
                Some((id, g)) => {
                    ids.push(id);
                    guardados.push(Some(g));
                    actualizar(k, |x| x.medios += 1);
                }
                None => {
                    guardados.push(None);
                    actualizar(k, |x| x.medios_fallidos += 1);
                }
            }
        }
        // fotos de fuera que van tras el texto (LinkedIn): si no se pueden bajar, no se ponen
        let mut fotos = Vec::new();
        for u in p.fotos.iter().take(MAX_DESCARGAS_POR_ENTRADA) {
            match bajar_imagen(st, blog, uid, u, &sitio).await {
                Ok((id, nueva)) => {
                    ids.push(id);
                    fotos.push(nueva);
                    actualizar(k, |x| x.medios += 1);
                }
                Err(e) => fallo_de_descarga(k, red, blog, u, &e),
            }
        }
        let mut fuente = imp::cuerpo_html(p, &guardados, &fotos);
        // fotos de fuera en el HTML (WordPress, artículos de LinkedIn): se bajan y se cambian sus
        // direcciones; si no se puede, en WordPress se queda la de antes y en LinkedIn se quita
        if p.html.is_some() {
            let mut urls = wordpress::imagenes(&fuente);
            for a in &p.adjuntos {
                if !urls.contains(a) {
                    urls.push(a.clone());
                }
            }
            let mut nuevas = HashMap::new();
            let mut fallidas = Vec::new();
            for u in urls.into_iter().take(MAX_DESCARGAS_POR_ENTRADA) {
                match bajar_imagen(st, blog, uid, &u, &sitio).await {
                    Ok((id, nueva)) => {
                        ids.push(id);
                        nuevas.insert(u, nueva);
                        actualizar(k, |x| x.medios += 1);
                    }
                    Err(e) => {
                        fallo_de_descarga(k, red, blog, &u, &e);
                        fallidas.push(u);
                    }
                }
            }
            fuente = wordpress::reescribir(&fuente, &nuevas);
            if red.quita_fotos_fallidas() {
                fuente = wordpress::quitar_imagenes(&fuente, &fallidas);
            }
        }
        let (html, mas) = render::post_html_partido("html", &fuente);
        let publicar = match estado {
            "publicar" => true,
            "original" => !p.borrador,
            _ => false,
        };
        let insertado = sqlx::query_scalar::<_, i64>(
            "INSERT INTO posts (blog_id, author_id, title, slug, format, body_source, body_html, body_more_html, status, comments_enabled, published_at, import_key)
             VALUES (?, ?, ?, ?, 'html', ?, ?, ?, ?, ?, ?, ?) RETURNING id",
        )
        .bind(blog.id).bind(uid).bind(&titulo).bind(&slug).bind(&fuente).bind(&html).bind(&mas)
        .bind(if publicar { "published" } else { "draft" })
        // los comentarios, como diga el blog
        .bind(blog.comments_default)
        // la fecha original (si es borrador, la conserva al publicarlo)
        .bind(p.fecha)
        .bind(&p.clave)
        .fetch_one(&st.db)
        .await;
        let id = match insertado {
            Ok(id) => id,
            // otra importación la metió a la vez (clave repetida)
            Err(sqlx::Error::Database(e)) if e.is_unique_violation() => {
                actualizar(k, |x| {
                    x.repetidas += 1;
                    x.hechas += 1;
                });
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        for m in ids {
            sqlx::query("UPDATE media SET post_id = ? WHERE id = ? AND blog_id = ?").bind(id).bind(m).bind(blog.id).execute(&st.db).await?;
        }
        if !p.categorias.is_empty() {
            crate::categorias::asignar(&st.db, blog.id, id, &crate::categorias::separar(&p.categorias.join(","))).await?;
        }
        // comentarios aprobados: nombre, web y texto (nunca email ni IP)
        for c in &p.comentarios {
            sqlx::query("INSERT INTO comments (post_id, author_name, author_url, body, status, created_at) VALUES (?, ?, ?, ?, 'approved', ?)")
                .bind(id)
                .bind(&c.autor)
                .bind(&c.url)
                .bind(c.texto.chars().take(20_000).collect::<String>())
                .bind(c.fecha)
                .execute(&st.db)
                .await?;
        }
        if let (Some(vieja), Some(post)) = (&p.url_antigua, crate::db::post_by_id(&st.db, id).await?) {
            let nueva = format!("{}{}", st.cfg.blog_url(&blog.name), generator::post_path(&post));
            actualizar(k, |x| {
                if x.mudanzas.len() < 5000 {
                    x.mudanzas.push((vieja.clone(), nueva));
                }
            });
        }
        importadas += 1;
        if publicar {
            publicadas += 1;
        }
        let nc = p.comentarios.len();
        actualizar(k, |x| {
            x.importadas += 1;
            x.hechas += 1;
            x.comentarios += nc;
        });
    }
    if publicadas > 0 {
        generator::build_blog(&st.cfg, &st.db, blog.id).await?;
    }
    crate::actividad::registrar(&st.db, &format!("importacion_{}", red.id()), Some(uid), Some(blog.id), &format!("{importadas} entradas ({publicadas} publicadas)")).await;
    Ok(())
}

/// Una foto de fuera que no se ha podido bajar: se cuenta y se avisa
fn fallo_de_descarga(k: &str, red: Red, blog: &Blog, u: &str, e: &anyhow::Error) {
    tracing::info!("importar de {} ({}): {u}: {e:#}", red.nombre(), blog.name);
    actualizar(k, |x| {
        x.medios_fallidos += 1;
        if x.avisos.len() < 50 {
            x.avisos.push(format!("{u} ({e})"));
        }
    });
}

/// Slug libre en el blog
async fn slug_libre(st: &AppState, blog_id: i64, base: &str) -> anyhow::Result<String> {
    let mut base: String = render::slugify(base).chars().take(80).collect();
    base = base.trim_end_matches('-').to_string();
    if base.is_empty() || base == "post" {
        base = "entrada".into();
    }
    let mut slug = base.clone();
    for i in 2.. {
        let clash: Option<i64> = sqlx::query_scalar("SELECT id FROM posts WHERE blog_id = ? AND slug = ?").bind(blog_id).bind(&slug).fetch_optional(&st.db).await?;
        if clash.is_none() {
            break;
        }
        slug = format!("{base}-{i}");
    }
    Ok(slug)
}

/// Baja una imagen de fuera y la guarda en el blog: (id en media, URL nueva)
async fn bajar_imagen(st: &AppState, blog: &Blog, uid: i64, url: &str, sitio: &str) -> anyhow::Result<(i64, String)> {
    let u = url.to_string();
    // en desarrollo se deja bajar de 127.0.0.1 (para las pruebas); en producción, nunca
    let local = st.cfg.dev;
    let datos = tokio::task::spawn_blocking(move || imp::descargas::bajar(&u, imp::MAX_IMAGEN, local)).await??;
    match super::images::guardar_en(st, blog, uid, datos, Some(&wordpress::nombre_de_url(url)), sitio).await? {
        Ok(g) => Ok((g.id, g.url)),
        Err(e) => anyhow::bail!("{e}"),
    }
}

/// Guarda una foto o un vídeo del zip en el blog. None: no vale (formato, tamaño…).
#[allow(clippy::too_many_arguments)]
async fn guardar_medio(
    st: &AppState,
    blog: &Blog,
    uid: i64,
    zips: &Arc<Mutex<imp::Zips>>,
    tipo: Tipo,
    uri: &str,
    loc: (usize, usize),
    sitio: &str,
    dir: &std::path::Path,
) -> anyhow::Result<Option<(i64, MedioGuardado)>> {
    let nombre = imp::base(uri).to_string();
    let z = zips.clone();
    match tipo {
        Tipo::Foto => {
            let data = tokio::task::spawn_blocking(move || imp::leer_foto(&mut z.lock().unwrap(), loc)).await??;
            Ok(match super::images::guardar_en(st, blog, uid, data, Some(&nombre), sitio).await? {
                Ok(g) => Some((g.id, MedioGuardado { url: g.url, ancho: g.ancho, alto: g.alto })),
                Err(_) => None,
            })
        }
        Tipo::Video => {
            let mut b = [0u8; 8];
            getrandom::fill(&mut b).map_err(|e| anyhow::anyhow!("{e}"))?;
            let tmp = dir.join(format!("video-{}.tmp", hex::encode(b)));
            let t2 = tmp.clone();
            let (bytes, ext) = match tokio::task::spawn_blocking(move || imp::copiar_video(&mut z.lock().unwrap(), loc, &t2)).await? {
                Ok(x) => x,
                Err(e) => {
                    let _ = std::fs::remove_file(&tmp);
                    return Err(e);
                }
            };
            let rel = super::images::ruta_libre(st, blog, sitio, &media::nombre_base(Some(&nombre)), ext).await?;
            let file = st.cfg.uploads_dir.join(&blog.name).join(media::safe_rel(&rel)?);
            std::fs::create_dir_all(file.parent().unwrap())?;
            if std::fs::rename(&tmp, &file).is_err() {
                std::fs::copy(&tmp, &file)?;
                let _ = std::fs::remove_file(&tmp);
            }
            super::images::enlazar_en_el_sitio(st, blog, &rel, &file)?;
            // su póster (para la tarjeta, la entrada y la galería); sin ffmpeg o si falla, sin él
            let rp = crate::poster::ruta(&format!("/{rel}"));
            let pfile = st.cfg.uploads_dir.join(&blog.name).join(rp.trim_start_matches('/'));
            let (f2, p2) = (file.clone(), pfile.clone());
            if let Ok(Ok(_)) = tokio::task::spawn_blocking(move || crate::poster::generar(&f2, &p2)).await {
                let _ = super::images::enlazar_en_el_sitio(st, blog, rp.trim_start_matches('/'), &pfile);
            }
            let id: i64 = sqlx::query_scalar("INSERT INTO media (blog_id, user_id, path, width, height, bytes) VALUES (?, ?, ?, 0, 0, ?) RETURNING id")
                .bind(blog.id)
                .bind(uid)
                .bind(&rel)
                .bind(bytes as i64)
                .fetch_one(&st.db)
                .await?;
            Ok(Some((id, MedioGuardado { url: format!("{}/{rel}", st.cfg.blog_url(&blog.name)), ancho: 0, alto: 0 })))
        }
    }
}
