//! Conversión y saneado de contenido. Todo lo que escribe un usuario pasa por aquí
//! antes de acabar en una página estática.

use std::collections::{HashMap, HashSet};

/// Convierte el texto de un post a HTML seguro.
/// Marca de «Seguir leyendo»: <!--more--> (o <!-- más -->) en markdown/HTML, o la línea
/// <hr id="seguir-leyendo"> que pone el editor visual. Devuelve (comienzo, continuación).
pub fn partir(source: &str) -> (&str, Option<&str>) {
    use std::sync::OnceLock;
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"(?i)<!--\s*(more|m[aá]s)\s*-->|<hr[^>]*seguir-leyendo[^>]*>").unwrap());
    match re.find(source) {
        Some(m) => (&source[..m.start()], Some(&source[m.end()..]).filter(|r| !r.trim().is_empty())),
        None => (source, None),
    }
}

/// HTML del comienzo y, si la hay, de la continuación
pub fn post_html_partido(format: &str, source: &str) -> (String, Option<String>) {
    let (a, b) = partir(source);
    let mas = b.map(|b| post_html(format, b)).filter(|h| !h.trim().is_empty());
    (post_html(format, a), mas)
}

pub fn post_html(format: &str, source: &str) -> String {
    let raw = match format {
        "html" => source.to_string(),
        _ => markdown_to_html(source),
    };
    sanitize_html(&raw)
}

fn markdown_to_html(src: &str) -> String {
    use pulldown_cmark::{html, Options, Parser};
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_FOOTNOTES);
    let mut out = String::new();
    html::push_html(&mut out, Parser::new_ext(src, opts));
    out
}

/// Lista blanca de etiquetas: nada de <script>, <style>, <iframe>, formularios
/// ni atributos on*. Los enlaces salen con rel="noopener nofollow ugc".
/// Incluye el formato habitual de los blogs de 2003-2010 (<center>, <font>, <big>, align,
/// tablas con bgcolor...) y `style` solo con propiedades inofensivas.
/// Vídeo incrustado permitido (YouTube o Vimeo): el iframe, reescrito por zonalibre. None si la URL no es
/// de un vídeo de esos sitios. YouTube va por youtube-nocookie y todo con sandbox (sin salir de la página).
pub fn video_incrustado(src: &str) -> Option<String> {
    use std::sync::OnceLock;
    static RE: OnceLock<(regex::Regex, regex::Regex)> = OnceLock::new();
    let (yt, vm) = RE.get_or_init(|| {
        (
            regex::Regex::new(r"^(?:https?:)?//(?:www\.)?(?:youtube\.com|youtube-nocookie\.com)/embed/([A-Za-z0-9_-]{6,20})(?:[?#].*)?$").unwrap(),
            regex::Regex::new(r"^(?:https?:)?//player\.vimeo\.com/video/([0-9]{3,12})(?:[?#].*)?$").unwrap(),
        )
    });
    let src = src.trim().replace("&amp;", "&");
    let (url, titulo) = if let Some(c) = yt.captures(&src) {
        (format!("https://www.youtube-nocookie.com/embed/{}", &c[1]), "Vídeo de YouTube")
    } else if let Some(c) = vm.captures(&src) {
        (format!("https://player.vimeo.com/video/{}?dnt=1", &c[1]), "Vídeo de Vimeo")
    } else {
        return None;
    };
    Some(format!(
        r#"<iframe src="{url}" title="{titulo}" width="560" height="315" style="max-width:100%;border:0" loading="lazy" referrerpolicy="strict-origin-when-cross-origin" sandbox="allow-scripts allow-same-origin allow-presentation" allow="encrypted-media; picture-in-picture; fullscreen" allowfullscreen></iframe>"#
    ))
}

/// Cambia los iframes de vídeos permitidos por marcas (para que el saneador no los quite) y devuelve
/// el HTML con las marcas y los iframes que hay que volver a poner.
fn apartar_videos(html: &str) -> (String, Vec<String>) {
    use std::sync::OnceLock;
    static RE: OnceLock<(regex::Regex, regex::Regex)> = OnceLock::new();
    let (ifr, src) = RE.get_or_init(|| {
        (
            regex::Regex::new(r#"(?is)<iframe\b[^>]*>.*?</iframe\s*>|<iframe\b[^>]*/?>"#).unwrap(),
            regex::Regex::new(r#"(?is)\bsrc\s*=\s*["']?([^"'\s>]+)"#).unwrap(),
        )
    });
    let mut videos = Vec::new();
    let out = ifr.replace_all(html, |c: &regex::Captures| {
        match src.captures(&c[0]).and_then(|m| video_incrustado(&m[1])) {
            Some(v) => {
                videos.push(v);
                format!("\u{E000}zlvideo{}\u{E001}", videos.len() - 1)
            }
            None => String::new(),
        }
    });
    (out.into_owned(), videos)
}

pub fn sanitize_html(html: &str) -> String {
    let (html, videos) = apartar_videos(html);
    let mut s = ajustar_al_ancho(&sanitize_html_sin_videos(&html));
    for (i, v) in videos.iter().enumerate() {
        s = s.replace(&format!("\u{E000}zlvideo{i}\u{E001}"), v);
    }
    s
}

/// <video> sin poster: preload="metadata" y src con #t=0.001, para que Safari en iOS cargue y muestre el
/// primer fotograma (si no, solo enseña el botón de play sobre negro).
fn video_con_portada(t: &str) -> String {
    let bajo = t.to_ascii_lowercase();
    if bajo.contains(" poster=") {
        return t.to_string();
    }
    let mut t = t.to_string();
    if !bajo.contains(" preload=") {
        t = t.replacen("<video", "<video preload=\"metadata\"", 1);
    }
    if let Some(i) = t.find(" src=\"") {
        let ini = i + 6;
        if let Some(fin) = t[ini..].find('"') {
            let src = &t[ini..ini + fin];
            if !src.contains('#') {
                t = format!("{}{src}#t=0.001{}", &t[..ini], &t[ini + fin..]);
            }
        }
    }
    t
}

/// Imágenes y vídeos de las entradas: nunca más anchos que su columna y sin deformarse, aunque
/// traigan width/height fijos (WordPress pone el tamaño real, p. ej. 3024x4032).
fn ajustar_al_ancho(html: &str) -> String {
    use std::sync::OnceLock;
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"(?i)<(img|video)\b[^>]*>").unwrap());
    const AJUSTE: &str = "max-width:100%;height:auto";
    re.replace_all(html, |c: &regex::Captures| {
        let t = &c[0];
        // vídeos: que el iPhone enseñe el primer fotograma antes de darle al play (si no hay póster)
        let t = &if c[1].eq_ignore_ascii_case("video") { video_con_portada(t) } else { t.to_string() };
        if t.contains(AJUSTE) {
            t.to_string()
        } else if let Some(i) = t.find(" style=\"") {
            format!("{}{AJUSTE};{}", &t[..i + 8], &t[i + 8..])
        } else {
            format!("<{} style=\"{AJUSTE}\"{}", &c[1], &t[1 + c[1].len()..])
        }
    })
    .into_owned()
}

fn sanitize_html_sin_videos(html: &str) -> String {
    let tags: HashSet<&str> = [
        "a", "abbr", "address", "b", "big", "blockquote", "br", "caption", "center", "cite", "code", "col", "colgroup", "dd",
        "del", "div", "dl", "dt", "em", "figcaption", "figure", "font", "h1", "h2", "h3", "h4", "h5", "h6", "hr", "i", "img",
        "ins", "kbd", "li", "mark", "ol", "p", "pre", "q", "s", "samp", "small", "span", "strike", "strong", "sub", "sup",
        "table", "tbody", "td", "tfoot", "th", "thead", "tr", "tt", "u", "ul", "video", "source",
    ]
    .into_iter()
    .collect();
    let mut attrs: HashMap<&str, HashSet<&str>> = HashMap::new();
    attrs.insert("a", ["href", "title", "name", "target"].into_iter().collect());
    attrs.insert("img", ["src", "alt", "title", "width", "height", "align", "border", "hspace", "vspace"].into_iter().collect());
    attrs.insert("font", ["color", "size", "face"].into_iter().collect());
    // vídeos (sin autoplay): solo el reproductor del navegador
    attrs.insert("video", ["src", "controls", "width", "height", "poster", "loop", "muted", "playsinline", "preload"].into_iter().collect());
    attrs.insert("source", ["src", "type"].into_iter().collect());
    attrs.insert("table", ["width", "border", "cellpadding", "cellspacing", "align", "bgcolor", "summary"].into_iter().collect());
    attrs.insert("td", ["colspan", "rowspan", "width", "height", "align", "valign", "bgcolor", "nowrap"].into_iter().collect());
    attrs.insert("th", ["colspan", "rowspan", "width", "height", "align", "valign", "bgcolor", "nowrap"].into_iter().collect());
    attrs.insert("tr", ["align", "valign", "bgcolor"].into_iter().collect());
    attrs.insert("col", ["width", "span", "align"].into_iter().collect());
    attrs.insert("hr", ["width", "size", "align", "noshade"].into_iter().collect());
    attrs.insert("ol", ["start", "type"].into_iter().collect());
    attrs.insert("ul", ["type"].into_iter().collect());
    let styles: HashSet<&str> = [
        "text-align", "color", "background-color", "font-size", "font-weight", "font-style", "font-family", "font-variant",
        "text-decoration", "text-transform", "text-indent", "letter-spacing", "line-height", "vertical-align", "white-space",
        "margin", "margin-top", "margin-right", "margin-bottom", "margin-left", "padding", "padding-top", "padding-right",
        "padding-bottom", "padding-left", "border", "border-top", "border-right", "border-bottom", "border-left", "border-color",
        "border-style", "border-width", "border-collapse", "width", "height", "max-width", "float", "clear", "list-style-type",
    ]
    .into_iter()
    .collect();
    ammonia::Builder::default()
        .tags(tags)
        .tag_attributes(attrs)
        .generic_attributes(["align", "style", "title", "lang", "dir"].into_iter().collect())
        .filter_style_properties(styles)
        .url_schemes(["http", "https", "mailto"].into_iter().collect())
        .link_rel(Some("noopener nofollow ugc"))
        .clean(html)
        .to_string()
}

/// Comentarios: texto plano, se escapa todo y se respetan los saltos de línea.
pub fn comment_html(body: &str) -> String {
    let esc = escape(body.trim());
    esc.split("\n\n")
        .filter(|p| !p.trim().is_empty())
        .map(|p| format!("<p>{}</p>", p.trim().replace('\n', "<br>")))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#39;"),
            _ => o.push(c),
        }
    }
    o
}

/// Título con HTML: se aplican solo las etiquetas de formato (negrita, cursiva, subrayado...),
/// sin atributos y siempre cerradas; todo lo demás se escapa. Ej.: "<u><b>5603</b></u>".
pub fn titulo_html(s: &str) -> String {
    const PERMITIDAS: [&str; 15] = ["b", "strong", "i", "em", "u", "s", "strike", "del", "ins", "sub", "sup", "small", "big", "span", "font"];
    let mut out = String::with_capacity(s.len());
    let mut abiertas: Vec<&str> = Vec::new();
    let mut resto = s;
    while let Some(ini) = resto.find('<') {
        out.push_str(&escape(&resto[..ini]));
        let tras = &resto[ini..];
        let Some(fin) = tras.find('>') else {
            out.push_str(&escape(tras));
            resto = "";
            break;
        };
        let dentro = &tras[1..fin];
        let cierre = dentro.starts_with('/');
        let nombre: String = dentro.trim_start_matches('/').chars().take_while(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
        let resto_etiqueta = &dentro.trim_start_matches('/')[nombre.len()..];
        let valida = !nombre.is_empty() && (resto_etiqueta.is_empty() || resto_etiqueta.starts_with(char::is_whitespace) || resto_etiqueta.trim() == "/");
        if nombre == "br" && valida && !cierre {
            out.push_str("<br>");
        } else if let (true, Some(&n)) = (valida, PERMITIDAS.iter().find(|p| **p == nombre)) {
            if !cierre {
                out.push_str(&format!("<{n}>"));
                abiertas.push(n);
            } else if let Some(pos) = abiertas.iter().rposition(|a| *a == n) {
                // cierra también las que quedaron abiertas dentro
                for a in abiertas.drain(pos..).rev() {
                    out.push_str(&format!("</{a}>"));
                }
            }
        } else {
            out.push_str(&escape(&tras[..=fin]));
        }
        resto = &tras[fin + 1..];
    }
    out.push_str(&escape(resto));
    for a in abiertas.into_iter().rev() {
        out.push_str(&format!("</{a}>"));
    }
    out
}

/// Texto sin etiquetas (para <title> y atributos): "<u><b>5603</b></u>" -> "5603"
pub fn sin_etiquetas(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut dentro = false;
    for c in s.chars() {
        match c {
            '<' => dentro = true,
            '>' if dentro => dentro = false,
            _ if !dentro => out.push(c),
            _ => {}
        }
    }
    out
}

/// "¡Hola, Señor Pingüino!" -> "hola-senor-pinguino"
pub fn slugify(s: &str) -> String {
    let ascii = deunicode::deunicode(s).to_lowercase();
    let mut out = String::new();
    let mut dash = false;
    for c in ascii.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
    }
    let out = out.trim_end_matches('-');
    let mut out: String = out.chars().take(80).collect();
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "post".into()
    } else {
        out
    }
}

pub const RESERVED: &[&str] = &[
    "www", "panel", "admin", "api", "mail", "smtp", "imap", "pop", "ftp", "static", "cdn",
    "blog", "blogs", "zonalibre", "soporte", "ayuda", "help", "root", "ns1", "ns2", "dev",
    "test", "staging", "status", "assets", "media", "img", "login", "registro",
];

/// Nombre de blog = subdominio: 3-30 caracteres, a-z 0-9 y guion, sin guion al principio/final.
pub fn valid_blog_name(name: &str) -> Result<(), &'static str> {
    if name.len() < 3 || name.len() > 30 {
        return Err("El nombre debe tener entre 3 y 30 caracteres.");
    }
    if !name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') {
        return Err("Solo se permiten letras minúsculas sin acentos, números y guiones.");
    }
    if name.starts_with('-') || name.ends_with('-') || name.contains("--") {
        return Err("El nombre no puede empezar ni terminar con guion, ni tener dos seguidos.");
    }
    if RESERVED.contains(&name) {
        return Err("Ese nombre está reservado.");
    }
    Ok(())
}

pub fn valid_username(name: &str) -> Result<(), &'static str> {
    if name.len() < 3 || name.len() > 30 {
        return Err("El usuario debe tener entre 3 y 30 caracteres.");
    }
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        return Err("El usuario solo puede tener letras, números, _ y -.");
    }
    Ok(())
}

/// CSS propio de cada blog. Va en un fichero .css aparte (nunca dentro del HTML),
/// así que no puede cerrar etiquetas; aun así quitamos lo que permitiría cargar
/// recursos de fuera o ejecutar algo en navegadores antiguos.
pub fn sanitize_css(css: &str) -> String {
    let mut s: String = css.chars().filter(|c| *c != '<' && *c != '\\').take(20_000).collect();
    for bad in ["@import", "expression(", "javascript:", "behavior:", "-moz-binding"] {
        while let Some(i) = s.to_ascii_lowercase().find(bad) {
            s.replace_range(i..i + bad.len(), "");
        }
    }
    s
}

/// Colores: solo #rgb o #rrggbb.
pub fn safe_color(c: &str, default: &str) -> String {
    let c = c.trim();
    let ok = c.starts_with('#')
        && (c.len() == 4 || c.len() == 7)
        && c[1..].chars().all(|x| x.is_ascii_hexdigit());
    if ok { c.to_lowercase() } else { default.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quita_scripts_y_eventos() {
        let h = sanitize_html(r#"<p onclick="x()">hola</p><script>alert(1)</script><a href="javascript:alert(1)">x</a><img src=x onerror=alert(1)>"#);
        assert!(!h.contains("script"));
        assert!(!h.contains("onclick"));
        assert!(!h.contains("onerror"));
        assert!(!h.contains("javascript"));
        assert!(h.contains("<p>hola</p>"));
    }

    #[test]
    fn formato_antiguo_y_estilos() {
        let h = sanitize_html(r##"<center><big><font color="red" size="4">Hola</font></big></center><div style="text-align: center; position: fixed; background-image: url(x)">a</div><td bgcolor="#fff">"##);
        assert!(h.contains("<center>") && h.contains("<big>") && h.contains(r#"color="red""#));
        assert!(h.contains("text-align"));
        assert!(!h.contains("position") && !h.contains("background-image") && !h.contains("url("));
    }

    #[test]
    fn markdown_basico() {
        let h = post_html("markdown", "# no\n\n**negrita** y [enlace](https://a.org)");
        assert!(h.contains("<strong>negrita</strong>"));
        assert!(h.contains(r#"href="https://a.org""#));
        assert!(h.contains("nofollow"));
    }

    #[test]
    fn slugs() {
        assert_eq!(slugify("¡Hola, Señor Pingüino!"), "hola-senor-pinguino");
        assert_eq!(slugify("   "), "post");
        assert_eq!(slugify("a -- b"), "a-b");
    }

    #[test]
    fn nombres_de_blog() {
        assert!(valid_blog_name("lagranota").is_ok());
        assert!(valid_blog_name("www").is_err());
        assert!(valid_blog_name("Mayus").is_err());
        assert!(valid_blog_name("-a-b").is_err());
        assert!(valid_blog_name("ab").is_err());
    }

    #[test]
    fn css_y_colores() {
        let c = sanitize_css("body{} </style><script>@IMPORT url(x); a{background:url(javascript:alert(1))}");
        assert!(!c.contains('<'));
        assert!(!c.to_lowercase().contains("@import"));
        assert!(!c.contains("javascript:"));
        assert_eq!(safe_color("#AbC", "#000"), "#abc");
        assert_eq!(safe_color("red;}", "#000"), "#000");
    }

    #[test]
    fn comentarios_escapados() {
        assert_eq!(comment_html("<b>hola</b>\nadios"), "<p>&lt;b&gt;hola&lt;/b&gt;<br>adios</p>");
    }
}

/// Formateador de plantillas: igual que el de minijinja pero sin escapar "/"
/// (deja las URLs legibles: /2024/05/entrada.html en vez de &#x2f;2024&#x2f;...).
pub fn template_formatter(
    out: &mut minijinja::Output,
    state: &mut minijinja::State,
    value: &minijinja::Value,
) -> Result<(), minijinja::Error> {
    if !matches!(state.auto_escape(), minijinja::AutoEscape::None) && !value.is_safe() {
        if let Some(s) = value.as_str() {
            return out.write_str(&escape(s)).map_err(|_| minijinja::Error::new(minijinja::ErrorKind::WriteFailure, "escritura"));
        }
    }
    minijinja::escape_formatter(out, state, value)
}

#[cfg(test)]
mod tests_titulos {
    use super::{sin_etiquetas, titulo_html};

    #[test]
    fn titulos() {
        assert_eq!(titulo_html("<u><b>5603</b></u>"), "<u><b>5603</b></u>");
        assert_eq!(titulo_html("Hola <B>mundo"), "Hola <b>mundo</b>");
        assert_eq!(titulo_html(r#"<font color="red">rojo</font>"#), "<font>rojo</font>");
        assert_eq!(titulo_html("<script>alert(1)</script>"), "&lt;script&gt;alert(1)&lt;/script&gt;");
        assert_eq!(titulo_html(r#"<b onmouseover="x()">a</b>"#), "<b>a</b>");
        assert_eq!(titulo_html("<a href=x>enlace</a>"), "&lt;a href=x&gt;enlace&lt;/a&gt;");
        assert_eq!(titulo_html("1 < 2 & 3 > 2"), "1 &lt; 2 &amp; 3 &gt; 2");
        assert_eq!(titulo_html("</b>suelto<i>x"), "suelto<i>x</i>");
        assert_eq!(titulo_html("<b><i>x</b>"), "<b><i>x</i></b>");
        assert_eq!(titulo_html("<bogus>"), "&lt;bogus&gt;");
        assert_eq!(sin_etiquetas("<u><b>5603</b></u> · Blog"), "5603 · Blog");
    }
}

#[cfg(test)]
mod tests_seguir_leyendo {
    use super::{partir, post_html_partido};

    #[test]
    fn parte_por_la_marca() {
        assert_eq!(partir("hola<!--more-->adiós"), ("hola", Some("adiós")));
        assert_eq!(partir("hola\n<!-- más -->\n"), ("hola\n", None));
        assert_eq!(partir("<p>a</p><hr id=\"seguir-leyendo\"><p>b</p>"), ("<p>a</p>", Some("<p>b</p>")));
        assert_eq!(partir("sin marca"), ("sin marca", None));
        let (a, b) = post_html_partido("markdown", "Primero **uno**\n\n<!--more-->\n\nLuego *dos*");
        assert_eq!(a.trim(), "<p>Primero <strong>uno</strong></p>");
        assert_eq!(b.unwrap().trim(), "<p>Luego <em>dos</em></p>");
    }
}

#[cfg(test)]
mod tests_video {
    #[test]
    fn video_sin_scripts() {
        let h = super::sanitize_html(r#"<video controls src="https://x.org/a.mp4" onplay="mal()" autoplay></video><video src="javascript:alert(1)"></video>"#);
        assert!(h.contains(r#"src="https://x.org/a.mp4#t=0.001""#) && h.contains("controls"), "{h}");
        assert!(!h.contains("onplay") && !h.contains("autoplay") && !h.contains("javascript"));
    }
}

#[cfg(test)]
mod tests_incrustados {
    use super::{sanitize_html, video_incrustado};

    #[test]
    fn youtube_y_vimeo_si_lo_demas_no() {
        let h = sanitize_html(r#"<p>a</p><iframe width="1" src="https://www.youtube.com/embed/jgJxEHwj-XU?version=3&amp;rel=1" onload="x()"></iframe><iframe src="https://evil.com/x"></iframe><iframe src="https://player.vimeo.com/video/12345678"></iframe>"#);
        assert!(h.contains(r#"src="https://www.youtube-nocookie.com/embed/jgJxEHwj-XU""#), "{h}");
        assert!(h.contains(r#"src="https://player.vimeo.com/video/12345678?dnt=1""#));
        assert!(h.contains("sandbox=") && !h.contains("evil") && !h.contains("onload"));
        assert!(video_incrustado("https://www.youtube.com/embed/x\"onload=").is_none());
        assert!(video_incrustado("javascript:alert(1)").is_none());
        assert!(video_incrustado("https://youtube.com.evil.com/embed/abcdefgh").is_none());
        // la marca interna no se puede falsificar desde el texto
        let h = sanitize_html("\u{E000}zlvideo0\u{E001}<b>x</b>");
        assert!(!h.contains("<iframe"));
    }
}

#[cfg(test)]
mod tests_ajuste {
    #[test]
    fn imagenes_y_videos_al_ancho() {
        let h = super::sanitize_html(r#"<img src="https://x.org/a.jpg" width="3024" height="4032"><img src="https://x.org/b.jpg" style="border:1px solid red"><video controls src="https://x.org/v.mp4" width="1280" height="720"></video>"#);
        assert_eq!(h.matches("max-width:100%;height:auto").count(), 3, "{h}");
        assert!(h.contains(r#"style="max-width:100%;height:auto;border:1px solid red""#), "{h}");
    }
}

#[cfg(test)]
mod tests_portada_video {
    #[test]
    fn primer_fotograma() {
        let h = super::sanitize_html(r#"<video controls src="https://x.org/v.mp4"></video>"#);
        assert!(h.contains(r#"src="https://x.org/v.mp4#t=0.001""#) && h.contains(r#"preload="metadata""#), "{h}");
        let h2 = super::sanitize_html(&h);
        assert_eq!(h2.matches("#t=").count(), 1, "{h2}");
        let p = super::sanitize_html(r#"<video controls poster="https://x.org/p.jpg" src="https://x.org/v.mp4"></video>"#);
        assert!(!p.contains("#t="));
    }
}
