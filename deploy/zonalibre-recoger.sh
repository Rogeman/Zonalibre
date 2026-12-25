#!/bin/bash
# Recoge como root lo que el servicio zonalibre deja en su carpeta, sin fiarse de ella:
#   zonalibre-recoger archivados   blogs archivados desde el panel (ver src/archivar.rs)
#   zonalibre-recoger spam         copias de blogs borrados como spam (ver src/cuarentena.rs)
#
# /var/lib/zonalibre es del usuario zonalibre, que podría cambiar cualquier ruta por un enlace
# simbólico. Por eso todo lo de esa carpeta se lee y se borra COMO zonalibre (runuser), y root solo
# escribe en carpetas suyas de /var/backups, con nombres comprobados.
# Va en /usr/local/sbin/zonalibre-recoger (root:root 755); lo lanzan los cron zonalibre-archivados
# y zonalibre-copias-spam.
set -uo pipefail
export PATH=/usr/sbin:/usr/bin:/sbin:/bin LC_ALL=C
umask 077
cd /
DATOS=/var/lib/zonalibre/copias
PUNTUALES=/var/backups/zonalibre-puntuales
ARCHIVADOS=/var/backups/zonalibre-archivados
ENTRADA=$ARCHIVADOS/.entrada

como() { runuser -u zonalibre -- timeout 1800 "$@"; }
aviso() { logger -t zonalibre-recoger -- "$*"; echo "zonalibre-recoger: $*" >&2; }
bueno() { [[ "$1" =~ ^[A-Za-z0-9][A-Za-z0-9._-]{0,200}$ ]]; }
lista() { como find "$1" -mindepth 1 -maxdepth 1 -type "$2" -printf '%f\n' 2>/dev/null; }

# copia <origen> <destino>: destino en una carpeta de root; falla si no llega entero
copia() {
    local n
    n=$(como stat -c %s -- "$1") && [[ "$n" =~ ^[0-9]+$ ]] || return 1
    como head -c "$((n + 1))" -- "$1" > "$2" && [ "$(stat -c %s -- "$2")" = "$n" ]
}

# suelto <carpeta> <fichero>: a PUNTUALES, y si ha llegado bien se borra el original
suelto() {
    local tmp="$ENTRADA/$2"
    if [ -e "$PUNTUALES/$2" ]; then
        # ya estaba (se copió y no se pudo borrar el original): solo se borra si es el mismo
        if [ "$(como sha256sum < /dev/null -- "$1/$2" | cut -d' ' -f1)" = "$(sha256sum < "$PUNTUALES/$2" | cut -d' ' -f1)" ]; then
            como rm -f -- "$1/$2"
        else aviso "$2 ya existe en $PUNTUALES y es distinto; no se toca"; fi
        return
    fi
    if copia "$1/$2" "$tmp" && mv -T -- "$tmp" "$PUNTUALES/$2"; then como rm -f -- "$1/$2"
    else rm -f -- "$tmp"; aviso "no se ha podido copiar $2"; fi
}

carpeta() { # <carpeta de origen> <blog-fecha>
    local tmp="$ENTRADA/$2" f ok=1 hay=0
    [ -e "$ARCHIVADOS/$2" ] && { aviso "$2 ya existe en $ARCHIVADOS; no se toca"; return; }
    mkdir -- "$tmp" || return
    while IFS= read -r f; do
        bueno "$f" || { aviso "nombre raro en $2"; ok=0; continue; }
        hay=1
        copia "$1/$2/$f" "$tmp/$f" || ok=0
    done < <(lista "$1/$2" f)
    if [ $ok = 1 ] && [ $hay = 1 ] && mv -T -- "$tmp" "$ARCHIVADOS/$2"; then como rm -rf -- "${1:?}/$2"
    else rm -rf -- "$tmp"; aviso "no se ha podido copiar entera la carpeta $2"; fi
}

exec 9> /run/zonalibre-recoger.lock
flock -n 9 || exit 0
install -d -m 700 -o root -g root "$ARCHIVADOS" "$PUNTUALES"
rm -rf -- "$ENTRADA"; mkdir -- "$ENTRADA" || exit 1

case "${1:-}" in
archivados)
    D=$DATOS/archivar
    while IFS= read -r f; do
        [[ "$f" == zonalibre-antes-archivar-*.sql.zst ]] && bueno "$f" && suelto "$D" "$f"
    done < <(lista "$D" f)
    while IFS= read -r d; do
        [[ "$d" == *.parcial ]] && continue
        if bueno "$d"; then carpeta "$D" "$d"; else aviso "carpeta con nombre raro"; fi
    done < <(lista "$D" d)
    ;;
spam)
    D=$DATOS/spam
    while IFS= read -r f; do
        [[ "$f" == zonalibre-spam-*.json ]] && bueno "$f" && suelto "$D" "$f"
    done < <(lista "$D" f)
    ;;
*) echo "Uso: zonalibre-recoger archivados|spam" >&2; exit 2 ;;
esac
exit 0
