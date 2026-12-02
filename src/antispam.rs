//! Antispam de comentarios (y de los formularios del panel sin sesión: registro y recuperar
//! contraseña): token firmado de un solo uso y prueba de trabajo.
//!
//! El formulario de comentar vive en el panel (GET /comentar/{post}). Al servirlo se firma
//! un token con la entrada, la hora, un nonce aleatorio y la huella de la IP. Para enviarlo,
//! el navegador tiene que encontrar un número `n` tal que sha256("{token}:{n}") empiece por
//! POW_BITS bits a cero (≈ un segundo de cálculo, que se hace mientras se escribe).
//! Los bots que envían el formulario directamente no tienen token válido; los que lo piden
//! tienen que esperar, calcular y usar cada token una sola vez desde la misma IP.

use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};

/// Bits a cero exigidos en la prueba de trabajo (18 ≈ 260.000 hashes de media).
pub const POW_BITS: u32 = 18;
/// Tiempo mínimo entre pedir el formulario y enviarlo.
pub const MIN_SEGUNDOS: i64 = 5;
/// Validez del token.
pub const MAX_SEGUNDOS: i64 = 3 * 3600;
/// En vez del id de una entrada, el token de estos formularios lleva su número (negativo),
/// así que un token de un formulario no vale para otro.
pub const FORM_REGISTRO: i64 = -1;
pub const FORM_RECUPERAR: i64 = -2;

#[derive(Debug, PartialEq)]
pub enum Rechazo {
    SinToken,
    Firma,
    OtraEntrada,
    Rapido,
    Caducado,
    Trabajo,
}

impl Rechazo {
    pub fn clave(&self) -> &'static str {
        match self {
            Rechazo::SinToken => "sin_token",
            Rechazo::Firma => "firma",
            Rechazo::OtraEntrada => "otra_entrada",
            Rechazo::Rapido => "rapido",
            Rechazo::Caducado => "caducado",
            Rechazo::Trabajo => "trabajo",
        }
    }
}

fn firma(clave: &str, post: i64, ts: i64, nonce: &str, huella: &str) -> String {
    let mut m = <Hmac<Sha256> as KeyInit>::new_from_slice(format!("comentarios-v1:{clave}").as_bytes()).expect("clave HMAC");
    m.update(format!("{post}|{ts}|{nonce}|{huella}").as_bytes());
    hex::encode(&m.finalize().into_bytes()[..16])
}

/// Token para el formulario: "{post}.{ts}.{nonce}.{firma}"
pub fn token(clave: &str, post: i64, ts: i64, huella: &str) -> String {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).expect("sin fuente de aleatoriedad");
    let nonce = hex::encode(b);
    format!("{post}.{ts}.{nonce}.{}", firma(clave, post, ts, &nonce, huella))
}

/// Comprueba token y prueba de trabajo. Devuelve el nonce (para marcarlo como usado).
pub fn verificar(clave: &str, tok: &str, pow: &str, post: i64, ahora: i64, huella: &str) -> Result<String, Rechazo> {
    let partes: Vec<&str> = tok.trim().split('.').collect();
    let [p, ts, nonce, sig] = partes[..] else { return Err(if tok.trim().is_empty() { Rechazo::SinToken } else { Rechazo::Firma }) };
    let (Ok(p), Ok(ts)) = (p.parse::<i64>(), ts.parse::<i64>()) else { return Err(Rechazo::Firma) };
    if nonce.len() != 32 || !nonce.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(Rechazo::Firma);
    }
    if !crate::auth::ct_eq(sig, &firma(clave, p, ts, nonce, huella)) {
        // firma falsa, o token pedido desde otra IP
        return Err(Rechazo::Firma);
    }
    if p != post {
        return Err(Rechazo::OtraEntrada);
    }
    if ahora - ts < MIN_SEGUNDOS {
        return Err(Rechazo::Rapido);
    }
    if ahora - ts > MAX_SEGUNDOS {
        return Err(Rechazo::Caducado);
    }
    if !trabajo_valido(tok.trim(), pow.trim(), POW_BITS) {
        return Err(Rechazo::Trabajo);
    }
    Ok(nonce.to_string())
}

pub fn trabajo_valido(tok: &str, n: &str, bits: u32) -> bool {
    if n.is_empty() || n.len() > 12 || !n.bytes().all(|c| c.is_ascii_digit()) {
        return false;
    }
    let h = Sha256::digest(format!("{tok}:{n}").as_bytes());
    ceros_iniciales(&h) >= bits
}

fn ceros_iniciales(h: &[u8]) -> u32 {
    let mut z = 0;
    for b in h {
        if *b == 0 {
            z += 8;
        } else {
            return z + b.leading_zeros();
        }
    }
    z
}

// ------------------------------------------------------------ alta de cuentas y de blogs

/// Formulario de crear blog: tiempo mínimo entre pedirlo y enviarlo (las personas tardan más:
/// hay que pensar un nombre y un título).
pub const MIN_SEGUNDOS_BLOG: i64 = 3;

/// Marca de tiempo firmada para un formulario con sesión (crear blog): "{ts}.{firma}".
/// `quien` ata la marca a la cuenta, así que no vale la de otra persona.
pub fn marca(clave: &str, form: &str, quien: i64, ts: i64) -> String {
    let mut m = <Hmac<Sha256> as KeyInit>::new_from_slice(format!("marca-v1:{clave}").as_bytes()).expect("clave HMAC");
    m.update(format!("{form}|{quien}|{ts}").as_bytes());
    format!("{ts}.{}", hex::encode(&m.finalize().into_bytes()[..16]))
}

/// Comprueba una marca de `marca()`: firma buena, no antes de `min` segundos ni pasadas 6 horas.
pub fn verificar_marca(clave: &str, form: &str, quien: i64, m: &str, ahora: i64, min: i64) -> Result<(), Rechazo> {
    let Some((ts, _)) = m.trim().split_once('.') else { return Err(if m.trim().is_empty() { Rechazo::SinToken } else { Rechazo::Firma }) };
    let Ok(ts) = ts.parse::<i64>() else { return Err(Rechazo::Firma) };
    if !crate::auth::ct_eq(m.trim(), &marca(clave, form, quien, ts)) {
        return Err(Rechazo::Firma);
    }
    if ahora - ts < min {
        return Err(Rechazo::Rapido);
    }
    if ahora - ts > 6 * 3600 {
        return Err(Rechazo::Caducado);
    }
    Ok(())
}

/// El email en la forma con la que se veta: minúsculas y sin la etiqueta «+algo»
/// (persona+1@x.com es el mismo buzón que persona@x.com).
pub fn email_normalizado(email: &str) -> String {
    let e = email.trim().to_lowercase();
    match e.rsplit_once('@') {
        Some((local, dominio)) => format!("{}@{dominio}", local.split('+').next().unwrap_or(local)),
        None => e,
    }
}

/// ¿Es de un servicio de email desechable? (lista en src/emails_desechables.txt; también subdominios)
pub fn email_desechable(email: &str) -> bool {
    use std::collections::HashSet;
    use std::sync::OnceLock;
    static LISTA: OnceLock<HashSet<&'static str>> = OnceLock::new();
    let lista = LISTA.get_or_init(|| {
        include_str!("emails_desechables.txt").lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).collect()
    });
    let Some((_, dominio)) = email.trim().to_lowercase().rsplit_once('@').map(|(a, b)| (a.to_string(), b.trim_end_matches('.').to_string())) else { return false };
    let mut d = dominio.as_str();
    loop {
        if lista.contains(d) {
            return true;
        }
        match d.split_once('.') {
            Some((_, resto)) if resto.contains('.') => d = resto,
            _ => return false,
        }
    }
}

/// Cloudflare Turnstile: comprueba la respuesta del navegador (campo cf-turnstile-response).
/// Si Cloudflare no contesta, deja pasar (lo demás del antispam sigue en pie) y lo apunta.
pub async fn turnstile_ok(secreto: &str, respuesta: &str, ip: &str) -> bool {
    if respuesta.trim().is_empty() {
        return false;
    }
    let (secreto, respuesta, ip) = (secreto.to_string(), respuesta.trim().to_string(), ip.to_string());
    let r = tokio::task::spawn_blocking(move || {
        ureq::post("https://challenges.cloudflare.com/turnstile/v0/siteverify")
            .timeout(std::time::Duration::from_secs(8))
            .send_form(&[("secret", secreto.as_str()), ("response", respuesta.as_str()), ("remoteip", ip.as_str())])
            .ok()
            .and_then(|r| r.into_string().ok())
    })
    .await
    .ok()
    .flatten();
    match r.and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) {
        Some(v) => v.get("success").and_then(|b| b.as_bool()).unwrap_or(false),
        None => {
            tracing::warn!("turnstile: Cloudflare no contesta; se deja pasar");
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolver(tok: &str, bits: u32) -> String {
        (0u64..).map(|n| n.to_string()).find(|n| trabajo_valido(tok, n, bits)).unwrap()
    }

    #[test]
    fn token_valido() {
        let t = token("k", 7, 1000, "abc");
        let n = resolver(&t, POW_BITS);
        assert!(verificar("k", &t, &n, 7, 1010, "abc").is_ok());
        assert_eq!(verificar("k", &t, &n, 8, 1010, "abc"), Err(Rechazo::OtraEntrada));
        assert_eq!(verificar("k", &t, &n, 7, 1002, "abc"), Err(Rechazo::Rapido));
        assert_eq!(verificar("k", &t, &n, 7, 1000 + MAX_SEGUNDOS + 1, "abc"), Err(Rechazo::Caducado));
        assert_eq!(verificar("otra", &t, &n, 7, 1010, "abc"), Err(Rechazo::Firma));
        assert!(verificar("k", &t, &n, 7, 1010, "xyz").is_err());
        let malo = (0u64..).map(|n| n.to_string()).find(|n| !trabajo_valido(&t, n, POW_BITS)).unwrap();
        assert_eq!(verificar("k", &t, &malo, 7, 1010, "abc"), Err(Rechazo::Trabajo));
        assert_eq!(verificar("k", "", "", 7, 1010, "abc"), Err(Rechazo::SinToken));
        assert_eq!(verificar("k", "7.1000.zz.yy", "", 7, 1010, "abc"), Err(Rechazo::Firma));
    }

    #[test]
    fn ceros() {
        assert_eq!(ceros_iniciales(&[0, 0, 0x3f, 0xff]), 18);
        assert_eq!(ceros_iniciales(&[0x80]), 0);
        assert!(!trabajo_valido("x", "12a", 1));
    }

    #[test]
    fn marcas_y_emails() {
        let m = marca("k", "blog", 5, 1000);
        assert!(verificar_marca("k", "blog", 5, &m, 1004, 3).is_ok());
        assert_eq!(verificar_marca("k", "blog", 5, &m, 1001, 3), Err(Rechazo::Rapido));
        assert_eq!(verificar_marca("k", "blog", 6, &m, 1004, 3), Err(Rechazo::Firma));
        assert_eq!(verificar_marca("k", "blog", 5, "", 1004, 3), Err(Rechazo::SinToken));
        assert_eq!(verificar_marca("k", "blog", 5, &m, 1000 + 7 * 3600, 3), Err(Rechazo::Caducado));
        assert!(email_desechable("x@mailinator.com") && email_desechable("x@foo.yopmail.com") && email_desechable("X@Guerrillamail.COM"));
        assert!(!email_desechable("x@gmail.com") && !email_desechable("x@com") && !email_desechable("nada"));
        assert_eq!(email_normalizado(" Ana+spam@Example.com "), "ana@example.com");
    }
}
