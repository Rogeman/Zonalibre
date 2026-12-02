-- Espacio en disco (ver src/web/espacio.rs): lo calcula una tarea del servidor cada pocas horas.

-- Lo que ocupa cada blog: HTML generado, imágenes y vídeos subidos y sus filas en la base (aprox.)
CREATE TABLE IF NOT EXISTS espacio_blogs (
    blog_id      BIGINT NOT NULL PRIMARY KEY,
    html         BIGINT NOT NULL DEFAULT 0,
    media        BIGINT NOT NULL DEFAULT 0,
    bd           BIGINT NOT NULL DEFAULT 0,
    total        BIGINT NOT NULL DEFAULT 0,
    calculado_at DATETIME NOT NULL,
    KEY espacio_blogs_total (total)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Las partes grandes del servidor (HTML de los blogs, imágenes, base de datos, copias...).
-- bytes NULL: no se ha podido medir (sin permiso); la nota dice por qué.
CREATE TABLE IF NOT EXISTS espacio_partes (
    clave        VARCHAR(40)  NOT NULL PRIMARY KEY,
    nombre       VARCHAR(120) NOT NULL,
    ruta         VARCHAR(255) NOT NULL DEFAULT '',
    bytes        BIGINT NULL,
    nota         VARCHAR(255) NOT NULL DEFAULT '',
    orden        INT NOT NULL DEFAULT 0,
    calculado_at DATETIME NOT NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Un correo de alerta por día como mucho
CREATE TABLE IF NOT EXISTS espacio_alertas (
    dia        DATE NOT NULL PRIMARY KEY,
    enviada_at DATETIME NOT NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
