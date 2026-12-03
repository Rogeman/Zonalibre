#!/bin/bash
# Tele-caca del blog roge sin PHP ni JavaScript: cada minuto elige 15 fotos al azar entre TODAS las
# imágenes del blog (las de las entradas, imagenes/AAAA/MM/..., y las de los álbumes de galerias/) y
# las deja, reducidas al tamaño de la tele, en roge.zonalibre.org/imagenes/tele/1.jpg … 15.jpg. El CSS
# propio del blog apunta a esas 15 direcciones fijas, así que la tele cambia sin regenerar el blog.
# Se escriben en las subidas del blog (lo que sobrevive a cada `build`) y se enlazan en el blog
# publicado. No entran en la tabla media: no aparecen en la pestaña Imágenes ni se acumulan.
# Apache las sirve sin caché (ver apache-zonalibre-blogs-nuevos.conf). Lo lanza /etc/cron.d/zonalibre-tele
# como el usuario zonalibre.
#
# La lista de candidatas se rehace como mucho una vez por hora (tarda un par de segundos) en
# tele/.lista: solo jpg/png/gif/webp de al menos 200x150, ni muy alargadas (banners) ni las
# miniaturas de los álbumes (carpetas mini/), ni el aspecto del blog, ni la propia tele.
set -eu
cd /
U=/var/lib/zonalibre/uploads/roge/imagenes
T=$U/tele
P=/var/www/zonalibre-blogs/roge/imagenes/tele
L=$T/.lista
N=15
mkdir -p "$T" "$P"

exec 9>"$T/.cerrojo"
flock -n 9 || exit 0   # si la vuelta anterior aún no ha acabado, esta se salta

if [ ! -s "$L" ] || [ -n "$(find "$L" -mmin +60)" ]; then
  find "$U" \( -path "$T" -o -path "$U/aspecto" -o -name mini \) -prune -o -type f \
       \( -iname '*.jpg' -o -iname '*.jpeg' -o -iname '*.png' -o -iname '*.gif' -o -iname '*.webp' \) \
       -size +8k -print0 |
    xargs -0 -r identify -ping -format '%w %h %i\n' 2>/dev/null |
    awk '$1 >= 200 && $2 >= 150 && $1 <= 3 * $2 && $2 <= 2 * $1 { sub(/^[0-9]+ [0-9]+ /, ""); print }' > "$L.tmp" || true
  [ -s "$L.tmp" ] && mv -f "$L.tmp" "$L" || rm -f "$L.tmp"
fi
[ -s "$L" ] || exit 0

i=0
shuf -n "$N" "$L" |
  while IFS= read -r f; do
    [ -f "$f" ] || continue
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
