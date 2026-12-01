//! Descarga de las imágenes de un blog de WordPress al importarlo.
//!
//! Contra SSRF: solo http(s) a los puertos 80 y 443, y nunca a direcciones privadas, locales,
//! de enlace local, CGNAT, multidifusión… La comprobación se hace en el resolvedor de nombres,
//! así que vale también para cada redirección y no se puede saltar cambiando el DNS entre
//! comprobar y conectar (se conecta a la misma IP que se comprobó).
//! Con tope de tiempo y de tamaño.

use anyhow::{bail, Result};
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, ToSocketAddrs};
use std::time::Duration;

/// ¿IP pública? (`local`: en desarrollo se permite 127.0.0.1 / ::1 para las pruebas)
pub fn ip_publica(ip: IpAddr, local: bool) -> bool {
    match ip {
        IpAddr::V4(v4) => v4_publica(v4, local),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return v4_publica(v4, local);
            }
            if v6.is_loopback() {
                return local;
            }
            let s = v6.segments();
            !(v6.is_unspecified()
                || v6.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00 // única local
                || (s[0] & 0xffc0) == 0xfe80 // enlace local
                || (s[0] == 0x2001 && s[1] == 0x0db8) // documentación
                || (s[0] == 0x0064 && s[1] == 0xff9b) // NAT64
                || s[0] == 0x2002 // 6to4
                || s[..6] == [0, 0, 0, 0, 0, 0]) // compatibles con IPv4
        }
    }
}

fn v4_publica(ip: Ipv4Addr, local: bool) -> bool {
    if ip.is_loopback() {
        return local;
    }
    let o = ip.octets();
    !(ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || o[0] == 0
        || (o[0] == 100 && (o[1] & 0xc0) == 64) // CGNAT 100.64/10
        || (o[0] == 192 && o[1] == 0 && o[2] == 0) // 192.0.0/24
        || (o[0] == 198 && (o[1] & 0xfe) == 18) // pruebas 198.18/15
        || o[0] >= 240)
}

/// Resuelve host:puerto y deja solo las IPs públicas.
fn resolver(destino: &str, local: bool) -> std::io::Result<Vec<SocketAddr>> {
    let puerto: u16 = destino.rsplit_once(':').and_then(|(_, p)| p.parse().ok()).unwrap_or(0);
    if puerto != 80 && puerto != 443 && !(local && puerto > 1024) {
        return Err(std::io::Error::other("solo los puertos 80 y 443"));
    }
    let v: Vec<SocketAddr> = destino.to_socket_addrs()?.filter(|a| ip_publica(a.ip(), local)).collect();
    if v.is_empty() {
        return Err(std::io::Error::other("dirección no pública"));
    }
    Ok(v)
}

/// Descarga una imagen (máximo `max` bytes). Bloqueante: llamar desde spawn_blocking.
pub fn bajar(url: &str, max: u64, local: bool) -> Result<Vec<u8>> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        bail!("no es una dirección http(s)");
    }
    // una IP escrita en la URL también pasa por el resolvedor (to_socket_addrs la devuelve tal cual)
    let agente = ureq::AgentBuilder::new()
        .resolver(move |d: &str| resolver(d, local))
        .timeout_connect(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .redirects(5)
        .user_agent("zonalibre-importador/1.0")
        .build();
    let r = agente.get(url).call()?;
    if let Some(n) = r.header("content-length").and_then(|n| n.parse::<u64>().ok()) {
        if n > max {
            bail!("pasa de {} MB", max >> 20);
        }
    }
    let mut buf = Vec::new();
    r.into_reader().take(max + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > max {
        bail!("pasa de {} MB", max >> 20);
    }
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solo_ips_publicas() {
        for ip in ["127.0.0.1", "10.1.2.3", "172.16.0.1", "192.168.1.1", "169.254.169.254", "100.64.0.1", "0.0.0.0", "224.0.0.1", "::1", "fc00::1", "fe80::1", "::ffff:127.0.0.1", "::ffff:10.0.0.1"] {
            assert!(!ip_publica(ip.parse().unwrap(), false), "{ip}");
        }
        for ip in ["93.184.216.34", "157.90.236.160", "2a01:4f8:1c1e:a4fd::1"] {
            assert!(ip_publica(ip.parse().unwrap(), false), "{ip}");
        }
        // en desarrollo, solo se abre el bucle local (las privadas siguen cerradas)
        assert!(ip_publica("127.0.0.1".parse().unwrap(), true));
        assert!(!ip_publica("192.168.1.1".parse().unwrap(), true));
    }

    #[test]
    fn no_baja_de_sitios_internos() {
        for u in ["http://127.0.0.1/x.png", "http://localhost/x.png", "http://169.254.169.254/latest/meta-data/", "http://10.0.0.1/a.jpg", "http://[::1]/a.jpg", "http://ejemplo.org:22/a.jpg", "file:///etc/passwd", "ftp://x.org/a"] {
            assert!(bajar(u, 1024, false).is_err(), "{u}");
        }
    }
}
