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
}
