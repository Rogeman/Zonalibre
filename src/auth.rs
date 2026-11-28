//! Contraseñas, sesiones y tokens.

use crate::db::{self, User, USER_COLS};
use anyhow::{anyhow, Result};
use argon2::password_hash::{phc::PasswordHash, PasswordHasher, PasswordVerifier};
use argon2::Argon2;
use sha2::{Digest, Sha256};
use crate::db::Db;

pub const SESSION_COOKIE: &str = "zl_sesion";
pub const SESSION_DAYS: i64 = 30;

pub fn hash_password(pw: &str) -> Result<String> {
    Argon2::default()
        .hash_password(pw.as_bytes())
        .map(|h| h.to_string())
        .map_err(|e| anyhow!("hash: {e}"))
}

pub fn verify_password(pw: &str, hash: &str) -> bool {
    match PasswordHash::new(hash) {
        Ok(h) => Argon2::default().verify_password(pw.as_bytes(), &h).is_ok(),
        Err(_) => false,
    }
}

/// Token aleatorio de 32 bytes en hex.
pub fn random_token() -> String {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).expect("sin fuente de aleatoriedad");
    hex::encode(b)
}

pub fn sha(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}

/// Comparación en tiempo constante.
pub fn ct_eq(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn expires(days: i64) -> chrono::NaiveDateTime {
    db::now() + chrono::Duration::days(days)
}

/// Crea una sesión y devuelve el token que va en la cookie.
pub async fn create_session(db: &Db, user_id: i64) -> Result<String> {
    let token = random_token();
    sqlx::query("INSERT INTO sessions (token_hash, user_id, csrf, expires_at) VALUES (?, ?, ?, ?)")
        .bind(sha(&token))
        .bind(user_id)
        .bind(random_token())
        .bind(expires(SESSION_DAYS))
        .execute(db)
        .await?;
    // limpieza de sesiones caducadas
    sqlx::query("DELETE FROM sessions WHERE expires_at < ?").bind(db::now()).execute(db).await?;
    Ok(token)
}

pub struct Session {
    pub user: User,
    pub csrf: String,
    pub token_hash: String,
}

pub async fn load_session(db: &Db, token: &str) -> Result<Option<Session>> {
    let th = sha(token);
    let row: Option<(i64, String)> = sqlx::query_as(
        "SELECT user_id, csrf FROM sessions WHERE token_hash = ? AND expires_at > ?",
    )
    .bind(&th)
    .bind(db::now())
    .fetch_optional(db)
    .await?;
    let Some((uid, csrf)) = row else { return Ok(None) };
    let user = sqlx::query_as::<_, User>(sqlx::AssertSqlSafe(format!("SELECT {USER_COLS} FROM users WHERE id = ? AND disabled = 0")))
        .bind(uid)
        .fetch_optional(db)
        .await?;
    Ok(user.map(|user| Session { user, csrf, token_hash: th }))
}

pub async fn delete_session(db: &Db, token_hash: &str) -> Result<()> {
    sqlx::query("DELETE FROM sessions WHERE token_hash = ?").bind(token_hash).execute(db).await?;
    Ok(())
}

pub async fn create_email_token(db: &Db, user_id: i64, kind: &str, hours: i64) -> Result<String> {
    let token = random_token();
    sqlx::query("DELETE FROM email_tokens WHERE user_id = ? AND kind = ?").bind(user_id).bind(kind).execute(db).await?;
    sqlx::query("INSERT INTO email_tokens (token_hash, user_id, kind, expires_at) VALUES (?, ?, ?, ?)")
        .bind(sha(&token))
        .bind(user_id)
        .bind(kind)
        .bind(db::now() + chrono::Duration::hours(hours))
        .execute(db)
        .await?;
    Ok(token)
}

/// Consume un token de email (un solo uso). Devuelve el user_id.
pub async fn take_email_token(db: &Db, token: &str, kind: &str) -> Result<Option<i64>> {
    let th = sha(token);
    let uid: Option<i64> = sqlx::query_scalar(
        "SELECT user_id FROM email_tokens WHERE token_hash = ? AND kind = ? AND expires_at > ?",
    )
    .bind(&th)
    .bind(kind)
    .bind(db::now())
    .fetch_optional(db)
    .await?;
    if uid.is_some() {
        sqlx::query("DELETE FROM email_tokens WHERE token_hash = ?").bind(&th).execute(db).await?;
    }
    Ok(uid)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn contrasenas() {
        let h = hash_password("correcto caballo").unwrap();
        assert!(verify_password("correcto caballo", &h));
        assert!(!verify_password("otra", &h));
        assert!(!verify_password("x", "basura"));
    }
}
