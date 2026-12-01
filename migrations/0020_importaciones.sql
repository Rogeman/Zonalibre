-- Entradas importadas de otros sitios (Facebook…): identificador de la publicación original,
-- para que importar dos veces el mismo zip no duplique entradas.
-- IF NOT EXISTS: en producción el primer intento se cortó a medias (la columna ya existe).
ALTER TABLE posts
    ADD COLUMN IF NOT EXISTS import_key VARCHAR(64) NULL AFTER legacy_path,
    ADD UNIQUE KEY IF NOT EXISTS posts_import (blog_id, import_key);
