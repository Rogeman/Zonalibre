-- Comentarios «sin leer» en Mis blogs y en la barra (como en el correo). Por usuario y blog,
-- el id del último comentario visto: sin leer = comentarios publicados o pendientes de ese blog
-- con id mayor (sin contar el spam ni las respuestas del propio dueño). Se pone al día al abrir
-- los comentarios del blog en el panel (db::marcar_comentarios_leidos).
-- Sin fila = todavía sin punto de partida: la primera vez que se calcula se crea con el último
-- comentario que hay (db::blogs_del_usuario), así que nadie ve de golpe los antiguos como nuevos.
-- IF NOT EXISTS: si un despliegue se corta a mitad, el siguiente no falla.
CREATE TABLE IF NOT EXISTS comment_reads (
  user_id      BIGINT NOT NULL,
  blog_id      BIGINT NOT NULL,
  last_seen_id BIGINT NOT NULL DEFAULT 0,
  updated_at   DATETIME NOT NULL,
  PRIMARY KEY (user_id, blog_id),
  KEY comment_reads_blog (blog_id),
  FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE,
  FOREIGN KEY (blog_id) REFERENCES blogs(id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
