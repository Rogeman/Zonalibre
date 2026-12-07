//! Álbumes de fotos de un blog (p. ej. las galerías PHP antiguas de ~rogeman).
//!
//! Un álbum es una carpeta `imagenes/galerias/<slug>/` en las subidas del blog con sus fotos (que
//! están también en la galería del blog), sus miniaturas en `mini/` y un `album.txt` (primera línea:
//! título; el resto: descripción). Al generar el blog (temas de zonalibre) sale una página por
//! álbum en `/galerias/<slug>/` y un índice en `/galerias/`. Sin JavaScript: la foto grande se abre
//! con `:target`.

use anyhow::{Context, Result};
use serde::Serialize;
use std::path::Path;
use std::sync::Arc;

pub const CARPETA: &str = "imagenes/galerias";
const MINI: u32 = 360;

#[derive(Serialize, Debug, Clone)]
pub struct Foto {
    pub url: String,
    pub mini: String,
}

#[derive(Serialize, Debug, Clone)]
pub struct Album {
    pub slug: String,
    pub titulo: String,
    pub descripcion: String,
    pub url: String,
    pub portada: String,
    pub fotos: Vec<Foto>,
}

fn es_foto(nombre: &str) -> bool {
    let n = nombre.to_ascii_lowercase();
    [".jpg", ".jpeg", ".png", ".gif", ".webp"].iter().any(|e| n.ends_with(e))
}

/// Nombres de los ficheros de una carpeta (los enlaces simbólicos, si llevan a un fichero)
fn ficheros(dir: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    rd.flatten()
        .filter(|f| match f.file_type() {
            Ok(t) if t.is_symlink() => f.path().is_file(),
            Ok(t) => t.is_file(),
            Err(_) => false,
        })
        .map(|f| f.file_name().to_string_lossy().into_owned())
        .collect()
}

/// Los álbumes que hay en las subidas de un blog (por título).
pub fn leer(subidas_blog: &Path) -> Vec<Album> {
    let raiz = subidas_blog.join(CARPETA);
    let Ok(dirs) = std::fs::read_dir(&raiz) else { return Vec::new() };
    let mut albums: Vec<Album> = dirs
        .flatten()
        .filter(|d| d.path().join("album.txt").is_file())
        .filter_map(|d| {
            let slug = d.file_name().to_string_lossy().into_owned();
            let txt = std::fs::read_to_string(d.path().join("album.txt")).ok()?;
            let (titulo, descripcion) = txt.split_once('\n').unwrap_or((&txt, ""));
            let mut nombres: Vec<String> = ficheros(&d.path()).into_iter().filter(|n| es_foto(n)).collect();
            nombres.sort();
            // las miniaturas que hay, de una vez (no una consulta al disco por foto: hay álbumes con cientos)
            let minis: std::collections::HashSet<String> = ficheros(&d.path().join("mini")).into_iter().collect();
            let fotos: Vec<Foto> = nombres
                .iter()
                .map(|n| {
                    let m = Path::new(n).with_extension("jpg");
                    let mini = if minis.contains(m.to_string_lossy().as_ref()) { format!("mini/{}", m.display()) } else { n.clone() };
                    Foto { url: format!("/{CARPETA}/{slug}/{n}"), mini: format!("/{CARPETA}/{slug}/{mini}") }
                })
                .collect();
            Some(Album {
                url: format!("/galerias/{slug}/"),
                portada: fotos.first().map(|f| f.mini.clone()).unwrap_or_default(),
                titulo: titulo.trim().to_string(),
                descripcion: descripcion.trim().to_string(),
                slug,
                fotos,
            })
        })
        .filter(|a| !a.fotos.is_empty())
        .collect();
    albums.sort_by_key(|a| a.titulo.to_lowercase());
    albums
}

/// Título legible a partir del nombre de una carpeta («camping_astur _agosto_03» → «camping astur agosto 03»).
pub fn titulo_de(carpeta: &str) -> String {
    carpeta.replace(['_', '+'], " ").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Importa las fotos de una carpeta como álbum del blog. Devuelve (fotos importadas, ficheros que no
/// son fotos o no se pudieron leer). Si el álbum ya existe no hace nada.
pub async fn importar(cfg: &crate::config::Config, db: &crate::db::Db, blog: &str, dir: &Path, slug: &str, titulo: &str, descripcion: &str) -> Result<(usize, Vec<String>)> {
    let blog = crate::db::blog_by_name(db, blog).await?.context("ese blog no existe")?;
    anyhow::ensure!(!slug.is_empty() && slug.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'), "nombre de álbum no válido: {slug}");
    let carpeta = format!("{CARPETA}/{slug}");
    let destino = cfg.uploads_dir.join(&blog.name).join(&carpeta);
    anyhow::ensure!(!destino.join("album.txt").exists(), "el álbum {slug} ya existe");
    let uid: i64 = match sqlx::query_scalar("SELECT user_id FROM blog_members WHERE blog_id = ? AND role = 'owner' ORDER BY user_id LIMIT 1").bind(blog.id).fetch_optional(db).await? {
        Some(u) => u,
        None => sqlx::query_scalar("SELECT id FROM users WHERE is_admin = 1 ORDER BY id LIMIT 1").fetch_one(db).await?,
    };
    let st = crate::web::AppState { cfg: Arc::new(cfg.clone()), db: db.clone(), limiter: Arc::new(crate::web::RateLimiter::default()) };
    let mut nombres: Vec<_> = std::fs::read_dir(dir)?.flatten().filter(|f| f.path().is_file()).map(|f| f.path()).collect();
    nombres.sort();
    let (mut n, mut fuera) = (0, Vec::new());
    for f in nombres {
        let nombre = f.file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
        if !es_foto(&nombre) {
            fuera.push(f.display().to_string());
            continue;
        }
        let datos = std::fs::read(&f)?;
        let g = match crate::web::images::guardar_en(&st, &blog, uid, datos, Some(&nombre), &carpeta).await? {
            Ok(g) => g,
            Err(e) => {
                fuera.push(format!("{} ({e})", f.display()));
                continue;
            }
        };
        let rel = g.url.rsplit_once(&format!("{}/", cfg.blog_url(&blog.name))).map(|x| x.1.to_string()).unwrap_or_default();
        let fichero = cfg.uploads_dir.join(&blog.name).join(&rel);
        let mini_rel = format!("{carpeta}/mini/{}", Path::new(&rel).with_extension("jpg").file_name().unwrap().to_string_lossy());
        let mini = cfg.uploads_dir.join(&blog.name).join(&mini_rel);
        let (f2, m2) = (fichero.clone(), mini.clone());
        let hecha = tokio::task::spawn_blocking(move || miniatura(&f2, &m2)).await?;
        match hecha {
            Ok(()) => crate::web::images::enlazar_en_el_sitio(&st, &blog, &mini_rel, &mini)?,
            Err(e) => tracing::warn!("sin miniatura de {}: {e:#}", fichero.display()),
        }
        n += 1;
    }
    let txt = format!("{}\n{}\n", titulo.trim(), descripcion.trim());
    std::fs::create_dir_all(&destino)?;
    std::fs::write(destino.join("album.txt"), txt)?;
    crate::web::images::enlazar_en_el_sitio(&st, &blog, &format!("{carpeta}/album.txt"), &destino.join("album.txt"))?;
    Ok((n, fuera))
}

/// Miniatura JPEG (MINI px el lado mayor) de una foto ya guardada.
fn miniatura(foto: &Path, destino: &Path) -> Result<()> {
    let img = image::ImageReader::open(foto)?.with_guessed_format()?.decode()?;
    let m = img.thumbnail(MINI, MINI);
    std::fs::create_dir_all(destino.parent().unwrap())?;
    let mut out = std::io::BufWriter::new(std::fs::File::create(destino)?);
    let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80);
    image::DynamicImage::ImageRgb8(m.to_rgb8()).write_with_encoder(enc)?;
    Ok(())
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn titulos() {
        assert_eq!(titulo_de("camping_astur _agosto_03"), "camping astur agosto 03");
        assert_eq!(titulo_de("IowaCity_VT_Oct2005"), "IowaCity VT Oct2005");
    }

    #[test]
    fn lee_los_albumes() {
        let d = std::env::temp_dir().join(format!("zl-galerias-{}", std::process::id()));
        let a = d.join(CARPETA).join("lisboa-2005");
        std::fs::create_dir_all(a.join("mini")).unwrap();
        std::fs::write(a.join("album.txt"), "Lisboa 2005\nUn viaje\n").unwrap();
        for n in ["b.jpg", "a.png", "notas.txt"] {
            std::fs::write(a.join(n), "x").unwrap();
        }
        std::fs::write(a.join("mini/a.jpg"), "x").unwrap();
        // sin album.txt no es un álbum
        std::fs::create_dir_all(d.join(CARPETA).join("suelta")).unwrap();
        std::fs::write(d.join(CARPETA).join("suelta/x.jpg"), "x").unwrap();
        let v = leer(&d);
        assert_eq!(v.len(), 1);
        let al = &v[0];
        assert_eq!((al.titulo.as_str(), al.descripcion.as_str(), al.url.as_str()), ("Lisboa 2005", "Un viaje", "/galerias/lisboa-2005/"));
        assert_eq!(al.fotos.len(), 2);
        assert_eq!(al.fotos[0].url, "/imagenes/galerias/lisboa-2005/a.png");
        assert_eq!(al.fotos[0].mini, "/imagenes/galerias/lisboa-2005/mini/a.jpg");
        // sin miniatura, la foto misma
        assert_eq!(al.fotos[1].mini, "/imagenes/galerias/lisboa-2005/b.jpg");
        assert_eq!(al.portada, al.fotos[0].mini);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
