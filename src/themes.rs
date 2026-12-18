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
    /// Tipografía de los títulos ("" = la del texto)
    pub fuente_titulos: &'static str,
    /// Colores para el modo oscuro (fondo, texto, títulos, enlaces); None en los temas que ya son oscuros
    pub oscuro: Option<[&'static str; 4]>,
    /// Lo que el editor propone al elegir el tema: columna lateral, portada, título centrado, ancho y letra
    pub sugiere: Sugerencias,
    /// CSS propio del tema, se añade tras la base.
    pub css: &'static str,
}

pub struct Sugerencias {
    pub lateral: &'static str,
    pub listado: &'static str,
    pub centrada: bool,
    pub ancho: u32,
    pub tamano: u32,
    pub oscuro: bool,
}

const CLASICAS: Sugerencias = Sugerencias { lateral: "derecha", listado: "completo", centrada: false, ancho: 1000, tamano: 17, oscuro: false };

pub const THEMES: &[Theme] = &[
    Theme {
        id: "moderno",
        name: "Moderno",
        description: "Limpio y luminoso, letra Inter, tarjetas redondeadas. Con modo oscuro.",
        fondo: "#ffffff",
        texto: "#1f2937",
        titulo: "#111827",
        acento: "#4f46e5",
        fuente: "inter",
        fuente_titulos: "",
        oscuro: Some(["#0f172a", "#cbd5e1", "#f8fafc", "#a5b4fc"]),
        sugiere: Sugerencias { lateral: "derecha", listado: "resumen", centrada: false, ancho: 1120, tamano: 17, oscuro: true },
        css: ".cabecera{padding:56px 0 40px}.titulo-blog{font-size:2.4em;letter-spacing:-.03em;font-weight:800}\
.entrada-titulo{letter-spacing:-.02em;font-weight:750}.entrada{padding-bottom:40px;border-bottom:1px solid rgba(127,127,127,.18)}\
.tarjeta{border-radius:16px;border-color:rgba(127,127,127,.16);box-shadow:0 1px 2px rgba(0,0,0,.05),0 8px 24px rgba(0,0,0,.06);background:color-mix(in srgb,var(--fondo) 96%,var(--texto))}\
.lateral .caja{padding:18px;border-radius:14px;background:color-mix(in srgb,var(--fondo) 95%,var(--texto))}\
.lateral h3{font-size:.78em;letter-spacing:.08em;opacity:.7}a{text-underline-offset:.18em}\
.boton-comentar,.form-comentario button{border-radius:999px;padding:9px 20px}.cuerpo img{border-radius:10px}",
    },
    Theme {
        id: "revista",
        name: "Revista",
        description: "Como un periódico: títulos grandes con Playfair, texto con serifa y filetes finos.",
        fondo: "#faf9f6",
        texto: "#2a2a2a",
        titulo: "#111111",
        acento: "#b4232c",
        fuente: "source-serif",
        fuente_titulos: "playfair",
        oscuro: Some(["#161514", "#d9d4cc", "#ffffff", "#f07a6b"]),
        sugiere: Sugerencias { lateral: "ninguna", listado: "resumen", centrada: true, ancho: 1100, tamano: 18, oscuro: true },
        css: ".cabecera{padding:44px 0 22px;border-bottom:1px solid var(--titulo);margin-bottom:6px}\
.cabecera+.contenedor{border-top:3px double rgba(127,127,127,.55);padding-top:32px}\
.titulo-blog{font-size:3em;line-height:1.1}.lema{font-style:italic}\
.entrada-titulo{font-size:1.9em;line-height:1.15}.fecha{text-transform:uppercase;letter-spacing:.08em;font-size:.72em}\
.tarjeta{border:0;border-radius:0;background:transparent;border-top:2px solid var(--titulo)}.tarjeta-dentro{padding:14px 0 0}\
.tarjeta .entrada-titulo{font-size:1.45em}.lateral h3{border-bottom:1px solid var(--titulo);padding-bottom:4px}\
.cuerpo blockquote{font-style:italic;border-left-width:2px}",
    },
    Theme {
        id: "cuaderno",
        name: "Cuaderno",
        description: "Una sola columna, letra Literata grande y mucho aire: para leer con calma.",
        fondo: "#fffdf8",
        texto: "#2d2a26",
        titulo: "#1b1915",
        acento: "#8a5a2b",
        fuente: "literata",
        fuente_titulos: "",
        oscuro: Some(["#1a1816", "#e4ddd2", "#fff8ee", "#e0aa70"]),
        sugiere: Sugerencias { lateral: "ninguna", listado: "completo", centrada: true, ancho: 760, tamano: 19, oscuro: true },
        css: ".cabecera{padding:64px 0 36px}.titulo-blog{font-size:2em;font-weight:600}\
.cuerpo{hyphens:auto}.entrada{margin-bottom:80px}.entrada-titulo{font-size:1.7em;font-weight:600}\
.principal>.entrada+.entrada::before{content:'❦';display:block;text-align:center;opacity:.35;margin:-40px 0 40px;font-size:1.3em}\
.cuerpo blockquote{font-style:italic;border:0;padding:0 1.5em;opacity:.85}.fecha{font-style:italic}",
    },
    Theme {
        id: "foto",
        name: "Foto",
        description: "Oscuro, para que luzcan las imágenes: cabecera grande y portada en tarjetas.",
        fondo: "#111214",
        texto: "#d9d9d9",
        titulo: "#ffffff",
        acento: "#ffb454",
        fuente: "work-sans",
        fuente_titulos: "space-grotesk",
        oscuro: None,
        sugiere: Sugerencias { lateral: "ninguna", listado: "resumen", centrada: false, ancho: 1280, tamano: 17, oscuro: false },
        css: ".cabecera{padding:72px 0 40px}.titulo-blog{font-size:2.8em;letter-spacing:-.02em;text-transform:uppercase}\
.tarjeta{border:0;border-radius:6px;background:rgba(255,255,255,.04)}.tarjeta-imagen{aspect-ratio:4/3}\
.cuerpo img{border-radius:4px}.entrada-titulo a:hover{color:var(--acento);text-decoration:none}\
.lateral .caja{background:rgba(255,255,255,.04);padding:16px;border-radius:6px}",
    },
    Theme {
        id: "bitacora",
        name: "Bitácora",
        description: "Muy legible (Atkinson Hyperlegible), columna a la izquierda y títulos Space Grotesk.",
        fondo: "#f6f8f6",
        texto: "#23302a",
        titulo: "#142019",
        acento: "#1f7a5a",
        fuente: "atkinson",
        fuente_titulos: "space-grotesk",
        oscuro: Some(["#0f1712", "#cfe0d6", "#eefaf3", "#5fd3a4"]),
        sugiere: Sugerencias { lateral: "izquierda", listado: "completo", centrada: false, ancho: 1100, tamano: 18, oscuro: true },
        css: ".cabecera{padding:32px 0 22px;border-bottom:4px solid var(--acento);margin-bottom:32px}.titulo-blog{font-size:1.9em}\
.lateral .caja{border-left:3px solid var(--acento);padding-left:14px}.entrada-titulo{font-size:1.5em}\
.fecha{font-family:var(--fuente-titulos)}.cuerpo code,.cuerpo pre{font-family:'JetBrains Mono',ui-monospace,monospace}",
    },
    Theme {
        id: "clasico",
        name: "Clásico",
        description: "Papel crema y letra con serifa, como un diario de los 2000.",
        fondo: "#fbf8f1",
        texto: "#2b2b2b",
        titulo: "#1d1d1d",
        acento: "#a23b2a",
        fuente: "georgia",
        fuente_titulos: "",
        oscuro: Some(["#1b1a17", "#ddd6c8", "#f5efe2", "#e88a75"]),
        sugiere: CLASICAS,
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
        fuente_titulos: "",
        oscuro: Some(["#111111", "#dddddd", "#ffffff", "#6aa8ff"]),
        sugiere: CLASICAS,
        css: ".titulo-blog{font-size:1.6em}.entrada{border-bottom:1px solid rgba(127,127,127,.2);padding-bottom:32px}",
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
        fuente_titulos: "",
        oscuro: None,
        sugiere: CLASICAS,
        css: ".cabecera{background:rgba(255,255,255,.04);margin-bottom:32px}",
    },
];

/// El tema de ese id; si no existe, el clásico (el de siempre de los blogs nuevos)
pub fn theme(id: &str) -> &'static Theme {
    THEMES.iter().find(|t| t.id == id).unwrap_or_else(|| THEMES.iter().find(|t| t.id == "clasico").unwrap())
}

/// Tipografías: (id, nombre, pila CSS). Las que tienen ficheros en [`FICHEROS`] van con el blog.
pub const FONTS: &[(&str, &str, &str)] = &[
    ("sistema", "Sistema (sans)", "system-ui,-apple-system,'Segoe UI',Roboto,sans-serif"),
    ("inter", "Inter (sans moderna)", "'Inter',system-ui,-apple-system,'Segoe UI',Roboto,sans-serif"),
    ("work-sans", "Work Sans (sans)", "'Work Sans',system-ui,sans-serif"),
    ("nunito", "Nunito (redondeada)", "'Nunito',system-ui,sans-serif"),
    ("atkinson", "Atkinson Hyperlegible (muy legible)", "'Atkinson Hyperlegible',Verdana,sans-serif"),
    ("space-grotesk", "Space Grotesk (moderna, para títulos)", "'Space Grotesk',system-ui,sans-serif"),
    ("literata", "Literata (serifa de lectura)", "'Literata',Georgia,serif"),
    ("source-serif", "Source Serif (serifa)", "'Source Serif 4',Georgia,serif"),
    ("lora", "Lora (serifa)", "'Lora',Georgia,serif"),
    ("playfair", "Playfair Display (títulos elegantes)", "'Playfair Display',Georgia,serif"),
    ("fraunces", "Fraunces (títulos con carácter)", "'Fraunces',Georgia,serif"),
    ("georgia", "Georgia (serifa)", "Georgia,'Times New Roman',serif"),
    ("palatino", "Palatino (serifa)", "'Palatino Linotype',Palatino,'Book Antiqua',serif"),
    ("verdana", "Verdana (sans)", "Verdana,Geneva,sans-serif"),
    ("jetbrains-mono", "JetBrains Mono (monoespaciada)", "'JetBrains Mono',ui-monospace,Menlo,Consolas,monospace"),
    ("mono", "Monoespaciada del sistema", "ui-monospace,'SF Mono',Menlo,Consolas,monospace"),
];

/// Ficheros de cada tipografía propia: (id, familia CSS, fichero en templates/fuentes, grosor, estilo)
pub const FICHEROS: &[(&str, &str, &str, &str, &str)] = &[
    ("inter", "Inter", "inter-latin-wght-normal.woff2", "100 900", "normal"),
    ("inter", "Inter", "inter-latin-wght-italic.woff2", "100 900", "italic"),
    ("work-sans", "Work Sans", "work-sans-latin-wght-normal.woff2", "100 900", "normal"),
    ("work-sans", "Work Sans", "work-sans-latin-wght-italic.woff2", "100 900", "italic"),
    ("nunito", "Nunito", "nunito-latin-wght-normal.woff2", "200 1000", "normal"),
    ("nunito", "Nunito", "nunito-latin-wght-italic.woff2", "200 1000", "italic"),
    ("atkinson", "Atkinson Hyperlegible", "atkinson-hyperlegible-latin-400-normal.woff2", "400", "normal"),
    ("atkinson", "Atkinson Hyperlegible", "atkinson-hyperlegible-latin-700-normal.woff2", "700", "normal"),
    ("atkinson", "Atkinson Hyperlegible", "atkinson-hyperlegible-latin-400-italic.woff2", "400", "italic"),
    ("atkinson", "Atkinson Hyperlegible", "atkinson-hyperlegible-latin-700-italic.woff2", "700", "italic"),
    ("space-grotesk", "Space Grotesk", "space-grotesk-latin-wght-normal.woff2", "300 700", "normal"),
    ("literata", "Literata", "literata-latin-wght-normal.woff2", "200 900", "normal"),
    ("literata", "Literata", "literata-latin-wght-italic.woff2", "200 900", "italic"),
    ("source-serif", "Source Serif 4", "source-serif-4-latin-wght-normal.woff2", "200 900", "normal"),
    ("source-serif", "Source Serif 4", "source-serif-4-latin-wght-italic.woff2", "200 900", "italic"),
    ("lora", "Lora", "lora-latin-wght-normal.woff2", "400 700", "normal"),
    ("lora", "Lora", "lora-latin-wght-italic.woff2", "400 700", "italic"),
    ("playfair", "Playfair Display", "playfair-display-latin-wght-normal.woff2", "400 900", "normal"),
    ("fraunces", "Fraunces", "fraunces-latin-wght-normal.woff2", "100 900", "normal"),
    ("jetbrains-mono", "JetBrains Mono", "jetbrains-mono-latin-wght-normal.woff2", "100 800", "normal"),
];

/// El contenido de un fichero de fuente (None si no es uno de los nuestros)
pub fn fuente_bytes(fichero: &str) -> Option<&'static [u8]> {
    macro_rules! f {
        ($($n:literal),*) => { match fichero { $( $n => Some(include_bytes!(concat!("../templates/fuentes/", $n)) as &[u8]), )* _ => None } };
    }
    f!(
        "inter-latin-wght-normal.woff2", "inter-latin-wght-italic.woff2", "work-sans-latin-wght-normal.woff2", "work-sans-latin-wght-italic.woff2",
        "nunito-latin-wght-normal.woff2", "nunito-latin-wght-italic.woff2", "atkinson-hyperlegible-latin-400-normal.woff2",
        "atkinson-hyperlegible-latin-700-normal.woff2", "atkinson-hyperlegible-latin-400-italic.woff2", "atkinson-hyperlegible-latin-700-italic.woff2",
        "space-grotesk-latin-wght-normal.woff2", "literata-latin-wght-normal.woff2", "literata-latin-wght-italic.woff2",
        "source-serif-4-latin-wght-normal.woff2", "source-serif-4-latin-wght-italic.woff2", "lora-latin-wght-normal.woff2",
        "lora-latin-wght-italic.woff2", "playfair-display-latin-wght-normal.woff2", "fraunces-latin-wght-normal.woff2",
        "jetbrains-mono-latin-wght-normal.woff2"
    )
}

/// @font-face de esas tipografías, con los ficheros en `raiz` ("/fuentes/" en el blog)
pub fn css_fuentes(ids: &[&str], raiz: &str) -> String {
    let mut out = String::new();
    for (id, familia, fichero, peso, estilo) in FICHEROS {
        if ids.contains(id) {
            out.push_str(&format!(
                "@font-face{{font-family:'{familia}';src:url(\"{raiz}{fichero}\") format(\"woff2\");font-weight:{peso};font-style:{estilo};font-display:swap}}\n"
            ));
        }
    }
    out
}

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
    /// Columna lateral: "derecha", "izquierda" o "ninguna" (vacío = según `sidebar`, de antes)
    pub lateral: String,
    /// Tipografía de los títulos (vacío = la del texto)
    pub fuente_titulos: String,
    /// Imagen de la cabecera: ruta de una imagen del blog (imagenes/AAAA/MM/x.jpg), o vacío
    pub cabecera_imagen: String,
    /// Alto de la cabecera con imagen, en px (120-600; 0 = 260)
    pub cabecera_alto: u32,
    pub cabecera_centrada: bool,
    /// Degradado con textura (id de texturas::ESTILOS), o vacío: colorea todo el blog y va en la
    /// cabecera si no tiene imagen (el nombre es de cuando solo era para la cabecera)
    pub cabecera_estilo: String,
    /// Cómo se ven las entradas en la portada: "completo" (vacío), "resumen" (tarjetas) o "titulos"
    pub listado: String,
    /// Modo oscuro automático: con el sistema del lector en oscuro, los colores oscuros del tema
    pub oscuro: bool,
    /// Scroll continuo: al llegar al final de la portada o de una categoría se cargan solas las
    /// siguientes, y al final de una entrada, la anterior (también con plantilla de Movable Type).
    /// Activado por defecto (`parse` de unos ajustes vacíos, migración 0027); se quita en Aspecto.
    pub scroll_continuo: bool,
    /// Cuántas personas distintas han leído cada entrada («134 lectores», ver web/lectores.rs)
    pub lectores: bool,
    /// Icono de la pestaña (favicon): una imagen del blog (imagenes/AAAA/MM/x.png) o un
    /// `data:image/...;base64,...` (svg, png o ico). Vacío: sin icono, como siempre.
    pub favicon: String,
}

pub const LATERALES: &[(&str, &str)] = &[("derecha", "A la derecha"), ("izquierda", "A la izquierda"), ("ninguna", "Sin columna")];
pub const LISTADOS: &[(&str, &str, &str)] = &[
    ("completo", "Entradas completas", "Como un blog de siempre: cada entrada entera, una detrás de otra."),
    ("resumen", "Tarjetas", "Una rejilla de tarjetas con la primera imagen y el comienzo de cada entrada."),
    ("titulos", "Solo títulos", "Una lista limpia de títulos con su fecha."),
];

/// Paletas de colores ya hechas: (nombre, fondo, texto, títulos, enlaces)
pub const PALETAS: &[(&str, &str, &str, &str, &str)] = &[
    ("Tinta", "#ffffff", "#1f2328", "#0d1117", "#0969da"),
    ("Arena", "#f7f1e3", "#3b3227", "#2a2118", "#c0562f"),
    ("Bosque", "#f3f6f1", "#24302a", "#18251d", "#2f7d4f"),
    ("Océano", "#f1f6fb", "#1f2d3d", "#0f1e2e", "#1769aa"),
    ("Lavanda", "#f7f5fb", "#2e2a3a", "#1f1b2b", "#7a4fd6"),
    ("Rosa", "#fff7f8", "#3a2a2e", "#2a1a1e", "#d6336c"),
    ("Medianoche", "#0f1420", "#d7dce5", "#ffffff", "#7cb7ff"),
    ("Café", "#1c1714", "#e6dccf", "#fff5e6", "#e0a458"),
];

/// ¿Vale como ruta de imagen del blog para CSS? (solo imagenes/..., sin nada raro)
pub fn ruta_imagen_valida(p: &str) -> bool {
    p.starts_with("imagenes/") && !p.contains("..") && p.len() < 250 && p.chars().all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c))
}

/// Lo que llega como favicon (formulario o MCP), limpio: sin espacios, y si es una imagen del blog,
/// como ruta relativa (imagenes/...) aunque venga con la dirección del blog o con / delante.
/// Los data URI se quedan tal cual. Comprobar después con `favicon_valido` y que la imagen sea del blog.
pub fn limpiar_favicon<'a>(v: &'a str, blog_url: &str) -> &'a str {
    let v = v.trim();
    if v.starts_with("data:") {
        return v;
    }
    let base = format!("{}/", blog_url.trim_end_matches('/'));
    v.strip_prefix(base.as_str()).unwrap_or(v).trim_start_matches('/')
}

/// ¿Vale como favicon? Una imagen del blog o un data URI en base64 de svg, png o ico (como mucho
/// 20 KB, solo caracteres de base64: nada que pueda salirse del atributo).
pub fn favicon_valido(f: &str) -> bool {
    if ruta_imagen_valida(f) {
        return true;
    }
    ["data:image/svg+xml;base64,", "data:image/png;base64,", "data:image/x-icon;base64,", "data:image/vnd.microsoft.icon;base64,"].iter().any(|pre| {
        f.strip_prefix(pre).is_some_and(|b| !b.is_empty() && f.len() <= 20_000 && b.chars().all(|c| c.is_ascii_alphanumeric() || "+/=".contains(c)))
    })
}

impl Settings {
    /// El href del favicon (None: el blog no tiene)
    pub fn favicon_href(&self) -> Option<String> {
        if !favicon_valido(&self.favicon) {
            None
        } else if self.favicon.starts_with("data:") {
            Some(self.favicon.clone())
        } else {
            Some(format!("/{}", self.favicon))
        }
    }
    pub fn parse(json: &str) -> Self {
        let mut s: Settings = serde_json::from_str(json).unwrap_or_default();
        if json.trim() == "{}" || json.trim().is_empty() {
            s.sidebar = true;
            // activado por defecto (blogs nuevos y los de plantilla propia, que no guardan ajustes)
            s.scroll_continuo = true;
        }
        s
    }
    /// Dónde va la columna lateral: "derecha", "izquierda" o "ninguna"
    pub fn lateral_pos(&self) -> &'static str {
        match self.lateral.as_str() {
            "izquierda" => "izquierda",
            "derecha" => "derecha",
            "ninguna" => "ninguna",
            _ if self.sidebar => "derecha",
            _ => "ninguna",
        }
    }
    /// Deja los ajustes dentro de lo permitido (valores raros → por defecto)
    pub fn normalizar(&mut self) {
        let lat = self.lateral_pos();
        self.lateral = lat.to_string();
        self.sidebar = lat != "ninguna";
        if !FONTS.iter().any(|f| f.0 == self.fuente) {
            self.fuente.clear();
        }
        if !FONTS.iter().any(|f| f.0 == self.fuente_titulos) {
            self.fuente_titulos.clear();
        }
        if !ruta_imagen_valida(&self.cabecera_imagen) {
            self.cabecera_imagen.clear();
        }
        if !favicon_valido(&self.favicon) {
            self.favicon.clear();
        }
        if crate::texturas::estilo(&self.cabecera_estilo).is_none() {
            self.cabecera_estilo.clear();
        }
        if self.cabecera_alto != 0 {
            self.cabecera_alto = self.cabecera_alto.clamp(120, 600);
        }
        if self.tamano != 0 {
            self.tamano = self.tamano.clamp(14, 22);
        }
        if self.ancho != 0 {
            self.ancho = self.ancho.clamp(600, 1400);
        }
        if self.posts_per_page != 0 {
            self.posts_per_page = self.posts_per_page.clamp(1, 50);
        }
        if !LISTADOS.iter().any(|l| l.0 == self.listado) || self.listado == "completo" {
            self.listado.clear();
        }
    }
    pub fn per_page(&self) -> usize {
        if self.posts_per_page == 0 { 10 } else { self.posts_per_page.clamp(1, 50) as usize }
    }
}

/// Tipografías que usa el blog (texto y títulos), para publicar sus ficheros
pub fn fuentes_usadas(theme_id: &str, s: &Settings) -> Vec<&'static str> {
    let t = theme(theme_id);
    let texto = if s.fuente.is_empty() { t.fuente } else { &s.fuente };
    let titulos = if !s.fuente_titulos.is_empty() { &s.fuente_titulos } else if !t.fuente_titulos.is_empty() { t.fuente_titulos } else { texto };
    let mut v: Vec<&'static str> = FONTS.iter().map(|f| f.0).filter(|id| *id == texto || *id == titulos).collect();
    v.retain(|id| FICHEROS.iter().any(|f| f.0 == *id));
    v
}

/// CSS final del blog: fuentes + variables + base + tema + CSS propio (saneado).
pub fn blog_css(theme_id: &str, s: &Settings) -> String {
    blog_css_con(theme_id, s, "/fuentes/", None)
}

/// Igual, con las fuentes en otra dirección (la del panel, en la vista previa) y, en la vista previa,
/// `vista_oscura`: Some(true) pone siempre los colores del modo oscuro y Some(false) nunca (así se ve
/// cada uno aunque el sistema de quien edita esté en claro u oscuro). None: según el lector (el blog).
pub fn blog_css_con(theme_id: &str, s: &Settings, raiz_fuentes: &str, vista_oscura: Option<bool>) -> String {
    use crate::render::{safe_color, sanitize_css};
    let t = theme(theme_id);
    let pick = |v: &str, d: &str| safe_color(if v.is_empty() { d } else { v }, d);
    let fuente = if s.fuente.is_empty() { t.fuente } else { &s.fuente };
    let tamano = if s.tamano == 0 { 17 } else { s.tamano.clamp(14, 22) };
    let ancho = if s.ancho == 0 { 1000 } else { s.ancho.clamp(600, 1400) };
    let fuente_titulos = if !s.fuente_titulos.is_empty() { &s.fuente_titulos } else if !t.fuente_titulos.is_empty() { t.fuente_titulos } else { fuente };
    let cabecera = if ruta_imagen_valida(&s.cabecera_imagen) {
        format!(";--cabecera-img:url(\"/{}\");--cabecera-alto:{}px", s.cabecera_imagen, if s.cabecera_alto == 0 { 260 } else { s.cabecera_alto.clamp(120, 600) })
    } else if crate::texturas::estilo(&s.cabecera_estilo).is_some() {
        format!(";--cabecera-alto:{}px", if s.cabecera_alto == 0 { 260 } else { s.cabecera_alto.clamp(120, 600) })
    } else {
        String::new()
    };
    // degradado con textura: colorea todo el blog (y la cabecera, si no tiene imagen)
    let estilo = crate::texturas::estilo(&s.cabecera_estilo);
    let (titulo_antes, texto_antes) = (pick(&s.titulo, t.titulo), pick(&s.texto, t.texto));
    let imagen = ruta_imagen_valida(&s.cabecera_imagen).then_some((titulo_antes.as_str(), texto_antes.as_str()));
    let estilo_css = crate::texturas::css_tema(&s.cabecera_estilo, s.oscuro, vista_oscura, imagen);
    // modo oscuro: los colores oscuros del tema cuando el lector tiene el sistema en oscuro
    let oscuro = match (s.oscuro, t.oscuro, vista_oscura) {
        _ if estilo.is_some() => String::new(),
        (true, Some([f, x, ti, a]), v) if v != Some(false) => {
            let vars = format!(":root{{--fondo:{f};--texto:{x};--titulo:{ti};--acento:{a};color-scheme:dark}}");
            if v == Some(true) { format!("{vars}\n") } else { format!("@media (prefers-color-scheme:dark){{{vars}}}\n") }
        }
        _ => String::new(),
    };
    let esquema = if let Some(e) = estilo {
        if e.es_oscuro() { "dark" } else if s.oscuro { "light dark" } else { "light" }
    } else if t.oscuro.is_none() { "dark" } else if s.oscuro { "light dark" } else { "light" };
    format!(
        "{}:root{{--fondo:{};--texto:{};--titulo:{};--acento:{};--fuente:{};--fuente-titulos:{};--tamano:{}px;--ancho:{}px{};color-scheme:{}}}\n{}{}\n{}\n{}/* CSS del autor */\n{}\n",
        css_fuentes(&fuentes_usadas(theme_id, s), raiz_fuentes),
        pick(&s.fondo, t.fondo),
        pick(&s.texto, t.texto),
        pick(&s.titulo, t.titulo),
        pick(&s.acento, t.acento),
        font_stack(fuente),
        font_stack(fuente_titulos),
        tamano,
        ancho,
        cabecera,
        esquema,
        oscuro,
        include_str!("../templates/themes/base.css"),
        t.css,
        estilo_css,
        sanitize_css(&s.custom_css),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cada_fichero_de_fuente_existe() {
        for f in FICHEROS {
            assert!(fuente_bytes(f.2).is_some_and(|b| b.starts_with(b"wOF2")), "falta {}", f.2);
            assert!(FONTS.iter().any(|x| x.0 == f.0), "{} no está en FONTS", f.0);
        }
        for t in THEMES {
            assert!(FONTS.iter().any(|x| x.0 == t.fuente), "tema {}: fuente {}", t.id, t.fuente);
            assert!(t.fuente_titulos.is_empty() || FONTS.iter().any(|x| x.0 == t.fuente_titulos));
        }
    }

    #[test]
    fn fuentes_y_modo_oscuro() {
        let mut s = Settings::parse("{}");
        let css = blog_css("revista", &s);
        assert!(css.contains("@font-face{font-family:'Source Serif 4';src:url(\"/fuentes/source-serif-4-latin-wght-normal.woff2\")"));
        assert!(css.contains("font-family:'Playfair Display'"));
        assert!(!css.contains("prefers-color-scheme"));
        s.oscuro = true;
        assert!(blog_css("revista", &s).contains("@media (prefers-color-scheme:dark){:root{--fondo:#161514"));
        assert!(blog_css_con("revista", &s, "/x/", Some(true)).contains("\n:root{--fondo:#161514"));
        assert!(!blog_css_con("revista", &s, "/x/", Some(false)).contains("#161514"));
        // los temas de siempre no cargan fuentes
        assert!(!blog_css("clasico", &Settings::parse("{}")).contains("@font-face"));
        // y un tema que no existe es el clásico
        assert_eq!(theme("nada").id, "clasico");
    }

    #[test]
    fn ajustes_de_antes_siguen_valiendo() {
        // blogs guardados antes de que existiera «lateral»
        assert_eq!(Settings::parse(r#"{"sidebar":true}"#).lateral_pos(), "derecha");
        assert_eq!(Settings::parse(r#"{"sidebar":false}"#).lateral_pos(), "ninguna");
        assert_eq!(Settings::parse("{}").lateral_pos(), "derecha");
        assert_eq!(Settings::parse(r#"{"sidebar":true,"lateral":"izquierda"}"#).lateral_pos(), "izquierda");
    }

    #[test]
    fn limpiar_favicon_deja_rutas_del_blog() {
        let url = "https://roge.zonalibre.org";
        assert_eq!(limpiar_favicon(" imagenes/2026/12/i.png ", url), "imagenes/2026/12/i.png");
        assert_eq!(limpiar_favicon("/imagenes/2026/12/i.png", url), "imagenes/2026/12/i.png");
        assert_eq!(limpiar_favicon("https://roge.zonalibre.org/imagenes/2026/12/i.png", url), "imagenes/2026/12/i.png");
        assert_eq!(limpiar_favicon("", url), "");
        let svg = "data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=";
        assert_eq!(limpiar_favicon(svg, url), svg);
        // la dirección de otro sitio no se convierte en ruta del blog, y no vale
        let fuera = limpiar_favicon("https://otro.sitio/imagenes/x.png", url);
        assert!(!favicon_valido(fuera));
        assert!(!favicon_valido(limpiar_favicon("/../../etc/passwd", url)));
    }

    #[test]
    fn favicon_solo_imagen_del_blog_o_data_uri() {
        assert_eq!(Settings::parse("{}").favicon_href(), None);
        assert_eq!(Settings::parse(r#"{"favicon":"imagenes/2026/12/icono.png"}"#).favicon_href().as_deref(), Some("/imagenes/2026/12/icono.png"));
        let svg = "data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=";
        assert_eq!(Settings::parse(&format!(r#"{{"favicon":"{svg}"}}"#)).favicon_href().as_deref(), Some(svg));
        for malo in ["../../etc/passwd", "https://otro.sitio/x.ico", "data:image/svg+xml,<svg onload=x>", "data:image/svg+xml;base64,\"><script>", "data:text/html;base64,PGI+"] {
            let mut s = Settings { favicon: malo.into(), ..Default::default() };
            assert_eq!(s.favicon_href(), None, "{malo}");
            s.normalizar();
            assert!(s.favicon.is_empty());
        }
    }

    #[test]
    fn normalizar_quita_lo_raro() {
        let mut s = Settings::parse(r#"{"lateral":"arriba","fuente_titulos":"comic","cabecera_imagen":"../../etc/passwd","cabecera_alto":5000,"listado":"x"}"#);
        s.normalizar();
        assert_eq!(s.lateral, "ninguna");
        assert!(s.fuente_titulos.is_empty() && s.cabecera_imagen.is_empty() && s.listado.is_empty());
        assert_eq!(s.cabecera_alto, 600);
    }

    #[test]
    fn css_con_cabecera_y_fuente_de_titulos() {
        let mut s = Settings::parse("{}");
        s.cabecera_imagen = "imagenes/2026/11/mar.jpg".into();
        s.fuente_titulos = "georgia".into();
        let css = blog_css("minimal", &s);
        assert!(css.contains("--cabecera-img:url(\"/imagenes/2026/11/mar.jpg\");--cabecera-alto:260px"));
        assert!(css.contains("--fuente-titulos:Georgia"));
        s.cabecera_imagen = "imagenes/x\");}body{x:url(\"y".into();
        assert!(!blog_css("minimal", &s).contains("--cabecera-img:"));
    }

    #[test]
    fn cabecera_con_degradado() {
        let mut s = Settings::parse(r#"{"cabecera_estilo":"hora-indigo","cabecera_alto":300}"#);
        s.normalizar();
        let css = blog_css("moderno", &s);
        assert!(css.contains(".cabecera.con-estilo{background:") && css.contains("--cabecera-alto:300px"));
        // colorea todo el blog: variables y fondo de la página, sin los colores oscuros del tema
        assert!(css.contains("/* tema: Hora índigo (rayado) */") && css.contains("--fondo-pagina:") && css.contains("body{background:var(--fondo-pagina"));
        assert!(!css.contains("#0f172a") && !css.contains("background-attachment"));
        // con imagen, la imagen se queda en la cabecera y el degradado colorea el resto
        let mut s = Settings::parse(r#"{"cabecera_estilo":"hora-indigo","cabecera_imagen":"imagenes/2026/11/mar.jpg"}"#);
        s.normalizar();
        assert_eq!(s.cabecera_estilo, "hora-indigo");
        let css = blog_css("moderno", &s);
        assert!(css.contains("--cabecera-img:") && css.contains("/* tema: Hora índigo") && !css.contains(".cabecera.con-estilo{"));
        // y dentro de la cabecera con imagen, los colores de antes (los del tema, no los del degradado)
        assert!(css.contains(".cabecera.con-imagen{--titulo:#111827;--texto:#1f2937}"));
        let mut s = Settings::parse(r#"{"cabecera_estilo":"x\"}body{"}"#);
        s.normalizar();
        assert!(s.cabecera_estilo.is_empty() && !blog_css("moderno", &s).contains("con-estilo"));
    }

    #[test]
    fn degradado_claro_con_modo_oscuro() {
        // un degradado claro con modo oscuro automático: variante oscura según el lector, o a la fuerza en la vista previa
        let mut s = Settings::parse(r#"{"cabecera_estilo":"menta","oscuro":true}"#);
        s.normalizar();
        let auto = blog_css("moderno", &s);
        assert!(auto.contains("@media (prefers-color-scheme:dark){:root{--fondo:") && auto.contains("color-scheme:light dark"));
        let forzado = blog_css_con("moderno", &s, "/x/", Some(true));
        assert!(!forzado.contains("@media (prefers-color-scheme:dark){:root{--fondo:") && forzado.matches("--fondo-pagina:").count() == 2);
        assert_eq!(blog_css_con("moderno", &s, "/x/", Some(false)).matches("--fondo-pagina:").count(), 1);
        // sin modo oscuro, solo la clara; un degradado oscuro es siempre oscuro
        s.oscuro = false;
        assert_eq!(blog_css_con("moderno", &s, "/x/", Some(true)).matches("--fondo-pagina:").count(), 1);
        let s = Settings::parse(r#"{"cabecera_estilo":"tormenta","oscuro":true}"#);
        let css = blog_css_con("revista", &s, "/x/", Some(true));
        assert!(css.contains("color-scheme:dark}") && css.matches("--fondo-pagina:").count() == 1);
    }
}
