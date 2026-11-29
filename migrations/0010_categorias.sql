-- Categorías de cada blog (p. ej. «Lledias», «Personal», «Kung fu») y las de cada entrada.
-- legacy_mt_id: categoría de Movable Type de la que viene (importación).
CREATE TABLE categories (
    id           BIGINT AUTO_INCREMENT PRIMARY KEY,
    blog_id      BIGINT NOT NULL,
    name         VARCHAR(100) NOT NULL,
    slug         VARCHAR(120) NOT NULL,
    description  TEXT NULL,
    legacy_mt_id BIGINT NULL,
    UNIQUE KEY (blog_id, slug),
    KEY (legacy_mt_id),
    FOREIGN KEY (blog_id) REFERENCES blogs(id) ON DELETE CASCADE
);

CREATE TABLE post_categories (
    post_id     BIGINT NOT NULL,
    category_id BIGINT NOT NULL,
    is_primary  TINYINT(1) NOT NULL DEFAULT 0,
    PRIMARY KEY (post_id, category_id),
    KEY (category_id),
    FOREIGN KEY (post_id) REFERENCES posts(id) ON DELETE CASCADE,
    FOREIGN KEY (category_id) REFERENCES categories(id) ON DELETE CASCADE
);
