-- Huella (SHA-256) del fichero tal como se subió, antes de procesarlo. Si se vuelve a subir lo
-- mismo al mismo blog (reintentos del editor, de un agente...), se reutiliza la imagen o el vídeo
-- que ya hay en vez de crear copias «-2», «-3»... (images::repetida). NULL en las anteriores.
-- IF NOT EXISTS: si un despliegue se corta a mitad, el siguiente no falla.
ALTER TABLE media ADD COLUMN IF NOT EXISTS sha256 CHAR(64) NULL;
CREATE INDEX IF NOT EXISTS media_blog_sha256 ON media (blog_id, sha256);
