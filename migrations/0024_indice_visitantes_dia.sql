-- Monitor y estadísticas sin robots disfrazados: agrupan visit_visitors por (día, huella) y suman
-- páginas en 30 días. Con este índice estrecho no hace falta leer las filas enteras (llevan el
-- navegador y la ciudad): la serie de 30 días pasa de ~0,4 s a ~0,2 s con 600.000 filas.
CREATE INDEX IF NOT EXISTS visit_visitors_dia ON visit_visitors (day, vhash, views);
