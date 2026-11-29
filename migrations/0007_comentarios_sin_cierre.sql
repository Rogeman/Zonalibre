-- Con el antispam del formulario (antispam.rs) se abren los comentarios en todas las entradas:
-- los blogs dejan de cerrarlos al año. Cada autor puede volver a poner un plazo en Ajustes.
ALTER TABLE blogs ALTER COLUMN comment_days SET DEFAULT 0;
UPDATE blogs SET comment_days = 0 WHERE comment_days = 365;
