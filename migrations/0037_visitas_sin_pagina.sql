-- Robots que piden la baliza de visitas sin haber cargado la página (ver visitas.rs).
-- pages: páginas (HTML) que ese visitante ha cargado en ese blog ese día.
ALTER TABLE visit_visitors ADD COLUMN IF NOT EXISTS pages INT NOT NULL DEFAULT 0;
-- reason: 0 = muchos blogs o páginas en un día; 1 = pidió la baliza sin cargar ninguna página
-- (apuntado al repasar los logs guardados, visitas::repasar_logs)
ALTER TABLE visit_disguised ADD COLUMN IF NOT EXISTS reason TINYINT NOT NULL DEFAULT 0;
-- 1 cuando ya se han repasado los logs de antes de este filtro
ALTER TABLE ingest_state ADD COLUMN IF NOT EXISTS reviewed TINYINT NOT NULL DEFAULT 0;
