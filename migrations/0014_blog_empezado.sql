-- Cuándo empezó de verdad cada blog. En Movable Type el autor podía poner a mano la fecha de una
-- entrada (hay blogs con entradas «de 1998» escritas en 2003), así que para los blogs importados
-- se calcula a partir del orden de creación de las entradas. NULL = la fecha de su primera entrada.
ALTER TABLE blogs ADD COLUMN started_at DATETIME NULL;
