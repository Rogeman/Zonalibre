//! Página de baja de los avisos por correo (ver crate::bajas).
//!
//! GET /baja?t=… enseña un botón (los antivirus y previsualizadores de correo abren los enlaces
//! solos, así que un GET no da de baja). POST /baja?t=… la apunta: desde ese botón, o directamente
//! desde el botón «Cancelar suscripción» de Gmail/Yahoo/Outlook (RFC 8058, cuerpo
//! `List-Unsubscribe=One-Click`, sin Origin ni cookies: el token firmado es la autorización).

use super::{page, AppError, AppState};
use axum::extract::{Query, State};
use axum::response::Response;
use minijinja::context;
use serde::Deserialize;

type R = Result<Response, AppError>;

#[derive(Deserialize)]
pub struct BajaQ {
    #[serde(default)]
    t: String,
}

fn no_valido() -> R {
    page("message.html", context! {
        title => "Enlace no válido",
        message => "Este enlace de baja no es válido. Si no quieres que te escribamos, contesta «baja» a nuestro correo o escribe a hola@zonalibre.org.",
    })
}

pub async fn form(State(st): State<AppState>, Query(q): Query<BajaQ>) -> R {
    let Some(uid) = crate::bajas::verificar(&st.cfg.ip_key, &q.t) else { return no_valido() };
    let ya: Option<Option<chrono::NaiveDateTime>> = sqlx::query_scalar("SELECT no_escribir FROM users WHERE id = ?")
        .bind(uid)
        .fetch_optional(&st.db)
        .await?;
    let Some(ya) = ya else { return no_valido() };
    page("baja.html", context! { t => q.t, ya => ya.is_some() })
}

pub async fn baja(State(st): State<AppState>, Query(q): Query<BajaQ>, cuerpo: String) -> R {
    let Some(uid) = crate::bajas::verificar(&st.cfg.ip_key, &q.t) else { return no_valido() };
    let motivo = if cuerpo.contains("List-Unsubscribe=One-Click") { "un_clic" } else { "enlace" };
    if crate::bajas::dar_de_baja(&st.db, uid, motivo).await? {
        tracing::info!("baja de los avisos por correo ({motivo}): usuario {uid}");
    }
    page("message.html", context! {
        title => "Hecho",
        message => "No te volveremos a escribir. Tu blog sigue en su sitio; si algún día quieres borrarlo, entra en el panel y hazlo desde sus ajustes, o escríbenos a hola@zonalibre.org.",
    })
}
