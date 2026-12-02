//! `zonalibre importar-html-mt <carpeta> <blog>`: recupera un blog de Movable Type del que solo
//! queda el HTML publicado (no está en la base antigua). Lee la carpeta con importar::html_mt y:
//!
//! - crea el blog (o completa uno que ya exista) con el título y el lema de la cabecera vieja;
//! - cada entrada conserva su dirección (`legacy_path` = /archives/013820.html), así que los
//!   enlaces de siempre a <blog>.zonalibre.org/archives/... siguen funcionando, y lleva su
//!   continuación, su categoría y sus comentarios (el spam, marcado como spam);
//! - las entradas que el autor había borrado (su página seguía ahí, pero no salía en ningún índice)
//!   entran como borrador, y su dirección vieja da 410 como las demás borradas;
//! - las imágenes de la carpeta del blog se suben a su galería; los enlaces a otras entradas, a la
//!   página de la foto o a la portada se cambian por los nuevos; los enlaces a ficheros que no son
//!   imágenes (o que ya no están) se quitan dejando su texto;
//! - no repite nada: cada entrada lleva `import_key` = html-<número>.
//!
//! El dueño: la cuenta cuyo usuario o nombre es el autor de las entradas; si no hay, la que se
//! diga con --dueno o, si no, el primer administrador (y se avisa).

use crate::config::Config;
use crate::db::{self, Db};
use crate::importar::html_mt::{self, BlogHtml, Destino};
use crate::render;
use anyhow::{bail, Context, Result};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

pub struct Opts {
    pub dir: PathBuf,
    pub blog: String,
    pub titulo: Option<String>,
    pub dueno: Option<String>,
    /// solo leer y contar, sin escribir nada
    pub prueba: bool,
}

#[derive(Debug, Default)]
pub struct Informe {
    pub blog_nuevo: bool,
    pub dueno: String,
    pub dueno_es_el_autor: bool,
    pub publicadas: usize,
    pub borradores: usize,
    pub ya_estaban: usize,
    pub comentarios: usize,
    pub spam: usize,
    pub imagenes: usize,
    pub enlaces_quitados: Vec<String>,
}

/// Resumen de lo leído, para enseñarlo antes de importar
pub fn resumen(b: &BlogHtml) -> String {
    let listadas = b.entradas.iter().filter(|e| e.listada).count();
    let com: usize = b.entradas.iter().map(|e| e.comentarios.len()).sum();
    let spam: usize = b.entradas.iter().map(|e| e.comentarios.iter().filter(|c| c.spam).count()).sum();
    let con_mas = b.entradas.iter().filter(|e| !e.extendido.trim().is_empty()).count();
    let mut autores: HashMap<&str, usize> = HashMap::new();
    for e in &b.entradas {
        *autores.entry(&e.autor).or_default() += 1;
    }
    let mut cats: HashMap<&str, usize> = HashMap::new();
    for e in &b.entradas {
        for c in &e.categorias {
            *cats.entry(c).or_default() += 1;
        }
    }
    let mut s = format!("Blog «{}» ({})\n", b.titulo, b.descripcion);
    s += &format!(
        "{} entradas leídas: {listadas} publicadas y {} que no salen en ningún índice (borradas por el autor)\n",
        b.entradas.len(),
        b.entradas.len() - listadas
    );
    s += &format!("archives.html enlaza {} entradas; los feeds, {}\n", b.en_archivo, b.en_feeds);
    if let (Some(a), Some(z)) = (b.entradas.first(), b.entradas.last()) {
        s += &format!("de {} a {} (UTC; el blog iba a UTC{:+})\n", a.fecha, z.fecha, b.desfase_horas);
    }
    s += &format!("{con_mas} con continuación; {com} comentarios, {spam} de ellos spam\n");
    s += &format!("autores: {autores:?}\ncategorías: {cats:?}\n");
    if !b.perdidas.is_empty() {
        s += &format!("enlazadas sin página propia (no se pueden recuperar): {:?}\n", b.perdidas);
    }
    if b.de_archivos > 0 {
        s += &format!("{} entradas sacadas de los archivos mensuales o de categorías (su página suelta estaba vacía o no se entendía)\n", b.de_archivos);
    }
    if !b.ilegibles.is_empty() {
        s += &format!("páginas con número que no son entradas: {:?}\n", b.ilegibles);
    }
    s
}

/// Lee la carpeta y, si no es una prueba, lo importa.
pub async fn run(cfg: &Config, db: &Db, o: &Opts) -> Result<(BlogHtml, Informe)> {
    let dir = o.dir.clone();
    let b = tokio::task::spawn_blocking(move || html_mt::leer(&dir)).await??;
    if b.entradas.is_empty() {
        bail!("no hay ninguna entrada en {}", o.dir.display());
    }
    let mut inf = Informe::default();
    if o.prueba {
        return Ok((b, inf));
    }
    render::valid_blog_name(&o.blog).map_err(|e| anyhow::anyhow!("{}: {e}", o.blog))?;
    // la carpeta con la que se publicaba (sin la fecha que se le añadió al darlo de baja)
    let carpeta = html_mt::carpeta_original(&o.dir.file_name().map(|n| html_mt::decodificar(n.as_encoded_bytes())).unwrap_or_default());

    // el autor de casi todas las entradas
    let mut veces: HashMap<&str, usize> = HashMap::new();
    for e in &b.entradas {
        *veces.entry(e.autor.trim()).or_default() += 1;
    }
    let autor = veces.into_iter().max_by_key(|x| x.1).map(|x| x.0.to_string()).unwrap_or_default();
    let mut autores: HashMap<String, Option<i64>> = HashMap::new();
    for e in &b.entradas {
        if !autores.contains_key(e.autor.trim()) {
            autores.insert(e.autor.trim().to_string(), usuario_por_nombre(db, e.autor.trim()).await?);
        }
    }

    // el blog
    let existente = db::blog_by_name(db, &o.blog).await?;
    let blog_id = match &existente {
        Some(bl) => bl.id,
        None => {
            let titulo: String = o.titulo.clone().unwrap_or_else(|| b.titulo.clone()).chars().take(255).collect();
            let descr: String = b.descripcion.chars().take(300).collect();
            inf.blog_nuevo = true;
            sqlx::query_scalar("INSERT INTO blogs (name, title, description, settings, legacy_dir) VALUES (?, ?, ?, '{}', ?) RETURNING id")
                .bind(&o.blog)
                .bind(&titulo)
                .bind(&descr)
                .bind(&carpeta)
                .fetch_one(db)
                .await?
        }
    };
    // el dueño
    let dueno_actual: Option<i64> =
        sqlx::query_scalar("SELECT user_id FROM blog_members WHERE blog_id = ? AND role = 'owner' ORDER BY user_id LIMIT 1").bind(blog_id).fetch_optional(db).await?;
    let del_autor = autores.get(&autor).copied().flatten();
    let dueno = match (dueno_actual, del_autor, &o.dueno) {
        (Some(u), _, _) => u,
        (None, Some(u), _) => {
            inf.dueno_es_el_autor = true;
            u
        }
        (None, None, Some(n)) => sqlx::query_scalar("SELECT id FROM users WHERE username = ?").bind(n).fetch_optional(db).await?.with_context(|| format!("no existe el usuario {n}"))?,
        (None, None, None) => sqlx::query_scalar("SELECT id FROM users WHERE is_admin = 1 ORDER BY id LIMIT 1").fetch_optional(db).await?.context("no hay ningún administrador")?,
    };
    sqlx::query("INSERT IGNORE INTO blog_members (blog_id, user_id, role) VALUES (?, ?, 'owner')").bind(blog_id).bind(dueno).execute(db).await?;
    inf.dueno = sqlx::query_scalar("SELECT username FROM users WHERE id = ?").bind(dueno).fetch_one(db).await?;
    let blog = db::blog_by_id(db, blog_id).await?.context("blog")?;
    let st = crate::web::AppState { cfg: Arc::new(cfg.clone()), db: db.clone(), limiter: Arc::new(crate::web::RateLimiter::default()) };

    // qué entradas hay ya y sus slugs
    let ya: HashSet<String> =
        sqlx::query_scalar::<_, String>("SELECT import_key FROM posts WHERE blog_id = ? AND import_key IS NOT NULL").bind(blog_id).fetch_all(db).await?.into_iter().collect();
    let mut slugs: HashSet<String> = sqlx::query_scalar::<_, String>("SELECT slug FROM posts WHERE blog_id = ?").bind(blog_id).fetch_all(db).await?.into_iter().collect();
    let rutas: HashSet<String> = b.entradas.iter().map(|e| e.ruta.trim_start_matches('/').to_string()).collect();
    let url_blog = cfg.blog_url(&o.blog);
    // slugs de las categorías del blog (para los enlaces a las páginas de categoría viejas)
    let cats: Vec<String> = b.entradas.iter().flat_map(|e| e.categorias.iter()).filter_map(|c| crate::categorias::slug(c)).collect();
    // imágenes ya subidas (ruta vieja -> URL nueva), para no subir dos veces la misma
    let mut subidas: HashMap<String, Option<String>> = HashMap::new();

    for e in &b.entradas {
        let clave = format!("html-{}", e.numero);
        if ya.contains(&clave) {
            inf.ya_estaban += 1;
            continue;
        }
        let mut slug_base: String = render::slugify(&e.titulo).chars().take(80).collect();
        slug_base = slug_base.trim_end_matches('-').to_string();
        if slug_base.is_empty() || slug_base == "post" {
            slug_base = "entrada".into();
        }
        let mut slug = slug_base.clone();
        for i in 2.. {
            if slugs.insert(slug.clone()) {
                break;
            }
            slug = format!("{slug_base}-{i}");
        }
        let sitio = format!("imagenes/{}/{slug}", e.fecha.format("%Y/%m"));

        // enlaces e imágenes de la carpeta del blog
        let fuente0 = if e.extendido.trim().is_empty() { e.cuerpo.clone() } else { format!("{}\n<!--more-->\n{}", e.cuerpo, e.extendido) };
        let fuente0 = html_mt::limpiar(&fuente0);
        let mut cambios: HashMap<String, Option<String>> = HashMap::new();
        let mut medios = Vec::new();
        for v in html_mt::enlaces(&fuente0) {
            let Destino::Interno(rel, frag) = html_mt::destino(&v, "archives", &b.bases) else { continue };
            let frag = if frag.is_empty() { String::new() } else { format!("#{frag}") };
            let nueva = if rel.is_empty() || rel == "index.html" || rel == "index.php" {
                Some(format!("{url_blog}/{frag}"))
            } else if rel == "archives.html" || es_mes(&rel) {
                Some(format!("{url_blog}/archivo/"))
            } else if let Some(c) = categoria_de(&rel, &cats) {
                Some(format!("{url_blog}{}", crate::generator::categoria_path(&c)))
            } else if rutas.contains(&rel) {
                // otra entrada: conserva su dirección
                Some(format!("{url_blog}/{rel}{frag}"))
            } else {
                // una imagen, o la página que la enseñaba en grande
                let img = if html_mt::es_imagen(&rel) { b.fichero(&rel).map(|_| rel.clone()) } else { b.imagen_de_ventana(&rel) };
                match img {
                    Some(img) => match subidas.get(&img) {
                        Some(u) => u.clone(),
                        None => {
                            let u = match subir(&st, &blog, dueno, &b, &img, &sitio).await {
                                Ok((id, url)) => {
                                    medios.push(id);
                                    inf.imagenes += 1;
                                    Some(url)
                                }
                                Err(err) => {
                                    tracing::warn!("{}: no se sube {img}: {err:#}", o.blog);
                                    None
                                }
                            };
                            subidas.insert(img, u.clone());
                            u
                        }
                    },
                    None => None,
                }
            };
            if nueva.is_none() {
                inf.enlaces_quitados.push(format!("{}: {v}", e.ruta));
            }
            cambios.insert(v, nueva);
        }
        let fuente = crate::import_mt::https_zonalibre(&html_mt::reescribir(&fuente0, &cambios));
        let (html, mas) = render::post_html_partido("html", &fuente);
        let publicada = e.listada;
        let autor_id = autores.get(e.autor.trim()).copied().flatten();
        let titulo: String = if e.titulo.trim().is_empty() { "(sin título)".into() } else { e.titulo.chars().take(255).collect() };
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO posts (blog_id, author_id, title, slug, format, body_source, body_html, body_more_html, status, comments_enabled,
                                published_at, legacy_path, import_key, created_at, updated_at)
             VALUES (?, ?, ?, ?, 'html', ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
        )
        .bind(blog_id)
        .bind(autor_id)
        .bind(&titulo)
        .bind(&slug)
        .bind(&fuente)
        .bind(&html)
        .bind(&mas)
        .bind(if publicada { "published" } else { "draft" })
        .bind(blog.comments_default)
        .bind(if publicada { Some(e.fecha) } else { None })
        .bind(&e.ruta)
        .bind(&clave)
        .bind(e.fecha)
        .bind(e.fecha)
        .fetch_one(db)
        .await?;
        for m in medios {
            sqlx::query("UPDATE media SET post_id = ? WHERE id = ? AND blog_id = ?").bind(id).bind(m).bind(blog_id).execute(db).await?;
        }
        if !e.categorias.is_empty() {
            crate::categorias::asignar(db, blog_id, id, &crate::categorias::separar(&e.categorias.join(","))).await?;
        }
        // comentarios: nombre, web y texto (nunca email ni IP); el spam, como spam
        for c in &e.comentarios {
            if c.texto.trim().is_empty() {
                continue;
            }
            sqlx::query("INSERT INTO comments (post_id, author_name, author_url, body, status, created_at) VALUES (?, ?, ?, ?, ?, ?)")
                .bind(id)
                .bind(c.autor.chars().take(100).collect::<String>())
                .bind(if c.url.len() <= 255 { c.url.as_str() } else { "" })
                .bind(c.texto.chars().take(20_000).collect::<String>())
                .bind(if c.spam { "spam" } else { "approved" })
                .bind(c.fecha)
                .execute(db)
                .await?;
            inf.comentarios += 1;
            if c.spam {
                inf.spam += 1;
            }
        }
        if publicada {
            inf.publicadas += 1;
        } else {
            inf.borradores += 1;
        }
    }
    // cuándo empezó el blog: su primera entrada
    sqlx::query("UPDATE blogs SET started_at = (SELECT MIN(published_at) FROM posts WHERE blog_id = ? AND status = 'published') WHERE id = ? AND started_at IS NULL")
        .bind(blog_id)
        .bind(blog_id)
        .execute(db)
        .await?;
    crate::actividad::registrar(db, "importacion_html", None, Some(blog_id), &format!("{} entradas de {}", inf.publicadas + inf.borradores, o.dir.display())).await;
    Ok((b, inf))
}

/// archives/2004_01.html (archivo de un mes)
fn es_mes(rel: &str) -> bool {
    let n = rel.strip_prefix("archives/").and_then(|r| r.strip_suffix(".html")).unwrap_or("");
    n.len() == 7 && n.as_bytes()[4] == b'_' && n.bytes().enumerate().all(|(i, c)| i == 4 || c.is_ascii_digit())
}

/// archives/cat_vida_cotidiana.html -> «vida-cotidiana», si el blog tiene esa categoría
fn categoria_de(rel: &str, slugs: &[String]) -> Option<String> {
    let n = rel.strip_prefix("archives/cat_")?.strip_suffix(".html")?;
    let s = crate::categorias::slug(&n.replace('_', " "))?;
    slugs.contains(&s).then_some(s)
}

/// Cuenta cuyo usuario o nombre visible es exactamente `nombre` (solo si hay una)
async fn usuario_por_nombre(db: &Db, nombre: &str) -> Result<Option<i64>> {
    if nombre.is_empty() {
        return Ok(None);
    }
    let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM users WHERE (username = ? OR display_name = ?) AND disabled = 0 ORDER BY id LIMIT 2")
        .bind(nombre)
        .bind(nombre)
        .fetch_all(db)
        .await?;
    Ok(if ids.len() == 1 { Some(ids[0]) } else { None })
}

/// Sube una imagen de la carpeta vieja a la galería del blog: (id en media, URL nueva)
async fn subir(st: &crate::web::AppState, blog: &db::Blog, uid: i64, b: &BlogHtml, rel: &str, sitio: &str) -> Result<(i64, String)> {
    let p = b.fichero(rel).context("no está")?.to_path_buf();
    let m = std::fs::symlink_metadata(&p)?;
    if !m.is_file() || m.len() > crate::importar::MAX_IMAGEN {
        bail!("no es un fichero o pasa de 15 MB");
    }
    let datos = std::fs::read(&p)?;
    let nombre = rel.rsplit('/').next().unwrap_or(rel).to_string();
    match crate::web::images::guardar_en(st, blog, uid, datos, Some(&nombre), sitio).await? {
        Ok(g) => Ok((g.id, g.url)),
        Err(e) => bail!("{e}"),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn paginas_de_indice() {
        assert!(es_mes("archives/2004_01.html"));
        assert!(!es_mes("archives/013820.html") && !es_mes("archives/2004_1x.html"));
        let cats = vec!["vida-cotidiana".to_string(), "internet".to_string()];
        assert_eq!(categoria_de("archives/cat_vida_cotidiana.html", &cats).as_deref(), Some("vida-cotidiana"));
        assert_eq!(categoria_de("archives/cat_fotolog.html", &cats), None);
    }
}
