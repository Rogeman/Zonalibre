-- Lectores de cada entrada: qué visitantes (huella de la IP, ver geo.rs) han visto cada página de
-- un blog, con el primer día que la vieron. De aquí sale «134 lectores» en las entradas (opción
-- «Mostrar cuántos lectores ha tenido cada entrada», ver web/lectores.rs). Nada de IPs ni cookies.
CREATE TABLE IF NOT EXISTS visit_readers (
    blog  VARCHAR(63) NOT NULL,
    path  VARCHAR(255) NOT NULL,
    vhash CHAR(16) NOT NULL,
    day   DATE NOT NULL,
    PRIMARY KEY (blog, path(150), vhash),
    KEY (day)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
