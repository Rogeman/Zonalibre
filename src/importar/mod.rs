//! Importadores de otros sitios (Facebook, Twitter/X, WordPress, LinkedIn): todos dan una lista de
//! `Publicacion` y el panel (src/web/importar.rs) hace lo demás: vista previa con casillas,
//! guardar fotos y vídeos, crear las entradas y no repetirlas.
//!
//! - Lo subido (zips, o el .xml de WordPress) se lee sin descomprimir: del zip solo el índice,
//!   los ficheros que hacen falta y, al importar, cada foto o vídeo.
//! - Ningún nombre de dentro del zip se usa para escribir en disco, y los que intentan salir de
//!   su carpeta (zip-slip) ni se miran.
//! - Nada de datos de terceros: cada red lee solo lo publicado por quien importa.

pub mod descargas;
pub mod facebook;
pub mod filtro;
pub mod html_mt;
pub mod linkedin;
pub mod twitter;
pub mod wordpress;

use anyhow::{bail, Context, Result};
use chrono::NaiveDateTime;
use regex::Regex;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use zip::ZipArchive;

/// Mayor fichero de datos (JSON, JS, XML) que se lee
pub const MAX_DATOS: u64 = 300 * 1024 * 1024;
/// Mayor foto que se importa (la misma que en las subidas del panel)
pub const MAX_IMAGEN: u64 = crate::media::MAX_UPLOAD as u64;
/// Mayor vídeo que se importa
pub const MAX_VIDEO: u64 = 1024 * 1024 * 1024;

pub type Zips = Vec<ZipArchive<File>>;

/// De dónde se importa
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Red {
    Facebook,
    Twitter,
    WordPress,
    LinkedIn,
}

impl Red {
    pub const TODAS: [Red; 4] = [Red::Facebook, Red::Twitter, Red::WordPress, Red::LinkedIn];

    pub fn de(id: &str) -> Option<Red> {
        Red::TODAS.into_iter().find(|r| r.id() == id)
    }
    /// En las URLs del panel
    pub fn id(self) -> &'static str {
        match self {
            Red::Facebook => "facebook",
            Red::Twitter => "twitter",
            Red::WordPress => "wordpress",
            Red::LinkedIn => "linkedin",
        }
    }
    pub fn nombre(self) -> &'static str {
        match self {
            Red::Facebook => "Facebook",
            Red::Twitter => "Twitter / X",
            Red::WordPress => "WordPress",
            Red::LinkedIn => "LinkedIn",
        }
    }
    /// Comienzo de las claves de sus publicaciones (posts.import_key)
    pub fn prefijo(self) -> &'static str {
        match self {
            Red::Facebook => "fb-",
            Red::Twitter => "tw-",
            Red::WordPress => "wp-",
            Red::LinkedIn => "li-",
        }
    }
    /// ¿Admite el .xml suelto, además del zip?
    pub fn admite_xml(self) -> bool {
        self == Red::WordPress
    }
    /// Las fotos de fuera que no se pueden bajar se quitan (LinkedIn: su CDN caduca y quedarían rotas);
    /// en WordPress se quedan con su dirección de antes.
    pub fn quita_fotos_fallidas(self) -> bool {
        self == Red::LinkedIn
    }
    pub fn leer(self, f: &mut Fuente) -> Result<Exportacion> {
        let indice = Indice::nuevo(&f.zips);
        match self {
            Red::Facebook => facebook::leer(&mut f.zips, &indice),
            Red::Twitter => twitter::leer(&mut f.zips, &indice),
            Red::WordPress => wordpress::leer(f),
            Red::LinkedIn => linkedin::leer(&mut f.zips, &indice),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tipo {
    Foto,
    Video,
}

/// Foto o vídeo que viene dentro del zip
#[derive(Debug, Clone)]
pub struct Medio {
    pub uri: String,
    pub tipo: Tipo,
    /// pie de foto escrito por quien publicó
    pub descripcion: String,
    /// dónde está en los zips: (parte, índice); None si no viene en ninguno
    pub ubicacion: Option<(usize, usize)>,
}

#[derive(Debug, Clone)]
pub struct Enlace {
    pub url: String,
    pub nombre: String,
}

/// Comentario aprobado que se importa con la entrada (solo nombre, web y texto: nunca email ni IP)
#[derive(Debug, Clone)]
pub struct Comentario {
    pub autor: String,
    pub url: String,
    pub texto: String,
    pub fecha: NaiveDateTime,
}

#[derive(Debug, Clone)]
pub struct Publicacion {
    /// identificador estable de la publicación (para no importarla dos veces), con el prefijo de la red
    pub clave: String,
    pub fecha: NaiveDateTime,
    /// título propio (WordPress); si no, sale de las primeras palabras
    pub titulo: Option<String>,
    /// texto plano (Facebook, Twitter): se pasa a párrafos y se enlazan las URLs
    pub texto: String,
    /// cuerpo ya en HTML (WordPress)
    pub html: Option<String>,
    pub medios: Vec<Medio>,
    pub enlaces: Vec<Enlace>,
    pub lugar: String,
    /// dirección pedida (WordPress)
    pub slug: Option<String>,
    /// era un borrador en el sitio de origen
    pub borrador: bool,
    pub categorias: Vec<String>,
    pub comentarios: Vec<Comentario>,
    /// dirección que tenía (para la lista de equivalencias)
    pub url_antigua: Option<String>,
    /// fotos de fuera que hay que bajarse además de las del texto (adjuntos de WordPress)
    pub adjuntos: Vec<String>,
    /// fotos de fuera que van tras el texto (LinkedIn); si no se pueden bajar, no se ponen
    pub fotos: Vec<String>,
    /// por qué se propone no importarla (None: tiene contenido propio)
    pub descartar: Option<&'static str>,
}

impl Publicacion {
    pub fn nueva(clave: String, fecha: NaiveDateTime) -> Publicacion {
        Publicacion {
            clave,
            fecha,
            titulo: None,
            texto: String::new(),
            html: None,
            medios: Vec::new(),
            enlaces: Vec::new(),
            lugar: String::new(),
            slug: None,
            borrador: false,
            categorias: Vec::new(),
            comentarios: Vec::new(),
            url_antigua: None,
            adjuntos: Vec::new(),
            fotos: Vec::new(),
            descartar: None,
        }
    }
}

/// Lo que hay en lo subido.
pub struct Exportacion {
    pub publicaciones: Vec<Publicacion>,
    /// avisos para la vista previa («Este zip está en HTML», «12 páginas no se importan»…)
    pub avisos: Vec<String>,
}

/// Lo subido: zips y, para WordPress, .xml sueltos.
pub struct Fuente {
    pub zips: Zips,
    pub xmls: Vec<PathBuf>,
}

/// Abre lo subido (de los zips solo se lee su índice).
pub fn abrir(partes: &[PathBuf]) -> Result<Fuente> {
    let mut f = Fuente { zips: Vec::new(), xmls: Vec::new() };
    for p in partes {
        if p.extension().is_some_and(|e| e == "xml") {
            f.xmls.push(p.clone());
        } else {
            f.zips.push(ZipArchive::new(File::open(p)?).with_context(|| format!("{} no es un zip válido", p.display()))?);
        }
    }
    Ok(f)
}

/// ¿Es un zip que se puede leer?
pub fn es_zip(p: &Path) -> bool {
    File::open(p).ok().and_then(|f| ZipArchive::new(f).ok()).is_some()
}

/// ¿Parece un fichero de exportación de WordPress (WXR)?
pub fn es_wxr(p: &Path) -> bool {
    let mut b = vec![0u8; 8192];
    let n = File::open(p).and_then(|mut f| f.read(&mut b)).unwrap_or(0);
    let s = String::from_utf8_lossy(&b[..n]);
    s.contains("<rss") && (s.contains("wordpress.org/export") || s.contains("xmlns:wp="))
}

// ------------------------------------------------------------ texto

static MENCION_FB: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"@\[\d+:(?:\d+:)?([^\]\n]{1,100})\]").unwrap());
pub(crate) static URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"https?://[^\s<>"]+"#).unwrap());

/// «@[123:Ana Pérez]» (menciones de Facebook) -> «Ana Pérez», sin enlazar a su perfil
pub(crate) fn sin_menciones(s: &str) -> String {
    MENCION_FB.replace_all(s, "$1").into_owned()
}

fn escape(s: &str) -> String {
    crate::render::escape(s)
}

/// Entidades HTML más comunes (&amp;, &#8217;, &nbsp;…) -> caracteres
pub fn entidades(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"&(#[0-9]{1,7}|#[xX][0-9a-fA-F]{1,6}|[a-zA-Z]{2,8});").unwrap());
    RE.replace_all(s, |c: &regex::Captures| {
        let e = &c[1];
        let ch = if let Some(n) = e.strip_prefix("#x").or_else(|| e.strip_prefix("#X")) {
            u32::from_str_radix(n, 16).ok().and_then(char::from_u32)
        } else if let Some(n) = e.strip_prefix('#') {
            n.parse().ok().and_then(char::from_u32)
        } else {
            match e {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some('\u{a0}'),
                "hellip" => Some('…'),
                "ndash" => Some('–'),
                "mdash" => Some('—'),
                "laquo" => Some('«'),
                "raquo" => Some('»'),
                "iexcl" => Some('¡'),
                "iquest" => Some('¿'),
                _ => None,
            }
        };
        ch.filter(|c| *c != '\0').map(String::from).unwrap_or_else(|| c[0].to_string())
    })
    .into_owned()
}

/// HTML -> texto (sin etiquetas, con las entidades resueltas y los espacios juntos)
pub fn texto_de_html(h: &str) -> String {
    static BLOQUE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<br\s*/?>|</p>|</div>|</li>|</h[1-6]>").unwrap());
    let h = BLOQUE.replace_all(h, "\n");
    entidades(&crate::render::sin_etiquetas(&h))
}

/// Quita la puntuación pegada al final de una URL escrita en el texto
fn recortar_url(u: &str) -> (&str, &str) {
    let fin = u.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', '»', '”', '\'', '’']);
    (fin, &u[fin.len()..])
}

/// Enlace de salida de Facebook (l.facebook.com/l.php?u=…) -> el destino, y sin «fbclid».
pub fn limpiar_url(u: &str) -> Option<String> {
    let u = u.trim();
    if !(u.starts_with("http://") || u.starts_with("https://")) {
        return None;
    }
    let sin_esquema = u.split_once("://").map(|x| x.1).unwrap_or("");
    let host = sin_esquema.split(['/', '?', '#']).next().unwrap_or("").to_ascii_lowercase();
    if (host == "l.facebook.com" || host == "lm.facebook.com") && u.contains("u=") {
        let q = u.split_once('?').map(|x| x.1).unwrap_or("");
        for par in q.split('&') {
            if let Some(v) = par.strip_prefix("u=") {
                return limpiar_url(&porcentaje(v));
            }
        }
    }
    if let Some((base, q)) = u.split_once('?') {
        let (q, frag) = match q.split_once('#') {
            Some((q, f)) => (q, format!("#{f}")),
            None => (q, String::new()),
        };
        let resto: Vec<&str> = q.split('&').filter(|p| !p.starts_with("fbclid=") && !p.is_empty()).collect();
        return Some(if resto.is_empty() { format!("{base}{frag}") } else { format!("{base}?{}{frag}", resto.join("&")) });
    }
    Some(u.to_string())
}

/// Decodifica %XX (y + como espacio)
pub fn porcentaje(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Some(v) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Una línea de texto a HTML: escapada y con las URLs enlazadas.
fn linea_html(l: &str) -> String {
    let mut out = String::new();
    let mut ult = 0;
    for m in URL.find_iter(l) {
        out.push_str(&escape(&l[ult..m.start()]));
        let (url, cola) = recortar_url(m.as_str());
        match limpiar_url(url) {
            Some(dest) => out.push_str(&format!("<a href=\"{}\">{}</a>", escape(&dest), escape(url))),
            None => out.push_str(&escape(url)),
        }
        out.push_str(&escape(cola));
        ult = m.end();
    }
    out.push_str(&escape(&l[ult..]));
    out
}

/// Texto plano -> párrafos HTML (líneas en blanco separan párrafos).
pub fn parrafos(texto: &str) -> String {
    let texto = sin_menciones(&texto.replace("\r\n", "\n"));
    let mut out = String::new();
    let mut parrafo: Vec<&str> = Vec::new();
    let cerrar = |p: &mut Vec<&str>, out: &mut String| {
        if !p.is_empty() {
            let lineas: Vec<String> = p.iter().map(|l| linea_html(l.trim_end())).collect();
            out.push_str(&format!("<p>{}</p>\n", lineas.join("<br>\n")));
            p.clear();
        }
    };
    for l in texto.lines() {
        if l.trim().is_empty() {
            cerrar(&mut parrafo, &mut out);
        } else {
            parrafo.push(l);
        }
    }
    cerrar(&mut parrafo, &mut out);
    out
}

/// Texto plano de una publicación (el suyo, o el de su HTML)
pub(crate) fn texto_plano(p: &Publicacion) -> String {
    match &p.html {
        Some(h) if p.texto.trim().is_empty() => texto_de_html(h),
        _ => sin_menciones(&p.texto),
    }
}

/// Título de la entrada: el suyo, o las primeras palabras del texto (sin URLs), o algo que la describa.
pub fn titulo(p: &Publicacion) -> String {
    if let Some(t) = p.titulo.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        return t.chars().take(200).collect();
    }
    let texto = texto_plano(p);
    let primera = texto
        .lines()
        .map(|l| URL.replace_all(l, "").split_whitespace().collect::<Vec<_>>().join(" "))
        .find(|l| l.chars().any(|c| c.is_alphanumeric()))
        .unwrap_or_default();
    let mut t = String::new();
    let mut cortado = false;
    for w in primera.split(' ') {
        if !t.is_empty() && t.chars().count() + 1 + w.chars().count() > 60 {
            cortado = true;
            break;
        }
        if !t.is_empty() {
            t.push(' ');
        }
        t.push_str(w);
    }
    let mut t: String = t.chars().take(80).collect();
    if cortado {
        t = t.trim_end_matches([',', ';', ':', '.', '-', '—']).to_string();
        t.push('…');
    }
    if !t.is_empty() {
        return t;
    }
    if let Some(e) = p.enlaces.iter().find(|e| !e.nombre.trim().is_empty()) {
        return e.nombre.trim().chars().take(150).collect();
    }
    let fecha = crate::generator::fecha_larga(&p.fecha);
    let fotos = p.medios.iter().filter(|m| m.tipo == Tipo::Foto).count();
    let videos = p.medios.len() - fotos;
    match (fotos, videos) {
        (0, 0) if !p.lugar.is_empty() => format!("{} ({fecha})", p.lugar.chars().take(100).collect::<String>()),
        (0, 0) => format!("Publicación del {fecha}"),
        (1, 0) => format!("Foto del {fecha}"),
        (_, 0) => format!("Fotos del {fecha}"),
        (0, 1) => format!("Vídeo del {fecha}"),
        _ => format!("Del {fecha}"),
    }
}

/// Medio ya guardado en el blog: URL y, si es foto, su tamaño.
pub struct MedioGuardado {
    pub url: String,
    pub ancho: u32,
    pub alto: u32,
}

/// Cuerpo de la entrada en HTML. `guardados` va en el mismo orden que `p.medios`; `fotos`, las de
/// `p.fotos` ya bajadas (su dirección nueva).
pub fn cuerpo_html(p: &Publicacion, guardados: &[Option<MedioGuardado>], fotos: &[String]) -> String {
    let mut out = match &p.html {
        Some(h) => h.clone(),
        None => parrafos(&p.texto),
    };
    let texto_plano = p.texto.trim();
    for (m, g) in p.medios.iter().zip(guardados) {
        let Some(g) = g else { continue };
        match m.tipo {
            Tipo::Foto => out.push_str(&format!("<p><img src=\"{}\" alt=\"\" width=\"{}\" height=\"{}\"></p>\n", escape(&g.url), g.ancho, g.alto)),
            Tipo::Video => out.push_str(&format!("<p><video controls src=\"{}\"></video></p>\n", escape(&g.url))),
        }
        let d = m.descripcion.trim();
        if !d.is_empty() && d != texto_plano {
            out.push_str(&parrafos(d));
        }
    }
    for f in fotos {
        out.push_str(&format!("<p><img src=\"{}\" alt=\"\"></p>\n", escape(f)));
    }
    for e in &p.enlaces {
        if p.texto.contains(&e.url) {
            continue;
        }
        let nombre = if e.nombre.trim().is_empty() { e.url.as_str() } else { e.nombre.trim() };
        out.push_str(&format!("<p><a href=\"{}\">{}</a></p>\n", escape(&e.url), escape(nombre)));
    }
    if !p.lugar.is_empty() {
        out.push_str(&format!("<p>📍 {}</p>\n", escape(&p.lugar)));
    }
    out
}

// ------------------------------------------------------------ zips

/// ¿Nombre de entrada del zip aceptable? (relativo, sin «..», sin barras invertidas ni NUL)
pub fn nombre_seguro(n: &str) -> bool {
    !n.is_empty()
        && !n.starts_with('/')
        && !n.contains('\\')
        && !n.contains('\0')
        && !n.contains(':')
        && n.split('/').all(|c| c != ".." && c != ".")
}

/// Nombre del fichero (lo que va tras la última barra)
pub fn base(n: &str) -> &str {
    n.rsplit('/').next().unwrap_or(n)
}

/// Índice de todas las entradas de los zips: nombre -> (parte, índice)
pub struct Indice {
    exactos: HashMap<String, (usize, usize)>,
    por_base: HashMap<String, Vec<String>>,
}

impl Indice {
    pub fn nuevo(zips: &Zips) -> Indice {
        let mut exactos = HashMap::new();
        let mut por_base: HashMap<String, Vec<String>> = HashMap::new();
        for (parte, z) in zips.iter().enumerate() {
            for i in 0..z.len() {
                let Some(n) = z.name_for_index(i) else { continue };
                let n = n.trim_start_matches("./");
                if n.ends_with('/') || !nombre_seguro(n) {
                    continue; // carpetas y nombres peligrosos: ni se miran
                }
                if exactos.insert(n.to_string(), (parte, i)).is_none() {
                    por_base.entry(base(n).to_string()).or_default().push(n.to_string());
                }
            }
        }
        Indice { exactos, por_base }
    }

    /// Todos los nombres (seguros) de los zips, con su ubicación
    pub fn nombres(&self) -> impl Iterator<Item = (&String, &(usize, usize))> {
        self.exactos.iter()
    }

    /// Busca la ruta de una foto o vídeo tal como la escribe el JSON (tolerante con los prefijos).
    pub fn buscar(&self, uri: &str) -> Option<(usize, usize)> {
        let u = uri.trim().trim_start_matches("./").trim_start_matches('/');
        if !nombre_seguro(u) {
            return None;
        }
        if let Some(x) = self.exactos.get(u) {
            return Some(*x);
        }
        let candidatos = self.por_base.get(base(u))?;
        let encaja = |c: &String| c.ends_with(&format!("/{u}")) || u.ends_with(&format!("/{c}"));
        if let Some(c) = candidatos.iter().find(|c| encaja(c)) {
            return self.exactos.get(c).copied();
        }
        if candidatos.len() == 1 {
            return self.exactos.get(&candidatos[0]).copied();
        }
        None
    }
}

/// Lee un fichero de datos del zip (JSON, JS, XML) con su tope.
pub fn leer_datos(zips: &mut Zips, (parte, i): (usize, usize)) -> Result<Vec<u8>> {
    let f = zips.get_mut(parte).context("parte")?.by_index(i)?;
    if f.size() > MAX_DATOS {
        bail!("{} es demasiado grande", f.name());
    }
    let mut buf = Vec::new();
    f.take(MAX_DATOS).read_to_end(&mut buf)?;
    Ok(buf)
}

pub fn es_video(uri: &str) -> bool {
    let u = uri.to_ascii_lowercase();
    [".mp4", ".m4v", ".mov", ".webm"].iter().any(|e| u.ends_with(e))
}

pub fn es_foto(uri: &str) -> bool {
    let u = uri.to_ascii_lowercase();
    [".jpg", ".jpeg", ".png", ".gif", ".webp"].iter().any(|e| u.ends_with(e))
}

/// Lee una foto del zip a memoria.
pub fn leer_foto(zips: &mut Zips, (parte, i): (usize, usize)) -> Result<Vec<u8>> {
    let f = zips.get_mut(parte).context("parte")?.by_index(i)?;
    if f.size() > MAX_IMAGEN {
        bail!("la foto pasa de 15 MB");
    }
    let mut buf = Vec::new();
    f.take(MAX_IMAGEN + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > MAX_IMAGEN {
        bail!("la foto pasa de 15 MB");
    }
    Ok(buf)
}

/// Copia un vídeo del zip a `destino` (comprobando que de verdad es MP4/MOV o WebM).
/// Devuelve los bytes escritos y la extensión.
pub fn copiar_video(zips: &mut Zips, (parte, i): (usize, usize), destino: &Path) -> Result<(u64, &'static str)> {
    let f = zips.get_mut(parte).context("parte")?.by_index(i)?;
    if f.size() > MAX_VIDEO {
        bail!("el vídeo pasa de 1 GB");
    }
    let mut r = f.take(MAX_VIDEO + 1);
    let mut cab = [0u8; 12];
    r.read_exact(&mut cab)?;
    let ext = if &cab[4..8] == b"ftyp" {
        if &cab[8..10] == b"qt" { "mov" } else { "mp4" }
    } else if cab[..4] == [0x1a, 0x45, 0xdf, 0xa3] {
        "webm"
    } else {
        bail!("no es un vídeo MP4, MOV o WebM");
    };
    let mut out = File::create(destino)?;
    out.write_all(&cab)?;
    let n = std::io::copy(&mut r, &mut out)? + cab.len() as u64;
    if n > MAX_VIDEO {
        drop(out);
        let _ = std::fs::remove_file(destino);
        bail!("el vídeo pasa de 1 GB");
    }
    out.sync_all()?;
    Ok((n, ext))
}

/// Lado mayor de las miniaturas de la vista previa
pub const LADO_MINIATURA: u32 = 200;

/// Miniatura en JPEG (lado mayor 200 px) de una foto del zip o del póster de un vídeo (con ffmpeg),
/// para la vista previa. Bloqueante. `tmp`: carpeta donde dejar un momento el vídeo.
pub fn miniatura(zips: &mut Zips, loc: (usize, usize), tmp: &Path) -> Result<Vec<u8>> {
    let nombre = zips.get_mut(loc.0).context("parte")?.by_index(loc.1)?.name().to_string();
    let img = if es_video(&nombre) {
        let v = tmp.join(format!("video-{}-{}.tmp", loc.0, loc.1));
        let r = copiar_video(zips, loc, &v).and_then(|(_, ext)| {
            let con_ext = v.with_extension(ext);
            std::fs::rename(&v, &con_ext)?;
            let r = crate::poster::fotograma(&con_ext);
            let _ = std::fs::remove_file(&con_ext);
            r
        });
        let _ = std::fs::remove_file(&v);
        image::load_from_memory(&r?)?
    } else if es_foto(&nombre) {
        image::load_from_memory(&leer_foto(zips, loc)?)?
    } else {
        bail!("no es una foto ni un vídeo");
    };
    let m = img.thumbnail(LADO_MINIATURA, LADO_MINIATURA).to_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 78).encode_image(&m)?;
    Ok(out)
}

#[cfg(test)]
pub(crate) mod pruebas {
    use super::*;

    pub struct Dir(pub PathBuf);
    impl Dir {
        pub fn nueva() -> Dir {
            let mut b = [0u8; 8];
            getrandom::fill(&mut b).unwrap();
            let p = std::env::temp_dir().join(format!("zl-importar-{}", hex::encode(b)));
            std::fs::create_dir_all(&p).unwrap();
            Dir(p)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    pub fn zip_de(ficheros: &[(&str, &[u8])]) -> (Dir, PathBuf) {
        let d = Dir::nueva();
        let p = d.0.join("datos.zip");
        let mut w = zip::ZipWriter::new(File::create(&p).unwrap());
        for (n, b) in ficheros {
            w.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(b).unwrap();
        }
        w.finish().unwrap();
        (d, p)
    }

    #[test]
    fn texto_a_html() {
        let h = parrafos("Hola <b>mundo</b>\ncon @[123:Ana Pérez] y @[4:5:Luis]\n\nMira https://ejemplo.org/a?b=1&c=2.");
        assert_eq!(
            h,
            "<p>Hola &lt;b&gt;mundo&lt;/b&gt;<br>\ncon Ana Pérez y Luis</p>\n<p>Mira <a href=\"https://ejemplo.org/a?b=1&amp;c=2\">https://ejemplo.org/a?b=1&amp;c=2</a>.</p>\n"
        );
        assert_eq!(limpiar_url("https://l.facebook.com/l.php?u=https%3A%2F%2Fejemplo.org%2Fx%3Fa%3D1&h=AT0"), Some("https://ejemplo.org/x?a=1".into()));
        assert_eq!(limpiar_url("https://ejemplo.org/?fbclid=abc"), Some("https://ejemplo.org/".into()));
        assert_eq!(limpiar_url("https://ejemplo.org/?a=1&fbclid=abc#x"), Some("https://ejemplo.org/?a=1#x".into()));
        assert_eq!(limpiar_url("javascript:alert(1)"), None);
        assert_eq!(entidades("Tom &amp; Jerry&#8217;s &lt;b&gt; &#x41; &raro; &#0;"), "Tom & Jerry’s <b> A &raro; &#0;");
    }

    #[test]
    fn titulos() {
        let mut p = Publicacion::nueva("x".into(), chrono::DateTime::from_timestamp(1431000000, 0).unwrap().naive_utc());
        p.texto = "https://x.org\nHoy hemos ido a la playa de Poo con los niños y hacía un sol estupendo para bañarse".into();
        assert_eq!(titulo(&p), "Hoy hemos ido a la playa de Poo con los niños y hacía un sol…");
        p.texto = String::new();
        assert_eq!(titulo(&p), "Publicación del 7 de mayo de 2015");
        p.medios.push(Medio { uri: "a.jpg".into(), tipo: Tipo::Foto, descripcion: String::new(), ubicacion: None });
        assert_eq!(titulo(&p), "Foto del 7 de mayo de 2015");
        p.titulo = Some("Mi título".into());
        assert_eq!(titulo(&p), "Mi título");
    }

    #[test]
    fn rutas_peligrosas() {
        assert!(nombre_seguro("your_facebook_activity/posts/media/a.jpg"));
        for n in ["../a.jpg", "a/../../b", "/etc/passwd", "a\\..\\b", "C:/x", "./a/./b", ""] {
            assert!(!nombre_seguro(n), "{n}");
        }
        let (_d, p) = zip_de(&[("../../fuera.txt", b"x"), ("a/b/foto.jpg", b"y")]);
        let f = abrir(&[p]).unwrap();
        let i = Indice::nuevo(&f.zips);
        assert!(i.buscar("../../fuera.txt").is_none());
        assert_eq!(i.nombres().count(), 1);
        assert!(i.buscar("b/foto.jpg").is_some(), "con otro prefijo también la encuentra");
    }

    #[test]
    fn videos_de_verdad() {
        let mp4 = [&[0, 0, 0, 0x18][..], b"ftypmp42", &[0u8; 100][..]].concat();
        let (d, p) = zip_de(&[("v.mp4", &mp4), ("falso.mp4", b"<?php echo 1; ?>")]);
        let mut f = abrir(&[p]).unwrap();
        let dest = d.0.join("v.out");
        assert_eq!(copiar_video(&mut f.zips, (0, 0), &dest).unwrap(), (mp4.len() as u64, "mp4"));
        assert_eq!(std::fs::read(&dest).unwrap(), mp4);
        assert!(copiar_video(&mut f.zips, (0, 1), &d.0.join("f.out")).is_err());
    }
}
