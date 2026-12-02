#!/bin/bash
# Configura Cloudflare en el servidor sin que los tokens pasen por ningún chat.
# Instalado en /usr/local/sbin/zonalibre-cloudflare. Se ejecuta con sudo:
#
#   sudo zonalibre-cloudflare purga         pide el token de «Cache Purge» y el id de la zona,
#                                           los guarda en /etc/zonalibre/zonalibre.env
#                                           (ZL_CF_TOKEN, ZL_CF_ZONE) y reinicia zonalibre
#   sudo zonalibre-cloudflare certificado   pide el token de «DNS Edit» y pasa la renovación del
#                                           certificado *.zonalibre.org al plugin de Cloudflare
#                                           (solo cuando los nameservers ya son los de Cloudflare)
#   sudo zonalibre-cloudflare estado        dice qué está configurado (sin enseñar los tokens)
set -euo pipefail
ENV=/etc/zonalibre/zonalibre.env
INI=/etc/letsencrypt/cloudflare.ini
CERT=www.zonalibre.org
[ "$(id -u)" = 0 ] || { echo "Ejecútalo con sudo" >&2; exit 1; }

leer_secreto() { # $1 = pregunta
  local v
  read -r -s -p "$1: " v; echo >&2
  v=$(printf '%s' "$v" | tr -d '[:space:]')
  [ -n "$v" ] || { echo "Vacío: no cambio nada" >&2; exit 1; }
  printf '%s' "$v"
}

# comprueba un token contra la API de Cloudflare (sin escribirlo en la línea de órdenes)
verificar() { # $1 = token
  curl -fsS --max-time 20 -H @<(printf 'Authorization: Bearer %s\n' "$1") \
    https://api.cloudflare.com/client/v4/user/tokens/verify | grep -q '"status":"active"'
}

poner_variable() { # $1 = nombre, $2 = valor
  local tmp; tmp=$(mktemp)
  grep -v "^$1=" "$ENV" > "$tmp" || true
  printf '%s=%s\n' "$1" "$2" >> "$tmp"
  install -m 640 -o root -g zonalibre "$tmp" "$ENV"; rm -f "$tmp"
}

case "${1:-}" in
  purga)
    TOKEN=$(leer_secreto "Token de Cloudflare con permiso Zone > Cache Purge (no se ve al pegarlo)")
    read -r -p "Id de la zona zonalibre.org (Zone ID, en la portada de la zona en Cloudflare): " ZONA
    ZONA=$(printf '%s' "$ZONA" | tr -d '[:space:]')
    [[ "$ZONA" =~ ^[0-9a-f]{32}$ ]] || { echo "El Zone ID son 32 caracteres 0-9 a-f" >&2; exit 1; }
    verificar "$TOKEN" || { echo "Cloudflare no da por bueno ese token; no cambio nada" >&2; exit 1; }
    cp -a "$ENV" "$ENV.antes-cloudflare"
    poner_variable ZL_CF_TOKEN "$TOKEN"
    poner_variable ZL_CF_ZONE "$ZONA"
    systemctl restart zonalibre
    sleep 3
    # al arrancar purga el host del panel: así se ve si el token vale para esta zona
    if journalctl -u zonalibre --since "-20 s" --no-pager | grep -q "Cloudflare: purgada la caché"; then
      echo "Hecho: zonalibre ya purga la caché de Cloudflare al publicar."
    else
      echo "Guardado, pero la primera purga no ha salido bien. Mira:"
      echo "  sudo journalctl -u zonalibre --since '-1 min' | grep Cloudflare"
    fi ;;
  certificado)
    if ! dig +short NS zonalibre.org | grep -qi cloudflare; then
      echo "Los nameservers de zonalibre.org aún no son los de Cloudflare: espera a que cambien." >&2; exit 1
    fi
    TOKEN=$(leer_secreto "Token de Cloudflare con permiso Zone > DNS > Edit (no se ve al pegarlo)")
    verificar "$TOKEN" || { echo "Cloudflare no da por bueno ese token; no cambio nada" >&2; exit 1; }
    umask 077
    printf 'dns_cloudflare_api_token = %s\n' "$TOKEN" > "$INI"
    chmod 600 "$INI"
    cp -a /etc/letsencrypt/renewal/$CERT.conf /etc/letsencrypt/renewal/$CERT.conf.antes-cloudflare
    # reconfigure hace una renovación de prueba y solo guarda el cambio si sale bien
    certbot reconfigure --cert-name $CERT --authenticator dns-cloudflare \
      --dns-cloudflare-credentials "$INI" --dns-cloudflare-propagation-seconds 30
    echo "Hecho: *.zonalibre.org se renovará por DNS en Cloudflare." ;;
  estado)
    grep -q '^ZL_CF_TOKEN=.' "$ENV" && echo "Purga: configurada (zona $(grep '^ZL_CF_ZONE=' "$ENV" | cut -d= -f2))" || echo "Purga: sin configurar"
    grep -q '^authenticator = dns-cloudflare' /etc/letsencrypt/renewal/$CERT.conf && echo "Certificado: renueva por Cloudflare" || echo "Certificado: renueva por $(grep '^authenticator' /etc/letsencrypt/renewal/$CERT.conf | cut -d' ' -f3) (Hetzner)"
    echo "Nameservers: $(dig +short NS zonalibre.org | tr '\n' ' ')" ;;
  *)
    sed -n '2,12p' "$0" | sed 's/^# \{0,1\}//'; exit 2 ;;
esac
