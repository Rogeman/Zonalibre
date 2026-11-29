-- «Seguir leyendo»: como el extended entry de Movable Type. body_html es el comienzo (lo que se ve
-- en la portada) y body_more_html la continuación (solo en la página de la entrada).
-- En body_source las dos partes van separadas por <!--more--> (o el separador del editor visual).
ALTER TABLE posts ADD COLUMN body_more_html MEDIUMTEXT NULL AFTER body_html;
