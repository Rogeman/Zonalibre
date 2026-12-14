//! Etiquetas Open Graph (og:*, twitter:*) de las páginas de los blogs: lo que leen WhatsApp,
//! Telegram, X, Facebook... para enseñar la vista previa de un enlace (título, resumen e imagen).
//!
//! Se meten al escribir cada página (ver `generator::write`), igual en los temas de zonalibre
//! que en las plantillas de Movable Type, que no tienen un <head> que controlemos.
//!
//! La imagen: la primera de la entrada que sirva (del comienzo o, si no, de la continuación); si no, la cabecera del blog; si no, la de
//! zonalibre (www/img/compartir.jpg). De las imágenes del blog se publica una copia reducida
//! (/compartir/...jpg: JPEG de menos de 300 KB y 1200 px como mucho), porque WhatsApp no enseña
//! las grandes.

use crate::config::Config;
use crate::render::escape;
use anyhow::{bail, Context, Result};
use image::{DynamicImage, ImageReader, Limits};
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

/// La imagen de zonalibre, en www (deploy/www/img/compartir.jpg, la hizo Codex)
pub const IMAGEN_ZL: &str = "/img/compartir.jpg";
pub const IMAGEN_ZL_ANCHO: u32 = 1200;
pub const IMAGEN_ZL_ALTO: u32 = 630;
/// Carpeta de las copias reducidas dentro del blog (y en sus imágenes subidas, como caché)
pub const CARPETA: &str = "compartir";
const MAX_LADO: u32 = 1200;
const MAX_BYTES: usize = 300 * 1024;
/// Facebook y WhatsApp no usan imágenes de menos de 200 px de lado: las más pequeñas (que
/// sirvan) se agrandan en la copia hasta ese lado corto y, si se puede, 600 px de ancho (X pide
/// unos 300×157 para la tarjeta grande; Facebook, 1200 de ancho ideal)
const MIN_LADO: u32 = 200;
const ANCHO_BUENO: u32 = 600;
/// Menos que esto de lado, o más alargada: icono, emoji, píxel de seguimiento, botón o banner;
/// no se usa (se busca otra)
const MIN_UTIL: u32 = 100;
const MAX_PROPORCION: u32 = 4;
/// Imágenes de una entrada que se miran como mucho (las primeras suelen ser iconos en los blogs viejos)
const MAX_CANDIDATAS: usize = 6;

#[derive(Clone, Debug, PartialEq)]
pub struct Imagen {
    pub url: String,
    /// tamaño (si se conoce: las de otras webs no se descargan)
    pub tam: Option<(u32, u32)>,
    pub alt: String,
}

pub fn imagen_zl(cfg: &Config) -> Imagen {
    Imagen { url: format!("{}{IMAGEN_ZL}", www_url(cfg)), tam: Some((IMAGEN_ZL_ANCHO, IMAGEN_ZL_ALTO)), alt: "zonalibre.org".into() }
}

pub fn www_url(cfg: &Config) -> String {
    format!("{}://www.{}", cfg.scheme, cfg.base_domain)
}

/// Lo que se sabe de una entrada para su vista previa
pub struct Entrada {
    /// id de la entrada (lo lleva el script de «Editar / Borrar» de la página, ver web/editar.rs)
    pub id: i64,
    pub titulo: String,
    pub resumen: String,
    /// AAAA-MM-DDTHH:MM:SSZ
    pub publicada: Option<String>,
    pub imagen: Option<Imagen>,
}

/// Las etiquetas de todas las páginas de un blog
pub struct Blog {
    pub url: String,
    pub titulo: String,
    pub descripcion: String,
    /// cabecera del blog o la de zonalibre
    pub imagen: Imagen,
    /// por ruta de la entrada (post_path)
    pub entradas: HashMap<String, Entrada>,
    /// pósteres de los vídeos del blog (para el `poster` de los <video> de las páginas)
    pub posteres: Posteres,
    /// para saber de dónde es cada vídeo de una página
    pub cfg: Config,
    pub nombre: String,
}

/// Pósteres de los vídeos de un blog, por la ruta del vídeo en el blog (/imagenes/.../v.mp4)
pub type Posteres = HashMap<String, Imagen>;

/// Una ruta de fichero en URL (lo justo: espacios, %, # y ?)
fn en_url(ruta: &str) -> String {
    ruta.replace('%', "%25").replace(' ', "%20").replace('#', "%23").replace('?', "%3F")
}

/// La ruta (en el blog) de un vídeo de una página, si es del propio blog
pub fn origen_video(cfg: &Config, nombre: &str, pagina: &str, src: &str) -> Option<String> {
    ruta_de_video(cfg, nombre, pagina, src)
}

fn ruta_de_video(cfg: &Config, nombre: &str, pagina: &str, src: &str) -> Option<String> {
    if !crate::generator::es_video(src) {
        return None;
    }
    match origen_de(cfg, nombre, pagina, src)? {
        Origen::Local { ruta, www: false } => Some(ruta),
        _ => None,
    }
}

/// Hace (o encuentra ya hechos) los pósteres de los vídeos del blog que salen en estas páginas
/// ((ruta de la página, html)). Trabajo de disco y CPU (ffmpeg): llamarlo con spawn_blocking.
pub fn posteres(cfg: &Config, nombre: &str, paginas: &[(String, String)]) -> Posteres {
    let blog_url = cfg.blog_url(nombre);
    let cache = cfg.uploads_dir.join(nombre);
    let mut vistos = std::collections::HashSet::new();
    let mut out = Posteres::new();
    for (pagina, html) in paginas {
        for (src, alt) in imagenes(html) {
            let Some(ruta) = ruta_de_video(cfg, nombre, pagina, &src) else { continue };
            if !vistos.insert(ruta.clone()) {
                continue;
            }
            let Some(f) = fichero_local(cfg, nombre, &ruta, false) else { continue };
            let rp = crate::poster::ruta(&ruta);
            match crate::poster::generar(&f, &cache.join(rp.trim_start_matches('/'))) {
                Ok(t) => {
                    out.insert(ruta, Imagen { url: format!("{blog_url}{}", en_url(&rp)), tam: Some(t), alt });
                }
                Err(e) => tracing::debug!("blog {nombre}: sin póster de {ruta}: {e:#}"),
            }
        }
    }
    out
}

/// Los <video> de una página con su póster (si no lo traen ya y lo hay)
pub fn con_posteres(cfg: &Config, nombre: &str, pagina: &str, html: &str, posteres: &Posteres) -> String {
    static RE: OnceLock<(regex::Regex, regex::Regex)> = OnceLock::new();
    let (re, src) = RE.get_or_init(|| {
        (regex::Regex::new(r#"(?i)<video\b[^>]*>"#).unwrap(), regex::Regex::new(r#"(?i)\ssrc\s*=\s*["']([^"']+)["']"#).unwrap())
    });
    if posteres.is_empty() || !html.contains("<video") && !html.contains("<VIDEO") {
        return html.to_string();
    }
    re.replace_all(html, |c: &regex::Captures| {
        let t = &c[0];
        let bajo = t.to_ascii_lowercase();
        let p = (!bajo.contains(" poster="))
            .then(|| src.captures(t))
            .flatten()
            .and_then(|m| ruta_de_video(cfg, nombre, pagina, &m[1].replace("&amp;", "&")))
            .and_then(|r| posteres.get(&r));
        match p {
            // playsinline: en el iPhone se reproduce en la página, no a pantalla completa
            Some(i) => format!("<video poster=\"{}\"{}{}", crate::render::escape(&i.url), if bajo.contains("playsinline") { "" } else { " playsinline" }, &t[6..]),
            None => t.to_string(),
        }
    })
    .into_owned()
}

impl Blog {
    /// La página con sus etiquetas (si no está vacía y no las tiene ya). Hay plantillas de MT sin
    /// <html> ni <head>: en ellas van al principio, que el navegador también toma como cabecera.
    pub fn en_pagina(&self, ruta: &str, html: &str) -> String {
        let html = &con_posteres(&self.cfg, &self.nombre, ruta, html, &self.posteres);
        let bajo = html.to_ascii_lowercase();
        if bajo.contains("property=\"og:") || bajo.contains("property='og:") || html.trim().is_empty() {
            return html.to_string();
        }
        let canonica = match ruta.strip_suffix("index.html") {
            Some(d) if d.ends_with('/') => d,
            _ => ruta,
        };
        let url = format!("{}{canonica}", self.url);
        let sitio = sin_html(&self.titulo);
        let sitio = if sitio.trim().is_empty() { "zonalibre".to_string() } else { sitio };
        let desc_pagina = meta_description(html).filter(|d| !d.trim().is_empty());
        let tags = match self.entradas.get(ruta) {
            Some(e) => etiquetas(&Pagina {
                titulo: &sin_html(&e.titulo),
                descripcion: desc_pagina.as_deref().unwrap_or(&e.resumen),
                url: &url,
                articulo: true,
                sitio: &sitio,
                imagen: e.imagen.as_ref().unwrap_or(&self.imagen),
                publicada: e.publicada.as_deref(),
            }),
            None => {
                let titulo = titulo_de(html).filter(|t| !t.trim().is_empty()).unwrap_or_else(|| sitio.clone());
                let desc = desc_pagina.unwrap_or_else(|| sin_html(&self.descripcion));
                etiquetas(&Pagina { titulo: &titulo, descripcion: &desc, url: &url, articulo: false, sitio: &sitio, imagen: &self.imagen, publicada: None })
            }
        };
        meter_en_head(html, &tags)
    }
}

pub struct Pagina<'a> {
    pub titulo: &'a str,
    pub descripcion: &'a str,
    pub url: &'a str,
    /// og:type article (entrada) o website
    pub articulo: bool,
    pub sitio: &'a str,
    pub imagen: &'a Imagen,
    pub publicada: Option<&'a str>,
}

/// Las etiquetas, una por línea (textos sin escapar: se escapan aquí)
pub fn etiquetas(p: &Pagina) -> String {
    let mut s = String::new();
    let mut prop = |k: &str, v: &str| s.push_str(&format!("<meta property=\"{k}\" content=\"{}\">\n", escape(v)));
    prop("og:title", p.titulo);
    if !p.descripcion.is_empty() {
        prop("og:description", p.descripcion);
    }
    prop("og:url", p.url);
    prop("og:type", if p.articulo { "article" } else { "website" });
    prop("og:site_name", p.sitio);
    prop("og:locale", "es_ES");
    prop("og:image", &p.imagen.url);
    if let Some((w, h)) = p.imagen.tam {
        prop("og:image:width", &w.to_string());
        prop("og:image:height", &h.to_string());
    }
    prop("og:image:alt", if p.imagen.alt.trim().is_empty() { p.titulo } else { &p.imagen.alt });
    if let Some(f) = p.publicada.filter(|_| p.articulo) {
        prop("article:published_time", f);
    }
    s.push_str("<meta name=\"twitter:card\" content=\"summary_large_image\">\n");
    s
}

/// Mete `tags` al final del <head> (o tras <html>, o al principio)
pub fn meter_en_head(html: &str, tags: &str) -> String {
    let bajo = html.to_ascii_lowercase();
    let fin_de = |abre: &str| bajo.find(abre).and_then(|i| bajo[i..].find('>').map(|j| i + j + 1));
    let p = bajo.find("</head").or_else(|| fin_de("<head")).or_else(|| fin_de("<html"));
    match p {
        Some(p) => {
            let salto = if html[..p].ends_with('\n') { "" } else { "\n" };
            format!("{}{salto}{tags}{}", &html[..p], &html[p..])
        }
        None => format!("{tags}{html}"),
    }
}

/// Texto plano de un trozo de HTML (sin etiquetas ni entidades, espacios juntos)
fn sin_html(s: &str) -> String {
    crate::generator::sin_entidades(&crate::render::sin_etiquetas(s)).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// El <title> de la página, en texto plano
fn titulo_de(html: &str) -> Option<String> {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"(?is)<title\b[^>]*>(.*?)</title").unwrap());
    re.captures(html).map(|c| sin_html(&c[1]))
}

/// El content de <meta name="description">, en texto plano
fn meta_description(html: &str) -> Option<String> {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(r#"(?is)<meta\b[^>]*?\bname\s*=\s*["']?description["']?[^>]*?\bcontent\s*=\s*(?:"([^"]*)"|'([^']*)')|<meta\b[^>]*?\bcontent\s*=\s*(?:"([^"]*)"|'([^']*)')[^>]*?\bname\s*=\s*["']?description\b"#).unwrap()
    });
    let c = re.captures(html)?;
    let v = c.get(1).or(c.get(2)).or(c.get(3)).or(c.get(4))?.as_str();
    Some(sin_html(v))
}

/// Todas las imágenes de una entrada, en orden: (src, alt). Como `generator::primera_imagen`:
/// imágenes, vídeos subidos (se descartan luego) y vídeos de YouTube (su miniatura).
pub fn imagenes(html: &str) -> Vec<(String, String)> {
    static RE: OnceLock<(regex::Regex, regex::Regex)> = OnceLock::new();
    let (re, alt) = RE.get_or_init(|| {
        (
            regex::Regex::new(r#"(?i)<(?:img|video)\b[^>]*?\ssrc\s*=\s*["']([^"']+)["'][^>]*>|<iframe\b[^>]*?\ssrc\s*=\s*["'](?:https?:)?//(?:www\.)?youtube(?:-nocookie)?\.com/embed/([A-Za-z0-9_-]{6,20})"#).unwrap(),
            regex::Regex::new(r#"(?i)\salt\s*=\s*(?:"([^"]*)"|'([^']*)')"#).unwrap(),
        )
    });
    let mut out = Vec::new();
    for c in re.captures_iter(html) {
        if let Some(id) = c.get(2) {
            out.push((format!("https://i.ytimg.com/vi/{}/hqdefault.jpg", id.as_str()), String::new()));
            continue;
        }
        let src = c[1].replace("&amp;", "&");
        if src.starts_with("data:") {
            continue;
        }
        let a = alt.captures(&c[0]).and_then(|a| a.get(1).or(a.get(2))).map(|a| sin_html(a.as_str())).unwrap_or_default();
        out.push((src, a));
    }
    out
}

/// De dónde sale una imagen de una entrada
#[derive(Debug, PartialEq)]
pub enum Origen {
    /// fichero del propio blog (o de www antiguo): ruta en el servidor (con / al principio) y
    /// `www`: si es de la web de zonalibre y no del blog
    Local { ruta: String, www: bool },
    /// imagen de otra web (https), se enlaza tal cual
    Fuera(String),
    /// imagen ya preparada (el póster de un vídeo)
    Hecha(Imagen),
}

/// Dónde está la imagen `src` de una página de `pagina` (ruta en el blog) del blog `nombre`.
/// None: no sirve (vídeo, http de otra web, ruta rara...).
pub fn origen(cfg: &Config, nombre: &str, pagina: &str, src: &str) -> Option<Origen> {
    if crate::generator::es_video(src) {
        return None;
    }
    origen_de(cfg, nombre, pagina, src)
}

/// Como `origen`, pero también para vídeos
fn origen_de(cfg: &Config, nombre: &str, pagina: &str, src: &str) -> Option<Origen> {
    let src = src.trim();
    if src.is_empty() {
        return None;
    }
    let src = src.split(['#', '?']).next().unwrap_or("");
    let src = if src.starts_with("//") { format!("https:{src}") } else { src.to_string() };
    let dominio = cfg.base_domain.to_ascii_lowercase();
    let (ruta, www) = if let Some((esquema, resto)) = src.split_once("://") {
        if !esquema.eq_ignore_ascii_case("http") && !esquema.eq_ignore_ascii_case("https") {
            return None;
        }
        let (host, ruta) = resto.split_once('/').map(|(h, r)| (h, format!("/{r}"))).unwrap_or((resto, "/".into()));
        let host = host.to_ascii_lowercase();
        let blog = format!("{}.{dominio}", nombre.to_ascii_lowercase());
        if host == blog {
            (ruta, false)
        } else if host == dominio || host == format!("www.{dominio}") {
            // blogs antiguos: www.zonalibre.org/blog/<nombre>/...
            let pre = format!("/blog/{}/", nombre.to_ascii_lowercase());
            match ruta.to_ascii_lowercase().starts_with(&pre) {
                true => (ruta[pre.len() - 1..].to_string(), false),
                false => (ruta, true),
            }
        } else if host.ends_with(&format!(".{dominio}")) {
            // otro blog de zonalibre: ya va por https
            return Some(Origen::Fuera(format!("https://{host}{ruta}")));
        } else if esquema.eq_ignore_ascii_case("https") {
            return Some(Origen::Fuera(src));
        } else {
            return None;
        }
    } else if src.split('/').next().unwrap_or("").contains(':') {
        // javascript:, mailto:...
        return None;
    } else if src.starts_with('/') {
        (src, false)
    } else {
        // relativa a la página
        let dir = pagina.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
        (format!("{dir}/{src}"), false)
    };
    let ruta = normalizar(&decodificar(&ruta))?;
    Some(Origen::Local { ruta, www })
}

/// /a/./b/../c → /a/c; None si se sale de la raíz o tiene algo raro
fn normalizar(ruta: &str) -> Option<String> {
    let mut partes: Vec<&str> = Vec::new();
    for p in ruta.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                partes.pop()?;
            }
            p if p.contains('\\') || p.contains('\0') => return None,
            p => partes.push(p),
        }
    }
    (!partes.is_empty()).then(|| format!("/{}", partes.join("/")))
}

fn decodificar(s: &str) -> String {
    let b = s.as_bytes();
    let mut o = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 3 <= b.len() {
            if let Some(v) = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                o.push(v);
                i += 3;
                continue;
            }
        }
        o.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&o).into_owned()
}

/// Ruta (dentro del blog) de la copia para compartir de una imagen: /compartir/<ruta>.jpg
/// (foto.png → foto-png.jpg; las de www, en /compartir/www/...)
pub fn ruta_copia(ruta: &str, www: bool) -> String {
    let r = ruta.trim_start_matches('/');
    let (tallo, ext) = match r.rsplit_once('.') {
        Some((t, e)) if !e.contains('/') => (t, e.to_ascii_lowercase()),
        _ => (r, String::new()),
    };
    let nombre = if ext == "jpg" || ext == "jpeg" || ext.is_empty() { format!("{tallo}.jpg") } else { format!("{tallo}-{ext}.jpg") };
    format!("/{CARPETA}/{}{nombre}", if www { "www/" } else { "" })
}

/// El fichero de una ruta local, si existe: en las imágenes subidas, en la carpeta ya generada
/// del blog o en la copia antigua (del blog o de www)
pub fn fichero_local(cfg: &Config, nombre: &str, ruta: &str, www: bool) -> Option<PathBuf> {
    let rel = Path::new(ruta.trim_start_matches('/'));
    if rel.as_os_str().is_empty() || rel.components().any(|c| !matches!(c, Component::Normal(_))) {
        return None;
    }
    let raices: Vec<PathBuf> = if www {
        let html = cfg.legacy_blogs_dir.parent();
        // www.zonalibre.org/~usuario/... era la carpeta personal: <zonalibre>/home/<usuario>/public_html
        // (la raíz de www es <zonalibre>/produccion/www/html)
        let mut partes = rel.components();
        let personal = match (partes.next().and_then(|c| c.as_os_str().to_str()).and_then(|u| u.strip_prefix('~')), html.and_then(|h| h.ancestors().nth(3))) {
            (Some(u), Some(zl)) if !u.is_empty() => Some(zl.join("home").join(u).join("public_html").join(partes.as_path())),
            _ => None,
        };
        if let Some(f) = personal {
            return f.is_file().then_some(f);
        }
        html.map(|p| vec![p.to_path_buf()]).unwrap_or_default()
    } else {
        vec![cfg.uploads_dir.join(nombre), cfg.sites_dir.join(nombre), cfg.legacy_blogs_dir.join(nombre)]
    };
    raices.into_iter().map(|r| r.join(rel)).find(|f| f.is_file())
}

/// Si una imagen de w×h sirve para compartir (no es un icono, un píxel ni un banner)
pub fn sirve(w: u32, h: u32) -> bool {
    let (corto, largo) = (w.min(h), w.max(h));
    corto >= MIN_UTIL && largo <= corto * MAX_PROPORCION
}

/// El tamaño al que se agranda una imagen pequeña que sirve: lado corto ≥ 200 y ancho ≥ 600
/// (si cabe), sin pasar de 1200 de lado. None si no hace falta (o no sirve).
pub fn agrandar_a(w: u32, h: u32) -> Option<(u32, u32)> {
    if !sirve(w, h) {
        return None;
    }
    let (wf, hf) = (w as f64, h as f64);
    let f = (MIN_LADO as f64 / wf.min(hf)).max(ANCHO_BUENO as f64 / wf).min(MAX_LADO as f64 / wf.max(hf));
    // un 2 %: que el redondeo no haga rehacer la copia en cada regeneración
    (f > 1.02).then(|| (((wf * f).round() as u32).min(MAX_LADO), ((hf * f).round() as u32).min(MAX_LADO)))
}

/// Hace (si no está ya, o la original es más nueva) la copia reducida de `origen` en `destino`
/// y devuelve su tamaño. Error si no es una imagen que se pueda leer.
pub fn copia_reducida(origen: &Path, destino: &Path) -> Result<(u32, u32)> {
    let fecha = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    if let (Some(d), Some(o)) = (fecha(destino), fecha(origen)) {
        if d >= o {
            if let Ok(t) = image::image_dimensions(destino) {
                // las copias de antes de agrandar las pequeñas se rehacen (solo esas: si la
                // original es más grande, la copia ya es una reducción)
                let vieja = agrandar_a(t.0, t.1).is_some() && image::image_dimensions(origen).is_ok_and(|(ow, oh)| ow <= t.0 && oh <= t.1);
                if !vieja {
                    return Ok(t);
                }
            }
        }
    }
    let datos = std::fs::read(origen).with_context(|| format!("leyendo {}", origen.display()))?;
    if datos.len() > 40 * 1024 * 1024 {
        bail!("imagen demasiado grande");
    }
    let (bytes, w, h) = reducir(&datos)?;
    if let Some(d) = destino.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = destino.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&tmp, &bytes)?;
    std::fs::rename(&tmp, destino)?;
    Ok((w, h))
}

/// JPEG de calidad media, de 1200 px de lado como mucho y menos de 300 KB (las pequeñas que
/// sirven, agrandadas: ver `agrandar_a`)
pub fn reducir(datos: &[u8]) -> Result<(Vec<u8>, u32, u32)> {
    let mut reader = ImageReader::new(std::io::Cursor::new(datos)).with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(12_000);
    limits.max_image_height = Some(12_000);
    // poca memoria: al regenerar todos los blogs se reducen varias a la vez junto al servidor
    limits.max_alloc = Some(160 * 1024 * 1024);
    reader.limits(limits);
    let img = reader.decode().context("imagen que no se puede leer")?;
    // transparencias sobre blanco
    let img = if img.color().has_alpha() {
        let mut fondo = image::RgbaImage::from_pixel(img.width(), img.height(), image::Rgba([255, 255, 255, 255]));
        image::imageops::overlay(&mut fondo, &img.to_rgba8(), 0, 0);
        DynamicImage::ImageRgba8(fondo)
    } else {
        img
    };
    let img = match agrandar_a(img.width(), img.height()) {
        Some((w, h)) => img.resize_exact(w, h, image::imageops::FilterType::Lanczos3),
        None => img,
    };
    let mut lado = MAX_LADO;
    loop {
        let r = if img.width() > lado || img.height() > lado { img.resize(lado, lado, image::imageops::FilterType::Lanczos3) } else { img.clone() };
        let rgb = DynamicImage::ImageRgb8(r.to_rgb8());
        for calidad in [75u8, 60, 45] {
            let mut out = std::io::Cursor::new(Vec::new());
            rgb.write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, calidad))?;
            let out = out.into_inner();
            if out.len() < MAX_BYTES {
                return Ok((out, rgb.width(), rgb.height()));
            }
        }
        if lado <= 400 {
            bail!("no baja de 300 KB");
        }
        lado = lado * 3 / 4;
    }
}

/// La imagen de la tarjeta de una entrada (portada y categorías) a partir de su primera imagen
/// (`src`, tal como va en la entrada). None: la tarjeta va sin imagen, porque el fichero no está,
/// no se puede leer (HEIC, roto...) o es de otra web por http.
/// Las fotos del blog van en la copia reducida de /compartir (la misma que para compartir): las
/// originales de un móvil tienen 12 megapíxeles y Safari en iOS se queda sin memoria al
/// pintar varias en la misma página y las enseña rotas, con un «?».
/// Los GIF (animados) se dejan como están; los vídeos del blog van con su póster (si no lo
/// tienen, sin imagen: Safari en iOS los pinta negros). Devuelve la URL y si es de un vídeo.
/// Trabajo de disco y CPU: spawn_blocking.
/// Devuelve (url, es el póster de un vídeo, estilo del <img>). Las franjas negras de los bordes
/// se quitan recortando la imagen en el servidor (ver `sin_franjas`); solo los GIF llevan
/// estilo, para dejarlas fuera de la caja sin perder la animación ("" si no tienen).
pub fn tarjeta(cfg: &Config, nombre: &str, pagina: &str, src: &str, posteres: &Posteres) -> Option<(String, bool, String)> {
    let raiz = cfg.uploads_dir.join(nombre);
    if crate::generator::es_video(src) {
        let r = ruta_de_video(cfg, nombre, pagina, src)?;
        let i = posteres.get(&r)?;
        let f = raiz.join(crate::poster::ruta(&r).trim_start_matches('/'));
        return Some((sin_franjas(&f, i.url.clone()), true, String::new()));
    }
    let (url, fichero) = tarjeta_imagen(cfg, nombre, pagina, src)?;
    Some(match fichero {
        // GIF: tal cual, con estilo
        Some((f, a)) if f != a => { let e = estilo_sin_franjas(&f, &a); (url, false, e) }
        Some((f, _)) => (sin_franjas(&f, url), false, String::new()),
        None => (url, false, String::new()),
    })
}

/// Franjas negras en los bordes de una imagen (la barra de abajo de una escena de un juego, el
/// «letterbox» de un vídeo...): en la tarjeta se recorta lo que es imagen, que llena la caja.
/// Devuelve (ancho, alto, x, y, ancho y alto de lo que queda) si hay franjas.
pub fn franjas(img: &DynamicImage) -> Option<(u32, u32, u32, u32, u32, u32)> {
    let rgb = img.to_rgb8();
    let (w, h) = rgb.dimensions();
    if w < 16 || h < 16 {
        return None;
    }
    let negro = |x: u32, y: u32| rgb.get_pixel(x, y).0.iter().all(|&c| c <= 24);
    // casi todo negro (deja pasar algún píxel suelto: un cursor, ruido de JPEG)
    let fila = |y: u32, x0: u32, x1: u32| (x0..x1).filter(|&x| !negro(x, y)).count() as u32 <= (x1 - x0) / 200;
    let columna = |x: u32, y0: u32, y1: u32| (y0..y1).filter(|&y| !negro(x, y)).count() as u32 <= (y1 - y0) / 200;
    let mut arriba = 0;
    while arriba < h && fila(arriba, 0, w) {
        arriba += 1;
    }
    let mut abajo = h;
    while abajo > arriba && fila(abajo - 1, 0, w) {
        abajo -= 1;
    }
    if abajo - arriba < h * 2 / 5 {
        // una foto de noche o un fundido: se deja
        return None;
    }
    let mut izq = 0;
    while izq < w && columna(izq, arriba, abajo) {
        izq += 1;
    }
    let mut der = w;
    while der > izq && columna(der - 1, arriba, abajo) {
        der -= 1;
    }
    if der - izq < w * 2 / 5 {
        return None;
    }
    // franjas de menos del 2 % no se notan
    let (minh, minw) = (h / 50, w / 50);
    let y0 = if arriba > minh { arriba } else { 0 };
    let y1 = if h - abajo > minh { abajo } else { h };
    let x0 = if izq > minw { izq } else { 0 };
    let x1 = if w - der > minw { der } else { w };
    if (x0, y0, x1, y1) == (0, 0, w, h) {
        return None;
    }
    Some((w, h, x0, y0, x1 - x0, y1 - y0))
}

/// Lo que se ve de las franjas de `f` (apuntado en <junto>.franjas, en /compartir, para no leer
/// la imagen en cada regeneración): (ancho, alto, x, y, ancho y alto de lo que queda), o None.
fn franjas_de(f: &Path, junto: &Path) -> Option<(u32, u32, u32, u32, u32, u32)> {
    let apunte = junto.with_extension("franjas");
    let fi = fecha(f)?;
    let leido = if fecha(&apunte).is_some_and(|a| a >= fi) { std::fs::read_to_string(&apunte).ok() } else { None };
    let texto = match leido {
        Some(t) => t,
        None => {
            let t = match leer_imagen(f).as_ref().and_then(franjas) {
                Some((w, h, x, y, cw, ch)) => format!("{w} {h} {x} {y} {cw} {ch}"),
                None => "-".to_string(),
            };
            if let Some(d) = apunte.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = std::fs::write(&apunte, &t);
            t
        }
    };
    let n: Vec<u32> = texto.split_whitespace().filter_map(|x| x.parse().ok()).collect();
    match n[..] {
        [w, h, x, y, cw, ch] if cw > 0 && ch > 0 => Some((w, h, x, y, cw, ch)),
        _ => None,
    }
}

fn fecha(p: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

fn leer_imagen(f: &Path) -> Option<DynamicImage> {
    std::fs::metadata(f).ok().filter(|m| m.len() <= 20 * 1024 * 1024)?;
    let mut reader = ImageReader::open(f).ok()?.with_guessed_format().ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(4000);
    limits.max_image_height = Some(4000);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().ok()
}

/// La imagen de la tarjeta sin las franjas negras de los bordes, recortada en el servidor
/// (<copia>-tarjeta.jpg, junto a la copia `f` de /compartir) y su URL (la de `url` con
/// -tarjeta.jpg). Si no tiene franjas o no se puede recortar, la de siempre. Antes se recortaba
/// con CSS (unidades cqw/cqh y la imagen en position:absolute), y Safari dejaba esas tarjetas
/// en gris.
fn sin_franjas(f: &Path, url: String) -> String {
    let Some((tallo, Some(nombre))) = url.strip_suffix(".jpg").map(|t| (t, f.file_stem().and_then(|n| n.to_str()))) else { return url };
    let Some((_, _, x, y, cw, ch)) = franjas_de(f, f) else { return url };
    let recorte = f.with_file_name(format!("{nombre}-tarjeta.jpg"));
    let nueva = format!("{tallo}-tarjeta.jpg");
    if fecha(&recorte).is_some_and(|r| fecha(f).is_some_and(|o| r >= o)) {
        return nueva;
    }
    let hecho = leer_imagen(f).and_then(|img| {
        let rgb = DynamicImage::ImageRgb8(img.crop_imm(x, y, cw, ch).to_rgb8());
        let mut out = std::io::Cursor::new(Vec::new());
        rgb.write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80)).ok()?;
        let tmp = recorte.with_extension(format!("tmp{}", std::process::id()));
        std::fs::write(&tmp, out.into_inner()).ok()?;
        std::fs::rename(&tmp, &recorte).ok()
    });
    if hecho.is_some() { nueva } else { url }
}

/// El estilo del <img> de la tarjeta para que lo que no es franja la cubra centrado: "" si no
/// hay franjas. Solo para los GIF, que no se pueden recortar sin perder la animación. Sin
/// unidades de contenedor ni anchos calculados: min-width/min-height en % de la caja (con
/// width y height auto, el navegador mantiene la proporción y toma el mayor) y centrado con
/// translate en % de la propia imagen. Así la imagen tiene tamaño antes de cargar.
fn estilo_sin_franjas(f: &Path, junto: &Path) -> String {
    match franjas_de(f, junto) {
        Some((w, h, x, y, cw, ch)) => estilo_recorte(w as f64, h as f64, x as f64, y as f64, cw as f64, ch as f64),
        None => String::new(),
    }
}

/// Tamaño y posición de una imagen w×h para que su trozo (x, y, cw, ch) cubra la caja de la
/// tarjeta (sea cual sea su forma: 16/9, 4/3...), centrado
pub fn estilo_recorte(w: f64, h: f64, x: f64, y: f64, cw: f64, ch: f64) -> String {
    let (a, b) = (100.0 * w / cw, 100.0 * h / ch);
    let cx = 100.0 * (x + cw / 2.0) / w;
    let cy = 100.0 * (y + ch / 2.0) / h;
    format!("position:absolute;max-width:none;max-height:none;width:auto;height:auto;min-width:{a:.3}%;min-height:{b:.3}%;left:50%;top:50%;transform:translate(-{cx:.3}%,-{cy:.3}%)")
}

/// (url de la tarjeta, y si es de aquí: el fichero que se enseña y el que da nombre a su apunte
/// de franjas, en /compartir)
fn tarjeta_imagen(cfg: &Config, nombre: &str, pagina: &str, src: &str) -> Option<(String, Option<(PathBuf, PathBuf)>)> {
    match origen_de(cfg, nombre, pagina, src) {
        // de otra web por http: casi todas muertas (y el blog pide https); solo las de sitios
        // que se sabe que también van por https
        None => {
            let resto = src.trim().strip_prefix("http://")?;
            let host = resto.split(['/', '?', '#']).next().unwrap_or("").to_ascii_lowercase();
            let vale = [".ggpht.com", ".googleusercontent.com", ".flickr.com", ".staticflickr.com"].iter().any(|d| host.ends_with(d)) || host == "imgs.xkcd.com";
            vale.then(|| (format!("https://{resto}"), None))
        }
        Some(Origen::Hecha(i)) => Some((i.url, None)),
        Some(Origen::Fuera(url)) => {
            // de otro blog de zonalibre: se mira si está
            let dominio = format!(".{}", cfg.base_domain.to_ascii_lowercase());
            let resto = url.strip_prefix("https://").unwrap_or("");
            let (host, ruta) = resto.split_once('/').unwrap_or((resto, ""));
            match host.strip_suffix(dominio.as_str()) {
                Some(otro) if !otro.is_empty() && !otro.contains('.') && otro != "www" => {
                    fichero_local(cfg, otro, &decodificar(&format!("/{ruta}")), false).map(|_| (url, None))
                }
                _ => Some((url, None)),
            }
        }
        Some(Origen::Local { ruta, www }) => {
            let f = fichero_local(cfg, nombre, &ruta, www)?;
            let ext = ruta.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
            if ext == "svg" {
                return Some((src.trim().to_string(), None));
            }
            let copia = ruta_copia(&ruta, www);
            let destino = cfg.uploads_dir.join(nombre).join(copia.trim_start_matches('/'));
            if ext == "gif" {
                // tal cual (se mueve); lo de las franjas, apuntado junto a su copia
                return Some((src.trim().to_string(), Some((f, destino))));
            }
            match copia_reducida(&f, &destino) {
                Ok(_) => Some((format!("{}{}", cfg.blog_url(nombre), en_url(&copia)), Some((destino.clone(), destino)))),
                Err(e) => {
                    tracing::debug!("blog {nombre}: tarjeta sin imagen ({ruta}): {e:#}");
                    None
                }
            }
        }
    }
}

/// Lo que hace falta para la imagen de una entrada (se resuelve aparte: lee y escribe ficheros)
pub struct Pedido {
    /// clave (ruta de la entrada, o "" para la cabecera del blog)
    pub clave: String,
    /// candidatas, en orden: (origen, alt)
    pub candidatas: Vec<(Origen, String)>,
}

/// Elige la imagen de cada pedido: la primera candidata que sirva. Las locales se reducen
/// (copia en <uploads_dir>/<blog>/compartir/..., que se publica con las imágenes subidas del blog).
/// Trabajo de disco y CPU: llamarlo con spawn_blocking.
pub fn resolver(cfg: &Config, nombre: &str, pedidos: Vec<Pedido>) -> HashMap<String, Imagen> {
    let blog_url = cfg.blog_url(nombre);
    let cache = cfg.uploads_dir.join(nombre);
    let mut hechas: HashMap<String, Option<(u32, u32)>> = HashMap::new();
    let mut out = HashMap::new();
    for p in pedidos {
        for (o, alt) in p.candidatas.into_iter().take(MAX_CANDIDATAS) {
            let img = match o {
                Origen::Hecha(mut i) => {
                    i.alt = alt;
                    i.tam.filter(|&(w, h)| w >= MIN_LADO && h >= MIN_LADO).map(|_| i)
                }
                Origen::Fuera(url) => {
                    let tam = url.starts_with("https://i.ytimg.com/").then_some((480, 360));
                    Some(Imagen { url, tam, alt })
                }
                Origen::Local { ruta, www } => {
                    let copia = ruta_copia(&ruta, www);
                    let tam = *hechas.entry(copia.clone()).or_insert_with(|| {
                        let f = fichero_local(cfg, nombre, &ruta, www)?;
                        match copia_reducida(&f, &cache.join(copia.trim_start_matches('/'))) {
                            Ok(t) => Some(t),
                            Err(e) => {
                                tracing::debug!("blog {nombre}: sin copia para compartir de {ruta}: {e:#}");
                                None
                            }
                        }
                    });
                    tam.filter(|&(w, h)| sirve(w, h)).map(|t| Imagen { url: format!("{blog_url}{copia}"), tam: Some(t), alt })
                }
            };
            if let Some(i) = img {
                out.insert(p.clave.clone(), i);
                break;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> Config {
        let mut c = Config::from_env();
        c.scheme = "https".into();
        c.base_domain = "zonalibre.org".into();
        c
    }

    #[test]
    fn origenes() {
        let c = cfg();
        let l = |r: &str, www| Some(Origen::Local { ruta: r.into(), www });
        assert_eq!(origen(&c, "roge", "/2026/11/a.html", "/imagenes/2026/11/a.jpg"), l("/imagenes/2026/11/a.jpg", false));
        assert_eq!(origen(&c, "roge", "/2026/11/a.html", "https://roge.zonalibre.org/imagenes/x%20y.jpg?v=2"), l("/imagenes/x y.jpg", false));
        assert_eq!(origen(&c, "Roge", "/2026/11/a.html", "http://www.zonalibre.org/blog/roge/archives/f.gif"), l("/archives/f.gif", false));
        assert_eq!(origen(&c, "roge", "/2026/11/a.html", "http://www.zonalibre.org/img/x.jpg"), l("/img/x.jpg", true));
        assert_eq!(origen(&c, "roge", "/archives/000123.html", "fotos/a.jpg"), l("/archives/fotos/a.jpg", false));
        assert_eq!(origen(&c, "roge", "/archives/000123.html", "../a.jpg"), l("/a.jpg", false));
        assert_eq!(origen(&c, "roge", "/a.html", "../../etc/passwd"), None);
        assert_eq!(origen(&c, "roge", "/a.html", "http://otra.com/a.jpg"), None);
        assert_eq!(origen(&c, "roge", "/a.html", "https://otra.com/a.jpg"), Some(Origen::Fuera("https://otra.com/a.jpg".into())));
        assert_eq!(origen(&c, "roge", "/a.html", "http://kungfulife.zonalibre.org/a.jpg"), Some(Origen::Fuera("https://kungfulife.zonalibre.org/a.jpg".into())));
        assert_eq!(origen(&c, "roge", "/a.html", "//otra.com/a.jpg"), Some(Origen::Fuera("https://otra.com/a.jpg".into())));
        assert_eq!(origen(&c, "roge", "/a.html", "/imagenes/v.mp4#t=0.001"), None);
        assert_eq!(origen(&c, "roge", "/a.html", "javascript:alert(1)"), None);
    }

    #[test]
    fn rutas_de_las_copias() {
        assert_eq!(ruta_copia("/imagenes/2026/11/a.jpg", false), "/compartir/imagenes/2026/11/a.jpg");
        assert_eq!(ruta_copia("/imagenes/2026/11/a.PNG", false), "/compartir/imagenes/2026/11/a-png.jpg");
        assert_eq!(ruta_copia("/img/a.gif", true), "/compartir/www/img/a-gif.jpg");
    }

    #[test]
    fn imagenes_de_una_entrada() {
        let i = imagenes(r#"<p>x</p><img src="data:image/png;base64,xx"><img alt="Un &amp; gato" src="/a.jpg"><iframe src="https://www.youtube.com/embed/gLQnHg616Qc"></iframe>"#);
        assert_eq!(i, vec![("/a.jpg".into(), "Un & gato".into()), ("https://i.ytimg.com/vi/gLQnHg616Qc/hqdefault.jpg".into(), String::new())]);
    }

    #[test]
    fn reduce_las_grandes_a_jpeg_ligero() {
        // ruido: lo peor para el JPEG
        let mut img = image::RgbImage::new(3000, 2000);
        let mut x: u32 = 12345;
        for p in img.pixels_mut() {
            x = x.wrapping_mul(1103515245).wrapping_add(12345);
            *p = image::Rgb([(x >> 16) as u8, (x >> 8) as u8, x as u8]);
        }
        let mut png = std::io::Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(img).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let (bytes, w, h) = reducir(&png.into_inner()).unwrap();
        assert!(bytes.len() < MAX_BYTES, "{}", bytes.len());
        assert!(w <= 1200 && h <= 1200 && w * 2 == h * 3, "{w}x{h}");
        assert_eq!(image::guess_format(&bytes).unwrap(), image::ImageFormat::Jpeg);
    }

    #[test]
    fn copia_en_cache_y_eleccion() {
        let dir = std::env::temp_dir().join(format!("zl-og-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut c = cfg();
        c.uploads_dir = dir.join("uploads");
        c.sites_dir = dir.join("sites");
        c.legacy_blogs_dir = dir.join("antiguo/blog");
        let sube = |rel: &str, w: u32, h: u32| {
            let f = c.uploads_dir.join("b").join(rel);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            DynamicImage::new_rgba8(w, h).save(&f).unwrap();
        };
        sube("imagenes/icono.png", 32, 32);
        sube("imagenes/foto.png", 1600, 900);
        let l = |r: &str| (Origen::Local { ruta: r.into(), www: false }, String::new());
        let pedidos = vec![
            Pedido { clave: "/a.html".into(), candidatas: vec![l("/no-existe.jpg"), l("/imagenes/icono.png"), l("/imagenes/foto.png")] },
            Pedido { clave: "/b.html".into(), candidatas: vec![l("/imagenes/icono.png")] },
        ];
        let r = resolver(&c, "b", pedidos);
        let a = &r["/a.html"];
        assert_eq!(a.url, "https://b.zonalibre.org/compartir/imagenes/foto-png.jpg");
        assert_eq!(a.tam, Some((1200, 675)));
        assert!(c.uploads_dir.join("b/compartir/imagenes/foto-png.jpg").is_file());
        assert!(!r.contains_key("/b.html"), "un icono no vale");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn agranda_las_pequenas_y_descarta_iconos() {
        // 512×192 (el GIF de «Hasta aquí»): sirve, se agranda a 600×225 (lado corto ≥ 200, ancho ≥ 600)
        assert!(sirve(512, 192));
        assert_eq!(agrandar_a(512, 192), Some((600, 225)));
        let mut gif = std::io::Cursor::new(Vec::new());
        DynamicImage::new_rgb8(512, 192).write_to(&mut gif, image::ImageFormat::Gif).unwrap();
        let (bytes, w, h) = reducir(&gif.into_inner()).unwrap();
        assert_eq!((w, h), (600, 225));
        assert!(bytes.len() < MAX_BYTES);
        assert_eq!(agrandar_a(w, h), None, "la copia agrandada ya no se rehace");
        // las que ya valen, igual
        assert_eq!(agrandar_a(1200, 675), None);
        assert_eq!(agrandar_a(800, 600), None);
        // alta y estrecha: hasta 1200 de alto como mucho
        assert_eq!(agrandar_a(150, 600), Some((300, 1200)));
        // píxel de seguimiento, iconos, emojis y banners: fuera
        for (w, h) in [(1, 1), (32, 32), (16, 16), (88, 31), (468, 60), (99, 400), (900, 200)] {
            assert!(!sirve(w, h), "{w}x{h}");
            assert_eq!(agrandar_a(w, h), None);
        }
        let mut px = std::io::Cursor::new(Vec::new());
        DynamicImage::new_rgb8(1, 1).write_to(&mut px, image::ImageFormat::Gif).unwrap();
        let (_, w, h) = reducir(&px.into_inner()).unwrap();
        assert_eq!((w, h), (1, 1));
        assert!(!sirve(w, h));
    }

    #[test]
    fn pequena_agrandada_en_la_eleccion() {
        let dir = std::env::temp_dir().join(format!("zl-og-peq-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut c = cfg();
        c.uploads_dir = dir.join("uploads");
        c.sites_dir = dir.join("sites");
        c.legacy_blogs_dir = dir.join("antiguo/blog");
        let raiz = c.uploads_dir.join("b");
        std::fs::create_dir_all(raiz.join("imagenes")).unwrap();
        DynamicImage::new_rgb8(512, 192).save(raiz.join("imagenes/hasta-aqui.gif")).unwrap();
        DynamicImage::new_rgb8(1, 1).save(raiz.join("zl-visita.gif")).unwrap();
        // copia de antes del arreglo (sin agrandar, más nueva que la original): se rehace
        std::thread::sleep(std::time::Duration::from_millis(20));
        let vieja = raiz.join("compartir/imagenes/hasta-aqui-gif.jpg");
        std::fs::create_dir_all(vieja.parent().unwrap()).unwrap();
        DynamicImage::new_rgb8(512, 192).save(&vieja).unwrap();
        let l = |r: &str| (Origen::Local { ruta: r.into(), www: false }, String::new());
        let pedidos = vec![
            Pedido { clave: "/a.html".into(), candidatas: vec![l("/zl-visita.gif"), l("/imagenes/hasta-aqui.gif")] },
            Pedido { clave: "/b.html".into(), candidatas: vec![l("/zl-visita.gif")] },
        ];
        let r = resolver(&c, "b", pedidos);
        let a = &r["/a.html"];
        assert_eq!(a.url, "https://b.zonalibre.org/compartir/imagenes/hasta-aqui-gif.jpg");
        assert_eq!(a.tam, Some((600, 225)));
        assert_eq!(image::image_dimensions(&vieja).unwrap(), (600, 225));
        assert!(!r.contains_key("/b.html"), "un píxel no vale");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn imagen_de_la_tarjeta() {
        let dir = std::env::temp_dir().join(format!("zl-tarjeta-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut c = cfg();
        c.uploads_dir = dir.join("uploads");
        c.sites_dir = dir.join("sites");
        c.legacy_blogs_dir = dir.join("zl/produccion/www/html/blog");
        let img = c.uploads_dir.join("b/imagenes/2021/10/x");
        std::fs::create_dir_all(&img).unwrap();
        DynamicImage::new_rgb8(3024, 4032).save(img.join("foto.jpg")).unwrap();
        DynamicImage::new_rgb8(64, 64).save(img.join("baila.gif")).unwrap();
        std::fs::write(img.join("v.mp4"), b"no es un video").unwrap();
        std::fs::write(img.join("rota.jpg"), b"no es una imagen").unwrap();
        let sin = Posteres::new();
        let t = |src: &str| tarjeta(&c, "b", "/2021/10/x.html", src, &sin).map(|(u, v, e)| {
            assert!(!v && e.is_empty());
            u
        });
        // la foto del móvil, en copia reducida
        assert_eq!(t("https://b.zonalibre.org/imagenes/2021/10/x/foto.jpg").as_deref(), Some("https://b.zonalibre.org/compartir/imagenes/2021/10/x/foto.jpg"));
        let (w, h) = image::image_dimensions(c.uploads_dir.join("b/compartir/imagenes/2021/10/x/foto.jpg")).unwrap();
        assert!(w <= 1200 && h <= 1200);
        // GIF y vídeo, tal cual
        assert_eq!(t("/imagenes/2021/10/x/baila.gif").as_deref(), Some("/imagenes/2021/10/x/baila.gif"));
        // vídeo sin póster: sin imagen (nunca negro)
        assert_eq!(t("/imagenes/2021/10/x/v.mp4#t=0.001"), None);
        // con póster: el póster, y se sabe que es un vídeo
        let mut con = Posteres::new();
        con.insert("/imagenes/2021/10/x/v.mp4".into(), Imagen { url: "https://b.zonalibre.org/compartir/imagenes/2021/10/x/v-mp4.jpg".into(), tam: Some((320, 240)), alt: String::new() });
        assert_eq!(
            tarjeta(&c, "b", "/2021/10/x.html", "https://b.zonalibre.org/imagenes/2021/10/x/v.mp4#t=0.001", &con),
            Some(("https://b.zonalibre.org/compartir/imagenes/2021/10/x/v-mp4.jpg".into(), true, String::new()))
        );
        // y la página lleva el póster en su <video> (el de otra web no)
        let h = r#"<p><video style="max-width:100%" preload="metadata" controls src="/imagenes/2021/10/x/v.mp4#t=0.001"></video><video src="https://otra.com/v.mp4"></video><video poster="/ya.jpg" src="/imagenes/2021/10/x/v.mp4"></video></p>"#;
        let h2 = con_posteres(&c, "b", "/2021/10/x.html", h, &con);
        assert!(h2.starts_with(r#"<p><video poster="https://b.zonalibre.org/compartir/imagenes/2021/10/x/v-mp4.jpg" playsinline style="max-width:100%" preload="metadata" controls src="#), "{h2}");
        assert!(h2.contains(r#"<video src="https://otra.com/v.mp4">"#) && h2.contains(r#"<video poster="/ya.jpg" src"#) && h2.matches("poster=").count() == 2, "{h2}");
        // sin imagen que enseñar: ninguna (nunca un icono roto)
        assert_eq!(t("/imagenes/2021/10/x/no-esta.jpg"), None);
        assert_eq!(t("/imagenes/2021/10/x/no-esta.mp4"), None);
        assert_eq!(t("/imagenes/2021/10/x/rota.jpg"), None);
        assert_eq!(t("http://otra.com/a.jpg"), None);
        assert_eq!(t("https://otra.com/a.jpg").as_deref(), Some("https://otra.com/a.jpg"));
        assert_eq!(t("http://lh3.ggpht.com/x/s800/a.JPG").as_deref(), Some("https://lh3.ggpht.com/x/s800/a.JPG"));
        assert_eq!(t("http://static.flickr.com/38/1.jpg?v=0").as_deref(), Some("https://static.flickr.com/38/1.jpg?v=0"));
        // de otro blog de zonalibre: solo si está
        let otro = c.sites_dir.join("otro/fotos");
        std::fs::create_dir_all(&otro).unwrap();
        std::fs::write(otro.join("a.jpg"), b"x").unwrap();
        assert_eq!(t("http://otro.zonalibre.org/fotos/a.jpg").as_deref(), Some("https://otro.zonalibre.org/fotos/a.jpg"));
        assert_eq!(t("http://otro.zonalibre.org/fotos/no.jpg"), None);
        // la carpeta personal de www (~usuario), y lo que no está en www
        let casa = dir.join("zl/home/pepe/public_html/fotos");
        std::fs::create_dir_all(&casa).unwrap();
        DynamicImage::new_rgb8(800, 600).save(casa.join("a b.jpg")).unwrap();
        assert_eq!(t("http://www.zonalibre.org/~pepe/fotos/a%20b.jpg").as_deref(), Some("https://b.zonalibre.org/compartir/www/~pepe/fotos/a%20b.jpg"));
        assert_eq!(t("http://www.zonalibre.org/~pepe/fotos/no.jpg"), None);
        assert_eq!(t("http://www.zonalibre.org/images/no.jpg"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn etiquetas_en_la_pagina() {
        let c = cfg();
        let mut entradas = HashMap::new();
        entradas.insert(
            "/2026/11/a.html".to_string(),
            Entrada { id: 1, titulo: "Hola <b>&amp;</b> \"adiós\"".into(), resumen: "Resumen".into(), publicada: Some("2026-11-30T10:00:00Z".into()), imagen: None },
        );
        let b = Blog { url: "https://roge.zonalibre.org".into(), titulo: "Roge".into(), descripcion: "El blog".into(), imagen: imagen_zl(&c), entradas, posteres: Posteres::new(), cfg: c.clone(), nombre: "roge".into() };
        let html = b.en_pagina("/2026/11/a.html", "<html><head><title>x</title><meta name=\"description\" content=\"Lo de la página\"></head><body></body></html>");
        assert!(html.contains("<meta property=\"og:title\" content=\"Hola &amp; &quot;adiós&quot;\">"), "{html}");
        assert!(html.contains("og:description\" content=\"Lo de la página\""));
        assert!(html.contains("og:type\" content=\"article\""));
        assert!(html.contains("article:published_time\" content=\"2026-11-30T10:00:00Z\""));
        assert!(html.contains("og:image\" content=\"https://www.zonalibre.org/img/compartir.jpg\""));
        assert!(html.contains("og:image:width\" content=\"1200\""));
        assert!(html.contains("twitter:card\" content=\"summary_large_image\""));
        assert!(html.find("og:title").unwrap() < html.find("</head>").unwrap());
        // portada de MT sin <head>: tras <html>; sin description, la del blog; index.html → /
        let html = b.en_pagina("/index.html", "<HTML><TITLE>Mi &amp; blog</TITLE><BODY>x</BODY></HTML>");
        assert!(html.contains("og:url\" content=\"https://roge.zonalibre.org/\""));
        assert!(html.contains("og:title\" content=\"Mi &amp; blog\""));
        assert!(html.contains("og:description\" content=\"El blog\""));
        assert!(html.contains("og:type\" content=\"website\"") && !html.contains("article:"));
        assert!(html.starts_with("<HTML>\n<meta property=\"og:title\""));
        // ya las tiene, o no es una página
        let ya = "<html><head><meta property=\"og:title\" content=\"x\"></head></html>";
        assert_eq!(b.en_pagina("/x.html", ya), ya);
        assert_eq!(b.en_pagina("/x.html", " \n"), " \n");
        // plantilla sin <html> ni <head>: al principio
        let html = b.en_pagina("/archives/1.html", "<title>T</title>\n<div>x</div>");
        assert!(html.starts_with("<meta property=\"og:title\" content=\"T\">"), "{html}");
    }

    #[test]
    fn franjas_negras_fuera() {
        // escena de 390×255 con la barra negra de abajo (45 px), como las de Lledias
        let mut img = image::RgbImage::from_pixel(390, 255, image::Rgb([90, 160, 60]));
        for y in 210..255 {
            for x in 0..390 {
                img.put_pixel(x, y, image::Rgb([0, 0, 0]));
            }
        }
        let d = DynamicImage::ImageRgb8(img.clone());
        assert_eq!(franjas(&d), Some((390, 255, 0, 0, 390, 210)));
        // el trozo cubre la caja sea cual sea su forma, centrado
        let e = estilo_recorte(390.0, 255.0, 0.0, 0.0, 390.0, 210.0);
        assert_eq!(e, "position:absolute;max-width:none;max-height:none;width:auto;height:auto;min-width:100.000%;min-height:121.429%;left:50%;top:50%;transform:translate(-50.000%,-41.176%)");
        // sin franjas, o casi todo negro (una foto de noche): nada
        assert_eq!(franjas(&DynamicImage::ImageRgb8(image::RgbImage::from_pixel(300, 200, image::Rgb([200, 10, 10])))), None);
        assert_eq!(franjas(&DynamicImage::new_rgb8(300, 200)), None);
        // un vídeo con «letterbox» arriba y abajo
        let mut v = image::RgbImage::new(320, 240);
        for y in 30..210 {
            for x in 0..320 {
                v.put_pixel(x, y, image::Rgb([200, 200, 200]));
            }
        }
        assert_eq!(franjas(&DynamicImage::ImageRgb8(v)), Some((320, 240, 0, 30, 320, 180)));
        // y en la tarjeta: el GIF tal cual, con su estilo (apuntado en /compartir)
        let dir = std::env::temp_dir().join(format!("zl-franjas-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut c = cfg();
        c.uploads_dir = dir.join("uploads");
        c.sites_dir = dir.join("sites");
        c.legacy_blogs_dir = dir.join("zl/produccion/www/html/blog");
        let carpeta = c.uploads_dir.join("b/imagenes/2026/11/x");
        std::fs::create_dir_all(&carpeta).unwrap();
        d.save(carpeta.join("sala.gif")).unwrap();
        let t = tarjeta(&c, "b", "/2026/11/x.html", "/imagenes/2026/11/x/sala.gif", &Posteres::new()).unwrap();
        assert_eq!(t, ("/imagenes/2026/11/x/sala.gif".to_string(), false, e.clone()));
        assert!(c.uploads_dir.join("b/compartir/imagenes/2026/11/x/sala-gif.franjas").is_file());
        // la segunda vez, del apunte
        assert_eq!(tarjeta(&c, "b", "/2026/11/x.html", "/imagenes/2026/11/x/sala.gif", &Posteres::new()).unwrap().2, e);
        // una foto (o un póster) con franjas: recortada en el servidor, sin estilo
        d.save(carpeta.join("sala.png")).unwrap();
        let t = tarjeta(&c, "b", "/2026/11/x.html", "/imagenes/2026/11/x/sala.png", &Posteres::new()).unwrap();
        assert_eq!(t, ("https://b.zonalibre.org/compartir/imagenes/2026/11/x/sala-png-tarjeta.jpg".to_string(), false, String::new()));
        let recorte = c.uploads_dir.join("b/compartir/imagenes/2026/11/x/sala-png-tarjeta.jpg");
        let (rw, rh) = image::image_dimensions(&recorte).unwrap();
        assert!((rw as f64 / rh as f64 - 390.0 / 210.0).abs() < 0.03, "{rw}×{rh}");
        assert_eq!(tarjeta(&c, "b", "/2026/11/x.html", "/imagenes/2026/11/x/sala.png", &Posteres::new()).unwrap(), t);
        // sin franjas: la copia de siempre
        image::RgbImage::from_pixel(600, 400, image::Rgb([200, 10, 10])).save(carpeta.join("roja.png")).unwrap();
        assert_eq!(tarjeta(&c, "b", "/2026/11/x.html", "/imagenes/2026/11/x/roja.png", &Posteres::new()).unwrap().0, "https://b.zonalibre.org/compartir/imagenes/2026/11/x/roja-png.jpg");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
