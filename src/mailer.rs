//! Envío de emails. De momento no hay servidor de correo configurado: el email se
//! escribe en el log (y en data/correo-saliente.log) para poder copiar el enlace.
//! Cuando haya SMTP se cambia solo esta función.

use crate::config::Config;
use std::io::Write;

pub async fn send(cfg: &Config, to: &str, subject: &str, body: &str) {
    tracing::info!("EMAIL para {to}: {subject}\n{body}");
    let _ = std::fs::create_dir_all(&cfg.data_dir);
    let path = cfg.data_dir.join("correo-saliente.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "---- {} para {to}\nAsunto: {subject}\n\n{body}\n", crate::db::now());
    }
}
