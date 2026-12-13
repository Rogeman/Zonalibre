#!/bin/bash
# Instala /tmp/zonalibre.new como /usr/local/bin/zonalibre y reinicia el servicio.
# Si no arranca, vuelve a la versión anterior. Va en el servidor como
# /usr/local/sbin/zonalibre-instalar (root:root 755) y deploy.sh lo llama con sudo;
# /etc/sudoers.d/zonalibre-deploy deja a roge ejecutar solo esto sin contraseña.
set -euo pipefail
NUEVO=/tmp/zonalibre.new
[ -f "$NUEVO" ] || { echo "No está $NUEVO"; exit 1; }
cp -a /usr/local/bin/zonalibre /usr/local/bin/zonalibre.anterior
install -m 755 -o root -g root "$NUEVO" /usr/local/bin/zonalibre
rm -f "$NUEVO"
systemctl restart zonalibre
# hasta 3 minutos: las migraciones (índices sobre tablas grandes) corren antes de que escuche
for i in $(seq 1 360); do
  curl -s -o /dev/null -H "Host: panel.zonalibre.org" http://127.0.0.1:8080/entrar && break; sleep 0.5
done
if ! curl -sf -o /dev/null -H "Host: panel.zonalibre.org" http://127.0.0.1:8080/entrar; then
  echo "¡No arranca! Volviendo a la versión anterior"
  install -m 755 /usr/local/bin/zonalibre.anterior /usr/local/bin/zonalibre
  systemctl restart zonalibre
  journalctl -u zonalibre -n 20 --no-pager
  exit 1
fi
echo "OK: $(systemctl is-active zonalibre)"
