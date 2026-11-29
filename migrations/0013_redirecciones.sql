-- Direcciones antiguas de entradas a las que se les cambió la dirección: el generador deja en cada
-- una una página que lleva a la dirección actual (los enlaces de fuera siguen funcionando).
CREATE TABLE post_redirects (
    blog_id    BIGINT NOT NULL,
    path       VARCHAR(500) NOT NULL,
    post_id    BIGINT NOT NULL,
    created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    PRIMARY KEY (blog_id, path(255)),
    KEY (post_id),
    FOREIGN KEY (blog_id) REFERENCES blogs(id) ON DELETE CASCADE,
    FOREIGN KEY (post_id) REFERENCES posts(id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
