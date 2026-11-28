-- Importación de Movable Type.
-- Direcciones antiguas que ya no deben servirse desde la copia vieja
-- (entradas importadas que se han borrado). Apache responde 410 en ellas.
CREATE TABLE tombstones (
    blog_id    BIGINT NOT NULL,
    path       VARCHAR(500) NOT NULL,
    created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    PRIMARY KEY (blog_id, path(255)),
    FOREIGN KEY (blog_id) REFERENCES blogs(id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Carpeta del blog en la instalación antigua, si se importó (puede diferir del nombre nuevo).
ALTER TABLE blogs ADD COLUMN legacy_dir VARCHAR(255) NULL;
