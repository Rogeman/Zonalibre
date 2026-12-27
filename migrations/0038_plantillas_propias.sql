-- Plantillas nuevas hechas en zonalibre (panel o MCP), no solo las importadas de Movable Type.

-- JavaScript propio en las plantillas del blog. Solo lo activa quien administra zonalibre, blog a blog:
-- el resto de blogs puede escribir HTML y CSS, y sus <script> se quitan como siempre.
ALTER TABLE blogs ADD COLUMN js_propio TINYINT(1) NOT NULL DEFAULT 0;

-- El historial guarda también tipo, nombre y fichero de cada plantilla: ahora se pueden crear, borrar
-- y cambiar de nombre, y volver a una versión tiene que dejarlas como estaban.
ALTER TABLE aspecto_version_plantillas
    ADD COLUMN kind     VARCHAR(20)  NULL,
    ADD COLUMN name     VARCHAR(255) NULL,
    ADD COLUMN out_file VARCHAR(255) NULL;
UPDATE aspecto_version_plantillas vp JOIN mt_templates m ON m.id = vp.template_id
    SET vp.kind = m.kind, vp.name = m.name, vp.out_file = m.out_file;
