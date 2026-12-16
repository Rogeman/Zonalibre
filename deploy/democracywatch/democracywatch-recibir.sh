#!/bin/bash
# Recibe de claudiobox la base y la web de Democracywatch y las pone en marcha.
# Instalar en /usr/local/bin/democracywatch-recibir. Lo lanza la clave de claudiobox en
# ~democracywatch/.ssh/authorized_keys (command="/usr/local/bin/democracywatch-recibir",restrict).
# Por la entrada estándar llega un tar.zst con data/democracywatch.db y web/ (server.py, static/).
# La base nueva sustituye a la vieja de golpe (mv): las peticiones en curso terminan con la vieja.
set -euo pipefail
D=/opt/democracywatch
E=$D/entrante
exec 9>"$D/.recibir.lock"; flock 9   # dos envíos a la vez no pueden pisarse la carpeta entrante
rm -rf "$E"; mkdir -p "$E"
# como mucho 8 GB descomprimidos, por si acaso
zstd -dc | head -c 8000000000 | tar -x -C "$E" --no-same-owner --no-same-permissions data/democracywatch.db web
test -s "$E/data/democracywatch.db"
test -s "$E/web/server.py"
python3 - "$E/data/democracywatch.db" <<'PY'
import sqlite3, sys
c = sqlite3.connect(f"file:{sys.argv[1]}?mode=ro", uri=True)
assert c.execute("PRAGMA quick_check").fetchone()[0] == "ok", "base dañada"
n = c.execute("SELECT count(*) FROM iniciativas").fetchone()[0]
assert n > 0, "base sin iniciativas"
print(f"base correcta: {n} iniciativas")
PY
python3 -c "import ast,sys; ast.parse(open(sys.argv[1]).read())" "$E/web/server.py"
chmod 644 "$E/data/democracywatch.db"
mv -f "$E/data/democracywatch.db" "$D/data/democracywatch.db"
if ! diff -rq "$E/web" "$D/web" >/dev/null 2>&1; then
  rm -rf "$D/web.anterior"; [ -d "$D/web" ] && mv "$D/web" "$D/web.anterior"
  mv "$E/web" "$D/web"
  sudo -n /usr/bin/systemctl restart democracywatch-web
  echo "web nueva: reiniciada"
fi
rm -rf "$E"
sleep 2
curl -sf -o /dev/null http://127.0.0.1:8095/api/estado && echo "OK: $(date '+%F %T')"
