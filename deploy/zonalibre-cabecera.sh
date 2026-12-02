#!/bin/bash
# Cabecera aleatoria de www sin PHP. Lo lanza /etc/cron.d/zonalibre-cabecera.
# 1) Copia una imagen al azar sobre randomcabecera.jpg (para quien no tiene JS).
# 2) Escribe cabeceras.js con la lista de img/random_cabeceras/*.jpg y la función
#    zlCab(), que las páginas llaman justo tras la cabecera para poner una al azar
#    en cada carga (sin repetir la anterior). Así funciona aunque la página esté en
#    caché (Cloudflare). Una imagen nueva en la carpeta entra sola en la rotación.
set -eu
R=/opt/zonalibre/produccion/www/html
img=$(find "$R/img/random_cabeceras" -maxdepth 1 -type f -iname '*.jpg' | shuf -n1)
[ -n "$img" ] || exit 0
install -m 644 "$img" "$R/.randomcabecera.tmp" && mv -f "$R/.randomcabecera.tmp" "$R/randomcabecera.jpg"

lista=$(find "$R/img/random_cabeceras" -maxdepth 1 -type f -iname '*.jpg' -printf '%f\n' \
  | grep -E '^[A-Za-z0-9._-]+$' | sort | sed 's/.*/"&"/' | paste -sd, -)
js="window.zlCabs=[$lista];
window.zlCab=function(){try{var l=window.zlCabs,u=null,a,i,im;if(!l||!l.length)return;
try{u=sessionStorage.getItem('zlcab')}catch(e){}
do{a=l[Math.floor(Math.random()*l.length)]}while(a===u&&l.length>1);
try{sessionStorage.setItem('zlcab',a)}catch(e){}
im=document.querySelectorAll('img[src\$=\"randomcabecera.jpg\"]');
for(i=0;i<im.length;i++)im[i].src='https://www.zonalibre.org/img/random_cabeceras/'+a}catch(e){}};"
if [ "$js" != "$(cat "$R/cabeceras.js" 2>/dev/null)" ]; then
  printf '%s' "$js" > "$R/.cabeceras.tmp" && chmod 644 "$R/.cabeceras.tmp" && mv -f "$R/.cabeceras.tmp" "$R/cabeceras.js"
fi
