-- Monitorización: actividad del panel y visitas a los blogs.

-- Lo que hacen editores, comentaristas y administradores (registro, entradas, comentarios...)
CREATE TABLE events (
    id         BIGINT AUTO_INCREMENT PRIMARY KEY,
    created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    kind       VARCHAR(30) NOT NULL,
    user_id    BIGINT NULL,
    blog_id    BIGINT NULL,
    detail     VARCHAR(500) NOT NULL DEFAULT '',
    -- huella de la IP (HMAC con clave del servidor) y su localización; la IP no se guarda
    ip_hash    CHAR(16) NULL,
    country    CHAR(2) NOT NULL DEFAULT '',
    city       VARCHAR(100) NOT NULL DEFAULT '',
    KEY events_created (created_at),
    KEY events_ip (ip_hash),
    KEY events_kind (kind, created_at)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Visitas a los blogs, a partir del log de Apache.
-- blog = subdominio ("www" para la portada general)
CREATE TABLE visit_hours (
    hour    DATETIME NOT NULL,
    blog    VARCHAR(63) NOT NULL,
    views   INT NOT NULL DEFAULT 0,   -- páginas vistas por personas
    bots    INT NOT NULL DEFAULT 0,   -- peticiones de robots
    PRIMARY KEY (hour, blog)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

CREATE TABLE visit_days (
    day      DATE NOT NULL,
    blog     VARCHAR(63) NOT NULL,
    views    INT NOT NULL DEFAULT 0,
    visitors INT NOT NULL DEFAULT 0,  -- visitantes únicos del día
    PRIMARY KEY (day, blog)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

CREATE TABLE visit_pages (
    day   DATE NOT NULL,
    blog  VARCHAR(63) NOT NULL,
    path  VARCHAR(255) NOT NULL,
    views INT NOT NULL DEFAULT 0,
    PRIMARY KEY (day, blog, path(150))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

CREATE TABLE visit_refs (
    day   DATE NOT NULL,
    host  VARCHAR(255) NOT NULL,
    views INT NOT NULL DEFAULT 0,
    PRIMARY KEY (day, host(150))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Visitantes por día y blog: huella de la IP (no la IP) y su localización. Se guardan siempre.
CREATE TABLE visit_visitors (
    day     DATE NOT NULL,
    vhash   CHAR(16) NOT NULL,
    blog    VARCHAR(63) NOT NULL,
    views   INT NOT NULL DEFAULT 0,
    bots    INT NOT NULL DEFAULT 0,
    ua      VARCHAR(255) NOT NULL DEFAULT '',
    country CHAR(2) NOT NULL DEFAULT '',
    city    VARCHAR(100) NOT NULL DEFAULT '',
    PRIMARY KEY (day, vhash, blog),
    KEY visit_visitors_hash (vhash),
    KEY visit_visitors_country (day, country)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Comentarios: la columna ip pasa a guardar la huella; se añade la localización
ALTER TABLE comments ADD COLUMN country CHAR(2) NOT NULL DEFAULT '', ADD COLUMN city VARCHAR(100) NOT NULL DEFAULT '';

-- Por dónde va la lectura del log
CREATE TABLE ingest_state (
    id         INT PRIMARY KEY,
    inode      BIGINT NOT NULL DEFAULT 0,
    pos        BIGINT NOT NULL DEFAULT 0,
    updated_at DATETIME NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
INSERT INTO ingest_state (id) VALUES (1);
