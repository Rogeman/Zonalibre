-- Cómo se publican los comentarios de un blog (antes era un sí/no: revisar todos o no):
--   0 = se publican al momento los que no parecen spam (lo dudoso espera en Pendientes)
--   1 = se revisan todos antes de publicarse
--   2 = se revisan los de personas nuevas o con enlaces
-- 0 es el nuevo valor por defecto, también para los blogs que ya existen (ninguno lo había
-- cambiado a mano; copia previa: zonalibre-copia-puntual antes-comentarios-por-defecto blogs).
-- Los comentarios que ya estaban en Pendientes se quedan ahí.
ALTER TABLE blogs MODIFY moderate_comments TINYINT NOT NULL DEFAULT 0;
UPDATE blogs SET moderate_comments = 0;
