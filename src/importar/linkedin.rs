//! LinkedIn: zip de «Obtener una copia de tus datos» (Get a copy of your data).
//!
//! - Las publicaciones están en Shares.csv (Date, ShareLink, ShareCommentary, SharedUrl, MediaUrl,
//!   Visibility; el texto lleva saltos de línea y comillas dentro de las comillas del CSV).
//! - Los artículos, en Articles/…/*.html: título, «Created on…», «Published on…» y el cuerpo.
//! - Las fotos no vienen en el zip: MediaUrl apunta al CDN de LinkedIn (y puede haber caducado). Se
//!   intentan bajar al importar; si no se puede, se avisa y la entrada se queda sin ellas.
//! - Sin marcar: lo compartido sin texto propio.
//! - Nada de otras personas: no se leen comentarios, reacciones, contactos ni mensajes; las
//!   menciones quedan como texto plano.

use super::{base, entidades, leer_datos, limpiar_url, Enlace, Exportacion, Indice, Publicacion, Zips};
use anyhow::Result;
use chrono::NaiveDateTime;
use regex::Regex;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::sync::LazyLock;

/// ¿Shares.csv? (también Shares_1.csv… si LinkedIn lo parte)
fn es_fichero_de_publicaciones(nombre: &str) -> bool {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^shares(_\d+)?\.csv$").unwrap());
    RE.is_match(&base(nombre).to_ascii_lowercase())
}

/// ¿Artículo? (Articles/Articles/loquesea.html)
fn es_articulo(nombre: &str) -> bool {
    let n = nombre.to_ascii_lowercase();
    (n.starts_with("articles/") || n.contains("/articles/")) && (n.ends_with(".html") || n.ends_with(".htm"))
}

/// CSV (RFC 4180): comillas dobles, "" dentro, saltos de línea dentro de las comillas, BOM y CRLF.
pub fn csv(texto: &str) -> Vec<Vec<String>> {
    let texto = texto.trim_start_matches('\u{feff}');
    let mut filas = Vec::new();
    let mut fila = Vec::new();
    let mut campo = String::new();
    let mut comillas = false;
    let mut cs = texto.chars().peekable();
    while let Some(c) = cs.next() {
        if comillas {
            if c == '"' {
                if cs.peek() == Some(&'"') {
                    cs.next();
                    campo.push('"');
                } else {
                    comillas = false;
                }
            } else {
                campo.push(c);
            }
            continue;
        }
        match c {
            '"' => comillas = true,
            ',' => fila.push(std::mem::take(&mut campo)),
            '\r' => {}
            '\n' => {
                fila.push(std::mem::take(&mut campo));
                if !(fila.len() == 1 && fila[0].is_empty()) {
                    filas.push(std::mem::take(&mut fila));
                }
                fila.clear();
            }
            _ => campo.push(c),
        }
    }
    if !campo.is_empty() || !fila.is_empty() {
        fila.push(campo);
        filas.push(fila);
    }
    filas
}

/// Columna por su nombre (sin mayúsculas, espacios ni guiones)
fn columna(cabecera: &[String], nombres: &[&str]) -> Option<usize> {
    let norm = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
    let cab: Vec<String> = cabecera.iter().map(|c| norm(c)).collect();
    nombres.iter().find_map(|n| cab.iter().position(|c| c == n))
}

fn fecha(s: &str) -> Option<NaiveDateTime> {
    let s = s.trim().trim_end_matches(" UTC");
    for f in ["%Y-%m-%d %H:%M:%S", "%Y-%m-%dT%H:%M:%S", "%Y-%m-%d %H:%M", "%m/%d/%Y %H:%M:%S", "%m/%d/%y, %I:%M %p", "%m/%d/%Y %I:%M %p"] {
        if let Ok(d) = NaiveDateTime::parse_from_str(s, f) {
            return Some(d);
        }
    }
    chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok().and_then(|d| d.and_hms_opt(12, 0, 0))
}

/// Texto de una publicación: hashtags y menciones con el formato interno de LinkedIn, a texto plano.
fn limpiar_texto(s: &str) -> String {
    // {hashtag|\#|zonalibre} -> #zonalibre
    static HASHTAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{hashtag\|\\?#\|([^}|]*)\}").unwrap());
    // @[Nombre](urn:li:person:…) -> Nombre
    static MENCION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"@?\[([^\]]*)\]\(urn:li:[^)]*\)").unwrap());
    let s = s.replace("\r\n", "\n");
    let s = HASHTAG.replace_all(&s, "#$1");
    let s = MENCION.replace_all(&s, "$1");
    s.trim().to_string()
}

fn clave(de: &str) -> String {
    let h = Sha256::digest(de.as_bytes());
    format!("li-{}", &hex::encode(h)[..32])
}

pub fn leer(zips: &mut Zips, indice: &Indice) -> Result<Exportacion> {
    let mut publicaciones = Vec::new();
    let mut avisos = Vec::new();
    let mut vistas = HashSet::new();
    let mut ficheros: Vec<(String, (usize, usize))> = indice.nombres().filter(|(n, _)| es_fichero_de_publicaciones(n)).map(|(n, l)| (n.clone(), *l)).collect();
    ficheros.sort();
    let mut articulos: Vec<(String, (usize, usize))> = indice.nombres().filter(|(n, _)| es_articulo(n)).map(|(n, l)| (n.clone(), *l)).collect();
    articulos.sort();
    for (_, loc) in &ficheros {
        let datos = leer_datos(zips, *loc)?;
        let filas = csv(&String::from_utf8_lossy(&datos));
        let Some((cab, filas)) = filas.split_first() else { continue };
        let c_fecha = columna(cab, &["date", "fecha", "createdat"]);
        let c_enlace = columna(cab, &["sharelink", "link", "enlace"]);
        let c_texto = columna(cab, &["sharecommentary", "commentary", "comentario", "texto"]);
        let c_url = columna(cab, &["sharedurl", "url"]);
        let c_media = columna(cab, &["mediaurl", "media"]);
        let (Some(c_fecha), Some(c_texto)) = (c_fecha, c_texto) else {
            avisos.push("Shares.csv no tiene las columnas que se esperaban (Date, ShareCommentary…).".into());
            continue;
        };
        let celda = |f: &Vec<String>, c: Option<usize>| c.and_then(|c| f.get(c)).map(|s| s.trim().to_string()).unwrap_or_default();
        let mut sin_fecha = 0;
        for f in filas {
            let Some(cuando) = fecha(&celda(f, Some(c_fecha))) else {
                sin_fecha += 1;
                continue;
            };
            let texto = limpiar_texto(&celda(f, Some(c_texto)));
            let enlace = celda(f, c_enlace);
            let k = clave(if enlace.is_empty() { format!("{cuando}\n{texto}") } else { enlace.clone() }.as_str());
            if !vistas.insert(k.clone()) {
                continue;
            }
            let mut p = Publicacion::nueva(k, cuando);
            p.texto = texto;
            if let Some(u) = limpiar_url(&celda(f, c_url)) {
                if !p.texto.contains(&u) {
                    p.enlaces.push(Enlace { url: u, nombre: String::new() });
                }
            }
            for u in celda(f, c_media).split_whitespace() {
                if (u.starts_with("https://") || u.starts_with("http://")) && !p.fotos.iter().any(|x| x == u) && !p.enlaces.iter().any(|e| e.url == u) {
                    p.fotos.push(u.to_string());
                }
            }
            if !enlace.is_empty() && enlace.starts_with("http") {
                p.url_antigua = Some(enlace);
            }
            if p.texto.is_empty() {
                p.descartar = Some(if p.enlaces.is_empty() && p.fotos.is_empty() { "sin texto ni fotos" } else { "compartido sin texto propio" });
            }
            publicaciones.push(p);
        }
        if sin_fecha > 0 {
            avisos.push(format!("{sin_fecha} publicaciones de Shares.csv no tienen una fecha legible y no se pueden importar."));
        }
    }
    let mut sin_fecha = 0;
    for (nombre, loc) in &articulos {
        let datos = leer_datos(zips, *loc)?;
        match articulo(&String::from_utf8_lossy(&datos), nombre) {
            Some(p) if vistas.insert(p.clave.clone()) => publicaciones.push(p),
            Some(_) => {}
            None => sin_fecha += 1,
        }
    }
    if sin_fecha > 0 {
        avisos.push(format!("{sin_fecha} artículos no tienen fecha y no se pueden importar."));
    }
    if ficheros.is_empty() && articulos.is_empty() {
        avisos.push("En este zip no está Shares.csv ni la carpeta Articles. Pide a LinkedIn el archivo completo, o al menos «Publicaciones» y «Artículos».".into());
    }
    publicaciones.sort_by(|a, b| b.fecha.cmp(&a.fecha));
    Ok(Exportacion { publicaciones, avisos })
}

/// Un artículo (HTML de la carpeta Articles). None si no tiene fecha.
fn articulo(h: &str, nombre: &str) -> Option<Publicacion> {
    static TITLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<title[^>]*>(.*?)</title>").unwrap());
    static H1: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<h1\b[^>]*>(.*?)</h1\s*>").unwrap());
    static HREF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?is)<a\b[^>]*?\shref=["']([^"']+)["']"#).unwrap());
    static PUBLICADO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)Published on\s*(\d{4}-\d{2}-\d{2}[ T]\d{2}:\d{2}(?::\d{2})?)").unwrap());
    static CREADO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)Created on\s*(\d{4}-\d{2}-\d{2}[ T]\d{2}:\d{2}(?::\d{2})?)").unwrap());
    static FECHAS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?is)<p\b[^>]*class=["'](?:created|published)["'][^>]*>.*?</p\s*>"#).unwrap());
    static BODY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<body\b[^>]*>(.*)</body\s*>").unwrap());
    static ETIQUETAS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<[^>]*>").unwrap());
    let texto = |s: &str| entidades(&ETIQUETAS.replace_all(s, "")).split_whitespace().collect::<Vec<_>>().join(" ");
    let publicado = PUBLICADO.captures(h).and_then(|c| fecha(&c[1].replace('T', " ")));
    let creado = CREADO.captures(h).and_then(|c| fecha(&c[1].replace('T', " ")));
    let cuando = publicado.or(creado)?;
    let h1 = H1.captures(h);
    let titulo = h1
        .as_ref()
        .map(|c| texto(&c[1]))
        .filter(|t| !t.is_empty())
        .or_else(|| TITLE.captures(h).map(|c| texto(&c[1])))
        .filter(|t| !t.is_empty());
    let url = h1
        .as_ref()
        .and_then(|c| HREF.captures(&c[1]).map(|m| entidades(&m[1])))
        .filter(|u| u.starts_with("https://") || u.starts_with("http://"));
    let mut cuerpo = BODY.captures(h).map(|c| c[1].to_string()).unwrap_or_else(|| h.to_string());
    if let Some(c) = H1.find(&cuerpo) {
        cuerpo.replace_range(c.range(), "");
    }
    let cuerpo = FECHAS.replace_all(&cuerpo, "").trim().to_string();
    let mut p = Publicacion::nueva(clave(url.as_deref().unwrap_or(&format!("{nombre}\n{}", titulo.clone().unwrap_or_default()))), cuando);
    p.titulo = titulo;
    p.texto = texto(&cuerpo);
    p.html = Some(cuerpo);
    p.url_antigua = url;
    if publicado.is_none() {
        p.borrador = true;
        p.descartar = Some("borrador sin publicar en LinkedIn");
    } else if p.texto.is_empty() && !p.html.as_deref().unwrap_or("").contains("<img") {
        p.descartar = Some("artículo vacío");
    }
    Some(p)
}

#[cfg(test)]
mod tests {
    use super::super::pruebas::zip_de;
    use super::super::{abrir, titulo, Red};
    use super::*;

    const SHARES: &str = "\u{feff}Date,ShareLink,ShareCommentary,SharedUrl,MediaUrl,Visibility\r\n\
2024-03-05 09:15:00,https://www.linkedin.com/feed/update/urn%3Ali%3Ashare%3A111,\"Primera línea con \"\"comillas\"\", coma\r\n\r\nSegundo párrafo con {hashtag|\\#|blogs} y @[Ana Pérez](urn:li:person:abc)\",https://ejemplo.org/articulo,https://media.licdn.com/dms/image/foto1,PUBLIC\r\n\
2024-03-06 10:00:00,https://www.linkedin.com/feed/update/urn%3Ali%3Ashare%3A222,,https://www.linkedin.com/feed/update/urn%3Ali%3Aactivity%3A999,,CONNECTIONS\r\n\
2024-03-07 11:00:00,https://www.linkedin.com/feed/update/urn%3Ali%3Ashare%3A333,Mira este vídeo,https://www.youtube.com/watch?v=dQw4w9WgXcQ,,PUBLIC\r\n";

    const ARTICULO: &str = r#"<html><head><title>Mi artículo</title></head><body><h1><a href="https://www.linkedin.com/pulse/mi-articulo-roge">Mi artículo</a></h1><p class="created">Created on 2023-01-10 08:00</p><p class="published">Published on 2023-01-11 09:30</p><div><p>Cuerpo con <b>negrita</b>.</p><img src="https://media.licdn.com/dms/image/x"></div><script>alert(1)</script></body></html>"#;
    const BORRADOR: &str = r#"<html><body><h1>Sin acabar</h1><p class="created">Created on 2023-02-01 10:00</p><p>Hola</p></body></html>"#;

    #[test]
    fn csv_con_comillas_y_saltos() {
        let f = csv("a,b\r\n\"x \"\"y\"\"\nz\",2\r\n");
        assert_eq!(f, vec![vec!["a".to_string(), "b".into()], vec!["x \"y\"\nz".into(), "2".into()]]);
    }

    #[test]
    fn lee_publicaciones_y_articulos() {
        let (_d, z) = zip_de(&[
            ("Shares.csv", SHARES.as_bytes()),
            ("Articles/Articles/mi-articulo.html", ARTICULO.as_bytes()),
            ("Articles/Articles/sin-acabar.html", BORRADOR.as_bytes()),
            ("Comments.csv", b"Date,Link,Message\n2024-01-01,x,de otra persona\n"),
            ("messages.csv", b"FROM,TO,CONTENT\nAna,Roge,privado\n"),
            ("../fuera.csv", b"x"),
        ]);
        let mut f = abrir(&[z]).unwrap();
        let e = Red::LinkedIn.leer(&mut f).unwrap();
        assert_eq!(e.publicaciones.len(), 5, "{:?}", e.publicaciones.iter().map(|p| &p.texto).collect::<Vec<_>>());
        let p1 = e.publicaciones.iter().find(|p| p.texto.starts_with("Primera")).unwrap();
        assert!(p1.texto.contains("\"comillas\", coma\n\nSegundo"), "{}", p1.texto);
        assert!(p1.texto.contains("#blogs y Ana Pérez"), "{}", p1.texto);
        assert_eq!(p1.fotos, vec!["https://media.licdn.com/dms/image/foto1".to_string()]);
        assert_eq!(p1.enlaces[0].url, "https://ejemplo.org/articulo");
        assert!(p1.descartar.is_none());
        assert!(p1.clave.starts_with("li-"));
        let reshare = e.publicaciones.iter().find(|p| p.fecha.to_string().starts_with("2024-03-06")).unwrap();
        assert_eq!(reshare.descartar, Some("compartido sin texto propio"));
        let art = e.publicaciones.iter().find(|p| p.titulo.as_deref() == Some("Mi artículo")).unwrap();
        assert_eq!(art.fecha.to_string(), "2023-01-11 09:30:00");
        assert_eq!(titulo(art), "Mi artículo");
        let h = art.html.as_deref().unwrap();
        assert!(h.contains("<b>negrita</b>") && !h.contains("<h1") && !h.contains("Created on"), "{h}");
        assert_eq!(art.url_antigua.as_deref(), Some("https://www.linkedin.com/pulse/mi-articulo-roge"));
        let b = e.publicaciones.iter().find(|p| p.titulo.as_deref() == Some("Sin acabar")).unwrap();
        assert!(b.borrador && b.descartar.is_some());
        // nada de otras personas
        assert!(!e.publicaciones.iter().any(|p| p.texto.contains("otra persona") || p.texto.contains("privado")));
    }

    #[test]
    fn fechas() {
        assert!(fecha("2024-03-05 09:15:00").is_some());
        assert!(fecha("2024-03-05 09:15:00 UTC").is_some());
        assert!(fecha("3/5/24, 9:15 AM").is_some());
        assert!(fecha("ayer").is_none());
    }
}
