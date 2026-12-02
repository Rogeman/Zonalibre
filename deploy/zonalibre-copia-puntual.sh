#!/bin/bash
# Copia puntual de la base de datos antes de un cambio delicado:
#   sudo zonalibre-copia-puntual antes-de-algo          (solo letras, números, - y _)
#   sudo zonalibre-copia-puntual antes-de-algo posts comments   (solo esas tablas)
# Deja /var/backups/zonalibre-puntuales/zonalibre-<motivo>-AAAAMMDD-HHMM.sql.zst. claudiobox lo
# recoge en menos de una hora, comprueba el sha256 y entonces lo borra del servidor
# (queda en claudiobox: ~/backups/zonalibre/puntuales/). No dejar copias en /root.
# Para otros ficheros (confs .antes-*, tars), copiarlos también a esa carpeta: siguen el mismo camino.
set -euo pipefail
M=${1:?uso: zonalibre-copia-puntual <motivo> [tablas...]}
shift
[[ "$M" =~ ^[A-Za-z0-9_-]{1,80}$ ]] || { echo "motivo: solo letras, números, - y _" >&2; exit 1; }
D=/var/backups/zonalibre-puntuales
mkdir -p "$D"; chmod 700 "$D"
f="$D/zonalibre-$M-$(date +%Y%m%d-%H%M).sql.zst"
mysqldump --single-transaction --quick --routines --triggers --default-character-set=utf8mb4 zonalibre "$@" | zstd -q -T2 -10 > "$f.parcial"
mv "$f.parcial" "$f"
chmod 600 "$f"
echo "$f"
