//! Twitter / X: zip de «Descargar un archivo de tus datos».
//!
//! - Los tuits están en data/tweets.js (antes data/tweet.js), como `window.YTD.tweets.part0 = [...]`,
//!   a veces partidos en tweets-part1.js, tweets-part2.js…; las fotos y vídeos en
//!   data/tweets_media/<id del tuit>-<nombre>.
//! - Los enlaces t.co se cambian por su dirección real; los que apuntan a las fotos del propio tuit
//!   se quitan. Las entidades HTML (&amp;…) se deshacen.
//! - Los hilos (respuestas a uno mismo encadenadas) se juntan en una sola entrada.
//! - Los tuits largos (note-tweet.js) llevan su texto completo; de los editados, solo la última
//!   versión; los de comunidades (community-tweet.js) como los demás; los artículos de X
//!   (article.js + article-metadata.js) como entradas con su título.
//! - Fotos y vídeos que el tuit dice tener pero no vienen en tweets_media cuentan como «faltan».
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
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(tweets?|community-tweets?)(-part\d+)?\.js$").unwrap());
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
    let (mut notas_js, mut articulos_js, mut metadatos_js) = (Vec::new(), Vec::new(), Vec::new());
    // fotos y vídeos: id del tuit -> ficheros de tweets_media
    let mut por_tuit: HashMap<String, Vec<(String, (usize, usize))>> = HashMap::new();
    for (n, loc) in indice.nombres() {
        let b = base(n);
        if es_fichero_de_tuits(n) {
            ficheros.push((n.clone(), *loc));
        } else if b == "account.js" {
            cuenta_js = Some(*loc);
        } else if b == "note-tweet.js" || b == "note-tweets.js" {
            notas_js.push(*loc);
        } else if b == "article.js" || b == "articles.js" {
            articulos_js.push(*loc);
        } else if b == "article-metadata.js" {
            metadatos_js.push(*loc);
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
    // de un tuit editado vienen todas sus versiones: solo vale la última
    let mut anteriores: HashSet<String> = HashSet::new();
    for (_, loc) in ficheros {
        let Some(v) = js_a_json(&leer_datos(zips, loc)?) else { continue };
        for item in v.as_array().into_iter().flatten() {
            let t = item.get("tweet").unwrap_or(item);
            if let Some(ids) = t.pointer("/edit_info/initial/editTweetIds").and_then(|x| x.as_array()) {
                let mut ids: Vec<&str> = ids.iter().filter_map(|x| x.as_str()).collect();
                ids.sort_by(|a, b| a.len().cmp(&b.len()).then(a.cmp(b)));
                ids.pop();
                anteriores.extend(ids.into_iter().map(String::from));
            }
            if let Some(t) = tuit(t, &mut por_tuit) {
                if vistos.insert(t.id.clone()) {
                    tuits.push(t);
                }
            }
        }
    }
    tuits.retain(|t| !anteriores.contains(&t.id));
    // tuits largos: el texto entero está en note-tweet.js

    for loc in notas_js {
        let Some(v) = js_a_json(&leer_datos(zips, loc)?) else { continue };
        for item in v.as_array().into_iter().flatten() {
            let n = item.get("noteTweet").unwrap_or(item);
            if let Some((cuando, texto)) = nota(n) {
                if let Some(t) = tuits.iter_mut().find(|t| (t.fecha - cuando).num_seconds().abs() <= 2 && empieza_igual(&texto, &t.texto)) {
                    t.texto = texto;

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
    // artículos de X
    let mut metadatos = Vec::new();
    for loc in metadatos_js {
        if let Some(v) = js_a_json(&leer_datos(zips, loc)?) {
            metadatos.extend(v.as_array().cloned().unwrap_or_default());
        }
    }
    let mut n_articulo = 0;
    for loc in articulos_js {
        let Some(v) = js_a_json(&leer_datos(zips, loc)?) else { continue };
        for item in v.as_array().into_iter().flatten() {
            let m = metadatos.get(n_articulo).cloned();
            n_articulo += 1;
            if let Some((p, tuit_del_articulo)) = articulo(item, m.as_ref(), &metadatos) {
                // el tuit que solo anunciaba el artículo sobra
                if let Some(tid) = tuit_del_articulo {
                    if let Some(q) = publicaciones.iter_mut().find(|q| q.clave == format!("tw-{tid}")) {
                        q.descartar.get_or_insert("anuncia un artículo (se importa el artículo)");
                    }
                }
                publicaciones.push(p);
            }
        }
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
    let n_ficheros = ficheros.len();
    let mut medios: Vec<Medio> = ficheros
        .into_iter()
        .map(|(n, loc)| Medio { tipo: if super::es_video(&n) { Tipo::Video } else { Tipo::Foto }, uri: n, descripcion: String::new(), ubicacion: Some(loc) })
        .collect();
    // las que el tuit dice tener y no vienen en tweets_media: «faltan»
    let declarados: Vec<&Value> = ["extended_entities", "entities"]
        .iter()
        .filter_map(|k| t.get(*k).and_then(|e| e.get("media")).and_then(|m| m.as_array()))
        .find(|m| !m.is_empty())
        .map(|m| m.iter().collect())
        .unwrap_or_default();
    for m in declarados.iter().skip(n_ficheros) {
        let tipo = if texto_de(m, "type") == "photo" || texto_de(m, "type").is_empty() { Tipo::Foto } else { Tipo::Video };
        medios.push(Medio { tipo, uri: base(texto_de(m, "media_url_https")).to_string(), descripcion: String::new(), ubicacion: None });
    }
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

/// Un tuit largo de note-tweet.js: (fecha, texto completo con sus enlaces de verdad)
fn nota(n: &Value) -> Option<(NaiveDateTime, String)> {
    let cuando = chrono::DateTime::parse_from_rfc3339(texto_de(n, "createdAt")).ok()?.naive_utc();
    let core = n.get("core")?;
    let mut texto = texto_de(core, "text").to_string();
    for u in core.get("urls").and_then(|x| x.as_array()).into_iter().flatten() {
        let corto = texto_de(u, "shortUrl");
        let largo = texto_de(u, "expandedUrl");
        if !corto.is_empty() && (largo.starts_with("http://") || largo.starts_with("https://")) {
            texto = texto.replace(corto, largo);
        }
    }
    let texto = entidades(&texto).trim().to_string();
    (!texto.is_empty()).then_some((cuando, texto))
}

/// ¿El texto completo empieza como el cortado del tuit? (sin el «…» ni el enlace del final)
fn empieza_igual(completo: &str, cortado: &str) -> bool {
    let norm = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let c = norm(cortado);
    let c = c.split("https://").next().unwrap_or("").trim_end_matches(['…', '.', ' ']);
    let pre: String = c.chars().take(60).collect();
    norm(completo).starts_with(&pre)
}

/// Milisegundos (número o texto) -> fecha
fn de_ms(v: Option<&Value>) -> Option<NaiveDateTime> {
    let ms = v.and_then(|x| x.as_i64().or_else(|| x.as_str().and_then(|s| s.parse().ok())))?;
    chrono::DateTime::from_timestamp_millis(ms).map(|d| d.naive_utc())
}

/// Texto de los bloques de un artículo (con su tipo, para los títulos y las listas)
fn bloques(v: &Value, out: &mut Vec<(String, String)>) {
    match v {
        Value::Object(o) => {
            if let Some(Value::String(t)) = o.get("text") {
                let tipo = o.get("type").and_then(|x| x.as_str()).unwrap_or("").to_string();
                out.push((tipo, t.clone()));
                return;
            }
            for (k, x) in o {
                if k != "entityMap" && k != "mentions" && k != "hashtags" && k != "styles" && k != "inlineStyleRanges" {
                    bloques(x, out);
                }
            }
        }
        Value::Array(a) => a.iter().for_each(|x| bloques(x, out)),
        _ => {}
    }
}

/// Un artículo de X: la entrada y el tuit que lo anunciaba
fn articulo(item: &Value, meta_por_orden: Option<&Value>, metadatos: &[Value]) -> Option<(Publicacion, Option<String>)> {
    let a = item.get("article").unwrap_or(item);
    let id = a.get("id").and_then(|x| x.as_str().map(String::from).or_else(|| x.as_i64().map(|n| n.to_string())))?;
    // sus datos: por el id del artículo si lo traen; si no, en el mismo orden
    let meta = metadatos
        .iter()
        .map(|m| m.get("articleMetadata").or(m.get("article_metadata")).unwrap_or(m))
        .find(|m| ["articleId", "article_id", "id"].iter().any(|k| m.get(*k).and_then(|x| x.as_str()) == Some(id.as_str())))
        .or_else(|| meta_por_orden.map(|m| m.get("articleMetadata").or(m.get("article_metadata")).unwrap_or(m)));
    let campo = |k: &[&str]| k.iter().find_map(|k| a.get(*k).or_else(|| meta.and_then(|m| m.get(*k))));
    let fecha = de_ms(campo(&["firstPublishedAtMs", "publishedAtMs"])).or_else(|| de_ms(campo(&["createdAtMs", "createdatMs", "updatedAtMs"])))?;
    let mut partes = Vec::new();
    if let Some(c) = a.get("content") {
        bloques(c, &mut partes);
    }
    let mut html = String::new();
    let mut lista = false;
    for (tipo, t) in &partes {
        let t = entidades(t);
        let t = t.trim();
        if t.is_empty() {
            continue;
        }
        let es_lista = tipo.contains("list-item") || tipo.contains("ListItem");
        if es_lista != lista {
            html.push_str(if es_lista { "<ul>\n" } else { "</ul>\n" });
            lista = es_lista;
        }
        let e = crate::render::escape(t);
        if es_lista {
            html.push_str(&format!("<li>{e}</li>\n"));
        } else if tipo.contains("header-one") || tipo.contains("header-two") || tipo.contains("Header") {
            html.push_str(&format!("<h2>{e}</h2>\n"));
        } else if tipo.contains("header") {
            html.push_str(&format!("<h3>{e}</h3>\n"));
        } else if tipo.contains("blockquote") {
            html.push_str(&format!("<blockquote><p>{e}</p></blockquote>\n"));
        } else {
            html.push_str(&super::parrafos(t));
        }
    }
    if lista {
        html.push_str("</ul>\n");
    }
    let mut p = Publicacion::nueva(format!("tw-art-{id}"), fecha);
    p.titulo = Some(entidades(texto_de(a, "title")).trim().to_string()).filter(|t| !t.is_empty());
    p.texto = partes.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>().join("\n");
    p.html = Some(html);
    let estado = campo(&["lifecycleState", "lifecycle_state"]).and_then(|x| x.as_str()).unwrap_or("").to_ascii_lowercase();
    if estado.contains("draft") {
        p.borrador = true;
        p.descartar = Some("artículo sin publicar (borrador)");
    }
    let tuit = campo(&["tweetId", "tweet_id"]).and_then(|x| x.as_str().map(String::from)).filter(|s| !s.is_empty());
    Some((p, tuit))
}

#[cfg(test)]
mod tests {
    use super::super::pruebas::zip_de;
    use super::super::{abrir, titulo, Red};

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

    #[test]
    fn largos_editados_comunidades_y_articulos() {
        let tweets = r#"window.YTD.tweets.part0 = [
 {"tweet": {"id_str": "2001", "created_at": "Mon Jun 05 10:00:00 +0000 2023", "edit_info": {"initial": {"editTweetIds": ["2001"]}},
   "full_text": "Un tuit muy largo que empieza así y sigue… https://t.co/nota", "entities": {"urls": [{"url": "https://t.co/nota", "expanded_url": "https://twitter.com/i/web/status/2001"}]}}},
 {"tweet": {"id_str": "2002", "created_at": "Tue Jun 06 10:00:00 +0000 2023", "edit_info": {"initial": {"editTweetIds": ["2002", "2003"]}}, "full_text": "Versión con errata"}},
 {"tweet": {"id_str": "2003", "created_at": "Tue Jun 06 10:05:00 +0000 2023", "edit_info": {"edit": {"initialTweetId": "2002"}}, "full_text": "Versión corregida"}},
 {"tweet": {"id_str": "2004", "created_at": "Wed Jun 07 10:00:00 +0000 2023", "full_text": "Dos fotos y solo llega una https://t.co/m",
   "extended_entities": {"media": [{"url": "https://t.co/m", "media_url_https": "https://pbs.twimg.com/media/a.jpg", "type": "photo"}, {"url": "https://t.co/m", "media_url_https": "https://pbs.twimg.com/media/b.jpg", "type": "photo"}]}}},
 {"tweet": {"id_str": "2005", "created_at": "Thu Jun 08 10:00:00 +0000 2023", "full_text": "Mi artículo https://t.co/art"}}
]"#;
        let nota = r#"window.YTD.note_tweet.part0 = [{"noteTweet": {"noteTweetId": "77", "createdAt": "2023-06-05T10:00:01.000Z",
  "core": {"text": "Un tuit muy largo que empieza así y sigue hasta el final con https://t.co/x de enlace", "urls": [{"shortUrl": "https://t.co/x", "expandedUrl": "https://ejemplo.org/largo"}]}}}]"#;
        let articulo = r#"window.YTD.article.part0 = [{"article": {"id": "555", "title": "Mi artículo en X",
  "content": {"blocks": [{"type": "header-two", "text": "Primera sección"}, {"type": "unstyled", "text": "Texto del artículo"}, {"type": "unordered-list-item", "text": "uno"}, {"type": "unordered-list-item", "text": "dos"}]}}}]"#;
        let meta = r#"window.YTD.article_metadata.part0 = [{"articleMetadata": {"tweetId": "2005", "firstPublishedAtMs": "1686218400000", "lifecycleState": "Published"}}]"#;
        let (_d, p) = zip_de(&[
            ("data/tweets.js", tweets.as_bytes()),
            ("data/note-tweet.js", nota.as_bytes()),
            ("data/article.js", articulo.as_bytes()),
            ("data/article-metadata.js", meta.as_bytes()),
            ("data/community-tweet.js", br#"window.YTD.community_tweet.part0 = [{"tweet": {"id_str": "2006", "created_at": "Fri Jun 09 10:00:00 +0000 2023", "full_text": "En una comunidad"}}]"#),
            ("data/tweets_media/2004-a.jpg", b"jpg"),
        ]);
        let mut f = abrir(&[p]).unwrap();
        let e = Red::Twitter.leer(&mut f).unwrap();
        let por = |c: &str| e.publicaciones.iter().find(|p| p.clave == c);
        assert_eq!(por("tw-2001").unwrap().texto, "Un tuit muy largo que empieza así y sigue hasta el final con https://ejemplo.org/largo de enlace");
        assert!(por("tw-2002").is_none());
        assert_eq!(por("tw-2003").unwrap().texto, "Versión corregida");
        let fotos = &por("tw-2004").unwrap().medios;
        assert_eq!((fotos.len(), fotos.iter().filter(|m| m.ubicacion.is_none()).count()), (2, 1));
        assert_eq!(por("tw-2006").unwrap().texto, "En una comunidad");
        let a = por("tw-art-555").unwrap();
        assert_eq!(a.titulo.as_deref(), Some("Mi artículo en X"));
        assert_eq!(a.fecha.to_string(), "2023-06-08 10:00:00");
        let h = a.html.as_deref().unwrap();
        assert!(h.contains("<h2>Primera sección</h2>") && h.contains("<li>uno</li>\n<li>dos</li>") && h.contains("<p>Texto del artículo</p>"), "{h}");
        assert!(por("tw-2005").unwrap().descartar.is_some());
    }

    /// Con el archivo de verdad (solo en local): ZL_X_REAL=ruta/al/zip cargo test -- --ignored archivo_real --nocapture
    #[test]
    #[ignore]
    fn archivo_real() {
        let Ok(ruta) = std::env::var("ZL_X_REAL") else { return };
        let mut f = abrir(&[std::path::PathBuf::from(ruta)]).unwrap();
        let e = Red::Twitter.leer(&mut f).unwrap();
        let ps = &e.publicaciones;
        let cuenta = |m: &str| ps.iter().filter(|p| p.descartar == Some(m)).count();
        let hilos = ps.iter().filter(|p| p.texto.contains("\n\n") && p.descartar.is_none()).count();
        let medios: usize = ps.iter().map(|p| p.medios.len()).sum();
        let faltan: usize = ps.iter().map(|p| p.medios.iter().filter(|m| m.ubicacion.is_none()).count()).sum();
        println!("publicaciones {} | propias marcadas {} | retuits {} | respuestas a otros {} | solo menciones {} | vacías {} | artículos {}",
            ps.len(), ps.iter().filter(|p| p.descartar.is_none()).count(), cuenta("retuit de otra persona"), cuenta("respuesta a otra persona"),
            cuenta("solo menciona a alguien"), cuenta("sin texto ni fotos"), ps.iter().filter(|p| p.clave.starts_with("tw-art-")).count());
        if let Ok(ver) = std::env::var("ZL_X_VER") {
            for q in ps.iter().filter(|p| ver.split('|').any(|v| p.texto.contains(v))) {
                println!("--- {} {:?} {:?}\n{}", q.fecha, q.descartar, q.medios.iter().map(|m| super::super::base(&m.uri)).collect::<Vec<_>>(), q.texto);
            }
        }
        println!("con varios párrafos (hilos o saltos) {hilos} | fotos y vídeos {medios}, faltan {faltan} | avisos {:?}", e.avisos);
    }
}
