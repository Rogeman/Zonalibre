-- Scroll continuo para todos los blogs (portada, categorías y entradas; ver scroll-continuo.js).
-- Los ajustes vacíos («{}», blogs nuevos y casi todos los de plantilla de Movable Type) ya lo
-- llevan activado al leerlos (Settings::parse); aquí se activa en los que tienen ajustes guardados.
-- Cada blog puede quitarlo en Aspecto. Copia previa: zonalibre-copia-puntual antes-scroll-todos blogs.
UPDATE blogs SET settings = JSON_SET(settings, '$.scroll_continuo', true)
WHERE TRIM(settings) NOT IN ('', '{}') AND JSON_VALID(settings);
