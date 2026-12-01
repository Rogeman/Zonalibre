//! Twitter / X: zip de «Descargar un archivo de tus datos».
//!
//! - Los tuits están en data/tweets.js (antes data/tweet.js), como `window.YTD.tweets.part0 = [...]`,
//!   a veces partidos en tweets-part1.js, tweets-part2.js…; las fotos y vídeos en
//!   data/tweets_media/<id del tuit>-<nombre>.
//! - Los enlaces t.co se cambian por su dirección real; los que apuntan a las fotos del propio tuit
//!   se quitan. Las entidades HTML (&amp;…) se deshacen.
//! - Los hilos (respuestas a uno mismo encadenadas) se juntan en una sola entrada.
//! - Sin marcar: retuits, respuestas a otras personas y tuits que solo mencionan a alguien.
//! - Nada de otras personas: las @menciones quedan como texto plano y no se leen mensajes
//!   directos, «me gusta», seguidores ni nada más del archivo.

use super::{base, entidades, leer_datos, Exportacion, Indice, Medio, Publicacion, Tipo, Zips};
use anyhow::Result;
use chrono::NaiveDateTime;
use regex::Regex;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

/// ¿Fichero con tuits? (tweets.js, tweet.js, tweets-part1.js…; nunca deleted-tweets.js ni otros)
fn es_fichero_de_tuits(nombre: &str) -> bool {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^tweets?(-part\d+)?\.js$").unwrap());
    RE.is_match(&base(nombre).to_ascii_lowercase())
}

/// `window.YTD.tweets.part0 = [...]` -> el JSON de después del igual
fn js_a_json(b: &[u8]) -> Option<Value> {
    let s = String::from_utf8_lossy(b);
    let i = s.find('=')?;
    serde_json::from_str(s[i + 1..].trim().trim_end_matches(';')).ok()
}

fn texto_de<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("")
}

/// "Wed Oct 10 20:19:24 +0000 2018"
fn fecha(s: &str) -> Option<NaiveDateTime> {
    chrono::DateTime::parse_from_str(s.trim(), "%a %b %d %H:%M:%S %z %Y").ok().map(|d| d.naive_utc())
}

static MENCIONES_AL_PRINCIPIO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:\.?@\w+[\s,]*)+").unwrap());
static MENCION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"@\w+").unwrap());

struct Tuit {
    id: String,
    fecha: NaiveDateTime,
    texto: String,
    medios: Vec<Medio>,
    padre: Option<String>,
    responde_a: Option<String>,
    retuit: bool,
}

pub fn leer(zips: &mut Zips, indice: &Indice) -> Result<Exportacion> {
    let mut cuenta: Option<String> = None;
    let mut ficheros: Vec<(String, (usize, usize))> = Vec::new();
    let mut cuenta_js = None;
    // fotos y vídeos: id del tuit -> ficheros de tweets_media
    let mut por_tuit: HashMap<String, Vec<(String, (usize, usize))>> = HashMap::new();
    for (n, loc) in indice.nombres() {
        let b = base(n);
        if es_fichero_de_tuits(n) {
            ficheros.push((n.clone(), *loc));
        } else if b == "account.js" {
            cuenta_js = Some(*loc);
        } else if n.contains("tweets_media/") || n.contains("tweet_media/") {
            if let Some((id, _)) = b.split_once('-') {
                if id.chars().all(|c| c.is_ascii_digit()) && (super::es_foto(b) || super::es_video(b)) {
                    por_tuit.entry(id.to_string()).or_default().push((n.clone(), *loc));
                }
            }
        }
    }
    if let Some(loc) = cuenta_js {
        if let Some(v) = js_a_json(&leer_datos(zips, loc)?) {
            cuenta = v.get(0).and_then(|a| a.get("account")).map(|a| texto_de(a, "accountId").to_string()).filter(|s| !s.is_empty());
        }
    }
    ficheros.sort();
    let mut tuits: Vec<Tuit> = Vec::new();
    let mut vistos = HashSet::new();
    for (_, loc) in ficheros {
        let Some(v) = js_a_json(&leer_datos(zips, loc)?) else { continue };
        for item in v.as_array().into_iter().flatten() {
            let t = item.get("tweet").unwrap_or(item);
            if let Some(t) = tuit(t, &mut por_tuit) {
                if vistos.insert(t.id.clone()) {
                    tuits.push(t);
                }
            }
        }
    }
    let ids: HashSet<String> = tuits.iter().map(|t| t.id.clone()).collect();
    // ¿responde a otra persona? (si no sabemos la cuenta: responde a un tuit que no es nuestro)
    let a_otro = |t: &Tuit| match (&t.responde_a, &cuenta) {
        (None, _) => false,
        (Some(u), Some(c)) => u != c,
        (Some(_), None) => !t.padre.as_ref().is_some_and(|p| ids.contains(p)),
    };
    // hilos: cada tuit que responde a otro suyo cuelga de él
    let padre_en_hilo: HashMap<String, String> = tuits
        .iter()
        .filter(|t| !a_otro(t) && !t.retuit)
        .filter_map(|t| t.padre.clone().filter(|p| ids.contains(p)).map(|p| (t.id.clone(), p)))
        .collect();
    let raiz = |id: &str| {
        let mut r = id.to_string();
        let mut pasos = 0;
        while let Some(p) = padre_en_hilo.get(&r) {
            r = p.clone();
            pasos += 1;
            if pasos > 10_000 {
                break;
            }
        }
        r
    };
    let mut grupos: HashMap<String, Vec<&Tuit>> = HashMap::new();
    for t in &tuits {
        grupos.entry(raiz(&t.id)).or_default().push(t);
    }
    let por_id: HashMap<&str, &Tuit> = tuits.iter().map(|t| (t.id.as_str(), t)).collect();
    let mut publicaciones = Vec::new();
    for (r, mut partes) in grupos {
        let Some(primero) = por_id.get(r.as_str()) else { continue };
        partes.sort_by(|a, b| a.fecha.cmp(&b.fecha).then(a.id.len().cmp(&b.id.len())).then(a.id.cmp(&b.id)));
        let mut textos = Vec::new();
        let mut medios = Vec::new();
        for (i, t) in partes.iter().enumerate() {
            // en las respuestas del hilo sobra el «@yo» del principio
            let tx = if i > 0 { MENCIONES_AL_PRINCIPIO.replace(&t.texto, "").trim().to_string() } else { t.texto.clone() };
            if !tx.is_empty() {
                textos.push(tx);
            }
            medios.extend(t.medios.iter().cloned());
        }
        let mut p = Publicacion::nueva(format!("tw-{}", primero.id), primero.fecha);
        p.texto = textos.join("\n\n");
        p.medios = medios;
        let solo_menciones = {
            let sin = super::URL.replace_all(&MENCION.replace_all(&p.texto, ""), "").to_string();
            !sin.chars().any(|c| c.is_alphanumeric()) && p.medios.is_empty()
        };
        p.descartar = if primero.retuit {
            Some("retuit de otra persona")
        } else if a_otro(primero) {
            Some("respuesta a otra persona")
        } else if solo_menciones && p.texto.contains('@') {
            Some("solo menciona a alguien")
        } else if solo_menciones && !super::URL.is_match(&p.texto) {
            Some("sin texto ni fotos")
        } else {
            None
        };
        publicaciones.push(p);
    }
    publicaciones.sort_by(|a, b| b.fecha.cmp(&a.fecha));
    let mut avisos = Vec::new();
    if publicaciones.is_empty() {
        avisos.push("No encuentro tuits en este zip (data/tweets.js). ¿Es el archivo de tus datos de X sin descomprimir?".to_string());
    }
    Ok(Exportacion { publicaciones, avisos })
}

fn tuit(t: &Value, por_tuit: &mut HashMap<String, Vec<(String, (usize, usize))>>) -> Option<Tuit> {
    let id = texto_de(t, "id_str").trim();
    let id = if id.is_empty() { texto_de(t, "id").trim() } else { id };
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let fecha = fecha(texto_de(t, "created_at"))?;
    let original = if t.get("full_text").is_some() { texto_de(t, "full_text") } else { texto_de(t, "text") };
    let mut texto = original.to_string();
    // t.co de las fotos y vídeos del propio tuit: fuera
    for clave in ["extended_entities", "entities"] {
        for m in t.get(clave).and_then(|e| e.get("media")).and_then(|m| m.as_array()).into_iter().flatten() {
            let u = texto_de(m, "url");
            if !u.is_empty() {
                texto = texto.replace(u, "");
            }
        }
    }
    // t.co -> la dirección real
    for u in t.get("entities").and_then(|e| e.get("urls")).and_then(|m| m.as_array()).into_iter().flatten() {
        let corto = texto_de(u, "url");
        let largo = texto_de(u, "expanded_url");
        if !corto.is_empty() && (largo.starts_with("http://") || largo.starts_with("https://")) {
            texto = texto.replace(corto, largo);
        }
    }
    let texto = entidades(&texto).trim().to_string();
    let mut ficheros = por_tuit.remove(id).unwrap_or_default();
    ficheros.sort();
    let medios = ficheros
        .into_iter()
        .map(|(n, loc)| Medio { tipo: if super::es_video(&n) { Tipo::Video } else { Tipo::Foto }, uri: n, descripcion: String::new(), ubicacion: Some(loc) })
        .collect();
    let no_vacio = |k: &str| Some(texto_de(t, k).to_string()).filter(|s| !s.is_empty());
    Some(Tuit {
        id: id.to_string(),
        fecha,
        retuit: original.starts_with("RT @"),
        texto,
        medios,
        padre: no_vacio("in_reply_to_status_id_str").or_else(|| no_vacio("in_reply_to_status_id")),
        responde_a: no_vacio("in_reply_to_user_id_str").or_else(|| no_vacio("in_reply_to_user_id")),
    })
}

#[cfg(test)]
mod tests {
    use super::super::pruebas::zip_de;
    use super::super::{abrir, titulo, Red};
    use super::*;

    #[test]
    fn lee_un_archivo() {
        let tweets = r#"window.YTD.tweets.part0 = [
 {"tweet": {"id_str": "1001", "created_at": "Wed Oct 10 20:19:24 +0000 2018",
   "full_text": "Llanes &amp; Poo con @amiga https://t.co/abc https://t.co/med",
   "entities": {"urls": [{"url": "https://t.co/abc", "expanded_url": "https://ejemplo.org/llanes"}], "user_mentions": [{"screen_name": "amiga", "id_str": "5"}]},
   "extended_entities": {"media": [{"url": "https://t.co/med", "media_url_https": "https://pbs.twimg.com/media/f.jpg", "type": "photo"}]}}},
 {"tweet": {"id_str": "1002", "created_at": "Wed Oct 10 20:25:00 +0000 2018", "full_text": "@yo Segunda parte",
   "in_reply_to_status_id_str": "1001", "in_reply_to_user_id_str": "111"}},
 {"tweet": {"id_str": "1003", "created_at": "Thu Oct 11 10:00:00 +0000 2018", "full_text": "RT @otra: algo"}},
 {"tweet": {"id_str": "1004", "created_at": "Thu Oct 11 11:00:00 +0000 2018", "full_text": "@otra De acuerdo",
   "in_reply_to_status_id_str": "5555", "in_reply_to_user_id_str": "999"}},
 {"tweet": {"id_str": "1005", "created_at": "Thu Oct 11 12:00:00 +0000 2018", "full_text": "@amiga"}}
]"#;
        let (_d, p) = zip_de(&[
            ("data/account.js", br#"window.YTD.account.part0 = [{"account": {"accountId": "111", "username": "yo"}}]"#),
            ("data/tweets.js", tweets.as_bytes()),
            ("data/tweets-part1.js", br#"window.YTD.tweets.part1 = [{"tweet": {"id_str": "1006", "created_at": "Fri Nov 02 09:00:00 +0000 2018", "full_text": "Otra parte"}}]"#),
            ("data/tweets_media/1001-f.jpg", b"jpg"),
            ("data/deleted-tweets.js", br#"window.YTD.deleted_tweets.part0 = [{"tweet": {"id_str": "9", "created_at": "Fri Nov 02 09:00:00 +0000 2018", "full_text": "borrado"}}]"#),
            ("data/direct-messages.js", br#"window.YTD.direct_messages.part0 = [{"dmConversation": {"messages": [{"messageCreate": {"text": "privado"}}]}}]"#),
        ]);
        let mut f = abrir(&[p]).unwrap();
        let e = Red::Twitter.leer(&mut f).unwrap();
        assert_eq!(e.publicaciones.len(), 5, "el hilo cuenta como una; ni borrados ni mensajes");
        let hilo = e.publicaciones.iter().find(|p| p.clave == "tw-1001").unwrap();
        assert_eq!(hilo.texto, "Llanes & Poo con @amiga https://ejemplo.org/llanes\n\nSegunda parte");
        assert_eq!(hilo.medios.len(), 1);
        assert_eq!(hilo.descartar, None);
        assert_eq!(titulo(hilo), "Llanes & Poo con @amiga");
        let motivo = |c: &str| e.publicaciones.iter().find(|p| p.clave == c).unwrap().descartar;
        assert_eq!(motivo("tw-1003"), Some("retuit de otra persona"));
        assert_eq!(motivo("tw-1004"), Some("respuesta a otra persona"));
        assert_eq!(motivo("tw-1005"), Some("solo menciona a alguien"));
        assert_eq!(motivo("tw-1006"), None);
        assert!(!e.publicaciones.iter().any(|p| p.texto.contains("t.co") || p.texto.contains("privado") || p.texto.contains("borrado")));
    }
}
