#!/bin/bash
# En claudiobox (usuario roge), lo lanza cron cada noche: pide la copia a zonalibre.org,
# comprueba que está entera y guarda las 14 últimas diarias y una por semana (los domingos) 8 semanas.
set -euo pipefail
D=~/backups/zonalibre/diarias
W=~/backups/zonalibre/semanales
mkdir -p "$D" "$W"
f="$D/zonalibre-$(date +%F).tar.zst"
ssh -i ~/.ssh/zonalibre_copias -o BatchMode=yes copias@zonalibre.org > "$f.parcial"
zstd -t -q "$f.parcial"
tar --zstd -tf "$f.parcial" | grep -c '^zonalibre.sql$' >/dev/null
mv "$f.parcial" "$f"
chmod 600 "$f"
if [ "$(date +%u)" = 7 ]; then cp "$f" "$W/"; fi
ls -1t "$D"/zonalibre-*.tar.zst | tail -n +15 | xargs -r rm -f || true
ls -1t "$W"/zonalibre-*.tar.zst 2>/dev/null | tail -n +9 | xargs -r rm -f || true
echo "$(date '+%F %T') ok $(du -h "$f" | cut -f1)" >> ~/backups/zonalibre/copias.log
