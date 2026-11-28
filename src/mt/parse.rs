//! Analizador de plantillas de Movable Type.
//!
//! Formatos admitidos (sin distinguir mayúsculas):
//!   <$MTEntryTitle$>  <$mt:EntryTitle encode_html="1"$>  <MTEntryTitle>   (función)
//!   <MTEntries lastn="5"> ... </MTEntries>  <mt:Entries> ... </mt:Entries> (bloque)
//!   <MTElse> / <mt:Else> dentro de un bloque condicional.
//! Una etiqueta abierta sin cierre se trata como función.

use std::collections::HashMap;
use std::sync::OnceLock;

#[derive(Debug, Clone)]
pub enum Node {
    Text(String),
    Func { name: String, attrs: Attrs },
    Block { name: String, attrs: Attrs, body: Vec<Node>, else_body: Vec<Node> },
}

pub type Attrs = HashMap<String, String>;

#[derive(Debug)]
enum Tok {
    Text(String),
    Open { name: String, attrs: Attrs, dollar: bool },
    Close { name: String },
}

fn tag_re() -> &'static regex_lite::Regex {
    static RE: OnceLock<regex_lite::Regex> = OnceLock::new();
    RE.get_or_init(|| {
        regex_lite::Regex::new(
            r#"(?is)<(/?)(\$?)\s*(mt:?[a-z0-9_]+)((?:\s+[a-z0-9_:]+\s*=\s*(?:"[^"]*"|'[^']*'|[^\s"'>$]+))*)\s*\$?\s*/?>"#,
        )
        .unwrap()
    })
}

fn attr_re() -> &'static regex_lite::Regex {
    static RE: OnceLock<regex_lite::Regex> = OnceLock::new();
    RE.get_or_init(|| regex_lite::Regex::new(r#"(?s)([a-z0-9_:]+)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'>$]+))"#).unwrap())
}

/// Nombre normalizado: sin ":" y en minúsculas ("MTEntryTitle" y "mt:EntryTitle" -> "mtentrytitle")
fn norm(name: &str) -> String {
    name.to_ascii_lowercase().replace(':', "")
}

fn tokenize(src: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut last = 0;
    for c in tag_re().captures_iter(src) {
        let m = c.get(0).unwrap();
        if m.start() > last {
            out.push(Tok::Text(src[last..m.start()].to_string()));
        }
        let closing = !c.get(1).unwrap().as_str().is_empty();
        let dollar = !c.get(2).unwrap().as_str().is_empty();
        let name = norm(c.get(3).unwrap().as_str());
        if closing {
            out.push(Tok::Close { name });
        } else {
            let mut attrs = Attrs::new();
            if let Some(a) = c.get(4) {
                for ac in attr_re().captures_iter(a.as_str()) {
                    let k = ac.get(1).unwrap().as_str().to_ascii_lowercase();
                    let v = ac.get(2).or(ac.get(3)).or(ac.get(4)).map(|x| x.as_str()).unwrap_or("");
                    attrs.insert(k, v.to_string());
                }
            }
            // <$...$> y <.../> son siempre funciones
            let selfclose = m.as_str().trim_end_matches('>').trim_end().ends_with('/') || m.as_str().ends_with("$>");
            out.push(Tok::Open { name, attrs, dollar: dollar || selfclose });
        }
        last = m.end();
    }
    if last < src.len() {
        out.push(Tok::Text(src[last..].to_string()));
    }
    out
}

/// Plantilla -> árbol de nodos.
pub fn parse(src: &str) -> Vec<Node> {
    let toks = tokenize(src);
    // Emparejar aperturas y cierres con una pila
    let mut partner: Vec<Option<usize>> = vec![None; toks.len()];
    let mut stack: Vec<usize> = Vec::new();
    for (i, t) in toks.iter().enumerate() {
        match t {
            Tok::Open { dollar: false, .. } => stack.push(i),
            Tok::Close { name } => {
                if let Some(pos) = stack.iter().rposition(|&j| matches!(&toks[j], Tok::Open { name: n, .. } if n == name)) {
                    let j = stack[pos];
                    partner[j] = Some(i);
                    partner[i] = Some(j);
                    stack.truncate(pos);
                }
            }
            _ => {}
        }
    }
    let mut pos = 0;
    build(&toks, &partner, &mut pos, toks.len())
}

fn build(toks: &[Tok], partner: &[Option<usize>], pos: &mut usize, end: usize) -> Vec<Node> {
    let mut out = Vec::new();
    while *pos < end {
        let i = *pos;
        match &toks[i] {
            Tok::Text(t) => {
                out.push(Node::Text(t.clone()));
                *pos += 1;
            }
            Tok::Close { .. } => *pos += 1, // cierre suelto: se ignora
            Tok::Open { name, attrs, dollar } => {
                match partner[i] {
                    Some(close) if !*dollar => {
                        *pos = i + 1;
                        let children = build(toks, partner, pos, close);
                        *pos = close + 1;
                        // separar el <MTElse>
                        let (body, else_body) = split_else(children);
                        out.push(Node::Block { name: name.clone(), attrs: attrs.clone(), body, else_body });
                    }
                    _ => {
                        out.push(Node::Func { name: name.clone(), attrs: attrs.clone() });
                        *pos += 1;
                    }
                }
            }
        }
    }
    out
}

fn split_else(children: Vec<Node>) -> (Vec<Node>, Vec<Node>) {
    let idx = children.iter().position(|n| match n {
        Node::Func { name, .. } => name == "mtelse" || name == "else",
        Node::Block { name, .. } => name == "mtelse" || name == "else",
        _ => false,
    });
    match idx {
        None => (children, Vec::new()),
        Some(i) => {
            let mut body = children;
            let rest = body.split_off(i);
            let mut it = rest.into_iter();
            let first = it.next().unwrap();
            let (attrs, mut else_body): (Attrs, Vec<Node>) = match first {
                Node::Block { attrs, body, .. } => (attrs, body), // <mt:Else>...</mt:Else>
                Node::Func { attrs, .. } => (attrs, Vec::new()),
                _ => (Attrs::new(), Vec::new()),
            };
            else_body.extend(it);
            if attrs.is_empty() {
                (body, else_body)
            } else {
                // <mt:Else name="x" eq="3"> es un "si no, si...": otro mt:If con lo que queda (que puede tener más Else)
                let (b2, e2) = split_else(else_body);
                (body, vec![Node::Block { name: "mtif".into(), attrs, body: b2, else_body: e2 }])
            }
        }
    }
}

/// Nombre de etiqueta sin el prefijo "mt" ("mtentrytitle" -> "entrytitle")
pub fn short(name: &str) -> &str {
    name.strip_prefix("mt").unwrap_or(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(nodes: &[Node]) -> Vec<String> {
        nodes
            .iter()
            .map(|n| match n {
                Node::Text(t) => format!("T({})", t.trim()),
                Node::Func { name, .. } => format!("F({name})"),
                Node::Block { name, body, else_body, .. } => format!("B({name};{};{})", body.len(), else_body.len()),
            })
            .collect()
    }

    #[test]
    fn funciones_y_bloques() {
        let n = parse(r#"<h1><$MTBlogName$></h1><MTEntries lastn="2"><$mt:EntryTitle encode_html="1"$></MTEntries>"#);
        assert_eq!(names(&n), vec!["T(<h1>)", "F(mtblogname)", "T(</h1>)", "B(mtentries;1;0)"]);
        if let Node::Block { attrs, body, .. } = &n[3] {
            assert_eq!(attrs["lastn"], "2");
            if let Node::Func { attrs, .. } = &body[0] {
                assert_eq!(attrs["encode_html"], "1");
            }
        }
    }

    #[test]
    fn prefijo_mt_dos_puntos_y_else() {
        let n = parse("<mt:If name=\"x\">si<mt:Else>no</mt:If>");
        assert_eq!(names(&n), vec!["B(mtif;1;1)"]);
        let n = parse("<MTEntryIfExtended>a<MTElse>b</MTElse></MTEntryIfExtended>");
        assert_eq!(names(&n), vec!["B(mtentryifextended;1;1)"]);
    }

    #[test]
    fn else_con_condicion() {
        let n = parse("<mt:If name=\"c\" eq=\"2\">dos<mt:Else name=\"c\" eq=\"3\">tres<mt:Else>otro</mt:If>");
        assert_eq!(names(&n), vec!["B(mtif;1;1)"]);
        if let Node::Block { else_body, .. } = &n[0] {
            assert_eq!(names(else_body), vec!["B(mtif;1;1)"]);
        }
    }

    #[test]
    fn apertura_sin_cierre_es_funcion() {
        let n = parse("<MTEntryTitle> y <MTBlogName>");
        assert_eq!(names(&n), vec!["F(mtentrytitle)", "T(y)", "F(mtblogname)"]);
    }

    #[test]
    fn etiquetas_dentro_de_atributos_html() {
        let n = parse(r#"<a href="<$MTEntryPermalink$>#more">x</a>"#);
        assert_eq!(names(&n), vec!["T(<a href=\")", "F(mtentrypermalink)", "T(#more\">x</a>)"]);
    }
}
