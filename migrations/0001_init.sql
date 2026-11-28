-- Esquema inicial de zonalibre (MariaDB >= 10.5). Todas las fechas en UTC.

CREATE TABLE users (
    id              BIGINT AUTO_INCREMENT PRIMARY KEY,
    username        VARCHAR(30)  NOT NULL UNIQUE,
    email           VARCHAR(120) NOT NULL UNIQUE,
    password_hash   VARCHAR(255) NOT NULL,
    display_name    VARCHAR(100) NOT NULL,
    is_admin        BOOLEAN NOT NULL DEFAULT FALSE,
    email_verified  BOOLEAN NOT NULL DEFAULT FALSE,
    disabled        BOOLEAN NOT NULL DEFAULT FALSE,
    legacy_mt_id    BIGINT UNIQUE,
    created_at      DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- name = subdominio (name.zonalibre.org)
CREATE TABLE blogs (
    id                BIGINT AUTO_INCREMENT PRIMARY KEY,
    name              VARCHAR(63)  NOT NULL UNIQUE,
    title             VARCHAR(255) NOT NULL,
    description       VARCHAR(500) NOT NULL DEFAULT '',
    theme             VARCHAR(30)  NOT NULL DEFAULT 'clasico',
    settings          MEDIUMTEXT   NOT NULL,          -- JSON: colores, tipografía, CSS propio...
    comments_default  BOOLEAN NOT NULL DEFAULT TRUE,  -- valor inicial del interruptor en posts nuevos
    moderate_comments BOOLEAN NOT NULL DEFAULT TRUE,  -- los comentarios esperan aprobación
    legacy_mt_id      BIGINT UNIQUE,
    created_at        DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

CREATE TABLE blog_members (
    blog_id  BIGINT NOT NULL,
    user_id  BIGINT NOT NULL,
    role     VARCHAR(10) NOT NULL CHECK (role IN ('owner', 'author')),
    PRIMARY KEY (blog_id, user_id),
    KEY blog_members_user (user_id),
    FOREIGN KEY (blog_id) REFERENCES blogs(id) ON DELETE CASCADE,
    FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

CREATE TABLE posts (
    id               BIGINT AUTO_INCREMENT PRIMARY KEY,
    blog_id          BIGINT NOT NULL,
    author_id        BIGINT NULL,
    title            VARCHAR(255) NOT NULL,
    slug             VARCHAR(100) NOT NULL,
    format           VARCHAR(10) NOT NULL DEFAULT 'markdown' CHECK (format IN ('markdown', 'html')),
    body_source      MEDIUMTEXT NOT NULL,
    body_html        MEDIUMTEXT NOT NULL,              -- ya saneado
    status           VARCHAR(10) NOT NULL DEFAULT 'draft' CHECK (status IN ('draft', 'published')),
    comments_enabled BOOLEAN NOT NULL DEFAULT TRUE,
    published_at     DATETIME NULL,                    -- fija la URL /AAAA/MM/slug.html
    legacy_path      VARCHAR(500) NULL,                -- URL antigua de Movable Type, si se importó
    legacy_mt_id     BIGINT UNIQUE,
    created_at       DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at       DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    UNIQUE KEY posts_blog_slug (blog_id, slug),
    KEY posts_blog_published (blog_id, status, published_at),
    FOREIGN KEY (blog_id) REFERENCES blogs(id) ON DELETE CASCADE,
    FOREIGN KEY (author_id) REFERENCES users(id) ON DELETE SET NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

CREATE TABLE comments (
    id           BIGINT AUTO_INCREMENT PRIMARY KEY,
    post_id      BIGINT NOT NULL,
    author_name  VARCHAR(100) NOT NULL,
    author_email VARCHAR(120) NOT NULL DEFAULT '',
    author_url   VARCHAR(255) NOT NULL DEFAULT '',
    body         TEXT NOT NULL,
    status       VARCHAR(10) NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'approved', 'spam')),
    ip           VARCHAR(45) NOT NULL DEFAULT '',
    legacy_mt_id BIGINT UNIQUE,
    created_at   DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    KEY comments_post (post_id, status, created_at),
    FOREIGN KEY (post_id) REFERENCES posts(id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Imágenes subidas. El fichero vive en <uploads_dir>/<blog>/<path>.
CREATE TABLE media (
    id         BIGINT AUTO_INCREMENT PRIMARY KEY,
    blog_id    BIGINT NOT NULL,
    user_id    BIGINT NULL,
    path       VARCHAR(255) NOT NULL,      -- p. ej. imagenes/2026/11/3f9a...c1.jpg
    width      INT NOT NULL,
    height     INT NOT NULL,
    bytes      BIGINT NOT NULL,
    created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    UNIQUE KEY media_blog_path (blog_id, path),
    FOREIGN KEY (blog_id) REFERENCES blogs(id) ON DELETE CASCADE,
    FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE SET NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Se guarda el hash del token, nunca el token.
CREATE TABLE sessions (
    token_hash  CHAR(64) PRIMARY KEY,
    user_id     BIGINT NOT NULL,
    csrf        CHAR(64) NOT NULL,
    expires_at  DATETIME NOT NULL,
    KEY sessions_expires (expires_at),
    FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

CREATE TABLE email_tokens (
    token_hash  CHAR(64) PRIMARY KEY,
    user_id     BIGINT NOT NULL,
    kind        VARCHAR(10) NOT NULL CHECK (kind IN ('verify', 'reset')),
    expires_at  DATETIME NOT NULL,
    FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Nombres de subdominio que no se pueden registrar (blogs antiguos aún no importados, etc.)
CREATE TABLE reserved_names (
    name   VARCHAR(63) PRIMARY KEY,
    reason VARCHAR(255) NOT NULL DEFAULT ''
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
