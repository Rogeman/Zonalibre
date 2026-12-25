#!/bin/bash
# Copias de seguridad: lo ejecuta claudiobox por SSH como usuario "copias", que solo puede lanzar
# esto con sudo (authorized_keys: command="sudo -n /usr/local/sbin/zonalibre-volcado \"$SSH_ORIGINAL_COMMAND\"").
# En el servidor no se guarda ninguna copia: todo sale por la salida estándar y se queda en
# claudiobox (ver deploy/claudiobox-copia-zonalibre.sh y el LEEME de ~/backups/zonalibre allí).
#
# Órdenes (el primer argumento es lo que pidió claudiobox):
#   volcado (o nada)  .tar.zst por la salida estándar con
#       - la base de datos de zonalibre (mysqldump coherente, sin bloquear) y su usuario de MySQL
#       - /var/lib/zonalibre sin las imágenes subidas (van aparte por rsync) ni la base GeoIP
#       - configuración: /etc/zonalibre, /etc/apache2, /etc/letsencrypt, /etc/cron.d, systemd, /usr/local/sbin
#       - blogs archivados (/var/backups/zonalibre-archivados)
#       - analíticas de lledias (sin la base GeoIP)
#   rsync --server --sender ...  rsync de solo lectura de una de las carpetas de RSYNC_PERMITIDAS
#   hecho <resumen>   claudiobox avisa de que la copia de hoy está completa y comprobada:
#                     se apunta en /var/lib/zonalibre/ultima-copia (lo lee el monitor y el vigilante)
#   puntual-borrar <fichero> <sha256>   borra una copia puntual (zonalibre-copia-puntual) que
#                     claudiobox ya tiene, solo si el sha256 coincide con el del servidor
# Los blogs generados no se copian: se regeneran con "zonalibre build".
set -euo pipefail
ORDEN=${1:-volcado}
RSYNC_PERMITIDAS='/var/lib/zonalibre/uploads/|/opt/zonalibre/home/|/var/lib/forgejo/data/lfs/|/var/backups/forgejo/|/var/backups/zonalibre-puntuales/'
PUNTUALES=/var/backups/zonalibre-puntuales

case "$ORDEN" in
volcado)
    T=$(mktemp -d /var/tmp/volcado.XXXXXX)
    trap 'rm -rf "$T"' EXIT
    mysqldump --single-transaction --quick --routines --triggers --default-character-set=utf8mb4 zonalibre > "$T/zonalibre.sql"
    mysql -N -e "SELECT CONCAT('CREATE USER IF NOT EXISTS ', QUOTE(user), '@', QUOTE(host), ' IDENTIFIED BY PASSWORD ', QUOTE(authentication_string), ';') FROM mysql.user WHERE user = 'zonalibre'" > "$T/usuarios-mysql.sql"
    echo "GRANT ALL PRIVILEGES ON zonalibre.* TO 'zonalibre'@'localhost';" >> "$T/usuarios-mysql.sql"
    ARCHIVADOS=(); [ -d /var/backups/zonalibre-archivados ] && ARCHIVADOS=(--exclude='var/backups/zonalibre-archivados/.entrada' var/backups/zonalibre-archivados)
    tar -C / --warning=no-file-changed -cf - \
        --exclude='var/lib/zonalibre/geo' --exclude='var/lib/zonalibre/uploads' --exclude='var/lib/lledias-analiticas/*.mmdb' \
        var/lib/zonalibre etc/zonalibre etc/apache2 etc/letsencrypt etc/cron.d \
        etc/systemd/system/zonalibre.service etc/systemd/system/zonalibre-visitas.service etc/systemd/system/zonalibre-visitas.timer \
        usr/local/sbin var/lib/lledias-analiticas opt/lledias-analiticas "${ARCHIVADOS[@]}" \
        -C "$T" zonalibre.sql usuarios-mysql.sql \
      | zstd -q -T2 -10
    ;;
rsync\ --server\ --sender\ *)
    # Solo lectura (--sender) y solo esas carpetas; nada de opciones raras.
    if [[ ! "$ORDEN" =~ ^rsync\ --server\ --sender\ -[A-Za-z.]+(\ --numeric-ids)?\ \.\ ($RSYNC_PERMITIDAS)$ ]]; then
        echo "zonalibre-volcado: rsync no permitido: $ORDEN" >&2
        exit 1
    fi
    read -r -a ARGS <<< "$ORDEN"
    exec /usr/bin/rsync "${ARGS[@]:1}"
    ;;
hecho\ *)
    R=${ORDEN#hecho }
    [[ "$R" =~ ^[A-Za-z0-9\ .,:=_/+-]{1,300}$ ]] || { echo "zonalibre-volcado: resumen no válido" >&2; exit 1; }
    # una línea: segundos desde 1970, fecha legible y el resumen que manda claudiobox
    # (se escribe como zonalibre: la carpeta es suya y root no debe seguir enlaces de ahí)
    printf '%s %s %s\n' "$(date +%s)" "$(date -Is)" "$R" | runuser -u zonalibre -- sh -c \
        'umask 022; cd /var/lib/zonalibre && rm -f ultima-copia.nuevo && cat > ultima-copia.nuevo && mv -f ultima-copia.nuevo ultima-copia'
    ;;
puntual-borrar\ *)
    read -r _ NOMBRE SUMA <<< "$ORDEN"
    [[ "$NOMBRE" =~ ^[A-Za-z0-9][A-Za-z0-9._-]{0,200}$ && "$SUMA" =~ ^[0-9a-f]{64}$ ]] || { echo "zonalibre-volcado: puntual-borrar mal formado" >&2; exit 1; }
    F="$PUNTUALES/$NOMBRE"
    [ -f "$F" ] || { echo "no está"; exit 0; }
    if [ "$(sha256sum < "$F" | cut -d' ' -f1)" = "$SUMA" ]; then rm -f "$F"; echo "borrado"; else echo "distinto"; exit 1; fi
    ;;
*)
    echo "zonalibre-volcado: orden desconocida" >&2
    exit 1
    ;;
esac
