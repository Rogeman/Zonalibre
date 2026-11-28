#!/bin/bash
# Cabecera aleatoria de la portada antigua sin PHP: copia una imagen al azar sobre
# randomcabecera.php (Apache la sirve como image/jpeg). Lo lanza /etc/cron.d/zonalibre-cabecera.
set -eu
R=/opt/zonalibre/produccion/www/html
img=$(find "$R/img/random_cabeceras" -maxdepth 1 -type f -iname '*.jpg' | shuf -n1)
[ -n "$img" ] || exit 0
install -m 644 "$img" "$R/.randomcabecera.tmp" && mv -f "$R/.randomcabecera.tmp" "$R/randomcabecera.php"
