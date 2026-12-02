-- Entradas programadas (ver src/programadas.rs): las publicadas con fecha futura quedan como
-- 'scheduled' hasta su hora; entonces el servicio las pasa a 'published' y regenera el blog.
ALTER TABLE posts MODIFY status VARCHAR(10) NOT NULL DEFAULT 'draft' CHECK (status IN ('draft', 'published', 'scheduled'));
-- para que la tarea de cada minuto no recorra la tabla
CREATE INDEX IF NOT EXISTS posts_programadas ON posts (status, published_at);
