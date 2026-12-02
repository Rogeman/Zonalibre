//! Pósteres de los vídeos: una foto de un fotograma representativo de cada vídeo subido o
//! importado, para la tarjeta de la portada, el `poster` del <video> en la entrada, la vista
//! previa al compartir y la galería del panel. Sin póster, Safari en iOS enseña los vídeos en
//! negro hasta que se les da al play (con preload="metadata" no siempre pinta el primer
//! fotograma, y nunca en modo de ahorro de energía).
//!
//! Se guarda como las copias para compartir de las fotos (ver `og`): en
//! <uploads>/<blog>/compartir/<ruta del vídeo>-<ext>.jpg (v.mp4 → v-mp4.jpg), JPEG de 1200 px de
//! lado como mucho; así sigue valiendo aunque el vídeo se mueva a la carpeta de su entrada, y se
//! rehace si el vídeo es más nuevo. Lo hace ffmpeg; si no está o el vídeo no se puede leer, no
//! hay póster (y la tarjeta va sin imagen: nunca un rectángulo negro).
//!
//! ffmpeg lee ficheros subidos por cualquiera: solo con el protocolo `file` y con el formato
//! fijado por la extensión (nada de listas HLS o concat que le hagan abrir otros ficheros o
//! conectarse a otra parte), un hilo y un tope de tiempo.

use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const TOPE: Duration = Duration::from_secs(90);

/// Formato de ffmpeg para cada extensión de vídeo (None: no es un vídeo que se sepa leer)
fn formato(video: &Path) -> Option<&'static str> {
    let ext = video.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "mp4" | "m4v" | "mov" => Some("mov"),
        "webm" => Some("matroska"),
        "ogv" => Some("ogg"),
        _ => None,
    }
}

/// Marca de que el póster de este vídeo no se pudo hacer (para no reintentarlo en cada regeneración)
fn marca_fallo(destino: &Path) -> PathBuf {
    destino.with_extension("fallo")
}

fn fecha(p: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// Hace (si no está ya, o el vídeo es más nuevo) el póster de `video` en `destino` y devuelve su
/// tamaño. Bloqueante (llamarlo con spawn_blocking).
pub fn generar(video: &Path, destino: &Path) -> Result<(u32, u32)> {
    let f_video = fecha(video).context("el vídeo no está")?;
    if fecha(destino).is_some_and(|d| d >= f_video) {
        if let Ok(t) = image::image_dimensions(destino) {
            return Ok(t);
        }
    }
    if fecha(&marca_fallo(destino)).is_some_and(|d| d >= f_video) {
        bail!("ya falló antes");
    }
    let r = fotograma(video).and_then(|png| crate::og::reducir(&png));
    let (bytes, w, h) = match r {
        Ok(x) => x,
        Err(e) => {
            if let Some(d) = destino.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            // sin ffmpeg no se marca: se hará cuando lo haya
            if hay_ffmpeg() {
                let _ = std::fs::write(marca_fallo(destino), b"");
            }
            return Err(e);
        }
    };
    if let Some(d) = destino.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = destino.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&tmp, &bytes)?;
    std::fs::rename(&tmp, destino)?;
    let _ = std::fs::remove_file(marca_fallo(destino));
    Ok((w, h))
}

pub fn hay_ffmpeg() -> bool {
    static HAY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *HAY.get_or_init(|| Command::new("ffmpeg").arg("-version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success()))
}

/// Un fotograma representativo del vídeo, en PNG: el más típico de los primeros (filtro
/// `thumbnail`, que evita los negros del principio) a partir del segundo 1; si el vídeo dura
/// menos, desde el principio.
pub(crate) fn fotograma(video: &Path) -> Result<Vec<u8>> {
    let fmt = formato(video).context("no es un vídeo")?;
    if !hay_ffmpeg() {
        bail!("no está ffmpeg");
    }
    for desde in [Some("1"), None] {
        let png = ffmpeg(video, fmt, desde)?;
        if !png.is_empty() {
            return Ok(png);
        }
    }
    bail!("ffmpeg no sacó ningún fotograma")
}

fn ffmpeg(video: &Path, fmt: &str, desde: Option<&str>) -> Result<Vec<u8>> {
    let salida = std::env::temp_dir().join(format!("zl-poster-{}-{:?}.png", std::process::id(), std::thread::current().id()).replace(['(', ')'], ""));
    let _ = std::fs::remove_file(&salida);
    let mut c = Command::new("ffmpeg");
    c.args(["-nostdin", "-hide_banner", "-loglevel", "error", "-threads", "1", "-protocol_whitelist", "file", "-f", fmt]);
    if let Some(s) = desde {
        c.args(["-ss", s]);
    }
    // ruta absoluta con file: para que un nombre raro no se tome por otra cosa
    let absoluta = std::fs::canonicalize(video)?;
    c.arg("-i").arg(format!("file:{}", absoluta.display()));
    c.args(["-an", "-sn", "-dn", "-vf", "thumbnail=48", "-frames:v", "1", "-f", "image2", "-c:v", "png", "-y"]);
    c.arg(format!("file:{}", salida.display()));
    let mut hijo = c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().context("no se puede arrancar ffmpeg")?;
    let ini = Instant::now();
    loop {
        if hijo.try_wait()?.is_some() {
            break;
        }
        if ini.elapsed() > TOPE {
            let _ = hijo.kill();
            let _ = hijo.wait();
            let _ = std::fs::remove_file(&salida);
            bail!("ffmpeg tarda demasiado");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let png = std::fs::read(&salida).unwrap_or_default();
    let _ = std::fs::remove_file(&salida);
    Ok(png)
}

/// Todos los vídeos de las imágenes subidas de un blog (sin las copias de /compartir)
pub fn videos_del_blog(raiz: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut pila = vec![raiz.to_path_buf()];
    while let Some(d) = pila.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            let p = e.path();
            if ft.is_dir() {
                if !(d == raiz && e.file_name() == crate::og::CARPETA) {
                    pila.push(p);
                }
            } else if ft.is_file() && formato(&p).is_some() {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// Ruta (dentro del blog) del póster del vídeo de la ruta `ruta` (/imagenes/.../v.mp4)
pub fn ruta(ruta_video: &str) -> String {
    crate::og::ruta_copia(ruta_video, false)
}

/// Hace los pósteres que falten de un blog. Devuelve (hechos o ya hechos, fallidos).
pub fn rellenar_blog(cfg: &crate::config::Config, nombre: &str) -> (usize, usize) {
    let raiz = cfg.uploads_dir.join(nombre);
    let (mut bien, mut mal) = (0, 0);
    for v in videos_del_blog(&raiz) {
        let Ok(rel) = v.strip_prefix(&raiz) else { continue };
        let r = ruta(&format!("/{}", rel.to_string_lossy()));
        match generar(&v, &raiz.join(r.trim_start_matches('/'))) {
            Ok(_) => bien += 1,
            Err(e) => {
                tracing::debug!("blog {nombre}: sin póster de {}: {e:#}", rel.display());
                mal += 1;
            }
        }
    }
    (bien, mal)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatos_y_rutas() {
        assert_eq!(formato(Path::new("/a/v.MP4")), Some("mov"));
        assert_eq!(formato(Path::new("/a/v.webm")), Some("matroska"));
        assert_eq!(formato(Path::new("/a/v.m3u8")), None);
        assert_eq!(formato(Path::new("/a/v.jpg")), None);
        assert_eq!(ruta("/imagenes/2023/04/x/liftpot.mp4"), "/compartir/imagenes/2023/04/x/liftpot-mp4.jpg");
    }

    #[test]
    fn poster_de_un_video() {
        let dir = std::env::temp_dir().join(format!("zl-poster-t-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("imagenes/x")).unwrap();
        std::fs::create_dir_all(dir.join("compartir/imagenes/x")).unwrap();
        // un vídeo falso: no hay póster (y queda marcado si hay ffmpeg)
        let falso = dir.join("imagenes/x/falso.mp4");
        std::fs::write(&falso, b"<?php echo 1; ?>").unwrap();
        let d = dir.join("compartir/imagenes/x/falso-mp4.jpg");
        assert!(generar(&falso, &d).is_err());
        assert!(!d.exists());
        assert!(generar(&falso, &d).is_err());
        // la copia de compartir no se toma por un vídeo del blog
        std::fs::write(dir.join("compartir/imagenes/x/otro.mp4"), b"x").unwrap();
        assert_eq!(videos_del_blog(&dir), vec![falso.clone()]);
        if !hay_ffmpeg() {
            eprintln!("sin ffmpeg: no se prueba con un vídeo de verdad");
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        // uno de verdad, de 2 s: negro el primer segundo y rojo después
        let v = dir.join("imagenes/x/v.mp4");
        let ok = Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i", "color=c=black:s=320x240:d=1", "-f", "lavfi", "-i", "color=c=red:s=320x240:d=1", "-filter_complex", "[0][1]concat=n=2:v=1", "-pix_fmt", "yuv420p", "-y"])
            .arg(&v)
            .status()
            .unwrap()
            .success();
        assert!(ok);
        let p = dir.join("compartir/imagenes/x/v-mp4.jpg");
        assert_eq!(generar(&v, &p).unwrap(), (320, 240));
        let img = image::open(&p).unwrap().to_rgb8();
        let px = img.get_pixel(160, 120);
        assert!(px[0] > 150 && px[1] < 80, "no es el fotograma rojo: {px:?}");
        assert_eq!(rellenar_blog_en(&dir), (1, 1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn rellenar_blog_en(raiz: &Path) -> (usize, usize) {
        let (mut b, mut m) = (0, 0);
        for v in videos_del_blog(raiz) {
            let rel = v.strip_prefix(raiz).unwrap();
            let r = ruta(&format!("/{}", rel.to_string_lossy()));
            if generar(&v, &raiz.join(r.trim_start_matches('/'))).is_ok() {
                b += 1
            } else {
                m += 1
            }
        }
        (b, m)
    }
}
