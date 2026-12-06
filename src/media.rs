//! Imágenes subidas por los usuarios.
//!
//! Nunca se guarda el fichero tal cual: se decodifica y se vuelve a codificar.
//! Así se eliminan los metadatos (GPS de las fotos del móvil, etc.), se descartan
//! ficheros que solo aparentan ser imágenes y se reducen las enormes.

use anyhow::{bail, Context, Result};
use image::{DynamicImage, ImageFormat, ImageReader, Limits};
use std::io::Cursor;
use std::path::{Path, PathBuf};

pub const MAX_UPLOAD: usize = 15 * 1024 * 1024;
const MAX_SIDE: u32 = 2000;

pub struct Processed {
    pub ext: &'static str,
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

pub fn process(data: &[u8]) -> Result<Processed> {
    if data.len() > MAX_UPLOAD {
        bail!("La imagen pasa de 15 MB.");
    }
    // las fotos HEIC del iPhone: a JPEG primero (si el servidor sabe leerlas)
    if es_heic(data) {
        let jpg = heic_a_jpeg(data)?;
        return process(&jpg);
    }
    let mut reader = ImageReader::new(Cursor::new(data)).with_guessed_format()?;
    let format = reader.format().context("No es una imagen JPG, PNG, GIF o WebP.")?;
    if !matches!(format, ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::Gif | ImageFormat::WebP) {
        bail!("Solo se admiten imágenes JPG, PNG, GIF o WebP.");
    }
    // contra "bombas" de descompresión
    let mut limits = Limits::default();
    limits.max_image_width = Some(12_000);
    limits.max_image_height = Some(12_000);
    limits.max_alloc = Some(512 * 1024 * 1024);
    reader.limits(limits);
    // la orientación de la cámara (EXIF): al recodificar se pierde, así que se aplica a los píxeles
    // (si no, las fotos del móvil hechas en vertical salen tumbadas)
    use image::ImageDecoder;
    let danada = || anyhow::anyhow!("La imagen está dañada o no se puede leer.");
    let mut decoder = reader.into_decoder().map_err(|_| danada())?;
    let orientacion = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder).map_err(|_| danada())?;
    let girada = orientacion != image::metadata::Orientation::NoTransforms;
    img.apply_orientation(orientacion);
    let (w, h) = (img.width(), img.height());

    // Los GIF pequeños se guardan tal cual para no perder la animación (ya sabemos que se decodifican).
    if format == ImageFormat::Gif && w <= MAX_SIDE && h <= MAX_SIDE && !girada {
        return Ok(Processed { ext: "gif", bytes: data.to_vec(), width: w, height: h });
    }

    let img = if w > MAX_SIDE || h > MAX_SIDE {
        img.resize(MAX_SIDE, MAX_SIDE, image::imageops::FilterType::Lanczos3)
    } else {
        img
    };
    let has_alpha = img.color().has_alpha();
    let mut out = Cursor::new(Vec::new());
    let ext = if format == ImageFormat::Png || (has_alpha && format != ImageFormat::Jpeg) {
        img.write_to(&mut out, ImageFormat::Png)?;
        "png"
    } else {
        let rgb = DynamicImage::ImageRgb8(img.to_rgb8());
        let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85);
        rgb.write_with_encoder(enc)?;
        "jpg"
    };
    Ok(Processed { ext, bytes: out.into_inner(), width: img.width(), height: img.height() })
}

/// ¿Es una foto HEIC/HEIF (la de las cámaras del iPhone)? Por su cabecera, no por la extensión.
pub fn es_heic(data: &[u8]) -> bool {
    data.len() >= 12 && &data[4..8] == b"ftyp" && matches!(&data[8..12], b"heic" | b"heix" | b"heim" | b"heis" | b"hevc" | b"hevx" | b"mif1" | b"msf1")
}

/// Pasa una foto HEIC a JPEG con `heif-dec` (paquetes libheif-examples y libheif-plugin-libde265),
/// que aplica ya la orientación. Sin él, un mensaje para el usuario. Bloqueante.
fn heic_a_jpeg(data: &[u8]) -> Result<Vec<u8>> {
    use std::process::{Command, Stdio};
    let mut b = [0u8; 8];
    getrandom::fill(&mut b).expect("aleatoriedad");
    let base = std::env::temp_dir().join(format!("zl-heic-{}", hex::encode(b)));
    let (ent, sal) = (base.with_extension("heic"), base.with_extension("jpg"));
    std::fs::write(&ent, data)?;
    let mut ok = false;
    for prog in ["heif-dec", "heif-convert"] {
        let Ok(mut hijo) = Command::new(prog).arg("-q").arg("90").arg(&ent).arg(&sal).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else { continue };
        let ini = std::time::Instant::now();
        let fin = loop {
            match hijo.try_wait() {
                Ok(Some(s)) => break s.success(),
                Ok(None) if ini.elapsed() > std::time::Duration::from_secs(60) => {
                    let _ = hijo.kill();
                    let _ = hijo.wait();
                    break false;
                }
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(30)),
                Err(_) => break false,
            }
        };
        ok = fin;
        break;
    }
    let jpg = if ok { std::fs::read(&sal).ok() } else { None };
    let _ = std::fs::remove_file(&ent);
    let _ = std::fs::remove_file(&sal);
    // heif-dec deja «-1», «-2»… si la foto trae varias imágenes: fuera también
    for i in 1..8 {
        let _ = std::fs::remove_file(base.with_file_name(format!("{}-{i}.jpg", base.file_name().unwrap().to_string_lossy())));
    }
    jpg.filter(|j| !j.is_empty()).context("Esta foto está en HEIC y aquí no se puede leer. Pásala a JPG (en el iPhone: Ajustes › Cámara › Formatos › Más compatible) y vuelve a subirla.")
}

/// Carpeta de las imágenes sueltas de este mes: imagenes/AAAA/MM
pub fn carpeta_del_mes() -> String {
    format!("imagenes/{}", crate::db::now().format("%Y/%m"))
}

/// Nombre de fichero legible a partir del nombre original ("Foto de Llanes.JPG" -> "foto-de-llanes");
/// sin nombre, uno aleatorio.
pub fn nombre_base(original: Option<&str>) -> String {
    let tallo = original
        .map(|n| n.rsplit(['/', '\\']).next().unwrap_or(n))
        .map(|n| n.rsplit_once('.').map(|(t, _)| t).unwrap_or(n))
        .unwrap_or("");
    let slug: String = crate::render::slugify(tallo).chars().take(60).collect();
    let slug = slug.trim_end_matches('-');
    if tallo.trim().is_empty() || slug.is_empty() || slug == "post" {
        let mut b = [0u8; 6];
        getrandom::fill(&mut b).expect("aleatoriedad");
        format!("imagen-{}", hex::encode(b))
    } else {
        slug.to_string()
    }
}

/// Enlaza `dst` a la copia `vieja` de la generación anterior si es la misma imagen que `src`
/// (mismo tamaño y copiada después de su último cambio).
fn enlazar_anterior(vieja: Option<PathBuf>, src: &Path, dst: &Path) -> bool {
    let Some(vieja) = vieja else { return false };
    let (Ok(v), Ok(o)) = (std::fs::symlink_metadata(&vieja), std::fs::metadata(src)) else { return false };
    let al_dia = v.is_file() && v.len() == o.len() && matches!((v.modified(), o.modified()), (Ok(a), Ok(b)) if a >= b);
    al_dia && std::fs::hard_link(&vieja, dst).is_ok()
}

/// Comprueba que una ruta relativa guardada en la base no se sale de su carpeta.
pub fn safe_rel(rel: &str) -> Result<&Path> {
    let p = Path::new(rel);
    if rel.is_empty() || p.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
        bail!("ruta de imagen no válida");
    }
    Ok(p)
}

/// Enlaza (hard link) todas las imágenes de un blog dentro de una carpeta generada.
/// Si el enlace falla (otro disco, o otro montaje: en el servicio, systemd monta aparte cada
/// ReadWritePaths y link() da EXDEV), se enlaza la copia que ya tenía la generación anterior
/// (`anterior`, en el mismo montaje) si sigue al día; si no, se copia. Sin esto, cada publicación
/// copiaba todas las imágenes del blog (segundos en los blogs grandes).
pub fn link_tree(src_root: &Path, dst_root: &Path, anterior: Option<&Path>) -> Result<usize> {
    let mut n = 0;
    if !src_root.exists() {
        return Ok(0);
    }
    let mut stack: Vec<PathBuf> = vec![src_root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            let ft = entry.file_type()?;
            let path = entry.path();
            if ft.is_dir() {
                stack.push(path);
            } else if ft.is_file() {
                let rel = path.strip_prefix(src_root)?;
                let dst = dst_root.join(rel);
                if let Some(d) = dst.parent() {
                    std::fs::create_dir_all(d)?;
                }
                if std::fs::hard_link(&path, &dst).is_err() && !enlazar_anterior(anterior.map(|a| a.join(rel)), &path, &dst) {
                    std::fs::copy(&path, &dst)?;
                }
                n += 1;
            }
            // los enlaces simbólicos se ignoran a propósito
        }
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = DynamicImage::new_rgba8(w, h);
        let mut c = Cursor::new(Vec::new());
        img.write_to(&mut c, ImageFormat::Png).unwrap();
        c.into_inner()
    }

    #[test]
    fn acepta_png_y_reduce_las_grandes() {
        let p = process(&png(3000, 1500)).unwrap();
        assert_eq!((p.width, p.height), (2000, 1000));
        assert_eq!(p.ext, "png");
    }

    #[test]
    fn rechaza_lo_que_no_es_imagen() {
        assert!(process(b"<?php system($_GET['c']); ?>").is_err());
        assert!(process(b"<html><script>alert(1)</script></html>").is_err());
        // cabecera PNG válida pero contenido roto
        let mut roto = png(10, 10);
        roto.truncate(30);
        assert!(process(&roto).is_err());
    }

    #[test]
    fn enlaza_la_copia_anterior_si_sigue_al_dia() {
        use std::os::unix::fs::MetadataExt;
        let d = std::env::temp_dir().join(format!("zl-anterior-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (src, vieja, dst) = (d.join("src.jpg"), d.join("vieja.jpg"), d.join("dst.jpg"));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(&src, b"imagen").unwrap();
        std::fs::copy(&src, &vieja).unwrap();
        assert!(enlazar_anterior(Some(vieja.clone()), &src, &dst));
        assert_eq!(std::fs::metadata(&dst).unwrap().ino(), std::fs::metadata(&vieja).unwrap().ino());
        // la imagen cambió (otro tamaño): no vale la copia vieja
        std::fs::remove_file(&dst).unwrap();
        std::fs::write(&src, b"otra imagen").unwrap();
        assert!(!enlazar_anterior(Some(vieja), &src, &dst));
        assert!(!enlazar_anterior(Some(d.join("no-esta.jpg")), &src, &dst));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn rutas() {
        assert!(safe_rel("imagenes/2026/11/a.jpg").is_ok());
        assert!(safe_rel("../x").is_err());
        assert!(safe_rel("/etc/passwd").is_err());
        assert!(carpeta_del_mes().starts_with("imagenes/"));
        assert_eq!(nombre_base(Some("Fotos/La Sobremesa del Domingo.GIF")), "la-sobremesa-del-domingo");
        assert!(nombre_base(Some("¡¡!!.png")).starts_with("imagen-"));
        assert!(nombre_base(None).starts_with("imagen-"));
    }
}
