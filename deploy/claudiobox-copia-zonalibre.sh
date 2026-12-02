#!/bin/bash
# Copia de seguridad de zonalibre.org en claudiobox (usuario roge): ~/bin/copia-zonalibre
# Cron la lanza cada hora; hace la copia una vez al día (a partir de las 4:00, o en cuanto se pueda
# si claudiobox estuvo apagada) y no hace nada más ese día. «--ya» la hace aunque ya esté la de hoy.
#   bd/zonalibre-AAAA-MM-DD.tar.zst   base de datos + configuración (zonalibre-volcado en el servidor)
#   medios/AAAA-MM-DD/                 imágenes subidas, /opt/zonalibre/home, LFS y volcados de Forgejo,
#                                      por rsync incremental; lo que no cambia es un enlace duro al día
#                                      anterior, así que cada día solo ocupa lo nuevo
# Se guardan 7 diarias, 4 semanales y 6 mensuales (la más reciente de cada semana y de cada mes).
# Al acabar avisa al servidor («hecho»): el monitor muestra la última copia y, si pasan más de
# 2 días sin ella, el servidor manda un correo a los administradores (zonalibre-copia-vigilar).
# Instrucciones de restauración: ~/backups/zonalibre/LEEME.txt
set -euo pipefail
B=~/backups/zonalibre
RSYNC=~/bin/rsync
SSH="ssh -i $HOME/.ssh/zonalibre_copias -o BatchMode=yes -o ConnectTimeout=20 -o ServerAliveInterval=30"
SERV=copias@zonalibre.org
HOY=$(date +%F)
# carpeta en el servidor -> nombre dentro de medios/AAAA-MM-DD
MEDIOS=(
    "/var/lib/zonalibre/uploads/ uploads"
    "/opt/zonalibre/home/ home"
    "/var/lib/forgejo/data/lfs/ forgejo-lfs"
    "/var/backups/forgejo/ forgejo-volcados"
)

mkdir -p "$B/bd" "$B/medios" "$B/puntuales"
exec 9>"$B/.cerrojo"
flock -n 9 || exit 0                                  # ya hay una en marcha

# 0. copias puntuales (zonalibre-copia-puntual en el servidor): cada hora se traen y, si llevan
#    más de 10 minutos sin cambiar y el sha256 coincide allí, se borran del servidor.
#    Aquí se guardan 180 días.
if $RSYNC -rlt --chmod=u+rw,go-rwx --exclude='*.parcial' -e "$SSH" "$SERV:/var/backups/zonalibre-puntuales/" "$B/puntuales/"; then
    find "$B/puntuales" -maxdepth 1 -type f -mmin +10 ! -name '.*' | sort | while read -r p; do
        n=$(basename "$p")
        grep -qxF "$n" "$B/puntuales/.borrados" 2>/dev/null && continue
        r=$($SSH $SERV "puntual-borrar $n $(sha256sum < "$p" | cut -d' ' -f1)" </dev/null) || continue
        echo "$n" >> "$B/puntuales/.borrados"
        echo "$(date '+%F %T') puntual $n: $r" >> "$B/copias.log"
    done
    find "$B/puntuales" -maxdepth 1 -type f -mtime +180 ! -name '.*' -delete
fi
if [ "${1:-}" != "--ya" ]; then
    [ -e "$B/bd/zonalibre-$HOY.tar.zst" ] && [ -d "$B/medios/$HOY" ] && exit 0
    # antes de las 4 solo si la última es de hace más de un día (claudiobox estuvo apagada)
    ultima=$(ls -1 "$B/bd" | sed -n 's/^zonalibre-\(.*\)\.tar\.zst$/\1/p' | sort | tail -1)
    if [ "$(date +%H)" -lt 4 ] && [ -n "$ultima" ] && [ ! "$ultima" \< "$(date -d yesterday +%F)" ]; then exit 0; fi
fi

# 1. base de datos y configuración
f="$B/bd/zonalibre-$HOY.tar.zst"
$SSH $SERV volcado > "$f.parcial"
zstd -t -q "$f.parcial"
tar --zstd -tf "$f.parcial" | grep -cx 'zonalibre.sql' >/dev/null   # -c lee todo: con -q tar acaba en SIGPIPE
mv "$f.parcial" "$f"
chmod 600 "$f"

# 2. medios, incremental contra la copia anterior
anterior=$(ls -1 "$B/medios" | grep -E '^[0-9]{4}-[0-9]{2}-[0-9]{2}$' | grep -vx "$HOY" | sort | tail -1 || true)
dest="$B/medios/$HOY.parcial"
mkdir -p "$dest"
for m in "${MEDIOS[@]}"; do
    src=${m% *}; nombre=${m#* }
    ld=(); [ -n "$anterior" ] && [ -d "$B/medios/$anterior/$nombre" ] && ld=(--link-dest="$B/medios/$anterior/$nombre")
    $RSYNC -rlt --chmod=u+rwX,go-rwx --delete --numeric-ids --exclude=/lfs-espejo "${ld[@]}" -e "$SSH" "$SERV:$src" "$dest/$nombre/"
done
rm -rf "$B/medios/$HOY"
mv "$dest" "$B/medios/$HOY"

# 3. rotación: 7 diarias, 4 semanales, 6 mensuales
conservar() {  # lee fechas, escribe las que se quedan
    sort -r | awk '
        { cmd = "date -d " $1 " +\"%G-%V %Y-%m\""; cmd | getline k; close(cmd); split(k, p, " ") }
        n < 7 { keep[$1] = 1 } { n++ }
        !(p[1] in sem) && ns < 4 { sem[p[1]] = 1; ns++; keep[$1] = 1 }
        !(p[2] in mes) && nm < 6 { mes[p[2]] = 1; nm++; keep[$1] = 1 }
        END { for (d in keep) print d }'
}
fechas_bd=$(ls -1 "$B/bd" | sed -n 's/^zonalibre-\([0-9-]*\)\.tar\.zst$/\1/p')
quedan=$(echo "$fechas_bd" | conservar)
for d in $fechas_bd; do echo "$quedan" | grep -qx "$d" || rm -f "$B/bd/zonalibre-$d.tar.zst"; done
fechas_m=$(ls -1 "$B/medios" | grep -E '^[0-9]{4}-[0-9]{2}-[0-9]{2}$' || true)
quedan=$(echo "$fechas_m" | conservar)
for d in $fechas_m; do echo "$quedan" | grep -qx "$d" || rm -rf "${B:?}/medios/$d"; done

# 4. apuntarlo aquí y en el servidor
tam_bd=$(du -h "$f" | cut -f1)
# du cuenta cada enlace duro una vez: lo que sale en la segunda línea es lo nuevo de hoy
if [ -n "$anterior" ]; then tam_m=$(du -sh "$B/medios/$anterior" "$B/medios/$HOY" | tail -1 | cut -f1); else tam_m=$(du -sh "$B/medios/$HOY" | cut -f1); fi
echo "$(date '+%F %T') ok bd $tam_bd, medios $tam_m nuevos" >> "$B/copias.log"
$SSH $SERV "hecho bd=$tam_bd medios-nuevos=$tam_m" </dev/null
