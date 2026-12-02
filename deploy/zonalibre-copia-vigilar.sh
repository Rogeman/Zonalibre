#!/bin/bash
# Avisa por correo a los administradores si pasan más de 2 días sin copia de seguridad en claudiobox.
# Lo lanza cron en el servidor (que siempre está encendido) una vez al día: deploy/cron-zonalibre-copia.
# La fecha de la última copia la escribe "zonalibre-volcado hecho" cuando claudiobox termina bien.
set -euo pipefail
F=/var/lib/zonalibre/ultima-copia
MAX=$((2 * 86400))
ahora=$(date +%s)
ultima=$(cut -d' ' -f1 "$F" 2>/dev/null || echo 0)
[ $((ahora - ultima)) -le $MAX ] && exit 0

if [ "$ultima" = 0 ]; then cuando="nunca"; else cuando="hace $(( (ahora - ultima) / 3600 )) horas ($(cut -d' ' -f2 "$F"))"; fi
set -a; . /etc/zonalibre/zonalibre.env; set +a
DEST=$(mysql -N zonalibre -e "SELECT email FROM users WHERE is_admin AND email <> '' ORDER BY id")
[ -n "$DEST" ] || { echo "sin administradores a los que avisar"; exit 1; }
TEXTO="La última copia de seguridad de zonalibre en claudiobox fue $cuando.

Mira si claudiobox está encendida y conectada, y el registro de copias allí:
  ~/backups/zonalibre/copias.log y ~/backups/zonalibre/copias-errores.log
Para lanzarla a mano en claudiobox:  ~/bin/copia-zonalibre --ya"

if [ -z "${ZL_SMTP_URL:-}" ]; then
    printf -- '---- %s para %s\nAsunto: Sin copia de seguridad\n\n%s\n' "$(date -Is)" "$DEST" "$TEXTO" >> /var/lib/zonalibre/correo-saliente.log
    exit 0
fi
# smtp://usuario:clave@host:puerto?tls=required  ->  curl
u=${ZL_SMTP_URL#smtp://}; u=${u%%\?*}
cred=${u%@*}; hostport=${u##*@}
urldec() { printf '%b' "${1//%/\\x}"; }
usuario=$(urldec "${cred%%:*}"); clave=$(urldec "${cred#*:}")
from=${ZL_MAIL_FROM:-zonalibre <no-responder@zonalibre.org>}
from_addr=$(echo "$from" | sed -n 's/.*<\(.*\)>.*/\1/p'); from_addr=${from_addr:-$from}
for to in $DEST; do
    printf 'From: %s\r\nTo: %s\r\nSubject: Sin copia de seguridad desde %s\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n%s\r\n' \
        "$from" "$to" "$cuando" "$TEXTO" \
      | curl -sS --ssl-reqd --url "smtp://$hostport" --user "$usuario:$clave" \
            --mail-from "$from_addr" --mail-rcpt "$to" --upload-file -
done
