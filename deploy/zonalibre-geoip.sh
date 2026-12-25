#!/bin/bash
# Lleva a zonalibre la base GeoIP que descarga cada mes el cron de lledias y, si ha cambiado, reinicia
# el panel. La carpeta de origen es de www-data y la de destino de zonalibre, así que se lee y se
# escribe como esos usuarios, nunca como root (un enlace simbólico podría apuntar a otra parte).
# Va en /usr/local/sbin/zonalibre-geoip (root:root 755); lo lanza /etc/cron.d/zonalibre-geoip.
set -euo pipefail
export PATH=/usr/sbin:/usr/bin:/sbin:/bin LC_ALL=C
cd /
O=/var/lib/lledias-analiticas/ciudad.mmdb
D=/var/lib/zonalibre/geo/ciudad.mmdb
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
timeout 300 runuser -u www-data -- cat -- "$O" > "$T/nueva"
[ -s "$T/nueva" ] || exit 1
timeout 300 runuser -u zonalibre -- cat -- "$D" > "$T/actual" 2>/dev/null || true
cmp -s "$T/nueva" "$T/actual" && exit 0
runuser -u zonalibre -- sh -c 'umask 022; mkdir -p "$(dirname "$1")" && cat > "$1.nuevo" && mv -f "$1.nuevo" "$1"' sh "$D" < "$T/nueva"
systemctl restart zonalibre
