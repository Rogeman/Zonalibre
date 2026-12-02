-- Usuarios del panel de admin, ordenados por su último post: MAX(published_at) por autor.
-- Con solo el índice de author_id había que leer cada entrada (~3,7 s con 95.000 posts);
-- con este, la consulta se resuelve en el índice.
-- IF NOT EXISTS: si un despliegue se corta a mitad, el siguiente no falla.
CREATE INDEX IF NOT EXISTS posts_autor_publicadas ON posts (author_id, status, published_at);
