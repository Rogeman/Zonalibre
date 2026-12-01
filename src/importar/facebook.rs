//! Facebook: zip de «Descargar tu información» en formato JSON.
//!
//! - Solo se leen los ficheros de *tus* publicaciones (your_posts…, posts_N.json…). Los comentarios,
//!   «me gusta» y publicaciones de otras personas en tu biografía no se leen aunque vengan en el zip.
//! - Facebook escribe el texto como UTF-8 metido en latin-1 («Ã¡» por «á»): se deshace aquí.
//! - Las menciones («@[123:Nombre]») quedan como texto plano y las personas etiquetadas
//!   («X está con Y») no se guardan.

use super::{base, leer_datos, limpiar_url, nombre_seguro, es_foto, es_video, Enlace, Exportacion, Indice, Medio, Publicacion, Tipo, Zips};
use anyhow::Result;
use regex::Regex;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::sync::LazyLock;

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

static PERFIL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)foto del perfil|foto de perfil|imagen del perfil|profile picture|profile photo|foto de portada|imagen de portada|cover photo").unwrap());
static CON: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\best(á|aba|uvo) con\b|\bis with\b|\bwas with\b").unwrap());

/// ¿Es un fichero con *tus* publicaciones? (los nombres cambian según la versión de la exportación)
fn es_fichero_de_publicaciones(nombre: &str) -> bool {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(your_posts[a-z_]*(_\d+)?|posts(_\d+)?|status_updates(_v2)?(_\d+)?)\.json$").unwrap());
    RE.is_match(&base(nombre).to_ascii_lowercase())
}

fn es_html_de_publicaciones(nombre: &str) -> bool {
    let b = base(nombre).to_ascii_lowercase();
    b.ends_with(".html") && (b.starts_with("your_posts") || b.starts_with("posts"))
}

/// Lee las publicaciones de los zips.
pub fn leer(zips: &mut Zips, indice: &Indice) -> Result<Exportacion> {
    let mut publicaciones = Vec::new();
    let mut vistas = HashSet::new();
    let mut es_html = false;
    let mut ficheros: Vec<(String, (usize, usize))> = Vec::new();
    for (n, loc) in indice.nombres() {
        if es_html_de_publicaciones(n) {
            es_html = true;
        }
        if es_fichero_de_publicaciones(n) && nombre_seguro(n) {
            ficheros.push((n.clone(), *loc));
        }
    }
    ficheros.sort();
    for (_, loc) in ficheros {
        let buf = leer_datos(zips, loc)?;
        let Ok(mut v) = serde_json::from_slice::<Value>(&buf) else { continue };
        arreglar(&mut v);
        for item in elementos(&v) {
            if let Some(p) = publicacion(item, indice) {
                if vistas.insert(p.clave.clone()) {
                    publicaciones.push(p);
                }
            }
        }
    }
    publicaciones.sort_by(|a, b| b.fecha.cmp(&a.fecha));
    let mut avisos = Vec::new();
    if publicaciones.is_empty() {
        avisos.push(if es_html {
            "Este zip está en formato HTML. Pide otra vez la descarga a Facebook eligiendo el formato JSON.".to_string()
        } else {
            "No encuentro publicaciones en este zip. ¿Elegiste «Publicaciones» al pedir la descarga? Si Facebook la partió en varios zips, sube también los demás.".to_string()
        });
    }
    Ok(Exportacion { publicaciones, avisos })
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
    let mut medios: Vec<Medio> = Vec::new();
    let mut enlaces: Vec<Enlace> = Vec::new();
    let mut lugar = String::new();
    for a in v.get("attachments").and_then(|a| a.as_array()).into_iter().flatten() {
        for d in a.get("data").and_then(|d| d.as_array()).into_iter().flatten() {
            if let Some(m) = d.get("media") {
                let uri = texto_de(m, "uri").trim();
                let tipo = if es_video(uri) { Some(Tipo::Video) } else if es_foto(uri) { Some(Tipo::Foto) } else { None };
                if let (Some(tipo), false) = (tipo, uri.contains("://")) {
                    if !medios.iter().any(|x| x.uri == uri) {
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
    let mut p = Publicacion::nueva(format!("fb-{}", &hex::encode(h)[..32]), fecha);
    p.texto = texto;
    p.medios = medios;
    p.enlaces = enlaces;
    p.lugar = lugar;
    p.descartar = descartar;
    Some(p)
}

#[cfg(test)]
mod tests {
    use super::super::pruebas::zip_de;
    use super::super::{abrir, cuerpo_html, leer_foto, titulo, MedioGuardado};
    use super::*;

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
    fn ficheros() {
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
        let mut f = abrir(&[p]).unwrap();
        let e = super::super::Red::Facebook.leer(&mut f).unwrap();
        assert!(e.avisos.is_empty());
        assert_eq!(e.publicaciones.len(), 3, "la repetida cuenta una vez y los comentarios no se leen");
        let playa = e.publicaciones.iter().find(|p| p.texto.starts_with("Día")).unwrap();
        assert_eq!(playa.descartar, None);
        assert_eq!(playa.medios[0].descripcion, "¡Qué agua!");
        assert!(playa.medios[0].ubicacion.is_some());
        assert_eq!(playa.enlaces[0].url, "https://ejemplo.org/");
        assert_eq!(titulo(playa), "Día de playa con Ana Pérez");
        let html = cuerpo_html(playa, &[Some(MedioGuardado { url: "https://b.org/imagenes/f.jpg".into(), ancho: 10, alto: 5 })], &[]);
        assert!(html.contains("<img src=\"https://b.org/imagenes/f.jpg\""), "{html}");
        assert!(html.contains("<p>¡Qué agua!</p>") && html.contains("<a href=\"https://ejemplo.org/\">Ejemplo</a>"), "{html}");
        assert!(!html.contains("@[") && !html.contains("facebook.com"), "{html}");
        assert!(e.publicaciones.iter().any(|p| p.descartar == Some("cambio de foto del perfil o de portada")));
        assert!(e.publicaciones.iter().any(|p| p.descartar == Some("solo dice con quién estabas")));
        assert_eq!(leer_foto(&mut f.zips, playa.medios[0].ubicacion.unwrap()).unwrap(), b"jpg");
    }
}
