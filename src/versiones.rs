//! Historial del aspecto de cada blog: para que se pueda jugar sin miedo y volver a cualquier aspecto anterior.
//!
//! Cada cambio de aspecto (panel, plantillas, MCP, vuelta atrás) guarda una «foto» completa: diseño
//! (temas de zonalibre o plantillas de Movable Type), tema, ajustes y el texto de todas las plantillas.
//! Los textos de plantilla se guardan una sola vez por contenido. Quien cambia algo llama a [`antes`]
//! (si el blog no tenía historial, guarda cómo estaba como «Aspecto inicial») y luego a [`despues`].

use crate::auth::sha;
use crate::db::Db;
use anyhow::{Context, Result};
use chrono::NaiveDateTime;
use serde::Serialize;

/// Versiones que se guardan por blog (además de la primera, que no se borra nunca).
pub const MAXIMO: i64 = 200;

#[derive(Debug, Clone, PartialEq)]
pub struct Foto {
    pub design: String,
    pub theme: String,
    pub settings: String,
    /// por id
    pub plantillas: Vec<Plantilla>,
}

#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct Plantilla {
    pub id: i64,
    /// vacío: de una versión antigua cuya plantilla ya no existe (solo se guardó su texto)
    pub kind: String,
    pub name: String,
    pub out_file: Option<String>,
    pub text: String,
}

impl Plantilla {
    fn linea(&self) -> String {
        format!("{}:{}:{}:{}:{}\n", self.id, self.kind, self.name, self.out_file.as_deref().unwrap_or(""), sha(&self.text))
    }
}

impl Foto {
    fn huella(&self) -> String {
        let mut s = format!("{}\n{}\n{}\n", self.design, self.theme, self.settings);
        for p in &self.plantillas {
            s.push_str(&p.linea());
        }
        sha(&s)
    }

    /// Como [`Foto::huella`] pero con los ajustes leídos y normalizados: dos fotos que solo se
    /// diferencian en el orden de las claves o en un ajuste nuevo con su valor por defecto son iguales.
    fn huella_normalizada(&self) -> String {
        let mut s = format!("{}\n{}\n{}\n", self.design, self.theme, ajustes_normalizados(&self.settings));
        for p in &self.plantillas {
            s.push_str(&p.linea());
        }
        sha(&s)
    }
}

/// Ajustes leídos y normalizados (los que no existían antes cuentan con su valor por defecto)
fn ajustes_normalizados(j: &str) -> serde_json::Value {
    let mut s = crate::themes::Settings::parse(j);
    s.normalizar();
    serde_json::to_value(s).unwrap_or_default()
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Version {
    pub id: i64,
    pub created_at: NaiveDateTime,
    pub via: String,
    pub resumen: String,
    pub design: String,
    pub theme: String,
    pub autor: Option<String>,
}

/// Cómo está ahora el aspecto del blog
pub async fn foto_actual(db: &Db, blog_id: i64) -> Result<Foto> {
    let (design, theme, settings): (String, String, String) =
        sqlx::query_as("SELECT design, theme, settings FROM blogs WHERE id = ?").bind(blog_id).fetch_one(db).await?;
    let plantillas = sqlx::query_as("SELECT id, kind, name, out_file, text FROM mt_templates WHERE blog_id = ? ORDER BY id").bind(blog_id).fetch_all(db).await?;
    Ok(Foto { design, theme, settings, plantillas })
}

/// Una versión guardada (None si no es de ese blog)
pub async fn foto_version(db: &Db, blog_id: i64, version_id: i64) -> Result<Option<Foto>> {
    let v: Option<(String, String, String)> = sqlx::query_as("SELECT design, theme, settings FROM aspecto_versiones WHERE id = ? AND blog_id = ?")
        .bind(version_id)
        .bind(blog_id)
        .fetch_optional(db)
        .await?;
    let Some((design, theme, settings)) = v else { return Ok(None) };
    let plantillas = sqlx::query_as(
        "SELECT vp.template_id AS id, COALESCE(vp.kind, '') AS kind, COALESCE(vp.name, CONCAT('#', vp.template_id)) AS name, vp.out_file, t.text FROM aspecto_version_plantillas vp
         JOIN aspecto_textos t ON t.blog_id = ? AND t.hash = vp.hash
         WHERE vp.version_id = ? ORDER BY vp.template_id",
    )
    .bind(blog_id)
    .bind(version_id)
    .fetch_all(db)
    .await?;
    Ok(Some(Foto { design, theme, settings, plantillas }))
}

async fn ultima(db: &Db, blog_id: i64) -> Result<Option<(i64, String)>> {
    Ok(sqlx::query_as("SELECT id, huella FROM aspecto_versiones WHERE blog_id = ? ORDER BY id DESC LIMIT 1").bind(blog_id).fetch_optional(db).await?)
}

async fn insertar(db: &Db, blog_id: i64, f: &Foto, user_id: Option<i64>, via: &str, resumen: &str) -> Result<i64> {
    let mut tx = db.begin().await?;
    let id = sqlx::query("INSERT INTO aspecto_versiones (blog_id, created_at, user_id, via, resumen, design, theme, settings, huella) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)")
        .bind(blog_id)
        .bind(crate::db::now())
        .bind(user_id)
        .bind(via.chars().take(150).collect::<String>())
        .bind(resumen.chars().take(500).collect::<String>())
        .bind(&f.design)
        .bind(&f.theme)
        .bind(&f.settings)
        .bind(f.huella())
        .execute(&mut *tx)
        .await?
        .last_insert_id() as i64;
    for p in &f.plantillas {
        let h = sha(&p.text);
        sqlx::query("INSERT IGNORE INTO aspecto_textos (blog_id, hash, text) VALUES (?, ?, ?)").bind(blog_id).bind(&h).bind(&p.text).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO aspecto_version_plantillas (version_id, template_id, hash, kind, name, out_file) VALUES (?, ?, ?, ?, ?, ?)")
            .bind(id)
            .bind(p.id)
            .bind(&h)
            .bind(&p.kind)
            .bind(&p.name)
            .bind(&p.out_file)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(id)
}

/// Antes de cambiar el aspecto: si el blog no tiene historial, guarda cómo está como «Aspecto inicial».
/// Nunca hace fallar el cambio: si no se puede, lo deja en el log.
pub async fn antes(db: &Db, blog_id: i64) {
    let r = async {
        if ultima(db, blog_id).await?.is_none() {
            let f = foto_actual(db, blog_id).await?;
            insertar(db, blog_id, &f, None, "", "Aspecto inicial").await?;
        }
        anyhow::Ok(())
    };
    if let Err(e) = r.await {
        tracing::warn!("blog {blog_id}: no se pudo guardar el aspecto inicial: {e:#}");
    }
}

/// Después de cambiar el aspecto: guarda la versión nueva (si cambió algo) con un resumen de lo
/// que cambió, o con `resumen` si se da. Devuelve su id. Nunca hace fallar el cambio.
pub async fn despues(db: &Db, blog_id: i64, user_id: Option<i64>, via: &str, resumen: Option<String>) -> Option<i64> {
    let r = async {
        let nueva = foto_actual(db, blog_id).await?;
        let previa = match ultima(db, blog_id).await? {
            Some((_, h)) if h == nueva.huella() => return Ok(None),
            Some((id, _)) => foto_version(db, blog_id, id).await?,
            None => None,
        };
        // lo mismo escrito de otra forma (orden de las claves, ajustes nuevos por defecto) no es un cambio
        if previa.as_ref().is_some_and(|p| p.huella_normalizada() == nueva.huella_normalizada()) {
            return Ok(None);
        }
        let resumen = resumen.unwrap_or_else(|| match &previa {
            Some(p) => resumir(p, &nueva),
            None => "Aspecto inicial".into(),
        });
        let id = insertar(db, blog_id, &nueva, user_id, via, &resumen).await?;
        podar(db, blog_id).await?;
        anyhow::Ok(Some(id))
    };
    match r.await {
        Ok(id) => id,
        Err(e) => {
            tracing::warn!("blog {blog_id}: no se pudo guardar la versión del aspecto: {e:#}");
            None
        }
    }
}

/// Para enseñar el historial: la versión que es el aspecto de ahora (la «actual») es siempre la más
/// nueva. Si el aspecto cambió sin pasar por el historial (una migración, un arreglo a mano en la
/// base de datos...), se guarda ahora como versión nueva para que el historial no mienta.
pub async fn al_dia(db: &Db, blog_id: i64) {
    antes(db, blog_id).await;
    despues(db, blog_id, None, "cambio fuera del panel", None).await;
}

/// Borra las versiones que pasan de [`MAXIMO`] (salvo la primera) y los textos que ya no usa ninguna.
async fn podar(db: &Db, blog_id: i64) -> Result<()> {
    let corte: Option<i64> = sqlx::query_scalar("SELECT id FROM aspecto_versiones WHERE blog_id = ? ORDER BY id DESC LIMIT 1 OFFSET ?")
        .bind(blog_id)
        .bind(MAXIMO - 1)
        .fetch_optional(db)
        .await?;
    let Some(corte) = corte else { return Ok(()) };
    let primera: i64 = sqlx::query_scalar("SELECT MIN(id) FROM aspecto_versiones WHERE blog_id = ?").bind(blog_id).fetch_one(db).await?;
    let n = sqlx::query("DELETE FROM aspecto_versiones WHERE blog_id = ? AND id < ? AND id > ?").bind(blog_id).bind(corte).bind(primera).execute(db).await?.rows_affected();
    if n > 0 {
        sqlx::query(
            "DELETE t FROM aspecto_textos t WHERE t.blog_id = ? AND NOT EXISTS (
               SELECT 1 FROM aspecto_version_plantillas vp JOIN aspecto_versiones v ON v.id = vp.version_id
               WHERE v.blog_id = t.blog_id AND vp.hash = t.hash)",
        )
        .bind(blog_id)
        .execute(db)
        .await?;
    }
    Ok(())
}

/// Las versiones del blog, de la más nueva a la más vieja
pub async fn lista(db: &Db, blog_id: i64, limite: i64) -> Result<Vec<Version>> {
    Ok(sqlx::query_as(
        "SELECT v.id, v.created_at, v.via, v.resumen, v.design, v.theme, u.display_name AS autor
         FROM aspecto_versiones v LEFT JOIN users u ON u.id = v.user_id
         WHERE v.blog_id = ? ORDER BY v.id DESC LIMIT ?",
    )
    .bind(blog_id)
    .bind(limite)
    .fetch_all(db)
    .await?)
}

/// Deja el aspecto del blog como en la versión `version_id`. No regenera ni guarda versión nueva:
/// eso lo hace quien llama (con [`despues`]). Devuelve la fecha de la versión, o None si no existe.
/// Las plantillas quedan como en esa versión: vuelven las borradas y se quitan las creadas después
/// (están en la versión de ahora: se puede deshacer). Si la versión era de un tema de zonalibre, las
/// creadas después se quedan: no se ven, y pueden ser una plantilla a medio hacer.
pub async fn volver(db: &Db, blog_id: i64, version_id: i64) -> Result<Option<NaiveDateTime>> {
    let Some(f) = foto_version(db, blog_id, version_id).await? else { return Ok(None) };
    let fecha: NaiveDateTime = sqlx::query_scalar("SELECT created_at FROM aspecto_versiones WHERE id = ?").bind(version_id).fetch_one(db).await?;
    let mut tx = db.begin().await?;
    let hoy: Vec<(i64, String, String, String)> = sqlx::query_as("SELECT id, kind, name, original FROM mt_templates WHERE blog_id = ?").bind(blog_id).fetch_all(&mut *tx).await?;
    let suyas: Vec<&Plantilla> = f.plantillas.iter().filter(|p| !p.kind.is_empty()).collect();
    for (id, kind, name, _) in &hoy {
        let en_version = suyas.iter().any(|p| p.id == *id || p.kind == *kind && p.name.to_lowercase() == name.to_lowercase());
        if f.design == "mt" || en_version {
            sqlx::query("DELETE FROM mt_templates WHERE id = ? AND blog_id = ?").bind(id).bind(blog_id).execute(&mut *tx).await?;
        }
    }
    for p in &suyas {
        let original = hoy.iter().find(|h| h.0 == p.id).map(|h| h.3.as_str()).unwrap_or(&p.text);
        sqlx::query("INSERT INTO mt_templates (id, blog_id, kind, name, out_file, text, original, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)")
            .bind(p.id)
            .bind(blog_id)
            .bind(&p.kind)
            .bind(&p.name)
            .bind(&p.out_file)
            .bind(&p.text)
            .bind(original)
            .bind(crate::db::now())
            .execute(&mut *tx)
            .await?;
    }
    // si la versión era de plantilla propia pero no guardó ninguna, se queda en temas
    let design = if f.design == "mt" && !suyas.is_empty() { "mt" } else { "zl" };
    sqlx::query("UPDATE blogs SET design = ?, theme = ?, settings = ? WHERE id = ?")
        .bind(design)
        .bind(crate::themes::theme(&f.theme).id)
        .bind(&f.settings)
        .bind(blog_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await.context("volver a la versión")?;
    Ok(Some(fecha))
}

/// Fecha corta para el historial, en hora de España peninsular: 30/11/2026 13:05
pub fn fecha(d: &NaiveDateTime) -> String {
    hora_espana(d).format("%d/%m/%Y %H:%M").to_string()
}

/// UTC → hora peninsular (CET/CEST: horario de verano de la UE, del último domingo de marzo al
/// último domingo de octubre, a la 01:00 UTC)
pub fn hora_espana(d: &NaiveDateTime) -> NaiveDateTime {
    use chrono::{Datelike, Duration, NaiveDate, Weekday};
    let ultimo_domingo = |mes: u32| {
        let mut x = NaiveDate::from_ymd_opt(d.year(), mes, 31).unwrap();
        while x.weekday() != Weekday::Sun {
            x -= Duration::days(1);
        }
        x.and_hms_opt(1, 0, 0).unwrap()
    };
    let verano = *d >= ultimo_domingo(3) && *d < ultimo_domingo(10);
    *d + Duration::hours(if verano { 2 } else { 1 })
}

/// Qué cambió entre dos fotos, en una línea: «tema: Clásico → Nocturno; color de los enlaces; plantilla «Stylesheet»»
pub fn resumir(a: &Foto, b: &Foto) -> String {
    let mut partes: Vec<String> = Vec::new();
    if a.design != b.design {
        partes.push(format!("diseño: {}", if b.design == "mt" { "plantilla propia" } else { "tema de zonalibre" }));
    }
    if a.theme != b.theme {
        partes.push(format!("tema: {} → {}", crate::themes::theme(&a.theme).name, crate::themes::theme(&b.theme).name));
    }
    // se comparan ya leídos y normalizados: los ajustes que no existían antes cuentan con su valor por defecto
    let (va, vb) = (ajustes_normalizados(&a.settings), ajustes_normalizados(&b.settings));
    let vacio = serde_json::Map::new();
    let (ma, mb) = (va.as_object().unwrap_or(&vacio), vb.as_object().unwrap_or(&vacio));
    let mut claves: Vec<&String> = ma.keys().chain(mb.keys()).collect();
    claves.sort();
    claves.dedup();
    for k in claves {
        let nombre = nombre_ajuste(k).to_string();
        if ma.get(k) != mb.get(k) && !partes.contains(&nombre) {
            partes.push(nombre);
        }
    }
    let cambiadas: Vec<&str> = b
        .plantillas
        .iter()
        .filter(|p| a.plantillas.iter().find(|q| q.id == p.id).is_none_or(|q| q != *p))
        .map(|p| p.name.as_str())
        .collect();
    match cambiadas.len() {
        0 => {}
        1 => partes.push(format!("plantilla «{}»", cambiadas[0])),
        2 | 3 => partes.push(format!("plantillas {}", cambiadas.iter().map(|n| format!("«{n}»")).collect::<Vec<_>>().join(", "))),
        n => partes.push(format!("{n} plantillas")),
    }
    let borradas: Vec<String> = a.plantillas.iter().filter(|p| !b.plantillas.iter().any(|q| q.id == p.id)).map(|p| format!("«{}»", p.name)).collect();
    match borradas.len() {
        0 => {}
        n if n > 3 => partes.push(format!("{n} plantillas borradas")),
        _ => partes.push(format!("borrada {}", borradas.join(", "))),
    }
    if partes.is_empty() {
        return "Sin cambios".into();
    }
    let mut s = partes.join("; ");
    if let Some(c) = s.get(..1) {
        s = c.to_uppercase() + &s[1..];
    }
    s
}

fn nombre_ajuste(k: &str) -> &str {
    match k {
        "fondo" => "color de fondo",
        "texto" => "color del texto",
        "titulo" => "color de los títulos",
        "acento" => "color de los enlaces",
        "fuente" => "tipografía",
        "tamano" => "tamaño de letra",
        "ancho" => "ancho de la página",
        "sidebar" => "columna lateral",
        "about" => "texto «sobre el blog»",
        "custom_css" => "CSS propio",
        "posts_per_page" => "entradas por página",
        "lateral" => "columna lateral",
        "fuente_titulos" => "tipografía de los títulos",
        "cabecera_imagen" => "imagen de la cabecera",
        "cabecera_alto" => "alto de la cabecera",
        "cabecera_estilo" => "tema de degradado",
        "cabecera_centrada" => "título centrado",
        "listado" => "portada",
        "oscuro" => "modo oscuro",
        "scroll_continuo" => "scroll continuo",
        "lectores" => "lectores de cada entrada",
        otro => otro,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn foto(theme: &str, settings: &str, pl: &[(i64, &str, &str)]) -> Foto {
        Foto {
            design: "zl".into(),
            theme: theme.into(),
            settings: settings.into(),
            plantillas: pl.iter().map(|(i, n, t)| Plantilla { id: *i, kind: "index".into(), name: n.to_string(), out_file: None, text: t.to_string() }).collect(),
        }
    }

    #[test]
    fn resume_los_cambios() {
        let a = foto("clasico", r#"{"acento":"","custom_css":"","sidebar":true}"#, &[(1, "Main Index", "a"), (2, "Stylesheet", "b")]);
        let b = foto("nocturno", r##"{"acento":"#ff0066","custom_css":"","lateral":"derecha","fuente_titulos":""}"##, &[(1, "Main Index", "a"), (2, "Stylesheet", "c")]);
        assert_eq!(resumir(&a, &b), "Tema: Clásico → Nocturno; color de los enlaces; plantilla «Stylesheet»");
        assert_eq!(resumir(&a, &a), "Sin cambios");
        // lo mismo escrito de otra forma (orden de las claves, un ajuste nuevo con su valor por defecto) no es otra versión
        let x = foto("clasico", r##"{"acento":"#ff0066","tamano":17}"##, &[(1, "Main Index", "a")]);
        let y = foto("clasico", r##"{"tamano":17,"acento":"#ff0066","fuente_titulos":""}"##, &[(1, "Main Index", "a")]);
        assert_ne!(x.huella(), y.huella());
        assert_eq!(x.huella_normalizada(), y.huella_normalizada());
        let z = foto("clasico", r##"{"acento":"#00aa55","tamano":17}"##, &[(1, "Main Index", "a")]);
        assert_ne!(x.huella_normalizada(), z.huella_normalizada());
        let mut c = a.clone();
        c.design = "mt".into();
        assert_eq!(resumir(&a, &c), "Diseño: plantilla propia");
    }

    #[test]
    fn hora_de_espana() {
        let f = |s: &str| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap();
        assert_eq!(fecha(&f("2026-11-30 12:05")), "30/11/2026 13:05");
        assert_eq!(fecha(&f("2026-07-01 12:05")), "01/07/2026 14:05");
        // 2026: cambio de hora el 29 de marzo y el 25 de octubre
        assert_eq!(fecha(&f("2026-03-29 00:59")), "29/03/2026 01:59");
        assert_eq!(fecha(&f("2026-03-29 01:00")), "29/03/2026 03:00");
        assert_eq!(fecha(&f("2026-10-25 00:59")), "25/10/2026 02:59");
        assert_eq!(fecha(&f("2026-10-25 01:00")), "25/10/2026 02:00");
    }

    #[test]
    fn muchas_plantillas() {
        let a = foto("clasico", "{}", &[(1, "a", "1"), (2, "b", "1"), (3, "c", "1"), (4, "d", "1")]);
        let b = foto("clasico", "{}", &[(1, "a", "2"), (2, "b", "2"), (3, "c", "2"), (4, "d", "2")]);
        assert_eq!(resumir(&a, &b), "4 plantillas");
    }

    #[test]
    fn la_huella_cambia_con_las_plantillas() {
        let a = foto("clasico", "{}", &[(1, "a", "x")]);
        let mut b = a.clone();
        assert_eq!(a.huella(), b.huella());
        b.plantillas[0].text = "y".into();
        assert_ne!(a.huella(), b.huella());
    }
}
