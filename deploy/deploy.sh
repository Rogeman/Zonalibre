#!/bin/bash
# Despliega la versión actual (HEAD) en el servidor.
# Compila en claudiobox un binario estático (musl), lo copia al servidor, lo instala
# y reinicia el servicio (zonalibre-instalar, en el servidor). Si no arranca, vuelve al anterior.
# Funciona desde claudiobox (compila aquí mismo) o desde otro equipo (compila en claudiobox por ssh).
set -euo pipefail
cd "$(dirname "$0")/.."
if [ "$(hostname)" = claudiobox ]; then
  BUILD=local; SERVER=${SERVER:-zonalibre-roge}
else
  BUILD=roge@claudiobox.local; SERVER=${SERVER:-zonalibre}
fi
# Ejecuta un comando en la máquina de compilación (aquí mismo o por ssh)
en_build() { if [ "$BUILD" = local ]; then bash -c "$1"; else ssh "$BUILD" "$1"; fi; }
REV=$(git rev-parse --short HEAD)
if [ -n "$(git status --porcelain)" ]; then echo "Hay cambios sin commit; despliego HEAD ($REV) igualmente."; fi

echo "== Compilando $REV en claudiobox"
en_build 'rm -rf ~/build/zonalibre && mkdir -p ~/build/zonalibre'
git archive --format=tar HEAD | en_build 'tar -x -C ~/build/zonalibre && cd ~/build/zonalibre && CC_x86_64_unknown_linux_musl=gcc ~/.cargo/bin/cargo build -q --release --target x86_64-unknown-linux-musl'

echo "== Copiando al servidor"
en_build 'cat ~/build/zonalibre/target/x86_64-unknown-linux-musl/release/zonalibre' | ssh $SERVER 'cat > /tmp/zonalibre.new && chmod 755 /tmp/zonalibre.new && /tmp/zonalibre.new --version'

echo "== Instalando y reiniciando"
ssh $SERVER 'sudo -n /usr/local/sbin/zonalibre-instalar'
echo "== Desplegado $REV"

# Lo que está en producción también tiene que estar en GitHub.
BRANCH=$(git rev-parse --abbrev-ref HEAD)
echo "== Subiendo $BRANCH a GitHub"
git push origin "$BRANCH" || echo "AVISO: no se pudo subir a GitHub; hazlo a mano con: git push origin $BRANCH"
