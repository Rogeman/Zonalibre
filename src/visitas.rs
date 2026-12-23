//! Visitas a los blogs a partir del log de Apache (formato "zonalibre", ver deploy/):
//!   %{Host}i %a %t "%r" %>s %O "%{Referer}i" "%{User-Agent}i" "%{Accept-Language}i"
//! (el idioma se añadió después: las líneas antiguas no lo llevan).
//! Se lee solo lo nuevo desde la última vez (posición e inodo guardados), también tras la
//! rotación diaria del log. Se ejecuta cada pocos minutos con `zonalibre ingest-log`.
//! De cada visitante se guarda la huella de su IP y su localización (ver geo.rs), nunca la IP.
//!
//! Una página vista cuenta cuando el navegador pide la «baliza»: una imagen invisible de 1 píxel
//! (/zl-visita.gif?p=<ruta de la página>) que el generador pone en cada página. Los rastreadores
//! que solo bajan el HTML (muchos se hacen pasar por un Chrome) no la piden, así que no cuentan.
//! Otros sacan las direcciones de las imágenes del HTML y las piden después desde miles de IPs
//! distintas (redes de proxies), baliza incluida: por eso la baliza solo cuenta si esa misma IP ha
//! cargado alguna página de ese blog ese día o el anterior (ver `anotar_cargas`). OJO: depende de
//! que el HTML pase siempre por Apache; con una caché delante (Cloudflare) no se vería la carga.
//! Los blogs no admiten JavaScript, por eso es una imagen. Es un <picture>: según el tamaño de
//! pantalla y si el lector usa modo oscuro, el navegador pide una URL u otra (parámetros s y t).
//!
//! De cada página vista se saca: dispositivo, navegador y sistema (del User-Agent), idioma
//! (Accept-Language), pantalla y modo oscuro (de la baliza) y su visita: páginas seguidas del
//! mismo visitante con menos de 30 minutos entre una y otra (página de entrada, cuántas lee y
//! cuánto tiempo pasa en cada una, medido hasta la siguiente). Sin cookies ni IPs guardadas.

use crate::db::Db;
use anyhow::Result;
use chrono::{DateTime, NaiveDate, NaiveDateTime, Timelike};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Ruta de la baliza de visitas
pub const BALIZA: &str = "/zl-visita.gif";
/// GIF transparente de 1x1
pub const BALIZA_GIF: &[u8] = &[
    0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 0x01, 0x00, 0x01, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0x21, 0xf9, 0x04, 0x01,
    0x00, 0x00, 0x00, 0x00, 0x2c, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x02, 0x02, 0x44, 0x01, 0x00, 0x3b,
];

fn codificar(ruta: &str) -> String {
    let mut o = String::new();
    for b in ruta.bytes() {
        if b.is_ascii_alphanumeric() || b"/._-~".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

fn decodificar(s: &str) -> String {
    let b = s.as_bytes();
    let mut o = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                o.push(v);
                i += 3;
                continue;
            }
        }
        o.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&o).into_owned()
}

/// Marcado de la baliza de una página: un <picture> que pide una URL según pantalla y tema
pub fn baliza_html(ruta: &str) -> String {
    let p = codificar(ruta);
    let url = |s: &str, t: &str| format!("{BALIZA}?p={p}&amp;s={s}&amp;t={t}");
    let mut h = String::from("<picture>");
    for (s, ancho) in [("m", "(max-width:600px)"), ("t", "(max-width:1024px)"), ("o", "")] {
        for (t, tema) in [("o", "(prefers-color-scheme:dark)"), ("c", "")] {
            if s == "o" && t == "c" {
                continue; // es el <img> de abajo
            }
            let media = [ancho, tema].iter().filter(|x| !x.is_empty()).cloned().collect::<Vec<_>>().join(" and ");
            h.push_str(&format!("<source media=\"{media}\" srcset=\"{}\">", url(s, t)));
        }
    }
    h.push_str(&format!(
        "<img src=\"{}\" alt=\"\" width=\"1\" height=\"1\" style=\"position:absolute;left:-9999px;width:1px;height:1px;border:0\"></picture>",
        url("o", "c")
    ));
    h
}

/// Pone la baliza de visitas al final del <body> de una página (si no la tiene ya)
pub fn con_baliza(html: &str, ruta: &str) -> String {
    if html.contains(BALIZA) {
        return html.to_string();
    }
    let Some(p) = html.to_ascii_lowercase().rfind("</body") else { return html.to_string() };
    format!("{}{}{}", &html[..p], baliza_html(ruta), &html[p..])
}

fn parametro<'a>(query: &'a str, nombre: &str) -> Option<&'a str> {
    query.split('&').find_map(|kv| kv.strip_prefix(nombre).and_then(|r| r.strip_prefix('=')))
}

/// Ruta de la página de una petición a la baliza (parámetro p)
fn ruta_de_baliza(query: &str) -> Option<String> {
    let v = parametro(query, "p")?;
    let r = decodificar(v);
    if !r.starts_with('/') || r.len() > 255 {
        return None;
    }
    // «/x/index.html» y «/x/» son la misma página
    Some(match r.strip_suffix("index.html") {
        Some(d) if d.ends_with('/') => d.to_string(),
        _ => r,
    })
}

#[derive(Debug, PartialEq)]
pub struct Linea {
    pub blog: String,
    pub ip: String,
    pub cuando: NaiveDateTime,
    pub metodo: String,
    pub ruta: String,
    pub query: String,
    pub estado: u16,
    pub referer: String,
    pub ua: String,
    pub idioma: String,
}

fn re_linea() -> &'static regex::Regex {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(r#"^(\S+) (\S+) \[([^\]]+)\] "([^"]*)" (\d{3}) \S+ "([^"]*)" "([^"]*)"(?: "([^"]*)")?"#).unwrap()
    })
}

fn re_bot() -> &'static regex::Regex {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(
            r"(?i)bot|crawl|spider|slurp|preview|facebookexternalhit|curl|wget|python|httpclient|java/|go-http|libwww|headless|ahrefs|semrush|mj12|petal|yandex|baidu|feed|scan|monitor",
        )
        .unwrap()
    })
}

/// Robots disfrazados de navegador: piden la baliza como una persona, pero en un día leen
/// páginas de muchos blogs distintos (granjas de servidores que recorren zonalibre entero) o
/// demasiadas páginas. Un visitante (huella) que en un día llega a esto no cuenta como persona
/// en el monitor con «Ocultar robots».
pub const DISFRAZ_BLOGS: i64 = 8;
pub const DISFRAZ_PAGINAS: i64 = 300;

/// Nombre, en la lista de robots, de los que piden la baliza sin cargar la página
const ROBOT_SIN_PAGINA: &str = "Disfrazados (solo bajan imágenes)";

/// Condición SQL (sobre una tabla con columnas day y vhash) que deja fuera a los robots
/// disfrazados desde el día que se pase como parámetro (?). Salen de visit_disguised, que se
/// rellena al leer el log (ver `apuntar_disfrazados`): calcularlo aquí costaba ~3 s por consulta.
pub fn sql_sin_disfrazados() -> String {
    "(day, vhash) NOT IN (SELECT day, vhash FROM visit_disguised WHERE day >= ?)".into()
}

/// Apunta en visit_disguised los robots disfrazados desde `desde`: huellas que en un día han
/// visto al menos DISFRAZ_BLOGS blogs o DISFRAZ_PAGINAS páginas. Las cifras de visit_visitors
/// solo crecen, así que basta con añadir.
async fn apuntar_disfrazados(db: &Db, desde: NaiveDate) -> Result<()> {
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT IGNORE INTO visit_disguised (day, vhash) SELECT day, vhash FROM visit_visitors WHERE day >= ?
         GROUP BY day, vhash HAVING COUNT(*) >= {DISFRAZ_BLOGS} OR SUM(views) >= {DISFRAZ_PAGINAS}"
    )))
    .bind(desde)
    .execute(db)
    .await?;
    Ok(())
}

pub fn es_bot(ua: &str) -> bool {
    let ua = ua.trim();
    ua.is_empty() || ua == "-" || re_bot().is_match(ua)
}

/// (dispositivo, navegador, sistema) de un navegador, a partir de su User-Agent
pub fn clasificar(ua: &str) -> (&'static str, &'static str, &'static str) {
    let tiene = |x: &str| ua.contains(x);
    let sistema = if tiene("iPhone") || tiene("iPod") {
        "iPhone"
    } else if tiene("iPad") {
        "iPad"
    } else if tiene("Android") {
        "Android"
    } else if tiene("Windows") {
        "Windows"
    } else if tiene("CrOS") {
        "ChromeOS"
    } else if tiene("Mac OS X") || tiene("Macintosh") {
        "Mac"
    } else if tiene("Linux") {
        "Linux"
    } else {
        "Otro"
    };
    let dispositivo = if tiene("iPad") || tiene("Tablet") || (tiene("Android") && !tiene("Mobile")) {
        "Tableta"
    } else if tiene("iPhone") || tiene("iPod") || tiene("Mobile") || tiene("Mobi") {
        "Móvil"
    } else {
        "Ordenador"
    };
    let navegador = if tiene("Edg/") || tiene("EdgA/") || tiene("EdgiOS/") {
        "Edge"
    } else if tiene("OPR/") || tiene("Opera") {
        "Opera"
    } else if tiene("SamsungBrowser") {
        "Samsung Internet"
    } else if tiene("Firefox/") || tiene("FxiOS/") {
        "Firefox"
    } else if tiene("CriOS/") || tiene("Chrome/") {
        "Chrome"
    } else if tiene("Safari/") {
        "Safari"
    } else {
        "Otro"
    };
    (dispositivo, navegador, sistema)
}

/// Idioma principal del lector: "es-ES,es;q=0.9,en;q=0.8" -> "es-ES"
pub fn idioma(accept_language: &str) -> Option<String> {
    let t = accept_language.split(',').next()?.split(';').next()?.trim();
    let mut partes = t.split('-');
    let lengua = partes.next()?.to_ascii_lowercase();
    if lengua.len() < 2 || lengua.len() > 3 || !lengua.bytes().all(|b| b.is_ascii_lowercase()) {
        return None;
    }
    match partes.next() {
        Some(r) if r.len() == 2 && r.bytes().all(|b| b.is_ascii_alphabetic()) => Some(format!("{lengua}-{}", r.to_ascii_uppercase())),
        _ => Some(lengua),
    }
}

/// Nombre del robot (o del servicio) de un User-Agent de robot
pub fn robot(ua: &str) -> &'static str {
    let u = ua.to_ascii_lowercase();
    const ROBOTS: &[(&str, &str)] = &[
        ("googlebot", "Google"), ("google-inspectiontool", "Google"), ("googleother", "Google"), ("google-extended", "Google"),
        ("adsbot-google", "Google"), ("mediapartners-google", "Google"), ("bingbot", "Bing"), ("bingpreview", "Bing"),
        ("gptbot", "OpenAI (ChatGPT)"), ("chatgpt-user", "OpenAI (ChatGPT)"), ("oai-searchbot", "OpenAI (ChatGPT)"),
        ("claudebot", "Anthropic (Claude)"), ("claude-user", "Anthropic (Claude)"), ("claude-searchbot", "Anthropic (Claude)"), ("anthropic", "Anthropic (Claude)"),
        ("perplexity", "Perplexity"), ("applebot", "Apple"), ("duckduckbot", "DuckDuckGo"), ("duckassistbot", "DuckDuckGo"),
        ("yandex", "Yandex"), ("baiduspider", "Baidu"), ("bytespider", "ByteDance (TikTok)"), ("ccbot", "Common Crawl"),
        ("amazonbot", "Amazon"), ("meta-externalagent", "Meta"), ("facebookexternalhit", "Meta"), ("facebookbot", "Meta"),
        ("twitterbot", "X (Twitter)"), ("linkedinbot", "LinkedIn"), ("whatsapp", "WhatsApp"), ("telegrambot", "Telegram"),
        ("ahrefsbot", "Ahrefs"), ("semrushbot", "Semrush"), ("mj12bot", "Majestic"), ("dotbot", "Moz"), ("petalbot", "Huawei (Petal)"),
        ("seznambot", "Seznam"), ("qwantbot", "Qwant"), ("ia_archiver", "Internet Archive"), ("archive.org_bot", "Internet Archive"),
        ("feedly", "Lectores de feeds"), ("inoreader", "Lectores de feeds"), ("newsblur", "Lectores de feeds"), ("feedbin", "Lectores de feeds"),
        ("theoldreader", "Lectores de feeds"), ("feed", "Lectores de feeds"), ("rss", "Lectores de feeds"),
        ("curl", "Programas (curl, Python...)"), ("wget", "Programas (curl, Python...)"), ("python", "Programas (curl, Python...)"),
        ("go-http", "Programas (curl, Python...)"), ("java/", "Programas (curl, Python...)"), ("libwww", "Programas (curl, Python...)"),
        ("httpclient", "Programas (curl, Python...)"),
    ];
    if u.trim().is_empty() || u.trim() == "-" {
        return "Sin identificar";
    }
    ROBOTS.iter().find(|(k, _)| u.contains(k)).map(|(_, n)| *n).unwrap_or("Otros robots")
}

/// Campaña de un enlace con parámetros UTM: "origen / campaña"
fn campana(query: &str) -> Option<String> {
    let limpio = |x: &str| decodificar(x).trim().chars().take(45).collect::<String>();
    let origen = parametro(query, "utm_source").map(limpio).filter(|x| !x.is_empty());
    let nombre = parametro(query, "utm_campaign").map(limpio).filter(|x| !x.is_empty());
    match (origen, nombre) {
        (Some(o), Some(n)) => Some(format!("{o} / {n}")),
        (Some(x), None) | (None, Some(x)) => Some(x),
        _ => None,
    }
}

/// ¿Es el feed de un blog?
fn es_feed(ruta: &str) -> bool {
    let r = ruta.to_ascii_lowercase();
    r.ends_with(".xml") || r.ends_with(".rdf") || r.ends_with("/feed") || r.ends_with("/feed/") || r.ends_with("/rss") || r.ends_with("/atom")
}

/// Lectores de feeds que dicen cuántos suscriptores tienen: (servicio, suscriptores)
pub fn suscriptores(ua: &str) -> Option<(String, i64)> {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"(?i)(\d+)\s+(?:subscribers?|readers?)").unwrap());
    let n: i64 = re.captures(ua)?[1].parse().ok()?;
    let servicio: String = ua.split(['/', ' ', '(', ';']).find(|x| !x.is_empty()).unwrap_or("Otro").chars().take(60).collect();
    Some((servicio, n))
}

/// Dirección exacta desde la que se llegó (sin http(s):// ni #), si es de fuera de zonalibre
fn url_referer(r: &str) -> Option<String> {
    host_referer(r)?;
    let resto = r.split("://").nth(1)?;
    let sin_ancla = resto.split('#').next()?;
    let u = sin_ancla.trim_start_matches("www.");
    Some(u.chars().take(255).collect())
}

/// Subdominio del blog ("www" para la portada); None si no es de zonalibre.org
fn blog_de(host: &str) -> Option<String> {
    let h = host.to_ascii_lowercase();
    let h = h.split(':').next().unwrap_or("");
    if h == "zonalibre.org" || h == "www.zonalibre.org" {
        return Some("www".into());
    }
    let b = h.strip_suffix(".zonalibre.org")?;
    if b.is_empty() || b.contains('.') || b.len() > 63 { None } else { Some(b.to_string()) }
}

pub fn parse_linea(l: &str) -> Option<Linea> {
    let c = re_linea().captures(l)?;
    let blog = blog_de(&c[1])?;
    let cuando = DateTime::parse_from_str(&c[3], "%d/%b/%Y:%H:%M:%S %z").ok()?.naive_utc();
    let mut req = c[4].split(' ');
    let metodo = req.next().unwrap_or("").to_string();
    let completa = req.next().unwrap_or("");
    let (ruta, query) = match completa.split_once('?') {
        Some((r, q)) => (r.to_string(), q.to_string()),
        None => (completa.to_string(), String::new()),
    };
    Some(Linea {
        blog,
        ip: c[2].chars().take(45).collect(),
        cuando,
        metodo,
        ruta,
        query,
        estado: c[5].parse().ok()?,
        referer: c[6].to_string(),
        ua: c[7].to_string(),
        idioma: c.get(8).map(|m| m.as_str().to_string()).unwrap_or_default(),
    })
}

/// ¿Es una página (y no CSS, imágenes, feeds...)?
pub fn es_pagina(ruta: &str) -> bool {
    if ruta.starts_with("/MT/") || ruta.contains("/.") {
        return false;
    }
    let ultimo = ruta.rsplit('/').next().unwrap_or("");
    if ultimo.is_empty() {
        return true;
    }
    match ultimo.rsplit_once('.') {
        None => true,
        Some((_, ext)) => matches!(ext.to_ascii_lowercase().as_str(), "html" | "htm" | "php" | "shtml"),
    }
}

fn host_referer(r: &str) -> Option<String> {
    let resto = r.split("://").nth(1)?;
    let h = resto.split(['/', '?', '#', ':']).next()?.to_ascii_lowercase();
    if h.is_empty() || h == "zonalibre.org" || h.ends_with(".zonalibre.org") {
        return None;
    }
    Some(h.trim_start_matches("www.").chars().take(255).collect())
}

#[derive(Default)]
struct Totales {
    horas: HashMap<(NaiveDateTime, String), (i64, i64)>,
    dias: HashMap<(NaiveDate, String), i64>,
    paginas: HashMap<(NaiveDate, String, String), i64>,
    /// (día, blog, dimensión, valor) -> páginas vistas (o peticiones, para "robot")
    dims: HashMap<(NaiveDate, String, &'static str, String), i64>,
    /// (día, IP, blog) -> (web, dirección exacta) desde las que llegó a una página; solo cuentan
    /// si esa IP pidió alguna baliza (es decir, si era una persona con navegador)
    refs: HashMap<(NaiveDate, String, String), Vec<(String, String)>>,
    /// (día, IP, blog) -> campañas (utm_source / utm_campaign) con las que abrió una página;
    /// como refs, solo cuentan si esa IP pidió alguna baliza
    campanas: HashMap<(NaiveDate, String, String), Vec<String>>,
    /// páginas vistas en orden: (cuándo, blog, IP, ruta), para las visitas
    vistas: Vec<(NaiveDateTime, String, String, String)>,
    /// (día, blog, servicio) -> suscriptores que dice tener el lector de feeds
    feeds: HashMap<(NaiveDate, String, String), i64>,
    /// (blog, ruta, IP) -> primer día que esa IP vio esa página (lectores de cada entrada, tabla
    /// visit_readers). La IP solo vive en memoria: se guarda su huella.
    lectores: HashMap<(String, String, String), NaiveDate>,
    /// (día, IP, blog) -> (páginas, robots, navegador). La IP solo vive en memoria: se guarda su huella.
    ips: HashMap<(NaiveDate, String, String), (i64, i64, String)>,
    /// (IP, blog) que han cargado alguna página: sin eso, la baliza no cuenta
    cargas: HashSet<(String, String)>,
    /// (día, IP, blog) -> páginas (HTML) cargadas
    cargadas: HashMap<(NaiveDate, String, String), i64>,
}

/// ¿Ha cargado un navegador (no un robot declarado) una página con esta petición?
fn carga_pagina(l: &Linea) -> bool {
    l.metodo == "GET" && matches!(l.estado, 200 | 304) && l.ruta != BALIZA && es_pagina(&l.ruta) && !es_bot(&l.ua)
}

/// ¿Es una petición a la baliza que contaría como página vista?
fn pide_baliza(l: &Linea) -> bool {
    matches!(l.metodo.as_str(), "GET" | "HEAD") && matches!(l.estado, 200 | 304) && l.ruta == BALIZA && !es_bot(&l.ua) && ruta_de_baliza(&l.query).is_some()
}

impl Totales {
    /// Apunta quién ha cargado páginas en estas líneas. Va antes de `sumar`, con todas las líneas:
    /// en el log la baliza puede salir antes que su página.
    fn anotar_cargas(&mut self, l: &Linea) {
        if carga_pagina(l) {
            self.cargas.insert((l.ip.clone(), l.blog.clone()));
        }
    }

    fn dim(&mut self, dia: NaiveDate, blog: &str, d: &'static str, v: &str) {
        *self.dims.entry((dia, blog.to_string(), d, v.chars().take(100).collect())).or_default() += 1;
    }

    fn sumar(&mut self, l: &Linea) {
        if l.metodo != "GET" && l.metodo != "HEAD" {
            return;
        }
        let hora = l.cuando.with_minute(0).and_then(|h| h.with_second(0)).unwrap_or(l.cuando);
        let dia = l.cuando.date();
        let bot = es_bot(&l.ua);
        // lectores de feeds que dicen cuántos suscriptores tienen
        if es_feed(&l.ruta) && matches!(l.estado, 200 | 304) {
            if let Some((servicio, n)) = suscriptores(&l.ua) {
                let e = self.feeds.entry((dia, l.blog.clone(), servicio)).or_default();
                *e = (*e).max(n);
            }
        }
        {
            let h = self.horas.entry((hora, l.blog.clone())).or_default();
            let ip = self.ips.entry((dia, l.ip.clone(), l.blog.clone())).or_default();
            ip.2 = l.ua.chars().take(255).collect();
            if bot {
                h.1 += 1;
                ip.1 += 1;
            }
        }
        if bot {
            self.dim(dia, &l.blog, "robot", robot(&l.ua));
            return;
        }
        // una página vista = una petición a la baliza (lleva la ruta de la página)
        if l.ruta == BALIZA {
            if !matches!(l.estado, 200 | 304) {
                return;
            }
            let Some(ruta) = ruta_de_baliza(&l.query) else { return };
            // baliza sin haber cargado ninguna página del blog: un robot que solo baja imágenes
            if !self.cargas.contains(&(l.ip.clone(), l.blog.clone())) {
                self.horas.entry((hora, l.blog.clone())).or_default().1 += 1;
                self.ips.entry((dia, l.ip.clone(), l.blog.clone())).or_default().1 += 1;
                self.dim(dia, &l.blog, "robot", ROBOT_SIN_PAGINA);
                return;
            }
            self.horas.entry((hora, l.blog.clone())).or_default().0 += 1;
            self.ips.entry((dia, l.ip.clone(), l.blog.clone())).or_default().0 += 1;
            *self.dias.entry((dia, l.blog.clone())).or_default() += 1;
            *self.paginas.entry((dia, l.blog.clone(), ruta.clone())).or_default() += 1;
            let (dispositivo, navegador, sistema) = clasificar(&l.ua);
            self.dim(dia, &l.blog, "dispositivo", dispositivo);
            self.dim(dia, &l.blog, "navegador", navegador);
            self.dim(dia, &l.blog, "sistema", sistema);
            if let Some(i) = idioma(&l.idioma) {
                self.dim(dia, &l.blog, "idioma", &i);
            }
            match parametro(&l.query, "s") {
                Some("m") => self.dim(dia, &l.blog, "pantalla", "Pequeña (hasta 600 px)"),
                Some("t") => self.dim(dia, &l.blog, "pantalla", "Mediana (601 a 1024 px)"),
                Some("o") => self.dim(dia, &l.blog, "pantalla", "Grande (más de 1024 px)"),
                _ => {}
            }
            match parametro(&l.query, "t") {
                Some("o") => self.dim(dia, &l.blog, "tema", "Oscuro"),
                Some("c") => self.dim(dia, &l.blog, "tema", "Claro"),
                _ => {}
            }
            let primero = self.lectores.entry((l.blog.clone(), ruta.clone(), l.ip.clone())).or_insert(dia);
            *primero = (*primero).min(dia);
            self.vistas.push((l.cuando, l.blog.clone(), l.ip.clone(), ruta));
            return;
        }
        if carga_pagina(l) {
            *self.cargadas.entry((dia, l.ip.clone(), l.blog.clone())).or_default() += 1;
        }
        // la página en sí: solo para saber de dónde viene
        if l.estado == 200 && es_pagina(&l.ruta) {
            if let (Some(h), Some(u)) = (host_referer(&l.referer), url_referer(&l.referer)) {
                self.refs.entry((dia, l.ip.clone(), l.blog.clone())).or_default().push((h, u));
            }
            if let Some(c) = campana(&l.query) {
                self.campanas.entry((dia, l.ip.clone(), l.blog.clone())).or_default().push(c);
            }
        }
    }

    async fn guardar(self, db: &Db) -> Result<()> {
        let mut tx = db.begin().await?;
        for ((hora, blog), (v, b)) in &self.horas {
            sqlx::query("INSERT INTO visit_hours (hour, blog, views, bots) VALUES (?, ?, ?, ?) ON DUPLICATE KEY UPDATE views = views + VALUES(views), bots = bots + VALUES(bots)")
                .bind(hora).bind(blog).bind(v).bind(b).execute(&mut *tx).await?;
        }
        for ((dia, blog), v) in &self.dias {
            sqlx::query("INSERT INTO visit_days (day, blog, views) VALUES (?, ?, ?) ON DUPLICATE KEY UPDATE views = views + VALUES(views)")
                .bind(dia).bind(blog).bind(v).execute(&mut *tx).await?;
        }
        for ((dia, blog, ruta), v) in &self.paginas {
            sqlx::query("INSERT INTO visit_pages (day, blog, path, views) VALUES (?, ?, ?, ?) ON DUPLICATE KEY UPDATE views = views + VALUES(views)")
                .bind(dia).bind(blog).bind(ruta).bind(v).execute(&mut *tx).await?;
        }
        let mut refs: HashMap<(NaiveDate, String, String), i64> = HashMap::new();
        let mut urls: HashMap<(NaiveDate, String, String), i64> = HashMap::new();
        for ((dia, ip, blog), hosts) in &self.refs {
            if self.ips.get(&(*dia, ip.clone(), blog.clone())).is_some_and(|i| i.0 > 0) {
                for (h, u) in hosts {
                    *refs.entry((*dia, blog.clone(), h.clone())).or_default() += 1;
                    *urls.entry((*dia, blog.clone(), u.clone())).or_default() += 1;
                }
            }
        }
        for ((dia, blog, host), v) in &refs {
            sqlx::query("INSERT INTO visit_refs (day, host, views) VALUES (?, ?, ?) ON DUPLICATE KEY UPDATE views = views + VALUES(views)")
                .bind(dia).bind(host).bind(v).execute(&mut *tx).await?;
            sqlx::query("INSERT INTO visit_blog_refs (day, blog, host, views) VALUES (?, ?, ?, ?) ON DUPLICATE KEY UPDATE views = views + VALUES(views)")
                .bind(dia).bind(blog).bind(host).bind(v).execute(&mut *tx).await?;
        }
        for ((dia, blog, url), v) in &urls {
            sqlx::query("INSERT INTO visit_ref_urls (day, blog, url, views) VALUES (?, ?, ?, ?) ON DUPLICATE KEY UPDATE views = views + VALUES(views)")
                .bind(dia).bind(blog).bind(url).bind(v).execute(&mut *tx).await?;
        }
        let mut dims = self.dims;
        for ((dia, ip, blog), cs) in &self.campanas {
            if self.ips.get(&(*dia, ip.clone(), blog.clone())).is_some_and(|i| i.0 > 0) {
                for c in cs {
                    *dims.entry((*dia, blog.clone(), "campana", c.clone())).or_default() += 1;
                }
            }
        }
        for ((dia, blog, d, v), n) in &dims {
            sqlx::query("INSERT INTO visit_dims (day, blog, dim, value, views) VALUES (?, ?, ?, ?, ?) ON DUPLICATE KEY UPDATE views = views + VALUES(views)")
                .bind(dia).bind(blog).bind(d).bind(v).bind(n).execute(&mut *tx).await?;
        }
        for ((dia, blog, servicio), n) in &self.feeds {
            sqlx::query("INSERT INTO visit_feeds (day, blog, service, subscribers) VALUES (?, ?, ?, ?) ON DUPLICATE KEY UPDATE subscribers = GREATEST(subscribers, VALUES(subscribers))")
                .bind(dia).bind(blog).bind(servicio).bind(n).execute(&mut *tx).await?;
        }
        let mut huellas: HashMap<String, crate::geo::Huella> = HashMap::new();
        for ((dia, ip, blog), (v, b, ua)) in &self.ips {
            let h = huellas.entry(ip.clone()).or_insert_with(|| crate::geo::huella(ip));
            if h.hash.is_empty() {
                continue;
            }
            let cargadas = self.cargadas.get(&(*dia, ip.clone(), blog.clone())).copied().unwrap_or(0);
            sqlx::query("INSERT INTO visit_visitors (day, vhash, blog, views, bots, pages, ua, country, city) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) ON DUPLICATE KEY UPDATE views = views + VALUES(views), bots = bots + VALUES(bots), pages = pages + VALUES(pages), ua = VALUES(ua)")
                .bind(dia).bind(&h.hash).bind(blog).bind(v).bind(b).bind(cargadas).bind(ua).bind(&h.pais).bind(&h.ciudad).execute(&mut *tx).await?;
        }
        guardar_lectores(&mut tx, &self.lectores, &mut huellas).await?;
        // visitas: páginas seguidas del mismo visitante con menos de 30 minutos entre ellas
        let mut vistas = self.vistas;
        vistas.sort_by_key(|v| v.0);
        // (blog, huella) -> (id, última, ruta de la última)
        let mut abiertas: HashMap<(String, String), Option<(i64, NaiveDateTime, String)>> = HashMap::new();
        let mut huellas_vistas: HashMap<String, crate::geo::Huella> = HashMap::new();
        for (cuando, blog, ip, ruta) in vistas {
            let h = huellas_vistas.entry(ip.clone()).or_insert_with(|| crate::geo::huella(&ip));
            if h.hash.is_empty() {
                continue;
            }
            let clave = (blog.clone(), h.hash.clone());
            if !abiertas.contains_key(&clave) {
                let ultima: Option<(i64, NaiveDateTime, String)> =
                    sqlx::query_as("SELECT id, last_at, exit_path FROM visit_sessions WHERE blog = ? AND vhash = ? ORDER BY last_at DESC LIMIT 1")
                        .bind(&blog).bind(&h.hash).fetch_optional(&mut *tx).await?;
                abiertas.insert(clave.clone(), ultima);
            }
            let sigue = abiertas[&clave].as_ref().filter(|(_, ultima, _)| cuando >= *ultima && cuando - *ultima <= chrono::Duration::minutes(30)).cloned();
            match sigue {
                Some((id, ultima, anterior)) => {
                    // el tiempo en la página anterior: hasta que abrió esta
                    let segundos = (cuando - ultima).num_seconds();
                    if segundos > 0 {
                        sqlx::query("INSERT INTO visit_pages (day, blog, path, views, secs, timed) VALUES (?, ?, ?, 0, ?, 1) ON DUPLICATE KEY UPDATE secs = secs + VALUES(secs), timed = timed + 1")
                            .bind(ultima.date()).bind(&blog).bind(&anterior).bind(segundos).execute(&mut *tx).await?;
                    }
                    sqlx::query("UPDATE visit_sessions SET last_at = ?, pages = pages + 1, exit_path = ? WHERE id = ?")
                        .bind(cuando).bind(&ruta).bind(id).execute(&mut *tx).await?;
                    abiertas.insert(clave, Some((id, cuando, ruta)));
                }
                None => {
                    let id: i64 = sqlx::query_scalar(
                        "INSERT INTO visit_sessions (blog, vhash, day, started_at, last_at, pages, entry_path, exit_path) VALUES (?, ?, ?, ?, ?, 1, ?, ?) RETURNING id",
                    )
                    .bind(&blog).bind(&h.hash).bind(cuando.date()).bind(cuando).bind(cuando).bind(&ruta).bind(&ruta)
                    .fetch_one(&mut *tx)
                    .await?;
                    abiertas.insert(clave, Some((id, cuando, ruta)));
                }
            }
        }
        // visitantes únicos = huellas distintas con alguna página vista
        let dias: BTreeSet<NaiveDate> = self.dias.keys().map(|(d, _)| *d).collect();
        for d in dias {
            sqlx::query(
                "UPDATE visit_days v SET visitors = (SELECT COUNT(*) FROM visit_visitors i WHERE i.day = v.day AND i.blog = v.blog AND i.views > 0) WHERE v.day = ?",
            )
            .bind(d)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }
}

/// Quién ha visto cada página (visit_readers): una fila por blog, ruta y huella, con el primer día
async fn guardar_lectores(
    tx: &mut sqlx::Transaction<'_, sqlx::MySql>,
    lectores: &HashMap<(String, String, String), NaiveDate>,
    huellas: &mut HashMap<String, crate::geo::Huella>,
) -> Result<()> {
    for ((blog, ruta, ip), dia) in lectores {
        let h = huellas.entry(ip.clone()).or_insert_with(|| crate::geo::huella(ip));
        if h.hash.is_empty() {
            continue;
        }
        sqlx::query("INSERT INTO visit_readers (blog, path, vhash, day) VALUES (?, ?, ?, ?) ON DUPLICATE KEY UPDATE day = LEAST(day, VALUES(day))")
            .bind(blog).bind(ruta).bind(&h.hash).bind(dia).execute(&mut **tx).await?;
    }
    Ok(())
}

/// Rellena los lectores de cada entrada (visit_readers) con un log de Apache que ya se leyó antes
/// (las copias rotadas, descomprimidas): solo eso, sin sumar visitas otra vez. Se puede repetir.
pub async fn rellenar_lectores(db: &Db, texto: &str) -> Result<usize> {
    let mut tot = Totales::default();
    texto.lines().filter_map(parse_linea).for_each(|l| tot.anotar_cargas(&l));
    for l in texto.lines() {
        if let Some(linea) = parse_linea(l) {
            tot.sumar(&linea);
        }
    }
    let mut tx = db.begin().await?;
    let mut huellas = HashMap::new();
    guardar_lectores(&mut tx, &tot.lectores, &mut huellas).await?;
    tx.commit().await?;
    Ok(tot.lectores.len())
}

/// Lee `desde` hasta la última línea completa. Devuelve (texto, nueva posición).
fn leer_desde(f: &Path, desde: u64) -> Result<(String, u64)> {
    let mut file = std::fs::File::open(f)?;
    let len = file.metadata()?.len();
    let desde = if desde > len { 0 } else { desde };
    file.seek(SeekFrom::Start(desde))?;
    let mut buf = Vec::new();
    file.take(len - desde).read_to_end(&mut buf)?;
    let hasta = buf.iter().rposition(|&b| b == b'\n').map(|i| i + 1).unwrap_or(0);
    buf.truncate(hasta);
    Ok((String::from_utf8_lossy(&buf).into_owned(), desde + hasta as u64))
}

/// Procesa lo nuevo del log. Devuelve cuántas líneas se han leído.
pub async fn ingest(db: &Db, log: &Path) -> Result<usize> {
    let (inodo_guardado, pos): (i64, i64) = sqlx::query_as("SELECT inode, pos FROM ingest_state WHERE id = 1").fetch_one(db).await?;
    let meta = std::fs::metadata(log)?;
    let inodo = meta.ino() as i64;
    let mut textos = Vec::new();
    let nueva_pos;
    if inodo == inodo_guardado {
        let (t, p) = leer_desde(log, pos as u64)?;
        textos.push(t);
        nueva_pos = p;
    } else {
        // el log ha rotado: terminar el anterior (log.1) si es el que estábamos leyendo
        let rotado = PathBuf::from(format!("{}.1", log.display()));
        if inodo_guardado != 0 {
            if let Ok(m) = std::fs::metadata(&rotado) {
                if m.ino() as i64 == inodo_guardado {
                    textos.push(leer_desde(&rotado, pos as u64)?.0);
                }
            }
        }
        let (t, p) = leer_desde(log, 0)?;
        textos.push(t);
        nueva_pos = p;
    }
    let mut tot = Totales::default();
    // antes de sumar: quién ha cargado páginas, en lo nuevo del log o en lecturas anteriores
    let mut balizas: HashMap<(String, String), NaiveDate> = HashMap::new();
    for linea in textos.iter().flat_map(|t| t.lines()).filter_map(parse_linea) {
        tot.anotar_cargas(&linea);
        if pide_baliza(&linea) {
            let dia = linea.cuando.date();
            let d = balizas.entry((linea.ip, linea.blog)).or_insert(dia);
            *d = (*d).min(dia);
        }
    }
    for ((ip, blog), dia) in balizas {
        if tot.cargas.contains(&(ip.clone(), blog.clone())) {
            continue;
        }
        let hash = crate::geo::huella(&ip).hash;
        let antes: Option<i64> = sqlx::query_scalar("SELECT 1 FROM visit_visitors WHERE day IN (?, ?) AND vhash = ? AND blog = ? AND pages > 0 LIMIT 1")
            .bind(dia)
            .bind(dia - chrono::Duration::days(1))
            .bind(&hash)
            .bind(&blog)
            .fetch_optional(db)
            .await?;
        if antes.is_some() {
            tot.cargas.insert((ip, blog));
        }
    }
    let mut n = 0;
    for t in &textos {
        for l in t.lines() {
            if let Some(linea) = parse_linea(l) {
                tot.sumar(&linea);
                n += 1;
            }
        }
    }
    let primer_dia = tot.ips.keys().map(|k| k.0).min();
    tot.guardar(db).await?;
    if let Some(d) = primer_dia {
        apuntar_disfrazados(db, d).await?;
    }
    sqlx::query("UPDATE ingest_state SET inode = ?, pos = ?, updated_at = ? WHERE id = 1")
        .bind(inodo)
        .bind(nueva_pos as i64)
        .bind(crate::db::now())
        .execute(db)
        .await?;
    if let Err(e) = repasar_logs(db, log).await {
        eprintln!("no se pudieron repasar los logs guardados: {e:#}");
    }
    if let Err(e) = actualizar_mes(db).await {
        eprintln!("no se pudieron contar los visitantes del mes: {e:#}");
    }
    Ok(n)
}

/// Una sola vez, al estrenar el filtro de la baliza: con los logs que guarda Apache (el actual,
/// .1 y .N.gz) apunta en visit_disguised (reason = 1) a quien pidió la baliza un día sin haber
/// cargado ninguna página, de ningún blog, ese día ni el anterior. No borra visitas: se deshace con
/// DELETE FROM visit_disguised WHERE reason = 1.
async fn repasar_logs(db: &Db, log: &Path) -> Result<()> {
    let hecho: i64 = sqlx::query_scalar("SELECT CAST(reviewed AS SIGNED) FROM ingest_state WHERE id = 1").fetch_one(db).await?;
    if hecho != 0 {
        return Ok(());
    }
    let mut balizas: HashSet<(NaiveDate, String)> = HashSet::new();
    let mut cargas: HashSet<(NaiveDate, String)> = HashSet::new();
    let mut primero: Option<NaiveDate> = None;
    let mut ficheros = vec![log.to_path_buf(), PathBuf::from(format!("{}.1", log.display()))];
    ficheros.extend((2..60).map(|i| PathBuf::from(format!("{}.{i}.gz", log.display()))));
    for f in ficheros.iter().filter(|f| f.exists()) {
        let fichero = std::fs::File::open(f)?;
        let lector: Box<dyn Read + Send> = if f.extension().is_some_and(|e| e == "gz") {
            Box::new(flate2::read::MultiGzDecoder::new(fichero))
        } else {
            Box::new(fichero)
        };
        // línea a línea: descomprimidos ocupan más memoria de la que tiene el servicio
        for l in BufReader::new(lector).split(b'\n') {
            let Some(l) = parse_linea(&String::from_utf8_lossy(&l?)) else { continue };
            let dia = l.cuando.date();
            primero = Some(primero.map_or(dia, |p| p.min(dia)));
            if carga_pagina(&l) {
                cargas.insert((dia, l.ip));
            } else if pide_baliza(&l) {
                balizas.insert((dia, l.ip));
            }
        }
    }
    let disfrazados = sin_pagina(&balizas, &cargas, primero);
    let mut tx = db.begin().await?;
    for (dia, ip) in &disfrazados {
        let h = crate::geo::huella(ip).hash;
        if !h.is_empty() {
            sqlx::query("INSERT IGNORE INTO visit_disguised (day, vhash, reason) VALUES (?, ?, 1)").bind(dia).bind(&h).execute(&mut *tx).await?;
        }
    }
    sqlx::query("UPDATE ingest_state SET reviewed = 1 WHERE id = 1").execute(&mut *tx).await?;
    tx.commit().await?;
    println!("logs guardados repasados: {} visitantes (por día) pidieron la baliza sin cargar ninguna página", disfrazados.len());
    Ok(())
}

/// (día, IP) con baliza y sin página cargada ese día ni el anterior. El primer día de los logs se
/// deja fuera: puede estar a medias y faltar la carga de la página.
fn sin_pagina(balizas: &HashSet<(NaiveDate, String)>, cargas: &HashSet<(NaiveDate, String)>, primero: Option<NaiveDate>) -> Vec<(NaiveDate, String)> {
    balizas
        .iter()
        .filter(|(d, ip)| Some(*d) != primero && !cargas.contains(&(*d, ip.clone())) && !cargas.contains(&(*d - chrono::Duration::days(1), ip.clone())))
        .cloned()
        .collect()
}

/// Visitantes únicos (huellas distintas) del mes en curso en todo zonalibre, para el pie de la
/// portada. Humano: ha cargado la baliza (solo la piden los navegadores que pintan la página) y
/// ese día no era un robot disfrazado. Robot: cualquier otra huella que haya pedido algo (User-Agent
/// de robot, robots disfrazados y lo que pide páginas sin pintarlas). Tarda ~25 s, así que se
/// recalcula como mucho una vez por hora y se guarda en visit_months.
pub async fn actualizar_mes(db: &Db) -> Result<()> {
    use chrono::{Datelike, NaiveDate};
    let ahora = crate::db::now();
    let mes = ahora.format("%Y-%m").to_string();
    let ultima: Option<chrono::NaiveDateTime> =
        sqlx::query_scalar("SELECT updated_at FROM visit_months WHERE month = ?").bind(&mes).fetch_optional(db).await?;
    if ultima.is_some_and(|u| ahora - u < chrono::Duration::hours(1)) {
        return Ok(());
    }
    let desde = NaiveDate::from_ymd_opt(ahora.year(), ahora.month(), 1).unwrap();
    let humanos: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT COUNT(DISTINCT vhash) FROM visit_visitors WHERE day >= ? AND views > 0 AND {}",
        sql_sin_disfrazados()
    )))
    .bind(desde)
    .bind(desde)
    .fetch_one(db)
    .await?;
    let todos: i64 = sqlx::query_scalar("SELECT COUNT(DISTINCT vhash) FROM visit_visitors WHERE day >= ?").bind(desde).fetch_one(db).await?;
    sqlx::query("INSERT INTO visit_months (month, humans, robots, updated_at) VALUES (?, ?, ?, ?) ON DUPLICATE KEY UPDATE humans = VALUES(humans), robots = VALUES(robots), updated_at = VALUES(updated_at)")
        .bind(&mes)
        .bind(humanos)
        .bind((todos - humanos).max(0))
        .bind(crate::db::now())
        .execute(db)
        .await?;
    Ok(())
}

/// 12345 -> "12.345"
pub fn miles(n: i64) -> String {
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push('.');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn miles_con_punto() {
        assert_eq!(miles(0), "0");
        assert_eq!(miles(999), "999");
        assert_eq!(miles(1000), "1.000");
        assert_eq!(miles(537331), "537.331");
        assert_eq!(miles(1234567), "1.234.567");
    }

    #[test]
    fn lee_una_linea() {
        let l = parse_linea(r#"lagranota.zonalibre.org 83.1.2.3 [28/Nov/2026:19:02:01 +0100] "GET /archives/2009/04/a.html?x=1 HTTP/1.1" 200 1234 "https://www.google.com/search?q=a" "Mozilla/5.0 (Macintosh)""#).unwrap();
        assert_eq!(l.blog, "lagranota");
        assert_eq!(l.ip, "83.1.2.3");
        assert_eq!(l.ruta, "/archives/2009/04/a.html");
        assert_eq!(l.cuando.to_string(), "2026-11-28 18:02:01");
        assert_eq!(host_referer(&l.referer).as_deref(), Some("google.com"));
        assert!(!es_bot(&l.ua));
        assert!(es_bot("Mozilla/5.0 (compatible; Googlebot/2.1)"));
        assert!(es_bot("-"));
        assert!(!es_bot("Mozilla/5.0 (Linux; Android 10; SM-G973F) AppleWebKit/537.36 Chrome/120 Mobile Safari/537.36"));
    }

    #[test]
    fn baliza() {
        let h = con_baliza("<html><body><p>hola</p></BODY></html>", "/2026/11/señal.html");
        assert!(h.contains(r#"<img src="/zl-visita.gif?p=/2026/11/se%C3%B1al.html&amp;s=o&amp;t=c""#) && h.ends_with("</picture></BODY></html>"));
        assert!(h.contains(r#"<source media="(max-width:600px) and (prefers-color-scheme:dark)" srcset="/zl-visita.gif?p=/2026/11/se%C3%B1al.html&amp;s=m&amp;t=o">"#));
        assert!(h.contains(r#"<source media="(prefers-color-scheme:dark)" srcset="/zl-visita.gif?p=/2026/11/se%C3%B1al.html&amp;s=o&amp;t=o">"#));
        assert_eq!(h.matches("<source").count(), 5);
        assert_eq!(con_baliza(&h, "/otra"), h);
        assert_eq!(con_baliza("sin cuerpo", "/"), "sin cuerpo");
        let l = parse_linea(r#"roge.zonalibre.org 83.1.2.3 [28/Nov/2026:19:02:01 +0100] "GET /zl-visita.gif?p=/2026/11/se%C3%B1al.html&s=m&t=o HTTP/1.1" 200 43 "https://roge.zonalibre.org/2026/11/x.html" "Mozilla/5.0 (iPhone; CPU iPhone OS 18_7 like Mac OS X) AppleWebKit/605.1.15 Version/18.0 Mobile/15E148 Safari/604.1" "es-ES,es;q=0.9""#).unwrap();
        assert_eq!(l.idioma, "es-ES,es;q=0.9");
        assert_eq!(l.ruta, BALIZA);
        assert_eq!(ruta_de_baliza(&l.query).as_deref(), Some("/2026/11/señal.html"));
        assert_eq!(ruta_de_baliza("p=http://evil"), None);
        assert_eq!(ruta_de_baliza("p=/index.html").as_deref(), Some("/"));
        assert_eq!(ruta_de_baliza("p=/archives/index.html").as_deref(), Some("/archives/"));
        // solo cuenta la baliza; la página da el «de dónde viene» si hubo baliza
        let mut t = Totales::default();
        let pag = parse_linea(r#"roge.zonalibre.org 83.1.2.3 [28/Nov/2026:19:02:00 +0100] "GET /2026/11/x.html HTTP/1.1" 200 900 "https://www.google.com/" "Mozilla/5.0 (Macintosh)""#).unwrap();
        let falso = parse_linea(r#"roge.zonalibre.org 9.9.9.9 [28/Nov/2026:19:02:00 +0100] "GET /2026/11/x.html HTTP/1.1" 200 900 "https://spam.example/" "Mozilla/5.0 (Windows NT 10.0) Chrome/157""#).unwrap();
        [&pag, &falso, &l].into_iter().for_each(|x| t.anotar_cargas(x));
        t.sumar(&pag);
        t.sumar(&falso);
        t.sumar(&l);
        assert_eq!(t.dias.values().sum::<i64>(), 1);
        assert_eq!(t.paginas.keys().next().map(|k| k.2.as_str()), Some("/2026/11/señal.html"));
        assert_eq!(t.ips.values().filter(|v| v.0 > 0).count(), 1);
        let dim = |d: &str, v: &str| t.dims.iter().any(|(k, n)| k.2 == d && k.3 == v && *n == 1);
        assert!(dim("dispositivo", "Móvil") && dim("navegador", "Safari") && dim("sistema", "iPhone") && dim("idioma", "es-ES"));
        assert!(dim("pantalla", "Pequeña (hasta 600 px)") && dim("tema", "Oscuro"));
        assert_eq!(t.vistas.len(), 1);
        // el «de dónde viene» con la dirección exacta, solo del que pidió la baliza
        let refs: Vec<_> = t.refs.iter().filter(|(k, _)| k.1 == "83.1.2.3").flat_map(|(_, v)| v.clone()).collect();
        assert_eq!(refs, vec![("google.com".to_string(), "google.com/".to_string())]);
    }

    #[test]
    fn lectores_por_pagina() {
        let ua = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_7 like Mac OS X) AppleWebKit/605.1.15 Version/18.0 Mobile/15E148 Safari/604.1";
        let linea = |ip: &str, dia: &str, ruta: &str, ua: &str| {
            parse_linea(&format!(r#"roge.zonalibre.org {ip} [{dia}/Nov/2026:19:02:01 +0100] "GET {ruta} HTTP/1.1" 200 43 "-" "{ua}""#)).unwrap()
        };
        let mut t = Totales::default();
        for l in [
            linea("83.1.2.3", "29", "/zl-visita.gif?p=/2026/11/a.html&s=m&t=c", ua),
            linea("83.1.2.3", "28", "/zl-visita.gif?p=/2026/11/a.html&s=m&t=c", ua),
            linea("83.1.2.4", "29", "/zl-visita.gif?p=/2026/11/a.html&s=m&t=c", ua),
            linea("83.1.2.5", "29", "/zl-visita.gif?p=/2026/11/a.html&s=m&t=c", "Mozilla/5.0 (compatible; Googlebot/2.1)"),
            linea("83.1.2.6", "29", "/2026/11/a.html", ua),
            linea("83.1.2.7", "29", "/_lectores.json", ua),
        ] {
            // los dos primeros han cargado la página
            t.cargas.extend(["83.1.2.3", "83.1.2.4", "83.1.2.5"].map(|ip| (ip.to_string(), "roge".to_string())));
            t.sumar(&l);
        }
        let mut v: Vec<_> = t.lectores.iter().map(|((b, r, ip), d)| (b.as_str(), r.as_str(), ip.as_str(), d.to_string())).collect();
        v.sort();
        assert_eq!(v, vec![("roge", "/2026/11/a.html", "83.1.2.3", "2026-11-28".into()), ("roge", "/2026/11/a.html", "83.1.2.4", "2026-11-29".into())]);
        // pedir el JSON de los lectores no es una página vista
        assert_eq!(t.dias.values().sum::<i64>(), 3);
    }

    #[test]
    fn baliza_sin_pagina() {
        let ua = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";
        let linea = |blog: &str, ip: &str, dia: &str, ruta: &str, estado: u16, ua: &str| {
            parse_linea(&format!(r#"{blog}.zonalibre.org {ip} [{dia}/Nov/2026:19:02:01 +0100] "GET {ruta} HTTP/1.1" {estado} 43 "-" "{ua}""#)).unwrap()
        };
        const B: &str = "/zl-visita.gif?p=/a.html&s=o&t=c";
        let lineas = [
            linea("roge", "83.1.2.3", "29", B, 200, ua), // la baliza sale antes que su página: cuenta
            linea("roge", "83.1.2.3", "29", "/a.html", 200, ua),
            linea("roge", "83.1.2.4", "29", "/a.html", 304, ua), // página de la caché del navegador
            linea("roge", "83.1.2.4", "29", B, 200, ua),
            linea("roge", "9.9.9.9", "29", B, 200, ua), // solo la imagen
            linea("roge", "9.9.9.9", "29", "/img/a.jpg", 200, ua),
            linea("otro", "83.1.2.3", "29", B, 200, ua), // cargó páginas, pero de otro blog
            linea("roge", "9.9.9.8", "29", "/a.html", 404, ua), // la página no existía
            linea("roge", "9.9.9.8", "29", B, 200, ua),
        ];
        let mut t = Totales::default();
        lineas.iter().for_each(|l| t.anotar_cargas(l));
        lineas.iter().for_each(|l| t.sumar(l));
        assert_eq!(t.dias.values().sum::<i64>(), 2);
        assert_eq!(t.vistas.len(), 2);
        assert_eq!(t.dims.iter().filter(|(k, _)| k.2 == "robot" && k.3 == ROBOT_SIN_PAGINA).map(|(_, n)| n).sum::<i64>(), 3);
        assert_eq!(t.cargadas.values().sum::<i64>(), 2);

        let d = |x| NaiveDate::from_ymd_opt(2026, 11, x).unwrap();
        let k = |x, ip: &str| (d(x), ip.to_string());
        let balizas = HashSet::from([k(27, "a"), k(28, "a"), k(28, "b"), k(29, "b"), k(29, "c"), k(30, "b")]);
        let cargas = HashSet::from([k(28, "b"), k(29, "a")]);
        let mut v = sin_pagina(&balizas, &cargas, Some(d(27)));
        v.sort();
        assert_eq!(v, vec![k(28, "a"), k(29, "c"), k(30, "b")]);
    }

    #[test]
    fn clasificadores() {
        assert_eq!(clasificar("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/157.0.0.0 Safari/537.36"), ("Ordenador", "Chrome", "Windows"));
        assert_eq!(clasificar("Mozilla/5.0 (Linux; Android 14; SM-S918B) AppleWebKit/537.36 Chrome/130 Mobile Safari/537.36"), ("Móvil", "Chrome", "Android"));
        assert_eq!(clasificar("Mozilla/5.0 (iPad; CPU OS 17_0 like Mac OS X) AppleWebKit/605.1.15 Version/17.0 Mobile/15E148 Safari/604.1"), ("Tableta", "Safari", "iPad"));
        assert_eq!(clasificar("Mozilla/5.0 (Macintosh; Intel Mac OS X 14.1; rv:132.0) Gecko/20100101 Firefox/132.0"), ("Ordenador", "Firefox", "Mac"));
        assert_eq!(clasificar("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/130 Safari/537.36 Edg/130.0"), ("Ordenador", "Edge", "Windows"));
        assert_eq!(idioma("es-es,es;q=0.9").as_deref(), Some("es-ES"));
        assert_eq!(idioma("ca").as_deref(), Some("ca"));
        assert_eq!(idioma("*"), None);
        assert_eq!(idioma(""), None);
        assert_eq!(robot("Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)"), "Google");
        assert_eq!(robot("Mozilla/5.0 AppleWebKit/537.36 (KHTML, like Gecko; compatible; ClaudeBot/1.0; +claudebot@anthropic.com)"), "Anthropic (Claude)");
        assert_eq!(robot("Mozilla/5.0 (compatible; GPTBot/1.2; +https://openai.com/gptbot)"), "OpenAI (ChatGPT)");
        assert_eq!(robot("-"), "Sin identificar");
        assert_eq!(suscriptores("Feedly/1.0 (+http://www.feedly.com/fetcher.html; 12 subscribers; )"), Some(("Feedly".into(), 12)));
        assert_eq!(suscriptores("Mozilla/5.0 (compatible; Inoreader/1.0; +https://www.inoreader.com; 3 subscribers)").map(|x| x.1), Some(3));
        assert_eq!(suscriptores("Mozilla/5.0 (Windows)"), None);
        assert_eq!(campana("utm_source=newsletter&utm_campaign=lanzamiento%20lledias").as_deref(), Some("newsletter / lanzamiento lledias"));
        assert_eq!(campana("fbclid=x"), None);
        assert!(es_feed("/feed.xml") && es_feed("/index.rdf") && !es_feed("/a.html"));
        assert_eq!(url_referer("https://www.forocoches.com/foro/showthread.php?t=123#post9").as_deref(), Some("forocoches.com/foro/showthread.php?t=123"));
        assert_eq!(url_referer("https://roge.zonalibre.org/x"), None);
    }

    #[test]
    fn paginas_y_hosts() {
        assert!(es_pagina("/") && es_pagina("/archivo/") && es_pagina("/a.html") && es_pagina("/x.php") && es_pagina("/sinext"));
        assert!(!es_pagina("/estilo.css") && !es_pagina("/img/a.jpg") && !es_pagina("/MT/x.html") && !es_pagina("/feed.xml"));
        assert_eq!(blog_de("www.zonalibre.org").as_deref(), Some("www"));
        assert_eq!(blog_de("Penteo.zonalibre.org:443").as_deref(), Some("penteo"));
        assert_eq!(blog_de("evil.com"), None);
        assert_eq!(blog_de("a.b.zonalibre.org"), None);
        assert_eq!(host_referer("https://penteo.zonalibre.org/x"), None);
    }
}
