//! Trae a la galería de cada blog los ficheros que sus entradas y su aspecto cargan de los
//! directorios personales antiguos (`https://www.zonalibre.org/~usuario/…`, que Apache sirve
//! desde `<home>/<usuario>/public_html`). Así todo lo de un blog queda dentro de su carpeta.
//!
//! Los ficheros se copian (el original no se toca): las fotos pasan por la subida normal
//! (`guardar_en`: se recodifican y entran en la galería con sus medidas), los vídeos que se ven en
//! el navegador se copian tal cual con su póster, y el resto (avi, swf, mp3, zip…) se copia tal
//! cual a `imagenes/…` sin entrar en la galería. Las URLs se reescriben en las entradas
//! (texto y HTML), en las plantillas propias y en los ajustes del blog. Lo que no existe en disco,
//! las páginas (php, html, carpetas) y lo excluido se quedan como están y se informan.
//!
//! Con `Modo::Blogs` hace lo mismo con las copias de los blogs antiguos de Movable Type
//! (`https://www.zonalibre.org/blog/<carpeta>/…`, buscadas en las raíces que se den).
//! Con `alias` se puede decir dónde está ahora lo de un usuario o carpeta (`usuario[/prefijo]`):
//! p. ej. `superpastorman` → `/opt/zonalibre/home/rogeman/downloads/wayas`.

use crate::config::Config;
use crate::db::{self, Db};
use anyhow::{Context, Result};
use regex::Regex;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

/// Tamaño máximo de un fichero que se copia tal cual (vídeos, etc.)
const MAX_TAL_CUAL: u64 = 300 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Modo {
    /// https://www.zonalibre.org/~usuario/…
    Home,
    /// https://www.zonalibre.org/blog/<carpeta>/…
    Blogs,
}

pub struct Opts {
    pub modo: Modo,
    /// Dónde buscar: la carpeta de los directorios personales (/opt/zonalibre/home) o las de los
    /// blogs antiguos (/opt/zonalibre/produccion/www/html/blog, …), por orden
    pub raices: Vec<PathBuf>,
    /// (usuario o carpeta[/prefijo], dónde está ahora)
    pub alias: Vec<(String, PathBuf)>,
    /// Solo este blog
    pub blog: Option<String>,
    /// Rutas que no se traen (usuario/carpeta/…), p. ej. rogeman/tele/
    pub excluir: Vec<String>,
    /// Solo contar, sin escribir nada
    pub prueba: bool,
}

/// Una referencia a /~usuario/ que se queda como está
#[derive(Debug, Clone)]
pub struct Pendiente {
    pub blog: String,
    /// "entrada 123", "plantilla 45", "ajustes"
    pub donde: String,
    pub url: String,
    /// "no existe", "página", "excluido", "no se pudo copiar: …"
    pub motivo: String,
}

#[derive(Default)]
pub struct Informe {
    /// ficheros copiados, por blog
    pub copiados: BTreeMap<String, usize>,
    pub entradas: usize,
    pub plantillas: usize,
    pub ajustes: usize,
    pub pendientes: Vec<Pendiente>,
    /// blogs cambiados (para regenerarlos)
    pub blogs: Vec<String>,
}

#[derive(Debug, PartialEq)]
pub struct Ref {
    /// la URL tal como está en el texto
    pub url: String,
    pub usuario: String,
    /// la ruta dentro de public_html, tal como está (sin decodificar)
    pub ruta: String,
}

fn rx(modo: Modo) -> &'static Regex {
    static H: OnceLock<Regex> = OnceLock::new();
    static B: OnceLock<Regex> = OnceLock::new();
    match modo {
        Modo::Home => H.get_or_init(|| Regex::new(r#"(?i)(?:https?:)?//(?:www\.)?zonalibre\.org/(?:~|%7e)([a-z0-9_.-]+)(/[^"'\s<>\]\\]*)?"#).unwrap()),
        Modo::Blogs => B.get_or_init(|| Regex::new(r#"(?i)(?:https?:)?//(?:www\.)?zonalibre\.org/blog/([a-z0-9_.-]+)(/[^"'\s<>\]\\]*)?"#).unwrap()),
    }
}

/// Lo que se busca en la base para encontrar candidatas (LIKE)
fn patron(modo: Modo) -> &'static str {
    match modo {
        Modo::Home => "%/~%",
        Modo::Blogs => "%zonalibre.org/blog/%",
    }
}

/// Dónde está cada referencia en el texto: (inicio, fin, usuario, inicio de la ruta).
/// Los paréntesis de más del final no son de la URL (url(...) en CSS), los de dentro sí
/// («Picture 15 (1).jpg»).
fn spans(modo: Modo, texto: &str) -> Vec<(usize, usize, String, usize)> {
    rx(modo).captures_iter(texto)
        .map(|c| {
            let m = c.get(0).unwrap();
            let mut fin = m.end();
            let abre = |t: &str| t.matches('(').count();
            let cierra = |t: &str| t.matches(')').count();
            while texto[m.start()..fin].ends_with(')') && cierra(&texto[m.start()..fin]) > abre(&texto[m.start()..fin]) {
                fin -= 1;
            }
            // entre comillas, hasta la comilla de cierre (nombres con espacios: «17 dibujo.jpg»)
            if let Some(q @ ('"' | '\'')) = texto[..m.start()].chars().last() {
                if let Some(k) = texto[m.end()..].find(q) {
                    let resto = &texto[m.end()..m.end() + k];
                    if !resto.contains(['<', '>', '\n', '\\', '"', '\'']) && resto.len() < 200 {
                        fin = m.end() + k;
                    }
                }
            }
            let ini_ruta = c.get(2).map(|g| g.start()).unwrap_or(fin).min(fin);
            (m.start(), fin, c[1].to_string(), ini_ruta)
        })
        .collect()
}

/// Las referencias a /~usuario/ de zonalibre que hay en un texto (HTML, CSS o JSON de ajustes).
pub fn referencias(modo: Modo, texto: &str) -> Vec<Ref> {
    spans(modo, texto)
        .into_iter()
        .map(|(a, b, usuario, r)| Ref { url: texto[a..b].to_string(), usuario, ruta: texto[r..b].trim_start_matches('/').to_string() })
        .collect()
}

fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Formas en que puede estar escrito el nombre del fichero en disco: tal cual, decodificado una
/// vez y dos (hay URLs con %2520), con &amp; como &. Sin fragmento.
pub fn candidatas(ruta: &str) -> Vec<String> {
    let r = ruta.split('#').next().unwrap_or("").replace("&amp;", "&");
    let una = pct_decode(&r);
    let dos = pct_decode(&una);
    let mut v = vec![una, r, dos];
    v.dedup();
    v
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Clase {
    /// jpg, png, gif, webp: a la galería por la subida normal
    Foto,
    /// mp4, mov…: tal cual, a la galería, con póster
    Video,
    /// avi, swf, mp3, zip, pdf…: tal cual, sin galería
    Otro,
    /// php, html, carpetas, con ?: no se traen
    Pagina,
}

pub fn clase(ruta: &str) -> Clase {
    if ruta.contains('?') || ruta.is_empty() || ruta.ends_with('/') {
        return Clase::Pagina;
    }
    let nombre = ruta.rsplit('/').next().unwrap_or(ruta);
    let ext = nombre.rsplit_once('.').map(|x| x.1.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "jpg" | "jpeg" | "png" | "gif" | "webp" => Clase::Foto,
        "mp4" | "m4v" | "webm" | "mov" | "ogv" => Clase::Video,
        "avi" | "mpg" | "mpeg" | "wmv" | "swf" | "mp3" | "wav" | "ogg" | "mid" | "zip" | "pdf" | "txt" => Clase::Otro,
        _ => Clase::Pagina,
    }
}

/// El fichero en disco al que apunta una referencia, si existe y está dentro de su carpeta
/// (public_html del usuario, la carpeta del blog antiguo o la del alias).
fn fichero(o: &Opts, r: &Ref) -> Option<PathBuf> {
    // (carpeta, ruta dentro de ella)
    let mut sitios: Vec<(PathBuf, String)> = Vec::new();
    for (clave, dir) in &o.alias {
        let (u, pre) = clave.split_once('/').unwrap_or((clave, ""));
        if u != r.usuario {
            continue;
        }
        let dec = pct_decode(&r.ruta);
        if pre.is_empty() {
            sitios.push((dir.clone(), r.ruta.clone()));
        } else if let Some(resto) = dec.strip_prefix(&format!("{pre}/")) {
            sitios.push((dir.clone(), resto.to_string()));
        }
    }
    for raiz in &o.raices {
        let d = match o.modo {
            Modo::Home => raiz.join(&r.usuario).join("public_html"),
            Modo::Blogs => raiz.join(&r.usuario),
        };
        sitios.push((d, r.ruta.clone()));
    }
    for (dir, ruta) in sitios {
        let Ok(raiz) = dir.canonicalize() else { continue };
        for c in candidatas(&ruta) {
            if c.split('/').any(|p| p == "..") {
                continue;
            }
            for nombre in [Some(PathBuf::from(&c)), latin1(&c)].into_iter().flatten() {
                if let Ok(p) = raiz.join(&nombre).canonicalize() {
                    if p.starts_with(&raiz) && p.is_file() {
                        return Some(p);
                    }
                }
            }
        }
    }
    None
}

/// El mismo nombre con los bytes en Latin-1 (los ficheros viejos se guardaban así: «caligraf\xEDeme.jpg»)
fn latin1(nombre: &str) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    if nombre.is_ascii() || nombre.chars().any(|c| c as u32 > 0xFF) {
        return None;
    }
    Some(PathBuf::from(std::ffi::OsString::from_vec(nombre.chars().map(|c| c as u8).collect())))
}

/// Cambia en el texto cada URL vieja por la nueva.
pub fn reemplazar(modo: Modo, texto: &str, cambios: &HashMap<String, String>) -> String {
    let mut out = String::with_capacity(texto.len());
    let mut ult = 0;
    for (a, b, _, _) in spans(modo, texto) {
        if let Some(n) = cambios.get(&texto[a..b]) {
            out.push_str(&texto[ult..a]);
            out.push_str(n);
            ult = b;
        }
    }
    out.push_str(&texto[ult..]);
    out
}

fn excluido(o: &Opts, r: &Ref) -> bool {
    let k = format!("{}/{}", r.usuario, pct_decode(&r.ruta));
    o.excluir.iter().any(|e| k.starts_with(e.as_str()))
}

struct Ctx<'a> {
    o: &'a Opts,
    st: crate::web::AppState,
    /// (blog, fichero en disco) -> URL nueva
    hechos: HashMap<(i64, PathBuf), String>,
    inf: Informe,
}

impl Ctx<'_> {
    /// Las URLs nuevas de las referencias de un texto (las que se pueden traer).
    async fn traer(&mut self, blog: &db::Blog, uid: i64, texto: &str, donde: &str, carpeta: &str, post_id: Option<i64>) -> Result<HashMap<String, String>> {
        let mut cambios = HashMap::new();
        for r in referencias(self.o.modo, texto) {
            if cambios.contains_key(&r.url) {
                continue;
            }
            let pend = |motivo: &str| Pendiente { blog: blog.name.clone(), donde: donde.into(), url: r.url.clone(), motivo: motivo.into() };
            if excluido(self.o, &r) {
                self.inf.pendientes.push(pend("excluido"));
                continue;
            }
            let cl = clase(&r.ruta);
            if cl == Clase::Pagina {
                self.inf.pendientes.push(pend("página"));
                continue;
            }
            let Some(f) = fichero(self.o, &r) else {
                self.inf.pendientes.push(pend("no existe"));
                continue;
            };
            let clave = (blog.id, f.clone());
            if let Some(u) = self.hechos.get(&clave) {
                cambios.insert(r.url.clone(), u.clone());
                continue;
            }
            if self.o.prueba {
                let u = format!("(nueva) {}", f.display());
                self.hechos.insert(clave, u.clone());
                *self.inf.copiados.entry(blog.name.clone()).or_default() += 1;
                cambios.insert(r.url.clone(), u);
                continue;
            }
            match copiar(&self.st, blog, uid, &f, cl, carpeta, post_id).await {
                Ok(u) => {
                    self.hechos.insert(clave, u.clone());
                    *self.inf.copiados.entry(blog.name.clone()).or_default() += 1;
                    cambios.insert(r.url.clone(), u);
                }
                Err(e) => self.inf.pendientes.push(pend(&format!("no se pudo copiar: {e:#}"))),
            }
        }
        Ok(cambios)
    }
}

/// Copia un fichero al blog y devuelve su URL nueva.
async fn copiar(st: &crate::web::AppState, blog: &db::Blog, uid: i64, f: &Path, cl: Clase, carpeta: &str, post_id: Option<i64>) -> Result<String> {
    let nombre = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    // las muy alargadas (tiras de 635x5200) quedarían diminutas al reducirlas a 2000: tal cual
    let alargada = cl == Clase::Foto
        && match image::ImageReader::open(f).and_then(|r| r.with_guessed_format()).map(|r| r.into_dimensions()) {
            Ok(Ok((w, h))) => w.max(h) > 2000 && (w.min(h) as u64) * 2000 / (w.max(h) as u64) < 600,
            _ => false,
        };
    if cl == Clase::Foto && !alargada {
        let datos = std::fs::read(f)?;
        let g = match crate::web::images::guardar_en(st, blog, uid, datos, Some(&nombre), carpeta).await? {
            Ok(g) => g,
            Err(e) => anyhow::bail!("{e}"),
        };
        if let Some(p) = post_id {
            sqlx::query("UPDATE media SET post_id = ? WHERE id = ?").bind(p).bind(g.id).execute(&st.db).await?;
        }
        return Ok(g.url);
    }
    let len = std::fs::metadata(f)?.len();
    anyhow::ensure!(len <= MAX_TAL_CUAL, "pasa de {} MB", MAX_TAL_CUAL / 1024 / 1024);
    let ext = nombre.rsplit_once('.').map(|x| x.1.to_ascii_lowercase()).unwrap_or_default();
    let rel = crate::web::images::ruta_libre(st, blog, carpeta, &crate::media::nombre_base(Some(&nombre)), &ext).await?;
    let dest = st.cfg.uploads_dir.join(&blog.name).join(crate::media::safe_rel(&rel)?);
    std::fs::create_dir_all(dest.parent().unwrap())?;
    std::fs::copy(f, &dest)?;
    crate::web::images::enlazar_en_el_sitio(st, blog, &rel, &dest)?;
    if alargada {
        let (w, h) = image::image_dimensions(&dest).unwrap_or((0, 0));
        sqlx::query("INSERT INTO media (blog_id, user_id, post_id, path, width, height, bytes) VALUES (?, ?, ?, ?, ?, ?, ?)")
            .bind(blog.id)
            .bind(uid)
            .bind(post_id)
            .bind(&rel)
            .bind(w as i32)
            .bind(h as i32)
            .bind(len as i64)
            .execute(&st.db)
            .await?;
    }
    if cl == Clase::Video {
        let rp = crate::poster::ruta(&format!("/{rel}"));
        let pfile = st.cfg.uploads_dir.join(&blog.name).join(rp.trim_start_matches('/'));
        let (f2, p2) = (dest.clone(), pfile.clone());
        if let Ok(Ok(_)) = tokio::task::spawn_blocking(move || crate::poster::generar(&f2, &p2)).await {
            let _ = crate::web::images::enlazar_en_el_sitio(st, blog, rp.trim_start_matches('/'), &pfile);
        }
        sqlx::query("INSERT INTO media (blog_id, user_id, post_id, path, width, height, bytes) VALUES (?, ?, ?, ?, 0, 0, ?)")
            .bind(blog.id)
            .bind(uid)
            .bind(post_id)
            .bind(&rel)
            .bind(len as i64)
            .execute(&st.db)
            .await?;
    }
    Ok(format!("{}/{rel}", st.cfg.blog_url(&blog.name)))
}

pub async fn run(cfg: &Config, db: &Db, o: &Opts) -> Result<Informe> {
    let st = crate::web::AppState { cfg: Arc::new(cfg.clone()), db: db.clone(), limiter: Arc::new(crate::web::RateLimiter::default()) };
    let mut cx = Ctx { o, st, hechos: HashMap::new(), inf: Informe::default() };
    let patron = patron(o.modo);
    let blogs: Vec<i64> = match &o.blog {
        Some(n) => vec![db::blog_by_name(db, n).await?.context("ese blog no existe")?.id],
        None => sqlx::query_scalar(
            "SELECT DISTINCT blog_id FROM posts WHERE body_source LIKE ? OR body_html LIKE ? OR body_more_html LIKE ?
             UNION SELECT DISTINCT blog_id FROM mt_templates WHERE text LIKE ?
             UNION SELECT id FROM blogs WHERE settings LIKE ?",
        )
        .bind(patron)
        .bind(patron)
        .bind(patron)
        .bind(patron)
        .bind(patron)
        .fetch_all(db)
        .await?,
    };
    for bid in blogs {
        let blog = db::blog_by_id(db, bid).await?.context("blog")?;
        let uid: Option<i64> =
            sqlx::query_scalar("SELECT user_id FROM blog_members WHERE blog_id = ? AND role = 'owner' ORDER BY user_id LIMIT 1").bind(bid).fetch_optional(db).await?;
        let uid = match uid {
            Some(u) => u,
            None => sqlx::query_scalar("SELECT id FROM users WHERE is_admin = 1 ORDER BY id LIMIT 1").fetch_one(db).await?,
        };
        let mut cambiado = false;

        // entradas
        type Fila = (i64, String, String, String, Option<String>, Option<chrono::NaiveDateTime>, chrono::NaiveDateTime);
        let filas: Vec<Fila> = sqlx::query_as(
            "SELECT id, slug, body_source, body_html, body_more_html, published_at, created_at FROM posts
             WHERE blog_id = ? AND (body_source LIKE ? OR body_html LIKE ? OR body_more_html LIKE ?) ORDER BY id",
        )
        .bind(bid)
        .bind(patron)
        .bind(patron)
        .bind(patron)
        .fetch_all(db)
        .await?;
        for (pid, slug, src, html, mas, publ, creada) in filas {
            let fecha = publ.unwrap_or(creada);
            let carpeta = format!("imagenes/{}/{}", fecha.format("%Y/%m"), slug);
            let todo = format!("{src}\n{html}\n{}", mas.as_deref().unwrap_or(""));
            let cambios = cx.traer(&blog, uid, &todo, &format!("entrada {pid}"), &carpeta, Some(pid)).await?;
            if cambios.is_empty() {
                continue;
            }
            cx.inf.entradas += 1;
            cambiado = true;
            if !o.prueba {
                sqlx::query("UPDATE posts SET body_source = ?, body_html = ?, body_more_html = ? WHERE id = ?")
                    .bind(reemplazar(o.modo, &src, &cambios))
                    .bind(reemplazar(o.modo, &html, &cambios))
                    .bind(mas.as_deref().map(|m| reemplazar(o.modo, m, &cambios)))
                    .bind(pid)
                    .execute(db)
                    .await?;
            }
        }

        // aspecto: plantillas propias y ajustes (con su versión en el historial)
        let plantillas: Vec<(i64, String)> =
            sqlx::query_as("SELECT id, text FROM mt_templates WHERE blog_id = ? AND text LIKE ? ORDER BY id").bind(bid).bind(patron).fetch_all(db).await?;
        let settings: String = sqlx::query_scalar("SELECT settings FROM blogs WHERE id = ?").bind(bid).fetch_one(db).await?;
        let mut aspecto = false;
        for (tid, texto) in plantillas {
            let cambios = cx.traer(&blog, uid, &texto, &format!("plantilla {tid}"), "imagenes/aspecto", None).await?;
            if cambios.is_empty() {
                continue;
            }
            cx.inf.plantillas += 1;
            if !o.prueba {
                if !aspecto {
                    crate::versiones::antes(db, bid).await;
                    aspecto = true;
                }
                sqlx::query("UPDATE mt_templates SET text = ?, updated_at = ? WHERE id = ?").bind(reemplazar(o.modo, &texto, &cambios)).bind(db::now()).bind(tid).execute(db).await?;
            }
        }
        if !referencias(o.modo, &settings).is_empty() {
            let cambios = cx.traer(&blog, uid, &settings, "ajustes", "imagenes/aspecto", None).await?;
            if !cambios.is_empty() {
                cx.inf.ajustes += 1;
                if !o.prueba {
                    if !aspecto {
                        crate::versiones::antes(db, bid).await;
                        aspecto = true;
                    }
                    sqlx::query("UPDATE blogs SET settings = ? WHERE id = ?").bind(reemplazar(o.modo, &settings, &cambios)).bind(bid).execute(db).await?;
                }
            }
        }
        if aspecto {
            crate::versiones::despues(db, bid, None, "traer-home", Some("Imágenes de /~usuario/ traídas a la carpeta del blog".into())).await;
        }
        if cambiado || aspecto || cx.inf.copiados.contains_key(&blog.name) {
            cx.inf.blogs.push(blog.name.clone());
        }
    }
    Ok(cx.inf)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn encuentra_las_variantes() {
        let t = r#"<img src="https://www.zonalibre.org/~rogeman/fotos/a%20b.jpg"> <a href='http://zonalibre.org/%7Exabi/Dibujos/x.JPG'>
            url(\"https://www.zonalibre.org/~rogeman/images/t.jpg\") <a href="http://www.uni.edu/~knuth/">k</a>
            //www.zonalibre.org/~rogeman/"#;
        let r = referencias(Modo::Home, t);
        assert_eq!(r.len(), 4);
        assert_eq!(r[0].usuario, "rogeman");
        assert_eq!(r[0].ruta, "fotos/a%20b.jpg");
        assert_eq!(r[1].usuario, "xabi");
        assert_eq!(r[1].url, "http://zonalibre.org/%7Exabi/Dibujos/x.JPG");
        // en el JSON de los ajustes, sin la barra del escape
        assert_eq!(r[2].url, "https://www.zonalibre.org/~rogeman/images/t.jpg");
        assert_eq!(r[3].ruta, "");
        // paréntesis: los del nombre sí, el que cierra url( no
        let r = referencias(Modo::Home, r#"<img src="https://www.zonalibre.org/~r/f/Picture%2015%20(1).jpg"> url(https://www.zonalibre.org/~r/a.jpg)"#);
        assert_eq!(r[0].ruta, "f/Picture%2015%20(1).jpg");
        assert_eq!(r[1].url, "https://www.zonalibre.org/~r/a.jpg");
        // espacios dentro de las comillas
        let r = referencias(Modo::Home, r#"<img alt="x" src="https://www.zonalibre.org/~xabi/Dibujos/K3 (1).jpg" width="635"> <a href=https://www.zonalibre.org/~x/a.jpg>y</a>"#);
        assert_eq!(r[0].ruta, "Dibujos/K3 (1).jpg");
        assert_eq!(r[1].ruta, "a.jpg");
        // en el JSON de los ajustes no se alarga
        let r = referencias(Modo::Home, r#"url(\"https://www.zonalibre.org/~r/t.jpg\"),url(\"https://www.zonalibre.org/~r/u.jpg\")"#);
        assert_eq!(r[0].ruta, "t.jpg");
    }

    #[test]
    fn nombres_posibles() {
        assert_eq!(candidatas("fotos/Picture%2520134.jpeg"), vec!["fotos/Picture%20134.jpeg", "fotos/Picture%2520134.jpeg", "fotos/Picture 134.jpeg"]);
        assert_eq!(candidatas("a.jpg#x"), vec!["a.jpg"]);
        assert_eq!(candidatas("g.php?a=1&amp;b=2")[0], "g.php?a=1&b=2");
        assert_eq!(pct_decode("100%"), "100%");
    }

    #[test]
    fn clases() {
        assert_eq!(clase("fotos/a.JPG"), Clase::Foto);
        assert_eq!(clase("v/a.mov"), Clase::Video);
        assert_eq!(clase("v/a.avi"), Clase::Otro);
        assert_eq!(clase("fotos/galerias.php?setgal=x"), Clase::Pagina);
        assert_eq!(clase("blog/"), Clase::Pagina);
        assert_eq!(clase("blog/index.html"), Clase::Pagina);
    }

    #[test]
    fn reemplaza_solo_lo_traido() {
        let t = r#"<img src="https://www.zonalibre.org/~rogeman/a.jpg"><img src="https://www.zonalibre.org/~rogeman/b.jpg">"#;
        let mut c = HashMap::new();
        c.insert("https://www.zonalibre.org/~rogeman/a.jpg".to_string(), "https://roge.zonalibre.org/imagenes/a.jpg".to_string());
        assert_eq!(reemplazar(Modo::Home, t, &c), r#"<img src="https://roge.zonalibre.org/imagenes/a.jpg"><img src="https://www.zonalibre.org/~rogeman/b.jpg">"#);
    }

    fn opts(modo: Modo, raices: Vec<PathBuf>, alias: Vec<(String, PathBuf)>) -> Opts {
        Opts { modo, raices, alias, blog: None, excluir: vec![], prueba: true }
    }

    #[test]
    fn no_sale_de_public_html() {
        let d = std::env::temp_dir().join(format!("zl-home-{}", std::process::id()));
        std::fs::create_dir_all(d.join("u/public_html/f")).unwrap();
        std::fs::write(d.join("u/secreto.txt"), "x").unwrap();
        std::fs::write(d.join("u/public_html/f/a b.jpg"), "x").unwrap();
        let o = opts(Modo::Home, vec![d.clone()], vec![]);
        let r = |ruta: &str| Ref { url: String::new(), usuario: "u".into(), ruta: ruta.into() };
        assert!(fichero(&o, &r("f/a%20b.jpg")).is_some());
        assert!(fichero(&o, &r("../secreto.txt")).is_none());
        assert!(fichero(&o, &r("f/no.jpg")).is_none());
        assert!(fichero(&o, &r("f")).is_none());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn blogs_antiguos_y_alias() {
        let d = std::env::temp_dir().join(format!("zl-blogs-{}", std::process::id()));
        std::fs::create_dir_all(d.join("p1/lua/archives")).unwrap();
        std::fs::create_dir_all(d.join("p2/taly/archives")).unwrap();
        std::fs::create_dir_all(d.join("otra/wayas")).unwrap();
        std::fs::write(d.join("p2/taly/archives/r.gif"), "x").unwrap();
        std::fs::write(d.join("p1/lua/archives/l.mid"), "x").unwrap();
        std::fs::write(d.join("otra/wayas/abuelo.avi"), "x").unwrap();
        let o = opts(Modo::Blogs, vec![d.join("p1"), d.join("p2")], vec![]);
        let r = referencias(Modo::Blogs, r#"<img src="https://www.zonalibre.org/blog/taly/archives/r.gif"> <a href="http://zonalibre.org/blog/lua/archives/l.mid">"#);
        assert_eq!(r.len(), 2);
        assert_eq!((r[0].usuario.as_str(), r[0].ruta.as_str()), ("taly", "archives/r.gif"));
        // en la segunda raíz si no está en la primera
        assert!(fichero(&o, &r[0]).is_some());
        assert!(fichero(&o, &r[1]).is_some());
        // un usuario que se fue, con sus ficheros en otra carpeta; con prefijo, solo lo de ese prefijo
        let o = opts(Modo::Home, vec![d.clone()], vec![("sp".into(), d.join("otra/wayas")), ("dl/fotos".into(), d.join("p1/lua/archives"))]);
        let u = |usuario: &str, ruta: &str| Ref { url: String::new(), usuario: usuario.into(), ruta: ruta.into() };
        assert!(fichero(&o, &u("sp", "abuelo.avi")).is_some());
        assert!(fichero(&o, &u("dl", "fotos/l.mid")).is_some());
        assert!(fichero(&o, &u("dl", "l.mid")).is_none());
        // nombre en Latin-1 en disco
        use std::os::unix::ffi::OsStrExt;
        std::fs::write(d.join("otra/wayas").join(std::ffi::OsStr::from_bytes(b"caligraf\xEDeme.jpg")), "x").unwrap();
        assert!(fichero(&o, &u("sp", "caligraf%C3%ADeme.jpg")).is_some());
        assert!(fichero(&o, &u("sp", "caligrafíeme.jpg")).is_some());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
