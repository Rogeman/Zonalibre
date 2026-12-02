#!/bin/bash
# Tele-caca del blog roge sin PHP ni JavaScript: cada minuto elige 15 fotos al azar de los álbumes
# del blog (las galerías antiguas de ~rogeman, importadas con `zonalibre importar-album`) y las deja,
# reducidas al tamaño de la tele, en roge.zonalibre.org/imagenes/tele/1.jpg … 15.jpg. El CSS propio
# del blog apunta a esas 15 direcciones fijas, así que la tele cambia sin regenerar el blog.
# Se escriben en las subidas del blog (lo que sobrevive a cada `build`) y se enlazan en el blog
# publicado. No entran en la tabla media: no aparecen en la pestaña Imágenes ni se acumulan.
# Apache las sirve sin caché (ver apache-zonalibre-blogs-nuevos.conf). Lo lanza /etc/cron.d/zonalibre-tele
# como el usuario zonalibre.
set -eu
cd /
G=/var/lib/zonalibre/uploads/roge/imagenes/galerias
T=/var/lib/zonalibre/uploads/roge/imagenes/tele
P=/var/www/zonalibre-blogs/roge/imagenes/tele
N=15
mkdir -p "$T" "$P"
i=0
# las fotos de cada álbum (sin las miniaturas), solo fotos de verdad
find "$G" -mindepth 2 -maxdepth 2 -type f \( -iname '*.jpg' -o -iname '*.jpeg' \) -size +8k -print0 |
  shuf -z -n "$N" |
  while IFS= read -r -d '' f; do
    i=$((i + 1))
    # 444x334 = el doble del hueco de la tele (222x167), recortada al centro.
    if convert "${f}[0]" -auto-orient -resize '444x334^' -gravity center -extent 444x334 \
         -strip -quality 82 "$T/.$i.tmp.jpg" 2>/dev/null; then
      mv -f "$T/.$i.tmp.jpg" "$T/$i.jpg"
      # el blog publicado tiene un enlace duro al fichero de antes: se rehace con el nuevo
      ln -f "$T/$i.jpg" "$P/.$i.tmp.jpg" && mv -f "$P/.$i.tmp.jpg" "$P/$i.jpg"
    else
      rm -f "$T/.$i.tmp.jpg"
    fi
  done
