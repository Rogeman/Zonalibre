//! Importación de publicaciones de Facebook («Descargar tu información», formato JSON).
//!
//! - Se leen uno o varios zips (Facebook parte las descargas grandes) sin descomprimirlos:
//!   del zip solo se lee el índice, el JSON de las publicaciones y, al importar, cada foto o vídeo.
//! - Solo se leen los ficheros de *tus* publicaciones (your_posts…, posts_N.json…). Los comentarios,
//!   «me gusta» y publicaciones de otras personas en tu biografía no se leen aunque vengan en el zip.
//! - Facebook escribe el texto como UTF-8 metido en latin-1 («Ã¡» por «á»): se deshace aquí.
//! - Las menciones («@[123:Nombre]») quedan como texto plano y las personas etiquetadas
//!   («X está con Y») no se guardan: nada de datos de terceros.
//! - Ningún nombre del zip se usa para escribir en disco: se buscan por nombre dentro del zip
//!   y se descartan los que intentan salir de su carpeta (zip-slip).

use anyhow::{bail, Context, Result};
use chrono::NaiveDateTime;
use regex::Regex;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use zip::ZipArchive;

/// Mayor JSON de publicaciones que se lee
const MAX_JSON: u64 = 300 * 1024 * 1024;
/// Mayor foto que se importa (la misma que en las subidas del panel)
pub const MAX_IMAGEN: u64 = crate::media::MAX_UPLOAD as u64;
/// Mayor vídeo que se importa
pub const MAX_VIDEO: u64 = 1024 * 1024 * 1024;

pub type Zips = Vec<ZipArchive<File>>;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tipo {
    Foto,
    Video,
}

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

#[derive(Debug, Clone)]
pub struct Publicacion {
    /// identificador estable de la publicación (para no importarla dos veces)
    pub clave: String,
    pub fecha: NaiveDateTime,
    pub texto: String,
    pub medios: Vec<Medio>,
    pub enlaces: Vec<Enlace>,
    pub lugar: String,
    /// por qué se propone no importarla (None: tiene contenido propio)
    pub descartar: Option<&'static str>,
}

/// Lo que hay en los zips subidos.
pub struct Exportacion {
    pub publicaciones: Vec<Publicacion>,
    /// ¿se descargó en HTML en lugar de JSON?
    pub es_html: bool,
}

// ------------------------------------------------------------ texto

/// «Ã¡» -> «á»: Facebook guarda cada byte UTF-8 como un carácter latin-1.
pub fn sin_mojibake(s: &str) -> String {
    if s.chars().all(|c| (c as u32) < 0x80) || s.chars().any(|c| (c as u32) > 0xff) {
        return s.to_string();
    }
    let bytes: Vec<u8> = s.chars().map(|c| c as u32 as u8).collect();
    String::from_utf8(bytes).unwrap_or_else(|_| s.to_string())
}

fn arreglar(v: &mut Value) {
    match v {
        Value::String(s) => *s = sin_mojibake(s),
        Value::Array(a) => a.iter_mut().for_each(arreglar),
        Value::Object(o) => o.values_mut().for_each(arreglar),
        _ => {}
    }
}

static MENCION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"@\[\d+:(?:\d+:)?([^\]\n]{1,100})\]").unwrap());
static URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"https?://[^\s<>"]+"#).unwrap());
static PERFIL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)foto del perfil|foto de perfil|imagen del perfil|profile picture|profile photo|foto de portada|imagen de portada|cover photo").unwrap());
static CON: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\best(á|aba|uvo) con\b|\bis with\b|\bwas with\b").unwrap());

/// «@[123:Ana Pérez]» -> «Ana Pérez» (sin enlazar a su perfil)
fn sin_menciones(s: &str) -> String {
    MENCION.replace_all(s, "$1").into_owned()
}

fn escape(s: &str) -> String {
    crate::render::escape(s)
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
    // quitar fbclid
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

fn porcentaje(s: &str) -> String {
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

/// Texto de Facebook -> párrafos HTML (líneas en blanco separan párrafos).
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

/// Título de la entrada: las primeras palabras del texto (sin URLs), o algo que la describa.
pub fn titulo(p: &Publicacion) -> String {
    let texto = sin_menciones(&p.texto);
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

/// Comienzo del texto, en una línea (para la vista previa)
pub fn extracto(p: &Publicacion) -> String {
    let t = sin_menciones(&p.texto).split_whitespace().collect::<Vec<_>>().join(" ");
    let mut e: String = t.chars().take(240).collect();
    if t.chars().count() > 240 {
        e.push('…');
    }
    e
}

/// Medio ya guardado en el blog: URL y, si es foto, su tamaño.
pub struct MedioGuardado {
    pub url: String,
    pub ancho: u32,
    pub alto: u32,
}

/// Cuerpo de la entrada en HTML. `guardados` va en el mismo orden que `p.medios`.
pub fn cuerpo_html(p: &Publicacion, guardados: &[Option<MedioGuardado>]) -> String {
    let mut out = parrafos(&p.texto);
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

/// ¿Es un fichero con *tus* publicaciones? (los nombres cambian según la versión de la exportación)
fn es_fichero_de_publicaciones(nombre: &str) -> bool {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(your_posts[a-z_]*(_\d+)?|posts(_\d+)?|status_updates(_v2)?(_\d+)?)\.json$").unwrap());
    let base = nombre.rsplit('/').next().unwrap_or(nombre).to_ascii_lowercase();
    RE.is_match(&base)
}

fn es_html_de_publicaciones(nombre: &str) -> bool {
    let base = nombre.rsplit('/').next().unwrap_or(nombre).to_ascii_lowercase();
    base.ends_with(".html") && (base.starts_with("your_posts") || base.starts_with("posts"))
}

/// Índice de todas las entradas de los zips: nombre -> (parte, índice)
pub struct Indice {
    exactos: HashMap<String, (usize, usize)>,
    por_base: HashMap<String, Vec<String>>,
}

impl Indice {
    fn nuevo(zips: &Zips) -> Indice {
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
                    let base = n.rsplit('/').next().unwrap_or(n).to_string();
                    por_base.entry(base).or_default().push(n.to_string());
                }
            }
        }
        Indice { exactos, por_base }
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
        let base = u.rsplit('/').next().unwrap_or(u);
        let candidatos = self.por_base.get(base)?;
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

/// Abre los zips (solo se lee su índice).
pub fn abrir(partes: &[PathBuf]) -> Result<Zips> {
    partes
        .iter()
        .map(|p| ZipArchive::new(File::open(p)?).with_context(|| format!("{} no es un zip válido", p.display())))
        .collect()
}

/// ¿Es un zip que se puede leer?
pub fn es_zip(p: &Path) -> bool {
    File::open(p).ok().and_then(|f| ZipArchive::new(f).ok()).is_some()
}

/// Lee las publicaciones de los zips.
pub fn leer(zips: &mut Zips) -> Result<(Exportacion, Indice)> {
    let indice = Indice::nuevo(zips);
    let mut publicaciones = Vec::new();
    let mut vistas = HashSet::new();
    let mut es_html = false;
    for parte in 0..zips.len() {
        for i in 0..zips[parte].len() {
            let nombre = zips[parte].name_for_index(i).unwrap_or("").to_string();
            if !nombre_seguro(&nombre) {
                continue;
            }
            if es_html_de_publicaciones(&nombre) {
                es_html = true;
            }
            if !es_fichero_de_publicaciones(&nombre) {
                continue;
            }
            let f = zips[parte].by_index(i)?;
            if f.size() > MAX_JSON {
                bail!("{nombre} es demasiado grande");
            }
            let mut buf = Vec::new();
            f.take(MAX_JSON).read_to_end(&mut buf)?;
            let Ok(mut v) = serde_json::from_slice::<Value>(&buf) else { continue };
            arreglar(&mut v);
            for item in elementos(&v) {
                if let Some(p) = publicacion(item, &indice) {
                    if vistas.insert(p.clave.clone()) {
                        publicaciones.push(p);
                    }
                }
            }
        }
    }
    publicaciones.sort_by(|a, b| b.fecha.cmp(&a.fecha));
    Ok((Exportacion { publicaciones, es_html }, indice))
}

/// Las publicaciones de un JSON: una lista, o un objeto con la lista dentro («status_updates_v2»…)
fn elementos(v: &Value) -> Vec<&Value> {
    match v {
        Value::Array(a) => a.iter().collect(),
        Value::Object(o) => o.values().filter_map(|x| x.as_array()).flatten().collect(),
        _ => Vec::new(),
    }
}

fn texto_de<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("")
}

fn es_video(uri: &str) -> bool {
    let u = uri.to_ascii_lowercase();
    [".mp4", ".m4v", ".mov", ".webm"].iter().any(|e| u.ends_with(e))
}

fn es_foto(uri: &str) -> bool {
    let u = uri.to_ascii_lowercase();
    [".jpg", ".jpeg", ".png", ".gif", ".webp"].iter().any(|e| u.ends_with(e))
}

fn publicacion(v: &Value, indice: &Indice) -> Option<Publicacion> {
    let ts = v.get("timestamp")?.as_i64()?;
    let fecha = chrono::DateTime::from_timestamp(ts, 0)?.naive_utc();
    let mut textos: Vec<String> = Vec::new();
    for d in v.get("data").and_then(|d| d.as_array()).into_iter().flatten() {
        let t = texto_de(d, "post").trim();
        if !t.is_empty() && !textos.iter().any(|x| x == t) {
            textos.push(t.to_string());
        }
    }
    // exportaciones antiguas: el texto en la propia publicación
    for k in ["post", "status"] {
        let t = texto_de(v, k).trim();
        if !t.is_empty() && !textos.iter().any(|x| x == t) {
            textos.push(t.to_string());
        }
    }
    let texto = textos.join("\n\n");
    let mut medios = Vec::new();
    let mut enlaces: Vec<Enlace> = Vec::new();
    let mut lugar = String::new();
    for a in v.get("attachments").and_then(|a| a.as_array()).into_iter().flatten() {
        for d in a.get("data").and_then(|d| d.as_array()).into_iter().flatten() {
            if let Some(m) = d.get("media") {
                let uri = texto_de(m, "uri").trim();
                let tipo = if es_video(uri) { Some(Tipo::Video) } else if es_foto(uri) { Some(Tipo::Foto) } else { None };
                if let (Some(tipo), false) = (tipo, uri.contains("://")) {
                    if !medios.iter().any(|x: &Medio| x.uri == uri) {
                        medios.push(Medio { uri: uri.to_string(), tipo, descripcion: texto_de(m, "description").trim().to_string(), ubicacion: indice.buscar(uri) });
                    }
                }
            }
            if let Some(e) = d.get("external_context") {
                if let Some(url) = limpiar_url(texto_de(e, "url")) {
                    if !enlaces.iter().any(|x| x.url == url) {
                        enlaces.push(Enlace { url, nombre: texto_de(e, "name").trim().to_string() });
                    }
                }
            }
            if let Some(p) = d.get("place") {
                lugar = texto_de(p, "name").trim().chars().take(200).collect();
            }
        }
    }
    let titulo_fb = texto_de(v, "title");
    let descartar = if texto.is_empty() && PERFIL.is_match(titulo_fb) {
        Some("cambio de foto del perfil o de portada")
    } else if texto.is_empty() && medios.is_empty() && enlaces.is_empty() {
        Some(if CON.is_match(titulo_fb) { "solo dice con quién estabas" } else if !lugar.is_empty() { "solo dice dónde estabas" } else { "sin texto, fotos ni enlaces" })
    } else {
        None
    };
    let primera = medios.first().map(|m| m.uri.as_str()).or(enlaces.first().map(|e| e.url.as_str())).unwrap_or("");
    let h = Sha256::digest(format!("{ts}\n{texto}\n{primera}").as_bytes());
    let clave = format!("fb-{}", &hex::encode(h)[..32]);
    Some(Publicacion { clave, fecha, texto, medios, enlaces, lugar, descartar })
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

#[cfg(test)]
mod tests {
    use super::*;

    fn zip_de(ficheros: &[(&str, &[u8])]) -> (tempdir::Dir, PathBuf) {
        let d = tempdir::Dir::nueva();
        let p = d.0.join("fb.zip");
        let mut w = zip::ZipWriter::new(File::create(&p).unwrap());
        for (n, b) in ficheros {
            w.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(b).unwrap();
        }
        w.finish().unwrap();
        (d, p)
    }

    mod tempdir {
        pub struct Dir(pub std::path::PathBuf);
        impl Dir {
            pub fn nueva() -> Dir {
                let mut b = [0u8; 8];
                getrandom::fill(&mut b).unwrap();
                let p = std::env::temp_dir().join(format!("zl-fb-{}", hex::encode(b)));
                std::fs::create_dir_all(&p).unwrap();
                Dir(p)
            }
        }
        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
    }

    /// Como lo escribe Facebook: cada byte UTF-8 como \u00XX
    fn fb(s: &str) -> String {
        s.bytes().map(|b| if b < 0x80 { (b as char).to_string() } else { format!("\\u00{b:02x}") }).collect()
    }

    #[test]
    fn tildes() {
        assert_eq!(sin_mojibake("D\u{c3}\u{ad}a de playa en Asturias \u{f0}\u{9f}\u{8c}\u{8a}"), "Día de playa en Asturias 🌊");
        assert_eq!(sin_mojibake("ya está bien"), "ya está bien");
        assert_eq!(sin_mojibake("plain"), "plain");
        // si ya viene bien (caracteres fuera de latin-1) no se toca
        assert_eq!(sin_mojibake("Ã¡ 🌊"), "Ã¡ 🌊");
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
    }

    #[test]
    fn titulos() {
        let mut p = Publicacion { clave: "x".into(), fecha: chrono::DateTime::from_timestamp(1431000000, 0).unwrap().naive_utc(), texto: "https://x.org\nHoy hemos ido a la playa de Poo con los niños y hacía un sol estupendo para bañarse".into(), medios: vec![], enlaces: vec![], lugar: String::new(), descartar: None };
        assert_eq!(titulo(&p), "Hoy hemos ido a la playa de Poo con los niños y hacía un sol…");
        p.texto = String::new();
        assert_eq!(titulo(&p), "Publicación del 7 de mayo de 2015");
        p.medios.push(Medio { uri: "a.jpg".into(), tipo: Tipo::Foto, descripcion: String::new(), ubicacion: None });
        assert_eq!(titulo(&p), "Foto del 7 de mayo de 2015");
    }

    #[test]
    fn rutas_peligrosas() {
        assert!(nombre_seguro("your_facebook_activity/posts/media/a.jpg"));
        for n in ["../a.jpg", "a/../../b", "/etc/passwd", "a\\..\\b", "C:/x", "./a/./b", ""] {
            assert!(!nombre_seguro(n), "{n}");
        }
        assert!(es_fichero_de_publicaciones("your_facebook_activity/posts/your_posts__check_ins__photos_and_videos_1.json"));
        assert!(es_fichero_de_publicaciones("posts/your_posts_1.json"));
        assert!(es_fichero_de_publicaciones("posts/posts_1.json"));
        assert!(!es_fichero_de_publicaciones("posts/other_people's_posts_to_your_timeline.json"));
        assert!(!es_fichero_de_publicaciones("comments_and_reactions/comments.json"));
    }

    #[test]
    fn lee_una_exportacion() {
        let json = format!(
            r#"[
 {{"timestamp": 1431000000, "data": [{{"post": "{}"}}], "title": "Roge ha actualizado su estado.",
   "attachments": [{{"data": [{{"media": {{"uri": "your_facebook_activity/posts/media/Mobile_1/foto.jpg", "description": "{}"}}}},
                             {{"external_context": {{"url": "https://l.facebook.com/l.php?u=https%3A%2F%2Fejemplo.org%2F", "name": "Ejemplo"}}}}]}}]}},
 {{"timestamp": 1431000500, "title": "Roge ha actualizado su foto del perfil.", "attachments": [{{"data": [{{"media": {{"uri": "your_facebook_activity/posts/media/perfil/p.jpg"}}}}]}}]}},
 {{"timestamp": 1431000600, "title": "Roge está con Ana Pérez."}},
 {{"timestamp": 1431000000, "data": [{{"post": "{}"}}], "attachments": [{{"data": [{{"media": {{"uri": "your_facebook_activity/posts/media/Mobile_1/foto.jpg"}}}}]}}]}}
]"#,
            fb("Día de playa con @[1:Ana Pérez]"),
            fb("¡Qué agua!"),
            fb("Día de playa con @[1:Ana Pérez]")
        );
        let (_d, p) = zip_de(&[
            ("your_facebook_activity/posts/your_posts__check_ins__photos_and_videos_1.json", json.as_bytes()),
            ("your_facebook_activity/posts/media/Mobile_1/foto.jpg", b"jpg"),
            ("your_facebook_activity/comments_and_reactions/comments.json", br#"[{"timestamp": 1, "data": [{"post": "comentario ajeno"}]}]"#),
            ("../../fuera.txt", b"x"),
        ]);
        let mut zips = abrir(&[p]).unwrap();
        let (e, indice) = leer(&mut zips).unwrap();
        assert!(!e.es_html);
        assert_eq!(e.publicaciones.len(), 3, "la repetida cuenta una vez y los comentarios no se leen");
        let playa = e.publicaciones.iter().find(|p| p.texto.starts_with("Día")).unwrap();
        assert_eq!(playa.descartar, None);
        assert_eq!(playa.medios[0].descripcion, "¡Qué agua!");
        assert!(playa.medios[0].ubicacion.is_some());
        assert_eq!(playa.enlaces[0].url, "https://ejemplo.org/");
        assert_eq!(titulo(playa), "Día de playa con Ana Pérez");
        let html = cuerpo_html(playa, &[Some(MedioGuardado { url: "https://b.org/imagenes/f.jpg".into(), ancho: 10, alto: 5 })]);
        assert!(html.contains("<img src=\"https://b.org/imagenes/f.jpg\""), "{html}");
        assert!(html.contains("<p>¡Qué agua!</p>") && html.contains("<a href=\"https://ejemplo.org/\">Ejemplo</a>"), "{html}");
        assert!(!html.contains("@[") && !html.contains("facebook.com"), "{html}");
        assert!(e.publicaciones.iter().any(|p| p.descartar == Some("cambio de foto del perfil o de portada")));
        assert!(e.publicaciones.iter().any(|p| p.descartar == Some("solo dice con quién estabas")));
        assert!(indice.buscar("../../fuera.txt").is_none());
        assert!(indice.buscar("posts/media/Mobile_1/foto.jpg").is_some(), "con otro prefijo también la encuentra");
        assert_eq!(leer_foto(&mut zips, playa.medios[0].ubicacion.unwrap()).unwrap(), b"jpg");
    }

    #[test]
    fn videos_de_verdad() {
        let mp4 = [&[0, 0, 0, 0x18][..], b"ftypmp42", &[0u8; 100][..]].concat();
        let (d, p) = zip_de(&[("v.mp4", &mp4), ("falso.mp4", b"<?php echo 1; ?>")]);
        let mut zips = abrir(&[p]).unwrap();
        let dest = d.0.join("v.out");
        assert_eq!(copiar_video(&mut zips, (0, 0), &dest).unwrap(), (mp4.len() as u64, "mp4"));
        assert_eq!(std::fs::read(&dest).unwrap(), mp4);
        assert!(copiar_video(&mut zips, (0, 1), &d.0.join("f.out")).is_err());
    }
}
