//! Conversión y saneado de contenido. Todo lo que escribe un usuario pasa por aquí
//! antes de acabar en una página estática.

use std::collections::{HashMap, HashSet};

/// Convierte el texto de un post a HTML seguro.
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
pub fn sanitize_html(html: &str) -> String {
    let tags: HashSet<&str> = [
        "a", "abbr", "b", "blockquote", "br", "code", "del", "div", "em", "figcaption", "figure",
        "h2", "h3", "h4", "h5", "h6", "hr", "i", "img", "li", "ol", "p", "pre", "s", "small",
        "span", "strong", "sub", "sup", "table", "tbody", "td", "th", "thead", "tr", "u", "ul",
    ]
    .into_iter()
    .collect();
    let mut attrs: HashMap<&str, HashSet<&str>> = HashMap::new();
    attrs.insert("a", ["href", "title"].into_iter().collect());
    attrs.insert("img", ["src", "alt", "title", "width", "height"].into_iter().collect());
    attrs.insert("td", ["colspan", "rowspan"].into_iter().collect());
    attrs.insert("th", ["colspan", "rowspan"].into_iter().collect());
    ammonia::Builder::default()
        .tags(tags)
        .tag_attributes(attrs)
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
