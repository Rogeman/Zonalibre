//! «Archivar» un blog desde el panel de administración (lista de Blogs): lo mismo que se hizo a
//! mano con gmj, naked y carlosfabianmontes. El blog deja de verse (410) pero se guarda todo:
//!
//! 1. copia completa de la base (como `zonalibre-copia-puntual antes-archivar-<blog>`);
//! 2. en una carpeta `<blog>-<fecha>`: sus filas en SQL (solo INSERT: blogs, entradas,
//!    comentarios, categorías, plantillas, miembros y el resto de tablas con blog_id o post_id),
//!    un tar de su carpeta generada, otro de sus imágenes subidas y un LEEME;
//! 3. DELETE FROM blogs, carpeta vacía con `.borrado` (Apache da 410), evento `blog_borrado` y
//!    portada regenerada.
//!
//! No toca la cuenta del dueño (eso es solo para el spam, ver cuarentena.rs).
//!
//! El servicio no corre como root y no puede usar sudo (NoNewPrivileges), así que lo deja todo en
//! su propia carpeta (`<data_dir>/copias/archivar`, 700) y el cron de root
//! deploy/cron-zonalibre-archivados lo mueve a /var/backups/zonalibre-archivados (root 700) y la copia
//! completa a /var/backups/zonalibre-puntuales, de donde claudiobox la recoge.

use crate::config::Config;
use crate::db::{self, Db};
use anyhow::{bail, Context, Result};
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};

/// Blogs que se están archivando ahora (para no lanzar dos veces el mismo)
fn en_curso() -> &'static Mutex<HashSet<String>> {
    static S: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(HashSet::new()))
}

pub fn carpeta(cfg: &Config) -> PathBuf {
    cfg.data_dir.join("copias").join("archivar")
}

fn crear_700(d: &Path) -> Result<()> {
    fs::create_dir_all(d).with_context(|| format!("no se puede crear {}", d.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(d, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Usuario, contraseña, host, puerto y base de la URL mysql://usuario:clave@host:puerto/base
struct Conexion {
    usuario: String,
    clave: String,
    host: String,
    puerto: String,
    base: String,
}

fn decodificar(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() && b[i + 1].is_ascii_hexdigit() && b[i + 2].is_ascii_hexdigit() {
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

fn conexion(url: &str) -> Result<Conexion> {
    let resto = url.strip_prefix("mysql://").or_else(|| url.strip_prefix("mariadb://")).context("ZL_DATABASE_URL no es mysql://")?;
    let (auth, sitio) = resto.rsplit_once('@').unwrap_or(("", resto));
    let (usuario, clave) = auth.split_once(':').unwrap_or((auth, ""));
    let (hostport, base) = sitio.split_once('/').unwrap_or((sitio, "zonalibre"));
    let base = base.split('?').next().unwrap_or("zonalibre");
    let (host, puerto) = hostport.rsplit_once(':').unwrap_or((hostport, "3306"));
    Ok(Conexion {
        usuario: decodificar(usuario),
        clave: decodificar(clave),
        host: host.to_string(),
        puerto: puerto.to_string(),
        base: base.to_string(),
    })
}

/// mysqldump con la contraseña en MYSQL_PWD (nunca en la línea de órdenes)
fn mysqldump(c: &Conexion) -> Command {
    let mut cmd = Command::new("mysqldump");
    cmd.env("MYSQL_PWD", &c.clave)
        .args(["-h", &c.host, "-P", &c.puerto, "-u", &c.usuario])
        .args(["--single-transaction", "--quick", "--no-tablespaces", "--default-character-set=utf8mb4"]);
    cmd
}

/// Ejecuta `cmd` metiendo su salida por `zstd` hasta `destino` (vía `destino.parcial`)
fn comprimido(mut cmd: Command, destino: &Path) -> Result<()> {
    let parcial = destino.with_extension("zst.parcial");
    let salida = File::create(&parcial)?;
    let mut origen = cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().context("no se pudo lanzar el volcado")?;
    let mut z = Command::new("zstd")
        .args(["-q", "-T2", "-10"])
        .stdin(Stdio::from(origen.stdout.take().context("sin salida")?))
        .stdout(Stdio::from(salida))
        .spawn()
        .context("no se pudo lanzar zstd")?;
    let o = origen.wait_with_output()?;
    let zs = z.wait()?;
    if !o.status.success() || !zs.success() {
        let _ = fs::remove_file(&parcial);
        bail!("falló el volcado de {}: {}", destino.display(), String::from_utf8_lossy(&o.stderr).trim());
    }
    fs::rename(&parcial, destino)?;
    Ok(())
}

/// Tablas (no vistas) de la base con esa columna
async fn tablas_con(db: &Db, columna: &str) -> Result<Vec<String>> {
    let t: Vec<String> = sqlx::query_scalar(
        "SELECT CAST(c.TABLE_NAME AS CHAR) FROM information_schema.COLUMNS c JOIN information_schema.TABLES t
           ON t.TABLE_SCHEMA = c.TABLE_SCHEMA AND t.TABLE_NAME = c.TABLE_NAME AND t.TABLE_TYPE = 'BASE TABLE'
         WHERE c.TABLE_SCHEMA = DATABASE() AND c.COLUMN_NAME = ? ORDER BY 1",
    )
    .bind(columna)
    .fetch_all(db)
    .await?;
    Ok(t.into_iter().filter(|n| n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')).collect())
}

/// Lo que hace falta saber del blog para el LEEME y el evento
struct Datos {
    blog: db::Blog,
    legacy: Option<i64>,
    entradas: i64,
    comentarios: i64,
    duenos: String,
}

/// Lanza el archivado en segundo plano (la copia completa tarda un par de minutos).
/// Devuelve error si ya se está archivando ese blog.
pub fn lanzar(cfg: Arc<Config>, db: Db, blog: db::Blog, admin_id: i64, admin: String) -> Result<()> {
    if !en_curso().lock().unwrap().insert(blog.name.clone()) {
        bail!("Ya se está archivando {}.", blog.name);
    }
    tokio::spawn(async move {
        let nombre = blog.name.clone();
        if let Err(e) = archivar(&cfg, &db, blog, admin_id, &admin).await {
            tracing::error!("no se pudo archivar {nombre}: {e:#}");
            crate::actividad::registrar(&db, "blog_archivar_error", Some(admin_id), None, &format!("{nombre}: {e:#}")).await;
        }
        en_curso().lock().unwrap().remove(&nombre);
    });
    Ok(())
}

pub async fn archivar(cfg: &Config, db: &Db, blog: db::Blog, admin_id: i64, admin: &str) -> Result<PathBuf> {
    crate::render::valid_blog_name(&blog.name).map_err(|e| anyhow::anyhow!(e))?;
    let legacy: Option<i64> = sqlx::query_scalar("SELECT legacy_mt_id FROM blogs WHERE id = ?").bind(blog.id).fetch_one(db).await?;
    let entradas: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM posts WHERE blog_id = ?").bind(blog.id).fetch_one(db).await?;
    let comentarios: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM comments c JOIN posts p ON p.id = c.post_id WHERE p.blog_id = ?")
        .bind(blog.id)
        .fetch_one(db)
        .await?;
    let duenos: Option<String> = sqlx::query_scalar(
        "SELECT GROUP_CONCAT(u.username ORDER BY u.username SEPARATOR ', ') FROM blog_members m JOIN users u ON u.id = m.user_id WHERE m.blog_id = ? AND m.role = 'owner'",
    )
    .bind(blog.id)
    .fetch_one(db)
    .await?;
    let d = Datos { blog, legacy, entradas, comentarios, duenos: duenos.unwrap_or_default() };
    let post_tablas = tablas_con(db, "post_id").await?;
    let blog_tablas = tablas_con(db, "blog_id").await?;
    let c = conexion(&cfg.database_url)?;

    let fecha = chrono::Local::now();
    let sello = fecha.format("%Y%m%d-%H%M").to_string();
    let raiz = carpeta(cfg);
    crear_700(&raiz)?;
    let final_dir = raiz.join(format!("{}-{sello}", d.blog.name));
    let dir = raiz.join(format!("{}-{sello}.parcial", d.blog.name));
    if final_dir.exists() || dir.exists() {
        bail!("ya hay una copia {} sin recoger", final_dir.display());
    }
    crear_700(&dir)?;
    let completa = format!("zonalibre-antes-archivar-{}-{sello}.sql.zst", d.blog.name);
    let (sites, uploads) = (cfg.sites_dir.join(&d.blog.name), cfg.uploads_dir.join(&d.blog.name));

    // 1 y 2: copias (procesos externos: fuera del hilo de tokio)
    {
        let (raiz, dir, completa) = (raiz.clone(), dir.clone(), completa.clone());
        let (sites, uploads, nombre, id) = (sites.clone(), uploads.clone(), d.blog.name.clone(), d.blog.id);
        let (post_tablas, blog_tablas) = (post_tablas.clone(), blog_tablas.clone());
        tokio::task::spawn_blocking(move || -> Result<()> {
            // 1. la base entera
            let mut cmd = mysqldump(&c);
            cmd.args(["--routines", "--triggers", &c.base]);
            comprimido(cmd, &raiz.join(&completa))?;
            // 2. solo las filas del blog, como INSERT
            let sql = dir.join(format!("zonalibre-{nombre}.sql"));
            let mut partes: Vec<(Vec<String>, String)> = vec![(vec!["blogs".into()], format!("id = {id}"))];
            partes.push((blog_tablas.clone(), format!("blog_id = {id}")));
            let solo_post: Vec<String> = post_tablas.iter().filter(|t| !blog_tablas.contains(t)).cloned().collect();
            if !solo_post.is_empty() {
                partes.push((solo_post, format!("post_id IN (SELECT id FROM posts WHERE blog_id = {id})")));
            }
            for (tablas, donde) in partes {
                let f = OpenOptions::new().create(true).append(true).open(&sql)?;
                let o = mysqldump(&c)
                    .args(["--no-create-info", "--skip-triggers", "--complete-insert", "--skip-add-locks", "--skip-disable-keys"])
                    .arg(format!("--where={donde}"))
                    .arg(&c.base)
                    .args(&tablas)
                    .stdout(Stdio::from(f))
                    .stderr(Stdio::piped())
                    .output()?;
                if !o.status.success() {
                    bail!("falló el volcado de {}: {}", tablas.join(", "), String::from_utf8_lossy(&o.stderr).trim());
                }
            }
            let z = Command::new("zstd").args(["-q", "-T2", "-10", "--rm"]).arg(&sql).status()?;
            if !z.success() {
                bail!("falló zstd con {}", sql.display());
            }
            // 3. las carpetas
            for (origen, tar) in [(&sites, "carpeta-generada.tar.zst"), (&uploads, "imagenes-subidas.tar.zst")] {
                if !origen.is_dir() {
                    continue;
                }
                let padre = origen.parent().context("carpeta sin padre")?;
                let mut cmd = Command::new("tar");
                cmd.arg("-C").arg(padre).args(["-cf", "-", &nombre]);
                comprimido(cmd, &dir.join(tar))?;
            }
            Ok(())
        })
        .await??;
    }

    // LEEME
    let b = &d.blog;
    let origen = d.legacy.map(|l| format!(", de Movable Type {l}")).unwrap_or_default();
    let imagenes = if uploads.is_dir() { "\n- imagenes-subidas.tar.zst: sus imágenes subidas (estaban en uploads/<blog>)." } else { "" };
    let carpeta_gen = if sites.is_dir() { "\n- carpeta-generada.tar.zst: las páginas que se servían en /var/www/zonalibre-blogs/." } else { "" };
    let leeme = format!(
        "Blog {nombre} (id {id}, «{titulo}»{origen})\n\
         archivado el {dia} por {admin} desde el panel de administración: no se ve (410), pero se\n\
         guarda por si acaso. {entradas} entradas, {comentarios} comentarios. Dueño(s): {duenos}.\n\
         - zonalibre-{nombre}.sql.zst: sus filas de la base zonalibre (blogs, entradas, comentarios,\n\
           categorías, plantillas, miembros, eventos, espacio... todas las tablas con blog_id o post_id).\n\
           Solo INSERT: para restaurar, cargarlo con mysql en la base zonalibre (si las filas de events\n\
           ya existen, quitar esa parte o usar --force), luego \"zonalibre build\" y quitar la marca\n\
           .borrado de su carpeta. El usuario dueño no se ha borrado ni desactivado.{carpeta_gen}{imagenes}\n\
         - Copia completa previa: /var/backups/zonalibre-puntuales/{completa}\n\
           (claudiobox la recoge y la borra del servidor: queda en ~/backups/zonalibre/puntuales/).\n",
        nombre = b.name,
        id = b.id,
        titulo = b.title,
        dia = fecha.format("%d/%m/%Y %H:%M"),
        entradas = d.entradas,
        comentarios = d.comentarios,
        duenos = if d.duenos.is_empty() { "ninguno" } else { &d.duenos },
    );
    fs::write(dir.join("LEEME.txt"), leeme)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for e in fs::read_dir(&dir)? {
            fs::set_permissions(e?.path(), fs::Permissions::from_mode(0o600))?;
        }
    }

    // 3. borrar, marcar como borrado (410), apuntarlo y regenerar la portada
    sqlx::query("DELETE FROM blogs WHERE id = ?").bind(b.id).execute(db).await?;
    crate::generator::remove_blog_dir(cfg, &b.name, false)?;
    fs::create_dir_all(&sites)?;
    fs::write(sites.join(".borrado"), "")?;
    fs::rename(&dir, &final_dir)?;
    crate::actividad::registrar(db, "blog_borrado", Some(admin_id), None, &format!("{} ({}), archivado por {admin}", b.name, b.title)).await;
    if let Err(e) = crate::portada::generar(cfg, db).await {
        tracing::warn!("no se pudo generar la portada: {e:#}");
    }
    tracing::info!("blog {} archivado por {admin} en {}", b.name, final_dir.display());
    Ok(final_dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn url_de_la_base() {
        let c = conexion("mysql://zl:a%40b:c@127.0.0.1:3307/zonalibre?ssl-mode=disabled").unwrap();
        assert_eq!((c.usuario.as_str(), c.clave.as_str(), c.host.as_str(), c.puerto.as_str(), c.base.as_str()), ("zl", "a@b:c", "127.0.0.1", "3307", "zonalibre"));
        let c = conexion("mysql://zonalibre@localhost/zl").unwrap();
        assert_eq!((c.usuario.as_str(), c.clave.as_str(), c.puerto.as_str(), c.base.as_str()), ("zonalibre", "", "3306", "zl"));
    }
}
