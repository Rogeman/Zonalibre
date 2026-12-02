//! Blogs de Movable Type de los que solo queda el HTML publicado (no están en la base antigua):
//! se leen las entradas sueltas (`archives/NNNNNN.html`) con sus comentarios, y los índices
//! (`archives.html`, páginas de mes y de categoría, `index.xml`/`index.rdf`) para saber qué
//! entradas seguían publicadas y en qué categoría estaban. Lo usa `zonalibre importar-html-mt`
//! (src/import_html.rs).
//!
//! - Las páginas están en latin-1 (o cp1252, o UTF-8): se pasan a UTF-8.
//! - Entiende las dos plantillas de entrada de Movable Type 2.x («Posted by … at …» y
//!   «Escrito por … a las …», con `blogbody`/`comments-body`).
//! - De los comentarios solo se guarda el nombre, la web y el texto: nunca el email (los
//!   `mailto:` de la plantilla) ni la IP. El spam de la época se marca como spam (no se publica).
//! - Nada de lo que hay alrededor de la entrada (publicidad, contadores, scripts) entra en ella.

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Duration, NaiveDate, NaiveDateTime};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// Mayor página HTML que se lee
const MAX_PAGINA: u64 = 20 * 1024 * 1024;
/// Ficheros que se miran como mucho en la carpeta del blog
const MAX_FICHEROS: usize = 50_000;

#[derive(Debug, Clone)]
pub struct Comentario {
    pub autor: String,
    /// web del autor (nunca su email)
    pub url: String,
    pub texto: String,
    /// en UTC
    pub fecha: NaiveDateTime,
    pub spam: bool,
}

#[derive(Debug, Clone)]
pub struct Entrada {
    /// número del fichero (013820.html -> 13820)
    pub numero: u64,
    /// su dirección dentro del blog: /archives/013820.html
    pub ruta: String,
    pub titulo: String,
    /// en UTC
    pub fecha: NaiveDateTime,
    pub autor: String,
    /// HTML del texto
    pub cuerpo: String,
    /// HTML de la continuación («extended entry»), si tiene
    pub extendido: String,
    pub categorias: Vec<String>,
    pub comentarios: Vec<Comentario>,
    /// sale en algún índice del blog (archivo, meses, categorías, feeds); si no, el autor la
    /// había borrado y solo quedaba la página vieja
    pub listada: bool,
}

/// Lo que se sabe del blog a partir de su HTML.
pub struct BlogHtml {
    pub titulo: String,
    pub descripcion: String,
    /// de la más antigua a la más nueva
    pub entradas: Vec<Entrada>,
    /// entradas enlazadas desde archives.html
    pub en_archivo: usize,
    /// entradas que salen en los feeds
    pub en_feeds: usize,
    /// enlazadas en archives.html o en los feeds sin página propia
    pub perdidas: Vec<String>,
    /// páginas con número que no se han podido leer como entrada
    pub ilegibles: Vec<String>,
    /// entradas cuya página suelta no servía y se han sacado de un archivo mensual o de categoría
    pub de_archivos: usize,
    /// diferencia horaria del blog (horas), sacada de las fechas completas de las entradas
    pub desfase_horas: i64,
    /// comienzos de URL que son el propio blog
    pub bases: Vec<String>,
    ficheros: HashMap<String, PathBuf>,
}

impl BlogHtml {
    /// Fichero de la carpeta del blog por su ruta relativa (ya en UTF-8, con «/»).
    /// Si no está tal cual, se busca sin distinguir mayúsculas.
    pub fn fichero(&self, rel: &str) -> Option<&Path> {
        let rel = rel.trim_start_matches('/');
        if let Some(p) = self.ficheros.get(rel) {
            return Some(p);
        }
        let bajo = rel.to_lowercase();
        let mut it = self.ficheros.iter().filter(|(k, _)| k.to_lowercase() == bajo);
        match (it.next(), it.next()) {
            (Some((_, p)), None) => Some(p),
            _ => None,
        }
    }

    /// Si `rel` es una página que solo enseña una imagen (las «ventanas» de fotos de MT), esa imagen.
    pub fn imagen_de_ventana(&self, rel: &str) -> Option<String> {
        let p = self.fichero(rel)?;
        let h = leer_pagina(p).ok()?;
        let cuerpo = sin_bloques(cuerpo_de(&h));
        let imgs: Vec<_> = IMG_SRC.captures_iter(&cuerpo).collect();
        if imgs.len() != 1 || !crate::render::sin_etiquetas(&cuerpo).trim().is_empty() {
            return None;
        }
        let src = imgs[0].get(1).or(imgs[0].get(2))?.as_str();
        let dir = rel.rsplit_once('/').map(|x| x.0).unwrap_or("");
        match destino(src, dir, &self.bases) {
            Destino::Interno(r, _) if es_imagen(&r) => Some(r),
            _ => None,
        }
    }
}

// ------------------------------------------------------------ texto

/// Bytes de una página vieja -> texto (UTF-8 si lo es; si no, cp1252/latin-1)
pub fn decodificar(b: &[u8]) -> String {
    crate::import_mt::dec(b)
}

fn leer_pagina(p: &Path) -> Result<String> {
    let m = std::fs::symlink_metadata(p)?;
    if !m.is_file() || m.len() > MAX_PAGINA {
        bail!("{} no es una página normal", p.display());
    }
    Ok(decodificar(&std::fs::read(p)?))
}

/// HTML -> texto (entidades resueltas, sin etiquetas, espacios juntos)
fn texto(h: &str) -> String {
    crate::import_mt::html_to_text(h).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Lo que hay dentro de <body …>
fn cuerpo_de(h: &str) -> &str {
    static BODY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<body\b[^>]*>").unwrap());
    BODY.find(h).map(|m| &h[m.end()..]).unwrap_or(h)
}

/// Quita scripts, noscripts, estilos y comentarios HTML
fn sin_bloques(h: &str) -> String {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<script\b.*?</script\s*>|<noscript\b.*?</noscript\s*>|<style\b.*?</style\s*>|<!--.*?-->").unwrap());
    RE.replace_all(h, "").into_owned()
}

/// Restos de la plantilla vieja que se colaban en los textos: scripts (publicidad de e-planning y
/// cdmetrix, popunders, zlpowered), contadores, iframes y enlaces o imágenes del reproductor
/// radio.blog y de los contadores.
pub fn limpiar(h: &str) -> String {
    static VACIOS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?is)<(iframe|object|applet|embed)\b[^>]*>(.*?</(iframe|object|applet)\s*>)?|<script\b[^>]*/>|<link\b[^>]*>|<meta\b[^>]*>").unwrap()
    });
    static BASURA: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)radio\.blog|pphlogger|contador|e-planning|eplanning|cdmetrix|zlpowered|zl\.php|popunder|nedstat|statcounter|sitemeter").unwrap()
    });
    let h = sin_bloques(h);
    let h = VACIOS.replace_all(&h, "").into_owned();
    // imágenes y enlaces que apuntan a esas cosas
    let mut quitar = HashMap::new();
    for c in ATRIBUTO.captures_iter(&h) {
        let v = c.get(2).or(c.get(3)).map(|m| m.as_str()).unwrap_or("");
        if BASURA.is_match(v) {
            quitar.insert(v.to_string(), None);
        }
    }
    reescribir(&h, &quitar)
}

// ------------------------------------------------------------ fechas

const MESES: [(&str, u32); 28] = [
    ("enero", 1), ("febrero", 2), ("marzo", 3), ("abril", 4), ("mayo", 5), ("junio", 6), ("julio", 7), ("agosto", 8),
    ("septiembre", 9), ("setiembre", 9), ("octubre", 10), ("noviembre", 11), ("diciembre", 12),
    ("january", 1), ("february", 2), ("march", 3), ("april", 4), ("may", 5), ("june", 6), ("july", 7), ("august", 8),
    ("september", 9), ("october", 10), ("november", 11), ("december", 12), ("sept", 9), ("sep", 9), ("oct", 10),
];

/// Una fecha de Movable Type como se escribía en las páginas: «Enero 12, 2004 03:30 PM»,
/// «January  8, 2005 05:34 AM» o con 24 horas («Marzo 3, 2004 17:29»). En la hora del blog.
pub fn fecha_mt(s: &str) -> Option<NaiveDateTime> {
    let c = FECHA.captures(s)?;
    let mes = c[1].to_lowercase();
    let mes = MESES.iter().find(|(n, _)| *n == mes || (mes.len() >= 3 && n.starts_with(&mes)))?.1;
    let dia: u32 = c[2].parse().ok()?;
    let ano: i32 = c[3].parse().ok()?;
    let mut h: u32 = c[4].parse().ok()?;
    let m: u32 = c[5].parse().ok()?;
    match c.get(6).map(|x| x.as_str().replace('.', "").to_ascii_uppercase()) {
        Some(ap) if ap == "PM" && h < 12 => h += 12,
        Some(ap) if ap == "AM" && h == 12 => h = 0,
        _ => {}
    }
    NaiveDate::from_ymd_opt(ano, mes, dia)?.and_hms_opt(h, m, 0)
}

static FECHA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b([a-záéíóú]{3,10})\.?\s+(\d{1,2}),\s+(\d{4})\s+(\d{1,2}):(\d{2})(?::\d{2})?\s*([ap]\.?m\.?)?").unwrap());

/// dc:date="2004-01-12T15:30:35+01:00" -> (hora UTC, desfase en horas)
fn fecha_iso(s: &str) -> Option<(NaiveDateTime, i64)> {
    let d = DateTime::parse_from_rfc3339(s.trim()).ok()?;
    Some((d.naive_utc(), (d.offset().local_minus_utc() / 3600) as i64))
}

// ------------------------------------------------------------ enlaces

/// Atributos src/href (con comillas dobles o simples)
static ATRIBUTO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)\b(src|href)\s*=\s*(?:"([^"]*)"|'([^']*)')"#).unwrap());
static IMG_SRC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)<img\b[^>]*\bsrc\s*=\s*(?:"([^"]*)"|'([^']*)')"#).unwrap());

/// Adónde lleva un enlace de una página del blog viejo
#[derive(Debug, PartialEq)]
pub enum Destino {
    /// a un fichero de la carpeta del blog: (ruta relativa a la carpeta, con «/», sin «#…»; fragmento)
    Interno(String, String),
    /// a otro sitio (se deja como está)
    Fuera,
}

/// `valor`: el src/href tal cual; `dir`: carpeta de la página dentro del blog (p. ej. «archives»);
/// `bases`: comienzos de URL que son el propio blog («http://www.zonalibre.org/blog/jasp/»...), en minúsculas.
pub fn destino(valor: &str, dir: &str, bases: &[String]) -> Destino {
    let v = crate::importar::entidades(valor.trim());
    if v.is_empty() || v.starts_with('#') {
        return Destino::Fuera;
    }
    let bajo = v.to_ascii_lowercase();
    let resto = if let Some(b) = bases.iter().find(|b| bajo.starts_with(b.as_str())) {
        v[b.len()..].to_string()
    } else if bajo.contains(':') || bajo.starts_with("//") || bajo.starts_with("www.") {
        return Destino::Fuera; // otra web (o mailto:, javascript:...)
    } else if let Some(b) = bases.iter().find_map(|b| b.find("://").and_then(|i| b[i + 3..].find('/').map(|j| &b[i + 3 + j..]))).filter(|p| bajo.starts_with(p)) {
        // /blog/jasp/... (absoluta en el mismo servidor)
        v[b.len()..].to_string()
    } else if v.starts_with('/') {
        return Destino::Fuera; // otra parte del servidor viejo
    } else if dir.is_empty() {
        v.clone()
    } else {
        format!("{dir}/{v}")
    };
    let (camino, frag) = match resto.split_once('#') {
        Some((a, b)) => (a.to_string(), b.to_string()),
        None => (resto, String::new()),
    };
    let camino = camino.split('?').next().unwrap_or("");
    let camino = decodificar(&porcentaje_bytes(camino));
    // ./ y ../
    let mut partes: Vec<&str> = Vec::new();
    for p in camino.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                if partes.pop().is_none() {
                    return Destino::Fuera;
                }
            }
            p => partes.push(p),
        }
    }
    let rel = partes.join("/");
    if rel.contains('\\') || rel.contains('\0') {
        return Destino::Fuera;
    }
    Destino::Interno(rel, frag)
}

/// %XX -> bytes (los nombres viejos pueden venir en latin-1)
fn porcentaje_bytes(s: &str) -> Vec<u8> {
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
        out.push(b[i]);
        i += 1;
    }
    out
}

pub fn es_imagen(rel: &str) -> bool {
    let r = rel.to_ascii_lowercase();
    [".jpg", ".jpeg", ".png", ".gif", ".webp"].iter().any(|e| r.ends_with(e))
}

/// Todos los src/href de un trozo de HTML (tal cual están escritos)
pub fn enlaces(h: &str) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    for c in ATRIBUTO.captures_iter(h) {
        let x = c.get(2).or(c.get(3)).map(|m| m.as_str().to_string()).unwrap_or_default();
        if !v.contains(&x) {
            v.push(x);
        }
    }
    v
}

/// Cambia cada src/href que esté en `cambios` por su dirección nueva; si es None, quita la
/// imagen o el enlace (dejando su texto).
pub fn reescribir(h: &str, cambios: &HashMap<String, Option<String>>) -> String {
    if cambios.is_empty() {
        return h.to_string();
    }
    static ETIQUETA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<(a|img)\b[^>]*>|</a\s*>").unwrap());
    let valor = |c: &regex::Captures| c.get(2).or(c.get(3)).map(|x| x.as_str().to_string()).unwrap_or_default();
    let mut out = String::with_capacity(h.len());
    let mut ult = 0;
    // <a> abiertos: ¿se ha quitado? (para quitar también su </a>)
    let mut abiertos: Vec<bool> = Vec::new();
    for m in ETIQUETA.find_iter(h) {
        out.push_str(&h[ult..m.start()]);
        ult = m.end();
        let t = m.as_str();
        if t.starts_with("</") {
            if !abiertos.pop().unwrap_or(false) {
                out.push_str(t);
            }
            continue;
        }
        let es_img = t[1..].to_ascii_lowercase().starts_with("img");
        let principal = if es_img { "src" } else { "href" };
        let quitar = ATRIBUTO.captures_iter(t).any(|c| c[1].eq_ignore_ascii_case(principal) && matches!(cambios.get(&valor(&c)), Some(None)));
        if !es_img {
            abiertos.push(quitar);
        }
        if quitar {
            continue;
        }
        out.push_str(&ATRIBUTO.replace_all(t, |c: &regex::Captures| match cambios.get(&valor(c)) {
            Some(Some(n)) => format!("{}=\"{}\"", &c[1], crate::render::escape(n)),
            _ => c[0].to_string(),
        }));
    }
    out.push_str(&h[ult..]);
    out
}

// ------------------------------------------------------------ spam

/// ¿Spam de la época? (pornografía, farmacia, casinos, préstamos...). Se buscan palabras de spam
/// en el nombre, la web y el texto; con muchas, es spam; con alguna, si el texto no está en
/// castellano (el spam venía en inglés) y no es un comentario de dos palabras.
pub fn es_spam(autor: &str, url: &str, texto: &str) -> bool {
    static PALABRAS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)sex|porn|shemale|viagra|casino|poker|xxx|nude|naked|cialis|phentermine|pills|tramadol|ringtone|gambl|levitra|holdem|hentai|tranny|incest|valium|xanax|pharm|mortgage|refinanc|blackjack|pantyhose|bondage|fetish|\bscat\b|\bgays?\b|lesbian|\bteens?\b|\bhgh\b|penis|bestiality|beastiality|\brape\b|pissing|celebs|pictures|wallpaper|replica|payday|debt consolidation|online-?pharmacy|fleshlight").unwrap()
    });
    const ES: &[&str] = &[
        "que", "de", "la", "el", "en", "y", "los", "las", "un", "una", "por", "para", "con", "es", "lo", "se", "mi", "tu", "su",
        "al", "del", "pero", "mas", "más", "muy", "como", "si", "ya", "yo", "eso", "esto", "este", "esta", "hay", "ha", "está",
        "todo", "bien", "gracias", "hola", "jaja", "jeje", "así", "asi", "también", "tambien", "porque", "cuando", "donde",
        "aquí", "aqui", "tengo", "ser", "fue", "era", "nos", "les", "vez", "mucho", "sin", "sobre", "ni",
    ];
    let fuera = if url.starts_with("http") { url } else { "" };
    let n = PALABRAS.find_iter(&format!("{autor} {fuera} {texto}")).count();
    if n >= 4 {
        return true;
    }
    let bajo = texto.to_lowercase();
    let palabras: Vec<&str> = bajo.split(|c: char| !c.is_alphabetic()).filter(|w| !w.is_empty()).collect();
    let es = palabras.iter().filter(|w| ES.contains(w)).count() as f64 / palabras.len().max(1) as f64;
    let tildes = bajo.chars().any(|c| "áéíóúñ¿¡".contains(c));
    n >= 1 && palabras.len() >= 3 && es < 0.08 && !tildes
}

// ------------------------------------------------------------ páginas

/// Una entrada recién leída (sin las categorías ni si está listada)
struct Leida {
    titulo: String,
    autor: String,
    /// en hora del blog si no hay fecha completa; con fecha completa, en UTC
    fecha: NaiveDateTime,
    utc: bool,
    desfase: Option<i64>,
    cuerpo: String,
    extendido: String,
    comentarios: Vec<(String, String, String, NaiveDateTime)>,
    titulo_blog: String,
}

static TITLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<title\b[^>]*>(.*?)</title\s*>").unwrap());
/// La caja con el texto de la entrada, en plantillas sin título marcado
static CAJA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?is)<(?:div|td|span|p)\b[^>]*?\bclass\s*=\s*"?(?:blogbody|entry-body|entrybody|entry-content|entrada|post-body)"?(?:\s[^>]*)?>"#).unwrap());
static H3: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<h3\b[^>]*>(.*?)</h3\s*>").unwrap());
/// Títulos marcados por la plantilla: <h3 class="title">, <div class="title">, <span class="titulo">...
static TITULO_CLASE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<(h[1-6]|div|span|td|p)\b[^>]*?\bclass\s*=\s*"?(?:title|titulo|entrytitle|entry-title|posttitle)"?(?:\s[^>]*)?>(.*?)</(?:h[1-6]|div|span|td|p)\s*>"#).unwrap()
});
/// Otros <h1>/<h2> (plantillas que ponen ahí el título de la entrada)
static H12: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<h[12]\b([^>]*)>(.*?)</h[12]\s*>").unwrap());
/// Cabecera con la fecha del día: <h2 class="date">, <div class="fecha">...
static FECHA_CAB: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<(?:h[1-6]|div|span|td|p)\b[^>]*?\bclass\s*=\s*"?(?:date|fecha|dateheader|date-header|datetime|dia)"?(?:\s[^>]*)?>(.*?)</(?:h[1-6]|div|span|td|p)\s*>|<h2\s*>(.*?)</h2\s*>"#).unwrap()
});
static POSTED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?is)<(p|span|div)\b[^>]*?\b(?:class|id)\s*=\s*"?posted"?[\s>/]"#).unwrap());
/// Sin línea «posted»: la entrada acaba donde empiezan los comentarios
static COMENTARIOS_INI: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?is)<a\s+name\s*=\s*"?comments"?|\bid\s*=\s*"?(?:comments"?[\s>]|c\d+")|class\s*=\s*"?comments-|mt-comments\.cgi"#).unwrap());
static FIN_POSTED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)</(?:p|span|div|td)\s*>").unwrap());
static HORA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(\d{1,2}):(\d{2})(?::\d{2})?\s*([ap])?\.?\s*m?\.?\b").unwrap());
static DIA_MES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b([a-záéíóú]{3,10})\.?\s+(\d{1,2}),?\s+(\d{4})\b").unwrap());
static DIA_LARGO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(\d{1,2})\s+(?:de\s+)?([a-záéíóú]{3,10})\.?,?\s+(?:(?:de|del)\s+)?(\d{4})\b").unwrap());
static DIA_PUNTOS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(\d{1,2})[./](\d{1,2})[./](\d{2}|\d{4})\b").unwrap());
static ENLACE_PROPIO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)archives/0*(\d{1,9})\.(?:html?|php|shtml)").unwrap());
static MAS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?is)<div\s+id\s*=\s*"a\d+more"\s*>|<a\s+name\s*=\s*"more"\s*>\s*</a>|<a\s+id\s*=\s*"more"\s*>\s*</a>"#).unwrap());
/// Comentarios: el texto y la firma (que se lee con `firma`)
static COMENTARIO_A: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?is)<div\s+id\s*=\s*"c\d+"\s*>(.*?)</div>\s*<p\s+class\s*=\s*"posted"\s*>(.*?)</p\s*>"#).unwrap());
static COMENTARIO_B: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<(?:div|td)\s+class\s*=\s*"comments-body"\s*>(.*?)<(?:span|div|p)\s+class\s*=\s*"comments-post"\s*>(.*?)</(?:span|div|p)\s*>"#).unwrap()
});
static DC_DATE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)dc:date(?:>|\s*=\s*")\s*(\d{4}-\d\d-\d\dT[0-9:]+(?:Z|[+-]\d\d:\d\d))"#).unwrap());
static DC_TITLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?is)<dc:title>(.*?)</dc:title>|dc:title\s*=\s*"([^"]*)""#).unwrap());
static H1: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<h1\b[^>]*>(.*?)</h1\s*>").unwrap());
static HREF_A: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?is)<a\b[^>]*\bhref\s*=\s*(?:"([^"]*)"|'([^']*)')"#).unwrap());

/// Enlace a una entrada del propio blog (el permalink del comentario, no la web de quien comenta)
fn es_enlace_a_entrada(u: &str) -> bool {
    ENLACE_PROPIO.is_match(u) && u.contains("zonalibre.org")
}

/// Corta un texto a n bytes como mucho, sin partir un carácter
fn corta(s: &str, n: usize) -> &str {
    if s.len() <= n {
        return s;
    }
    let mut i = n;
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    &s[..i]
}

fn mes_de(nombre: &str) -> Option<u32> {
    let m = nombre.to_lowercase();
    MESES.iter().find(|(n, _)| *n == m || (m.len() >= 3 && n.starts_with(&m))).map(|x| x.1)
}

/// El día de un texto: «Octubre 14, 2003», «20 de Agosto de 2003» o «04.17.04» (mes.día.año, como sacaba MT)
fn dia_de(t: &str) -> Option<NaiveDate> {
    for c in DIA_MES.captures_iter(t) {
        if let (Some(m), Ok(d), Ok(a)) = (mes_de(&c[1]), c[2].parse(), c[3].parse()) {
            if let Some(f) = NaiveDate::from_ymd_opt(a, m, d) {
                return Some(f);
            }
        }
    }
    for c in DIA_LARGO.captures_iter(t) {
        if let (Some(m), Ok(d), Ok(a)) = (mes_de(&c[2]), c[1].parse(), c[3].parse()) {
            if let Some(f) = NaiveDate::from_ymd_opt(a, m, d) {
                return Some(f);
            }
        }
    }
    // «DÍA 240 DEL AÑO 2003: un 28 de Agosto cualquiera»: el año suelto en otra parte
    static DIA_SIN_ANO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(\d{1,2})\s+de\s+([a-záéíóú]{3,10})\b").unwrap());
    static ANO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(19[89]\d|20[0-2]\d)\b").unwrap());
    if let (Some(c), Some(a)) = (DIA_SIN_ANO.captures(t), ANO.captures(t)) {
        if let (Some(m), Ok(d), Ok(a)) = (mes_de(&c[2]), c[1].parse(), a[1].parse()) {
            if let Some(f) = NaiveDate::from_ymd_opt(a, m, d) {
                return Some(f);
            }
        }
    }
    let c = DIA_PUNTOS.captures(t)?;
    let (x, y): (u32, u32) = (c[1].parse().ok()?, c[2].parse().ok()?);
    let mut a: i32 = c[3].parse().ok()?;
    if a < 100 {
        a += 2000;
    }
    let (m, d) = if x > 12 { (y, x) } else { (x, y) };
    NaiveDate::from_ymd_opt(a, m, d)
}

/// Hora de un texto («08:19 PM», «21:05»); también dónde empieza
fn hora_de(t: &str) -> Option<(u32, u32, usize)> {
    let c = HORA.captures(t)?;
    let mut h: u32 = c[1].parse().ok()?;
    let m: u32 = c[2].parse().ok()?;
    match c.get(3).map(|x| x.as_str().to_ascii_lowercase()) {
        Some(ap) if ap == "p" && h < 12 => h += 12,
        Some(ap) if ap == "a" && h == 12 => h = 0,
        _ => {}
    }
    (h < 24 && m < 60).then_some((h, m, c.get(0)?.start()))
}

/// Quién firmó, a partir del texto de la línea «posted» que va antes de la fecha:
/// «Escrito por Fulano a las», «Garabateado por Fulano», «·· Escribió fulano, el», «fulano»...
fn autor_de(antes: &str) -> String {
    static FINAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)[\s,|\-–·:]*(?:\b(?:a las|at|el|on|en|the|de|del|lunes|martes|miércoles|miercoles|jueves|viernes|sábado|sabado|domingo|monday|tuesday|wednesday|thursday|friday|saturday|sunday)\b[\s,|\-–·:]*)*$").unwrap());
    static INICIO: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^.*?\b(?:(?:posted|escrito|publicado|enviado|\w+ado)\s+(?:por|by)|por|by|escribió|escribio|autora?)\b\s*:?\s*").unwrap());
    let mut t = antes.replace('\u{a0}', " ");
    for _ in 0..3 {
        t = FINAL.replace(&t, "").to_string();
    }
    let t = INICIO.replace(&t, "").to_string();
    let t = t.trim_matches(|c: char| c.is_whitespace() || ",|-–·:.".contains(c)).to_string();
    if t.chars().count() > 60 { String::new() } else { t }
}

/// Fecha y autor de una firma («Escrito por Fulano a las Enero 3, 2004 10:00 PM», «Fulano, el 7 de Octubre de 2004 a las 02 AM»...).
/// Si la firma solo trae la hora, el día sale de `cabecera` (la fecha de encima de la entrada).
fn firma(txt: &str, cabecera: &str) -> (Option<NaiveDateTime>, String) {
    if let Some(m) = FECHA.find(txt) {
        if let Some(f) = fecha_mt(m.as_str()) {
            return (Some(f), autor_de(&txt[..m.start()]));
        }
    }
    let dia = dia_de(txt).or_else(|| dia_de(cabecera));
    let (h, mi, pos) = hora_de(txt).or_else(|| hora_de(cabecera).map(|(h, m, _)| (h, m, txt.len()))).unwrap_or((12, 0, txt.len()));
    let antes_dia = [DIA_MES.find(txt), DIA_LARGO.find(txt), DIA_PUNTOS.find(txt)].into_iter().flatten().map(|m| m.start()).min().unwrap_or(pos).min(pos);
    (dia.and_then(|d| d.and_hms_opt(h, mi, 0)), autor_de(&txt[..antes_dia]))
}

/// Lee una página de entrada suelta (archives/<num>.html). None: no tiene pinta de entrada.
/// `de_archivo`: la página es un archivo mensual o de categoría con varias entradas: solo vale la que enlaza a `num`.
fn leer_entrada(html: &str, num: u64, de_archivo: bool) -> Option<Leida> {
    let cuerpo_pag = cuerpo_de(html);
    let off = html.len() - cuerpo_pag.len();
    // Algunas páginas viejas muestran varias entradas: entonces vale la que enlaza a sí misma desde su «posted»
    // (las de los comentarios no cuentan: algunas plantillas firman también los comentarios con class="posted")
    let ini_coment = COMENTARIOS_INI.find(cuerpo_pag).map(|m| m.start()).unwrap_or(cuerpo_pag.len());
    let mut posteds: Vec<_> = POSTED.find_iter(cuerpo_pag).filter(|m| m.start() < ini_coment).collect();
    if posteds.is_empty() {
        // la línea de la entrada puede ir también tras el formulario... o no haber: entonces se mira la primera
        posteds.extend(POSTED.find(cuerpo_pag));
    }
    let fin_de = |m: &regex::Match| -> &str {
        let t = &cuerpo_pag[m.end()..];
        let t = corta(t, 1500);
        FIN_POSTED.find(t).map(|f| &t[..f.start()]).unwrap_or(t)
    };
    // una sola entrada que enlaza a otra: la página se sobrescribió con otra entrada (no es esta)
    if posteds.len() == 1 && !de_archivo {
        let nums: Vec<u64> = ENLACE_PROPIO.captures_iter(fin_de(&posteds[0])).filter_map(|c| c[1].parse().ok()).collect();
        if !nums.is_empty() && !nums.contains(&num) {
            return None;
        }
    }
    let elegido = if posteds.len() > 1 || de_archivo {
        let propio = posteds.iter().position(|m| {
            ENLACE_PROPIO.captures_iter(fin_de(m)).any(|c| c[1].parse::<u64>().ok() == Some(num))
        });
        Some(propio?)
    } else {
        None
    };
    // el título: el último marcado como tal antes del «posted» que vale
    let limite = match elegido {
        Some(i) => posteds[i].start(),
        None => posteds.first().map(|m| m.start()).unwrap_or(cuerpo_pag.len()),
    };
    let desde = match elegido {
        Some(i) if i > 0 => posteds[i - 1].end(),
        _ => 0,
    };
    let ventana = &cuerpo_pag[desde..limite];
    // (un título vacío vale, pero solo si no hay otro con texto)
    let primero_que = |re: &Regex, grupo: usize, todos: bool, vacio: bool| -> Option<(usize, usize, String)> {
        let mut it = re.captures_iter(ventana).filter_map(|c| {
            let g = c.get(grupo)?;
            let t = texto(g.as_str());
            ((vacio || !t.is_empty()) && !t.eq_ignore_ascii_case("comentarios")).then(|| (c.get(0).unwrap().start(), c.get(0).unwrap().end(), t))
        });
        if todos { it.last() } else { it.next() }
    };
    let hay_posted = !posteds.is_empty();
    // <h4><a name="003052"></a>Título</h4>: el ancla con el número de la entrada
    let ancla = Regex::new(&format!(r#"(?is)<(?:h[1-6]|div|span|p)\b[^>]*>\s*<a\s+(?:name|id)\s*=\s*"?0*{num}"?\s*>\s*</a>(.*?)</(?:h[1-6]|div|span|p)\s*>"#)).ok();
    let (t_ini, t_fin, mut titulo) = ancla
        .as_ref()
        .and_then(|re| primero_que(re, 1, false, true))
        .or_else(|| primero_que(&TITULO_CLASE, 2, hay_posted, false))
        .or_else(|| primero_que(&TITULO_CLASE, 2, hay_posted, true))
        .or_else(|| primero_que(&H3, 1, false, false))
        .or_else(|| primero_que(&H3, 1, false, true))
        .or_else(|| {
            // <h1>/<h2> sin clase de fecha, que no sea el nombre del blog (el primer <h1>)
            let primer_h1 = H1.find(cuerpo_pag).map(|m| m.start());
            H12.captures_iter(ventana)
                .filter(|c| !c[1].to_ascii_lowercase().contains("date") && Some(desde + c.get(0).unwrap().start()) != primer_h1)
                .filter_map(|c| {
                    let t = texto(&c[2]);
                    (!t.is_empty() && dia_de(&t).is_none()).then(|| (c.get(0).unwrap().start(), c.get(0).unwrap().end(), t))
                })
                .last()
        })
        .or_else(|| {
            // sin título marcado: la entrada empieza en la caja del texto (<td class="blogbody">...) y el título sale de <title>
            CAJA.find(ventana).map(|m| (m.start(), m.end(), String::new()))
        })?;
    let ini = off + desde + t_fin;
    // dónde acaba la entrada: el «posted», o si no hay, el principio de los comentarios
    let (fin, posted_txt, tras) = match elegido.or(if posteds.is_empty() { None } else { Some(0) }) {
        Some(i) => {
            let m = posteds[i];
            (off + m.start(), texto(fin_de(&m)), off + m.end())
        }
        None => {
            let m = COMENTARIOS_INI.find_at(html, ini)?;
            (m.start(), String::new(), m.start())
        }
    };
    if fin < ini {
        return None;
    }
    let zona = &html[ini..fin];
    // la fecha: la del «posted»; si solo trae la hora, el día sale de la cabecera de fecha de encima
    let cabecera = FECHA_CAB
        .captures_iter(&cuerpo_pag[..desde + t_ini])
        .filter_map(|c| c.get(1).or(c.get(2)).map(|g| texto(g.as_str())))
        .filter(|t| dia_de(t).is_some())
        .last()
        .unwrap_or_default();
    let (local, autor) = firma(&posted_txt, &cabecera);
    let (cuerpo, extendido) = match MAS.find(zona) {
        Some(m) => (&zona[..m.start()], &zona[m.end()..]),
        None => (zona, ""),
    };
    // la continuación va dentro de <div id="more"> … </div></div> en la plantilla clásica
    let mut ext = extendido.trim().to_string();
    if let Some(r) = ext.strip_prefix("<div id=\"more\">") {
        ext = r.trim().to_string();
    }
    for _ in 0..2 {
        if ext.to_ascii_lowercase().ends_with("</div>") {
            ext = ext[..ext.len() - 6].trim_end().to_string();
        }
    }
    // fecha completa, con su zona horaria, si la plantilla la dejó en el RDF (solo si la página es de una entrada)
    let dc = if posteds.len() > 1 || de_archivo { None } else { DC_DATE.captures(html).and_then(|c| fecha_iso(&c[1])) };
    let (fecha, utc, desfase) = match (dc, local) {
        (Some((f, d)), _) => (f, true, Some(d)),
        (None, Some(l)) => (l, false, None),
        (None, None) => return None,
    };
    if titulo.is_empty() {
        titulo = DC_TITLE.captures(html).and_then(|c| c.get(1).or(c.get(2)).map(|m| texto(m.as_str()))).unwrap_or_default();
    }
    if titulo.is_empty() {
        // <title>Nombre del blog: Título de la entrada</title>
        let blog = H1.captures(cuerpo_pag).map(|c| texto(&c[1])).unwrap_or_default();
        titulo = TITLE
            .captures(html)
            .map(|c| texto(&c[1]))
            .map(|t| match t.split_once(':') {
                Some((_, d)) => d.trim().to_string(),
                None if t == blog => String::new(),
                None => t,
            })
            .unwrap_or_default();
    }
    // comentarios: desde donde acaba la entrada
    let resto = &html[tras..];
    let mut comentarios = Vec::new();
    for re in [&*COMENTARIO_A, &*COMENTARIO_B] {
        for c in re.captures_iter(resto) {
            let pie = &c[2];
            let url = HREF_A
                .captures_iter(pie)
                .filter_map(|h| h.get(1).or(h.get(2)).map(|m| crate::importar::entidades(m.as_str().trim())))
                .find(|u| (u.starts_with("http://") || u.starts_with("https://")) && !es_enlace_a_entrada(u))
                .unwrap_or_default();
            let (Some(f), quien) = firma(&texto(pie), "") else { continue };
            // el formulario de comentar también va en una caja comments-body: sin texto no es comentario
            let cuerpo = crate::import_mt::html_to_text(&sin_bloques(&c[1]));
            if cuerpo.trim().is_empty() {
                continue;
            }
            comentarios.push((quien, url, cuerpo, f));
        }
    }
    let titulo_blog = H1.captures(cuerpo_pag).map(|c| texto(&c[1])).unwrap_or_default();
    Some(Leida {
        titulo,
        autor,
        fecha,
        utc,
        desfase,
        cuerpo: cuerpo.trim().to_string(),
        extendido: ext,
        comentarios,
        titulo_blog,
    })
}

/// El nombre que tenía la carpeta cuando el blog estaba vivo: al darlos de baja se renombraban
/// con la fecha detrás (scalope.270407, nomascarne241005) o con un apaño (lametonesdeamor_sitemeter)
pub fn carpeta_original(carpeta: &str) -> String {
    static SUFIJO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(.+?)(?:[._-]?\d{6,8}|_sitemeter)$").unwrap());
    SUFIJO.captures(carpeta).map(|c| c[1].to_string()).unwrap_or_else(|| carpeta.to_string())
}

/// Comienzos de URL que son el propio blog
pub fn bases_del_blog(carpeta: &str) -> Vec<String> {
    let mut v = Vec::new();
    let original = carpeta_original(carpeta);
    let nombres = if original == carpeta { vec![carpeta.to_ascii_lowercase()] } else { vec![original.to_ascii_lowercase(), carpeta.to_ascii_lowercase()] };
    for c in nombres {
        for esq in ["http://", "https://"] {
            for host in ["www.zonalibre.org", "zonalibre.org"] {
                v.push(format!("{esq}{host}/blog/{c}/"));
            }
            v.push(format!("{esq}{c}.zonalibre.org/"));
        }
    }
    v
}

/// Número de una página de entrada suelta (archives/013820.html -> 13820)
fn numero_de(rel: &str) -> Option<u64> {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^archives/(\d{1,9})\.(?:html?|php|shtml)$").unwrap());
    RE.captures(rel).and_then(|c| c[1].parse().ok())
}

/// Lista los ficheros de la carpeta (sin seguir enlaces simbólicos), con su nombre en UTF-8
fn indexar(raiz: &Path) -> Result<HashMap<String, PathBuf>> {
    let mut out = HashMap::new();
    let mut pendientes = vec![(raiz.to_path_buf(), String::new(), 0)];
    while let Some((dir, rel, nivel)) = pendientes.pop() {
        for e in std::fs::read_dir(&dir).with_context(|| format!("leyendo {}", dir.display()))? {
            let e = e?;
            let t = e.file_type()?;
            let nombre = decodificar(e.file_name().as_encoded_bytes());
            let r = if rel.is_empty() { nombre } else { format!("{rel}/{nombre}") };
            if t.is_dir() && nivel < 6 {
                pendientes.push((e.path(), r, nivel + 1));
            } else if t.is_file() {
                out.insert(r, e.path());
                if out.len() > MAX_FICHEROS {
                    bail!("demasiados ficheros en {}", raiz.display());
                }
            }
        }
    }
    Ok(out)
}

/// Lee la carpeta de un blog viejo (la que tenía en /blog/<carpeta>/).
pub fn leer(raiz: &Path) -> Result<BlogHtml> {
    let carpeta = raiz.file_name().map(|n| decodificar(n.as_encoded_bytes())).unwrap_or_default();
    let bases = bases_del_blog(&carpeta);
    let ficheros = indexar(raiz)?;

    // índices: qué entradas seguían publicadas y sus categorías
    let mut listadas: HashSet<u64> = HashSet::new();
    let mut en_archivo: HashSet<u64> = HashSet::new();
    let mut en_feeds: HashSet<u64> = HashSet::new();
    let mut categorias: HashMap<u64, Vec<String>> = HashMap::new();
    let mut anadir_cat = |n: u64, c: &str| {
        let c = texto(c);
        if !c.is_empty() {
            let v = categorias.entry(n).or_default();
            if !v.contains(&c) {
                v.push(c);
            }
        }
    };
    // archives/013820.html, o el ancla en el archivo mensual (archives/2004_01.html#016371)
    static ENLACE_ENTRADA: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)archives/(?:(\d{1,9})\.(?:html?|php|shtml)|\d{4}_\d\d(?:_\d\d)?\.(?:html?|php)#a?(\d{6,9})\b)").unwrap()
    });
    // y el ancla de cada entrada dentro de los archivos mensuales: <a name="016371"></a>
    static ANCLA_ENTRADA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)<a\s+(?:name|id)\s*=\s*"a?(\d{6,9})""#).unwrap());
    let num_de = |c: &regex::Captures| c.get(1).or(c.get(2)).and_then(|m| m.as_str().parse::<u64>().ok());
    static RDF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<rdf:Description\b(.*?)/?>").unwrap());
    static ABOUT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)rdf:about\s*=\s*"[^"]*?(?:#a?|archives/)(\d{1,9})(?:\.html?)?""#).unwrap());
    static SUBJECT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)dc:subject\s*=\s*"([^"]*)""#).unwrap());
    static ITEM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<item\b.*?</item>").unwrap());
    static CATEGORIA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<(?:category|dc:subject)\b[^>]*>(.*?)</(?:category|dc:subject)>").unwrap());
    let mut titulo = String::new();
    let mut descripcion = String::new();
    for (rel, p) in &ficheros {
        let bajo = rel.to_ascii_lowercase();
        let es_feed = ["index.xml", "index.rdf", "atom.xml", "rss.xml"].contains(&bajo.as_str());
        let es_indice = !es_feed
            && (bajo.ends_with(".html") || bajo.ends_with(".htm") || bajo.ends_with(".php"))
            && (bajo == "archives.html" || bajo.starts_with("archives/") || bajo == "index.html" || bajo == "index.php")
            && numero_de(&bajo).is_none();
        if !es_feed && !es_indice {
            continue;
        }
        let Ok(h) = leer_pagina(p) else { continue };
        let h_sin = sin_bloques(&h);
        if es_feed {
            for it in ITEM.find_iter(&h) {
                let it = it.as_str();
                if let Some(n) = ENLACE_ENTRADA.captures(it).and_then(|c| num_de(&c)) {
                    listadas.insert(n);
                    en_feeds.insert(n);
                    for c in CATEGORIA.captures_iter(it) {
                        anadir_cat(n, &c[1]);
                    }
                }
            }
            if bajo == "index.xml" || (titulo.is_empty() && bajo == "index.rdf") {
                static CANAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<channel\b[^>]*>.*?<title>(.*?)</title>.*?(?:<description>(.*?)</description>)?").unwrap());
                if let Some(c) = CANAL.captures(&h) {
                    titulo = texto(&c[1]);
                    descripcion = c.get(2).map(|d| texto(d.as_str())).unwrap_or_default();
                }
            }
            continue;
        }
        // páginas de archivo (archives.html, meses, categorías): sus enlaces a entradas
        let anclas = if bajo.starts_with("archives/") { ANCLA_ENTRADA.captures_iter(&h_sin).collect() } else { vec![] };
        for c in ENLACE_ENTRADA.captures_iter(&h_sin).chain(anclas) {
            if let Some(n) = num_de(&c) {
                listadas.insert(n);
                if bajo == "archives.html" {
                    en_archivo.insert(n);
                }
            }
        }
        // páginas de categoría (archives/cat_<nombre>.html): sus entradas llevan un ancla <h3 id="aNNNNNN">
        if bajo.starts_with("archives/cat_") {
            static TITULO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<title>[^<]*?:\s*([^<:]*?)\s+(?:Archives|Archivos)\s*</title>").unwrap());
            static ANCLA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)\bid\s*=\s*"a(\d{1,9})""#).unwrap());
            if let Some(t) = TITULO.captures(&h) {
                for a in ANCLA.captures_iter(&h_sin) {
                    if let Ok(n) = a[1].parse() {
                        anadir_cat(n, &t[1]);
                    }
                }
            }
        }
        // la categoría de cada entrada (va en un comentario RDF por entrada)
        for d in RDF.captures_iter(&h) {
            if let (Some(a), Some(s)) = (ABOUT.captures(&d[1]), SUBJECT.captures(&d[1])) {
                if let Ok(n) = a[1].parse() {
                    anadir_cat(n, &s[1]);
                }
            }
        }
    }
    // el feed de MT a veces solo trae la descripción en <description> del canal tras los items
    if descripcion.is_empty() {
        static DESC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<channel\b[^>]*>.*?<description>(.*?)</description>").unwrap());
        for f in ["index.xml", "index.rdf"] {
            if let Some(h) = ficheros.get(f).and_then(|p| leer_pagina(p).ok()) {
                if let Some(c) = DESC.captures(&h) {
                    descripcion = texto(&c[1]);
                    break;
                }
            }
        }
    }

    // entradas sueltas
    let mut leidas: Vec<(u64, String, Leida)> = Vec::new();
    let mut ilegibles = Vec::new();
    let mut fallidas: Vec<(u64, String)> = Vec::new();
    let mut de_archivos = 0;
    let mut nums: Vec<(u64, &String)> = ficheros.keys().filter_map(|r| numero_de(r).map(|n| (n, r))).collect();
    nums.sort();
    let mut vistos = HashSet::new();
    for (n, rel) in nums {
        if !vistos.insert(n) {
            continue; // 013820.html y 013820.php: la primera
        }
        let Ok(h) = leer_pagina(&ficheros[rel]) else {
            ilegibles.push(rel.clone());
            continue;
        };
        match leer_entrada(&h, n, false) {
            Some(l) => leidas.push((n, format!("/{rel}"), l)),
            None => fallidas.push((n, rel.clone())),
        }
    }
    // Páginas sueltas vacías o con otra plantilla: la entrada puede estar entera en un archivo mensual o de categoría
    if !fallidas.is_empty() {
        let mut paginas: Vec<(&String, String)> = ficheros
            .iter()
            .filter(|(r, _)| {
                let b = r.to_ascii_lowercase();
                numero_de(r).is_none()
                    && [".html", ".htm", ".php", ".shtml"].iter().any(|e| b.ends_with(e))
                    && (b.starts_with("archives/") && !b[9..].contains('/') || !b.contains('/'))
            })
            .filter_map(|(r, p)| leer_pagina(p).ok().map(|h| (r, h)))
            .collect();
        // primero los mensuales, luego las categorías, la portada al final
        paginas.sort_by_key(|(r, _)| (!r.starts_with("archives/"), r.contains("/cat_"), (*r).clone()));
        for (n, rel) in fallidas {
            let (a, b) = (format!("archives/{n:06}."), format!("archives/{n}."));
            let l = paginas.iter().filter(|(_, h)| h.contains(&a) || h.contains(&b)).find_map(|(_, h)| leer_entrada(h, n, true));
            match l {
                Some(l) => {
                    leidas.push((n, format!("/{rel}"), l));
                    de_archivos += 1;
                }
                None => ilegibles.push(rel),
            }
        }
        leidas.sort_by_key(|x| x.0);
    }

    // la diferencia horaria del blog: la más repetida entre las entradas con fecha completa
    let mut desfases: HashMap<i64, usize> = HashMap::new();
    for (_, _, l) in &leidas {
        if let Some(d) = l.desfase {
            *desfases.entry(d).or_default() += 1;
        }
    }
    let desfase_horas = desfases.into_iter().max_by_key(|(d, n)| (*n, -d.abs())).map(|x| x.0).unwrap_or(1);
    let a_utc = |f: NaiveDateTime| f - Duration::hours(desfase_horas);

    // título del blog: el del feed; si no, el más repetido en las cabeceras
    if titulo.is_empty() {
        let mut veces: HashMap<&str, usize> = HashMap::new();
        for (_, _, l) in &leidas {
            if !l.titulo_blog.is_empty() {
                *veces.entry(&l.titulo_blog).or_default() += 1;
            }
        }
        titulo = veces.into_iter().max_by_key(|x| x.1).map(|x| x.0.to_string()).unwrap_or_default();
    }
    if titulo.is_empty() {
        titulo = carpeta.clone();
    }

    let numeros: HashSet<u64> = leidas.iter().map(|x| x.0).collect();
    let mut perdidas: Vec<String> =
        en_archivo.iter().chain(en_feeds.iter()).filter(|n| !numeros.contains(n)).map(|n| format!("archives/{n:06}.html")).collect();
    perdidas.sort();
    perdidas.dedup();

    let mut entradas: Vec<Entrada> = leidas
        .into_iter()
        .map(|(n, ruta, l)| {
            let comentarios = l
                .comentarios
                .into_iter()
                .map(|(autor, url, texto, f)| Comentario { spam: es_spam(&autor, &url, &texto), autor, url, texto, fecha: a_utc(f) })
                .collect();
            Entrada {
                numero: n,
                ruta,
                titulo: l.titulo,
                fecha: if l.utc { l.fecha } else { a_utc(l.fecha) },
                autor: l.autor,
                cuerpo: l.cuerpo,
                extendido: l.extendido,
                categorias: {
                    let mut c = categorias.remove(&n).unwrap_or_default();
                    c.sort();
                    c
                },
                comentarios,
                listada: listadas.contains(&n),
            }
        })
        .collect();
    entradas.sort_by_key(|e| (e.fecha, e.numero));
    Ok(BlogHtml {
        titulo,
        descripcion,
        entradas,
        en_archivo: en_archivo.len(),
        en_feeds: en_feeds.len(),
        perdidas,
        ilegibles,
        de_archivos,
        desfase_horas,
        bases,
        ficheros,
    })
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn carpetas_renombradas() {
        assert_eq!(carpeta_original("scalope.270407"), "scalope");
        assert_eq!(carpeta_original("nomascarne241005"), "nomascarne");
        assert_eq!(carpeta_original("lametonesdeamor_sitemeter"), "lametonesdeamor");
        assert_eq!(carpeta_original("jasp"), "jasp");
        assert_eq!(carpeta_original("blog2004"), "blog2004");
        assert!(bases_del_blog("scalope.270407").contains(&"http://www.zonalibre.org/blog/scalope/".to_string()));
        assert_eq!(dia_de("DÍA 240 DEL AÑO 2003: un 28 de Agosto cualquiera"), NaiveDate::from_ymd_opt(2003, 8, 28));
        assert_eq!(dia_de("18 Julio, 2003"), NaiveDate::from_ymd_opt(2003, 7, 18));
        assert_eq!(dia_de("Martes, 23 de Diciembre de 2003"), NaiveDate::from_ymd_opt(2003, 12, 23));
        assert_eq!(dia_de("04.17.04"), NaiveDate::from_ymd_opt(2004, 4, 17));
        let (f, a) = firma("Escrito por: freeze-time, el Jueves, 07 de Octubre de 2004 a las 02 AM", "");
        assert_eq!((f.map(|f| f.date()), a.as_str()), (NaiveDate::from_ymd_opt(2004, 10, 7), "freeze-time"));
        let (f, a) = firma("Escrito por HaSS a las 02:47 PM", "Junio 05, 2004");
        assert_eq!((f.map(|f| f.to_string()), a.as_str()), (Some("2004-06-05 14:47:00".into()), "HaSS"));
        assert_eq!(firma("Garabateado por Chechu a las Febrero 26, 2004 06:40 PM", "").1, "Chechu");
        assert_eq!(firma("eigual Octubre 14, 2003 08:19 PM", "").1, "eigual");
        assert_eq!(corta("añoñ", 2), "a");
    }

    #[test]
    fn fechas() {
        let f = |s| fecha_mt(s).map(|d| d.format("%Y-%m-%d %H:%M").to_string());
        assert_eq!(f("Enero 12, 2004 03:30 PM").as_deref(), Some("2004-01-12 15:30"));
        assert_eq!(f("Posted by: x at Enero  8, 2005 12:05 AM").as_deref(), Some("2005-01-08 00:05"));
        assert_eq!(f("January 1, 2004 12:30 PM").as_deref(), Some("2004-01-01 12:30"));
        assert_eq!(f("Septiembre 22, 2004 16:19").as_deref(), Some("2004-09-22 16:19"));
        assert_eq!(f("Mayo 40, 2004 03:30 PM"), None);
        let (u, d) = fecha_iso("2004-01-12T15:30:35+01:00").unwrap();
        assert_eq!((u.format("%H:%M:%S").to_string(), d), ("14:30:35".to_string(), 1));
    }

    #[test]
    fn spam() {
        assert!(es_spam("shemale dvd", "http://shemale.pictures6.com/", "Black shemales shemale fucking, free shemale video shemale thumbs."));
        assert!(es_spam("hgh", "http://www.hgh-formula.com", "Life is too important to take seriously."));
        assert!(es_spam("penis enlargement", "http://www.helpful-pills-info.com", "There is no great genius without some touch of madness."));
        assert!(!es_spam("Kaperucita Negra", "http://www.proyectoxxx.tk/", "Pues a mi personalmente me ha conmovido tu post"));
        assert!(!es_spam("Dalex", "http://dalexsquare.blogspot.com", "excelente post!!!"));
        assert!(!es_spam("Jeremy", "", "Hi all I'm jeremy, i'm very pleased to know the lot of fans from Spain"));
        assert!(!es_spam("MARTA GAYA(TAURO)", "", "TIENES MSN JEREMY???"));
        assert!(!es_spam("evam", "http://www.bluethinking.com/evam", "Yo también voto por la pornografía :)"));
    }

    #[test]
    fn destinos() {
        let b = bases_del_blog("jasp");
        let d = |v| destino(v, "archives", &b);
        assert_eq!(d("http://www.zonalibre.org/blog/jasp/archives/013920.html#comments"), Destino::Interno("archives/013920.html".into(), "comments".into()));
        assert_eq!(d("https://jasp.zonalibre.org/archives/foto.jpg"), Destino::Interno("archives/foto.jpg".into(), String::new()));
        assert_eq!(d("HTTP://WWW.ZONALIBRE.ORG/blog/jasp/"), Destino::Interno(String::new(), String::new()));
        assert_eq!(d("foto%20de%20Le%F3n.jpg"), Destino::Interno("archives/foto de León.jpg".into(), String::new()));
        assert_eq!(d("../styles-site.css"), Destino::Interno("styles-site.css".into(), String::new()));
        assert_eq!(d("/blog/jasp/archives/x.gif"), Destino::Interno("archives/x.gif".into(), String::new()));
        assert_eq!(d("../../../etc/passwd"), Destino::Fuera);
        assert_eq!(d("http://www.zonalibre.org/blog/te/"), Destino::Fuera);
        assert_eq!(d("mailto:a@b.es"), Destino::Fuera);
        assert_eq!(d("www.webtaller.com/google/"), Destino::Fuera);
        assert_eq!(d("/foros/"), Destino::Fuera);
    }

    #[test]
    fn reescribir_y_limpiar() {
        let mut c = HashMap::new();
        c.insert("a.jpg".to_string(), Some("https://x.zonalibre.org/imagenes/a.jpg".to_string()));
        c.insert("roto.exe".to_string(), None);
        c.insert("roto.gif".to_string(), None);
        let h = r#"<p><a href="a.jpg"><img src="a.jpg" alt="x"></a> y <a href="roto.exe" target="_blank">mi <b>playa</b></a><img src='roto.gif'/> <a href="http://fuera.org/">fuera</a></p>"#;
        assert_eq!(
            reescribir(h, &c),
            r#"<p><a href="https://x.zonalibre.org/imagenes/a.jpg"><img src="https://x.zonalibre.org/imagenes/a.jpg" alt="x"></a> y mi <b>playa</b> <a href="http://fuera.org/">fuera</a></p>"#
        );
        let sucio = "<p>Hola</p><!--Powered by ZL--><script type=\"text/javascript\">document.write('<scri'+'pt src=\"http://cdn.cdmetrix.com/x\"></scr'+'ipt>');</script>\
                     <noscript><img src=\"https://www.zonalibre.org/contador/pphlogger.php?id=x\"></noscript><a href=\"http://www.zonalibre.org/blog/jasp/radio.blog/\">Radio</a>\
                     <iframe src=\"http://ads.e-planning.net/x\"></iframe><p>Adiós</p>";
        assert_eq!(limpiar(sucio), "<p>Hola</p>Radio<p>Adiós</p>");
    }

    /// Una carpeta de blog falsa, en latin-1, con las dos plantillas de MT
    pub fn blog_falso(raiz: &Path) {
        let a = raiz.join("archives");
        std::fs::create_dir_all(&a).unwrap();
        let l1 = |s: &str| s.chars().map(|c| c as u32 as u8).collect::<Vec<u8>>();
        let entrada_a = |n: &str, titulo: &str, fecha: &str, iso: &str, cuerpo: &str, mas: &str, comentarios: &str| {
            format!(
                r#"<html><head><meta http-equiv="Content-Type" content="text/html; charset=iso-8859-1" /><title>Bit&aacute;cora: {titulo}</title>
<!--
<rdf:RDF><Work rdf:about="http://www.zonalibre.org/blog/falso/archives/{n}.html"><dc:title>{titulo}</dc:title><dc:creator>Pepa</dc:creator><dc:date>{iso}</dc:date></Work></rdf:RDF>
-->
</head><body><!--Powered by ZL--><script type="text/javascript" src="http://www.zonalibre.org/zlpowered-header.js"></script>
<div id="banner"><h1><a href="http://www.zonalibre.org/blog/falso/">Bit&aacute;cora falsa</a></h1><h2>Lema</h2></div>
<div class="content"><h2>{fecha}</h2>
<h3>{titulo}</h3>
{cuerpo}
<div id="a{n}more"><div id="more">
{mas}
</div></div>
<p class="posted">Posted by Pepa at {fecha} 03:30 PM</p>
<h2 id="comments">Comments</h2>
{comentarios}
<h2>Post a comment</h2><form method="post" action="http://www.zonalibre.org/cgi-bin/mt-comments.cgi"></form>
</div></body></html>
<!--Powered by ZL--><!-- e-planning v3 - Comienzo espacio RON - PopUnder -->
<script type="text/javascript">document.write('<scri' + 'pt src="http://cdn.cdmetrix.com/eb/3/x"></scr' + 'ipt>');</script>
<script type="text/javascript" src="http://www.zonalibre.org/zlpowered.js"></script>"#
            )
        };
        let c1 = r#"<div id="c1"><p>¡Qué alegría, Pepa! Ñandú.</p></div>
<p class="posted">Posted by: <a href="mailto&#58;ana&#64;ejemplo&#46;es">Ana</a>  at Enero 13, 2004 10:00 AM</p>
<div id="c2"><p>Free shemale video, porn pics, xxx sex galleries.</p></div>
<p class="posted">Posted by: <a href="http://spam.example.com/">cheap pills</a>  at Diciembre 31, 2004 09:12 PM</p>
<div id="c3"><p>Muy bonito</p></div>
<p class="posted">Posted by: <a href="http://otro.example.org/">Luis</a>  at Enero 14, 2004 11:00 PM</p>"#;
        std::fs::write(
            a.join("000101.html"),
            l1(&entrada_a(
                "000101",
                "Inauguración",
                "Enero 12, 2004",
                "2004-01-12T15:30:35+01:00",
                r#"<p>Primera entrada con tildes: canción, pingüino.</p><p><img src="http://www.zonalibre.org/blog/falso/archives/foto.jpg" width="10"> <a href="http://www.zonalibre.org/blog/falso/archives/000102.html">la siguiente</a> <a href="ventana.html">foto grande</a> <a href="http://www.zonalibre.org/blog/falso/archives/playa.exe">salvapantallas</a></p>"#,
                "<p>Y esto es la continuación.</p>",
                c1,
            )),
        )
        .unwrap();
        std::fs::write(
            a.join("000102.html"),
            l1(&entrada_a("000102", "Segunda &amp; última", "Febrero 2, 2004", "2004-02-02T09:00:00+01:00", "<p>Hola otra vez</p>", "", "")),
        )
        .unwrap();
        // entrada borrada por el autor (no sale en ningún índice), con la plantilla vieja
        std::fs::write(
            a.join("000099.html"),
            l1(r#"<html><body><div id="banner"><h1>Otro título</h1></div><div class="blog"><h2 class="date">Enero 10, 2004</h2>
<div class="blogbody"><h3 class="title">BORRADA</h3><p>Me arrepentí.</p><a name="more"></a>
<span class="posted">Escrito por Pepa a las Enero 10, 2004 11:00 AM<br /></span></div>
<div class="comments-body"><p>Pues a mí me gustaba</p><span class="comments-post">Escrito por: <a href="http://www.zonalibre.org/blog/luis">Luis</a> a las Enero 10, 2004 12:00 PM</span></div>
</div></body></html>"#),
        )
        .unwrap();
        std::fs::write(a.join("ventana.html"), r#"<html><body><img src="http://www.zonalibre.org/blog/falso/archives/grande.png" width="800"></body></html><script src="http://www.zonalibre.org/zl.php?blogid=1"></script>"#).unwrap();
        std::fs::write(a.join("playa.exe"), b"MZ").unwrap();
        std::fs::write(raiz.join("archives.html"), l1(r#"<html><body><a href="http://www.zonalibre.org/blog/falso/archives/000102.html">Segunda</a><br /><a href="http://www.zonalibre.org/blog/falso/archives/000101.html">Inauguración</a></body></html>"#)).unwrap();
        std::fs::write(
            a.join("cat_vida.html"),
            l1(r#"<html><body><!-- <rdf:RDF><rdf:Description rdf:about="http://www.zonalibre.org/blog/falso/archives/cat_vida.html#000101" dc:subject="Vida diaria" dc:date="2004-01-12T15:30:35+01:00" /></rdf:RDF> --><h3 id="a000101">Inauguración</h3></body></html>"#),
        )
        .unwrap();
        std::fs::write(
            a.join("cat_fotos.html"),
            l1(r#"<html><head><title>Bit&aacute;cora falsa: Fotos y m&aacute;s Archives</title></head><body><h3 id="a000102">Segunda</h3></body></html>"#),
        )
        .unwrap();
        std::fs::write(
            raiz.join("index.xml"),
            l1(r#"<?xml version="1.0" encoding="iso-8859-1"?><rss version="2.0"><channel><title>Bitácora falsa</title><link>http://www.zonalibre.org/blog/falso/</link><description>Lema de la bitácora</description>
<item><title>Segunda</title><link>http://www.zonalibre.org/blog/falso/archives/000102.html</link><category>Noticias</category></item>
<item><title>Perdida</title><link>http://www.zonalibre.org/blog/falso/archives/000103.html</link></item></channel></rss>"#),
        )
        .unwrap();
        // una imagen de verdad (PNG de 1x1) y otra con nombre en latin-1
        let png = [
            0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, 0x49, 0x48, 0x44, 0x52, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1f, 0x15, 0xc4,
            0x89, 0, 0, 0, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0, 0x1f, 0, 0x05, 0, 0x01, 0xff, 0x89, 0x99, 0x3d, 0x1d, 0, 0,
            0, 0, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
        ];
        std::fs::write(a.join("foto.jpg"), png).unwrap(); // extensión engañosa: se recodifica igual
        std::fs::write(a.join("grande.png"), png).unwrap();
    }

    #[test]
    fn blog_entero() {
        let d = crate::importar::pruebas::Dir::nueva();
        let raiz = d.0.join("falso");
        blog_falso(&raiz);
        let b = leer(&raiz).unwrap();
        assert_eq!(b.titulo, "Bitácora falsa");
        assert_eq!(b.descripcion, "Lema de la bitácora");
        assert_eq!(b.desfase_horas, 1);
        assert_eq!(b.entradas.len(), 3);
        assert_eq!((b.en_archivo, b.en_feeds), (2, 2));
        assert_eq!(b.perdidas, vec!["archives/000103.html".to_string()]);
        let [borrada, primera, segunda] = &b.entradas[..] else { panic!() };
        assert_eq!((borrada.titulo.as_str(), borrada.listada, borrada.fecha.to_string().as_str()), ("BORRADA", false, "2004-01-10 10:00:00"));
        assert_eq!(borrada.comentarios.len(), 1);
        assert_eq!(borrada.comentarios[0].url, "http://www.zonalibre.org/blog/luis");
        assert_eq!(primera.titulo, "Inauguración");
        assert_eq!(primera.ruta, "/archives/000101.html");
        assert_eq!(primera.autor, "Pepa");
        assert_eq!(primera.fecha.to_string(), "2004-01-12 14:30:35");
        assert!(primera.listada);
        assert!(primera.cuerpo.starts_with("<p>Primera entrada con tildes: canción, pingüino.</p>"), "{}", primera.cuerpo);
        assert!(!primera.cuerpo.contains("more"));
        assert_eq!(primera.extendido, "<p>Y esto es la continuación.</p>");
        assert_eq!(primera.categorias, vec!["Vida diaria".to_string()]);
        let c: Vec<(&str, &str, bool)> = primera.comentarios.iter().map(|c| (c.autor.as_str(), c.url.as_str(), c.spam)).collect();
        assert_eq!(c, vec![("Ana", "", false), ("cheap pills", "http://spam.example.com/", true), ("Luis", "http://otro.example.org/", false)]);
        assert_eq!(primera.comentarios[0].texto, "¡Qué alegría, Pepa! Ñandú.");
        assert_eq!(primera.comentarios[0].fecha.to_string(), "2004-01-13 09:00:00");
        assert_eq!(segunda.titulo, "Segunda & última");
        assert_eq!(segunda.categorias, vec!["Fotos y más".to_string(), "Noticias".to_string()]);
        assert_eq!(segunda.extendido, "");
        // la ventana de la foto lleva a la imagen
        assert_eq!(b.imagen_de_ventana("archives/ventana.html").as_deref(), Some("archives/grande.png"));
        assert_eq!(b.imagen_de_ventana("archives/000102.html"), None);
        assert!(b.fichero("ARCHIVES/FOTO.JPG").is_some());
    }

    /// Repaso de muchas carpetas: ZL_HTML_DIRS=dir1:dir2 cargo test repaso -- --ignored --nocapture
    #[test]
    #[ignore]
    fn repaso() {
        let Ok(dirs) = std::env::var("ZL_HTML_DIRS") else { return };
        for d in dirs.split(':') {
            let mut subs: Vec<_> = std::fs::read_dir(d).unwrap().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
            subs.sort();
            for p in subs {
                let n = p.file_name().unwrap().to_string_lossy().to_string();
                match std::panic::catch_unwind(|| leer(&p)) {
                    Ok(Ok(b)) => {
                        let pub_ = b.entradas.iter().filter(|e| e.listada).count();
                        let años = match (b.entradas.first(), b.entradas.last()) {
                            (Some(a), Some(z)) => format!("{}-{}", a.fecha.format("%Y"), z.fecha.format("%Y")),
                            _ => "-".into(),
                        };
                        let ej: Vec<_> = b.ilegibles.iter().take(2).cloned().collect();
                        let sin_t = b.entradas.iter().filter(|e| e.titulo.is_empty()).count();
                        let sin_c = b.entradas.iter().filter(|e| texto(&e.cuerpo).len() < 20 && texto(&e.extendido).is_empty()).count();
                        let raras = b.entradas.iter().filter(|e| e.fecha.format("%Y").to_string().parse::<i32>().map_or(true, |a| !(2000..=2012).contains(&a))).count();
                        let com: usize = b.entradas.iter().filter(|e| e.listada).map(|e| e.comentarios.iter().filter(|c| !c.spam).count()).sum();
                        if let Ok(x) = std::env::var("ZL_HTML_NUM") {
                            for e in b.entradas.iter().filter(|e| e.numero.to_string() == x) {
                                println!("E {} {} com={} {:?}", e.numero, e.titulo, e.comentarios.len(), e.comentarios.first());
                            }
                        }
                        {
                            static PORNO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(porno?|xxx|sexo? (?:gratis|anal|oral)|follar|putas?|zorras?|tetas|polla|co[ñn]o|pussy|fuck|nude|desnud[oa]s|culos?|viagra|casino|poker|cialis|hentai|escort|webcam)\b").unwrap());
                            let l: Vec<&Entrada> = b.entradas.iter().filter(|e| e.listada).collect();
                            let (a, z) = (l.first().map(|e| e.fecha.format("%Y").to_string()), l.last().map(|e| e.fecha.format("%Y").to_string()));
                            let com: usize = l.iter().map(|e| e.comentarios.iter().filter(|c| !c.spam).count()).sum();
                            let mut autores: HashMap<&str, usize> = HashMap::new();
                            for e in &l {
                                *autores.entry(e.autor.as_str()).or_default() += 1;
                            }
                            let autor = autores.into_iter().max_by_key(|x| x.1).map(|x| x.0).unwrap_or("");
                            let porno_t = l.iter().filter(|e| PORNO.is_match(&e.titulo)).count();
                            let porno_c = l.iter().filter(|e| PORNO.find_iter(&texto(&e.cuerpo)).count() >= 2).count();
                            if std::env::var("ZL_HTML_PORNO").is_ok() {
                                for e in l.iter().filter(|e| PORNO.find_iter(&texto(&e.cuerpo)).count() >= 3).take(4) {
                                    let t = texto(&e.cuerpo);
                                    let m = PORNO.find(&t).unwrap().start();
                                    let i = t.char_indices().map(|(i, _)| i).filter(|i| *i <= m.saturating_sub(80)).last().unwrap_or(0);
                                    println!("P\t{n}\t{}\t{}", e.titulo, corta(&t[i..], 240));
                                }
                            }
                            let paso = (l.len() / 8).max(1);
                            let muestra: Vec<String> = l.iter().step_by(paso).take(8).map(|e| e.titulo.chars().take(40).collect()).collect();
                            println!(
                                "L\t{n}\t{}\t{}\t{}-{}\t{}\t{}\t{com}\t{autor}\t{porno_t}\t{porno_c}\t{}\t{}",
                                b.titulo,
                                b.descripcion.chars().take(80).collect::<String>(),
                                a.unwrap_or_default(),
                                z.unwrap_or_default(),
                                l.len(),
                                b.entradas.len(),
                                b.ilegibles.len(),
                                muestra.join(" | ")
                            );
                        }
                        let todos: usize = b.entradas.iter().map(|e| e.comentarios.len()).sum();
                        println!("Q\t{n}\ttodos={todos}\tsin_titulo={sin_t}\tsin_cuerpo={sin_c}\tfechas_raras={raras}\tcomentarios={com}");
                        println!("R\t{n}\t{}\t{pub_}\t{}\t{años}\t{}\t{}\t{ej:?}", b.entradas.len(), b.ilegibles.len(), b.de_archivos, b.titulo);
                    }
                    Ok(Err(e)) => println!("R\t{n}\tERROR {e}"),
                    Err(_) => println!("R\t{n}\tPANIC"),
                }
            }
        }
    }

    /// Una página suelta: ZL_HTML_PAGINA=ruta/archives/012345.html cargo test una_pagina -- --ignored --nocapture
    #[test]
    #[ignore]
    fn una_pagina() {
        let Ok(p) = std::env::var("ZL_HTML_PAGINA") else { return };
        let h = leer_pagina(Path::new(&p)).unwrap();
        let n = Path::new(&p).file_stem().unwrap().to_string_lossy().parse().unwrap_or(0);
        match leer_entrada(&h, n, false) {
            None => println!("NADA"),
            Some(l) => println!(
                "título: {}\nautor: {}\nfecha: {} utc={}\ncuerpo: {}\nextendido: {}\ncomentarios: {:#?}",
                l.titulo,
                l.autor,
                l.fecha,
                l.utc,
                corta(&l.cuerpo, 400),
                corta(&l.extendido, 200),
                l.comentarios.iter().take(3).collect::<Vec<_>>()
            ),
        }
    }
}
