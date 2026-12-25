#!/bin/bash
# Mide como root lo que el servicio zonalibre no puede leer (ProtectHome: /root con las copias
# de seguridad; y lo antiguo de /opt si no tuviera permiso) y lo deja en
# /var/lib/zonalibre/espacio-externo.tsv («clave<TAB>bytes»). El panel lo usa en /admin/espacio
# (ver src/web/espacio.rs). Lo lanza /etc/cron.d/zonalibre-espacio cada 6 horas.
set -u
OUT=/var/lib/zonalibre/espacio-externo.tsv
TMP=$(mktemp)
mide() { [ -e "$2" ] && printf '%s\t%s\n' "$1" "$(du -sB1 --one-file-system "$2" 2>/dev/null | cut -f1)" >> "$TMP"; }
mide copias /root
mide mtzl37 /opt/zonalibre/mtzl37
# mtzl38 (segunda copia de MT) se borró el 2026-12-04; está en claudiobox:~/zonalibre-archivo/
mide opt_home /opt/zonalibre/home
# Como zonalibre: la carpeta es suya y root no debe escribir ahí (podría haber un enlace)
runuser -u zonalibre -- sh -c 'umask 022; rm -f "$1.nuevo" && cat > "$1.nuevo" && mv -f "$1.nuevo" "$1"' sh "$OUT" < "$TMP"
rm -f "$TMP"
