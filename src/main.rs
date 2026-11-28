mod auth;
mod config;
mod db;
mod generator;
mod mailer;
mod media;
mod render;
mod themes;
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
    },
    /// Marca a un usuario como administrador.
    MakeAdmin { usuario: String },
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(std::env::var("RUST_LOG").unwrap_or_else(|_| "info".into()))
        .init();
    let cli = Cli::parse(); // primero, para que --help y --version no necesiten la base
    let cfg = config::Config::from_env();
    let db = db::connect(&cfg.database_url).await.context("conectando a MariaDB (ZL_DATABASE_URL)")?;
    std::fs::create_dir_all(&cfg.sites_dir)?;
    match cli.cmd {
        Cmd::Serve => web::serve(cfg, db).await?,
        Cmd::Build { blog } => {
            let ids: Vec<i64> = match blog {
                Some(name) => vec![db::blog_by_name(&db, &name).await?.context("ese blog no existe")?.id],
                None => sqlx::query_scalar("SELECT id FROM blogs ORDER BY id").fetch_all(&db).await?,
            };
            for id in ids {
                generator::build_blog(&cfg, &db, id).await?;
            }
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
    Ok(())
}
