-- Historial del aspecto: cada cambio (panel, MCP o vuelta atrás) guarda una foto completa del diseño,
-- el tema, los ajustes y el texto de las plantillas de Movable Type, para poder volver a cualquiera.
CREATE TABLE aspecto_versiones (
    id         BIGINT AUTO_INCREMENT PRIMARY KEY,
    blog_id    BIGINT NOT NULL,
    created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    user_id    BIGINT NULL,
    -- por dónde llegó el cambio: «panel», «agente «X»», «vuelta atrás»...
    via        VARCHAR(150) NOT NULL DEFAULT '',
    -- qué cambió respecto a la versión anterior, en una línea
    resumen    VARCHAR(500) NOT NULL DEFAULT '',
    design     VARCHAR(10) NOT NULL,
    theme      VARCHAR(30) NOT NULL,
    settings   MEDIUMTEXT NOT NULL,
    -- huella de todo lo anterior (con las plantillas): no se guardan dos versiones iguales seguidas
    huella     CHAR(64) NOT NULL,
    KEY aspecto_versiones_blog (blog_id, id),
    FOREIGN KEY (blog_id) REFERENCES blogs(id) ON DELETE CASCADE,
    FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE SET NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Textos de plantilla, una vez por blog y contenido (muchas versiones comparten el mismo texto)
CREATE TABLE aspecto_textos (
    blog_id BIGINT NOT NULL,
    hash    CHAR(64) NOT NULL,
    text    MEDIUMTEXT NOT NULL,
    PRIMARY KEY (blog_id, hash),
    FOREIGN KEY (blog_id) REFERENCES blogs(id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Qué texto tenía cada plantilla en cada versión
CREATE TABLE aspecto_version_plantillas (
    version_id  BIGINT NOT NULL,
    template_id BIGINT NOT NULL,
    hash        CHAR(64) NOT NULL,
    PRIMARY KEY (version_id, template_id),
    FOREIGN KEY (version_id) REFERENCES aspecto_versiones(id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
