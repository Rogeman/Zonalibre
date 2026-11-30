//! Bajas de los avisos por correo (p. ej. el correo a los usuarios antiguos de Movable Type).
//!
//! Cada aviso lleva un enlace de baja firmado, único por usuario y sin caducidad:
//!   {panel}/baja?t={uid}.{firma}
//! y las cabeceras `List-Unsubscribe` / `List-Unsubscribe-Post` (RFC 8058) para que Gmail,
//! Yahoo u Outlook muestren su botón «Cancelar suscripción», que hace un POST a esa dirección.
//! La baja queda en `users.no_escribir`; quien la tiene no recibe más avisos (los correos de su
//! cuenta, como recuperar la contraseña, sí).

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

fn firma(clave: &str, uid: i64) -> String {
    let mut m = <Hmac<Sha256> as KeyInit>::new_from_slice(format!("bajas-v1:{clave}").as_bytes()).expect("clave HMAC");
    m.update(uid.to_string().as_bytes());
    hex::encode(&m.finalize().into_bytes()[..12])
}

/// Token "{uid}.{firma}" para el enlace de baja.
pub fn token(clave: &str, uid: i64) -> String {
    format!("{uid}.{}", firma(clave, uid))
}

/// El usuario del token, si la firma es buena.
pub fn verificar(clave: &str, t: &str) -> Option<i64> {
    let (uid, f) = t.trim().split_once('.')?;
    let uid: i64 = uid.parse().ok()?;
    let buena = firma(clave, uid);
    // comparación en tiempo constante
    (f.len() == buena.len() && f.bytes().zip(buena.bytes()).fold(0u8, |a, (x, y)| a | (x ^ y)) == 0).then_some(uid)
}

#[allow(dead_code)] // lo usará el envío del aviso a los usuarios antiguos
pub fn enlace(panel_url: &str, clave: &str, uid: i64) -> String {
    format!("{panel_url}/baja?t={}", token(clave, uid))
}

/// Marca la baja (si no la tenía ya). Devuelve true si es nueva.
/// Motivos: "enlace", "un_clic", "respuesta", "rebote", "queja".
pub async fn dar_de_baja(db: &crate::db::Db, uid: i64, motivo: &str) -> anyhow::Result<bool> {
    let r = sqlx::query("UPDATE users SET no_escribir = ?, no_escribir_motivo = ? WHERE id = ? AND no_escribir IS NULL")
        .bind(crate::db::now())
        .bind(motivo)
        .bind(uid)
        .execute(db)
        .await?;
    Ok(r.rows_affected() == 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn el_token_solo_vale_para_su_usuario() {
        let t = token("clave", 42);
        assert_eq!(verificar("clave", &t), Some(42));
        assert_eq!(verificar("otra", &t), None);
        let (_, f) = t.split_once('.').unwrap();
        assert_eq!(verificar("clave", &format!("43.{f}")), None);
        assert_eq!(verificar("clave", "42"), None);
        assert_eq!(verificar("clave", "x.y"), None);
        assert_eq!(verificar("clave", &format!("42.{}", &f[..10])), None);
    }
}
