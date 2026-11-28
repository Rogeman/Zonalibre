-- Plantillas propias de Movable Type (modo de diseño "mt").
-- design: 'zl' = temas de zonalibre; 'mt' = las plantillas de Movable Type del propio blog.
ALTER TABLE blogs ADD COLUMN design VARCHAR(10) NOT NULL DEFAULT 'zl';
-- Opciones de Movable Type que usan las plantillas: días/entradas en portada, idioma, rutas de archivo...
ALTER TABLE blogs ADD COLUMN mt_config MEDIUMTEXT NULL;

CREATE TABLE mt_templates (
    id         BIGINT AUTO_INCREMENT PRIMARY KEY,
    blog_id    BIGINT NOT NULL,
    -- index (con outfile), individual, archive, category, page, module
    kind       VARCHAR(20) NOT NULL,
    name       VARCHAR(255) NOT NULL,
    out_file   VARCHAR(255) NULL,
    text       MEDIUMTEXT NOT NULL,
    -- texto original importado, para poder volver a él
    original   MEDIUMTEXT NOT NULL,
    updated_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    UNIQUE KEY mt_templates_blog_kind_name (blog_id, kind, name(150)),
    FOREIGN KEY (blog_id) REFERENCES blogs(id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
