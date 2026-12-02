#!/bin/bash
# Mapa para Apache (apache-zonalibre-blogs-nuevos.conf, RewriteMap zl_carpetas): carpeta del blog
# antiguo en www.zonalibre.org/blog/<carpeta>/ -> nombre del blog nuevo, solo cuando no coinciden
# (info_udg -> info-udg, JD -> blog-jd...). Volver a lanzarlo si se importa o renombra un blog
# antiguo. Apache relee el fichero solo cuando cambia.
set -eu
F=/etc/apache2/zonalibre-blogs-antiguos.map
mysql zonalibre -B -N -e "SELECT legacy_dir, name FROM blogs WHERE legacy_dir IS NOT NULL AND legacy_dir <> '' AND legacy_dir <> name ORDER BY legacy_dir" > "$F.tmp"
mv -f "$F.tmp" "$F"
chmod 644 "$F"
echo "$(wc -l < "$F") carpetas con otro nombre en $F"
