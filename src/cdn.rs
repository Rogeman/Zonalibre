//! Caché de Cloudflare (CDN) delante de los blogs.
//!
//! Los blogs son HTML estático que Apache sirve con `s-maxage` largo (ver
//! deploy/apache-zonalibre-blogs-nuevos.conf): Cloudflare se queda con una copia y la sirve sin
//! pasar por el servidor. Cuando zonalibre regenera un blog (publicar, editar, comentario
//! aprobado, aspecto, borrar...) hay que avisar a Cloudflare para que tire esa copia.
//!
//! Se purga el host entero (`<blog>.zonalibre.org`): regenerar reescribe todo el blog, así que
//! purgar fichero a fichero no compensa. Las purgas se juntan: los hosts que cambian se apuntan y
//! una tarea los manda en una sola petición, como mucho una cada 12 s (el plan gratuito admite 5
//! purgas por host por minuto, con 100 hosts por petición).
//! Los feeds se purgan aparte y al momento (por URL, sin ese límite) antes de avisar al hub
//! WebSub, para que el hub no lea el feed viejo de la caché.
//!
//! Configuración (en /etc/zonalibre/zonalibre.env): ZL_CF_TOKEN (token de API con permiso solo de
//! «Cache Purge» en la zona) y ZL_CF_ZONE (id de la zona). Sin ellas no se hace nada.

use crate::config::Config;
use std::collections::BTreeSet;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

const API: &str = "https://api.cloudflare.com/client/v4/zones";
/// Hosts por petición (límite de Cloudflare: 100)
const MAX_HOSTS: usize = 100;
/// URLs por petición (límite del plan gratuito: 100)
const MAX_URLS: usize = 100;
/// Separación mínima entre purgas por host (5 por minuto en el plan gratuito)
const ENTRE_PURGAS: Duration = Duration::from_secs(12);
/// Espera para juntar cambios seguidos (p. ej. regenerar el blog y luego la portada)
const JUNTAR: Duration = Duration::from_secs(2);

struct Cf {
    token: String,
    zona: String,
    /// La API (ZL_CF_API solo para las pruebas, con un Cloudflare de mentira)
    api: String,
}

static CF: OnceLock<Option<Cf>> = OnceLock::new();
static PENDIENTES: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
/// URLs sueltas pendientes (la portada de www: purgar todo www tiraría también la copia antigua)
static PENDIENTES_URLS: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
static AVISO: OnceLock<tokio::sync::Notify> = OnceLock::new();

fn cf() -> Option<&'static Cf> {
    CF.get().and_then(|c| c.as_ref())
}

/// Lee la configuración. Se llama una vez al arrancar (también en las órdenes de consola).
pub fn configurar(cfg: &Config) {
    let token = cfg.cf_token.trim().to_string();
    let zona = cfg.cf_zone.trim().to_string();
    let ok = !token.is_empty() && !zona.is_empty() && zona.chars().all(|c| c.is_ascii_alphanumeric());
    if !token.is_empty() && !ok {
        tracing::warn!("Cloudflare: ZL_CF_ZONE falta o no es válida; no se purgará la caché");
    }
    let api = std::env::var("ZL_CF_API").ok().filter(|a| !a.is_empty()).unwrap_or_else(|| API.to_string());
    let _ = CF.set(ok.then_some(Cf { token, zona, api }));
}

pub fn activo() -> bool {
    cf().is_some()
}

/// Apunta que ha cambiado lo que sirve `host` (p. ej. "roge.zonalibre.org"). No bloquea nunca.
pub fn host_cambiado(host: &str) {
    if !activo() || host.is_empty() {
        return;
    }
    PENDIENTES.lock().unwrap().insert(host.to_ascii_lowercase());
    if let Some(n) = AVISO.get() {
        n.notify_one();
    }
}

/// Apunta que ha cambiado una URL concreta (https://...)
pub fn url_cambiada(url: &str) {
    if !activo() {
        return;
    }
    PENDIENTES_URLS.lock().unwrap().insert(url.to_string());
    if let Some(n) = AVISO.get() {
        n.notify_one();
    }
}

/// Ha cambiado el blog `nombre`
pub fn blog_cambiado(cfg: &Config, nombre: &str) {
    host_cambiado(&format!("{nombre}.{}", cfg.base_domain));
}

/// Tarea del servidor que manda las purgas apuntadas. Solo en `serve`.
pub fn arrancar() {
    if !activo() {
        tracing::info!("Cloudflare: sin ZL_CF_TOKEN/ZL_CF_ZONE, no se purga la caché");
        return;
    }
    let aviso = AVISO.get_or_init(tokio::sync::Notify::new);
    tokio::spawn(async move {
        loop {
            aviso.notified().await;
            tokio::time::sleep(JUNTAR).await;
            vaciar().await;
            tokio::time::sleep(ENTRE_PURGAS).await;
        }
    });
}

/// Manda ya las purgas apuntadas (lo usa la tarea, y las órdenes de consola antes de salir)
pub async fn vaciar() {
    if cf().is_none() {
        return;
    }
    // en la consola no hay tarea que reintente: se espera aquí (unas pocas veces)
    for intento in 0..5 {
        if vaciar_una_vez().await || AVISO.get().is_some() {
            return;
        }
        tracing::warn!("Cloudflare: límite de purgas alcanzado; reintento {} dentro de un minuto", intento + 1);
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
}

/// false si Cloudflare dice que hay demasiadas purgas (lo pendiente se queda apuntado)
async fn vaciar_una_vez() -> bool {
    let Some(cf) = cf() else { return true };
    let urls: Vec<String> = std::mem::take(&mut *PENDIENTES_URLS.lock().unwrap()).into_iter().collect();
    purgar_urls(&urls).await;
    let hosts: Vec<String> = std::mem::take(&mut *PENDIENTES.lock().unwrap()).into_iter().collect();
    for (i, trozo) in hosts.chunks(MAX_HOSTS).enumerate() {
        let cuerpo = serde_json::json!({ "hosts": trozo }).to_string();
        match purgar(cf, cuerpo).await {
            Ok(()) => tracing::info!("Cloudflare: purgada la caché de {}", trozo.join(", ")),
            Err(Fallo::Limite) => {
                // demasiadas purgas: este trozo y los que faltan se vuelven a apuntar
                PENDIENTES.lock().unwrap().extend(hosts[i * MAX_HOSTS..].iter().cloned());
                if let Some(n) = AVISO.get() {
                    tracing::warn!("Cloudflare: límite de purgas alcanzado; se reintenta en un minuto");
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_secs(60)).await;
                        n.notify_one();
                    });
                }
                return false;
            }
            Err(Fallo::Otro(e)) => tracing::warn!("Cloudflare: no se pudo purgar {}: {e}", trozo.join(", ")),
        }
    }
    true
}

/// Purga ya unas URLs concretas (los feeds antes de avisar al hub WebSub). Espera a que termine.
pub async fn purgar_urls(urls: &[String]) {
    let Some(cf) = cf() else { return };
    for trozo in urls.chunks(MAX_URLS) {
        let cuerpo = serde_json::json!({ "files": trozo }).to_string();
        if let Err(e) = purgar(cf, cuerpo).await {
            let e = match e {
                Fallo::Limite => "límite de purgas".to_string(),
                Fallo::Otro(e) => e,
            };
            tracing::warn!("Cloudflare: no se pudieron purgar {} URLs: {e}", trozo.len());
        }
    }
}

enum Fallo {
    Limite,
    Otro(String),
}

async fn purgar(cf: &'static Cf, cuerpo: String) -> Result<(), Fallo> {
    let url = format!("{}/{}/purge_cache", cf.api, cf.zona);
    tokio::task::spawn_blocking(move || {
        let r = ureq::post(&url)
            .timeout(Duration::from_secs(20))
            .set("Authorization", &format!("Bearer {}", cf.token))
            .set("Content-Type", "application/json")
            .send_string(&cuerpo);
        match r {
            Ok(_) => Ok(()),
            Err(ureq::Error::Status(429, _)) => Err(Fallo::Limite),
            Err(ureq::Error::Status(c, resp)) => {
                // el cuerpo de error de Cloudflare dice el motivo (token sin permiso, zona mal...)
                let txt: String = resp.into_string().unwrap_or_default().chars().take(300).collect();
                Err(Fallo::Otro(format!("HTTP {c}: {txt}")))
            }
            Err(e) => Err(Fallo::Otro(e.to_string())),
        }
    })
    .await
    .map_err(|e| Fallo::Otro(e.to_string()))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sin_configurar_no_hace_nada() {
        // sin configurar (CF vacío), apuntar no guarda nada ni falla
        host_cambiado("roge.zonalibre.org");
        url_cambiada("https://www.zonalibre.org/");
        assert!(PENDIENTES.lock().unwrap().is_empty() || activo());
        assert!(PENDIENTES_URLS.lock().unwrap().is_empty() || activo());
    }
}
