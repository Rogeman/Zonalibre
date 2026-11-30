-- Bajas de los avisos por correo: quien pide que no le escribamos más (enlace de baja, botón
-- «Cancelar suscripción» del correo o respuesta «baja»), o cuyo email rebota.
-- Motivo: enlace, un_clic, respuesta, rebote o queja.
-- Los correos de la cuenta (confirmar email, recuperar contraseña) se siguen mandando.
ALTER TABLE users
    ADD COLUMN no_escribir DATETIME NULL,
    ADD COLUMN no_escribir_motivo VARCHAR(20) NULL;
