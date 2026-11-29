-- Más datos de las visitas (ver visitas.rs). Nada de cookies ni IPs.
-- Recuentos por día, blog y dimensión: dispositivo, navegador, sistema, idioma, pantalla, tema (claro/oscuro), robot
CREATE TABLE visit_dims (
    day   DATE NOT NULL,
    blog  VARCHAR(63) NOT NULL,
    dim   VARCHAR(20) NOT NULL,
    value VARCHAR(100) NOT NULL,
    views INT NOT NULL DEFAULT 0,
    PRIMARY KEY (day, blog, dim, value),
    KEY (blog, dim, day)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Dirección exacta desde la que se llega (sin http(s)://)
CREATE TABLE visit_ref_urls (
    day   DATE NOT NULL,
    blog  VARCHAR(63) NOT NULL,
    url   VARCHAR(255) NOT NULL,
    views INT NOT NULL DEFAULT 0,
    PRIMARY KEY (day, blog, url(150)),
    KEY (blog, day)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Visitas: páginas seguidas de un mismo visitante (huella) con menos de 30 minutos entre ellas
CREATE TABLE visit_sessions (
    id         BIGINT AUTO_INCREMENT PRIMARY KEY,
    blog       VARCHAR(63) NOT NULL,
    vhash      CHAR(16) NOT NULL,
    day        DATE NOT NULL,
    started_at DATETIME NOT NULL,
    last_at    DATETIME NOT NULL,
    pages      INT NOT NULL DEFAULT 1,
    entry_path VARCHAR(255) NOT NULL,
    exit_path  VARCHAR(255) NOT NULL,
    KEY (blog, vhash, last_at),
    KEY (blog, day)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Tiempo en cada página (hasta abrir la siguiente de la misma visita)
ALTER TABLE visit_pages ADD COLUMN secs BIGINT NOT NULL DEFAULT 0, ADD COLUMN timed INT NOT NULL DEFAULT 0;

-- Suscriptores que dicen tener los lectores de feeds (Feedly, Inoreader...)
CREATE TABLE visit_feeds (
    day         DATE NOT NULL,
    blog        VARCHAR(63) NOT NULL,
    service     VARCHAR(60) NOT NULL,
    subscribers INT NOT NULL DEFAULT 0,
    PRIMARY KEY (day, blog, service)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
