#!/bin/bash
# Tele-caca del blog roge sin PHP ni JavaScript: cada minuto elige 15 fotos al azar de las
# galerías de ~rogeman (como hacía slideshow/random.php + lista.php) y las deja, reducidas al
# tamaño de la tele, en ~rogeman/tele/1.jpg … 15.jpg. El CSS propio del blog apunta a esas 15
# direcciones fijas, así que la tele cambia sin regenerar el blog. Lo lanza /etc/cron.d/zonalibre-tele.
set -eu
H=/opt/zonalibre/home/rogeman/public_html
G=$H/fotos/galerias
T=$H/tele
N=15
mkdir -p "$T"
i=0
# Como lista.php: los ficheros de cada carpeta de galerias (un nivel), solo fotos de verdad.
find "$G" -mindepth 2 -maxdepth 2 -type f \( -iname '*.jpg' -o -iname '*.jpeg' \) -size +8k -print0 |
  shuf -z -n "$N" |
  while IFS= read -r -d '' f; do
    i=$((i + 1))
    # 444x334 = el doble del hueco de la tele (222x167), recortada al centro.
    if convert "${f}[0]" -auto-orient -resize '444x334^' -gravity center -extent 444x334 \
         -strip -quality 82 "$T/.$i.tmp.jpg" 2>/dev/null; then
      mv -f "$T/.$i.tmp.jpg" "$T/$i.jpg"
    else
      rm -f "$T/.$i.tmp.jpg"
    fi
  done
