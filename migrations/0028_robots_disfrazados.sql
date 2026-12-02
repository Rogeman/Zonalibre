-- Robots disfrazados de navegador (muchos blogs o páginas el mismo día, ver
-- visitas::sql_sin_disfrazados), ya calculados. Antes cada consulta con «Ocultar robots» los
-- buscaba agrupando todo visit_visitors (~3 s con 640.000 filas) y la página de estadísticas de
-- un blog lo hacía unas 13 veces (30-40 s). Se rellena en cada lectura del log (visitas::ingest)
-- con los días que trae; un visitante no deja de serlo porque sus cifras solo crecen.
CREATE TABLE IF NOT EXISTS visit_disguised (
    day   DATE NOT NULL,
    vhash CHAR(16) NOT NULL,
    PRIMARY KEY (day, vhash)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
INSERT IGNORE INTO visit_disguised (day, vhash)
    SELECT day, vhash FROM visit_visitors GROUP BY day, vhash HAVING COUNT(*) >= 8 OR SUM(views) >= 300;
