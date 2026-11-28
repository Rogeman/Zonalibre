-- Los comentarios se cierran solos en las entradas con más de N días (0 = nunca).
-- Casi todo el spam llega a entradas de hace años.
ALTER TABLE blogs ADD COLUMN comment_days INT NOT NULL DEFAULT 365;
