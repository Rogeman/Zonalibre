//! Degradados con textura: un tema de colores para todo el blog.
//!
//! El degradado entero va en la cabecera (si no tiene imagen); la página lleva una versión muy suave
//! (el degradado mezclado con el fondo y la textura casi transparente) y los colores del texto,
//! los enlaces, las fechas, las cajas y los botones salen de las cuatro paradas, comprobados a AA.
//!
//! Cada estilo es un degradado de cuatro paradas con una textura encima, todo hecho con CSS
//! (gradientes y SVG pequeños en data:), sin imágenes ni animaciones: pesa poco y no gasta CPU.
//! El color del texto (claro u oscuro) y un velo uniforme se calculan solos para que el título y
//! el lema lleguen a contraste AA (4,5:1) en cualquier punto del degradado, textura incluida.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Textura {
    Rayado,
    Cruzado,
    Ondas,
    Grano,
    Cifras,
    Anillos,
    Puntos,
    Cuadricula,
    Grabado,
    Curvas,
}

impl Textura {
    pub fn nombre(self) -> &'static str {
        match self {
            Textura::Rayado => "rayado",
            Textura::Cruzado => "tramado cruzado",
            Textura::Ondas => "ondas",
            Textura::Grano => "grano",
            Textura::Cifras => "cifras",
            Textura::Anillos => "anillos",
            Textura::Puntos => "puntos",
            Textura::Cuadricula => "cuadrícula",
            Textura::Grabado => "grabado",
            Textura::Curvas => "curvas de nivel",
        }
    }
    /// Opacidad de la textura (sobre el color del texto)
    fn opacidad(self) -> f64 {
        match self {
            Textura::Grano => 0.22,
            Textura::Cifras => 0.20,
            Textura::Puntos | Textura::Anillos => 0.20,
            Textura::Cuadricula | Textura::Cruzado => 0.12,
            _ => 0.16,
        }
    }
}

pub struct Estilo {
    pub id: &'static str,
    pub nombre: &'static str,
    pub paradas: [&'static str; 4],
    pub textura: Textura,
}

const fn e(id: &'static str, nombre: &'static str, paradas: [&'static str; 4], textura: Textura) -> Estilo {
    Estilo { id, nombre, paradas, textura }
}

use Textura::*;

pub const ESTILOS: &[Estilo] = &[
    // oscuros: texto claro
    e("hora-indigo", "Hora índigo", ["#1f2148", "#3a3a78", "#6b4f8f", "#a8708f"], Rayado),
    e("humo-de-cedro", "Humo de cedro", ["#1c1714", "#362c25", "#574739", "#7a6650"], Ondas),
    e("noche-de-puerto", "Noche de puerto", ["#0e1a2e", "#1f3550", "#3b5571", "#6a7290"], Anillos),
    e("tinta-de-calamar", "Tinta de calamar", ["#111418", "#1e2a33", "#2d4048", "#4a5d5a"], Cifras),
    e("vendimia", "Vendimia", ["#2a0f1c", "#4a1a2c", "#6e2a3a", "#94483f"], Grano),
    e("musgo", "Musgo", ["#0b130e", "#18291d", "#2c4430", "#4c6a48"], Grabado),
    e("brasas", "Brasas", ["#1a0d08", "#3d1a0e", "#6d2c12", "#9c4418"], Puntos),
    e("tormenta", "Tormenta", ["#1a1d24", "#2b3140", "#434c60", "#5d6880"], Cruzado),
    e("aurora", "Aurora", ["#071a1c", "#0d3b3c", "#1c5e55", "#3a6f7a"], Curvas),
    e("ciruela", "Ciruela", ["#1d1027", "#3a1f47", "#5a2f63", "#7b4170"], Cuadricula),
    // claros: texto oscuro
    e("niebla-de-luna", "Niebla de luna", ["#ece9e1", "#d9d8d4", "#c8ccd3", "#b8c0cd"], Grano),
    e("muelle-al-alba", "Muelle al alba", ["#f6d9b8", "#f1bfa0", "#e8a598", "#d99aa8"], Anillos),
    e("papel-de-arroz", "Papel de arroz", ["#f5efe2", "#ede3cf", "#e3d5bb", "#d8c7a6"], Cifras),
    e("menta", "Menta", ["#e3f4ec", "#cfeadf", "#bde0d6", "#a9d3cf"], Puntos),
    e("melocoton", "Melocotón", ["#fde3cf", "#fbd0b5", "#f7bb9d", "#f1a98e"], Rayado),
    e("lavanda", "Lavanda", ["#ece6f6", "#ddd3ef", "#cfc2e6", "#c0b3de"], Ondas),
    e("salvia", "Salvia", ["#e4e9dc", "#cfd8c4", "#b9c7ad", "#a6b89a"], Grabado),
    e("cielo-de-enero", "Cielo de enero", ["#e6f0fa", "#cfe2f4", "#b6d2ee", "#a3c3e6"], Cuadricula),
    e("mediodia", "Mediodía", ["#fbf4c9", "#f6e7a8", "#efd78e", "#e5c57c"], Cruzado),
    e("arcilla", "Arcilla", ["#f0ddd0", "#e6c6b4", "#d9ad99", "#c99683"], Curvas),
];

pub fn estilo(id: &str) -> Option<&'static Estilo> {
    ESTILOS.iter().find(|e| e.id == id)
}

const CLARO: &str = "#fbf8f2";
const OSCURO: &str = "#17140f";

fn rgb(hex: &str) -> [f64; 3] {
    let h = hex.trim_start_matches('#');
    let c = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).unwrap_or(0) as f64 / 255.0;
    [c(0), c(2), c(4)]
}
fn mezcla(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}
fn luminancia(c: [f64; 3]) -> f64 {
    let l = |v: f64| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    0.2126 * l(c[0]) + 0.7152 * l(c[1]) + 0.0722 * l(c[2])
}
pub fn contraste(a: [f64; 3], b: [f64; 3]) -> f64 {
    let (x, y) = (luminancia(a), luminancia(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// Lo que hace falta para que el texto se lea: (color del texto, color del velo, opacidad del velo, contraste mínimo)
pub struct Lectura {
    pub texto: &'static str,
    pub velo: &'static str,
    pub alfa: f64,
    #[cfg_attr(not(test), allow(dead_code))]
    pub minimo: f64,
}

impl Estilo {
    /// Los colores del fondo por los que pasa el degradado (paradas y puntos intermedios)
    fn muestras(&self) -> Vec<[f64; 3]> {
        let p: Vec<[f64; 3]> = self.paradas.iter().map(|h| rgb(h)).collect();
        let mut v = Vec::new();
        for w in p.windows(2) {
            for k in 0..4 {
                v.push(mezcla(w[0], w[1], k as f64 / 4.0));
            }
        }
        v.push(p[3]);
        v
    }
    /// Contraste mínimo del texto con este velo: el peor punto del degradado, con la textura encima
    fn minimo_con(&self, texto: &str, velo: &str, alfa: f64) -> f64 {
        let (t, v, o) = (rgb(texto), rgb(velo), self.textura.opacidad());
        self.muestras().into_iter().map(|c| contraste(t, mezcla(mezcla(c, v, alfa), t, o))).fold(f64::MAX, f64::min)
    }
    /// Texto claro u oscuro, el que necesite menos velo para llegar a 4,5:1
    pub fn lectura(&self) -> Lectura {
        let mut mejor: Option<Lectura> = None;
        for (texto, velo) in [(CLARO, "#000000"), (OSCURO, "#ffffff")] {
            let mut alfa = 0.0;
            while alfa < 0.9 && self.minimo_con(texto, velo, alfa) < 4.6 {
                alfa += 0.02;
            }
            let l = Lectura { texto, velo, alfa, minimo: self.minimo_con(texto, velo, alfa) };
            if mejor.as_ref().is_none_or(|m| l.alfa < m.alfa) {
                mejor = Some(l);
            }
        }
        mejor.unwrap()
    }

    /// La capa de la textura (un background-image) en el color `c` con opacidad `o`
    fn capa(&self, c: &str, o: f64) -> String {
        let [r, g, b] = rgb(c).map(|v| (v * 255.0).round() as u8);
        let col = format!("rgba({r},{g},{b},{o:.2})");
        // en los SVG el color va en hex con su opacidad aparte (y el # escapado)
        let hex = c.replace('#', "%23");
        let svg = |w: u32, h: u32, cuerpo: String| {
            format!("url(\"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='{w}' height='{h}'%3E{cuerpo}%3C/svg%3E\") 0 0/{w}px {h}px")
        };
        match self.textura {
            Rayado => format!("repeating-linear-gradient(135deg,{col} 0 1px,transparent 1px 7px)"),
            Cruzado => format!("repeating-linear-gradient(45deg,{col} 0 1px,transparent 1px 9px),repeating-linear-gradient(-45deg,{col} 0 1px,transparent 1px 9px)"),
            Grabado => format!("repeating-linear-gradient(160deg,{col} 0 .8px,transparent .8px 4px)"),
            Puntos => format!("radial-gradient(circle,{col} 0 1.2px,transparent 1.6px) 0 0/8px 8px"),
            Anillos => format!("radial-gradient(circle,transparent 0 1.8px,{col} 2px 2.9px,transparent 3.1px) 0 0/11px 11px"),
            Cuadricula => format!("linear-gradient({col} 1px,transparent 1px) 0 0/18px 18px,linear-gradient(90deg,{col} 1px,transparent 1px) 0 0/18px 18px"),
            Ondas => svg(
                120,
                14,
                format!("%3Cpath d='M0 7 C20 1 40 1 60 7 S100 13 120 7' fill='none' stroke='{hex}' stroke-opacity='{o:.2}' stroke-width='1'/%3E"),
            ),
            Curvas => svg(
                160,
                160,
                format!(
                    "%3Cg fill='none' stroke='{hex}' stroke-opacity='{o:.2}'%3E%3Cellipse cx='40' cy='50' rx='18' ry='12'/%3E%3Cellipse cx='40' cy='50' rx='34' ry='24'/%3E%3Cellipse cx='40' cy='50' rx='52' ry='38'/%3E%3Cellipse cx='130' cy='125' rx='14' ry='10'/%3E%3Cellipse cx='130' cy='125' rx='30' ry='22'/%3E%3Cellipse cx='130' cy='125' rx='48' ry='36'/%3E%3C/g%3E"
                ),
            ),
            Grano => svg(
                140,
                140,
                format!(
                    "%3Cfilter id='g'%3E%3CfeTurbulence type='fractalNoise' baseFrequency='.9' numOctaves='2' stitchTiles='stitch'/%3E%3CfeColorMatrix values='0 0 0 0 {r1:.3} 0 0 0 0 {g1:.3} 0 0 0 0 {b1:.3} {o2:.2} 0 0 0 0'/%3E%3C/filter%3E%3Crect width='100%25' height='100%25' filter='url(%23g)'/%3E",
                    r1 = r as f64 / 255.0,
                    g1 = g as f64 / 255.0,
                    b1 = b as f64 / 255.0,
                    o2 = o * 2.0
                ),
            ),
            Cifras => {
                let filas = ["3 1 4 1 5 9 2 6", "5 3 5 8 9 7 9 3", "2 3 8 4 6 2 6 4", "3 3 8 3 2 7 9 5", "0 2 8 8 4 1 9 7", "1 6 9 3 9 9 3 7"];
                let t: String = filas
                    .iter()
                    .enumerate()
                    .map(|(i, f)| format!("%3Ctext x='1' y='{}'%3E{}%3C/text%3E", 9 + i * 11, f.replace(' ', "%20")))
                    .collect();
                svg(96, 66, format!("%3Cg fill='{hex}' fill-opacity='{o:.2}' font-family='monospace' font-size='9' xml:space='preserve'%3E{t}%3C/g%3E"))
            }
        }
    }

    /// El background completo: textura, velo y degradado
    pub fn fondo(&self) -> String {
        let l = self.lectura();
        let [r, g, b] = rgb(l.velo).map(|v| (v * 255.0).round() as u8);
        let p = &self.paradas;
        format!(
            "{},linear-gradient(rgba({r},{g},{b},{a:.2}),rgba({r},{g},{b},{a:.2})),linear-gradient(115deg,{} 0%,{} 33%,{} 66%,{} 100%)",
            self.capa(l.texto, self.textura.opacidad()),
            p[0],
            p[1],
            p[2],
            p[3],
            a = l.alfa
        )
    }
}

/// CSS de la cabecera con el estilo `id` (vacío si no existe)
pub fn css_cabecera(id: &str) -> String {
    let Some(e) = estilo(id) else { return String::new() };
    let l = e.lectura();
    format!(
        "/* cabecera: {} ({}) */\n.cabecera.con-estilo{{background:{};min-height:var(--cabecera-alto,260px);display:flex;align-items:flex-end;margin-bottom:32px;border:0}}\
.cabecera.con-estilo>.ancho{{width:100%}}\
.cabecera.con-estilo .titulo-blog,.cabecera.con-estilo .lema{{color:{};opacity:1;text-shadow:none}}\
@media (max-width:760px){{.cabecera.con-estilo{{min-height:min(var(--cabecera-alto,260px),200px)}}}}\n",
        e.nombre,
        e.textura.nombre(),
        e.fondo(),
        l.texto
    )
}


fn hex(c: [f64; 3]) -> String {
    let [r, g, b] = c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    format!("#{r:02x}{g:02x}{b:02x}")
}
fn saturacion(c: [f64; 3]) -> f64 {
    c.iter().cloned().fold(0.0, f64::max) - c.iter().cloned().fold(1.0, f64::min)
}
/// Contraste mínimo de `c` sobre todos los fondos `fs`
fn peor(c: [f64; 3], fs: &[[f64; 3]]) -> f64 {
    fs.iter().map(|f| contraste(c, *f)).fold(f64::MAX, f64::min)
}
/// Lleva `c` hacia `hacia` (negro o blanco) a pasos hasta llegar a `min` sobre todos los fondos
fn hasta(mut c: [f64; 3], hacia: [f64; 3], fs: &[[f64; 3]], min: f64) -> [f64; 3] {
    let mut n = 0;
    while peor(c, fs) < min && n < 60 {
        c = mezcla(c, hacia, 0.06);
        n += 1;
    }
    c
}

/// Los colores de la página con un estilo, en claro o en oscuro
pub struct Paleta {
    pub oscura: bool,
    pub fondo: String,
    pub texto: String,
    pub titulo: String,
    pub acento: String,
    /// fechas, autor, pie: texto secundario (también a AA)
    pub suave: String,
    /// fondo de tarjetas, cajas de la columna y campos del formulario
    pub caja: String,
    pub borde: String,
    /// el background de la página: textura tenue, degradado suave y el fondo
    pub pagina: String,
    /// el peor contraste del texto, los enlaces y lo secundario sobre la página y las cajas
    #[cfg_attr(not(test), allow(dead_code))]
    pub minimo: f64,
}

impl Estilo {
    /// ¿Es un degradado oscuro (con texto claro encima)?
    pub fn es_oscuro(&self) -> bool {
        self.lectura().texto == CLARO
    }
    /// La paleta de la página: `oscura` = la variante para el modo oscuro
    pub fn paleta(&self, oscura: bool) -> Paleta {
        let p: Vec<[f64; 3]> = self.paradas.iter().map(|h| rgb(h)).collect();
        let (blanco, negro) = ([1.0; 3], [0.0; 3]);
        let propio = self.es_oscuro() == oscura;
        // la parada más viva da el color de los enlaces
        let viva = *p.iter().max_by(|a, b| saturacion(**a).total_cmp(&saturacion(**b))).unwrap();
        let fondo = match (oscura, propio) {
            (false, true) => mezcla(blanco, p[0], 0.5),
            (false, false) => mezcla(blanco, p[3], 0.07),
            (true, true) => mezcla(p[0], negro, 0.35),
            (true, false) => mezcla(rgb("#121214"), p[3], 0.12),
        };
        // el degradado de la página: las paradas muy mezcladas con el fondo
        let tinte = match (oscura, propio) {
            (false, true) => 0.28,
            (false, false) => 0.10,
            (true, true) => 0.30,
            (true, false) => 0.07,
        };
        let suaves: Vec<[f64; 3]> = p.iter().map(|c| mezcla(fondo, *c, tinte)).collect();
        let caja = if oscura { mezcla(fondo, blanco, 0.06) } else { mezcla(fondo, blanco, 0.7) };
        // en la página la textura casi no se ve (las cifras, que son letras, todavía menos: no deben competir con el texto)
        let (extremo, o) = (if oscura { blanco } else { negro }, self.textura.opacidad() * if self.textura == Cifras { 0.12 } else { 0.3 });
        // fondos donde puede caer el texto: la página (con la textura del color del texto) y las cajas
        let fondos = |t: [f64; 3]| -> Vec<[f64; 3]> {
            let mut v: Vec<[f64; 3]> = suaves.iter().map(|c| mezcla(*c, t, o)).collect();
            v.push(fondo);
            v.push(caja);
            v
        };
        let mut texto = mezcla(extremo, viva, 0.25);
        for _ in 0..3 {
            texto = hasta(texto, extremo, &fondos(texto), 7.0);
        }
        let fs = fondos(texto);
        let titulo = hasta(mezcla(texto, extremo, 0.4), extremo, &fs, 7.0);
        // en los degradados pálidos el enlace saldría gris: se aviva el color antes de oscurecerlo o aclararlo
        let viva = {
            let m = (viva[0] + viva[1] + viva[2]) / 3.0;
            let k = ((if oscura { 0.35 } else { 0.5 }) / saturacion(viva).max(0.01)).clamp(1.0, 4.0);
            viva.map(|v| (m + (v - m) * k).clamp(0.0, 1.0))
        };
        let acento = hasta(viva, extremo, &fs, 4.6);
        let suave = hasta(mezcla(texto, fondo, 0.35), extremo, &fs, 4.6);
        let borde = mezcla(fondo, texto, 0.18);
        let minimo = [texto, acento, suave].iter().map(|c| peor(*c, &fs)).fold(f64::MAX, f64::min);
        let pagina = format!(
            "{},linear-gradient(115deg,{} 0%,{} 33%,{} 66%,{} 100%)",
            self.capa(&hex(texto), o),
            hex(suaves[0]),
            hex(suaves[1]),
            hex(suaves[2]),
            hex(suaves[3])
        );
        Paleta {
            oscura,
            fondo: hex(fondo),
            texto: hex(texto),
            titulo: hex(titulo),
            acento: hex(acento),
            suave: hex(suave),
            caja: hex(caja),
            borde: hex(borde),
            pagina,
            minimo,
        }
    }
}

impl Paleta {
    fn variables(&self) -> String {
        format!(
            ":root{{--fondo:{};--texto:{};--titulo:{};--acento:{};--suave:{};--caja:{};--borde:{};--fondo-pagina:{};color-scheme:{}}}",
            self.fondo,
            self.texto,
            self.titulo,
            self.acento,
            self.suave,
            self.caja,
            self.borde,
            self.pagina,
            if self.oscura { "dark" } else { "light" }
        )
    }
}

/// CSS del tema con el estilo `id`: los colores de toda la página y la cabecera.
/// `oscuro_auto`: el blog tiene el modo oscuro automático (los degradados claros tienen variante
/// oscura; los oscuros son siempre oscuros). `vista_oscura` como en themes::blog_css_con.
/// `imagen`: None si la cabecera lleva el degradado; Some((títulos, texto)) si tiene imagen, con los
/// colores que tenía el blog: dentro de la cabecera se quedan esos (el título y el lema se pensaron
/// para esa imagen; con los del degradado un título claro puede acabar sobre una imagen clara).
pub fn css_tema(id: &str, oscuro_auto: bool, vista_oscura: Option<bool>, imagen: Option<(&str, &str)>) -> String {
    let Some(e) = estilo(id) else { return String::new() };
    let principal = e.paleta(e.es_oscuro());
    let mut css = format!("/* tema: {} ({}) */\n{}\n", e.nombre, e.textura.nombre(), principal.variables());
    if !e.es_oscuro() && oscuro_auto && vista_oscura != Some(false) {
        let v = e.paleta(true).variables();
        if vista_oscura == Some(true) {
            css.push_str(&v);
        } else {
            css.push_str(&format!("@media (prefers-color-scheme:dark){{{v}}}"));
        }
        css.push('\n');
    }
    // sin background-attachment:fixed: en el móvil obliga a repintar al hacer scroll
    css.push_str(
        "body{background:var(--fondo-pagina,none),var(--fondo)}\
.fecha,.pie-entrada,.pie,.aviso,.vacio,.archivo-meta,.scroll-estado,.lateral h3{opacity:1;color:var(--suave)}\
.lema{opacity:1;color:var(--suave)}\
.tarjeta{background:var(--caja);border-color:var(--borde)}\
.lateral .caja{background:var(--caja);border:1px solid var(--borde);border-radius:12px;padding:16px 18px}\
.entrada,.lista-titulos li,.comentarios,.pie{border-color:var(--borde)}\
.cuerpo pre{background:var(--caja);border:1px solid var(--borde)}\
.cuerpo td,.cuerpo th{border-color:var(--borde)}\
.form-comentario input,.form-comentario textarea{background:var(--caja);color:var(--texto);border-color:var(--suave)}\
.form-comentario button,.boton-comentar{background:var(--acento);color:var(--fondo)}\
.tarjeta-imagen{background:var(--borde)}\n",
    );
    match imagen {
        None => css.push_str(&css_cabecera(id)),
        Some((titulo, texto)) => css.push_str(&format!(".cabecera.con-imagen{{--titulo:{titulo};--texto:{texto}}}\n")),
    }
    css
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn todos_llegan_a_aa() {
        assert_eq!(ESTILOS.len(), 20);
        for e in ESTILOS {
            let l = e.lectura();
            assert!(l.minimo >= 4.5, "{}: contraste {:.2}", e.id, l.minimo);
            // que el velo no se coma el degradado
            assert!(l.alfa <= 0.36, "{}: velo {:.2}", e.id, l.alfa);
        }
    }

    #[test]
    fn paletas_de_pagina_a_aa() {
        for e in ESTILOS {
            for oscura in [false, true] {
                let p = e.paleta(oscura);
                // texto, enlaces y fechas sobre la página (degradado suave y textura) y sobre las cajas
                assert!(p.minimo >= 4.5, "{} oscura={oscura}: {:.2}", e.id, p.minimo);
                let (f, t) = (rgb(&p.fondo), rgb(&p.texto));
                assert!(contraste(t, f) >= 7.0, "{} oscura={oscura}: texto {:.2}", e.id, contraste(t, f));
                // el botón: letra del color del fondo sobre el acento
                assert!(contraste(rgb(&p.acento), f) >= 4.5, "{}", e.id);
                assert_eq!(luminancia(f) < 0.2, oscura, "{} oscura={oscura}: fondo {}", e.id, p.fondo);
                assert!(!p.pagina.contains('<') && !p.pagina.contains("fixed"));
            }
        }
    }

    #[test]
    fn ids_unicos_y_css_sin_comillas_dobles_sueltas() {
        for (i, a) in ESTILOS.iter().enumerate() {
            assert!(ESTILOS[i + 1..].iter().all(|b| b.id != a.id));
            let css = css_cabecera(a.id);
            assert!(css.contains(".cabecera.con-estilo{background:"));
            // nada que pueda cerrar el <style> ni SVG sin escapar
            assert!(!css.contains('<'), "{}", a.id);
        }
        assert!(css_cabecera("no-existe").is_empty());
    }

    /// Página con todos los estilos, para enseñarlos antes de publicar:
    /// MUESTRA_TEXTURAS=/ruta/muestra.html cargo test muestra_html -- --ignored
    #[test]
    #[ignore]
    fn muestra_html() {
        let ruta = std::env::var("MUESTRA_TEXTURAS").expect("MUESTRA_TEXTURAS");
        let mut h = String::from(
            "<!doctype html><meta charset=utf-8><meta name=viewport content='width=device-width,initial-scale=1'><title>Degradados con textura</title>\
<style>body{margin:0;font:15px/1.4 system-ui,sans-serif}.lado{padding:24px}.claro{background:#faf9f6;color:#222}.oscuro{background:#16181d;color:#ddd}\
h1{font-size:20px;margin:0 0 14px}.rej{display:grid;grid-template-columns:repeat(auto-fill,minmax(230px,1fr));gap:14px}\
.cab{height:130px;border-radius:10px;display:flex;flex-direction:column;justify-content:flex-end;padding:14px}\
.cab b{font-size:24px;font-family:Georgia,serif}.cab span{font-size:14px}.pie{font-size:12px;opacity:.75;margin-top:4px}</style>",
        );
        for (clase, titulo) in [("claro", "Página en modo claro"), ("oscuro", "Página en modo oscuro")] {
            h.push_str(&format!("<section class='lado {clase}'><h1>{titulo}</h1><div class=rej>"));
            for e in ESTILOS {
                let l = e.lectura();
                h.push_str(&format!(
                    "<div><div class=cab style=\"background:{};color:{}\"><b>{}</b><span>Un blog de zonalibre</span></div><div class=pie>{} · contraste {:.1}:1</div></div>",
                    e.fondo().replace('"', "&quot;"),
                    l.texto,
                    e.nombre,
                    e.textura.nombre(),
                    l.minimo
                ));
            }
            h.push_str("</div></section>");
        }
        std::fs::write(ruta, h).unwrap();
    }
}
