//! Feeds de los blogs, generados en cada publicación:
//! - `/feed.xml` y `/atom.xml`: Atom 1.0
//! - `/index.xml`: RSS 2.0
//! - `/index.rdf`: RSS 1.0 (RDF)
//!
//! `index.xml`, `index.rdf` y `atom.xml` son las direcciones de Movable Type, que siguen usando
//! los suscriptores de hace años. Se generan como ficheros (no con una 301 a /feed.xml) porque
//! algunos lectores viejos no siguen redirecciones, y así cada dirección conserva su formato.
//! Sustituyen también a los feeds que hacían las plantillas de Movable Type (que podían llevar
//! el email del autor o el «generator» de MT): los feeds solo llevan título, enlace, fecha y texto.
//!
//! WebSub: los feeds anuncian un hub (`<link rel="hub">`) y, al cambiar el feed de un blog
//! desde el panel, se le avisa en segundo plano (solo con las URL públicas de los feeds).

use crate::config::Config;
use crate::db::{Blog, Post};
use crate::generator::{post_path, rfc3339};
use crate::render::escape;
use std::sync::atomic::{AtomicBool, Ordering};

/// Hub WebSub por defecto (el de Google: gratuito, sin registro y el que más lectores conocen)
pub const HUB_POR_DEFECTO: &str = "https://pubsubhubbub.appspot.com/";

/// Direcciones de los feeds de cada blog
pub const RUTAS: [&str; 4] = ["/feed.xml", "/atom.xml", "/index.xml", "/index.rdf"];

/// Entradas que lleva cada feed
const N: usize = 20;

/// Solo el servidor (`serve`) avisa al hub; regenerar todos los blogs desde la línea de órdenes no.
pub static AVISAR_HUB: AtomicBool = AtomicBool::new(false);

/// Los cuatro feeds del blog: (ruta, contenido). `posts`: publicados, del más reciente al más antiguo.
pub fn generar(cfg: &Config, blog: &Blog, posts: &[Post]) -> Vec<(&'static str, String)> {
    let base = cfg.blog_url(&blog.name);
    let hub = cfg.websub_hub.as_str();
    let posts = &posts[..posts.len().min(N)];
    vec![
        ("/feed.xml", atom(&base, "/feed.xml", hub, blog, posts)),
        ("/atom.xml", atom(&base, "/atom.xml", hub, blog, posts)),
        ("/index.xml", rss2(&base, hub, blog, posts)),
        ("/index.rdf", rss1(&base, hub, blog, posts)),
    ]
}

/// XML 1.0 no admite caracteres de control (hay alguno en textos antiguos y rompería el feed)
fn x(s: &str) -> String {
    escape(&s.chars().filter(|&c| matches!(c, '\t' | '\n' | '\r') || (c >= ' ' && c != '\u{FFFE}' && c != '\u{FFFF}')).collect::<String>())
}

fn titulo(p: &Post) -> String {
    x(&crate::render::sin_etiquetas(&p.title))
}

/// Texto completo de la entrada, con las direcciones relativas («/imagenes/...») hechas absolutas
fn html(base: &str, p: &Post) -> String {
    let h = format!("{}{}", p.body_html, p.body_more_html.as_deref().unwrap_or(""));
    absolutas(base, &h)
}

fn absolutas(base: &str, h: &str) -> String {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r#"(?i)(\s(?:href|src))=(["'])/([^/])"#).unwrap());
    re.replace_all(h, |c: &regex::Captures| format!("{}={}{base}/{}", &c[1], &c[2], &c[3])).into_owned()
}

fn rfc2822(d: &chrono::NaiveDateTime) -> String {
    d.format("%a, %d %b %Y %H:%M:%S +0000").to_string()
}

fn actualizado(posts: &[Post]) -> chrono::NaiveDateTime {
    posts.iter().map(|p| p.updated_at).max().unwrap_or_else(crate::db::now)
}

fn hub_atom(hub: &str, prefijo: &str) -> String {
    if hub.is_empty() { String::new() } else { format!("<{prefijo}link rel=\"hub\" href=\"{}\"/>\n", x(hub)) }
}

fn atom(base: &str, ruta: &str, hub: &str, blog: &Blog, posts: &[Post]) -> String {
    let mut o = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<feed xmlns=\"http://www.w3.org/2005/Atom\" xml:lang=\"es\">\n");
    o.push_str(&format!("<title>{}</title>\n", x(&blog.title)));
    if !blog.description.trim().is_empty() {
        o.push_str(&format!("<subtitle>{}</subtitle>\n", x(&crate::render::sin_etiquetas(&blog.description))));
    }
    o.push_str(&format!("<link rel=\"alternate\" type=\"text/html\" href=\"{base}/\"/>\n"));
    o.push_str(&format!("<link rel=\"self\" type=\"application/atom+xml\" href=\"{base}{ruta}\"/>\n"));
    o.push_str(&hub_atom(hub, ""));
    o.push_str(&format!("<id>{base}/</id>\n<updated>{}</updated>\n", rfc3339(&actualizado(posts))));
    o.push_str(&format!("<author><name>{}</name></author>\n", x(&blog.title)));
    o.push_str("<generator uri=\"https://www.zonalibre.org/\">zonalibre</generator>\n");
    for p in posts {
        let url = format!("{base}{}", post_path(p));
        o.push_str(&format!(
            "<entry>\n<title type=\"html\">{}</title>\n<link rel=\"alternate\" type=\"text/html\" href=\"{url}\"/>\n<id>{url}</id>\n<published>{}</published>\n<updated>{}</updated>\n<content type=\"html\">{}</content>\n</entry>\n",
            titulo(p),
            rfc3339(&p.published_at.unwrap_or(p.updated_at)),
            rfc3339(&p.updated_at),
            x(&html(base, p))
        ));
    }
    o.push_str("</feed>\n");
    o
}

fn rss2(base: &str, hub: &str, blog: &Blog, posts: &[Post]) -> String {
    let mut o = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<rss version=\"2.0\" xmlns:atom=\"http://www.w3.org/2005/Atom\">\n<channel>\n");
    o.push_str(&format!("<title>{}</title>\n<link>{base}/</link>\n", x(&blog.title)));
    o.push_str(&format!("<description>{}</description>\n", x(&crate::render::sin_etiquetas(&blog.description))));
    o.push_str("<language>es</language>\n<generator>zonalibre</generator>\n");
    o.push_str(&format!("<lastBuildDate>{}</lastBuildDate>\n", rfc2822(&actualizado(posts))));
    o.push_str(&format!("<atom:link rel=\"self\" type=\"application/rss+xml\" href=\"{base}/index.xml\"/>\n"));
    o.push_str(&hub_atom(hub, "atom:"));
    for p in posts {
        let url = format!("{base}{}", post_path(p));
        o.push_str(&format!(
            "<item>\n<title>{}</title>\n<link>{url}</link>\n<guid isPermaLink=\"true\">{url}</guid>\n<pubDate>{}</pubDate>\n<description>{}</description>\n</item>\n",
            titulo(p),
            rfc2822(&p.published_at.unwrap_or(p.updated_at)),
            x(&html(base, p))
        ));
    }
    o.push_str("</channel>\n</rss>\n");
    o
}

fn rss1(base: &str, hub: &str, blog: &Blog, posts: &[Post]) -> String {
    let mut o = String::from(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" xmlns=\"http://purl.org/rss/1.0/\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:content=\"http://purl.org/rss/1.0/modules/content/\" xmlns:atom=\"http://www.w3.org/2005/Atom\">\n",
    );
    o.push_str(&format!("<channel rdf:about=\"{base}/index.rdf\">\n<title>{}</title>\n<link>{base}/</link>\n", x(&blog.title)));
    o.push_str(&format!("<description>{}</description>\n", x(&crate::render::sin_etiquetas(&blog.description))));
    o.push_str(&format!("<dc:language>es</dc:language>\n<dc:date>{}</dc:date>\n", rfc3339(&actualizado(posts))));
    o.push_str(&format!("<atom:link rel=\"self\" type=\"application/rss+xml\" href=\"{base}/index.rdf\"/>\n"));
    o.push_str(&hub_atom(hub, "atom:"));
    o.push_str("<items>\n<rdf:Seq>\n");
    for p in posts {
        o.push_str(&format!("<rdf:li rdf:resource=\"{base}{}\"/>\n", x(&post_path(p))));
    }
    o.push_str("</rdf:Seq>\n</items>\n</channel>\n");
    for p in posts {
        let url = format!("{base}{}", x(&post_path(p)));
        o.push_str(&format!(
            "<item rdf:about=\"{url}\">\n<title>{}</title>\n<link>{url}</link>\n<description>{}</description>\n<content:encoded>{}</content:encoded>\n<dc:date>{}</dc:date>\n</item>\n",
            titulo(p),
            x(&crate::generator::excerpt(&p.body_html)),
            x(&html(base, p)),
            rfc3339(&p.published_at.unwrap_or(p.updated_at))
        ));
    }
    o.push_str("</rdf:RDF>\n");
    o
}

/// Avisa al hub WebSub de que han cambiado los feeds del blog. En segundo plano y con tiempo
/// límite: nunca retrasa ni hace fallar el guardado. Solo se envían las URL públicas de los feeds.
pub fn avisar_hub(cfg: &Config, blog: &str) {
    if !AVISAR_HUB.load(Ordering::Relaxed) || cfg.websub_hub.is_empty() {
        return;
    }
    let hub = cfg.websub_hub.clone();
    let urls: Vec<String> = RUTAS.iter().map(|r| format!("{}{r}", cfg.blog_url(blog))).collect();
    let blog = blog.to_string();
    tokio::spawn(async move {
        // antes, fuera la copia de Cloudflare: el hub vendrá a leerlos enseguida (ver cdn.rs)
        crate::cdn::purgar_urls(&urls).await;
        for url in urls {
            let orden = tokio::process::Command::new("curl")
                .args(aviso_args(&hub, &url))
                .stdin(std::process::Stdio::null())
                .kill_on_drop(true)
                .output();
            match tokio::time::timeout(std::time::Duration::from_secs(20), orden).await {
                Ok(Ok(o)) => {
                    let codigo = String::from_utf8_lossy(&o.stdout).trim().to_string();
                    if codigo.starts_with('2') {
                        tracing::debug!("hub WebSub avisado: {url} ({codigo})");
                    } else {
                        tracing::warn!("blog {blog}: el hub WebSub responde {codigo} a {url}: {}", String::from_utf8_lossy(&o.stderr).trim());
                    }
                }
                Ok(Err(e)) => tracing::warn!("blog {blog}: no se pudo avisar al hub WebSub: {e}"),
                Err(_) => tracing::warn!("blog {blog}: el hub WebSub no responde (aviso de {url} abandonado)"),
            }
        }
    });
}

/// Argumentos de curl para avisar al hub: hub.mode=publish y hub.url=<feed>, nada más
fn aviso_args(hub: &str, url: &str) -> Vec<String> {
    [
        "-sS", "-o", "/dev/null", "-w", "%{http_code}", "--max-time", "15", "--proto", "=https,http",
        "-A", "zonalibre (WebSub)", "--data-urlencode", "hub.mode=publish", "--data-urlencode",
    ]
    .iter()
    .map(|s| s.to_string())
    .chain([format!("hub.url={url}"), "--".to_string(), hub.to_string()])
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> Config {
        let mut c = Config::from_env();
        c.scheme = "https".into();
        c.base_domain = "zonalibre.org".into();
        c.websub_hub = HUB_POR_DEFECTO.into();
        c
    }
    fn blog() -> Blog {
        Blog {
            id: 1,
            name: "roge".into(),
            title: "Roge & cía".into(),
            description: "Diario <b>de</b> guerra".into(),
            theme: String::new(),
            settings: String::new(),
            comments_default: true,
            moderate_comments: true,
            design: "zl".into(),
            comment_days: 0,
            share_x: true,
        }
    }
    fn post(id: i64, titulo: &str, cuerpo: &str) -> Post {
        let d = chrono::NaiveDate::from_ymd_opt(2026, 11, 30).unwrap().and_hms_opt(10, 0, id as u32).unwrap();
        Post {
            id,
            blog_id: 1,
            author_id: None,
            title: titulo.into(),
            slug: format!("entrada-{id}"),
            format: "html".into(),
            body_source: String::new(),
            body_html: cuerpo.into(),
            body_more_html: Some("<p>y más</p>".into()),
            status: "published".into(),
            comments_enabled: true,
            published_at: Some(d),
            legacy_path: if id == 1 { Some("archives/000001.php".into()) } else { None },
            updated_at: d,
        }
    }

    #[test]
    fn cuatro_feeds_con_hub_y_sin_movable_type() {
        let posts = vec![post(2, "Nueva <i>entrada</i>", "<p>Hola <img src=\"/imagenes/a.jpg\"> <a href=\"//otro.org/x\">x</a>\u{0b}</p>"), post(1, "Vieja", "<p>antes</p>")];
        let f = generar(&cfg(), &blog(), &posts);
        assert_eq!(f.iter().map(|f| f.0).collect::<Vec<_>>(), RUTAS);
        for (ruta, c) in &f {
            assert!(c.contains("https://pubsubhubbub.appspot.com/"), "{ruta} sin hub");
            assert!(c.contains(&format!("rel=\"self\" type=\"application/{}+xml\" href=\"https://roge.zonalibre.org{ruta}\"", if ruta.ends_with(".rdf") || *ruta == "/index.xml" { "rss" } else { "atom" })), "{ruta}: {c}");
            assert!(c.contains("https://roge.zonalibre.org/2026/11/entrada-2.html"), "{ruta}");
            assert!(c.contains("https://roge.zonalibre.org/archives/000001.html"), "{ruta}");
            assert!(c.contains("src=&quot;https://roge.zonalibre.org/imagenes/a.jpg&quot;"), "{ruta}: imagen relativa");
            assert!(c.contains("href=&quot;//otro.org/x&quot;"), "{ruta}: enlace sin esquema intacto");
            assert!(c.contains("y más"), "{ruta}: continuación");
            assert!(!c.contains('\u{0b}') && !c.to_lowercase().contains("movable type") && !c.contains('@'), "{ruta}");
            assert!(c.contains("Roge &amp; cía") && c.contains(">Nueva entrada<"), "{ruta}");
            // la entrada nueva va antes
            assert!(c.find("entrada-2.html").unwrap() < c.find("000001.html").unwrap(), "{ruta}");
        }
        assert!(f[2].1.contains("<rss version=\"2.0\"") && f[2].1.contains("<pubDate>Mon, 30 Nov 2026 10:00:02 +0000</pubDate>"));
        assert!(f[3].1.contains("<rdf:RDF") && f[3].1.contains("<rdf:li rdf:resource=\"https://roge.zonalibre.org/2026/11/entrada-2.html\"/>"));
        assert!(f[0].1.contains("<updated>2026-11-30T10:00:02Z</updated>") && f[1].1.starts_with("<?xml"));
    }

    #[test]
    fn como_mucho_20_entradas_y_sin_hub_si_no_hay() {
        let posts: Vec<Post> = (1..=30).rev().map(|i| post(i + 1, "t", "<p>x</p>")).collect();
        let mut c = cfg();
        c.websub_hub = String::new();
        for (_, f) in generar(&c, &blog(), &posts) {
            assert!(!f.contains("rel=\"hub\""));
            assert!(f.matches("<entry>").count() == 20 || f.matches("<item>").count() == 20 || f.matches("<item ").count() == 20);
        }
    }

    #[test]
    fn aviso_solo_con_la_url_del_feed() {
        let a = aviso_args("https://pubsubhubbub.appspot.com/", "https://roge.zonalibre.org/feed.xml");
        let datos: Vec<&String> = a.iter().enumerate().filter(|(i, _)| *i > 0 && a[i - 1] == "--data-urlencode").map(|(_, s)| s).collect();
        assert_eq!(datos, ["hub.mode=publish", "hub.url=https://roge.zonalibre.org/feed.xml"]);
        assert_eq!(a.last().unwrap(), "https://pubsubhubbub.appspot.com/");
    }
}
