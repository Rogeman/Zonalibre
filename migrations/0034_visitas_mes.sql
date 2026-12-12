-- Visitantes únicos del mes (huellas distintas) de todo zonalibre, separados en humanos y robots,
-- para la línea del pie de la portada. Contarlos sobre visit_visitors tarda ~25 s, así que lo hace
-- la lectura del log como mucho una vez por hora (visitas::actualizar_mes) y la portada lo lee aquí.
CREATE TABLE IF NOT EXISTS visit_months (
  month CHAR(7) NOT NULL PRIMARY KEY,
  humans BIGINT NOT NULL DEFAULT 0,
  robots BIGINT NOT NULL DEFAULT 0,
  updated_at DATETIME NOT NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
