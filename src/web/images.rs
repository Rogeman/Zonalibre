//! Subida, listado y borrado de imágenes de un blog.

use super::panel::{access, base, CsrfOnly};
use super::{check_csrf, page, AppError, AppState, Auth};
use crate::media;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Json, Redirect, Response};
use axum::Form;
use minijinja::{context, value::Serde};
use serde::{Deserialize, Serialize};
use std::time::Duration;

type R = Result<Response, AppError>;

fn bad(m: impl Into<String>) -> AppError {
    AppError::BadRequest(m.into())
}

/// POST /b/{blog}/imagenes (multipart: csrf, archivo). Devuelve JSON con la URL.
pub async fn upload(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>, headers: HeaderMap, mut mp: Multipart) -> R {
    let (blog, _role) = access(&st, &s, &name).await?;
    let mut csrf = String::new();
    let mut data: Option<Vec<u8>> = None;
    let mut nombre: Option<String> = None;
    while let Some(field) = mp.next_field().await.map_err(|_| bad("Subida incompleta."))? {
        match field.name() {
            Some("csrf") => csrf = field.text().await.map_err(|_| bad("Subida incompleta."))?,
            Some("archivo") => {
                nombre = field.file_name().map(String::from);
                data = Some(field.bytes().await.map_err(|_| bad("La imagen pasa de 15 MB."))?.to_vec());
            }
            _ => {}
        }
    }
    check_csrf(&st, &s, &headers, &csrf)?;
    if !st.limiter.allow(&format!("subida-{}", s.user.id), std::net::Ipv4Addr::UNSPECIFIED.into(), 100, Duration::from_secs(3600)) {
        return Err(AppError::TooMany);
    }
    let data = data.ok_or_else(|| bad("No has elegido ninguna imagen."))?;
    let g = guardar(&st, &blog, s.user.id, data, nombre.as_deref(), "").await?.map_err(bad)?;
    Ok(Json(serde_json::json!({ "url": g.url, "width": g.ancho, "height": g.alto })).into_response())
}

/// Imagen ya guardada en un blog.
pub struct Guardada {
    pub id: i64,
    pub url: String,
    pub ancho: u32,
    pub alto: u32,
}

/// Procesa y guarda una imagen en el blog (panel, MCP y enlaces de subida).
/// Error de fuera: fallo interno. Error de dentro: la imagen no vale (mensaje para el usuario).
/// `nombre` es el nombre original del fichero: de él sale el de la imagen (imagenes/AAAA/MM/<nombre>.<ext>).
/// Si ese mismo fichero ya se subió a este blog (misma huella) y sigue ahí, se devuelve el que hay:
/// así los reintentos (del editor, de un agente...) no llenan la biblioteca de copias «-2», «-3».
pub async fn guardar(st: &AppState, blog: &crate::db::Blog, user_id: i64, data: Vec<u8>, nombre: Option<&str>, via: &str) -> anyhow::Result<Result<Guardada, String>> {
    let h = huella(&data);
    if let Some((id, rel, ancho, alto)) = repetida(st, blog, &h).await? {
        if st.cfg.uploads_dir.join(&blog.name).join(media::safe_rel(&rel)?).is_file() {
            return Ok(Ok(Guardada { id, url: format!("{}/{rel}", st.cfg.blog_url(&blog.name)), ancho: ancho.max(0) as u32, alto: alto.max(0) as u32 }));
        }
    }
    let g = guardar_en(st, blog, user_id, data, nombre, &media::carpeta_del_mes()).await?;
    if let Ok(g) = &g {
        sqlx::query("UPDATE media SET sha256 = ? WHERE id = ?").bind(&h).bind(g.id).execute(&st.db).await?;
        let rel = g.url.rsplit_once(&format!("{}/", st.cfg.blog_url(&blog.name))).map(|x| x.1).unwrap_or(&g.url);
        crate::actividad::registrar(&st.db, "imagen_subida", Some(user_id), Some(blog.id), &format!("{rel}{via}")).await;
    }
    Ok(g)
}

/// Huella (SHA-256 en hexadecimal) de lo que se ha subido, antes de procesarlo.
pub(crate) fn huella(data: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(data))
}

/// La imagen o vídeo de este blog subido antes con esa huella, si lo hay: (id, ruta, ancho, alto).
pub(crate) async fn repetida(st: &AppState, blog: &crate::db::Blog, huella: &str) -> anyhow::Result<Option<(i64, String, i32, i32)>> {
    Ok(sqlx::query_as("SELECT id, path, width, height FROM media WHERE blog_id = ? AND sha256 = ? ORDER BY id DESC LIMIT 1")
        .bind(blog.id)
        .bind(huella)
        .fetch_optional(&st.db)
        .await?)
}

/// Como `guardar`, pero en la carpeta que se pida (imagenes/AAAA/MM/<slug> al importar) y sin
/// apuntarlo en la actividad.
pub async fn guardar_en(st: &AppState, blog: &crate::db::Blog, user_id: i64, data: Vec<u8>, nombre: Option<&str>, carpeta: &str) -> anyhow::Result<Result<Guardada, String>> {
    // decodificar y recodificar fuera del hilo del servidor
    let processed = match tokio::task::spawn_blocking(move || media::process(&data)).await? {
        Ok(p) => p,
        Err(e) => return Ok(Err(e.to_string())),
    };
    let rel = ruta_libre(st, blog, carpeta, &media::nombre_base(nombre), processed.ext).await?;
    let file = st.cfg.uploads_dir.join(&blog.name).join(media::safe_rel(&rel)?);
    std::fs::create_dir_all(file.parent().unwrap())?;
    std::fs::write(&file, &processed.bytes)?;
    enlazar_en_el_sitio(st, blog, &rel, &file)?;
    let id: i64 = sqlx::query_scalar("INSERT INTO media (blog_id, user_id, path, width, height, bytes) VALUES (?, ?, ?, ?, ?, ?) RETURNING id")
        .bind(blog.id)
        .bind(user_id)
        .bind(&rel)
        .bind(processed.width as i32)
        .bind(processed.height as i32)
        .bind(processed.bytes.len() as i64)
        .fetch_one(&st.db)
        .await?;
    Ok(Ok(Guardada { id, url: format!("{}/{rel}", st.cfg.blog_url(&blog.name)), ancho: processed.width, alto: processed.height }))
}

/// Enlaza un fichero recién guardado en el blog publicado, para poder verlo antes de regenerar.
pub(crate) fn enlazar_en_el_sitio(st: &AppState, blog: &crate::db::Blog, rel: &str, file: &std::path::Path) -> anyhow::Result<()> {
    let live = st.cfg.sites_dir.join(&blog.name).join(media::safe_rel(rel)?);
    if st.cfg.sites_dir.join(&blog.name).exists() {
        std::fs::create_dir_all(live.parent().unwrap())?;
        if std::fs::hard_link(file, &live).is_err() {
            std::fs::copy(file, &live)?;
        }
    }
    // por si Cloudflare guardó un 404 de esa dirección (ver cdn.rs)
    crate::cdn::url_cambiada(&format!("{}/{rel}", st.cfg.blog_url(&blog.name)));
    Ok(())
}

#[derive(Serialize, sqlx::FromRow)]
struct MediaRow {
    id: i64,
    user_id: Option<i64>,
    path: String,
    width: i32,
    height: i32,
    bytes: i64,
    uploader: Option<String>,
}

#[derive(Deserialize, Default)]
pub struct Flash {
    #[serde(default)]
    ok: String,
    /// id de la última imagen ya vista (scroll infinito, ver lista.js)
    #[serde(default)]
    despues: Option<i64>,
}

/// Imágenes por tanda en la página de imágenes (antes, solo las 500 más nuevas).
const IMAGENES_TANDA: i64 = 100;

/// ¿Es un vídeo, por la extensión del fichero?
fn es_video(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    [".mp4", ".m4v", ".webm", ".mov", ".ogv"].iter().any(|e| p.ends_with(e))
}

/// Una tanda de imágenes del blog, de la más nueva a la más vieja, después del id `despues`
/// (keyset por id), y el cursor de la siguiente si quedan más.
async fn tanda_imagenes(st: &AppState, s: &crate::auth::Session, blog: &crate::db::Blog, role: &str, despues: Option<i64>) -> Result<(Vec<minijinja::Value>, Option<i64>), AppError> {
    let mut rows = sqlx::query_as::<_, MediaRow>(
        "SELECT m.id, m.user_id, m.path, m.width, m.height, m.bytes, u.display_name AS uploader
         FROM media m LEFT JOIN users u ON u.id = m.user_id WHERE m.blog_id = ? AND m.id < ? ORDER BY m.id DESC LIMIT ?",
    )
    .bind(blog.id)
    .bind(despues.unwrap_or(i64::MAX))
    .bind(IMAGENES_TANDA + 1)
    .fetch_all(&st.db)
    .await?;
    let siguiente = if rows.len() as i64 > IMAGENES_TANDA {
        rows.truncate(IMAGENES_TANDA as usize);
        rows.last().map(|m| m.id)
    } else {
        None
    };
    let blog_url = st.cfg.blog_url(&blog.name);
    let items = rows
        .iter()
        .map(|m| {
            context! {
                url => format!("{blog_url}/{}", m.path),
                // los vídeos (importados o subidos con las entradas) se enseñan con su póster (si ya
                // está publicado) o como vídeo, no como imagen rota
                video => es_video(&m.path),
                poster => es_video(&m.path).then(|| crate::poster::ruta(&format!("/{}", m.path))).filter(|r| st.cfg.sites_dir.join(&blog.name).join(r.trim_start_matches('/')).is_file()).map(|r| format!("{blog_url}{r}")),
                can_delete => role == "owner" || m.user_id == Some(s.user.id),
                kb => m.bytes / 1024,
                ..minijinja::Value::from(Serde(m))
            }
        })
        .collect();
    Ok((items, siguiente))
}

pub async fn list(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>, Query(f): Query<Flash>) -> R {
    let (blog, role) = access(&st, &s, &name).await?;
    // ?despues=: la página siguiente entera, para «Ver más» sin JS
    let (items, siguiente) = tanda_imagenes(&st, &s, &blog, &role, f.despues).await?;
    page("images.html", context! { blog => Serde(&blog), role => role, images => items, ok => f.ok, siguiente => siguiente, continuacion => f.despues.is_some(), ..base(&st, &s).await? })
}

/// GET /b/{blog}/imagenes/mas?despues=<id>: las imágenes siguientes, como fragmento HTML
/// (`<div data-siguiente>`), para el scroll infinito de lista.js.
pub async fn mas(State(st): State<AppState>, Auth(s): Auth, Path(name): Path<String>, Query(f): Query<Flash>) -> R {
    let (blog, role) = access(&st, &s, &name).await?;
    let despues = f.despues.ok_or_else(|| AppError::BadRequest("Falta el cursor".into()))?;
    let (items, siguiente) = tanda_imagenes(&st, &s, &blog, &role, Some(despues)).await?;
    page("imagenes_items.html", context! { blog => Serde(&blog), images => items, siguiente => siguiente, fragmento => true, ..base(&st, &s).await? })
}

pub async fn delete(State(st): State<AppState>, Auth(s): Auth, Path((name, id)): Path<(String, i64)>, headers: HeaderMap, Form(f): Form<CsrfOnly>) -> R {
    check_csrf(&st, &s, &headers, &f.csrf)?;
    let (blog, role) = access(&st, &s, &name).await?;
    let row: Option<(String, Option<i64>, Option<String>)> = sqlx::query_as("SELECT path, user_id, prev_path FROM media WHERE id = ? AND blog_id = ?")
        .bind(id)
        .bind(blog.id)
        .fetch_optional(&st.db)
        .await?;
    let (rel, owner, antes) = row.ok_or(AppError::NotFound)?;
    if role != "owner" && owner != Some(s.user.id) {
        return Err(AppError::Forbidden);
    }
    borrar(&st, &blog, id, &rel, antes.as_deref()).await?;
    Ok(Redirect::to(&format!("/b/{}/imagenes?ok=imagen-borrada", blog.name)).into_response())
}

/// Borra una imagen del blog: su fichero (subidas y sitio generado, y la dirección que tenía antes
/// de pasar a la carpeta de su entrada), su fila en media y la copia de la CDN. Panel y MCP.
pub(crate) async fn borrar(st: &AppState, blog: &crate::db::Blog, id: i64, rel: &str, antes: Option<&str>) -> anyhow::Result<()> {
    let rel_path = media::safe_rel(rel)?;
    for root in [&st.cfg.uploads_dir, &st.cfg.sites_dir] {
        let _ = std::fs::remove_file(root.join(&blog.name).join(rel_path));
    }
    if let Some(a) = antes.and_then(|a| media::safe_rel(a).ok()) {
        let _ = std::fs::remove_file(st.cfg.sites_dir.join(&blog.name).join(a));
    }
    sqlx::query("DELETE FROM media WHERE id = ?").bind(id).execute(&st.db).await?;
    crate::cdn::url_cambiada(&format!("{}/{rel}", st.cfg.blog_url(&blog.name)));
    Ok(())
}

/// carpeta/nombre.ext, o carpeta/nombre-2.ext... si ya existe (en la base o en disco).
pub(crate) async fn ruta_libre(st: &AppState, blog: &crate::db::Blog, carpeta: &str, nombre: &str, ext: &str) -> anyhow::Result<String> {
    for i in 1..1000 {
        let rel = if i == 1 { format!("{carpeta}/{nombre}.{ext}") } else { format!("{carpeta}/{nombre}-{i}.{ext}") };
        // tampoco la ruta anterior de una imagen movida: esa sigue llevando a la imagen (prev_path)
        let en_base: Option<i64> = sqlx::query_scalar("SELECT id FROM media WHERE blog_id = ? AND (path = ? OR prev_path = ?) LIMIT 1").bind(blog.id).bind(&rel).bind(&rel).fetch_optional(&st.db).await?;
        let en_disco = [&st.cfg.uploads_dir, &st.cfg.sites_dir].iter().any(|r| r.join(&blog.name).join(&rel).exists());
        if en_base.is_none() && !en_disco {
            return Ok(rel);
        }
    }
    anyhow::bail!("no hay nombre libre para {carpeta}/{nombre}.{ext}")
}

/// Imágenes ya movidas a la carpeta de una entrada cuyo texto aún trae su ruta vieja (un segundo
/// guardado con el texto de antes, un agente con una copia vieja...): se corrige a la actual.
/// No si otra imagen ocupa ya esa ruta (no debería: ruta_libre no la reutiliza).
pub async fn corregir_movidas(st: &AppState, blog: &crate::db::Blog, texto: &str) -> anyhow::Result<String> {
    let mut texto = texto.to_string();
    if !texto.contains("/imagenes/") {
        return Ok(texto);
    }
    let movidas_antes: Vec<(String, String)> = sqlx::query_as(
        "SELECT m.prev_path, m.path FROM media m WHERE m.blog_id = ? AND m.prev_path IS NOT NULL
         AND NOT EXISTS (SELECT 1 FROM media o WHERE o.blog_id = m.blog_id AND o.path = m.prev_path)",
    )
    .bind(blog.id)
    .fetch_all(&st.db)
    .await?;
    for (antes, ahora) in movidas_antes {
        let viejo = format!("/{antes}");
        if texto.contains(&viejo) {
            if es_video(&antes) {
                texto = texto.replace(&crate::poster::ruta(&viejo), &crate::poster::ruta(&format!("/{ahora}")));
            }
            texto = texto.replace(&viejo, &format!("/{ahora}"));
        }
    }
    Ok(texto)
}

/// Ordena las imágenes de una entrada al guardarla: las imágenes sueltas del blog (sin entrada)
/// que aparecen en su texto pasan a imagenes/AAAA/MM/<slug>/ (AAAA/MM: el mes en que se subieron),
/// y el texto se corrige con sus nuevas rutas. No se mueve ninguna que use ya otra entrada o el
/// aspecto del blog, para no romperlas. Devuelve el texto corregido y los ids de las movidas,
/// que hay que asociar a la entrada cuando se sepa su id.
pub async fn ordenar_en_entrada(st: &AppState, blog: &crate::db::Blog, post_id: Option<i64>, slug: &str, texto: &str) -> anyhow::Result<(String, Vec<i64>)> {
    let mut texto = texto.to_string();
    let mut movidas = Vec::new();
    if !texto.contains("/imagenes/") {
        return Ok((texto, movidas));
    }
    texto = corregir_movidas(st, blog, &texto).await?;
    let sueltas: Vec<(i64, String)> = sqlx::query_as("SELECT id, path FROM media WHERE blog_id = ? AND post_id IS NULL").bind(blog.id).fetch_all(&st.db).await?;
    for (id, rel) in sueltas {
        let viejo = format!("/{rel}");
        if !texto.contains(&viejo) {
            continue;
        }
        let patron = format!("%{rel}%");
        let en_otra: Option<i64> = sqlx::query_scalar("SELECT id FROM posts WHERE blog_id = ? AND id != ? AND body_source LIKE ? LIMIT 1")
            .bind(blog.id).bind(post_id.unwrap_or(0)).bind(&patron).fetch_optional(&st.db).await?;
        let en_aspecto: Option<i64> = sqlx::query_scalar("SELECT id FROM blogs WHERE id = ? AND settings LIKE ?").bind(blog.id).bind(&patron).fetch_optional(&st.db).await?;
        if en_otra.is_some() || en_aspecto.is_some() {
            continue;
        }
        // imagenes/AAAA/MM/fichero.ext -> imagenes/AAAA/MM/<slug>/fichero.ext
        let partes: Vec<&str> = rel.split('/').collect();
        let [raiz, anio, mes, fichero] = partes.as_slice() else { continue };
        let Some((tallo, ext)) = fichero.rsplit_once('.') else { continue };
        let nuevo = ruta_libre(st, blog, &format!("{raiz}/{anio}/{mes}/{slug}"), tallo, ext).await?;
        let origen = st.cfg.uploads_dir.join(&blog.name).join(media::safe_rel(&rel)?);
        let destino = st.cfg.uploads_dir.join(&blog.name).join(media::safe_rel(&nuevo)?);
        if !origen.exists() {
            continue;
        }
        std::fs::create_dir_all(destino.parent().unwrap())?;
        std::fs::rename(&origen, &destino)?;
        let sitio = st.cfg.sites_dir.join(&blog.name);
        if sitio.exists() {
            // la dirección vieja sigue sirviendo la imagen (ver generator: prev_path)
            let _ = std::fs::remove_file(sitio.join(&rel));
            for r in [&nuevo, &rel] {
                let vivo = sitio.join(r);
                std::fs::create_dir_all(vivo.parent().unwrap())?;
                if std::fs::hard_link(&destino, &vivo).is_err() {
                    std::fs::copy(&destino, &vivo)?;
                }
            }
        }
        sqlx::query("UPDATE media SET path = ?, prev_path = ? WHERE id = ?").bind(&nuevo).bind(&rel).bind(id).execute(&st.db).await?;
        // el póster de un vídeo (compartir/…/v-mp4.jpg) va con él, también en el texto (poster="…")
        if es_video(&rel) {
            let (pv, pn) = (crate::poster::ruta(&viejo), crate::poster::ruta(&format!("/{nuevo}")));
            let (po, pd) = (st.cfg.uploads_dir.join(&blog.name).join(pv.trim_start_matches('/')), st.cfg.uploads_dir.join(&blog.name).join(pn.trim_start_matches('/')));
            if po.is_file() {
                std::fs::create_dir_all(pd.parent().unwrap())?;
                if std::fs::rename(&po, &pd).is_ok() {
                    let _ = std::fs::remove_file(st.cfg.sites_dir.join(&blog.name).join(pv.trim_start_matches('/')));
                    let _ = enlazar_en_el_sitio(st, blog, pn.trim_start_matches('/'), &pd);
                }
            }
            texto = texto.replace(&pv, &pn);
        }
        texto = texto.replace(&viejo, &format!("/{nuevo}"));
        movidas.push(id);
    }
    Ok((texto, movidas))
}
