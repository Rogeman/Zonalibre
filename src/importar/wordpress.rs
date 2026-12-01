//! WordPress: el fichero WXR (.xml) de Herramientas → Exportar → Todo el contenido, suelto o en
//! un zip (WordPress.com lo da en zip, a veces partido en varios .xml).
//!
//! - Entradas (`post`) -> entradas, con su fecha, dirección (slug), estado, categorías y etiquetas.
//!   Las páginas no se importan (zonalibre no tiene páginas sueltas): se avisa. Revisiones,
//!   adjuntos, menús y tipos propios se saltan.
//! - Comentarios: solo los aprobados, con el nombre, la web y el texto que se publicaron.
//!   El email y la IP de quien comentó ni se leen.
//! - Gutenberg: fuera los comentarios `<!-- wp:… -->`; shortcodes habituales (caption, gallery,
//!   embed, youtube…) convertidos y el resto quitados; wpautop en el contenido clásico.
//! - Las imágenes se bajan al importar (src/web/importar.rs con descargas.rs) y se cambian sus
//!   direcciones aquí (`imagenes` y `reescribir`).

use super::{base, entidades, leer_datos, porcentaje, texto_de_html, Comentario, Exportacion, Fuente, Publicacion};
use anyhow::Result;
use chrono::NaiveDateTime;
use quick_xml::events::Event;
use quick_xml::Reader;
use regex::{Captures, Regex};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

#[derive(Default, Debug)]
struct Item {
    titulo: String,
    link: String,
    contenido: String,
    id: String,
    fecha: String,
    fecha_gmt: String,
    slug: String,
    estado: String,
    tipo: String,
    padre: String,
    adjunto_url: String,
    categorias: Vec<String>,
    etiquetas: Vec<String>,
    comentarios: Vec<Com>,
}

#[derive(Default, Debug)]
struct Com {
    autor: String,
    url: String,
    fecha_gmt: String,
    fecha: String,
    texto: String,
    aprobado: String,
    tipo: String,
}

/// Lee todos los WXR (sueltos o dentro de los zips).
pub fn leer(f: &mut Fuente) -> Result<Exportacion> {
    let mut xmls: Vec<Vec<u8>> = Vec::new();
    for p in &f.xmls {
        xmls.push(std::fs::read(p)?);
    }
    let indice = super::Indice::nuevo(&f.zips);
    let mut en_zip: Vec<(String, (usize, usize))> = indice.nombres().filter(|(n, _)| n.to_ascii_lowercase().ends_with(".xml")).map(|(n, l)| (n.clone(), *l)).collect();
    en_zip.sort();
    for (_, loc) in en_zip {
        xmls.push(leer_datos(&mut f.zips, loc)?);
    }
    let mut items = Vec::new();
    let mut sitio = String::new();
    for x in &xmls {
        let (link, its) = items_de(x);
        if sitio.is_empty() {
            sitio = link;
        }
        items.extend(its);
    }
    let mut avisos = Vec::new();
    if items.is_empty() {
        avisos.push("No encuentro entradas de WordPress. Sube el fichero .xml de Herramientas → Exportar → Todo el contenido (o el zip que lo trae).".to_string());
        return Ok(Exportacion { publicaciones: Vec::new(), avisos });
    }
    // adjuntos: id -> URL; y los de cada entrada
    let mut adjuntos: HashMap<String, String> = HashMap::new();
    let mut adjuntos_de: HashMap<String, Vec<String>> = HashMap::new();
    for it in items.iter().filter(|i| i.tipo == "attachment") {
        let u = it.adjunto_url.trim();
        if (u.starts_with("http://") || u.starts_with("https://")) && super::es_foto(u.split(['?', '#']).next().unwrap_or(u)) {
            adjuntos.insert(it.id.clone(), u.to_string());
            if !it.padre.is_empty() && it.padre != "0" {
                adjuntos_de.entry(it.padre.clone()).or_default().push(u.to_string());
            }
        }
    }
    let paginas = items.iter().filter(|i| i.tipo == "page" && i.estado != "trash" && i.estado != "auto-draft").count();
    if paginas > 0 {
        avisos.push(format!(
            "{paginas} página{} de WordPress (no entradas) no se importa{}: zonalibre no tiene páginas sueltas. Si quieres conservarla{}, cópiala{} como una entrada.",
            if paginas > 1 { "s" } else { "" },
            if paginas > 1 { "n" } else { "" },
            if paginas > 1 { "s" } else { "" },
            if paginas > 1 { "s" } else { "" }
        ));
    }
    let mut publicaciones = Vec::new();
    let mut vistas = HashSet::new();
    for it in items.into_iter().filter(|i| i.tipo == "post") {
        if it.estado == "auto-draft" || it.estado == "inherit" {
            continue;
        }
        let Some(fecha) = leer_fecha(&it.fecha_gmt).or_else(|| leer_fecha(&it.fecha)) else { continue };
        let h = Sha256::digest(format!("{}\n{}", sitio.trim_end_matches('/'), it.id).as_bytes());
        let clave = format!("wp-{}", &hex::encode(h)[..32]);
        if !vistas.insert(clave.clone()) {
            continue;
        }
        let galeria = adjuntos_de.get(&it.id).cloned().unwrap_or_default();
        let html = html_de_wordpress(&it.contenido, &adjuntos, &galeria);
        let mut p = Publicacion::nueva(clave, fecha);
        p.titulo = Some(entidades(it.titulo.trim())).filter(|t| !t.is_empty());
        p.slug = Some(porcentaje(it.slug.trim())).filter(|s| !s.is_empty());
        p.borrador = it.estado != "publish";
        let mut cats = it.categorias;
        cats.extend(it.etiquetas);
        p.categorias = cats.into_iter().map(|c| entidades(c.trim())).filter(|c| !c.is_empty() && c != "Uncategorized" && c != "Sin categoría").collect();
        p.url_antigua = Some(it.link.trim().to_string()).filter(|l| l.starts_with("http"));
        p.adjuntos = galeria;
        p.comentarios = it
            .comentarios
            .into_iter()
            .filter(|c| c.aprobado == "1" && (c.tipo.is_empty() || c.tipo == "comment"))
            .filter_map(|c| {
                let texto = texto_de_html(&c.texto).trim().to_string();
                let fecha = leer_fecha(&c.fecha_gmt).or_else(|| leer_fecha(&c.fecha))?;
                let url = Some(c.url.trim().to_string()).filter(|u| (u.starts_with("http://") || u.starts_with("https://")) && u.len() <= 255).unwrap_or_default();
                let autor: String = entidades(c.autor.trim()).chars().take(100).collect();
                (!texto.is_empty()).then(|| Comentario { autor: if autor.is_empty() { "Anónimo".into() } else { autor }, url, texto, fecha })
            })
            .collect();
        p.descartar = if it.estado == "trash" {
            Some("estaba en la papelera")
        } else if p.titulo.is_none() && texto_de_html(&html).trim().is_empty() && !html.contains("<img") {
            Some("vacía")
        } else {
            None
        };
        p.html = Some(html);
        publicaciones.push(p);
    }
    publicaciones.sort_by(|a, b| b.fecha.cmp(&a.fecha));
    if publicaciones.is_empty() {
        avisos.push("Este fichero de WordPress no trae entradas.".to_string());
    }
    Ok(Exportacion { publicaciones, avisos })
}

/// "2015-05-07 12:00:00" (0000-00-00 en los borradores: None)
fn leer_fecha(s: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(s.trim(), "%Y-%m-%d %H:%M:%S").ok()
}

/// Recorre el WXR: (link del blog, items)
fn items_de(xml: &[u8]) -> (String, Vec<Item>) {
    let mut r = Reader::from_reader(xml);
    r.config_mut().trim_text(false);
    let mut buf = Vec::new();
    let mut pila: Vec<String> = Vec::new();
    let mut texto = String::new();
    let mut items = Vec::new();
    let mut item: Option<Item> = None;
    let mut com: Option<Com> = None;
    let mut dominio_cat = String::new();
    let mut sitio = String::new();
    loop {
        match r.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let n = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                match n.as_str() {
                    "item" => item = Some(Item::default()),
                    "wp:comment" if item.is_some() => com = Some(Com::default()),
                    "category" => {
                        dominio_cat = e
                            .attributes()
                            .flatten()
                            .find(|a| a.key.as_ref() == b"domain")
                            .map(|a| String::from_utf8_lossy(&a.value).into_owned())
                            .unwrap_or_default();
                    }
                    _ => {}
                }
                pila.push(n);
                texto.clear();
            }
            Ok(Event::Text(t)) => match t.unescape() {
                Ok(s) => texto.push_str(&s),
                Err(_) => texto.push_str(&String::from_utf8_lossy(&t)),
            },
            Ok(Event::CData(c)) => texto.push_str(&String::from_utf8_lossy(&c.into_inner())),
            Ok(Event::End(e)) => {
                let n = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                let padre = pila.len().checked_sub(2).and_then(|i| pila.get(i)).cloned().unwrap_or_default();
                let t = std::mem::take(&mut texto);
                if let Some(c) = com.as_mut() {
                    match n.as_str() {
                        "wp:comment_author" => c.autor = t,
                        "wp:comment_author_url" => c.url = t,
                        "wp:comment_date_gmt" => c.fecha_gmt = t,
                        "wp:comment_date" => c.fecha = t,
                        "wp:comment_content" => c.texto = t,
                        "wp:comment_approved" => c.aprobado = t.trim().to_string(),
                        "wp:comment_type" => c.tipo = t.trim().to_string(),
                        // wp:comment_author_email y wp:comment_author_IP no se guardan nunca
                        "wp:comment" => {
                            if let (Some(c), Some(i)) = (com.take(), item.as_mut()) {
                                i.comentarios.push(c);
                            }
                        }
                        _ => {}
                    }
                } else if let Some(i) = item.as_mut() {
                    match n.as_str() {
                        "title" => i.titulo = t,
                        "link" => i.link = t,
                        "content:encoded" => i.contenido = t,
                        "wp:post_id" => i.id = t.trim().to_string(),
                        "wp:post_date" => i.fecha = t,
                        "wp:post_date_gmt" => i.fecha_gmt = t,
                        "wp:post_name" => i.slug = t,
                        "wp:status" => i.estado = t.trim().to_string(),
                        "wp:post_type" => i.tipo = t.trim().to_string(),
                        "wp:post_parent" => i.padre = t.trim().to_string(),
                        "wp:attachment_url" => i.adjunto_url = t,
                        "category" if dominio_cat == "category" => i.categorias.push(t),
                        "category" if dominio_cat == "post_tag" => i.etiquetas.push(t),
                        "item" => {
                            if let Some(i) = item.take() {
                                items.push(i);
                            }
                        }
                        _ => {}
                    }
                } else if n == "link" && padre == "channel" && sitio.is_empty() {
                    sitio = t.trim().to_string();
                }
                pila.pop();
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                tracing::warn!("WXR mal formado: {e}");
                break;
            }
            _ => {}
        }
        buf.clear();
    }
    (sitio, items)
}

// ------------------------------------------------------------ contenido

static BLOQUE_WP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<!--\s*/?wp:[^>]*?-->").unwrap());
static CAPTION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)\[(caption|wp_caption)([^\]]*)\](.*?)\[/(?:caption|wp_caption)\]").unwrap());
static GALLERY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\[gallery([^\]]*)\]").unwrap());
static EMBED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)\[embed[^\]]*\](.*?)\[/embed\]").unwrap());
static YOUTUBE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)\[(?:youtube|vimeo)[\s=]+["']?([^\]"'\s]+)["']?[^\]]*\]"#).unwrap());
static ATRIB_CAPTION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"caption="([^"]*)""#).unwrap());
static IDS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"ids=["']?([0-9,\s]+)"#).unwrap());
static IMG_INICIO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)^\s*((?:<a\b[^>]*>)?\s*<img\b[^>]*>\s*(?:</a>)?)(.*)$").unwrap());
/// shortcodes conocidos de WordPress y de sus plugins más comunes (se quitan dejando lo de dentro)
static SHORTCODE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\[/?(audio|video|playlist|soundcloud|spotify|wpvideo|googlemaps|slideshare|instagram|twitter|tweet|polldaddy|contact-form|contact-form-7|contact_form|column|columns|one_half|one_third|two_third|one_fourth|three_fourth|one_half_last|one_third_last|row|col|button|box|tabs?|accordion|toggle|quote|pullquote|code|sourcecode|latex|fusion_[a-z_]+|vc_[a-z_]+|et_pb_[a-z_]+)\b[^\]]*\]").unwrap()
});
/// [lo-que-sea atributo="valor"] de un plugin desconocido
static SHORTCODE_CON_ATRIBUTOS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"\[/?[a-z][a-z0-9_-]{1,40}(\s+[a-z_-]+=("[^"]*"|'[^']*'|[^\s\]]+))+\s*/?\]"#).unwrap());
static LINEA_URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\s*(https?://[^\s<]+)\s*$").unwrap());
static SRCSET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)\s(srcset|sizes)=("[^"]*"|'[^']*')"#).unwrap());

/// Vídeo de YouTube o Vimeo -> iframe que zonalibre acepta; None si no lo es
fn video(url: &str) -> Option<String> {
    static YT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:youtube\.com/(?:watch\?(?:[^#]*&)?v=|embed/|shorts/)|youtu\.be/)([A-Za-z0-9_-]{6,20})").unwrap());
    static VM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"vimeo\.com/(?:video/)?([0-9]{3,12})").unwrap());
    let url = url.replace("&amp;", "&");
    if let Some(c) = YT.captures(&url) {
        return crate::render::video_incrustado(&format!("https://www.youtube.com/embed/{}", &c[1]));
    }
    if let Some(c) = VM.captures(&url) {
        return crate::render::video_incrustado(&format!("https://player.vimeo.com/video/{}", &c[1]));
    }
    if url.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') && url.len() >= 6 {
        return crate::render::video_incrustado(&format!("https://www.youtube.com/embed/{url}"));
    }
    None
}

fn enlace_o_video(url: &str) -> String {
    let url = url.trim();
    video(url).unwrap_or_else(|| {
        let u = crate::render::escape(&entidades(url));
        format!("<p><a href=\"{u}\">{u}</a></p>")
    })
}

/// Contenido de WordPress -> HTML para zonalibre
pub fn html_de_wordpress(contenido: &str, adjuntos: &HashMap<String, String>, galeria: &[String]) -> String {
    let es_gutenberg = contenido.contains("<!-- wp:");
    let mut h = BLOQUE_WP.replace_all(&contenido.replace("\r\n", "\n"), "").into_owned();
    h = CAPTION
        .replace_all(&h, |c: &Captures| {
            let dentro = c[3].trim();
            let (img, mut pie) = match IMG_INICIO.captures(dentro) {
                Some(m) => (m[1].to_string(), m[2].trim().to_string()),
                None => (dentro.to_string(), String::new()),
            };
            if pie.is_empty() {
                if let Some(a) = ATRIB_CAPTION.captures(&c[2]) {
                    pie = a[1].to_string();
                }
            }
            if pie.is_empty() { format!("<figure>{img}</figure>") } else { format!("<figure>{img}<figcaption>{pie}</figcaption></figure>") }
        })
        .into_owned();
    h = GALLERY
        .replace_all(&h, |c: &Captures| {
            let urls: Vec<String> = match IDS.captures(&c[1]) {
                Some(ids) => ids[1].split(',').filter_map(|i| adjuntos.get(i.trim()).cloned()).collect(),
                None => galeria.to_vec(),
            };
            let imgs: String = urls.iter().map(|u| format!("<img src=\"{}\" alt=\"\">", crate::render::escape(u))).collect::<Vec<_>>().join("\n");
            if imgs.is_empty() { String::new() } else { format!("\n\n<p class=\"galeria\">{imgs}</p>\n\n") }
        })
        .into_owned();
    h = EMBED.replace_all(&h, |c: &Captures| format!("\n\n{}\n\n", enlace_o_video(&c[1]))).into_owned();
    h = YOUTUBE.replace_all(&h, |c: &Captures| format!("\n\n{}\n\n", video(&c[1]).unwrap_or_default())).into_owned();
    h = SHORTCODE.replace_all(&h, "").into_owned();
    h = SHORTCODE_CON_ATRIBUTOS.replace_all(&h, "").into_owned();
    // una URL sola en su línea: WordPress la incrusta (vídeos) o la enlaza
    h = LINEA_URL.replace_all(&h, |c: &Captures| enlace_o_video(&c[1])).into_owned();
    if !es_gutenberg {
        h = wpautop(&h);
    }
    h.trim().to_string()
}

/// Versión sencilla de wpautop: líneas en blanco -> párrafos, saltos sueltos -> <br>,
/// sin envolver lo que ya es un bloque (<p>, <div>, <ul>, <h2>, <figure>…).
pub fn wpautop(h: &str) -> String {
    static BLOQUE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^<(p|div|h[1-6]|ul|ol|li|dl|blockquote|pre|table|thead|tbody|tr|td|th|figure|hr|iframe|form|address|section|article|aside|header|footer|nav|center|object|embed|video|audio|!--)[\s>/]").unwrap()
    });
    let h = h.replace("<!--more-->", "\n\n<!--more-->\n\n");
    let mut out = Vec::new();
    for trozo in h.split("\n\n") {
        let t = trozo.trim();
        if t.is_empty() {
            continue;
        }
        if BLOQUE.is_match(t) || t == "<!--more-->" || t.starts_with("<!--more") {
            out.push(t.to_string());
        } else {
            out.push(format!("<p>{}</p>", t.replace('\n', "<br>\n")));
        }
    }
    out.join("\n")
}

/// Imágenes del HTML que hay que bajarse: <img src> y enlaces a imágenes (la foto grande)
pub fn imagenes(html: &str) -> Vec<String> {
    static SRC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)<img\b[^>]*?\ssrc=["']([^"']+)["']"#).unwrap());
    static HREF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)<a\b[^>]*?\shref=["']([^"']+\.(?:jpe?g|png|gif|webp))["']"#).unwrap());
    let mut v: Vec<String> = Vec::new();
    for c in SRC.captures_iter(html).chain(HREF.captures_iter(html)) {
        let u = entidades(&c[1]);
        if (u.starts_with("http://") || u.starts_with("https://")) && !v.contains(&u) {
            v.push(u);
        }
    }
    v
}

/// Cambia las direcciones de las imágenes bajadas y quita srcset/sizes (apuntaban a las de antes)
pub fn reescribir(html: &str, nuevas: &HashMap<String, String>) -> String {
    let mut h = SRCSET.replace_all(html, "").into_owned();
    // las más largas primero: «foto-300x200.jpg» no debe pisar a «foto-300x200.jpg?x»
    let mut v: Vec<(&String, &String)> = nuevas.iter().collect();
    v.sort_by_key(|(a, _)| std::cmp::Reverse(a.len()));
    for (vieja, nueva) in v {
        h = h.replace(vieja.as_str(), nueva).replace(&vieja.replace('&', "&amp;"), nueva);
    }
    h
}

/// Quita las <img> de esas direcciones (y el enlace que las envuelve, si apunta a la misma)
pub fn quitar_imagenes(html: &str, urls: &[String]) -> String {
    static IMG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?is)<img\b[^>]*>"#).unwrap());
    static SRC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?is)\ssrc=["']([^"']+)["']"#).unwrap());
    if urls.is_empty() {
        return html.to_string();
    }
    IMG.replace_all(html, |c: &regex::Captures| {
        let fuera = SRC.captures(&c[0]).is_some_and(|m| urls.contains(&entidades(&m[1])));
        if fuera { String::new() } else { c[0].to_string() }
    })
    .into_owned()
}

/// Nombre de fichero de una URL (para la galería)
pub fn nombre_de_url(u: &str) -> String {
    base(u.split(['?', '#']).next().unwrap_or(u)).to_string()
}

#[cfg(test)]
mod tests {
    use super::super::{abrir, titulo, Red};
    use super::*;

    const WXR: &str = r#"<?xml version="1.0" encoding="UTF-8" ?>
<rss version="2.0" xmlns:content="http://purl.org/rss/1.0/modules/content/" xmlns:wp="http://wordpress.org/export/1.2/">
<channel>
  <title>Blog falso</title>
  <link>https://blogfalso.example</link>
  <item>
    <title>Hola &amp; adiós</title>
    <link>https://blogfalso.example/2015/05/hola/</link>
    <content:encoded><![CDATA[Primer párrafo
con salto

[caption id="a" align="alignnone" width="300"]<a href="https://blogfalso.example/wp-content/uploads/foto.jpg"><img src="https://blogfalso.example/wp-content/uploads/foto-300x200.jpg" srcset="https://blogfalso.example/x.jpg 2x" /></a> Pie de foto[/caption]

https://www.youtube.com/watch?v=dQw4w9WgXcQ

[gallery ids="11"]

[contact-form-7 id="3" title="x"]
<!--more-->
Segunda parte]]></content:encoded>
    <wp:post_id>10</wp:post_id>
    <wp:post_date>2015-05-07 14:00:00</wp:post_date>
    <wp:post_date_gmt>2015-05-07 12:00:00</wp:post_date_gmt>
    <wp:post_name><![CDATA[hola-y-adi%c3%b3s]]></wp:post_name>
    <wp:status>publish</wp:status>
    <wp:post_type>post</wp:post_type>
    <category domain="category" nicename="viajes"><![CDATA[Viajes]]></category>
    <category domain="post_tag" nicename="playa"><![CDATA[playa]]></category>
    <wp:comment>
      <wp:comment_author><![CDATA[Lectora]]></wp:comment_author>
      <wp:comment_author_email>secreto@example.com</wp:comment_author_email>
      <wp:comment_author_url>https://lectora.example</wp:comment_author_url>
      <wp:comment_author_IP>203.0.113.9</wp:comment_author_IP>
      <wp:comment_date_gmt>2015-05-08 10:00:00</wp:comment_date_gmt>
      <wp:comment_content><![CDATA[¡Qué <b>bonito</b>!]]></wp:comment_content>
      <wp:comment_approved>1</wp:comment_approved>
      <wp:comment_type></wp:comment_type>
    </wp:comment>
    <wp:comment>
      <wp:comment_author>Spammer</wp:comment_author>
      <wp:comment_date_gmt>2015-05-08 10:00:00</wp:comment_date_gmt>
      <wp:comment_content>compra</wp:comment_content>
      <wp:comment_approved>spam</wp:comment_approved>
    </wp:comment>
  </item>
  <item>
    <title>Gutenberg</title>
    <content:encoded><![CDATA[<!-- wp:paragraph -->
<p>Con bloques</p>
<!-- /wp:paragraph -->]]></content:encoded>
    <wp:post_id>12</wp:post_id>
    <wp:post_date_gmt>0000-00-00 00:00:00</wp:post_date_gmt>
    <wp:post_date>2016-01-01 10:00:00</wp:post_date>
    <wp:status>draft</wp:status>
    <wp:post_type>post</wp:post_type>
  </item>
  <item><title>Adjunto</title><wp:post_id>11</wp:post_id><wp:post_parent>10</wp:post_parent><wp:post_type>attachment</wp:post_type>
    <wp:attachment_url>https://blogfalso.example/wp-content/uploads/galeria.jpg</wp:attachment_url><wp:status>inherit</wp:status></item>
  <item><title>Sobre mí</title><wp:post_id>2</wp:post_id><wp:post_type>page</wp:post_type><wp:status>publish</wp:status></item>
  <item><title>rev</title><wp:post_id>13</wp:post_id><wp:post_type>revision</wp:post_type><wp:status>inherit</wp:status></item>
  <item><title>menu</title><wp:post_id>14</wp:post_id><wp:post_type>nav_menu_item</wp:post_type><wp:status>publish</wp:status></item>
</channel>
</rss>"#;

    #[test]
    fn lee_un_wxr() {
        let d = super::super::pruebas::Dir::nueva();
        let x = d.0.join("parte-1.xml");
        std::fs::write(&x, WXR).unwrap();
        assert!(super::super::es_wxr(&x));
        let mut f = abrir(&[x]).unwrap();
        let e = Red::WordPress.leer(&mut f).unwrap();
        assert_eq!(e.publicaciones.len(), 2, "solo las entradas");
        assert!(e.avisos.iter().any(|a| a.contains("1 página")), "{:?}", e.avisos);
        let p = e.publicaciones.iter().find(|p| p.titulo.as_deref() == Some("Hola & adiós")).unwrap();
        assert_eq!(titulo(p), "Hola & adiós");
        assert_eq!(p.slug.as_deref(), Some("hola-y-adiós"));
        assert!(!p.borrador);
        assert_eq!(p.fecha.to_string(), "2015-05-07 12:00:00");
        assert_eq!(p.categorias, vec!["Viajes", "playa"]);
        assert_eq!(p.url_antigua.as_deref(), Some("https://blogfalso.example/2015/05/hola/"));
        assert_eq!(p.comentarios.len(), 1);
        assert_eq!(p.comentarios[0].autor, "Lectora");
        assert_eq!(p.comentarios[0].texto, "¡Qué bonito!");
        let h = p.html.as_deref().unwrap();
        assert!(h.contains("<p>Primer párrafo<br>\ncon salto</p>"), "{h}");
        assert!(h.contains("<figure><a href=\"https://blogfalso.example/wp-content/uploads/foto.jpg\"><img"), "{h}");
        assert!(h.contains("<figcaption>Pie de foto</figcaption>"), "{h}");
        assert!(h.contains("youtube-nocookie.com/embed/dQw4w9WgXcQ"), "{h}");
        assert!(h.contains("galeria.jpg"), "{h}");
        assert!(h.contains("<!--more-->") && !h.contains("contact-form") && !h.contains("[caption"), "{h}");
        let imgs = imagenes(h);
        assert!(imgs.contains(&"https://blogfalso.example/wp-content/uploads/foto-300x200.jpg".to_string()) && imgs.contains(&"https://blogfalso.example/wp-content/uploads/foto.jpg".to_string()), "{imgs:?}");
        let mut n = HashMap::new();
        n.insert("https://blogfalso.example/wp-content/uploads/foto-300x200.jpg".to_string(), "https://b.zonalibre.org/imagenes/f.jpg".to_string());
        let r = reescribir(h, &n);
        assert!(r.contains("src=\"https://b.zonalibre.org/imagenes/f.jpg\"") && !r.contains("srcset"), "{r}");
        let g = e.publicaciones.iter().find(|p| p.titulo.as_deref() == Some("Gutenberg")).unwrap();
        assert!(g.borrador);
        assert_eq!(g.html.as_deref(), Some("<p>Con bloques</p>"));
        assert_eq!(g.fecha.to_string(), "2016-01-01 10:00:00");
        // nunca el email ni la IP
        assert!(!format!("{:?}", e.publicaciones).contains("secreto@") && !format!("{:?}", e.publicaciones).contains("203.0.113.9"));
    }

    #[test]
    fn autop() {
        assert_eq!(wpautop("a\nb\n\n<ul><li>x</li></ul>\n\nc"), "<p>a<br>\nb</p>\n<ul><li>x</li></ul>\n<p>c</p>");
    }
}
