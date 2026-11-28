//! Importa las plantillas propias de Movable Type de los blogs ya importados y los pasa al
//! modo de diseño "mt" (ver src/mt). Solo los blogs cuyo diseño es suyo: su plantilla principal
//! no es la genérica que comparten muchos blogs.
//!
//! Versión de cada plantilla: en 2019 se "refrescaron" las plantillas de varios blogs con las de
//! MT4 y las originales quedaron como "Nombre (Backup from AAAA-MM-DD ...)". Lo publicado salía
//! de esas copias, así que si la actual es genérica y hay copia, se usa la copia más antigua.

use crate::db::Db;
use crate::import_mt::dec;
use crate::mt::MtConfig;
use anyhow::{Context, Result};
use sqlx::mysql::{MySqlConnectOptions, MySqlPoolOptions};
use sqlx::MySqlPool;
use std::collections::HashMap;
use std::str::FromStr;

pub struct Opts {
    pub source: String,
    /// Solo estos blogs (nombre nuevo)
    pub only: Vec<String>,
    /// Pasar también a modo "mt" los blogs con plantillas genéricas
    pub all: bool,
    /// Carpeta de los blogs antiguos: de ahí se toma la hoja de estilos publicada cuando
    /// StyleCatcher la cambió sin tocar la plantilla.
    pub legacy_root: Option<std::path::PathBuf>,
}

/// Una plantilla genérica la comparten al menos estos blogs
const GENERICA: i64 = 20;

#[derive(sqlx::FromRow)]
struct Row {
    template_id: i32,
    template_type: String,
    template_name: String,
    template_outfile: Option<String>,
    text: Option<Vec<u8>>,
    md5: String,
}

#[derive(sqlx::FromRow)]
struct BlogCfg {
    descripcion: Option<Vec<u8>>,
    blog_days_on_index: Option<i32>,
    blog_entries_on_index: Option<i32>,
    blog_language: Option<String>,
    blog_archive_url: Option<String>,
    blog_site_url: Option<String>,
    blog_file_extension: Option<String>,
    blog_sort_order_posts: Option<String>,
    blog_sort_order_comments: Option<String>,
}

fn kind_of(t: &str) -> Option<&'static str> {
    Some(match t {
        "index" => "index",
        "individual" => "individual",
        "archive" => "archive",
        "category" => "category",
        "page" => "page",
        "custom" => "module",
        "widget" => "widget",
        _ => return None,
    })
}

/// "Main Index (Backup from 2019-07-08 17:41:25)" -> ("Main Index", "2019-07-08 17:41:25")
fn backup_of(name: &str) -> Option<(String, String)> {
    let i = name.rfind(" (Backup from ")?;
    let base = name[..i].to_string();
    let date = name[i + 14..].trim_end_matches(')').to_string();
    Some((base, date))
}

pub async fn run(db: &Db, opts: &Opts) -> Result<Vec<String>> {
    let src: MySqlPool = MySqlPoolOptions::new()
        .max_connections(2)
        .connect_with(MySqlConnectOptions::from_str(&opts.source)?)
        .await
        .context("conectando a la base antigua")?;

    let freq: HashMap<String, i64> = sqlx::query_as::<_, (String, i64)>(
        "SELECT MD5(template_text), COUNT(*) FROM mt_template
         WHERE template_type IN ('index','individual','archive','category','page','custom','widget','backup') GROUP BY 1",
    )
    .fetch_all(&src)
    .await?
    .into_iter()
    .collect();

    let mut blogs: Vec<(i64, String, i64, Option<String>)> =
        sqlx::query_as("SELECT id, name, legacy_mt_id, legacy_dir FROM blogs WHERE legacy_mt_id IS NOT NULL ORDER BY id").fetch_all(db).await?;
    if !opts.only.is_empty() {
        blogs.retain(|b| opts.only.iter().any(|o| o.eq_ignore_ascii_case(&b.1)));
    }

    let mut hechos = Vec::new();
    for (bid, name, legacy, legacy_dir) in blogs {
        // No pisar plantillas ya importadas (pueden tener cambios hechos desde el panel),
        // salvo que se pida ese blog expresamente con --only.
        if opts.only.is_empty() {
            let ya: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM mt_templates WHERE blog_id = ?").bind(bid).fetch_one(db).await?;
            if ya > 0 {
                continue;
            }
        }
        let rows: Vec<Row> = sqlx::query_as(
            "SELECT template_id, template_type, template_name, template_outfile, CAST(template_text AS BINARY) AS text, MD5(template_text) AS md5
             FROM mt_template WHERE template_blog_id = ? ORDER BY template_id",
        )
        .bind(legacy)
        .fetch_all(&src)
        .await?;

        // copias de seguridad: la más antigua de cada nombre
        let mut backups: HashMap<String, (String, &Row)> = HashMap::new();
        for r in rows.iter().filter(|r| r.template_type == "backup") {
            if let Some((base, date)) = backup_of(&r.template_name) {
                let e = backups.entry(base.to_lowercase()).or_insert((date.clone(), r));
                if date < e.0 {
                    *e = (date, r);
                }
            }
        }
        let mut elegidas: Vec<(&'static str, String, Option<String>, String, bool)> = Vec::new(); // kind, nombre, outfile, texto, propia
        for r in rows.iter() {
            let Some(kind) = kind_of(&r.template_type) else { continue };
            let generica = freq.get(&r.md5).copied().unwrap_or(0) >= GENERICA;
            let (texto, md5) = match backups.get(&r.template_name.to_lowercase()) {
                Some((_, b)) if generica => (b.text.as_deref().map(dec).unwrap_or_default(), b.md5.clone()),
                _ => (r.text.as_deref().map(dec).unwrap_or_default(), r.md5.clone()),
            };
            let propia = freq.get(&md5).copied().unwrap_or(0) < GENERICA;
            let mut texto = crate::import_mt::https_zonalibre(&texto);
            // StyleCatcher escribía el tema elegido en el CSS publicado, no siempre en la plantilla
            if let (Some(root), Some(dir), Some(of)) = (&opts.legacy_root, &legacy_dir, &outfile) {
                if of.to_ascii_lowercase().ends_with(".css") {
                    let f = root.join(dir).join(of.trim_start_matches('/'));
                    if let Ok(publicado) = std::fs::read(&f) {
                        let publicado = dec(&publicado);
                        if publicado.contains("StyleCatcher theme addition") {
                            texto = publicado;
                        }
                    }
                }
            }
            let mut outfile = r.template_outfile.clone().filter(|o| !o.trim().is_empty());
            // blogs con publicación dinámica de MT: su Main Index no tenía fichero; aquí es index.html
            if outfile.is_none() && kind == "index" && r.template_name.eq_ignore_ascii_case("Main Index") {
                outfile = Some("index.html".into());
            }
            elegidas.push((kind, r.template_name.clone(), outfile, texto, propia));
        }
        // widget sets de MT4: qué widgets (por nombre) lleva cada barra lateral
        let nombres: HashMap<i32, String> = rows.iter().filter(|r| r.template_type == "widget").map(|r| (r.template_id, r.template_name.clone())).collect();
        for r in rows.iter().filter(|r| r.template_type == "widgetset") {
            let ids: Option<String> = sqlx::query_scalar(
                "SELECT template_meta_vchar FROM mt_template_meta WHERE template_meta_template_id = ? AND template_meta_type = 'modulesets'",
            )
            .bind(r.template_id)
            .fetch_optional(&src)
            .await?
            .flatten();
            let lista: Vec<String> = ids
                .unwrap_or_default()
                .split(',')
                .filter_map(|x| x.trim().parse::<i32>().ok())
                .filter_map(|id| nombres.get(&id).cloned())
                .collect();
            elegidas.push(("widgetset", r.template_name.clone(), None, lista.join("\n"), false));
        }
        let main_propia = elegidas.iter().find(|e| e.0 == "index" && e.1.eq_ignore_ascii_case("Main Index")).map(|e| e.4).unwrap_or(false);
        if !main_propia && !opts.all && opts.only.is_empty() {
            continue;
        }

        // opciones del blog
        let c: BlogCfg = sqlx::query_as(
            "SELECT CAST(blog_description AS BINARY) AS descripcion, blog_days_on_index, blog_entries_on_index, blog_language, blog_archive_url, blog_site_url, blog_file_extension,
                    blog_sort_order_posts, blog_sort_order_comments FROM mt_blog WHERE blog_id = ?",
        )
        .bind(legacy)
        .fetch_one(&src)
        .await?;
        let site = c.blog_site_url.clone().unwrap_or_default();
        let arch = c.blog_archive_url.clone().unwrap_or_default();
        let archive_path = match arch.strip_prefix(site.trim_end_matches('/')) {
            Some(rest) => rest.trim_start_matches('/').to_string(),
            None => "archives/".to_string(),
        };
        let maps: Vec<(String, Option<String>, String)> = sqlx::query_as(
            "SELECT m.templatemap_archive_type, m.templatemap_file_template, t.template_name FROM mt_templatemap m
             JOIN mt_template t ON t.template_id = m.templatemap_template_id
             WHERE m.templatemap_blog_id = ? ORDER BY m.templatemap_is_preferred DESC, m.templatemap_id",
        )
        .bind(legacy)
        .fetch_all(&src)
        .await?;
        let mt4 = elegidas.iter().any(|e| e.0 == "index" && e.1.eq_ignore_ascii_case("Main Index") && e.3.to_lowercase().contains("<mt:"));
        let page_layout: Option<String> = sqlx::query_scalar(
            "SELECT blog_meta_vchar FROM mt_blog_meta WHERE blog_meta_blog_id = ? AND blog_meta_type = 'page_layout'",
        )
        .bind(legacy)
        .fetch_optional(&src)
        .await?
        .flatten();
        // tema de StyleCatcher, leído de la plantilla Stylesheet (para el panel y /admin)
        let tema = elegidas
            .iter()
            .find(|e| e.0 == "index" && e.1.eq_ignore_ascii_case("Stylesheet"))
            .and_then(|e| {
                let re = regex_lite::Regex::new(r"themes?/([a-z0-9-]+)/[a-z0-9-]+\.css").unwrap();
                re.captures_iter(&e.3).map(|c| c[1].to_string()).filter(|t| t != "base").last()
            })
            .unwrap_or_default();
        let mut cfg = MtConfig {
            page_layout: page_layout.unwrap_or_else(|| "layout-wtt".into()),
            theme: tema,
            description_html: crate::import_mt::https_zonalibre(&c.descripcion.as_deref().map(dec).unwrap_or_default()),
            days_on_index: c.blog_days_on_index.unwrap_or(0) as i64,
            entries_on_index: c.blog_entries_on_index.unwrap_or(0) as i64,
            language: c.blog_language.unwrap_or_else(|| "es".into()),
            archive_path,
            file_ext: c.blog_file_extension.unwrap_or_else(|| "html".into()),
            sort_posts: c.blog_sort_order_posts.unwrap_or_else(|| "descend".into()),
            sort_comments: c.blog_sort_order_comments.unwrap_or_else(|| "ascend".into()),
            ..Default::default()
        };
        for (tipo, fmt, tpl) in maps {
            if cfg.maps.contains_key(&tipo) {
                continue; // la preferida va primero
            }
            let fmt = fmt.filter(|f| !f.trim().is_empty()).unwrap_or_else(|| match (tipo.as_str(), mt4) {
                ("Monthly", true) => "%y/%m/%i".into(),
                ("Monthly", false) => "%y_%m%x".into(),
                ("Individual", _) => "%e%x".into(),
                (_, _) => String::new(),
            });
            if tipo == "Monthly" {
                cfg.monthly_template = Some(tpl.clone());
            }
            if tipo == "Individual" {
                cfg.individual_template = Some(tpl.clone());
            }
            cfg.maps.insert(tipo, fmt);
        }

        let mut tx = db.begin().await?;
        sqlx::query("DELETE FROM mt_templates WHERE blog_id = ?").bind(bid).execute(&mut *tx).await?;
        for (kind, n, outfile, texto, _) in &elegidas {
            sqlx::query("INSERT IGNORE INTO mt_templates (blog_id, kind, name, out_file, text, original) VALUES (?, ?, ?, ?, ?, ?)")
                .bind(bid)
                .bind(kind)
                .bind(n)
                .bind(outfile)
                .bind(texto)
                .bind(texto)
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query("UPDATE blogs SET design = 'mt', mt_config = ? WHERE id = ?")
            .bind(serde_json::to_string(&cfg)?)
            .bind(bid)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        hechos.push(name);
    }
    Ok(hechos)
}

#[cfg(test)]
mod tests {
    #[test]
    fn nombre_de_copia() {
        assert_eq!(
            super::backup_of("Main Index (Backup from 2019-07-08 17:41:25)"),
            Some(("Main Index".to_string(), "2019-07-08 17:41:25".to_string()))
        );
        assert_eq!(super::backup_of("Main Index"), None);
    }
}
