//! Aviso por correo a los usuarios antiguos (de Movable Type): «tu blog de zonalibre sigue vivo».
//!
//!   zonalibre aviso-antiguos                       cuántos quedan (no envía nada)
//!   zonalibre aviso-antiguos --prueba <usuario>    se lo manda solo a ese usuario, con sus datos
//!   zonalibre aviso-antiguos --enviar --limite 250 una tanda
//!
//! Va a los usuarios importados de MT con blog que no han entrado todavía en el panel nuevo, no
//! están desactivados ni de baja (ver crate::bajas) y no lo han recibido ya (avisos_enviados).
//! Quien tiene varios blogs recibe un solo correo con todos. Texto validado por Roge el 30/11/2026.
//!
//! Solo cuentan los blogs de los que es dueño o en los que escribió alguna entrada: en MT había
//! permisos de diseñador, colaborador o roles a medida sin entradas, y el importador los trae como
//! «author». Con esos, la primera tanda (30/11) dijo a ~46 personas que un blog ajeno era suyo.
//! Tampoco va a la cuenta «zonalibre» (la de administración de MT, presente en cientos de blogs).

use crate::config::Config;
use crate::db::Db;
use crate::render::escape;
use anyhow::{Context, Result};
use std::collections::BTreeMap;

const CAMPANA: &str = "antiguos-2026";
const POST: &str = "https://roge.zonalibre.org/2026/11/zonalibre-vuelve-esta-vez-de-verdad.html";
/// Pausa entre correos, para no ir a ráfagas.
const PAUSA: std::time::Duration = std::time::Duration::from_secs(2);

struct Destinatario {
    uid: i64,
    email: String,
    nombre: String,
    /// (título sin HTML, dirección)
    blogs: Vec<(String, String)>,
}

fn limpio(s: &str) -> String {
    crate::generator::sin_entidades(&crate::render::sin_etiquetas(s)).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// «A», «A» y «B», «A», «B» y «C»
fn lista(v: &[String]) -> String {
    match v {
        [] => String::new(),
        [a] => a.clone(),
        [ini @ .., ult] => format!("{} y {ult}", ini.join(", ")),
    }
}

/// (asunto, texto, html)
fn componer(d: &Destinatario, url_baja: &str) -> (String, String, String) {
    let varios = d.blogs.len() > 1;
    let asunto = if varios { "Tus blogs de zonalibre siguen vivos" } else { "Tu blog de zonalibre sigue vivo" };
    let (vuelve, direccion) = if varios {
        ("tus blogs vuelven a estar en línea, en las mismas direcciones", "sus diseños")
    } else {
        ("tu blog vuelve a estar en línea, en la misma dirección", "su diseño")
    };
    let nombres_t: Vec<String> = d.blogs.iter().map(|(t, _)| format!("«{t}»")).collect();
    let nombres_h: Vec<String> = d.blogs.iter().map(|(t, _)| format!("«{}»", escape(t))).collect();
    let urls_t: String = d.blogs.iter().map(|(_, u)| format!("{u}\n")).collect();
    let urls_h: String = d.blogs.iter().map(|(_, u)| format!("<a href=\"{0}\">{0}</a><br>", escape(u))).collect();
    let novedades = [
        "Panel nuevo para escribir en panel.zonalibre.org.",
        "Se ve bien en el móvil, también con el diseño antiguo.",
        "Si te apetece un cambio, temas modernos con editor visual (y vuelta al de siempre con un clic).",
        "Comentarios sin captchas y con antispam que funciona.",
        "Estadísticas de visitas de tu blog.",
        "Puedes conectar Claude, ChatGPT o tu agente de IA para que te eche una mano.",
    ];
    let texto = format!(
        "Hola, {nombre}:\n\n\
         Soy Roge, de zonalibre.org. Hace años escribías en {blogs} y te cuento que he reconstruido <{POST}> zonalibre (en rust, desde cero, gracias a la magia de la IA) y {vuelve}, con tus entradas, tus comentarios y {direccion} de siempre:\n\n\
         {urls_t}\n\
         Lo nuevo:\n{nov}\n\
         Gratis y sin publicidad.\n\n\
         Para entrar: ve a https://panel.zonalibre.org, pulsa «¿Has olvidado tu contraseña?» y pon este email. Te llegará un enlace para elegir contraseña.\n\n\
         Si no quieres que te escribamos más: {url_baja}\n\
         Si prefieres que borre tu blog, contesta «borrar» y lo quito.\n\n\
         Un abrazo,\nRoge\nzonalibre.org, blogs desde 2003\n",
        nombre = d.nombre,
        blogs = lista(&nombres_t),
        nov = novedades.iter().map(|n| format!("* {n}\n")).collect::<String>(),
    );
    let html = format!(
        "<!doctype html><html lang=\"es\"><head><meta charset=\"utf-8\"><title>{asunto}</title></head>\
         <body style=\"font-family:Verdana,Arial,sans-serif;font-size:15px;line-height:1.5;color:#222\">\
         <p>Hola, {nombre}:</p>\
         <p>Soy Roge, de zonalibre.org. Hace años escribías en {blogs} y te cuento que he <a href=\"{POST}\">reconstruido</a> zonalibre (en rust, desde cero, gracias a la magia de la IA) y {vuelve}, con tus entradas, tus comentarios y {direccion} de siempre:</p>\
         <p>{urls_h}</p>\
         <p>Lo nuevo:</p><ul>{nov}</ul>\
         <p>Gratis y sin publicidad.</p>\
         <p>Para entrar: ve a <a href=\"https://panel.zonalibre.org\">https://panel.zonalibre.org</a>, pulsa «¿Has olvidado tu contraseña?» y pon este email. Te llegará un enlace para elegir contraseña.</p>\
         <p>Si no quieres que te escribamos más: <a href=\"{baja}\">{baja}</a><br>\
         Si prefieres que borre tu blog, contesta «borrar» y lo quito.</p>\
         <p>Un abrazo,<br>Roge<br>zonalibre.org, blogs desde 2003</p></body></html>",
        nombre = escape(&d.nombre),
        blogs = lista(&nombres_h),
        nov = novedades.iter().map(|n| format!("<li>{}</li>", escape(n))).collect::<String>(),
        baja = escape(url_baja),
    );
    (asunto.to_string(), texto, html)
}

/// Usuarios con sus blogs. `solo`: un usuario concreto (prueba, sin más filtros).
async fn destinatarios(cfg: &Config, db: &Db, solo: Option<&str>) -> Result<Vec<Destinatario>> {
    let filas: Vec<(i64, String, String, String, String, String)> = match solo {
        Some(u) => sqlx::query_as(
            "SELECT u.id, u.email, u.display_name, u.username, b.title, b.name
               FROM users u JOIN blog_members m ON m.user_id = u.id JOIN blogs b ON b.id = m.blog_id
              WHERE u.username = ? ORDER BY b.title",
        )
        .bind(u)
        .fetch_all(db)
        .await?,
        None => sqlx::query_as(
            "SELECT u.id, u.email, u.display_name, u.username, b.title, b.name
               FROM users u JOIN blog_members m ON m.user_id = u.id JOIN blogs b ON b.id = m.blog_id
              WHERE u.legacy_mt_id IS NOT NULL AND u.disabled = 0 AND u.email_verified = 0
                AND u.no_escribir IS NULL AND u.email LIKE '%@%' AND u.email NOT LIKE '%@invalid.zonalibre.org'
                AND NOT EXISTS (SELECT 1 FROM avisos_enviados a WHERE a.campana = ? AND a.user_id = u.id)
                AND u.username <> 'zonalibre'
                AND (m.role = 'owner' OR EXISTS (SELECT 1 FROM posts p WHERE p.blog_id = b.id AND p.author_id = u.id))
              ORDER BY u.id, b.title",
        )
        .bind(CAMPANA)
        .fetch_all(db)
        .await?,
    };
    let mut por_usuario: BTreeMap<i64, Destinatario> = BTreeMap::new();
    for (uid, email, display, username, titulo, blog) in filas {
        let d = por_usuario.entry(uid).or_insert_with(|| {
            let nombre = limpio(&display);
            Destinatario { uid, email, nombre: if nombre.is_empty() { username } else { nombre }, blogs: Vec::new() }
        });
        let t = limpio(&titulo);
        d.blogs.push((if t.is_empty() { blog.clone() } else { t }, cfg.blog_url(&blog)));
    }
    Ok(por_usuario.into_values().collect())
}

pub async fn ejecutar(cfg: &Config, db: &Db, enviar: bool, limite: usize, prueba: Option<String>) -> Result<()> {
    anyhow::ensure!(cfg.smtp_url.is_some() || !(enviar || prueba.is_some()), "no hay ZL_SMTP_URL: no se puede enviar");
    if let Some(u) = prueba {
        let d = destinatarios(cfg, db, Some(&u)).await?.into_iter().next().context("ese usuario no existe o no tiene blogs")?;
        let baja = crate::bajas::enlace(&cfg.panel_url, &cfg.ip_key, d.uid);
        let (asunto, texto, html) = componer(&d, &baja);
        anyhow::ensure!(crate::mailer::send_aviso(cfg, &d.email, &asunto, &texto, &html, &baja).await, "no se pudo enviar");
        println!("prueba enviada a {u} ({} blogs); no cuenta como enviado", d.blogs.len());
        return Ok(());
    }
    let todos = destinatarios(cfg, db, None).await?;
    let varios = todos.iter().filter(|d| d.blogs.len() > 1).count();
    println!("quedan {} personas por avisar ({varios} con varios blogs)", todos.len());
    if !enviar {
        println!("(no se ha enviado nada; para mandar una tanda: --enviar --limite N)");
        return Ok(());
    }
    let (mut ok, mut fallos_seguidos) = (0usize, 0usize);
    for d in todos.iter().take(limite) {
        let baja = crate::bajas::enlace(&cfg.panel_url, &cfg.ip_key, d.uid);
        let (asunto, texto, html) = componer(d, &baja);
        if crate::mailer::send_aviso(cfg, &d.email, &asunto, &texto, &html, &baja).await {
            sqlx::query("INSERT IGNORE INTO avisos_enviados (campana, user_id, enviado_at) VALUES (?, ?, ?)")
                .bind(CAMPANA)
                .bind(d.uid)
                .bind(crate::db::now())
                .execute(db)
                .await?;
            ok += 1;
            fallos_seguidos = 0;
        } else {
            fallos_seguidos += 1;
            anyhow::ensure!(fallos_seguidos < 3, "3 fallos seguidos: paro (enviados {ok} en esta tanda)");
        }
        tokio::time::sleep(PAUSA).await;
    }
    println!("tanda terminada: {ok} enviados; quedan {}", todos.len() - ok);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(blogs: &[(&str, &str)]) -> Destinatario {
        Destinatario {
            uid: 7,
            email: "x@example.com".into(),
            nombre: "Ana <b>&</b>".into(),
            blogs: blogs.iter().map(|(t, u)| (t.to_string(), u.to_string())).collect(),
        }
    }

    #[test]
    fn un_blog() {
        let (asunto, texto, html) = componer(&d(&[("Mi blog", "https://mi.zonalibre.org")]), "https://panel/baja?t=7.x");
        assert_eq!(asunto, "Tu blog de zonalibre sigue vivo");
        assert!(texto.contains("escribías en «Mi blog» y te cuento"));
        assert!(texto.contains("y tu blog vuelve a estar en línea, en la misma dirección,"));
        assert!(texto.contains("\nhttps://mi.zonalibre.org\n"));
        assert!(texto.contains("Si no quieres que te escribamos más: https://panel/baja?t=7.x\n"));
        assert!(html.contains(&format!("<a href=\"{POST}\">reconstruido</a>")));
        assert!(html.contains("Hola, Ana &lt;b&gt;&amp;&lt;/b&gt;:"));
    }

    #[test]
    fn varios_blogs() {
        let (asunto, texto, _) = componer(&d(&[("A", "https://a.z"), ("B", "https://b.z"), ("C", "https://c.z")]), "u");
        assert_eq!(asunto, "Tus blogs de zonalibre siguen vivos");
        assert!(texto.contains("escribías en «A», «B» y «C» y te cuento"));
        assert!(texto.contains("tus blogs vuelven a estar en línea, en las mismas direcciones"));
        assert!(texto.contains("https://a.z\nhttps://b.z\nhttps://c.z\n"));
    }

    #[test]
    fn nombres_limpios() {
        assert_eq!(limpio("<u><b>5603</b></u> &amp;  co"), "5603 & co");
    }
}
