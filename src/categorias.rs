//! Categorías de los blogs: cada entrada puede tener varias (la primera es la principal) y el blog
//! publicado tiene una página por categoría.

use crate::db::Db;
use crate::render;
use anyhow::Result;
use serde::Serialize;
use std::collections::HashMap;

pub const MAX_POR_ENTRADA: usize = 10;
pub const MAX_NOMBRE: usize = 100;

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Categoria {
    pub id: i64,
    pub name: String,
    pub slug: String,
    pub description: Option<String>,
    /// entradas publicadas con esta categoría
    pub n: i64,
}

/// Categorías del blog, por nombre, con cuántas entradas publicadas tiene cada una
pub async fn del_blog(db: &Db, blog_id: i64) -> Result<Vec<Categoria>> {
    Ok(sqlx::query_as(
        "SELECT c.id, c.name, c.slug, c.description, CAST(COUNT(p.id) AS SIGNED) AS n FROM categories c
         LEFT JOIN post_categories pc ON pc.category_id = c.id LEFT JOIN posts p ON p.id = pc.post_id AND p.status = 'published'
         WHERE c.blog_id = ? GROUP BY c.id, c.name, c.slug, c.description ORDER BY c.name",
    )
    .bind(blog_id)
    .fetch_all(db)
    .await?)
}

/// Categorías de una entrada (la principal primero)
pub async fn de_entrada(db: &Db, post_id: i64) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar("SELECT c.name FROM post_categories pc JOIN categories c ON c.id = pc.category_id WHERE pc.post_id = ? ORDER BY pc.is_primary DESC, c.name")
        .bind(post_id)
        .fetch_all(db)
        .await?)
}

/// post_id -> ids de categorías (la principal primero), de todas las entradas del blog
pub async fn por_entrada(db: &Db, blog_id: i64) -> Result<HashMap<i64, Vec<i64>>> {
    let filas: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT pc.post_id, pc.category_id FROM post_categories pc JOIN categories c ON c.id = pc.category_id
         WHERE c.blog_id = ? ORDER BY pc.post_id, pc.is_primary DESC, c.name",
    )
    .bind(blog_id)
    .fetch_all(db)
    .await?;
    let mut m: HashMap<i64, Vec<i64>> = HashMap::new();
    for (p, c) in filas {
        m.entry(p).or_default().push(c);
    }
    Ok(m)
}

/// Slug de una categoría (None si el nombre no tiene letras ni números)
pub fn slug(nombre: &str) -> Option<String> {
    nombre.chars().any(char::is_alphanumeric).then(|| render::slugify(nombre))
}

/// "Kung fu, lledias ,  personal" -> ["Kung fu", "lledias", "personal"] (sin repetidas, máximo 10)
pub fn separar(texto: &str) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    for n in texto.split([',', ';', '\n']) {
        let n: String = n.split_whitespace().collect::<Vec<_>>().join(" ").chars().filter(|c| !c.is_control()).take(MAX_NOMBRE).collect();
        if slug(&n).is_some() && !v.iter().any(|x| slug(x) == slug(&n)) {
            v.push(n);
        }
    }
    v.truncate(MAX_POR_ENTRADA);
    v
}

/// Pone a una entrada estas categorías (por nombre; crea las que no existan). La primera es la principal.
pub async fn asignar(db: &Db, blog_id: i64, post_id: i64, nombres: &[String]) -> Result<()> {
    let mut ids = Vec::new();
    for n in nombres.iter().take(MAX_POR_ENTRADA) {
        let Some(slug) = slug(n) else { continue };
        let id: Option<i64> = sqlx::query_scalar("SELECT id FROM categories WHERE blog_id = ? AND slug = ?").bind(blog_id).bind(&slug).fetch_optional(db).await?;
        let id = match id {
            Some(i) => i,
            None => sqlx::query_scalar("INSERT INTO categories (blog_id, name, slug) VALUES (?, ?, ?) RETURNING id").bind(blog_id).bind(n).bind(&slug).fetch_one(db).await?,
        };
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    sqlx::query("DELETE FROM post_categories WHERE post_id = ?").bind(post_id).execute(db).await?;
    for (i, c) in ids.iter().enumerate() {
        sqlx::query("INSERT INTO post_categories (post_id, category_id, is_primary) VALUES (?, ?, ?)").bind(post_id).bind(c).bind(i == 0).execute(db).await?;
    }
    Ok(())
}

pub async fn renombrar(db: &Db, blog_id: i64, id: i64, nombre: &str) -> Result<Result<(), String>> {
    let nombre: String = nombre.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(MAX_NOMBRE).collect();
    let Some(slug) = slug(&nombre) else { return Ok(Err("Pon un nombre con letras o números.".into())) };
    let otra: Option<i64> = sqlx::query_scalar("SELECT id FROM categories WHERE blog_id = ? AND slug = ? AND id <> ?").bind(blog_id).bind(&slug).bind(id).fetch_optional(db).await?;
    if otra.is_some() {
        return Ok(Err(format!("Ya hay una categoría «{nombre}».")));
    }
    sqlx::query("UPDATE categories SET name = ?, slug = ? WHERE id = ? AND blog_id = ?").bind(&nombre).bind(&slug).bind(id).bind(blog_id).execute(db).await?;
    Ok(Ok(()))
}

pub async fn borrar(db: &Db, blog_id: i64, id: i64) -> Result<bool> {
    Ok(sqlx::query("DELETE FROM categories WHERE id = ? AND blog_id = ?").bind(id).bind(blog_id).execute(db).await?.rows_affected() > 0)
}

#[cfg(test)]
mod tests {
    use super::separar;

    #[test]
    fn separa_categorias() {
        assert_eq!(separar(" Kung fu, lledias ,  Personal ,, kung FU"), vec!["Kung fu", "lledias", "Personal"]);
        assert_eq!(separar(""), Vec::<String>::new());
        assert_eq!(separar("a,b,c,d,e,f,g,h,i,j,k,l").len(), 10);
        assert_eq!(separar("!!!, Viajes"), vec!["Viajes"]);
    }
}
