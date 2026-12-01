-- Entradas importadas de otros sitios (Facebook…): identificador de la publicación original,
-- para que importar dos veces el mismo zip no duplique entradas.
ALTER TABLE posts
    ADD COLUMN import_key VARCHAR(64) NULL AFTER legacy_path,
    ADD UNIQUE KEY posts_import (blog_id, import_key);
