//! Registro de actividad para la página de monitorización (/admin/monitor).
//! Nunca hace fallar la acción que se registra: si no se puede apuntar, solo deja un aviso en el log.

use crate::db::Db;

pub async fn registrar(db: &Db, kind: &str, user_id: Option<i64>, blog_id: Option<i64>, detalle: &str) {
    registrar_ip(db, kind, user_id, blog_id, detalle, None).await
}

/// Igual, guardando la huella y la localización de la IP (nunca la IP)
pub async fn registrar_ip(db: &Db, kind: &str, user_id: Option<i64>, blog_id: Option<i64>, detalle: &str, ip: Option<&str>) {
    let detalle: String = detalle.chars().take(500).collect();
    let h = ip.map(crate::geo::huella).unwrap_or_default();
    if let Err(e) = sqlx::query("INSERT INTO events (kind, user_id, blog_id, detail, ip_hash, country, city) VALUES (?, ?, ?, ?, ?, ?, ?)")
        .bind(kind)
        .bind(user_id)
        .bind(blog_id)
        .bind(&detalle)
        .bind(if h.hash.is_empty() { None } else { Some(h.hash) })
        .bind(h.pais)
        .bind(h.ciudad)
        .execute(db)
        .await
    {
        tracing::warn!("no se pudo registrar la actividad {kind}: {e}");
    }
}
