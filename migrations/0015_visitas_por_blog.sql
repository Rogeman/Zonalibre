-- De dónde llegan las visitas de cada blog (visit_refs solo lo guarda para todo zonalibre).
CREATE TABLE visit_blog_refs (
    day   DATE NOT NULL,
    blog  VARCHAR(63) NOT NULL,
    host  VARCHAR(255) NOT NULL,
    views INT NOT NULL DEFAULT 0,
    PRIMARY KEY (day, blog, host(150)),
    KEY (blog, day)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
