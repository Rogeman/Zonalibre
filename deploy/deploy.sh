#!/bin/bash
# Despliega la versión actual (HEAD) en el servidor.
# Compila en claudiobox un binario estático (musl), lo copia al servidor pasando
# por este equipo, lo instala y reinicia el servicio. Si no arranca, vuelve al anterior.
set -euo pipefail
cd "$(dirname "$0")/.."
BUILD=roge@claudiobox.local
SERVER=zonalibre
REV=$(git rev-parse --short HEAD)
if [ -n "$(git status --porcelain)" ]; then echo "Hay cambios sin commit; despliego HEAD ($REV) igualmente."; fi

echo "== Compilando $REV en claudiobox"
ssh $BUILD 'rm -rf ~/build/zonalibre && mkdir -p ~/build/zonalibre'
git archive --format=tar HEAD | ssh $BUILD 'tar -x -C ~/build/zonalibre && cd ~/build/zonalibre && CC_x86_64_unknown_linux_musl=gcc ~/.cargo/bin/cargo build -q --release --target x86_64-unknown-linux-musl'

echo "== Copiando al servidor"
ssh $BUILD 'cat ~/build/zonalibre/target/x86_64-unknown-linux-musl/release/zonalibre' | ssh $SERVER 'cat > /tmp/zonalibre.new && chmod 755 /tmp/zonalibre.new && /tmp/zonalibre.new --version'

echo "== Instalando y reiniciando"
ssh $SERVER 'set -e
sudo cp -a /usr/local/bin/zonalibre /usr/local/bin/zonalibre.anterior
sudo install -m 755 -o root -g root /tmp/zonalibre.new /usr/local/bin/zonalibre && rm -f /tmp/zonalibre.new
sudo systemctl restart zonalibre
# hasta 3 minutos: las migraciones (índices sobre tablas grandes) corren antes de que escuche
for i in $(seq 1 360); do
  curl -s -o /dev/null -H "Host: panel.zonalibre.org" http://127.0.0.1:8080/entrar && break; sleep 0.5
done
if ! curl -sf -o /dev/null -H "Host: panel.zonalibre.org" http://127.0.0.1:8080/entrar; then
  echo "¡No arranca! Volviendo a la versión anterior"
  sudo install -m 755 /usr/local/bin/zonalibre.anterior /usr/local/bin/zonalibre
  sudo systemctl restart zonalibre
  sudo journalctl -u zonalibre -n 20 --no-pager
  exit 1
fi
echo "OK: $(systemctl is-active zonalibre)"'
echo "== Desplegado $REV"

# Lo que está en producción también tiene que estar en GitHub.
BRANCH=$(git rev-parse --abbrev-ref HEAD)
echo "== Subiendo $BRANCH a GitHub"
git push origin "$BRANCH" || echo "AVISO: no se pudo subir a GitHub; hazlo a mano con: git push origin $BRANCH"
