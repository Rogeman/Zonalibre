//! Visitas a los blogs a partir del log de Apache (formato "zonalibre", ver deploy/):
//!   %{Host}i %a %t "%r" %>s %O "%{Referer}i" "%{User-Agent}i"
//! Se lee solo lo nuevo desde la última vez (posición e inodo guardados), también tras la
//! rotación diaria del log. Se ejecuta cada pocos minutos con `zonalibre ingest-log`.
//! De cada visitante se guarda la huella de su IP y su localización (ver geo.rs), nunca la IP.
//!
//! Una página vista cuenta cuando el navegador pide la «baliza»: una imagen invisible de 1 píxel
//! (/zl-visita.gif?p=<ruta de la página>) que el generador pone en cada página. Los rastreadores
//! que solo bajan el HTML (muchos se hacen pasar por un Chrome) no la piden, así que no cuentan.
//! Los blogs no admiten JavaScript, por eso es una imagen.

use crate::db::Db;
use anyhow::Result;
use chrono::{DateTime, NaiveDate, NaiveDateTime, Timelike};
use std::collections::{BTreeSet, HashMap};
use std::io::{Read, Seek, SeekFrom};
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

/// Pone la baliza de visitas al final del <body> de una página (si no la tiene ya)
pub fn con_baliza(html: &str, ruta: &str) -> String {
    if html.contains(BALIZA) {
        return html.to_string();
    }
    let Some(p) = html.to_ascii_lowercase().rfind("</body") else { return html.to_string() };
    format!(
        "{}<img src=\"{BALIZA}?p={}\" alt=\"\" width=\"1\" height=\"1\" style=\"position:absolute;left:-9999px;width:1px;height:1px;border:0\">{}",
        &html[..p],
        codificar(ruta),
        &html[p..]
    )
}

/// Ruta de la página de una petición a la baliza (parámetro p)
fn ruta_de_baliza(query: &str) -> Option<String> {
    let v = query.split('&').find_map(|kv| kv.strip_prefix("p="))?;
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
}

fn re_linea() -> &'static regex::Regex {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(r#"^(\S+) (\S+) \[([^\]]+)\] "([^"]*)" (\d{3}) \S+ "([^"]*)" "([^"]*)""#).unwrap()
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

pub fn es_bot(ua: &str) -> bool {
    let ua = ua.trim();
    ua.is_empty() || ua == "-" || re_bot().is_match(ua)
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
    /// (día, IP, blog) -> webs de fuera desde las que llegó a una página; solo cuentan si
    /// esa IP pidió alguna baliza (es decir, si era una persona con navegador)
    refs: HashMap<(NaiveDate, String, String), Vec<String>>,
    /// (día, IP, blog) -> (páginas, robots, navegador). La IP solo vive en memoria: se guarda su huella.
    ips: HashMap<(NaiveDate, String, String), (i64, i64, String)>,
}

impl Totales {
    fn sumar(&mut self, l: &Linea) {
        if l.metodo != "GET" && l.metodo != "HEAD" {
            return;
        }
        let hora = l.cuando.with_minute(0).and_then(|h| h.with_second(0)).unwrap_or(l.cuando);
        let dia = l.cuando.date();
        let bot = es_bot(&l.ua);
        let h = self.horas.entry((hora, l.blog.clone())).or_default();
        let ip = self.ips.entry((dia, l.ip.clone(), l.blog.clone())).or_default();
        ip.2 = l.ua.chars().take(255).collect();
        if bot {
            h.1 += 1;
            ip.1 += 1;
            return;
        }
        // una página vista = una petición a la baliza (lleva la ruta de la página)
        if l.ruta == BALIZA {
            if !matches!(l.estado, 200 | 304) {
                return;
            }
            let Some(ruta) = ruta_de_baliza(&l.query) else { return };
            h.0 += 1;
            ip.0 += 1;
            *self.dias.entry((dia, l.blog.clone())).or_default() += 1;
            *self.paginas.entry((dia, l.blog.clone(), ruta)).or_default() += 1;
            return;
        }
        // la página en sí: solo para saber de dónde viene
        if l.estado == 200 && es_pagina(&l.ruta) {
            if let Some(r) = host_referer(&l.referer) {
                self.refs.entry((dia, l.ip.clone(), l.blog.clone())).or_default().push(r);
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
        for ((dia, ip, blog), hosts) in &self.refs {
            if self.ips.get(&(*dia, ip.clone(), blog.clone())).is_some_and(|i| i.0 > 0) {
                for h in hosts {
                    *refs.entry((*dia, blog.clone(), h.clone())).or_default() += 1;
                }
            }
        }
        for ((dia, blog, host), v) in &refs {
            sqlx::query("INSERT INTO visit_refs (day, host, views) VALUES (?, ?, ?) ON DUPLICATE KEY UPDATE views = views + VALUES(views)")
                .bind(dia).bind(host).bind(v).execute(&mut *tx).await?;
            sqlx::query("INSERT INTO visit_blog_refs (day, blog, host, views) VALUES (?, ?, ?, ?) ON DUPLICATE KEY UPDATE views = views + VALUES(views)")
                .bind(dia).bind(blog).bind(host).bind(v).execute(&mut *tx).await?;
        }
        let mut huellas: HashMap<&str, crate::geo::Huella> = HashMap::new();
        for ((dia, ip, blog), (v, b, ua)) in &self.ips {
            let h = huellas.entry(ip.as_str()).or_insert_with(|| crate::geo::huella(ip));
            if h.hash.is_empty() {
                continue;
            }
            sqlx::query("INSERT INTO visit_visitors (day, vhash, blog, views, bots, ua, country, city) VALUES (?, ?, ?, ?, ?, ?, ?, ?) ON DUPLICATE KEY UPDATE views = views + VALUES(views), bots = bots + VALUES(bots), ua = VALUES(ua)")
                .bind(dia).bind(&h.hash).bind(blog).bind(v).bind(b).bind(ua).bind(&h.pais).bind(&h.ciudad).execute(&mut *tx).await?;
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
    let mut n = 0;
    for t in &textos {
        for l in t.lines() {
            if let Some(linea) = parse_linea(l) {
                tot.sumar(&linea);
                n += 1;
            }
        }
    }
    tot.guardar(db).await?;
    sqlx::query("UPDATE ingest_state SET inode = ?, pos = ?, updated_at = ? WHERE id = 1")
        .bind(inodo)
        .bind(nueva_pos as i64)
        .bind(crate::db::now())
        .execute(db)
        .await?;
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(h.contains(r#"<img src="/zl-visita.gif?p=/2026/11/se%C3%B1al.html""#) && h.ends_with("</BODY></html>"));
        assert_eq!(con_baliza(&h, "/otra"), h);
        assert_eq!(con_baliza("sin cuerpo", "/"), "sin cuerpo");
        let l = parse_linea(r#"roge.zonalibre.org 83.1.2.3 [28/Nov/2026:19:02:01 +0100] "GET /zl-visita.gif?p=/2026/11/se%C3%B1al.html HTTP/1.1" 200 43 "https://roge.zonalibre.org/2026/11/x.html" "Mozilla/5.0 (Macintosh)""#).unwrap();
        assert_eq!(l.ruta, BALIZA);
        assert_eq!(ruta_de_baliza(&l.query).as_deref(), Some("/2026/11/señal.html"));
        assert_eq!(ruta_de_baliza("p=http://evil"), None);
        assert_eq!(ruta_de_baliza("p=/index.html").as_deref(), Some("/"));
        assert_eq!(ruta_de_baliza("p=/archives/index.html").as_deref(), Some("/archives/"));
        // solo cuenta la baliza; la página da el «de dónde viene» si hubo baliza
        let mut t = Totales::default();
        let pag = parse_linea(r#"roge.zonalibre.org 83.1.2.3 [28/Nov/2026:19:02:00 +0100] "GET /2026/11/x.html HTTP/1.1" 200 900 "https://www.google.com/" "Mozilla/5.0 (Macintosh)""#).unwrap();
        let falso = parse_linea(r#"roge.zonalibre.org 9.9.9.9 [28/Nov/2026:19:02:00 +0100] "GET /2026/11/x.html HTTP/1.1" 200 900 "https://spam.example/" "Mozilla/5.0 (Windows NT 10.0) Chrome/157""#).unwrap();
        t.sumar(&pag);
        t.sumar(&falso);
        t.sumar(&l);
        assert_eq!(t.dias.values().sum::<i64>(), 1);
        assert_eq!(t.paginas.keys().next().map(|k| k.2.as_str()), Some("/2026/11/señal.html"));
        assert_eq!(t.ips.values().filter(|v| v.0 > 0).count(), 1);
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
