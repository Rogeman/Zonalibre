-- Antispam de blogs (ver src/cuarentena.rs). Los blogs nuevos de cuentas nuevas nacen en
-- cuarentena: noindex, enlaces nofollow y fuera de la portada y el listado de www hasta que un
-- admin los aprueba o cumplen 7 días y 3 entradas sin parecer spam. Los que ya existen quedan
-- aprobados (0).
ALTER TABLE blogs ADD COLUMN IF NOT EXISTS cuarentena BOOLEAN NOT NULL DEFAULT FALSE;

-- Emails de cuentas borradas como spam: no pueden volver a registrarse.
CREATE TABLE IF NOT EXISTS emails_vetados (
    email      VARCHAR(120) NOT NULL PRIMARY KEY,
    motivo     VARCHAR(200) NOT NULL DEFAULT '',
    created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
