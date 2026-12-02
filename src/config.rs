use std::collections::HashMap;
use std::path::PathBuf;

/// Configuración leída de variables de entorno (ZL_*). En desarrollo también
/// se lee el fichero `.env` del directorio actual (las variables reales mandan).
#[derive(Clone, Debug)]
pub struct Config {
    /// mysql://usuario:clave@host:puerto/base
    pub database_url: String,
    /// Carpeta para ficheros propios (log de correo saliente...).
    pub data_dir: PathBuf,
    /// Carpeta donde se generan los blogs estáticos: <sites_dir>/<blog>/...
    pub sites_dir: PathBuf,
    /// Carpeta de las imágenes subidas: <uploads_dir>/<blog>/imagenes/...
    /// Fuera de sites_dir para que regenerar un blog no las toque.
    pub uploads_dir: PathBuf,
    /// Dominio base de los blogs, p. ej. "zonalibre.org" o "localhost:8080" en desarrollo.
    pub base_domain: String,
    /// URL pública del panel, p. ej. "https://panel.zonalibre.org".
    pub panel_url: String,
    /// "http" o "https" para construir las URLs de los blogs.
    pub scheme: String,
    /// Dirección donde escucha el servidor.
    pub bind: String,
    /// Modo desarrollo: el propio binario sirve también los blogs estáticos
    /// (en producción lo hace Apache) y las cookies no llevan Secure.
    pub dev: bool,
    /// Si es true, se fía de X-Forwarded-For (solo detrás de Apache en 127.0.0.1).
    pub trust_proxy: bool,
    /// SMTP para enviar emails (si no hay, van a un log). Ver mailer.rs.
    pub smtp_url: Option<String>,
    /// Remitente de los emails.
    pub mail_from: String,
    /// Clave secreta para las huellas de IP (HMAC). Nunca cambiarla: cambiaría todas las huellas.
    pub ip_key: String,
    /// ZL_COMENTARIOS=0 detiene los comentarios en todos los blogs
    pub comentarios: bool,
    /// Carpeta donde se escribe la portada de www (index.html); sin ella no se genera
    pub portada_dir: Option<PathBuf>,
    /// Blogs de la copia antigua (para los «cromos» de la portada)
    pub legacy_blogs_dir: PathBuf,
    /// Base GeoIP (mmdb de ciudades)
    pub geoip_path: PathBuf,
    /// Hub WebSub que anuncian los feeds (ZL_WEBSUB_HUB; vacío = ninguno). Ver feeds.rs.
    pub websub_hub: String,
    /// Avisar al hub al publicar (ZL_WEBSUB_AVISAR; por defecto sí en producción y no en desarrollo)
    pub websub_avisar: bool,
    /// Token de API de Cloudflare con permiso solo de «Cache Purge» (ZL_CF_TOKEN; vacío = sin CDN). Ver cdn.rs.
    pub cf_token: String,
    /// Id de la zona zonalibre.org en Cloudflare (ZL_CF_ZONE)
    pub cf_zone: String,
    /// Cloudflare Turnstile en el registro y al crear un blog (ZL_TURNSTILE_SITE y
    /// ZL_TURNSTILE_SECRET; sin las dos, desactivado). Ver deploy/cloudflare-guia.md.
    pub turnstile_site: String,
    pub turnstile_secret: String,
}

fn dotenv() -> HashMap<String, String> {
    std::fs::read_to_string(".env")
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.trim().trim_matches('"').to_string()))
        .collect()
}

impl Config {
    pub fn from_env() -> Self {
        let file = dotenv();
        let get = |k: &str, d: &str| {
            std::env::var(k).ok().or_else(|| file.get(k).cloned()).unwrap_or_else(|| d.to_string())
        };
        // Sin ZL_DEV=1 explícito, producción (nunca al revés: el modo desarrollo hace admin al primer usuario)
        let dev = get("ZL_DEV", "0") == "1";
        let base_domain = get("ZL_BASE_DOMAIN", if dev { "localhost:8080" } else { "zonalibre.org" });
        let scheme = get("ZL_SCHEME", if dev { "http" } else { "https" });
        let panel_url = get("ZL_PANEL_URL", &format!("{scheme}://panel.{base_domain}"));
        let data_dir: PathBuf = get("ZL_DATA_DIR", "data").into();
        Config {
            database_url: get("ZL_DATABASE_URL", "mysql://zonalibre@127.0.0.1:3306/zonalibre"),
            sites_dir: get("ZL_SITES_DIR", &data_dir.join("sites").to_string_lossy()).into(),
            uploads_dir: get("ZL_UPLOADS_DIR", &data_dir.join("uploads").to_string_lossy()).into(),
            data_dir,
            base_domain,
            panel_url,
            scheme,
            bind: get("ZL_BIND", "127.0.0.1:8080"),
            dev,
            trust_proxy: get("ZL_TRUST_PROXY", if dev { "0" } else { "1" }) == "1",
            smtp_url: Some(get("ZL_SMTP_URL", "")).filter(|s| !s.is_empty()),
            mail_from: get("ZL_MAIL_FROM", "zonalibre <no-responder@zonalibre.org>"),
            comentarios: get("ZL_COMENTARIOS", "1") != "0",
            ip_key: get("ZL_IP_KEY", if dev { "clave-de-desarrollo" } else { "" }),
            portada_dir: Some(get("ZL_PORTADA_DIR", if dev { "data/portada" } else { "" })).filter(|s| !s.is_empty()).map(PathBuf::from),
            legacy_blogs_dir: get("ZL_LEGACY_BLOGS", "/opt/zonalibre/produccion/www/html/blog").into(),
            geoip_path: get("ZL_GEOIP", "/var/lib/zonalibre/geo/ciudad.mmdb").into(),
            websub_hub: get("ZL_WEBSUB_HUB", crate::feeds::HUB_POR_DEFECTO),
            websub_avisar: get("ZL_WEBSUB_AVISAR", if dev { "0" } else { "1" }) == "1",
            cf_token: get("ZL_CF_TOKEN", ""),
            cf_zone: get("ZL_CF_ZONE", ""),
            turnstile_site: get("ZL_TURNSTILE_SITE", ""),
            turnstile_secret: get("ZL_TURNSTILE_SECRET", ""),
        }
    }

    /// Turnstile activo: hacen falta las dos claves
    pub fn turnstile(&self) -> bool {
        !self.turnstile_site.is_empty() && !self.turnstile_secret.is_empty()
    }

    pub fn blog_url(&self, name: &str) -> String {
        format!("{}://{}.{}", self.scheme, name, self.base_domain)
    }

    /// Host del panel (sin esquema), para enrutar por cabecera Host.
    pub fn panel_host(&self) -> String {
        self.panel_url
            .split("://")
            .nth(1)
            .unwrap_or(&self.panel_url)
            .trim_end_matches('/')
            .to_string()
    }
}
