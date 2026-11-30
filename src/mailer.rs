//! Envío de emails.
//!
//! Si hay `ZL_SMTP_URL` se envía por SMTP, por ejemplo:
//!   smtp://usuario:clave@smtp-relay.brevo.com:587?tls=required  (STARTTLS)
//! Hetzner bloquea la salida por los puertos 25 y 465: usar 587 (o 2525).
//! Una `@` dentro del usuario se escribe `%40`.
//! y el remitente sale de `ZL_MAIL_FROM` ("zonalibre <no-responder@zonalibre.org>").
//! Si no hay SMTP (desarrollo), el email se escribe en <data_dir>/correo-saliente.log.

use crate::config::Config;
use lettre::message::{header::ContentType, Mailbox};
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use std::io::Write;
use std::sync::OnceLock;

fn transport(url: &str) -> Option<&'static AsyncSmtpTransport<Tokio1Executor>> {
    static T: OnceLock<Option<AsyncSmtpTransport<Tokio1Executor>>> = OnceLock::new();
    T.get_or_init(|| match AsyncSmtpTransport::<Tokio1Executor>::from_url(url) {
        Ok(b) => Some(b.timeout(Some(std::time::Duration::from_secs(20))).build()),
        Err(e) => {
            tracing::error!("ZL_SMTP_URL no válida: {e}");
            None
        }
    })
    .as_ref()
}

pub async fn send(cfg: &Config, to: &str, subject: &str, body: &str) {
    if let Some(url) = &cfg.smtp_url {
        match send_smtp(cfg, url, to, subject, body).await {
            Ok(()) => {
                tracing::info!("email enviado a {to}: {subject}");
                return;
            }
            Err(e) => tracing::error!("no se pudo enviar el email a {to}: {e:#}"),
        }
    }
    // sin SMTP (o si ha fallado): al log, para poder recuperar el enlace a mano
    tracing::info!("EMAIL (no enviado) para {to}: {subject}");
    let _ = std::fs::create_dir_all(&cfg.data_dir);
    let path = cfg.data_dir.join("correo-saliente.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "---- {} para {to}\nAsunto: {subject}\n\n{body}\n", crate::db::now());
    }
}

async fn send_smtp(cfg: &Config, url: &str, to: &str, subject: &str, body: &str) -> anyhow::Result<()> {
    let t = transport(url).ok_or_else(|| anyhow::anyhow!("SMTP mal configurado"))?;
    let from: Mailbox = cfg.mail_from.parse()?;
    let msg = Message::builder()
        .from(from)
        .to(to.parse()?)
        .subject(subject)
        .header(ContentType::TEXT_PLAIN)
        .body(body.to_string())?;
    t.send(msg).await?;
    Ok(())
}
