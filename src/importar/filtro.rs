//! Filtro de la vista previa: qué tipos de publicación (con foto, solo un enlace, con texto),
//! palabras que la excluyen o que tiene que llevar, y fechas.
//!
//! - Una publicación puede ser de varios tipos (una foto con texto): entra si alguno está marcado.
//! - Todo lo que tiene contenido cae en algún tipo, para que ninguna se pierda entre casillas.
//! - Las palabras se buscan sin distinguir mayúsculas, tildes ni signos («felicidades» encuentra
//!   «¡¡Felicidades!!»), en el título, el texto, los nombres de los enlaces y los pies de foto.

use super::{texto_plano, Publicacion, URL};
use chrono::NaiveDate;
#[cfg(test)]
use chrono::NaiveDateTime;
use serde::Deserialize;

/// Con menos palabras propias que esto, una publicación con enlace es «solo un enlace»
const POCAS_PALABRAS: usize = 4;
const MAX_PALABRAS_FILTRO: usize = 50;

/// Lo que llega en la URL de la vista previa (`?filtro=1&foto=1&texto=1&excluir=…`)
#[derive(Debug, Default, Clone, Deserialize)]
pub struct Filtro {
    /// presente si se ha enviado el formulario (si no, todos los tipos marcados)
    #[serde(default)]
    pub filtro: Option<String>,
    #[serde(default)]
    pub foto: Option<String>,
    #[serde(default)]
    pub enlace: Option<String>,
    #[serde(default)]
    pub texto: Option<String>,
    #[serde(default)]
    pub excluir: String,
    #[serde(default)]
    pub solo: String,
    #[serde(default)]
    pub desde: String,
    #[serde(default)]
    pub hasta: String,
    /// página de la lista (la vista previa va de 50 en 50)
    #[serde(default)]
    pub pagina: Option<usize>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Tipos {
    pub foto: bool,
    pub enlace: bool,
    pub texto: bool,
}

/// minúsculas, sin tildes y sin signos: «¡¡Felicidades, Íñigo!!» -> «felicidades inigo»
pub fn normalizar(s: &str) -> String {
    let s = deunicode::deunicode(s).to_lowercase();
    s.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// «felicidades, feliz cumpleaños» -> [(«felicidades», «felicidades»), (lo escrito, normalizado)…]
pub fn palabras(s: &str) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = Vec::new();
    for t in s.split([',', '\n', ';']) {
        let t: String = t.trim().chars().take(100).collect();
        let n = normalizar(&t);
        if !n.is_empty() && !v.iter().any(|x| x.1 == n) {
            v.push((t, n));
        }
        if v.len() >= MAX_PALABRAS_FILTRO {
            break;
        }
    }
    v
}

/// De qué tipos es
pub fn tipos(p: &Publicacion) -> Tipos {
    let html = p.html.as_deref().unwrap_or("");
    let foto = !p.medios.is_empty() || !p.fotos.is_empty() || html.contains("<img") || html.contains("<video");
    let texto = texto_plano(p);
    let con_enlace = !p.enlaces.is_empty() || URL.is_match(&texto) || html.contains("<a ");
    let sin_urls = URL.replace_all(&texto, " ");
    let propias = sin_urls.split_whitespace().filter(|w| w.chars().any(|c| c.is_alphanumeric())).count();
    let enlace = con_enlace && propias < POCAS_PALABRAS;
    let mut t = Tipos { foto, enlace, texto: propias > 0 && !enlace };
    if !(t.foto || t.enlace || t.texto) {
        t.texto = true; // nada que la clasifique (un vídeo incrustado…): que no se pierda
    }
    t
}

pub fn descripcion(t: Tipos) -> &'static str {
    match (t.foto, t.enlace, t.texto) {
        (true, true, _) => "foto y enlace",
        (true, false, true) => "foto con texto",
        (true, false, false) => "solo foto",
        (false, true, _) => "solo enlace",
        _ => "solo texto",
    }
}

/// Texto donde se buscan las palabras, ya normalizado
fn donde_buscar(p: &Publicacion) -> String {
    let mut s = String::new();
    if let Some(t) = &p.titulo {
        s.push_str(t);
        s.push(' ');
    }
    s.push_str(&texto_plano(p));
    for e in &p.enlaces {
        s.push(' ');
        s.push_str(&e.nombre);
    }
    for m in &p.medios {
        s.push(' ');
        s.push_str(&m.descripcion);
    }
    format!(" {} ", normalizar(&s))
}

fn contiene(hay: &str, aguja: &str) -> bool {
    hay.contains(aguja)
}

/// El filtro ya interpretado
pub struct Criterio {
    pub tipos: Tipos,
    pub excluir: Vec<(String, String)>,
    pub solo: Vec<(String, String)>,
    pub desde: Option<NaiveDate>,
    pub hasta: Option<NaiveDate>,
}

impl Filtro {
    pub fn criterio(&self) -> Criterio {
        let enviado = self.filtro.is_some();
        let fecha = |s: &str| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok();
        Criterio {
            tipos: Tipos {
                foto: !enviado || self.foto.is_some(),
                enlace: !enviado || self.enlace.is_some(),
                texto: !enviado || self.texto.is_some(),
            },
            excluir: palabras(&self.excluir),
            solo: palabras(&self.solo),
            desde: fecha(&self.desde),
            hasta: fecha(&self.hasta),
        }
    }
}

/// Por qué no entra (el grupo, para el resumen, y el motivo para esa publicación)
pub struct Fuera {
    pub grupo: String,
    pub motivo: String,
}

impl Criterio {
    /// None: entra. `ya`: ya estaba importada.
    pub fn fuera(&self, p: &Publicacion, ya: bool) -> Option<Fuera> {
        let f = |g: &str, m: String| Some(Fuera { grupo: g.to_string(), motivo: m });
        if ya {
            return f("ya importadas", "ya importada".into());
        }
        if let Some(d) = p.descartar {
            return f(d, d.into());
        }
        let dia = p.fecha.date();
        if let Some(d) = self.desde.filter(|d| dia < *d) {
            return f("por la fecha", format!("anterior al {}", crate::generator::fecha_larga(&d.and_hms_opt(0, 0, 0).unwrap())));
        }
        if let Some(h) = self.hasta.filter(|h| dia > *h) {
            return f("por la fecha", format!("posterior al {}", crate::generator::fecha_larga(&h.and_hms_opt(0, 0, 0).unwrap())));
        }
        let t = tipos(p);
        if !((t.foto && self.tipos.foto) || (t.enlace && self.tipos.enlace) || (t.texto && self.tipos.texto)) {
            let d = descripcion(t);
            return f(&format!("por el tipo ({d})"), format!("tipo no marcado: {d}"));
        }
        if !self.excluir.is_empty() || !self.solo.is_empty() {
            let hay = donde_buscar(p);
            if let Some((escrito, _)) = self.excluir.iter().find(|(_, n)| contiene(&hay, n)) {
                return f(&format!("contienen «{escrito}»"), format!("contiene «{escrito}»"));
            }
            if !self.solo.is_empty() && !self.solo.iter().any(|(_, n)| contiene(&hay, n)) {
                return f("no contienen las palabras pedidas", "no contiene ninguna de las palabras pedidas".into());
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Enlace, Medio, Tipo};
    use super::*;

    fn _fecha(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }
    fn p(texto: &str) -> Publicacion {
        let mut p = Publicacion::nueva("fb-1".into(), _fecha("2015-05-07 12:00"));
        p.texto = texto.into();
        p
    }
    fn con_foto(mut p: Publicacion) -> Publicacion {
        p.medios.push(Medio { uri: "a.jpg".into(), tipo: Tipo::Foto, descripcion: String::new(), ubicacion: None });
        p
    }
    fn con_enlace(mut p: Publicacion) -> Publicacion {
        p.enlaces.push(Enlace { url: "https://ejemplo.org/".into(), nombre: "Un artículo".into() });
        p
    }

    #[test]
    fn normaliza() {
        assert_eq!(normalizar("¡¡Felicidades, Íñigo!!"), "felicidades inigo");
        assert_eq!(palabras(" felicidades, Feliz cumpleaños ,, zorionak, FELICIDADES").len(), 3);
    }

    #[test]
    fn clasifica_sin_perder_ninguna() {
        assert_eq!(tipos(&p("Hoy he ido al monte")), Tipos { foto: false, enlace: false, texto: true });
        assert_eq!(tipos(&con_enlace(p(""))), Tipos { foto: false, enlace: true, texto: false });
        assert_eq!(tipos(&p("Mirad https://ejemplo.org/x")), Tipos { foto: false, enlace: true, texto: false });
        assert_eq!(tipos(&con_enlace(p("Este artículo explica muy bien lo que pasó"))), Tipos { foto: false, enlace: false, texto: true });
        assert_eq!(tipos(&con_foto(p(""))), Tipos { foto: true, enlace: false, texto: false });
        assert_eq!(tipos(&con_foto(p("Jaja"))), Tipos { foto: true, enlace: false, texto: true });
        assert_eq!(tipos(&p("Jaja")).texto, true);
    }

    #[test]
    fn filtra() {
        let todo = Filtro::default().criterio();
        assert!(todo.fuera(&p("hola"), false).is_none());
        assert_eq!(todo.fuera(&p("hola"), true).unwrap().grupo, "ya importadas");

        let f = Filtro { filtro: Some("1".into()), foto: Some("1".into()), texto: Some("1".into()), excluir: "felicidades, feliz cumpleaños".into(), ..Default::default() };
        let c = f.criterio();
        assert_eq!(c.fuera(&con_enlace(p("")), false).unwrap().motivo, "tipo no marcado: solo enlace");
        assert!(c.fuera(&con_foto(con_enlace(p(""))), false).is_none(), "foto y enlace: basta con foto");
        assert_eq!(c.fuera(&p("¡¡Felicidades, Ana!!"), false).unwrap().motivo, "contiene «felicidades»");
        assert_eq!(c.fuera(&p("FELIZ CUMPLEAÑOS"), false).unwrap().motivo, "contiene «feliz cumpleaños»");
        assert!(c.fuera(&p("Felicitaciones no es lo mismo"), false).is_none());

        let solo = Filtro { solo: "asturias".into(), desde: "2015-01-01".into(), hasta: "2015-05-06".into(), ..Default::default() }.criterio();
        assert!(solo.fuera(&p("En Asturias"), false).unwrap().motivo.starts_with("posterior al"));
        let solo = Filtro { solo: "asturias".into(), ..Default::default() }.criterio();
        assert!(solo.fuera(&p("En Asturias"), false).is_none());
        assert!(solo.fuera(&p("En Madrid"), false).is_some());
    }
}
