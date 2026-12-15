//! Antispam de blogs: cuarentena, puntuación de sospecha, aprobar y «Borrar como spam».
//!
//! El spam de blogs que llega es de enlaces para SEO (p. ej. qbitsenergy, 2/12/2026: alta, blog y
//! una entrada de 300 caracteres con un enlace a su web, todo en 20 minutos). Lo que buscan es la
//! autoridad de zonalibre.org, así que lo principal es que no les sirva de nada:
//!
//! - Los blogs de cuentas nuevas nacen en **cuarentena** (`blogs.cuarentena = 1`): sus páginas
//!   llevan `<meta name="robots" content="noindex">`, todos sus enlaces de fuera van con
//!   `rel="nofollow ugc"` y no salen en la portada de www ni en su listado de blogs.
//! - Salen de ella cuando un admin los aprueba (monitor) o solos, cuando tienen `DIAS` días y
//!   `ENTRADAS` entradas publicadas y no pasan el umbral de sospecha. Al salir se regeneran.
//! - Los que ya existían antes de esto quedaron aprobados (migración 0029).
//!
//! Cada blog en cuarentena se puntúa con `puntuar` y los que llegan a `UMBRAL` salen en el monitor
//! como «Blogs sospechosos», con el motivo y los botones «Aprobar» y «Borrar como spam».

use crate::config::Config;
use crate::db::{self, Db};
use anyhow::{Context, Result};
use serde::Serialize;
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Sale sola de la cuarentena: al menos estos días desde que se creó el blog...
pub const DIAS: i64 = 7;
/// ...y estas entradas publicadas, si no parece spam.
pub const ENTRADAS: i64 = 3;
/// Puntos a partir de los que un blog sale como sospechoso (y no se aprueba solo).
pub const UMBRAL: i32 = 4;
/// rel de los enlaces de fuera de un blog en cuarentena y de los de quien comenta
pub const REL: &str = "nofollow ugc noopener";
const META: &str = r#"<meta name="robots" content="noindex">"#;

// ------------------------------------------------------------ estado

/// Un blog nuevo nace en cuarentena salvo que lo cree un admin o alguien que ya está en un blog
/// aprobado (los de siempre).
pub async fn nace_en_cuarentena(db: &Db, user_id: i64, is_admin: bool) -> Result<bool> {
    if is_admin {
        return Ok(false);
    }
    let aprobados: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM blog_members m JOIN blogs b ON b.id = m.blog_id WHERE m.user_id = ? AND b.cuarentena = 0")
        .bind(user_id)
        .fetch_one(db)
        .await?;
    Ok(aprobados == 0)
}

pub async fn en_cuarentena(db: &Db, blog_id: i64) -> Result<bool> {
    let c: Option<bool> = sqlx::query_scalar("SELECT cuarentena FROM blogs WHERE id = ?").bind(blog_id).fetch_optional(db).await?;
    Ok(c.unwrap_or(false))
}

// ------------------------------------------------------------ HTML

fn re_a() -> &'static (regex::Regex, regex::Regex, regex::Regex, regex::Regex) {
    static RE: OnceLock<(regex::Regex, regex::Regex, regex::Regex, regex::Regex)> = OnceLock::new();
    RE.get_or_init(|| {
        (
            regex::Regex::new(r"(?is)<a\b[^>]*>").unwrap(),
            regex::Regex::new(r#"(?is)\shref\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>"']+))"#).unwrap(),
            regex::Regex::new(r#"(?is)\s+rel\s*=\s*(?:"[^"]*"|'[^']*'|[^\s>"']+)"#).unwrap(),
            regex::Regex::new(r"(?is)<head\b[^>]*>").unwrap(),
        )
    })
}

/// Host (en minúsculas, con puerto si lo lleva) de un enlace absoluto http(s) o «//host/...»
pub fn host_de(href: &str) -> Option<String> {
    let h = href.trim();
    let l = h.to_ascii_lowercase();
    let resto = l.strip_prefix("http://").or_else(|| l.strip_prefix("https://")).or_else(|| l.strip_prefix("//"))?;
    let host = resto.split(['/', '?', '#']).next()?.rsplit('@').next()?.to_string();
    (!host.is_empty()).then_some(host)
}

/// ¿Enlace a fuera de zonalibre? (los de los blogs y del panel no cuentan)
pub fn es_externo(href: &str, base_domain: &str) -> bool {
    let Some(host) = host_de(href) else { return false };
    let sin_puerto = |s: &str| s.split(':').next().unwrap_or(s).to_string();
    let (h, b) = (sin_puerto(&host), sin_puerto(&base_domain.to_ascii_lowercase()));
    !(h == b || h.ends_with(&format!(".{b}")))
}

/// Pone rel="nofollow ugc noopener" (quitando el rel que tuviera) a los <a> cuyo href cumpla `poner`.
pub fn con_nofollow(html: &str, poner: impl Fn(&str) -> bool) -> String {
    let (a, href, rel, _) = re_a();
    if !html.contains("<a") && !html.contains("<A") {
        return html.to_string();
    }
    a.replace_all(html, |c: &regex::Captures| {
        let tag = c.get(0).unwrap().as_str();
        let Some(m) = href.captures(tag) else { return tag.to_string() };
        let url = m.get(1).or(m.get(2)).or(m.get(3)).map(|x| x.as_str()).unwrap_or("");
        let url = url.replace("&amp;", "&");
        if !poner(&url) {
            return tag.to_string();
        }
        let limpio = rel.replace_all(tag, "");
        format!("{} rel=\"{REL}\"{}", &limpio[..2], &limpio[2..])
    })
    .into_owned()
}

/// Una página de un blog en cuarentena: noindex y enlaces de fuera con nofollow ugc.
pub fn filtrar_html(html: &str, base_domain: &str) -> String {
    let (_, _, _, head) = re_a();
    let con_meta = if html.contains(META) {
        html.to_string()
    } else if let Some(m) = head.find(html) {
        format!("{}\n{META}{}", &html[..m.end()], &html[m.end()..])
    } else {
        format!("{META}\n{html}")
    };
    con_nofollow(&con_meta, |u| es_externo(u, base_domain))
}

/// Aplica `filtrar_html` a todas las páginas de una carpeta generada (no sigue enlaces simbólicos:
/// las imágenes subidas se enlazan después y no se tocan).
pub fn filtrar_carpeta(dir: &Path, base_domain: &str) -> Result<usize> {
    let mut n = 0;
    let mut pila = vec![dir.to_path_buf()];
    while let Some(d) = pila.pop() {
        for e in std::fs::read_dir(&d)? {
            let e = e?;
            let meta = std::fs::symlink_metadata(e.path())?;
            let nombre = e.file_name().to_string_lossy().to_string();
            if meta.file_type().is_symlink() || nombre.starts_with('.') {
                continue;
            }
            if meta.is_dir() {
                pila.push(e.path());
                continue;
            }
            let ext = nombre.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
            if !matches!(ext.as_str(), "html" | "htm" | "php" | "shtml") {
                continue;
            }
            let Ok(html) = std::fs::read_to_string(e.path()) else { continue };
            let nuevo = filtrar_html(&html, base_domain);
            if nuevo != html {
                std::fs::write(e.path(), nuevo)?;
                n += 1;
            }
        }
    }
    Ok(n)
}

// ------------------------------------------------------------ puntuación

/// Lo que se mira de un blog para puntuarlo
pub struct Datos {
    pub nombre: String,
    pub titulo: String,
    pub usuario: String,
    pub nombre_usuario: String,
    pub alta_usuario: Option<chrono::NaiveDateTime>,
    /// email del dueño (para ver si es de usar y tirar)
    pub email: String,
    /// otras cuentas dadas de alta desde la misma IP que el dueño
    pub misma_ip: i64,
    /// comentarios aprobados en todo el blog
    pub comentarios: i64,
    /// entradas publicadas, de la más vieja a la más nueva: (título, HTML, fecha)
    pub entradas: Vec<(String, String, Option<chrono::NaiveDateTime>)>,
    /// la hora de ahora (se pasa para poder probarlo)
    pub ahora: chrono::NaiveDateTime,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct Puntos {
    pub puntos: i32,
    pub motivos: Vec<String>,
    /// enlaces a fuera en sus entradas publicadas (contando repetidos)
    pub enlaces: usize,
    /// dominios distintos a los que enlaza
    pub dominios: usize,
    /// el dominio al que más enlaza y cuántas veces
    pub principal: Option<(String, usize)>,
}

/// Enlaces a fuera a partir de los que se mira si van casi todos al mismo dominio...
pub const CONCENTRACION_MIN: usize = 3;
/// ...y qué parte (en %) tiene que llevarse ese dominio. Solo suma si además el dominio es
/// comercial, se enlaza con palabras clave o coincide con el nombre del blog: un blog personal
/// que enlaza siempre a su web no es spam.
pub const CONCENTRACION: usize = 80;
/// Sitios a los que la gente de verdad enlaza una y otra vez (vídeos, Wikipedia, redes...)
const COMUNES: &[&str] = &[
    "youtube.com", "youtu.be", "wikipedia.org", "wikimedia.org", "twitter.com", "x.com", "instagram.com", "facebook.com", "google.com",
    "github.com", "flickr.com", "vimeo.com", "spotify.com", "bsky.app", "mastodon.social", "archive.org", "imdb.com", "goodreads.com",
];

/// Palabras de spam comercial (en minúsculas, palabra entera)
const COMERCIALES: &[&str] = &[
    "best", "buy", "cheap", "discount", "casino", "casinos", "poker", "betting", "crypto", "cryptocurrency", "bitcoin", "forex", "cbd",
    "loan", "loans", "préstamo", "préstamos", "prestamo", "prestamos", "viagra", "cialis", "escort", "escorts", "seo", "backlink",
    "backlinks", "essay", "essays", "pharmacy", "slots", "payday", "mortgage", "apuestas", "criptomonedas", "replica", "vape", "kratom",
    "tragaperras", "bookmaker", "sportsbook", "farmacia", "pastillas", "adelgazar", "comprar", "barato", "baratos", "barata", "baratas",
    "oferta", "ofertas", "descuento", "descuentos", "precio", "precios", "abogados", "reformas", "cerrajero", "cerrajeros",
    "seguros", "hipoteca", "dentista", "clínica", "clinica", "tarot", "videntes", "contactos", "followers", "seguidores", "likes",
];
/// Las de `COMERCIALES` que dicen poco en el texto de una entrada (alguien puede contar que se
/// compró algo o hablar de bitcoin): ahí no cuentan; en los enlaces, sí.
const SOLO_EN_ENLACES: &[&str] = &[
    "best", "buy", "comprar", "online", "precio", "precios", "oferta", "ofertas", "seguros", "reformas", "bitcoin", "crypto",
    "cryptocurrency", "criptomonedas", "clínica", "clinica", "barato", "baratos", "barata", "baratas", "contactos", "likes", "seguidores",
    "descuento", "descuentos", "abogados", "dentista", "hipoteca", "cheap", "discount",
];
/// Raíces comerciales dentro de un dominio («mejorcasinoonline.com»)
const RAICES_DOMINIO: &[&str] = &[
    "casino", "poker", "betting", "apuesta", "viagra", "cialis", "loan", "prestamo", "pharma", "farmacia", "escort", "backlink", "forex",
    "crypto", "slots", "tragaperras", "essay", "kratom", "replica", "vape", "payday", "seo", "sportsbook", "bookmaker", "tarot", "followers",
];
const FRASES: &[&str] = &["our services", "our company", "contact us", "click here", "learn more", "visit our", "visit us", "nuestros servicios", "contáctenos", "contactenos"];
const INGLES: &[&str] = &["the", "and", "our", "we", "you", "your", "with", "is", "are", "of", "to", "that", "this", "it", "for", "provide", "offers"];
const ESPANOL: &[&str] = &["el", "la", "de", "que", "y", "los", "las", "en", "por", "con", "para", "una", "es", "lo", "se", "del", "al", "mi"];
/// Texto de enlace normal (no es una palabra clave)
const GENERICAS: &[&str] = &[
    "aquí", "aqui", "here", "enlace", "link", "este", "esta", "esto", "web", "página", "pagina", "artículo", "articulo", "vídeo", "video",
    "click", "pincha", "leer", "más", "mas", "more", "fuente", "source", "vía", "via", "ver", "this", "post", "entrada", "blog", "foto",
];
/// Servicios de correo de usar y tirar
const DESECHABLES: &[&str] = &[
    "mailinator.com", "guerrillamail.com", "guerrillamail.net", "sharklasers.com", "10minutemail.com", "temp-mail.org", "tempmail.com",
    "tempmail.net", "yopmail.com", "yopmail.net", "trashmail.com", "getnada.com", "dispostable.com", "maildrop.cc", "throwawaymail.com",
    "mohmal.com", "emailondeck.com", "fakeinbox.com", "mintemail.com", "tempr.email", "discard.email", "mailnesia.com", "burnermail.io",
    "1secmail.com", "moakt.com", "tempail.com", "spamgourmet.com", "mailcatch.com", "inboxkitten.com", "tmailor.com", "emailfake.com",
];

fn alnum(s: &str) -> String {
    deunicode::deunicode(s).to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect()
}

fn texto_plano(html: &str) -> String {
    let t = crate::render::sin_etiquetas(html);
    let t = t.replace("&amp;", "&").replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'");
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn palabras(s: &str) -> Vec<String> {
    s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(|w| w.to_string()).collect()
}

/// Palabras comerciales de un texto de enlace (o de cualquier texto, con `todas`)
fn comerciales_en(s: &str, todas: bool) -> Vec<String> {
    palabras(s).into_iter().filter(|w| COMERCIALES.contains(&w.as_str()) && (todas || !SOLO_EN_ENLACES.contains(&w.as_str()))).collect()
}

fn dominio_comercial(dom: &str) -> bool {
    let etiqueta = dom.split('.').next().unwrap_or("");
    RAICES_DOMINIO.iter().any(|r| etiqueta.contains(r)) || !comerciales_en(&etiqueta.replace('-', " "), true).is_empty()
}

/// Dominio «registrable» de un host: tienda.ejemplo.com → ejemplo.com, www.algo.co.uk → algo.co.uk
pub fn dominio_base(host: &str) -> String {
    let h = host.split(':').next().unwrap_or(host).trim_end_matches('.').to_ascii_lowercase();
    let partes: Vec<&str> = h.split('.').filter(|p| !p.is_empty()).collect();
    if partes.len() <= 2 || partes.iter().all(|p| p.bytes().all(|b| b.is_ascii_digit())) {
        return partes.join(".");
    }
    let n = partes.len();
    // com.es, co.uk, org.ar, gob.mx...: el dominio va una etiqueta más a la izquierda
    let segundo = partes[n - 2];
    let tres = partes[n - 1].len() == 2 && matches!(segundo, "com" | "co" | "org" | "net" | "gob" | "gov" | "edu" | "ac" | "nom");
    partes[n - if tres { 3 } else { 2 }..].join(".")
}

/// Un enlace a fuera de una entrada
#[derive(Debug, Clone)]
struct Ancla {
    dominio: String,
    /// texto del enlace, en minúsculas y sin etiquetas
    texto: String,
    /// en las primeras 300 letras de la entrada
    al_principio: bool,
}

fn re_ancla() -> &'static regex::Regex {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"(?is)<a\b([^>]*)>(.*?)</a\s*>").unwrap())
}

fn anclas(html: &str, base_domain: &str) -> Vec<Ancla> {
    let (_, href, _, _) = re_a();
    let mut out = Vec::new();
    for c in re_ancla().captures_iter(html) {
        let attrs = format!(" {}", c.get(1).map(|m| m.as_str()).unwrap_or(""));
        let Some(m) = href.captures(&attrs) else { continue };
        let url = m.get(1).or(m.get(2)).or(m.get(3)).map(|x| x.as_str()).unwrap_or("").replace("&amp;", "&");
        if !es_externo(&url, base_domain) {
            continue;
        }
        let Some(h) = host_de(&url) else { continue };
        let inicio = c.get(0).unwrap().start();
        out.push(Ancla {
            dominio: dominio_base(&h),
            texto: texto_plano(c.get(2).map(|m| m.as_str()).unwrap_or("")).to_lowercase(),
            al_principio: texto_plano(&html[..inicio]).chars().count() < 300,
        });
    }
    out
}

/// ¿Texto de enlace con palabras clave? 2 a 6 palabras, ninguna genérica, que no sea una
/// dirección ni lleve el nombre del dominio («Qbits Energy» → qbitsenergy.com no lo es).
fn es_palabra_clave(a: &Ancla) -> bool {
    let p = palabras(&a.texto);
    let etiqueta = alnum(a.dominio.split('.').next().unwrap_or(""));
    (2..=6).contains(&p.len())
        && !a.texto.contains("http")
        && !a.texto.contains("www.")
        && !p.iter().any(|w| GENERICAS.contains(&w.as_str()))
        && !(a.texto.contains('.') && !a.texto.trim().contains(' '))
        && !alnum(&a.texto).contains(&etiqueta)
}

/// Enlaces a fuera de unas entradas: cuántos y a cuántos dominios
#[derive(Serialize, serde::Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Enlaces {
    pub enlaces: usize,
    pub dominios: usize,
    /// dominio al que más enlaza y cuántas veces
    pub principal: Option<(String, usize)>,
}

impl Enlaces {
    fn de_anclas<'a>(todas: impl IntoIterator<Item = &'a Ancla>) -> Enlaces {
        let mut cuenta: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
        let mut enlaces = 0;
        for a in todas {
            *cuenta.entry(a.dominio.as_str()).or_default() += 1;
            enlaces += 1;
        }
        let principal = cuenta.iter().max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0))).map(|(d, n)| (d.to_string(), *n));
        Enlaces { enlaces, dominios: cuenta.len(), principal }
    }

    /// ¿El `CONCENTRACION` % o más al mismo dominio (que no sea de `COMUNES`)?
    fn concentrado(&self) -> bool {
        self.principal.as_ref().is_some_and(|(dom, veces)| self.enlaces >= CONCENTRACION_MIN && veces * 100 >= self.enlaces * CONCENTRACION && !COMUNES.contains(&dom.as_str()))
    }

    /// % de los enlaces que se lleva el dominio principal
    pub fn pct(&self) -> usize {
        self.principal.as_ref().map(|(_, n)| n * 100 / self.enlaces.max(1)).unwrap_or(0)
    }
}

fn s(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// Puntúa un blog sumando señales de spam de enlaces. Enlazar a fuera es lo normal; lo que delata
/// el spam es a qué se enlaza y cómo, y cómo se dio de alta. Señales (puntos):
///
/// A qué enlaza
/// - enlaces a sitios comerciales (casinos, apuestas, farmacia, préstamos, SEO...: por el dominio
///   o por el texto del enlace): 3
/// - el nombre del blog, del usuario o el título coincide con el dominio enlazado (5 letras o más): 3
///
/// Cómo enlaza
/// - el mismo texto de enlace con palabras clave («reformas integrales madrid») en 2 entradas o más: 2
/// - casi todos los enlaces (`CONCENTRACION` %) al mismo dominio, y ese dominio es comercial, se
///   enlaza con palabras clave o coincide con el nombre: 2
/// - todas las entradas (2 o más) llevan un enlace a fuera al principio: 1
///
/// Contenido
/// - pocas entradas (1 a 3), todas cortas (< 800 letras) y con enlaces a fuera: 2
/// - texto de anuncio («our services», «About X», «nuestros servicios»): 2; si solo hay palabras
///   comerciales sueltas (casino, CBD, préstamos...): 1
/// - escrito en inglés: 1
///
/// Ritmo (solo cuentas que escribieron después de darse de alta, no los blogs importados)
/// - alta de la cuenta y primera entrada en menos de una hora: 1
/// - cuenta nueva (< 30 días) con 3 entradas o más en sus primeras 24 h: 2, y 1 más si luego no
///   volvió a escribir (nada en 14 días)
/// - cuenta de menos de 90 días con 3 entradas o más y ni un comentario: 1
///
/// Alta
/// - email de usar y tirar (mailinator, yopmail...): 2
/// - otras cuentas dadas de alta desde la misma IP: 1 (3 o más: 2)
pub fn puntuar_datos(d: &Datos, base_domain: &str) -> Puntos {
    let mut p = Puntos::default();
    let n = d.entradas.len();
    let textos: Vec<String> = d.entradas.iter().map(|(t, h, _)| format!("{} {}", texto_plano(t), texto_plano(h))).collect();
    let por_entrada: Vec<Vec<Ancla>> = d.entradas.iter().map(|(_, h, _)| anclas(h, base_domain)).collect();
    let todas: Vec<&Ancla> = por_entrada.iter().flatten().collect();
    let e = Enlaces::de_anclas(todas.iter().copied());
    (p.enlaces, p.dominios, p.principal) = (e.enlaces, e.dominios, e.principal.clone());
    let hosts: BTreeSet<String> = todas.iter().map(|a| a.dominio.clone()).collect();
    let lista = |v: &BTreeSet<String>| v.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
    let mut sumar = |puntos: i32, motivo: String| {
        p.puntos += puntos;
        p.motivos.push(motivo);
    };

    // --- a qué enlaza
    let mut comerciales: Vec<String> = Vec::new();
    for a in &todas {
        if COMUNES.contains(&a.dominio.as_str()) {
            continue;
        }
        // una palabra fuerte (casino, viagra...) basta; de las flojas (comprar, precio...) hacen
        // falta dos: «comprar el libro» no es spam, «comprar seguros baratos» sí
        let en_texto = comerciales_en(&a.texto, true);
        let fuertes = en_texto.iter().filter(|w| !SOLO_EN_ENLACES.contains(&w.as_str())).count();
        let que = if (fuertes >= 1 || en_texto.len() >= 2) && a.texto.chars().count() <= 60 {
            format!("{} («{}»)", a.dominio, a.texto)
        } else if dominio_comercial(&a.dominio) {
            a.dominio.clone()
        } else {
            continue;
        };
        if !comerciales.contains(&que) {
            comerciales.push(que);
        }
    }
    if !comerciales.is_empty() {
        sumar(3, format!("Enlaces a sitios comerciales: {}", comerciales.iter().take(3).cloned().collect::<Vec<_>>().join(", ")));
    }

    let candidatos: Vec<String> = [&d.nombre, &d.usuario, &d.titulo, &d.nombre_usuario].iter().map(|s| alnum(s)).filter(|s| s.len() >= 5).collect();
    let coincide = |h: &str| {
        let etiqueta = alnum(h.split('.').next().unwrap_or(""));
        etiqueta.len() >= 5 && candidatos.iter().any(|c| *c == etiqueta || c.contains(&etiqueta) || etiqueta.contains(c.as_str()))
    };
    if let Some(h) = hosts.iter().find(|h| coincide(h)) {
        sumar(3, format!("El nombre coincide con el dominio enlazado ({h})"));
    }

    // --- cómo enlaza
    let mut repetidas: std::collections::BTreeMap<(String, String), BTreeSet<usize>> = Default::default();
    for (i, v) in por_entrada.iter().enumerate() {
        for a in v.iter().filter(|a| es_palabra_clave(a) && !COMUNES.contains(&a.dominio.as_str())) {
            repetidas.entry((a.texto.clone(), a.dominio.clone())).or_default().insert(i);
        }
    }
    let repetida = repetidas.iter().filter(|(_, e)| e.len() >= 2).max_by_key(|(_, e)| e.len());
    if let Some(((texto, dom), en)) = repetida {
        sumar(2, format!("El mismo texto de enlace en {} entradas: «{texto}» → {dom}", en.len()));
    }
    if e.concentrado() {
        let (dom, veces) = e.principal.clone().unwrap_or_default();
        let con_clave = todas.iter().any(|a| a.dominio == dom && es_palabra_clave(a));
        if dominio_comercial(&dom) || con_clave || coincide(&dom) {
            let que = if veces == e.enlaces { format!("Los {} enlaces van a {dom}", e.enlaces) } else { format!("{veces} de {} enlaces van a {dom}", e.enlaces) };
            sumar(2, format!("{que}{}", if con_clave { ", con palabras clave" } else { "" }));
        }
    }
    if n >= 2 && por_entrada.iter().all(|v| v.iter().any(|a| a.al_principio && !COMUNES.contains(&a.dominio.as_str()))) {
        sumar(1, format!("Las {n} entradas llevan un enlace a fuera al principio"));
    }

    // --- contenido
    if (1..=3).contains(&n) && textos.iter().all(|t| t.chars().count() < 800) && !hosts.is_empty() {
        sumar(2, format!("{n} entrada{} corta{} con enlaces a fuera ({})", s(n), s(n), lista(&hosts)));
    }
    let todo = format!("{} {} {}", d.titulo, d.nombre, textos.join(" ")).to_lowercase();
    let mut anuncio: BTreeSet<String> = FRASES.iter().filter(|f| todo.contains(*f)).map(|f| f.to_string()).collect();
    for (t, _, _) in &d.entradas {
        let t = texto_plano(t);
        if t.to_lowercase().starts_with("about ") {
            anuncio.insert(format!("«{}»", t.chars().take(40).collect::<String>()));
            break;
        }
    }
    let sueltas: BTreeSet<String> = comerciales_en(&todo, false).into_iter().collect();
    if !anuncio.is_empty() {
        let v: Vec<String> = anuncio.iter().chain(sueltas.iter()).take(5).cloned().collect();
        sumar(2, format!("Texto de anuncio: {}", v.join(", ")));
    } else if !sueltas.is_empty() {
        sumar(1, format!("Palabras comerciales: {}", sueltas.iter().take(5).cloned().collect::<Vec<_>>().join(", ")));
    }
    let pal = palabras(&todo);
    let en = pal.iter().filter(|w| INGLES.contains(&w.as_str())).count();
    let es = pal.iter().filter(|w| ESPANOL.contains(&w.as_str())).count();
    if en >= 5 && en > es * 2 {
        sumar(1, "Escrito en inglés".into());
    }

    // --- ritmo: solo si escribió después de darse de alta (los blogs importados tienen entradas
    // de antes del alta de su cuenta en zonalibre)
    let fechas: Vec<chrono::NaiveDateTime> = d.entradas.iter().filter_map(|e| e.2).collect();
    if let (Some(alta), Some(&primera), Some(&ultima)) = (d.alta_usuario, fechas.iter().min(), fechas.iter().max()) {
        let min = (primera - alta).num_minutes();
        if min >= 0 {
            if min < 60 {
                sumar(1, format!("Alta de la cuenta y primera entrada en {min} min"));
            }
            let primer_dia = fechas.iter().filter(|f| (**f - primera).num_hours() < 24).count();
            if min < 30 * 24 * 60 && primer_dia >= 3 {
                let callado = (d.ahora - ultima).num_days() >= 14;
                sumar(if callado { 3 } else { 2 }, format!("{primer_dia} entradas en sus primeras 24 h{}", if callado { " y luego nada" } else { "" }));
            }
            if (d.ahora - alta).num_days() < 90 && n >= 3 && d.comentarios == 0 {
                sumar(1, format!("{n} entradas y ni un comentario"));
            }
        }
    }

    // --- alta
    let dominio_email = d.email.rsplit('@').next().unwrap_or("").to_ascii_lowercase();
    if d.email.contains('@') && DESECHABLES.contains(&dominio_email.as_str()) {
        sumar(2, format!("Email de usar y tirar ({dominio_email})"));
    }
    if d.misma_ip > 0 {
        sumar(if d.misma_ip >= 3 { 2 } else { 1 }, format!("{} cuenta{} más dada{} de alta desde la misma IP", d.misma_ip, s(d.misma_ip as usize), s(d.misma_ip as usize)));
    }
    p
}

/// Entradas que se miran de cada blog (las últimas publicadas)
pub const ENTRADAS_MIRADAS: i64 = 50;

pub async fn datos(db: &Db, blog_id: i64) -> Result<Option<Datos>> {
    let Some((nombre, titulo)): Option<(String, String)> = sqlx::query_as("SELECT name, title FROM blogs WHERE id = ?").bind(blog_id).fetch_optional(db).await? else {
        return Ok(None);
    };
    let dueno: Option<(i64, String, String, String, chrono::NaiveDateTime)> = sqlx::query_as(
        "SELECT u.id, u.username, u.display_name, u.email, u.created_at FROM blog_members m JOIN users u ON u.id = m.user_id
         WHERE m.blog_id = ? AND m.role = 'owner' ORDER BY u.id LIMIT 1",
    )
    .bind(blog_id)
    .fetch_optional(db)
    .await?;
    let mut entradas: Vec<(String, String, Option<chrono::NaiveDateTime>)> = sqlx::query_as(
        "SELECT title, CONCAT(body_html, COALESCE(body_more_html, '')), published_at FROM posts
         WHERE blog_id = ? AND status = 'published' ORDER BY published_at DESC, id DESC LIMIT ?",
    )
    .bind(blog_id)
    .bind(ENTRADAS_MIRADAS)
    .fetch_all(db)
    .await?;
    entradas.reverse();
    let comentarios: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM comments c JOIN posts p ON p.id = c.post_id WHERE p.blog_id = ? AND c.status = 'approved'")
        .bind(blog_id)
        .fetch_one(db)
        .await?;
    let misma_ip: i64 = match &dueno {
        Some((uid, ..)) => sqlx::query_scalar(
            "SELECT COUNT(DISTINCT e2.user_id) FROM events e1 JOIN events e2 ON e2.ip_hash = e1.ip_hash AND e2.kind = 'registro' AND e2.user_id <> e1.user_id
             WHERE e1.kind = 'registro' AND e1.user_id = ? AND e1.ip_hash IS NOT NULL",
        )
        .bind(uid)
        .fetch_one(db)
        .await?,
        None => 0,
    };
    let (usuario, nombre_usuario, email, alta) = dueno.map(|(_, a, b, c, d)| (a, b, c, Some(d))).unwrap_or_default();
    Ok(Some(Datos { nombre, titulo, usuario, nombre_usuario, alta_usuario: alta, email, misma_ip, comentarios, entradas, ahora: db::now() }))
}

pub async fn puntuar(cfg: &Config, db: &Db, blog_id: i64) -> Result<Puntos> {
    Ok(datos(db, blog_id).await?.map(|d| puntuar_datos(&d, &cfg.base_domain)).unwrap_or_default())
}

/// Un blog en cuarentena, para el monitor
#[derive(Serialize)]
pub struct Ficha {
    pub nombre: String,
    pub titulo: String,
    pub url: String,
    pub dueno: String,
    pub creado: String,
    pub entradas: i64,
    pub puntos: i32,
    pub motivos: Vec<String>,
    pub sospechoso: bool,
    pub enlaces: usize,
    pub dominios: usize,
    /// dominio al que más enlaza, veces y % del total
    pub principal: Option<(String, usize, usize)>,
}

/// Todos los blogs en cuarentena, los más sospechosos primero
pub async fn en_cuarentena_todos(cfg: &Config, db: &Db) -> Result<Vec<Ficha>> {
    let filas: Vec<(i64, String, String, chrono::NaiveDateTime, Option<String>, i64)> = sqlx::query_as(
        "SELECT b.id, b.name, b.title, b.created_at,
                (SELECT u.username FROM blog_members m JOIN users u ON u.id = m.user_id WHERE m.blog_id = b.id AND m.role = 'owner' ORDER BY u.id LIMIT 1),
                (SELECT COUNT(*) FROM posts p WHERE p.blog_id = b.id AND p.status = 'published')
         FROM blogs b WHERE b.cuarentena = 1 ORDER BY b.id DESC LIMIT 300",
    )
    .fetch_all(db)
    .await?;
    let mut out = Vec::new();
    for (id, nombre, titulo, creado, dueno, entradas) in filas {
        let p = puntuar(cfg, db, id).await?;
        out.push(Ficha {
            url: cfg.blog_url(&nombre),
            titulo: crate::render::sin_etiquetas(&titulo),
            nombre,
            dueno: dueno.unwrap_or_default(),
            creado: creado.format("%d/%m/%Y %H:%M").to_string(),
            entradas,
            sospechoso: p.puntos >= UMBRAL,
            enlaces: p.enlaces,
            dominios: p.dominios,
            principal: p.principal.as_ref().map(|(d, n)| (d.clone(), *n, n * 100 / p.enlaces.max(1))),
            puntos: p.puntos,
            motivos: p.motivos,
        });
    }
    out.sort_by(|a, b| b.puntos.cmp(&a.puntos));
    Ok(out)
}

// ------------------------------------------------------------ aprobar

/// Saca un blog de la cuarentena y lo regenera (con la portada). `admin`: quién lo aprobó (None: solo).
pub async fn aprobar(cfg: &Config, db: &Db, blog_id: i64, admin: Option<i64>) -> Result<bool> {
    let r = sqlx::query("UPDATE blogs SET cuarentena = 0 WHERE id = ? AND cuarentena = 1").bind(blog_id).execute(db).await?;
    if r.rows_affected() == 0 {
        return Ok(false);
    }
    crate::generator::build_blog(cfg, db, blog_id).await?;
    let detalle = if admin.is_some() { "aprobado a mano" } else { "aprobado solo (días y entradas)" };
    crate::actividad::registrar(db, "blog_aprobado", admin, Some(blog_id), detalle).await;
    Ok(true)
}

/// Cada media hora: aprueba los blogs en cuarentena que ya cumplen (DIAS y ENTRADAS) y no son sospechosos.
pub fn arrancar(cfg: std::sync::Arc<Config>, db: Db) {
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(120)).await;
        loop {
            if let Err(e) = aprobar_los_que_cumplen(&cfg, &db).await {
                tracing::warn!("cuarentena: {e:#}");
            }
            tokio::time::sleep(std::time::Duration::from_secs(1800)).await;
        }
    });
}

pub async fn aprobar_los_que_cumplen(cfg: &Config, db: &Db) -> Result<usize> {
    let ahora = db::now();
    let ids: Vec<i64> = sqlx::query_scalar(
        "SELECT b.id FROM blogs b WHERE b.cuarentena = 1 AND b.created_at <= ?
           AND (SELECT COUNT(*) FROM posts p WHERE p.blog_id = b.id AND p.status = 'published' AND p.published_at <= ?) >= ?",
    )
    .bind(ahora - chrono::Duration::days(DIAS))
    .bind(ahora)
    .bind(ENTRADAS)
    .fetch_all(db)
    .await?;
    let mut n = 0;
    for id in ids {
        if puntuar(cfg, db, id).await?.puntos < UMBRAL && aprobar(cfg, db, id, None).await? {
            n += 1;
        }
    }
    Ok(n)
}

// ------------------------------------------------------------ borrar como spam

/// Carpeta donde el programa deja la copia de lo que borra como spam. No puede escribir en
/// /var/backups/zonalibre-puntuales (es de root); el cron deploy/cron-zonalibre-copias-spam las
/// mueve allí y claudiobox las recoge como las demás copias puntuales.
pub fn carpeta_copias(cfg: &Config) -> PathBuf {
    cfg.data_dir.join("copias").join("spam")
}

/// Filas de una tabla como JSON (todas sus columnas). `donde` lo escribe este fichero, nunca viene de fuera.
async fn volcar(db: &Db, tabla: &str, donde: &str) -> Result<Vec<serde_json::Value>> {
    let cols: Vec<String> = sqlx::query_scalar(
        "SELECT CAST(COLUMN_NAME AS CHAR) FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ? ORDER BY ORDINAL_POSITION",
    )
    .bind(tabla)
    .fetch_all(db)
    .await?;
    if cols.is_empty() || !cols.iter().all(|c| c.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')) {
        return Ok(Vec::new());
    }
    let obj = cols.iter().map(|c| format!("'{c}', `{c}`")).collect::<Vec<_>>().join(", ");
    let filas: Vec<String> =
        sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT CAST(JSON_OBJECT({obj}) AS CHAR CHARACTER SET utf8mb4) FROM `{tabla}` WHERE {donde}")))
            .fetch_all(db)
            .await?;
    Ok(filas.iter().filter_map(|f| serde_json::from_str(f).ok()).collect())
}

fn lista_ids(ids: &[i64]) -> String {
    if ids.is_empty() { "NULL".into() } else { ids.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",") }
}

/// Copia JSON del blog (blog, entradas, comentarios, miembros, cuentas de sus dueños...). Devuelve la ruta.
async fn copia(cfg: &Config, db: &Db, blog: &db::Blog, duenos: &[i64]) -> Result<PathBuf> {
    let posts: Vec<i64> = sqlx::query_scalar("SELECT id FROM posts WHERE blog_id = ?").bind(blog.id).fetch_all(db).await?;
    let (b, p, u) = (blog.id, lista_ids(&posts), lista_ids(duenos));
    let mut todo = serde_json::Map::new();
    let partes: Vec<(&str, String)> = vec![
        ("blogs", format!("id = {b}")),
        ("blog_members", format!("blog_id = {b}")),
        ("posts", format!("blog_id = {b}")),
        ("comments", format!("post_id IN ({p})")),
        ("categories", format!("blog_id = {b}")),
        ("post_categories", format!("post_id IN ({p})")),
        ("media", format!("blog_id = {b}")),
        ("api_tokens", format!("blog_id = {b}")),
        ("users", format!("id IN ({u})")),
        ("events", format!("blog_id = {b} OR user_id IN ({u})")),
    ];
    for (tabla, donde) in partes {
        match volcar(db, tabla, &donde).await {
            Ok(filas) => {
                todo.insert(tabla.to_string(), serde_json::Value::Array(filas));
            }
            Err(e) => tracing::warn!("copia de spam: no se pudo volcar {tabla}: {e:#}"),
        }
    }
    let dir = carpeta_copias(cfg);
    std::fs::create_dir_all(&dir).with_context(|| format!("no se puede crear {}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    let f = dir.join(format!("zonalibre-spam-{}-{}.json", blog.name, chrono::Utc::now().format("%Y%m%d-%H%M%S")));
    let tmp = f.with_extension("json.parcial");
    std::fs::write(&tmp, serde_json::to_vec_pretty(&serde_json::Value::Object(todo))?)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    }
    std::fs::rename(&tmp, &f)?;
    Ok(f)
}

/// Lo que se hizo al borrar como spam (para el aviso en el monitor)
pub struct Borrado {
    pub copia: PathBuf,
    pub desactivados: Vec<String>,
}

/// «Borrar como spam»: lo mismo que se hizo a mano con qbitsenergy.
/// 1. copia del blog (ver `copia`); 2. DELETE FROM blogs (en cascada); 3. desactiva a sus dueños si
/// no están en ningún otro blog (nunca a un admin); 4. borra sus sesiones y tokens y veta su email;
/// 5. borra la carpeta del blog; 6. regenera la portada; 7. lo apunta en la actividad.
pub async fn borrar_como_spam(cfg: &Config, db: &Db, blog: &db::Blog, admin_id: i64) -> Result<Borrado> {
    let duenos: Vec<(i64, String, String, bool)> = sqlx::query_as(
        "SELECT u.id, u.username, u.email, u.is_admin FROM blog_members m JOIN users u ON u.id = m.user_id WHERE m.blog_id = ? AND m.role = 'owner'",
    )
    .bind(blog.id)
    .fetch_all(db)
    .await?;
    let ids: Vec<i64> = duenos.iter().map(|d| d.0).collect();
    let copia = copia(cfg, db, blog, &ids).await?;
    let legacy: Option<i64> = sqlx::query_scalar("SELECT legacy_mt_id FROM blogs WHERE id = ?").bind(blog.id).fetch_one(db).await?;

    let mut desactivados = Vec::new();
    let mut tx = db.begin().await?;
    sqlx::query("DELETE FROM blogs WHERE id = ?").bind(blog.id).execute(&mut *tx).await?;
    for (uid, usuario, email, es_admin) in &duenos {
        let otros: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM blog_members WHERE user_id = ?").bind(uid).fetch_one(&mut *tx).await?;
        if *es_admin || otros > 0 {
            continue;
        }
        sqlx::query("UPDATE users SET disabled = 1 WHERE id = ?").bind(uid).execute(&mut *tx).await?;
        for t in ["sessions", "email_tokens", "api_tokens", "oauth_codes"] {
            sqlx::query(sqlx::AssertSqlSafe(format!("DELETE FROM {t} WHERE user_id = ?"))).bind(uid).execute(&mut *tx).await?;
        }
        sqlx::query("INSERT IGNORE INTO emails_vetados (email, motivo) VALUES (?, ?)")
            .bind(crate::antispam::email_normalizado(email))
            .bind(format!("spam: blog {}", blog.name))
            .execute(&mut *tx)
            .await?;
        desactivados.push(usuario.clone());
    }
    tx.commit().await?;

    crate::generator::remove_blog_dir(cfg, &blog.name, legacy.is_some())?;
    if let Err(e) = crate::portada::generar(cfg, db).await {
        tracing::warn!("no se pudo generar la portada: {e:#}");
    }
    let nombre_copia = copia.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let detalle = format!(
        "{} · cuenta desactivada: {} · copia: {nombre_copia}",
        blog.name,
        if desactivados.is_empty() { "ninguna".into() } else { desactivados.join(", ") }
    );
    crate::actividad::registrar(db, "blog_spam", Some(admin_id), None, &detalle).await;
    Ok(Borrado { copia, desactivados })
}

/// ¿Email vetado (de una cuenta borrada como spam)?
pub async fn email_vetado(db: &Db, email: &str) -> Result<bool> {
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM emails_vetados WHERE email = ?").bind(crate::antispam::email_normalizado(email)).fetch_one(db).await?;
    Ok(n > 0)
}

/// Direcciones de quien ha comentado en un blog (para ponerles nofollow ugc en las plantillas de
/// Movable Type, que pueden enlazarlas con <$MTCommentURL$> sin rel)
pub async fn urls_de_comentarios(db: &Db, blog_id: i64) -> Result<HashSet<String>> {
    let v: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT c.author_url FROM comments c JOIN posts p ON p.id = c.post_id WHERE p.blog_id = ? AND c.status = 'approved' AND c.author_url <> ''",
    )
    .bind(blog_id)
    .fetch_all(db)
    .await?;
    Ok(v.into_iter().map(|u| u.trim().to_string()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn t(h: u32, m: u32) -> chrono::NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 12, 2).unwrap().and_hms_opt(h, m, 0).unwrap()
    }

    #[test]
    fn noindex_y_nofollow() {
        let h = r#"<html><head><title>x</title></head><body><a href="https://qbits.example/x">a</a> <a href="/2026/12/x.html">b</a> <a href="https://otro.zonalibre.org/">c</a> <A HREF='http://spam.example' rel="me">d</A></body></html>"#;
        let f = filtrar_html(h, "zonalibre.org");
        assert!(f.starts_with("<html><head>\n<meta name=\"robots\" content=\"noindex\"><title>"));
        assert!(f.contains(r#"<a rel="nofollow ugc noopener" href="https://qbits.example/x">a</a>"#));
        assert!(f.contains(r#"<a href="/2026/12/x.html">b</a>"#));
        assert!(f.contains(r#"<a href="https://otro.zonalibre.org/">c</a>"#));
        assert!(f.contains(r#"<A rel="nofollow ugc noopener" HREF='http://spam.example'>d</A>"#));
        // dos veces da lo mismo
        assert_eq!(filtrar_html(&f, "zonalibre.org"), f);
        assert!(!es_externo("http://prueba.localhost:8080/x", "localhost:8080"));
        assert!(es_externo("//evil.com/x", "zonalibre.org"));
    }

    fn datos(nombre: &str, titulo: &str, usuario: &str, entradas: Vec<(&str, &str, chrono::NaiveDateTime)>) -> Datos {
        Datos {
            nombre: nombre.into(),
            titulo: titulo.into(),
            usuario: usuario.into(),
            nombre_usuario: titulo.into(),
            alta_usuario: Some(t(10, 0)),
            email: format!("{usuario}@gmail.com"),
            misma_ip: 0,
            comentarios: 0,
            entradas: entradas.into_iter().map(|(a, b, c)| (a.to_string(), b.to_string(), Some(c))).collect(),
            ahora: t(23, 0),
        }
    }

    #[test]
    fn qbitsenergy_es_sospechoso() {
        let mut d = datos("qbitsenergy", "Qbits Energy", "qbitsenergy", vec![(
            "About Qbits Energy",
            r#"<p>Qbits Energy is a leading provider of solar solutions. We offer the best energy storage for your home and business. Visit our <a href="https://www.qbitsenergy.com/">website</a> to learn more.</p>"#,
            t(11, 4),
        )]);
        d.alta_usuario = Some(t(10, 45));
        let p = puntuar_datos(&d, "zonalibre.org");
        assert!(p.puntos >= UMBRAL, "{p:?}");
        assert!(p.motivos.iter().any(|m| m.contains("qbitsenergy.com")));
        assert!(p.motivos.iter().any(|m| m.contains("19 min")));
    }

    #[test]
    fn un_blog_de_verdad_no_es_sospechoso() {
        // alguien que se da de alta y escribe enseguida una entrada corta con un enlace
        let d = datos("diariodeana", "El diario de Ana", "ana", vec![(
            "Hola de nuevo",
            r#"<p>Vuelvo a escribir en zonalibre después de muchos años. Os dejo <a href="https://www.youtube.com/watch?v=x">esta canción</a> que me acompaña.</p>"#,
            t(10, 10),
        )]);
        let p = puntuar_datos(&d, "zonalibre.org");
        assert!(p.puntos < UMBRAL, "{p:?}");
    }

    #[test]
    fn blog_personal_que_enlaza_a_su_web_no_es_spam() {
        // fotógrafo que enlaza siempre su web y habla de bitcoin: enlaces a fuera, todos al mismo
        // sitio, pero ni comercial ni con palabras clave
        let largo = "Hoy he salido a hacer fotos por el puerto con la luz de la mañana y me he encontrado con los pescadores de siempre. ".repeat(8);
        let e1 = format!(r#"<p>{largo} Las tenéis en <a href="https://luisfoto.example/puerto">mi web</a>. Lo pagué con bitcoin.</p>"#);
        let e2 = format!(r#"<p>{largo} Más en <a href="https://luisfoto.example/">luisfoto.example</a> y <a href="https://luisfoto.example/b">aquí</a>.</p>"#);
        let mut d = datos("cuadernodeluis", "Cuaderno de Luis", "luis", vec![("Puerto", &e1, t(12, 0)), ("Mañana", &e2, t(12, 0) + chrono::Duration::days(3))]);
        d.alta_usuario = Some(t(10, 0) - chrono::Duration::days(400));
        d.comentarios = 4;
        let p = puntuar_datos(&d, "zonalibre.org");
        assert_eq!((p.enlaces, p.dominios), (3, 1));
        assert!(p.puntos < VIGILAR_TEST, "{p:?}");
    }
    const VIGILAR_TEST: i32 = 2;

    #[test]
    fn palabras_clave_repetidas_y_rafaga() {
        // cuenta nueva: tres entradas en una tarde, cada una con «reformas integrales madrid» al
        // principio, todas a la misma web, y luego nada
        let cuerpo = |x: &str| format!(r#"<p>Si buscas <a href="https://www.obrasgarcia.example/">reformas integrales madrid</a> te contamos {x}. Una casa bonita necesita una buena cocina y un buen baño, y eso es lo que hacemos cada día con mucho cariño y profesionalidad.</p>"#);
        let (a, b, c) = (cuerpo("cómo elegir azulejos"), cuerpo("cuánto cuesta una cocina"), cuerpo("qué baño te conviene"));
        let mut d = datos("micasabonita", "Mi casa bonita", "casabonita", vec![("Azulejos", &a, t(12, 0)), ("Cocinas", &b, t(13, 0)), ("Baños", &c, t(14, 0))]);
        d.ahora = t(14, 0) + chrono::Duration::days(20);
        let p = puntuar_datos(&d, "zonalibre.org");
        let tiene = |s: &str| p.motivos.iter().any(|m| m.contains(s));
        // «reformas» sola es floja: no es enlace comercial, pero todo lo demás lo delata
        assert!(!tiene("comerciales"), "{p:?}");
        assert!(tiene("El mismo texto de enlace en 3 entradas"), "{p:?}");
        assert!(tiene("Los 3 enlaces van a obrasgarcia.example, con palabras clave"), "{p:?}");
        assert!(tiene("al principio"), "{p:?}");
        assert!(tiene("3 entradas en sus primeras 24 h y luego nada"), "{p:?}");
        assert!(tiene("ni un comentario"), "{p:?}");
        assert!(p.puntos >= UMBRAL + 3, "{p:?}");
    }

    #[test]
    fn dominio_comercial_y_alta() {
        let mut d = datos("notas", "Notas", "pepe", vec![("Hola", r#"<p>Mirad <a href="https://mejorcasinoonline.example/">esto</a>.</p>"#, t(12, 0))]);
        d.email = "x@yopmail.com".into();
        d.misma_ip = 3;
        let p = puntuar_datos(&d, "zonalibre.org");
        let tiene = |s: &str| p.motivos.iter().any(|m| m.contains(s));
        assert!(tiene("Enlaces a sitios comerciales: mejorcasinoonline.example"), "{p:?}");
        assert!(tiene("Email de usar y tirar (yopmail.com)"), "{p:?}");
        assert!(tiene("3 cuentas más dadas de alta desde la misma IP"), "{p:?}");
        // «comprar el libro» no es comercial; «comprar seguros baratos», sí
        let d = datos("lecturas", "Lecturas", "pepa", vec![("Libro", r#"<p><a href="https://www.amazon.es/x">comprar el libro</a></p>"#, t(12, 0))]);
        assert!(!puntuar_datos(&d, "zonalibre.org").motivos.iter().any(|m| m.contains("comerciales")));
        let d = datos("lecturas", "Lecturas", "pepa", vec![("Libro", r#"<p><a href="https://seguros.example/x">comprar seguros baratos</a></p>"#, t(12, 0))]);
        assert!(puntuar_datos(&d, "zonalibre.org").motivos.iter().any(|m| m.contains("seguros.example («comprar seguros baratos»)")));
    }

    #[test]
    fn blog_importado_sin_ritmo() {
        // entradas de 2004 importadas: la cuenta es de 2026, no cuentan alta ni ráfaga
        let viejo = NaiveDate::from_ymd_opt(2004, 3, 1).unwrap().and_hms_opt(10, 0, 0).unwrap();
        let d = datos("viejo", "Blog viejo", "viejo", vec![("a", "<p>uno</p>", viejo), ("b", "<p>dos</p>", viejo), ("c", "<p>tres</p>", viejo)]);
        let p = puntuar_datos(&d, "zonalibre.org");
        assert_eq!(p.puntos, 0, "{p:?}");
        assert_eq!(dominio_base("www.algo.co.uk"), "algo.co.uk");
        assert_eq!(dominio_base("tienda.ejemplo.com.es:8080"), "ejemplo.com.es");
    }

    #[test]
    fn nofollow_de_comentarios() {
        let urls: HashSet<String> = ["https://comenta.example/".to_string()].into();
        let h = r#"<a href="https://comenta.example/">Pepe</a> <a href="https://amigo.example/">blogroll</a>"#;
        let f = con_nofollow(h, |u| urls.contains(u.trim()));
        assert_eq!(f, r#"<a rel="nofollow ugc noopener" href="https://comenta.example/">Pepe</a> <a href="https://amigo.example/">blogroll</a>"#);
    }
}
