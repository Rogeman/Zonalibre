//! Envío de emails.
//!
//! Si hay `ZL_SMTP_URL` se envía por SMTP, por ejemplo:
//!   smtp://usuario:clave@smtp-relay.brevo.com:587?tls=required  (STARTTLS)
//! Hetzner bloquea la salida por los puertos 25 y 465: usar 587 (o 2525).
//! Una `@` dentro del usuario se escribe `%40`.
//! y el remitente sale de `ZL_MAIL_FROM` ("zonalibre <no-responder@zonalibre.org>").
//! Si no hay SMTP (desarrollo), el email se escribe en <data_dir>/correo-saliente.log.

use crate::config::Config;
use lettre::message::header::{ContentType, HeaderName, HeaderValue};
use lettre::message::{Mailbox, MultiPart};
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

/// Correos de la cuenta (confirmar email, recuperar contraseña).
pub async fn send(cfg: &Config, to: &str, subject: &str, body: &str) {
    enviar(cfg, to, subject, body, None).await;
}

/// Avisos (correos que no ha pedido el usuario): van en texto y HTML (multipart/alternative) y
/// llevan el enlace de baja `baja` en las cabeceras List-Unsubscribe y List-Unsubscribe-Post
/// (RFC 8058) para el botón «Cancelar suscripción» de Gmail, Yahoo u Outlook. El enlace también
/// tiene que ir en el texto. Ver crate::bajas. Devuelve true si salió por SMTP.
pub async fn send_aviso(cfg: &Config, to: &str, subject: &str, texto: &str, html: &str, baja: &str) -> bool {
    enviar(cfg, to, subject, texto, Some((html, baja))).await
}

async fn enviar(cfg: &Config, to: &str, subject: &str, body: &str, aviso: Option<(&str, &str)>) -> bool {
    if let Some(url) = &cfg.smtp_url {
        match send_smtp(cfg, url, to, subject, body, aviso).await {
            Ok(()) => {
                tracing::info!("email enviado a {to}: {subject}");
                return true;
            }
            Err(e) => tracing::error!("no se pudo enviar el email a {to}: {e:#}"),
        }
    }
    // sin SMTP (o si ha fallado): al log, para poder recuperar el enlace a mano
    tracing::info!("EMAIL (no enviado) para {to}: {subject}");
    let _ = std::fs::create_dir_all(&cfg.data_dir);
    let path = cfg.data_dir.join("correo-saliente.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let baja = aviso.map(|(_, b)| format!("List-Unsubscribe: <{b}>\n")).unwrap_or_default();
        let _ = writeln!(f, "---- {} para {to}\n{baja}Asunto: {subject}\n\n{body}\n", crate::db::now());
    }
    false
}

async fn send_smtp(cfg: &Config, url: &str, to: &str, subject: &str, body: &str, aviso: Option<(&str, &str)>) -> anyhow::Result<()> {
    let t = transport(url).ok_or_else(|| anyhow::anyhow!("SMTP mal configurado"))?;
    let from: Mailbox = cfg.mail_from.parse()?;
    let b = Message::builder().from(from.clone()).to(to.parse()?).subject(subject);
    let msg = match aviso {
        None => b.header(ContentType::TEXT_PLAIN).body(body.to_string())?,
        // el enlace (un clic) y, de reserva, un correo a nuestra dirección con asunto «baja»
        Some((html, baja)) => b
            .raw_header(HeaderValue::new(HeaderName::new_from_ascii_str("List-Unsubscribe"), format!("<{baja}>, <mailto:{}?subject=baja>", from.email)))
            .raw_header(HeaderValue::new(HeaderName::new_from_ascii_str("List-Unsubscribe-Post"), "List-Unsubscribe=One-Click".into()))
            .multipart(MultiPart::alternative_plain_html(body.to_string(), html.to_string()))?,
    };
    t.send(msg).await?;
    Ok(())
}
