mod actividad;
mod antispam;
mod archivar;
mod auth;
mod aviso;
mod bajas;
mod categorias;
mod cdn;
mod conexiones;
mod config;
mod cuarentena;
mod db;
mod enlaces;
mod feeds;
mod galerias;
mod generator;
mod geo;
mod importar;
mod import_html;
mod import_mt;
mod import_mt_templates;
mod mailer;
mod media;
mod mt;
mod nuevas;
mod og;
mod poster;
mod portada;
mod programadas;
mod render;
mod texturas;
mod themes;
mod traer_home;
mod versiones;
mod visitas;
mod web;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};

/// zonalibre: blogs estáticos con panel.
#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Arranca el panel (y en desarrollo también sirve los blogs).
    Serve,
    /// Regenera los ficheros estáticos de un blog, o de todos.
    Build {
        /// Nombre del blog; si se omite, todos.
        blog: Option<String>,
        /// Solo lo que cambió desde la última vez, como al guardar una entrada (un blog)
        #[arg(long)]
        cambios: bool,
    },
    /// Hace los pósteres que falten de los vídeos subidos o importados (con ffmpeg), de un blog o de todos.
    /// No regenera: después, `build`.
    Posteres {
        /// Nombre del blog; si se omite, todos.
        blog: Option<String>,
    },
    /// Regenera la portada de www (últimos posts)
    Portada,
    /// Publica ya las entradas programadas cuya hora ha pasado (el servicio lo hace solo cada minuto).
    PublicarProgramadas {
        /// Hacer como si fuera esta hora de Madrid (AAAA-MM-DD HH:MM), para pruebas
        #[arg(long)]
        reloj: Option<String>,
    },
    /// Separa otra vez el texto y la continuación («Continúa leyendo») de las entradas importadas de MT
    SepararContinuaciones {
        /// URL de la base antigua: mysql://usuario:clave@127.0.0.1/ZL_MT_37
        #[arg(long)]
        source: String,
    },
    /// Importa las categorías de Movable Type de los blogs ya importados
    ImportarCategorias {
        /// URL de la base antigua: mysql://usuario:clave@127.0.0.1/ZL_MT_37
        #[arg(long)]
        source: String,
    },
    /// Importa las plantillas propias de Movable Type y pasa esos blogs al modo "plantilla propia".
    ImportMtTemplates {
        #[arg(long)]
        source: String,
        /// Solo estos blogs (separados por comas)
        #[arg(long, value_delimiter = ',')]
        only: Vec<String>,
        /// También los blogs con plantillas genéricas
        #[arg(long)]
        all: bool,
        /// Carpeta de los blogs antiguos (para tomar la hoja de estilos publicada)
        #[arg(long)]
        legacy_root: Option<std::path::PathBuf>,
        /// Regenerar los blogs al terminar
        #[arg(long)]
        build: bool,
    },
    /// Vuelve a sanear el HTML de todas las entradas con las reglas actuales (y regenera los blogs).
    Resanitize {
        #[arg(long)]
        build: bool,
        /// Solo las entradas de este blog
        #[arg(long)]
        blog: Option<String>,
    },
    /// Lee lo nuevo del log de Apache y actualiza las visitas.
    IngestLog {
        #[arg(long, default_value = "/var/log/apache2/zonalibre-blogs.log")]
        file: std::path::PathBuf,
    },
    /// Rellena los lectores de cada entrada con logs de Apache ya leídos (sin sumar visitas).
    /// Sin ficheros, lee la entrada estándar (p. ej. `zcat zonalibre-blogs.log.2.gz | zonalibre rellenar-lectores`).
    RellenarLectores {
        ficheros: Vec<std::path::PathBuf>,
    },
    /// Sustituye las IPs guardadas en los comentarios por su huella y su localización.
    AnonimizarIps,
    /// Aviso por correo a los usuarios antiguos de Movable Type (sin --enviar ni --prueba no envía nada).
    AvisoAntiguos {
        /// Mandar una tanda
        #[arg(long)]
        enviar: bool,
        /// Correos de la tanda
        #[arg(long, default_value_t = 250)]
        limite: usize,
        /// Mandárselo solo a este usuario (con sus blogs), sin contarlo como enviado
        #[arg(long)]
        prueba: Option<String>,
    },
    /// Da de baja de los avisos por correo a un email (respuestas «baja», rebotes, quejas).
    Baja {
        email: String,
        /// respuesta, rebote o queja
        #[arg(long, default_value = "respuesta")]
        motivo: String,
    },
    /// Marca a un usuario como administrador.
    MakeAdmin { usuario: String },
    /// Purga la caché de Cloudflare de unos hosts (p. ej. roge.zonalibre.org). Ver cdn.rs.
    CdnPurgar {
        #[arg(required = true)]
        hosts: Vec<String>,
    },
    /// Recupera un blog de Movable Type del que solo queda el HTML publicado (sin base de datos):
    /// entradas con su dirección de siempre, comentarios (el spam, aparte), categorías e imágenes.
    ImportarHtmlMt {
        /// Carpeta del blog viejo (p. ej. /opt/zonalibre/mtzl38/www/html/blog/jasp)
        dir: std::path::PathBuf,
        /// Nombre del blog nuevo (subdominio)
        blog: String,
        /// Título (si no, el de la cabecera o el feed viejos)
        #[arg(long)]
        titulo: Option<String>,
        /// Usuario dueño si no hay ninguna cuenta con el nombre del autor (si no, el primer administrador)
        #[arg(long)]
        dueno: Option<String>,
        /// Solo leer y contar, sin escribir nada
        #[arg(long)]
        prueba: bool,
        /// Generar el blog al terminar
        #[arg(long)]
        build: bool,
    },
    /// Trae a la carpeta de cada blog los ficheros que sus entradas y su aspecto cargan de los
    /// directorios personales antiguos (https://www.zonalibre.org/~usuario/…) y reescribe las URLs.
    /// Copia, no borra nada. Después, `build` de los blogs que diga.
    TraerHome {
        /// Carpeta de los directorios personales
        #[arg(long, default_value = "/opt/zonalibre/home")]
        home: std::path::PathBuf,
        /// En vez de /~usuario/, las copias de los blogs antiguos (www.zonalibre.org/blog/<carpeta>/…),
        /// buscadas en estas carpetas por orden (separadas por comas)
        #[arg(long, value_delimiter = ',')]
        blogs_antiguos: Vec<std::path::PathBuf>,
        /// Dónde está ahora lo de un usuario o carpeta: usuario[/prefijo]=carpeta (se puede repetir)
        #[arg(long)]
        alias: Vec<String>,
        /// Solo este blog
        #[arg(long)]
        blog: Option<String>,
        /// Rutas que no se traen, usuario/carpeta/ (separadas por comas)
        #[arg(long, value_delimiter = ',')]
        excluir: Vec<String>,
        /// Solo contar, sin escribir nada
        #[arg(long)]
        prueba: bool,
    },
    /// Importa una carpeta de fotos como álbum de un blog: las fotos van a su galería
    /// (imagenes/galerias/<album>/, con miniaturas) y al generar el blog sale /galerias/<album>/.
    ImportarAlbum {
        /// Carpeta con las fotos (no se toca)
        dir: std::path::PathBuf,
        blog: String,
        /// Nombre del álbum en la dirección (por defecto, el de la carpeta)
        #[arg(long)]
        album: Option<String>,
        /// Título (por defecto, el nombre de la carpeta)
        #[arg(long)]
        titulo: Option<String>,
        #[arg(long, default_value = "")]
        descripcion: String,
    },
    /// Importa los blogs de Movable Type (base antigua).
    ImportMt {
        /// URL de la base antigua: mysql://usuario:clave@127.0.0.1/ZL_MT_37
        #[arg(long)]
        source: String,
        /// Carpeta de los blogs antiguos, para comprobar las URLs (p. ej. /opt/zonalibre/produccion/www/html/blog)
        #[arg(long)]
        legacy_root: Option<std::path::PathBuf>,
        /// Importar solo estas carpetas (separadas por comas)
        #[arg(long, value_delimiter = ',')]
        only: Vec<String>,
        /// Borrar lo importado antes y volver a importar
        #[arg(long)]
        reset: bool,
        /// Generar los blogs al terminar
        #[arg(long)]
        build: bool,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(format!("{},html5ever=error", std::env::var("RUST_LOG").unwrap_or_else(|_| "info".into())))
        .init();
    let cli = Cli::parse(); // primero, para que --help y --version no necesiten la base
    let cfg = config::Config::from_env();
    anyhow::ensure!(!cfg.ip_key.is_empty(), "falta ZL_IP_KEY (clave para las huellas de IP)");
    geo::configurar(&cfg.ip_key, &cfg.geoip_path);
    db::configurar_comentarios(cfg.comentarios);
    cdn::configurar(&cfg);
    let db = db::connect(&cfg.database_url).await.context("conectando a MariaDB (ZL_DATABASE_URL)")?;
    std::fs::create_dir_all(&cfg.sites_dir)?;
    match cli.cmd {
        Cmd::Serve => web::serve(cfg, db).await?,
        Cmd::Portada => portada::generar(&cfg, &db).await?,
        Cmd::PublicarProgramadas { reloj } => {
            let reloj = match reloj { Some(r) => programadas::leer(&r).map_err(anyhow::Error::msg)?, None => None };
            let n = programadas::publicar_las_que_tocan(&cfg, &db, reloj).await?;
            println!("{n} entradas programadas publicadas");
        }
        Cmd::SepararContinuaciones { source } => {
            let (h, sal) = import_mt::separar_continuaciones(&db, &source).await?;
            println!("{h} entradas separadas en comienzo y continuación, {sal} saltadas (editadas después de importar)");
        }
        Cmd::ImportarCategorias { source } => {
            let (c, a) = import_mt::categorias(&db, &source).await?;
            println!("{c} categorías nuevas, {a} asignaciones a entradas");
        }
        Cmd::Posteres { blog } => {
            if !poster::hay_ffmpeg() {
                anyhow::bail!("no está ffmpeg (apt install ffmpeg)");
            }
            let nombres: Vec<String> = match blog {
                Some(name) => vec![db::blog_by_name(&db, &name).await?.context("ese blog no existe")?.name],
                None => sqlx::query_scalar("SELECT name FROM blogs ORDER BY id").fetch_all(&db).await?,
            };
            let t = std::time::Instant::now();
            let cfg2 = cfg.clone();
            let (bien, mal) = tokio::task::spawn_blocking(move || {
                let (mut b, mut m) = (0, 0);
                for n in nombres {
                    let (x, y) = poster::rellenar_blog(&cfg2, &n);
                    if x + y > 0 {
                        println!("{n}: {x} pósteres, {y} vídeos sin póster");
                    }
                    b += x;
                    m += y;
                }
                (b, m)
            })
            .await?;
            println!("{bien} pósteres listos y {mal} vídeos sin póster en {:.1}s", t.elapsed().as_secs_f64());
        }
        Cmd::Build { blog, cambios } => {
            let ids: Vec<i64> = match blog {
                Some(name) => vec![db::blog_by_name(&db, &name).await?.context("ese blog no existe")?.id],
                None => sqlx::query_scalar("SELECT id FROM blogs ORDER BY id").fetch_all(&db).await?,
            };
            if ids.len() == 1 && cambios {
                generator::actualizar_blog(&cfg, &db, ids[0]).await?;
            } else if ids.len() == 1 {
                generator::build_blog(&cfg, &db, ids[0]).await?;
            } else {
                // todos: en paralelo, un blog por núcleo; la portada, una vez al final
                generator::SIN_PORTADA.store(true, std::sync::atomic::Ordering::Relaxed);
                let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
                let t = std::time::Instant::now();
                let sem = std::sync::Arc::new(tokio::sync::Semaphore::new(n));
                let mut tareas = tokio::task::JoinSet::new();
                for id in ids.clone() {
                    let (cfg, db, sem) = (cfg.clone(), db.clone(), sem.clone());
                    tareas.spawn(async move {
                        let _permiso = sem.acquire_owned().await;
                        (id, generator::build_blog(&cfg, &db, id).await)
                    });
                }
                let mut fallos = 0;
                while let Some(r) = tareas.join_next().await {
                    if let Ok((id, Err(e))) = r {
                        fallos += 1;
                        eprintln!("error generando el blog {id}: {e:#}");
                    }
                }
                generator::SIN_PORTADA.store(false, std::sync::atomic::Ordering::Relaxed);
                portada::generar(&cfg, &db).await?;
                println!("{} blogs generados en {:.1?} con {n} a la vez ({fallos} con error)", ids.len(), t.elapsed());
                anyhow::ensure!(fallos == 0, "{fallos} blogs no se pudieron generar");
            }
        }
        Cmd::ImportMt { source, legacy_root, only, reset, build } => {
            let opts = import_mt::Opts { source, legacy_root, only, reset, sites_dir: Some(cfg.sites_dir.clone()) };
            let t = std::time::Instant::now();
            let st = import_mt::run(&db, &opts).await?;
            println!("Importación terminada en {:?}: {st:#?}", t.elapsed());
            if build {
                let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM blogs WHERE legacy_mt_id IS NOT NULL ORDER BY id").fetch_all(&db).await?;
                for (i, id) in ids.iter().enumerate() {
                    if let Err(e) = generator::build_blog(&cfg, &db, *id).await {
                        eprintln!("error generando blog {id}: {e:#}");
                    }
                    if (i + 1) % 200 == 0 {
                        println!("generados {}/{}", i + 1, ids.len());
                    }
                }
                println!("Generados {} blogs en {:?}", ids.len(), t.elapsed());
            }
        }
        Cmd::ImportarAlbum { dir, blog, album, titulo, descripcion } => {
            let carpeta = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let slug = album.unwrap_or_else(|| render::slugify(&carpeta));
            let titulo = titulo.unwrap_or_else(|| galerias::titulo_de(&carpeta));
            let (n, fuera) = galerias::importar(&cfg, &db, &blog, &dir, &slug, &titulo, &descripcion).await?;
            for f in &fuera {
                println!("NO_IMPORTADO\t{f}");
            }
            println!("ALBUM\t{slug}\t{n}\t{titulo}");
        }
        Cmd::TraerHome { home, blogs_antiguos, alias, blog, excluir, prueba } => {
            let (modo, raices) = if blogs_antiguos.is_empty() { (traer_home::Modo::Home, vec![home]) } else { (traer_home::Modo::Blogs, blogs_antiguos) };
            let alias = alias
                .iter()
                .map(|a| a.split_once('=').map(|(k, v)| (k.trim_matches('/').to_string(), std::path::PathBuf::from(v))).context("--alias usuario[/prefijo]=carpeta"))
                .collect::<Result<Vec<_>>>()?;
            let inf = traer_home::run(&cfg, &db, &traer_home::Opts { modo, raices, alias, blog, excluir, prueba }).await?;
            for p in &inf.pendientes {
                println!("PENDIENTE\t{}\t{}\t{}\t{}", p.blog, p.donde, p.motivo, p.url);
            }
            for (b, n) in &inf.copiados {
                println!("COPIADOS\t{b}\t{n}");
            }
            println!(
                "{}{} ficheros copiados, {} entradas, {} plantillas y {} ajustes cambiados, {} pendientes. Blogs: {}",
                if prueba { "(prueba) " } else { "" },
                inf.copiados.values().sum::<usize>(),
                inf.entradas,
                inf.plantillas,
                inf.ajustes,
                inf.pendientes.len(),
                inf.blogs.join(" ")
            );
        }
        Cmd::ImportarHtmlMt { dir, blog, titulo, dueno, prueba, build } => {
            let o = import_html::Opts { dir, blog: blog.clone(), titulo, dueno, prueba };
            let (leido, inf) = import_html::run(&cfg, &db, &o).await?;
            print!("{}", import_html::resumen(&leido));
            if prueba {
                println!("(prueba: no se ha escrito nada)");
                return Ok(());
            }
            println!(
                "{}: {} entradas publicadas y {} borradores nuevos ({} ya estaban), {} comentarios ({} como spam), {} imágenes",
                if inf.blog_nuevo { "Blog creado" } else { "Blog completado" },
                inf.publicadas,
                inf.borradores,
                inf.ya_estaban,
                inf.comentarios,
                inf.spam,
                inf.imagenes
            );
            if inf.dueno_es_el_autor {
                println!("Dueño: {} (la cuenta del autor)", inf.dueno);
            } else {
                println!("AVISO: ninguna cuenta se llama como el autor; dueño: {}", inf.dueno);
            }
            for q in &inf.enlaces_quitados {
                println!("enlace quitado (no es una imagen ni una entrada, o ya no está): {q}");
            }
            if build {
                let id = db::blog_by_name(&db, &blog).await?.context("blog")?.id;
                generator::build_blog(&cfg, &db, id).await?;
                println!("generado");
            }
        }
        Cmd::ImportMtTemplates { source, only, all, legacy_root, build } => {
            let hechos = import_mt_templates::run(&db, &import_mt_templates::Opts { source, only, all, legacy_root }).await?;
            println!("{} blogs con plantilla propia", hechos.len());
            if build {
                for name in &hechos {
                    let id = db::blog_by_name(&db, name).await?.context("blog")?.id;
                    if let Err(e) = generator::build_blog(&cfg, &db, id).await {
                        eprintln!("error generando {name}: {e:#}");
                    }
                }
                println!("generados");
            }
        }
        Cmd::Resanitize { build, blog } => {
            let filas: Vec<(i64, String, String)> = match &blog {
                Some(b) => sqlx::query_as("SELECT p.id, p.format, p.body_source FROM posts p JOIN blogs b ON b.id = p.blog_id WHERE b.name = ?").bind(b).fetch_all(&db).await?,
                None => sqlx::query_as("SELECT id, format, body_source FROM posts").fetch_all(&db).await?,
            };
            let mut cambiadas = 0;
            for (id, format, src) in &filas {
                let (html, mas) = render::post_html_partido(format, src);
                let r = sqlx::query("UPDATE posts SET body_html = ?, body_more_html = ? WHERE id = ? AND (body_html <> ? OR NOT (body_more_html <=> ?))")
                    .bind(&html)
                    .bind(&mas)
                    .bind(id)
                    .bind(&html)
                    .bind(&mas)
                    .execute(&db)
                    .await?;
                cambiadas += r.rows_affected();
            }
            println!("{} entradas revisadas, {cambiadas} con HTML nuevo", filas.len());
            if build {
                let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM blogs ORDER BY id").fetch_all(&db).await?;
                for (i, id) in ids.iter().enumerate() {
                    if let Err(e) = generator::build_blog(&cfg, &db, *id).await {
                        eprintln!("error generando blog {id}: {e:#}");
                    }
                    if (i + 1) % 200 == 0 {
                        println!("generados {}/{}", i + 1, ids.len());
                    }
                }
                println!("generados {} blogs", ids.len());
            }
        }
        Cmd::IngestLog { file } => {
            let n = visitas::ingest(&db, &file).await?;
            println!("{n} líneas nuevas procesadas");
        }
        Cmd::RellenarLectores { ficheros } => {
            let textos: Vec<String> = if ficheros.is_empty() {
                let mut t = String::new();
                std::io::Read::read_to_string(&mut std::io::stdin(), &mut t)?;
                vec![t]
            } else {
                ficheros.iter().map(|f| std::fs::read(f).map(|b| String::from_utf8_lossy(&b).into_owned())).collect::<Result<_, _>>()?
            };
            for t in textos {
                let n = visitas::rellenar_lectores(&db, &t).await?;
                println!("{n} lectores (blog, página, visitante) guardados");
            }
        }
        Cmd::AnonimizarIps => {
            let mut total = 0u64;
            loop {
                // una IP tiene "." o ":"; una huella son 16 caracteres hexadecimales
                let filas: Vec<(i64, String)> =
                    sqlx::query_as("SELECT id, ip FROM comments WHERE ip LIKE '%.%' OR ip LIKE '%:%' LIMIT 5000").fetch_all(&db).await?;
                if filas.is_empty() {
                    break;
                }
                let mut tx = db.begin().await?;
                for (id, ip) in &filas {
                    let h = geo::huella(ip);
                    sqlx::query("UPDATE comments SET ip = ?, country = ?, city = ? WHERE id = ?")
                        .bind(&h.hash)
                        .bind(&h.pais)
                        .bind(&h.ciudad)
                        .bind(id)
                        .execute(&mut *tx)
                        .await?;
                }
                tx.commit().await?;
                total += filas.len() as u64;
                println!("{total} comentarios convertidos");
            }
            println!("hecho: {total} IPs sustituidas por su huella");
        }
        Cmd::AvisoAntiguos { enviar, limite, prueba } => aviso::ejecutar(&cfg, &db, enviar, limite, prueba).await?,
        Cmd::Baja { email, motivo } => {
            anyhow::ensure!(["respuesta", "rebote", "queja"].contains(&motivo.as_str()), "motivo: respuesta, rebote o queja");
            let uid: Option<i64> = sqlx::query_scalar("SELECT id FROM users WHERE email = ?")
                .bind(email.trim().to_lowercase())
                .fetch_optional(&db)
                .await?;
            let uid = uid.context("no hay ningún usuario con ese email")?;
            if bajas::dar_de_baja(&db, uid, &motivo).await? {
                println!("baja apuntada ({motivo})");
            } else {
                println!("ya estaba de baja");
            }
        }
        Cmd::CdnPurgar { hosts } => {
            anyhow::ensure!(cdn::activo(), "Cloudflare no está configurado (ZL_CF_TOKEN y ZL_CF_ZONE)");
            hosts.iter().for_each(|h| cdn::host_cambiado(h));
        }
        Cmd::MakeAdmin { usuario } => {
            let r = sqlx::query("UPDATE users SET is_admin = 1, email_verified = 1 WHERE username = ?")
                .bind(&usuario)
                .execute(&db)
                .await?;
            anyhow::ensure!(r.rows_affected() == 1, "no existe el usuario {usuario}");
            println!("{usuario} ahora es administrador");
        }
    }
    // las purgas de Cloudflare apuntadas al regenerar (en el servidor las manda una tarea)
    cdn::vaciar().await;
    Ok(())
}
