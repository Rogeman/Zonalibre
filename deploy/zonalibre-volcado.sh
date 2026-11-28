#!/bin/bash
# Copia de seguridad diaria: escribe en la salida estándar un .tar.zst con
#   - la base de datos de zonalibre (mysqldump coherente, sin bloquear)
#   - imágenes subidas y datos de /var/lib/zonalibre (sin la base GeoIP, que se vuelve a bajar)
#   - configuración: /etc/zonalibre, /etc/apache2, /etc/letsencrypt, /etc/cron.d, unidades systemd
#   - datos de las analíticas de lledias (sin la base GeoIP)
# Lo pide claudiobox por SSH (usuario "copias", que solo puede ejecutar esto). Los blogs
# generados no se copian: se regeneran con "zonalibre build". La copia antigua (estática) está
# en claudiobox desde el 28/11/2026.
set -euo pipefail
T=$(mktemp -d /var/tmp/volcado.XXXXXX)
trap 'rm -rf "$T"' EXIT
mysqldump --single-transaction --quick --routines --triggers --default-character-set=utf8mb4 zonalibre > "$T/zonalibre.sql"
mysql -N -e "SELECT CONCAT('CREATE USER IF NOT EXISTS ', QUOTE(user), '@', QUOTE(host), ' IDENTIFIED BY PASSWORD ', QUOTE(authentication_string), ';') FROM mysql.user WHERE user = 'zonalibre'" > "$T/usuarios-mysql.sql"
echo "GRANT ALL PRIVILEGES ON zonalibre.* TO 'zonalibre'@'localhost';" >> "$T/usuarios-mysql.sql"
tar -C / --warning=no-file-changed -cf - \
    --exclude='var/lib/zonalibre/geo' --exclude='var/lib/lledias-analiticas/*.mmdb' \
    var/lib/zonalibre etc/zonalibre etc/apache2 etc/letsencrypt etc/cron.d \
    etc/systemd/system/zonalibre.service etc/systemd/system/zonalibre-visitas.service etc/systemd/system/zonalibre-visitas.timer \
    usr/local/sbin var/lib/lledias-analiticas opt/lledias-analiticas \
    -C "$T" zonalibre.sql usuarios-mysql.sql \
  | zstd -q -T2 -10
