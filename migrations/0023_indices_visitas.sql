-- Estadísticas de un blog: las consultas filtran por blog y fecha, pero visit_visitors
-- solo tenía índices que empiezan por el día, así que cada una recorría las visitas de
-- todos los blogs (~3,5 s cada una, seis por página). InnoDB añade la clave primaria
-- (day, vhash, blog) al índice, así que COUNT(DISTINCT vhash) se resuelve sin tocar la tabla.
-- IF NOT EXISTS: si un despliegue se corta a mitad, el siguiente no falla.
CREATE INDEX IF NOT EXISTS visit_visitors_blog ON visit_visitors (blog, day, views);
CREATE INDEX IF NOT EXISTS visit_hours_blog ON visit_hours (blog, hour);
