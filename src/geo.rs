//! Huella y localización de una IP. La IP nunca se guarda: solo
//!   - su huella: HMAC-SHA256 con una clave secreta del servidor (ZL_IP_KEY), 16 hex.
//!     Sin la clave no se puede deshacer (un hash simple sí: hay "solo" 4.000 millones de IPv4).
//!     Con la misma clave, la misma IP da siempre la misma huella.
//!   - su país y ciudad, según la base GeoIP de DB-IP (IP Geolocation by DB-IP, CC BY 4.0).

use hmac::{Hmac, KeyInit, Mac};
use maxminddb::{geoip2, Reader};
use sha2::Sha256;
use std::net::IpAddr;
use std::path::Path;
use std::sync::OnceLock;

static CLAVE: OnceLock<Vec<u8>> = OnceLock::new();
static GEO: OnceLock<Option<Reader<Vec<u8>>>> = OnceLock::new();

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Huella {
    pub hash: String,
    pub pais: String,
    pub ciudad: String,
}

/// Se llama una vez al arrancar
pub fn configurar(clave: &str, geoip: &Path) {
    let _ = CLAVE.set(clave.as_bytes().to_vec());
    let _ = GEO.set(match Reader::open_readfile(geoip) {
        Ok(r) => Some(r),
        Err(e) => {
            tracing::warn!("sin base GeoIP en {} ({e}): no habrá localización", geoip.display());
            None
        }
    });
}

/// "::ffff:1.2.3.4" -> "1.2.3.4"; sin espacios
fn normalizar(ip: &str) -> Option<IpAddr> {
    let ip: IpAddr = ip.trim().parse().ok()?;
    Some(match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(IpAddr::V6(v6)),
        v4 => v4,
    })
}

pub fn hash(ip: &str) -> String {
    let texto = normalizar(ip).map(|i| i.to_string()).unwrap_or_else(|| ip.trim().to_string());
    let clave = CLAVE.get().map(|c| c.as_slice()).unwrap_or(b"sin-clave");
    let mut m = <Hmac<Sha256> as KeyInit>::new_from_slice(clave).expect("clave HMAC");
    m.update(texto.as_bytes());
    hex::encode(&m.finalize().into_bytes()[..8])
}

pub fn localizar(ip: &str) -> (String, String) {
    let (Some(ip), Some(Some(r))) = (normalizar(ip), GEO.get()) else { return Default::default() };
    let Ok(res) = r.lookup(ip) else { return Default::default() };
    match res.decode::<geoip2::City>() {
        Ok(Some(c)) => {
            let pais = c.country.iso_code.unwrap_or("").chars().take(2).collect();
            let ciudad = c.city.names.spanish.or(c.city.names.english).unwrap_or("").chars().take(100).collect();
            (pais, ciudad)
        }
        _ => Default::default(),
    }
}

/// Huella + localización de una IP (vacío si no es una IP)
pub fn huella(ip: &str) -> Huella {
    if normalizar(ip).is_none() {
        return Huella::default();
    }
    let (pais, ciudad) = localizar(ip);
    Huella { hash: hash(ip), pais, ciudad }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn huella_estable_y_sin_ip() {
        let a = hash("83.1.2.3");
        assert_eq!(a.len(), 16);
        assert_eq!(a, hash(" 83.1.2.3 "));
        assert_eq!(a, hash("::ffff:83.1.2.3"));
        assert_ne!(a, hash("83.1.2.4"));
        assert!(!a.contains("83"));
        assert_eq!(huella("no es una ip"), Huella::default());
    }
}
