-- Imágenes ordenadas por entrada: al guardar una entrada, las imágenes sueltas que usa
-- pasan a imagenes/AAAA/MM/<slug-de-la-entrada>/ y quedan asociadas a ella.
ALTER TABLE media
    ADD COLUMN post_id BIGINT NULL AFTER user_id,
    ADD KEY media_post (post_id),
    ADD CONSTRAINT media_post_fk FOREIGN KEY (post_id) REFERENCES posts(id) ON DELETE SET NULL;
