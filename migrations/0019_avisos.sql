-- Avisos por correo ya enviados (p. ej. «antiguos-2026»: el aviso a los usuarios de Movable Type),
-- para mandarlos por tandas sin repetir a nadie.
CREATE TABLE avisos_enviados (
    campana    VARCHAR(40) NOT NULL,
    user_id    BIGINT NOT NULL,
    enviado_at DATETIME NOT NULL,
    PRIMARY KEY (campana, user_id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
