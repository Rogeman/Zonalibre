#!/bin/bash
# Manda a zonalibre.org/esdemocracia la base y la web de Democracywatch (en claudiobox:
# ~/democracywatch/publicar.sh). Cron lo lanza cada hora; solo manda algo si la base o la web
# han cambiado desde la última vez. «--ya» lo manda igualmente.
# Copia la base con VACUUM INTO (copia coherente y compacta) bajo el mismo cerrojo que el
# importador, la comprime con zstd y se la pasa a democracywatch-recibir en el servidor.
set -euo pipefail
cd "$(dirname "$0")"
SSH="ssh -T -i $HOME/.ssh/democracywatch_publicar -o BatchMode=yes -o ConnectTimeout=20 -o ServerAliveInterval=30"
SERV=democracywatch@zonalibre.org
# un solo envío a la vez (el cron y un --ya a mano chocaban): el cron se salta la hora, --ya espera
exec 9>/tmp/democracywatch-publicar.lock
if [ "${1:-}" = "--ya" ]; then flock 9; else flock -n 9 || exit 0; fi
MARCA=logs/publicado.marca
T=$(mktemp -d "$PWD/data/.publicar.XXXXXX")  # /tmp es tmpfs y no cabe la base
trap 'rm -rf "$T"' EXIT
huella() { stat -c '%n %s %Y' data/democracywatch.db web/server.py web/static/index.html web/static/como.js web/static/descargas.html; }
if [ "${1:-}" != "--ya" ] && [ -f "$MARCA" ] && [ "$(huella)" = "$(cat "$MARCA")" ]; then exit 0; fi
H=$(huella)
mkdir -p "$T/data" "$T/web/static"
flock /tmp/democracywatch.lock python3 - "$T/data/democracywatch.db" <<'PY'
import sqlite3, sys
c = sqlite3.connect("data/democracywatch.db")
c.execute("VACUUM INTO ?", (sys.argv[1],))
c.close()
c = sqlite3.connect(sys.argv[1])
c.execute("PRAGMA journal_mode=DELETE")
c.close()
PY
cp web/server.py "$T/web/"
cp web/static/index.html web/static/como.js web/static/descargas.html "$T/web/static/"
tar -C "$T" -cf - data/democracywatch.db web | zstd -q -T0 -6 | $SSH $SERV
echo "$H" > "$MARCA"
echo "$(date '+%F %T') publicado"
