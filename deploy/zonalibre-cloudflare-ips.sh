#!/bin/bash
# Actualiza /etc/apache2/cloudflare-ips.txt con los rangos oficiales de Cloudflare
# (https://www.cloudflare.com/ips-v4 y ips-v6) y recarga Apache si han cambiado.
# Lo lanza /etc/cron.d/zonalibre-cloudflare-ips. Ver deploy/apache-cloudflare.conf.
set -euo pipefail
DEST=/etc/apache2/cloudflare-ips.txt
TMP=$(mktemp)
trap 'rm -f "$TMP" "$TMP.v4" "$TMP.v6"' EXIT
curl -fsS --max-time 30 https://www.cloudflare.com/ips-v4 -o "$TMP.v4"
curl -fsS --max-time 30 https://www.cloudflare.com/ips-v6 -o "$TMP.v6"
{
  echo "# Rangos de Cloudflare ($(date -u +%F)). Lo escribe zonalibre-cloudflare-ips; no tocar a mano."
  # solo líneas que sean un rango IPv4 o IPv6 (nada de lo que venga en la respuesta pasa tal cual)
  grep -E '^[0-9]{1,3}(\.[0-9]{1,3}){3}/[0-9]{1,2}$' "$TMP.v4" || true
  grep -E '^[0-9a-fA-F:]+/[0-9]{1,3}$' "$TMP.v6" || true
} > "$TMP"
n=$(grep -vc '^#' "$TMP" || true)
if [ "$n" -lt 10 ]; then
  echo "zonalibre-cloudflare-ips: solo $n rangos; no cambio nada" >&2
  exit 1
fi
if [ -f "$DEST" ] && diff -q <(grep -v '^#' "$DEST") <(grep -v '^#' "$TMP") >/dev/null; then
  exit 0
fi
[ -f "$DEST" ] && cp -a "$DEST" "$DEST.anterior"
install -m 644 "$TMP" "$DEST"
if apache2ctl configtest >/dev/null 2>&1; then
  systemctl reload apache2
  echo "zonalibre-cloudflare-ips: $n rangos de Cloudflare; Apache recargado"
else
  echo "zonalibre-cloudflare-ips: la configuración no pasa con la lista nueva; vuelvo a la anterior" >&2
  [ -f "$DEST.anterior" ] && cp -a "$DEST.anterior" "$DEST"
  exit 1
fi
