//! Visitas a los blogs a partir del log de Apache (formato "zonalibre", ver deploy/):
//!   %{Host}i %a %t "%r" %>s %O "%{Referer}i" "%{User-Agent}i"
//! Se lee solo lo nuevo desde la última vez (posición e inodo guardados), también tras la
//! rotación diaria del log. Se ejecuta cada pocos minutos con `zonalibre ingest-log`.
//! De cada visitante se guarda la huella de su IP y su localización (ver geo.rs), nunca la IP.

use crate::db::Db;
use anyhow::Result;
use chrono::{DateTime, NaiveDate, NaiveDateTime, Timelike};
use std::collections::{BTreeSet, HashMap};
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[derive(Debug, PartialEq)]
pub struct Linea {
    pub blog: String,
    pub ip: String,
    pub cuando: NaiveDateTime,
    pub metodo: String,
    pub ruta: String,
    pub estado: u16,
    pub referer: String,
    pub ua: String,
}

fn re_linea() -> &'static regex_lite::Regex {
    static RE: OnceLock<regex_lite::Regex> = OnceLock::new();
    RE.get_or_init(|| {
        regex_lite::Regex::new(r#"^(\S+) (\S+) \[([^\]]+)\] "([^"]*)" (\d{3}) \S+ "([^"]*)" "([^"]*)""#).unwrap()
    })
}

fn re_bot() -> &'static regex_lite::Regex {
    static RE: OnceLock<regex_lite::Regex> = OnceLock::new();
    RE.get_or_init(|| {
        regex_lite::Regex::new(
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
    let ruta = req.next().unwrap_or("").split('?').next().unwrap_or("").to_string();
    Some(Linea {
        blog,
        ip: c[2].chars().take(45).collect(),
        cuando,
        metodo,
        ruta,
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
    refs: HashMap<(NaiveDate, String), i64>,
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
        let pagina = l.estado == 200 && es_pagina(&l.ruta);
        let h = self.horas.entry((hora, l.blog.clone())).or_default();
        let ip = self.ips.entry((dia, l.ip.clone(), l.blog.clone())).or_default();
        ip.2 = l.ua.chars().take(255).collect();
        if bot {
            h.1 += 1;
            ip.1 += 1;
            return;
        }
        if !pagina {
            return;
        }
        h.0 += 1;
        ip.0 += 1;
        *self.dias.entry((dia, l.blog.clone())).or_default() += 1;
        let ruta: String = l.ruta.chars().take(255).collect();
        *self.paginas.entry((dia, l.blog.clone(), ruta)).or_default() += 1;
        if let Some(r) = host_referer(&l.referer) {
            *self.refs.entry((dia, r)).or_default() += 1;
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
        for ((dia, host), v) in &self.refs {
            sqlx::query("INSERT INTO visit_refs (day, host, views) VALUES (?, ?, ?) ON DUPLICATE KEY UPDATE views = views + VALUES(views)")
                .bind(dia).bind(host).bind(v).execute(&mut *tx).await?;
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
