//! Importar publicaciones de Facebook a un blog: subir el zip (o sus partes) → vista previa con
//! casillas → importar las elegidas, como borradores o publicadas. El trabajo va en segundo plano
//! y la página enseña cómo va. Lectura del zip y paso a HTML: src/import_fb.rs.

use super::panel::{access, base, CsrfOnly};
use super::{check_csrf, page, AppError, AppState, Auth};
use crate::db::Blog;
use crate::import_fb::{self, MedioGuardado, Publicacion, Tipo};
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

fn bad(m: impl Into<String>) -> AppError {
    AppError::BadRequest(m.into())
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
    publicar: bool,
    error: Option<String>,
}

static TRABAJOS: LazyLock<Mutex<HashMap<String, Progreso>>> = LazyLock::new(Default::default);

fn clave_trabajo(blog: &Blog, uid: i64) -> String {
    format!("{}-{uid}", blog.id)
}

fn progreso(k: &str) -> Option<Progreso> {
    TRABAJOS.lock().unwrap().get(k).cloned()
}

fn actualizar(k: &str, f: impl FnOnce(&mut Progreso)) {
    if let Some(p) = TRABAJOS.lock().unwrap().get_mut(k) {
        f(p);
    }
}

/// Carpeta con los zips subidos por este usuario a este blog
fn carpeta(st: &AppState, blog: &Blog, uid: i64) -> PathBuf {
    st.cfg.data_dir.join("importaciones").join(clave_trabajo(blog, uid))
}

/// Las partes subidas, en orden (parte-1.zip, parte-2.zip…)
fn partes(dir: &std::path::Path) -> Vec<PathBuf> {
    let mut v: Vec<(u32, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            let num = n.strip_prefix("parte-")?.strip_suffix(".zip")?.parse().ok()?;
            Some((num, e.path()))
        })
        .collect();
    v.sort();
    v.into_iter().map(|x| x.1).collect()
}

fn tamano(ps: &[PathBuf]) -> u64 {
    ps.iter().filter_map(|p| p.metadata().ok()).map(|m| m.len()).sum()
}

/// Borra las importaciones abandonadas (más de 3 días sin tocar).
fn limpiar_abandonadas(st: &AppState) {
    let raiz = st.cfg.data_dir.join("importaciones");
    for e in std::fs::read_dir(&raiz).into_iter().flatten().flatten() {
        let viejo = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|d| d > Duration::from_secs(3 * 86400));
        let activo = TRABAJOS.lock().unwrap().get(&e.file_name().to_string_lossy().to_string()).is_some_and(|p| p.activo);
        if viejo && !activo {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

#[derive(Serialize)]
struct Fila {
    clave: String,
    fecha: String,
    titulo: String,
    extracto: String,
    fotos: usize,
    videos: usize,
    faltan: usize,
    enlaces: usize,
    descartar: Option<&'static str>,
    ya: bool,
}

/// GET /b/{blog}/importar
pub async fn pagina(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>) -> R {
    let (blog, role) = access(&st, &s, &name).await?;
    let k = clave_trabajo(&blog, s.user.id);
    let dir = carpeta(&st, &blog, s.user.id);
    let ps = partes(&dir);
    let prog = progreso(&k);
    let mut filas = Vec::new();
    let mut aviso: Option<&str> = None;
    if !ps.is_empty() && !prog.as_ref().is_some_and(|p| p.activo) {
        let ps2 = ps.clone();
        let leido = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
            let mut zips = import_fb::abrir(&ps2)?;
            Ok(import_fb::leer(&mut zips)?.0)
        })
        .await?;
        match leido {
            Err(e) => {
                tracing::warn!("importar de Facebook ({name}): {e:#}");
                aviso = Some("No se puede leer el zip. ¿Está completo? Bórralo y vuelve a subirlo.");
            }
            Ok(exp) if exp.publicaciones.is_empty() => {
                aviso = Some(if exp.es_html {
                    "Este zip está en formato HTML. Pide otra vez la descarga a Facebook eligiendo el formato JSON."
                } else {
                    "No encuentro publicaciones en este zip. ¿Elegiste «Publicaciones» al pedir la descarga? Si Facebook la partió en varios zips, sube también los demás."
                });
            }
            Ok(exp) => {
                let ya: HashSet<String> = sqlx::query_scalar("SELECT import_key FROM posts WHERE blog_id = ? AND import_key LIKE 'fb-%'")
                    .bind(blog.id)
                    .fetch_all(&st.db)
                    .await?
                    .into_iter()
                    .collect();
                for p in &exp.publicaciones {
                    let fotos = p.medios.iter().filter(|m| m.tipo == Tipo::Foto).count();
                    filas.push(Fila {
                        clave: p.clave.clone(),
                        fecha: generator::fecha_larga(&p.fecha),
                        titulo: import_fb::titulo(p),
                        extracto: import_fb::extracto(p),
                        fotos,
                        videos: p.medios.len() - fotos,
                        faltan: p.medios.iter().filter(|m| m.ubicacion.is_none()).count(),
                        enlaces: p.enlaces.len(),
                        descartar: p.descartar,
                        ya: ya.contains(&p.clave),
                    });
                }
            }
        }
    }
    let propuestas = filas.iter().filter(|f| f.descartar.is_none() && !f.ya).count();
    let faltan = filas.iter().map(|f| f.faltan).sum::<usize>();
    page("importar.html", context! {
        blog => Serde(&blog), role => role, filas => Serde(&filas), propuestas => propuestas, faltan => faltan,
        partes => ps.len(), mb => tamano(&ps) / (1024 * 1024), aviso => aviso, progreso => Serde(&prog),
        max_gb => MAX_PARTE / (1024 * 1024 * 1024), puede_mas => ps.len() < MAX_PARTES,
        ..base(&st, &s).await?
    })
}

/// POST /b/{blog}/importar/subir (multipart: csrf, archivo). El zip se escribe en disco a trozos.
pub async fn subir(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>, headers: HeaderMap, mut mp: Multipart) -> R {
    let (blog, _role) = access(&st, &s, &name).await?;
    if progreso(&clave_trabajo(&blog, s.user.id)).is_some_and(|p| p.activo) {
        return Err(bad("Hay una importación en marcha. Espera a que termine."));
    }
    let dir = carpeta(&st, &blog, s.user.id);
    let mut csrf: Option<String> = None;
    let mut subido = false;
    while let Some(mut field) = mp.next_field().await.map_err(|_| bad("La subida se ha cortado. Vuelve a intentarlo."))? {
        match field.name() {
            Some("csrf") => csrf = Some(field.text().await.map_err(|_| bad("Subida incompleta."))?),
            Some("archivo") if !subido => {
                // el CSRF va antes que el fichero: se comprueba antes de escribir nada
                check_csrf(&st, &s, &headers, csrf.as_deref().unwrap_or(""))?;
                limpiar_abandonadas(&st);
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
                            return Err(bad(format!("El zip es demasiado grande (máximo {} GB por parte). Pide la descarga a Facebook en partes más pequeñas.", MAX_PARTE >> 30)));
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
                if !tokio::task::spawn_blocking(move || import_fb::es_zip(&t2)).await? {
                    let _ = std::fs::remove_file(&tmp);
                    return Err(bad("Eso no es un fichero zip (o llegó incompleto)."));
                }
                let n = ps.iter().filter_map(|p| p.file_name()?.to_str()?.strip_prefix("parte-")?.strip_suffix(".zip")?.parse::<u32>().ok()).max().unwrap_or(0) + 1;
                std::fs::rename(&tmp, dir.join(format!("parte-{n}.zip")))?;
                subido = true;
                crate::actividad::registrar(&st.db, "importacion_subida", Some(s.user.id), Some(blog.id), &format!("facebook: {} MB", total >> 20)).await;
            }
            _ => {}
        }
    }
    if !subido {
        check_csrf(&st, &s, &headers, csrf.as_deref().unwrap_or(""))?;
        return Err(bad("No has elegido ningún zip."));
    }
    // si quedó un resultado de una importación anterior, ya no vale
    TRABAJOS.lock().unwrap().remove(&clave_trabajo(&blog, s.user.id));
    Ok(Redirect::to(&format!("/b/{}/importar", blog.name)).into_response())
}

/// POST /b/{blog}/importar/cancelar: borra los zips subidos
pub async fn cancelar(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>, headers: HeaderMap, Form(f): Form<CsrfOnly>) -> R {
    check_csrf(&st, &s, &headers, &f.csrf)?;
    let (blog, _role) = access(&st, &s, &name).await?;
    let k = clave_trabajo(&blog, s.user.id);
    if progreso(&k).is_some_and(|p| p.activo) {
        return Err(bad("Hay una importación en marcha. Espera a que termine."));
    }
    TRABAJOS.lock().unwrap().remove(&k);
    let _ = std::fs::remove_dir_all(carpeta(&st, &blog, s.user.id));
    Ok(Redirect::to(&format!("/b/{}/importar", blog.name)).into_response())
}

#[derive(Deserialize)]
pub struct ImportarForm {
    csrf: String,
    #[serde(default)]
    estado: String,
    #[serde(default)]
    p: Vec<String>,
}

/// POST /b/{blog}/importar/facebook (csrf, estado=borrador|publicar, p=clave…)
pub async fn importar(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>, headers: HeaderMap, axum_extra::extract::Form(f): axum_extra::extract::Form<ImportarForm>) -> R {
    check_csrf(&st, &s, &headers, &f.csrf)?;
    let (blog, _role) = access(&st, &s, &name).await?;
    let dir = carpeta(&st, &blog, s.user.id);
    if partes(&dir).is_empty() {
        return Err(bad("Primero sube el zip de Facebook."));
    }
    let claves: HashSet<String> = f.p.into_iter().filter(|c| c.starts_with("fb-") && c.len() <= 64).collect();
    if claves.is_empty() {
        return Err(bad("No has marcado ninguna publicación."));
    }
    let k = clave_trabajo(&blog, s.user.id);
    let publicar = f.estado == "publicar";
    {
        let mut t = TRABAJOS.lock().unwrap();
        if t.get(&k).is_some_and(|p| p.activo) {
            return Err(bad("Hay una importación en marcha. Espera a que termine."));
        }
        t.insert(k.clone(), Progreso { activo: true, total: claves.len(), publicar, ..Default::default() });
    }
    let st2 = st.clone();
    let uid = s.user.id;
    tokio::spawn(async move {
        let r = trabajo(&st2, &blog, uid, &dir, claves, publicar, &k).await;
        match &r {
            Ok(()) => {
                let _ = std::fs::remove_dir_all(&dir); // los zips ya no hacen falta
            }
            Err(e) => tracing::warn!("importar de Facebook ({}): {e:#}", blog.name),
        }
        actualizar(&k, |p| {
            p.activo = false;
            p.error = r.err().map(|_| "La importación se ha detenido por un error. Puedes volver a lanzarla: las ya importadas no se repiten.".to_string());
        });
    });
    Ok(Redirect::to(&format!("/b/{name}/importar")).into_response())
}

#[allow(clippy::too_many_arguments)]
async fn trabajo(st: &AppState, blog: &Blog, uid: i64, dir: &std::path::Path, claves: HashSet<String>, publicar: bool, k: &str) -> anyhow::Result<()> {
    let ps = partes(dir);
    let (zips, exp) = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
        let mut zips = import_fb::abrir(&ps)?;
        let (exp, _) = import_fb::leer(&mut zips)?;
        Ok((zips, exp))
    })
    .await??;
    let zips = Arc::new(Mutex::new(zips));
    let mut elegidas: Vec<Publicacion> = exp.publicaciones.into_iter().filter(|p| claves.contains(&p.clave)).collect();
    elegidas.sort_by(|a, b| a.fecha.cmp(&b.fecha));
    actualizar(k, |p| p.total = elegidas.len());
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
        let titulo = import_fb::titulo(p);
        let slug = slug_libre(st, blog.id, &titulo).await?;
        let sitio = format!("imagenes/{}/{slug}", p.fecha.format("%Y/%m"));
        let mut guardados = Vec::new();
        let mut ids = Vec::new();
        for m in &p.medios {
            let g = match m.ubicacion {
                None => None,
                Some(loc) => match guardar_medio(st, blog, uid, &zips, m.tipo, &m.uri, loc, &sitio, dir).await {
                    Ok(g) => g,
                    Err(e) => {
                        tracing::warn!("importar de Facebook ({}): {}: {e:#}", blog.name, m.uri);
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
        let fuente = import_fb::cuerpo_html(p, &guardados);
        let (html, mas) = render::post_html_partido("html", &fuente);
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
        match insertado {
            Ok(id) => {
                for m in ids {
                    sqlx::query("UPDATE media SET post_id = ? WHERE id = ? AND blog_id = ?").bind(id).bind(m).bind(blog.id).execute(&st.db).await?;
                }
                importadas += 1;
                actualizar(k, |x| {
                    x.importadas += 1;
                    x.hechas += 1;
                });
            }
            // otra importación la metió a la vez (clave repetida)
            Err(sqlx::Error::Database(e)) if e.is_unique_violation() => actualizar(k, |x| {
                x.repetidas += 1;
                x.hechas += 1;
            }),
            Err(e) => return Err(e.into()),
        }
    }
    if publicar && importadas > 0 {
        generator::build_blog(&st.cfg, &st.db, blog.id).await?;
    }
    crate::actividad::registrar(&st.db, "importacion_facebook", Some(uid), Some(blog.id), &format!("{importadas} entradas{}", if publicar { " publicadas" } else { " en borrador" })).await;
    Ok(())
}

/// Slug libre en el blog a partir del título
async fn slug_libre(st: &AppState, blog_id: i64, titulo: &str) -> anyhow::Result<String> {
    let mut base: String = render::slugify(titulo).chars().take(80).collect();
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

/// Guarda una foto o un vídeo del zip en el blog. None: no vale (formato, tamaño…).
#[allow(clippy::too_many_arguments)]
async fn guardar_medio(
    st: &AppState,
    blog: &Blog,
    uid: i64,
    zips: &Arc<Mutex<import_fb::Zips>>,
    tipo: Tipo,
    uri: &str,
    loc: (usize, usize),
    sitio: &str,
    dir: &std::path::Path,
) -> anyhow::Result<Option<(i64, MedioGuardado)>> {
    let nombre = uri.rsplit('/').next().unwrap_or(uri).to_string();
    let z = zips.clone();
    match tipo {
        Tipo::Foto => {
            let data = tokio::task::spawn_blocking(move || import_fb::leer_foto(&mut z.lock().unwrap(), loc)).await??;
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
            let (bytes, ext) = match tokio::task::spawn_blocking(move || import_fb::copiar_video(&mut z.lock().unwrap(), loc, &t2)).await? {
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
