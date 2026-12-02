#!/bin/bash
# Volcado diario de Forgejo (git.lledias…): /usr/local/bin/forgejo-copia, lo lanza forgejo-copia.timer
# a las 4:30 como usuario forgejo. Aquí solo se quedan los 2 últimos: claudiobox los recoge cada día
# (medios/AAAA-MM-DD/forgejo-volcados) y también los ficheros LFS directamente de
# /var/lib/forgejo/data/lfs, así que ya no hace falta el espejo local lfs-espejo.
set -euo pipefail
D=/var/backups/forgejo
cd $D
/usr/local/bin/forgejo dump --config /etc/forgejo/app.ini --skip-lfs-data --skip-log --type tar.gz --file $D/forgejo-dump-$(date +%Y%m%d-%H%M).tar.gz
ls -1t $D/forgejo-dump-*.tar.gz | tail -n +3 | xargs -r rm -f
