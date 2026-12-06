-- Ruta que tenía una imagen antes de pasar a la carpeta de su entrada (images::ordenar_en_entrada).
-- Sirve para corregir textos que aún usan la ruta vieja (un segundo guardado con el texto antiguo,
-- un agente con una copia vieja...) y para que la dirección vieja siga sirviendo la imagen.
-- IF NOT EXISTS: si un despliegue se corta a mitad, el siguiente no falla.
ALTER TABLE media ADD COLUMN IF NOT EXISTS prev_path VARCHAR(255) NULL;
CREATE INDEX IF NOT EXISTS media_blog_prev_path ON media (blog_id, prev_path);
