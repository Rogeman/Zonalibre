//! Temas y ajustes de aspecto de cada blog.

use serde::{Deserialize, Serialize};

pub struct Theme {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    /// Valores por defecto del tema.
    pub fondo: &'static str,
    pub texto: &'static str,
    pub titulo: &'static str,
    pub acento: &'static str,
    pub fuente: &'static str,
    /// CSS propio del tema, se añade tras la base.
    pub css: &'static str,
}

pub const THEMES: &[Theme] = &[
    Theme {
        id: "clasico",
        name: "Clásico",
        description: "Papel crema y letra con serifa, como un diario de los 2000.",
        fondo: "#fbf8f1",
        texto: "#2b2b2b",
        titulo: "#1d1d1d",
        acento: "#a23b2a",
        fuente: "georgia",
        css: ".cabecera{border-bottom:3px double var(--acento);margin-bottom:32px}",
    },
    Theme {
        id: "minimal",
        name: "Minimal",
        description: "Blanco, sin adornos y letra de palo seco.",
        fondo: "#ffffff",
        texto: "#222222",
        titulo: "#000000",
        acento: "#0b62d6",
        fuente: "sistema",
        css: ".titulo-blog{font-size:1.6em}.entrada{border-bottom:1px solid #eee;padding-bottom:32px}",
    },
    Theme {
        id: "nocturno",
        name: "Nocturno",
        description: "Fondo oscuro para leer de noche.",
        fondo: "#16181d",
        texto: "#d6d8dd",
        titulo: "#ffffff",
        acento: "#f2b84b",
        fuente: "sistema",
        css: ".cabecera{background:rgba(255,255,255,.04);margin-bottom:32px}",
    },
];

pub fn theme(id: &str) -> &'static Theme {
    THEMES.iter().find(|t| t.id == id).unwrap_or(&THEMES[0])
}

pub const FONTS: &[(&str, &str, &str)] = &[
    ("sistema", "Sistema (sans)", "system-ui,-apple-system,'Segoe UI',Roboto,sans-serif"),
    ("georgia", "Georgia (serifa)", "Georgia,'Times New Roman',serif"),
    ("palatino", "Palatino (serifa)", "'Palatino Linotype',Palatino,'Book Antiqua',serif"),
    ("verdana", "Verdana (sans)", "Verdana,Geneva,sans-serif"),
    ("mono", "Monoespaciada", "ui-monospace,'SF Mono',Menlo,Consolas,monospace"),
];

fn font_stack(id: &str) -> &'static str {
    FONTS.iter().find(|f| f.0 == id).map(|f| f.2).unwrap_or(FONTS[0].2)
}

/// Ajustes guardados en blogs.settings (JSON). Los vacíos usan los del tema.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub fondo: String,
    pub texto: String,
    pub titulo: String,
    pub acento: String,
    pub fuente: String,
    /// Tamaño de letra en px (14-22).
    pub tamano: u32,
    /// Ancho máximo en px (600-1400).
    pub ancho: u32,
    pub sidebar: bool,
    /// Texto "Sobre este blog" (markdown).
    pub about: String,
    pub custom_css: String,
    pub posts_per_page: u32,
}

impl Settings {
    pub fn parse(json: &str) -> Self {
        let mut s: Settings = serde_json::from_str(json).unwrap_or_default();
        if json.trim() == "{}" || json.trim().is_empty() {
            s.sidebar = true;
        }
        s
    }
    pub fn per_page(&self) -> usize {
        if self.posts_per_page == 0 { 10 } else { self.posts_per_page.clamp(1, 50) as usize }
    }
}

/// CSS final del blog: variables + base + tema + CSS propio (saneado).
pub fn blog_css(theme_id: &str, s: &Settings) -> String {
    use crate::render::{safe_color, sanitize_css};
    let t = theme(theme_id);
    let pick = |v: &str, d: &str| safe_color(if v.is_empty() { d } else { v }, d);
    let fuente = if s.fuente.is_empty() { t.fuente } else { &s.fuente };
    let tamano = if s.tamano == 0 { 17 } else { s.tamano.clamp(14, 22) };
    let ancho = if s.ancho == 0 { 1000 } else { s.ancho.clamp(600, 1400) };
    format!(
        ":root{{--fondo:{};--texto:{};--titulo:{};--acento:{};--fuente:{};--tamano:{}px;--ancho:{}px}}\n{}\n{}\n/* CSS del autor */\n{}\n",
        pick(&s.fondo, t.fondo),
        pick(&s.texto, t.texto),
        pick(&s.titulo, t.titulo),
        pick(&s.acento, t.acento),
        font_stack(fuente),
        tamano,
        ancho,
        include_str!("../templates/themes/base.css"),
        t.css,
        sanitize_css(&s.custom_css),
    )
}
