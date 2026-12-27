#!/bin/bash
# Prueba de punta a punta. Requiere el servidor de desarrollo arrancado con datos vacíos:
#   rm -rf data && cargo run -- serve
# y en otra terminal:  tests/e2e.sh
cd "$(dirname "$0")/.."
S=$(mktemp -d)
P=http://panel.localhost:8080
R="--resolve panel.localhost:8080:127.0.0.1 --resolve prueba.localhost:8080:127.0.0.1"
J1=$S/c1.txt; J2=$S/c2.txt; rm -f $J1 $J2
pass=0; fail=0
ok(){ if eval "$2"; then echo "OK   $1"; pass=$((pass+1)); else echo "FALLO $1"; fail=$((fail+1)); fi; }
csrf(){ curl -s $R -b $1 "$P/" | grep -o 'name="csrf" value="[^"]*"' | head -1 | sed 's/.*value="//;s/"//'; }
code(){ curl -s $R -o /dev/null -w "%{http_code}" "$@"; }
# el monitor se sirve de una copia que se calcula cada 5 minutos: «Recalcular ahora» antes de mirarlo
recalc(){ curl -s $R -b $J1 -o /dev/null -X POST $P/admin/monitor/recalcular -d csrf=$(csrf $J1); }

# prueba de trabajo del antispam (comentarios, registro, recuperar)
pow(){ python3 -c "import hashlib,sys
t=sys.argv[1]; n=0
while int.from_bytes(hashlib.sha256(f'{t}:{n}'.encode()).digest()[:4],'big')>>(32-18): n+=1
print(n)" "$1"; }
ftok(){ curl -s $R "$P/$1" | grep -o 'name="token" value="[^"]*"' | sed 's/.*value="//;s/"//'; }
O="Origin: http://panel.localhost:8080"
# 1. registro (primer usuario = admin), con el antispam de los comentarios
RT1=$(ftok registro); RT2=$(ftok registro); RT3=$(ftok registro); RTANA=$(ftok registro); QT1=$(ftok recuperar); QT2=$(ftok recuperar)
ok "registro con token" '[ -n "$RT1" ] && [ "$RT1" != "$RT2" ]'
ok "registro sin token no entra" 'curl -s $R -X POST $P/registro -H "$O" -d usuario=bot1 -d nombre=Bot -d email=bot1@example.com -d password=unacontrasenalarga | grep -q "no es válido"'
ok "registro demasiado deprisa no entra" 'curl -s $R -X POST $P/registro -H "$O" -d token=$RT3 -d pow=0 -d usuario=bot2 -d nombre=Bot -d email=bot2@example.com -d password=unacontrasenalarga | grep -q "deprisa"'
ok "registro: trampa" '[ "$(code -X POST $P/registro -H "$O" -d sitio=x -d usuario=bot3 -d nombre=Bot -d email=bot3@example.com -d password=unacontrasenalarga)" = 429 ]'
W1R=$(pow $RT1); WANA=$(pow $RTANA); WQ1=$(pow $QT1); sleep 5
ok "registro sin prueba de trabajo no entra" 'curl -s $R -X POST $P/registro -H "$O" -d token=$RT2 -d pow=0 -d usuario=bot4 -d nombre=Bot -d email=bot4@example.com -d password=unacontrasenalarga | grep -q "preparar el envío"'
ok "token de recuperar no vale para registrarse" 'curl -s $R -X POST $P/registro -H "$O" -d token=$QT2 -d pow=$(pow $QT2) -d usuario=bot5 -d nombre=Bot -d email=bot5@example.com -d password=unacontrasenalarga | grep -q "no es válido"'
c=$(code -c $J1 -b $J1 -X POST $P/registro -H "$O" -d token=$RT1 -d pow=$W1R -d usuario=roge -d nombre="Roge" -d email=roge@example.com -d password=unacontrasenalarga)
ok "registro redirige" '[ "$c" = 303 ]'
ok "token de registro repetido no entra" 'curl -s $R -X POST $P/registro -H "$O" -d token=$RT1 -d pow=$W1R -d usuario=bot6 -d nombre=Bot -d email=bot6@example.com -d password=unacontrasenalarga | grep -q "ya se envió"'
ok "ningún bot quedó registrado" 'u=$(curl -s $R -b $J1 $P/admin/usuarios); echo "$u" | grep -q "roge@example.com" && ! echo "$u" | grep -q "bot[0-9]@example.com"'
ok "panel pide confirmar email" 'curl -s $R -b $J1 $P/ | grep -q "Confirma tu email"'
# 2. verificación por el enlace del log de correo
link=$(grep -o "$P/verificar?t=[a-f0-9]*" data/correo-saliente.log | tail -1)
ok "email de verificación generado" '[ -n "$link" ]'
code $R -b $J1 "$link" >/dev/null
ok "email verificado" '! curl -s $R -b $J1 $P/ | grep -q "Confirma tu email"'
T=$(csrf $J1)
# 3. crear blog
ok "sin CSRF -> 400" '[ "$(code -b $J1 -X POST $P/blogs/nuevo -d csrf=malo -d nombre=prueba -d titulo=x)" = 400 ]'
ok "Origin ajeno -> 403" '[ "$(code -b $J1 -H "Origin: http://evil.localhost:8080" -X POST $P/blogs/nuevo -d csrf=$T -d nombre=prueba -d titulo=x)" = 403 ]'
ok "nombre reservado rechazado" 'curl -s $R -b $J1 -X POST $P/blogs/nuevo -d csrf=$T -d nombre=www -d titulo=x | grep -q "reservado"'
c=$(code -b $J1 -X POST $P/blogs/nuevo -d csrf=$T -d nombre=prueba --data-urlencode "titulo=Blog de prueba" -d descripcion=lema)
ok "blog creado" '[ "$c" = 303 ]'
ok "scroll continuo activado por defecto en un blog nuevo" 'curl -s $R -b $J1 $P/b/prueba/aspecto | grep -q "name=\"scroll_continuo\" checked"'
ok "portada estática generada" 'curl -s $R http://prueba.localhost:8080/ | grep -q "Blog de prueba"'
# 4. post en markdown con intento de XSS
body=$'Hola **mundo**\n\n<script>alert(1)</script><img src=x onerror=alert(2)>\n\n[malo](javascript:alert(3))'
loc=$(curl -s $R -b $J1 -o /dev/null -w "%{redirect_url}" -X POST $P/b/prueba/post/nuevo -d csrf=$T --data-urlencode "titulo=¡Primera entrada, señores!" -d formato=markdown --data-urlencode "texto=$body" -d comentarios=on -d accion=publicar)
ok "post publicado" 'echo "$loc" | grep -q "ok=publicado"'
PID=$(echo "$loc" | grep -o 'post/[0-9]*' | cut -d/ -f2)
url=$(curl -s $R http://prueba.localhost:8080/ | grep -o 'href="/[0-9]\{4\}/[0-9]\{2\}/[^"]*\.html"' | head -1 | sed 's/href="//;s/"//')
ok "URL bonita /AAAA/MM/slug.html" 'echo "$url" | grep -q "/primera-entrada-senores.html"'
# 4b. compartir en X (intención web, sin API): aviso al publicar, enlace en la lista y ajuste por blog
XURL="https://x.com/intent/post?text=%C2%A1Primera%20entrada%2C%20se%C3%B1ores%21&amp;url=http%3A%2F%2Fprueba.localhost%3A8080${url//\//%2F}"
ok "al publicar: aviso con «Compartir en X» y la URL bien codificada" 'e=$(curl -s $R -b $J1 "$P/b/prueba/post/$PID?ok=publicado"); echo "$e" | grep -q "id=\"boton-compartir-x\" href=\"$XURL\" target=\"_blank\" rel=\"noopener\""'
ok "sin acabar de publicar: sin aviso, pero con el enlace pequeño" 'e=$(curl -s $R -b $J1 "$P/b/prueba/post/$PID"); ! echo "$e" | grep -q "boton-compartir-x" && echo "$e" | grep -q "class=\"compartir-x\" href=\"$XURL\""'
ok "lista de entradas: enlace «Compartir en X» de la publicada" 'curl -s $R -b $J1 $P/b/prueba | grep -q "href=\"$XURL\""'
ok "twitter:card summary_large_image en la entrada" 'curl -s $R http://prueba.localhost:8080$url | grep -q "<meta name=\"twitter:card\" content=\"summary_large_image\">"'
loc2=$(curl -s $R -b $J1 -o /dev/null -w "%{redirect_url}" -X POST $P/b/prueba/post/nuevo -d csrf=$T -d titulo="Borrador para X" -d formato=markdown -d texto=x -d accion=borrador)
BID=$(echo "$loc2" | grep -o 'post/[0-9]*' | cut -d/ -f2)
ok "borrador: ni aviso ni enlace de X" '! curl -s $R -b $J1 "$P/b/prueba/post/$BID?ok=publicado" | grep -q "x.com/intent" && ! curl -s $R -b $J1 $P/b/prueba | grep -q "Borrador%20para%20X"'
curl -s $R -b $J1 -o /dev/null -X POST $P/b/prueba/post/$BID/borrar -d csrf=$T
ok "ajuste «Ofrecer compartir en X» activado por defecto" 'curl -s $R -b $J1 $P/b/prueba/ajustes | grep -q "name=\"compartir_x\" checked"'
code -b $J1 -X POST $P/b/prueba/ajustes -d csrf=$T --data-urlencode "titulo=Blog de prueba" -d descripcion=lema -d comentarios=on -d moderar=1 -d dias=0 >/dev/null
ok "con el ajuste apagado no sale el aviso (el enlace pequeño sí)" 'e=$(curl -s $R -b $J1 "$P/b/prueba/post/$PID?ok=publicado"); ! echo "$e" | grep -q "boton-compartir-x" && echo "$e" | grep -q "class=\"compartir-x\""'
code -b $J1 -X POST $P/b/prueba/ajustes -d csrf=$T --data-urlencode "titulo=Blog de prueba" -d descripcion=lema -d comentarios=on -d moderar=1 -d dias=0 -d compartir_x=on >/dev/null
ok "ajuste vuelto a activar" 'curl -s $R -b $J1 "$P/b/prueba/post/$PID?ok=publicado" | grep -q "boton-compartir-x"'
# 4c. la barra de pestañas del blog es la misma en todas las páginas (una sola copia: pestanas.html)
pestanas(){ curl -s $R "$@" | sed -n '/class="subnav pestanas-blog"/,/<\/nav>/p' | grep -o 'href="[^"]*">[^<(]*' | sed 's/ *$//' | tr '\n' '|'; }
ESPERADO='href="/b/prueba">Entradas|href="/b/prueba/comentarios">Comentarios|href="/b/prueba/imagenes">Imágenes|href="/b/prueba/estadisticas">Estadísticas|href="/b/prueba/aspecto">Aspecto|href="/b/prueba/historial">Historial|href="/b/prueba/ajustes">Ajustes|href="/b/prueba/importar">Importar|href="/b/prueba/agentes">🤖 Conecta tu IA|'
for pg in "" /comentarios /imagenes /estadisticas /aspecto /historial /plantillas /ajustes /importar /importar/facebook /agentes /post/nuevo /post/$PID; do
  ok "pestañas en /b/prueba$pg: mismo orden" '[ "$(pestanas -b $J1 $P/b/prueba$pg)" = "$ESPERADO" ]'
  case $pg in /post/*) ;; *) ok "pestañas en /b/prueba$pg: «Ver el blog ↗» y una sola activa" 'h=$(curl -s $R -b $J1 $P/b/prueba$pg); echo "$h" | grep -q "href=\"http://prueba.localhost:8080/\" target=\"_blank\" rel=\"noopener\">Ver el blog ↗" && [ "$(echo "$h" | sed -n "/pestanas-blog/,/<\/nav>/p" | grep -c "class=\"activo\"")" -le 1 ]' ;; esac
done
ok "pestañas: la de la página actual va marcada" 'curl -s $R -b $J1 $P/b/prueba/comentarios | grep -q "<a class=\"activo\" href=\"/b/prueba/comentarios\">Comentarios</a>"'
page=$(curl -s $R http://prueba.localhost:8080$url)
ok "página del post tiene el texto" 'echo "$page" | grep -q "<strong>mundo</strong>"'
ok "sin <script> (salvo los del panel: editar.js...)" '! echo "$page" | grep -o "<script[^>]*>" | grep -vq "^<script src=\"$P/static/[a-z-]*\.js?v=[0-9a-f]*\""'
ok "sin onerror" '! echo "$page" | grep -q "onerror"'
ok "sin javascript:" '! echo "$page" | grep -q "javascript:"'
ok "enlace para comentar en el panel" 'echo "$page" | grep -q "href=\"$P/comentar/$PID\"" && ! echo "$page" | grep -q "<form"'
ok "feed atom" 'curl -s $R http://prueba.localhost:8080/feed.xml | grep -q "<entry>"'
# los feeds de siempre y las direcciones de Movable Type: contenido actual, tipo correcto y hub WebSub
F=http://prueba.localhost:8080
for f in feed.xml atom.xml index.xml index.rdf; do
  ok "feed $f: entrada nueva y hub" 'c=$(curl -s $R $F/'$f'); echo "$c" | grep -q "$F/[0-9]\{4\}/[0-9]\{2\}/primera-entrada-senores.html" && echo "$c" | grep -q "rel=\"hub\" href=\"https\?://"'
done
ok "feeds Atom: application/atom+xml" '[ "$(curl -s $R -o /dev/null -w "%{content_type}" $F/feed.xml)" = "application/atom+xml; charset=utf-8" ] && [ "$(curl -s $R -o /dev/null -w "%{content_type}" $F/atom.xml)" = "application/atom+xml; charset=utf-8" ]'
ok "feeds RSS: application/rss+xml" '[ "$(curl -s $R -o /dev/null -w "%{content_type}" $F/index.xml)" = "application/rss+xml; charset=utf-8" ] && [ "$(curl -s $R -o /dev/null -w "%{content_type}" $F/index.rdf)" = "application/rss+xml; charset=utf-8" ]'
ok "index.xml es RSS 2.0 e index.rdf RSS 1.0" 'curl -s $R $F/index.xml | grep -q "<rss version=\"2.0\"" && curl -s $R $F/index.rdf | grep -q "<rdf:RDF"'
ok "feeds sin emails ni Movable Type" '! curl -s $R $F/feed.xml $F/atom.xml $F/index.xml $F/index.rdf | grep -qi "@\|movable type"'
# si el servidor avisa a un hub de pruebas (ZL_WEBSUB_HUB + ZL_WEBSUB_AVISAR=1), lo que recibió está en $HUBLOG
[ -z "$HUBLOG" ] || ok "aviso al hub WebSub: solo hub.mode y la URL del feed" 'sleep 1; grep -qx "hub.mode=publish&hub.url=http%3A%2F%2Fprueba.localhost%3A8080%2Ffeed.xml" $HUBLOG && ! grep -vq "^hub.mode=publish&hub.url=http%3A%2F%2Fprueba.localhost%3A8080%2F[a-z]*.\(xml\|rdf\)$" $HUBLOG'
ok "archivo" 'curl -s $R http://prueba.localhost:8080/archivo/ | grep -q "Primera entrada"'
ok "404 propio" '[ "$(code http://prueba.localhost:8080/no-existe.html)" = 404 ]'
ok "path traversal bloqueado" '[ "$(code --path-as-is http://prueba.localhost:8080/../../Cargo.toml)" != 200 ]'
# 5. comentario (el blog está en «Revisar todos antes de publicar»), con token firmado y prueba de trabajo
tok(){ curl -s $R "$P/comentar/$PID" | grep -o 'name="token" value="[^"]*"' | sed 's/.*value="//;s/"//'; }
T1=$(tok); T2=$(tok); T3=$(tok)
ok "formulario de comentar con token" '[ -n "$T1" ] && [ "$T1" != "$T2" ]'
ok "sin token no entra" 'curl -s $R -X POST "$P/comentar/$PID" -H "$O" -d nombre=x -d texto=y | grep -q "no es válido"'
ok "demasiado deprisa no entra" 'curl -s $R -X POST "$P/comentar/$PID" -H "$O" -d token=$T3 -d pow=0 -d nombre=x -d texto=y | grep -q "deprisa"'
W1=$(pow $T1); sleep 5
ok "sin prueba de trabajo no entra" 'curl -s $R -X POST "$P/comentar/$PID" -H "$O" -d token=$T2 -d pow=0 -d nombre=x -d texto=y | grep -q "preparar el envío"'
ok "campo web sin type=url (el móvil no exige https://)" 'f=$(curl -s $R "$P/comentar/$PID"); echo "$f" | grep -q "name=\"web\" type=\"text\" inputmode=\"url\"" && ! echo "$f" | grep -q "type=\"url\""'
c=$(curl -s $R -X POST "$P/comentar/$PID" -H "$O" -d token=$T1 -d pow=$W1 -d nombre=Lector -d email=l@example.com -d "web= roge.zonalibre.org " --data-urlencode "texto=<b>Gran</b> post" )
ok "comentario queda pendiente" 'echo "$c" | grep -q "cuando lo revise"'
ok "web sin esquema se guarda con https://" 'curl -s $R -b $J1 $P/b/prueba/comentarios | grep -q "l@example.com · https://roge.zonalibre.org · "'
ok "token repetido no entra" 'curl -s $R -X POST "$P/comentar/$PID" -H "$O" -d token=$T1 -d pow=$W1 -d nombre=Lector -d texto=otra | grep -q "ya se envió"'
ok "comentario de bot (trampa) no se guarda" '[ "$(code -X POST "$P/comentar/$PID" -d nombre=bot -d texto=spam -d sitio=x)" = 303 ]'
ok "comentario desde otro origen -> 403" '[ "$(code -X POST "$P/comentar/$PID" -H "Origin: http://prueba.localhost:8080" -d nombre=x -d texto=y)" = 403 ]'
ok "formulario viejo de MT -> 410" '[ "$(code -X POST "$P/mt-comments.cgi" -d entry_id=$((10000000+PID)) -d author=x -d text=y)" = 410 ]'
recalc
ok "el monitor cuenta los rechazos" 'curl -s $R -b $J1 $P/admin/monitor | grep -A1 "frenados por el antispam" | grep -q "<b>[1-9]"'
ok "pendiente no se ve en el blog" '! curl -s $R http://prueba.localhost:8080$url | grep -q "Gran"'
ok "el pendiente no cuenta junto a la fecha" '! curl -s $R http://prueba.localhost:8080$url | grep -q "comentarios-n"'
ok "archivo: fecha completa y el pendiente no cuenta" 'a=$(curl -s $R http://prueba.localhost:8080/archivo/); echo "$a" | grep -q "<time>[0-9]\{1,2\} [a-z]\{3\} [0-9]\{4\}</time></span>"'
CID=$(curl -s $R -b $J1 $P/b/prueba/comentarios | grep -o 'comentarios/[0-9]*/aprobar' | head -1 | cut -d/ -f2)
ok "solo 1 pendiente (el bot no entró)" '[ "$(curl -s $R -b $J1 $P/b/prueba/comentarios | grep -c "comentarios/[0-9]*/aprobar")" = 1 ]'
code -b $J1 -X POST $P/b/prueba/comentarios/$CID/aprobar -d csrf=$T >/dev/null
page=$(curl -s $R http://prueba.localhost:8080$url)
ok "comentario aprobado aparece, escapado" 'echo "$page" | grep -q "&lt;b&gt;Gran&lt;/b&gt; post"'
ok "contador de comentarios en portada" 'curl -s $R http://prueba.localhost:8080/ | grep -q "1 comentario<"'
ok "comentarios junto a la fecha en la entrada, con enlace a #comentarios" 'echo "$page" | grep -q "<p class=\"fecha\"><time datetime=\"[0-9]\{4\}-[0-9]\{2\}-[0-9]\{2\}\" title=\"[0-9]\{1,2\} de [a-z]* de [0-9]\{4\}\">[0-9]\{2\}/[0-9]\{2\}/[0-9]\{4\}</time>[^<]*<span class=\"comentarios-n\"> · <a href=\"#comentarios\">1 comentario</a></span>"'
ok "comentarios en las tarjetas de la portada, con enlace a la entrada" 'u=$(curl -s $R -b $J1 -X POST $P/b/prueba/aspecto/vista -d csrf=$T -d tema=clasico -d listado=resumen | grep -o "/b/prueba/borrador/[a-f0-9]*/vista/") && curl -s $R -b $J1 "$P$u" | grep -q "<p class=\"fecha\"><time datetime=\"[0-9]\{4\}-[0-9]\{2\}-[0-9]\{2\}\" title=\"[0-9]\{1,2\} de [a-z]* de [0-9]\{4\}\">[0-9]\{2\}/[0-9]\{2\}/[0-9]\{4\}</time>[^<]*<span class=\"comentarios-n\"> · <a href=\"$url#comentarios\">1 comentario</a></span></p>"'
ok "archivo: fecha y número de comentarios" 'curl -s $R http://prueba.localhost:8080/archivo/ | grep -q "<time>[0-9]\{1,2\} [a-z]\{3\} [0-9]\{4\}</time> · 1 comentario</span>"'
# 5b. las tres opciones de publicación. Cada comentario sale de una IP de loopback distinta
# (127.0.0.x, en Linux todas valen; en macOS: sudo ifconfig lo0 alias 127.0.0.x) para no chocar con
# el límite de 5 por IP y para que cuente como persona nueva; «Lector» (l@example.com) ya es conocido.
ok "ajustes: tres opciones de comentarios y la elegida marcada" 'a=$(curl -s $R -b $J1 $P/b/prueba/ajustes); echo "$a" | grep -q "value=\"1\" checked> Revisar todos antes de publicar" && echo "$a" | grep -q "value=\"0\" > Publicar directamente los que no sean spam" && echo "$a" | grep -q "value=\"2\" > Revisar solo los de personas nuevas o con enlaces"'
ok "revisar todos: el formulario avisa de que se revisa" 'curl -s $R "$P/comentar/$PID" | grep -q "Tu comentario se revisará antes de publicarse."'
# comentar <ip> <campos de curl...>: pide el formulario y lo envía desde esa IP
comentar(){ local ip=$1; shift; local t; t=$(curl -s $R --interface $ip "$P/comentar/$PID" | grep -o 'name="token" value="[^"]*"' | sed 's/.*value="//;s/"//'); local w; w=$(pow $t); sleep 5; curl -s $R --interface $ip -o /dev/null -w "%{http_code} %{redirect_url}" -X POST "$P/comentar/$PID" -H "$O" -d token=$t -d pow=$w "$@"; }
pendientes(){ curl -s $R -b $J1 "$P/b/prueba/comentarios" | grep -c "comentarios/[0-9]*/aprobar"; }
enspam(){ curl -s $R -b $J1 "$P/b/prueba/comentarios?estado=spam"; }
entrada(){ curl -s $R http://prueba.localhost:8080$url; }
r=$(comentar 127.0.0.11 -d nombre=Lector -d email=l@example.com --data-urlencode "texto=MODO-TODOS sin enlaces")
ok "revisar todos: hasta el de alguien conocido queda pendiente" '[[ "$r" == 200* ]] && [ "$(pendientes)" = 1 ] && ! entrada | grep -q "MODO-TODOS"'
r=$(comentar 127.0.0.12 -d nombre=Delmar -d web=https://realmoneyonlinecasinocanada.com/sports-betting.html --data-urlencode "texto=What's up, I check your blogs on a regular basis. Keep it up! SPAM-TODOS")
ok "revisar todos: el spam va a Spam, no a Pendientes" '[[ "$r" == 200* ]] && [ "$(pendientes)" = 1 ] && enspam | grep -q "SPAM-TODOS"'
# publicar directamente (lo que tienen ahora todos los blogs)
code -b $J1 -X POST $P/b/prueba/ajustes -d csrf=$T --data-urlencode "titulo=Blog de prueba" -d descripcion=lema -d comentarios=on -d moderar=0 -d dias=0 -d compartir_x=on >/dev/null
ok "publicar directamente: guardado y el formulario lo dice" 'curl -s $R -b $J1 $P/b/prueba/ajustes | grep -q "value=\"0\" checked> Publicar directamente" && curl -s $R "$P/comentar/$PID" | grep -q "Tu comentario se publicará al momento."'
r=$(comentar 127.0.0.13 -d nombre=Marta -d email=marta@example.com --data-urlencode "texto=MODO-DIRECTO ¡Qué buena entrada! Mira esto: https://elpais.com/cultura")
ok "publicar directamente: alguien nuevo se publica al momento (vuelve a la entrada) y cuenta junto a la fecha y en portada" '[[ "$r" == "303 "*"#comentarios" ]] && e=$(entrada) && echo "$e" | grep -q "MODO-DIRECTO" && echo "$e" | grep -q "<a href=\"#comentarios\">2 comentarios</a>" && curl -s $R http://prueba.localhost:8080/ | grep -q "2 comentarios<"'
r=$(comentar 127.0.0.14 -d nombre=Pedro --data-urlencode "texto=MODO-DUDOSO Os dejo dos enlaces: https://elpais.com/a y https://elmundo.es/b")
ok "publicar directamente: lo dudoso (nuevo con varios enlaces) va a Pendientes" '[[ "$r" == 200* ]] && [ "$(pendientes)" = 2 ] && ! entrada | grep -q "MODO-DUDOSO"'
r=$(comentar 127.0.0.15 -d nombre=Samara -d web=https://linktr.ee/auroravpn --data-urlencode "texto=This is very interesting, You are a very skilled blogger. I have joined your feed. SPAM-DIRECTO")
r2=$(comentar 127.0.0.16 -d nombre="cheap viagra" --data-urlencode "texto=Hola, muy bueno SPAM-DIRECTO-2")
r3=$(comentar 127.0.0.17 -d nombre=JamesPUp --data-urlencode "texto=https://moipozvonochnik.ru/news/1xbet_promokod_bonus__4.html")
ok "publicar directamente: el spam no se publica, va a Spam" '[[ "$r$r2$r3" == 200*200*200* ]] && ! entrada | grep -q "SPAM-DIRECTO\|1xbet\|viagra" && s=$(enspam) && echo "$s" | grep -q "SPAM-DIRECTO<" && echo "$s" | grep -q "SPAM-DIRECTO-2" && echo "$s" | grep -q "1xbet" && [ "$(pendientes)" = 2 ]'
# revisar solo los de personas nuevas o con enlaces
code -b $J1 -X POST $P/b/prueba/ajustes -d csrf=$T --data-urlencode "titulo=Blog de prueba" -d descripcion=lema -d comentarios=on -d moderar=2 -d dias=0 -d compartir_x=on >/dev/null
ok "revisar nuevos o con enlaces: guardado y el formulario lo dice" 'curl -s $R -b $J1 $P/b/prueba/ajustes | grep -q "value=\"2\" checked> Revisar solo" && curl -s $R "$P/comentar/$PID" | grep -q "Si es tu primer comentario aquí o lleva enlaces"'
r=$(comentar 127.0.0.18 -d nombre=Lector -d email=l@example.com --data-urlencode "texto=MODO-NUEVOS conocido y sin enlaces")
ok "revisar nuevos o con enlaces: alguien conocido sin enlaces se publica" '[[ "$r" == "303 "* ]] && entrada | grep -q "MODO-NUEVOS"'
r=$(comentar 127.0.0.19 -d nombre=Lector -d email=l@example.com --data-urlencode "texto=MODO-NUEVOS-ENLACE mira https://elpais.com/x")
ok "revisar nuevos o con enlaces: un conocido con un enlace queda pendiente" '[[ "$r" == 200* ]] && [ "$(pendientes)" = 3 ] && ! entrada | grep -q "MODO-NUEVOS-ENLACE"'
r=$(comentar 127.0.0.20 -d nombre=Rosa --data-urlencode "texto=MODO-NUEVOS-PERSONA primera vez que comento, sin enlaces")
ok "revisar nuevos o con enlaces: alguien nuevo sin enlaces queda pendiente" '[[ "$r" == 200* ]] && [ "$(pendientes)" = 4 ] && ! entrada | grep -q "MODO-NUEVOS-PERSONA"'
r=$(comentar 127.0.0.21 -d nombre=Olen -d web=https://best-slots-ever.com/slots-games-odds.html --data-urlencode "texto=fantastic put up, very informative. SPAM-NUEVOS")
ok "revisar nuevos o con enlaces: el spam va a Spam" '[[ "$r" == 200* ]] && [ "$(pendientes)" = 4 ] && enspam | grep -q "SPAM-NUEVOS"'
# comentar desde la propia página del blog (comentar.js): token y envío en JSON, con CORS solo para el blog
OB="Origin: http://prueba.localhost:8080"
ok "desde el blog: token con CORS para el blog y 403 para otro Origin" 'curl -s $R -i --interface 127.0.0.22 "$P/comentar/$PID/token" -H "$OB" | grep -qi "^access-control-allow-origin: http://prueba.localhost:8080" && [ "$(code --interface 127.0.0.22 "$P/comentar/$PID/token" -H "Origin: http://malo.example")" = 403 ]'
TA=$(curl -s $R --interface 127.0.0.22 "$P/comentar/$PID/token" -H "$OB" | sed 's/.*"token":"\([^"]*\)".*/\1/'); WA=$(pow $TA); sleep 5
ok "desde el blog: otro Origin no puede enviar" '[ "$(code --interface 127.0.0.22 -X POST "$P/comentar/$PID" -H "Origin: http://malo.example" -d ajax=1 -d token=$TA -d pow=$WA -d nombre=x -d texto=y)" = 403 ]'
ra=$(curl -s $R --interface 127.0.0.22 -X POST "$P/comentar/$PID" -H "$OB" -d ajax=1 -d token=$TA -d pow=$WA -d nombre=Lector -d email=l@example.com --data-urlencode "texto=DESDE-EL-BLOG <b>hola</b>")
ok "desde el blog: un conocido se publica y vuelve en JSON, escapado" 'echo "$ra" | grep -q "\"estado\":\"publicado\"" && echo "$ra" | grep -q "DESDE-EL-BLOG &lt;b&gt;hola&lt;/b&gt;" && entrada | grep -q "DESDE-EL-BLOG" && [ "$(pendientes)" = 4 ]'
ok "desde el blog: el mismo token otra vez da error y uno nuevo" 'r=$(curl -s $R --interface 127.0.0.22 -X POST "$P/comentar/$PID" -H "$OB" -d ajax=1 -d token=$TA -d pow=$WA -d nombre=Lector -d texto=otra); echo "$r" | grep -q "ya se envió" && echo "$r" | grep -q "\"token\":"'
ok "editar.js lleva el formulario de comentar" 'curl -s $R "$P/static/editar.js" | grep -q "/comentar/\" + id + \"/token"'
ok "los pendientes no se publican solos al cambiar de opción" 'curl -s $R -b $J1 $P/b/prueba/comentarios | grep -q "MODO-TODOS" && ! entrada | grep -q "MODO-TODOS"'
# Mis blogs: columna «Comentarios» con «N por moderar» (4 esperando; el spam no cuenta) y enlace a Comentarios → Pendientes
h=$(curl -s $R -b $J1 $P/)
ok "Mis blogs: columna Comentarios con «por moderar» y el enlace" 'echo "$h" | grep -q "<th class=\"col-pend\">Comentarios</th>" && echo "$h" | grep -q "<a class=\"pend\" href=\"/b/prueba/comentarios?estado=pending\" title=\"4 comentarios esperando revisión\">4 por moderar</a>"'
ok "Mis blogs: la dirección también bajo el título (para el móvil)" 'echo "$h" | grep -q "<a class=\"dir-movil\" href=\"http://prueba.localhost:8080/\""'
ok "barra: total de pendientes junto a «Mis blogs»" 'echo "$h" | grep -q "Mis blogs <span class=\"pend-total\" title=\"4 comentarios esperando revisión\">4</span></a>"'
ok "pestaña Comentarios y subpestaña Pendientes con el número" 'c=$(curl -s $R -b $J1 $P/b/prueba/comentarios); echo "$c" | grep -q "Comentarios (4)</a>" && echo "$c" | grep -q "Pendientes <span class=\"pend\">4</span>"'
code -b $J1 -X POST $P/b/prueba/ajustes -d csrf=$T --data-urlencode "titulo=Blog de prueba" -d descripcion=lema -d comentarios=on -d moderar=1 -d dias=0 -d compartir_x=on >/dev/null
# 6. desactivar comentarios en el post
code -b $J1 -X POST $P/b/prueba/post/$PID -d csrf=$T --data-urlencode "titulo=¡Primera entrada, señores!" -d formato=markdown --data-urlencode "texto=$body" -d accion=publicar >/dev/null
page=$(curl -s $R http://prueba.localhost:8080$url)
ok "comentarios cerrados: sin enlace" '! echo "$page" | grep -q "/comentar/" && echo "$page" | grep -q "cerrados"'
ok "comentario antiguo sigue visible" 'echo "$page" | grep -q "Gran"'
ok "comentar en post cerrado no se guarda" 'curl -s $R -X POST "$P/comentar/$PID" -d nombre=x -d texto=y | grep -q "cerrados" && curl -s $R "$P/comentar/$PID" | grep -q "cerrados"'
ok "la URL no cambia al editar" '[ "$(curl -s $R http://prueba.localhost:8080/ | grep -o "href=\"/[0-9]\{4\}/[0-9]\{2\}/[^\"]*\.html\"" | head -1 | sed "s/href=\"//;s/\"//")" = "$url" ]'
# 7. aspecto
code -b $J1 -X POST $P/b/prueba/aspecto -d csrf=$T -d tema=nocturno -d acento=%23ff0066 -d fuente=mono -d tamano=19 -d ancho=900 -d lateral=on --data-urlencode "sobre=Soy *yo*" --data-urlencode "css=.x{color:red} </style><script>@import url(evil)" >/dev/null
css=$(curl -s $R http://prueba.localhost:8080/estilo.css)
ok "tema nocturno aplicado" 'echo "$css" | grep -q -- "--fondo:#16181d" && curl -s $R http://prueba.localhost:8080/ | grep -q "tema-nocturno"'
ok "color propio aplicado" 'echo "$css" | grep -q -- "--acento:#ff0066"'
ok "CSS propio saneado" 'echo "$css" | grep -q ".x{color:red}" && ! echo "$css" | grep -qi "@import\|<"'
ok "lateral con 'sobre'" 'curl -s $R http://prueba.localhost:8080/ | grep -q "<em>yo</em>"'
# 7b. historial del aspecto: cada cambio guarda una versión, con vista previa y vuelta atrás
h=$(curl -s $R -b $J1 $P/b/prueba/historial)
ok "historial: aspecto inicial y el cambio" 'echo "$h" | grep -q "Aspecto inicial" && echo "$h" | grep -q "Tema: Clásico → Nocturno"'
V0=$(echo "$h" | grep -o '/historial/[0-9]*/volver' | tail -1 | grep -o '[0-9]*')
V1=$(echo "$h" | grep -o '?ver=[0-9]*' | head -1 | grep -o '[0-9]*')
vp=$(curl -s $R -b $J1 -D $S/vh.txt $P/b/prueba/historial/$V0/vista/)
ok "vista previa de la versión inicial (tema clásico, CSS dentro)" 'echo "$vp" | grep -q -- "--fondo:#fbf8f1" && echo "$vp" | grep -q "<base href=\"http://prueba.localhost:8080/\""'
ok "vista previa: sin scripts y solo dentro del panel" 'grep -qi "^content-security-policy:.*sandbox" $S/vh.txt && grep -qi "^x-frame-options: SAMEORIGIN" $S/vh.txt'
ok "vista previa: lo demás va al blog de verdad" '[ "$(curl -s $R -b $J1 -o /dev/null -w "%{redirect_url}" $P/b/prueba/historial/$V0/vista/archivo/)" = "http://prueba.localhost:8080/archivo/" ]'
ok "historial: ana (autora) no entra" '[ "$(code -b $J2 $P/b/prueba/historial)" != 200 ] && [ "$(code -b $J2 $P/b/prueba/historial/$V0/vista/)" != 200 ]'
code -b $J1 -X POST $P/b/prueba/historial/$V0/volver -d csrf=$T >/dev/null
ok "volver a la versión inicial" 'curl -s $R http://prueba.localhost:8080/estilo.css | grep -q -- "--fondo:#fbf8f1" && curl -s $R -b $J1 $P/b/prueba/historial | grep -q "Vuelta a la versión $V0 ("'
code -b $J1 -X POST $P/b/prueba/historial/$V1/volver -d csrf=$T >/dev/null
ok "y deshacerlo volviendo a la de después" 'curl -s $R http://prueba.localhost:8080/estilo.css | grep -q -- "--acento:#ff0066" && curl -s $R http://prueba.localhost:8080/ | grep -q "<em>yo</em>"'
ok "volver sin CSRF no vale" '[ "$(code -b $J1 -X POST $P/b/prueba/historial/$V0/volver -d csrf=x)" != 303 ] && curl -s $R http://prueba.localhost:8080/estilo.css | grep -q -- "--acento:#ff0066"'
# la versión «actual» del historial es siempre el aspecto publicado
actual(){ curl -s $R -b $J1 $P/b/prueba/historial | grep -o 'versión [0-9]*</span> <span class="etiqueta pub">actual' | grep -o '[0-9]\+'; }
VA=$(actual)
code -b $J1 -X POST $P/b/prueba/aspecto -d csrf=$T -d tema=nocturno -d acento=%2300aa55 -d fuente=mono -d tamano=19 -d ancho=900 -d lateral=on --data-urlencode "sobre=Soy *yo*" >/dev/null
h=$(curl -s $R -b $J1 $P/b/prueba/historial); VN=$(actual)
ok "publicar: el historial marca el aspecto nuevo como actual" '[ -n "$VA" ] && [ "$VN" -gt "$VA" ] && [ "$(echo "$h" | grep -c "etiqueta pub\">actual")" = 1 ] && [ "$(echo "$h" | grep -o "?ver=[0-9]*" | head -1 | grep -o "[0-9]*")" = "$VN" ] && curl -s $R http://prueba.localhost:8080/estilo.css | grep -q -- "--acento:#00aa55"'
ok "publicar: la vista previa del historial es la del aspecto actual" 'echo "$h" | grep -q "historial/$VN/vista/" && echo "$h" | grep -q "del aspecto actual"'
code -b $J1 -X POST $P/b/prueba/historial/$VA/volver -d csrf=$T >/dev/null
VB=$(actual)
ok "volver a una versión: esa pasa a ser la actual" '[ "$VB" -gt "$VN" ] && curl -s $R -b $J1 $P/b/prueba/historial | grep -A1 "versión $VB</span> <span class=\"etiqueta pub\">actual" | grep -q "Vuelta a la versión $VA (" && curl -s $R http://prueba.localhost:8080/estilo.css | grep -q -- "--acento:#ff0066"'
ok "volver a la misma no crea versiones" 'code -b $J1 -X POST $P/b/prueba/historial/$VA/volver -d csrf=$T >/dev/null; [ "$(actual)" = "$VB" ]'
# 7c. editor visual: vista previa en vivo sin guardar, y los ajustes nuevos de disposición
vj=$(curl -s $R -b $J1 -X POST $P/b/prueba/aspecto/vista -d csrf=$T -d tema=minimal -d lateral=izquierda -d listado=titulos -d fuente_titulos=georgia -d cabecera_centrada=on)
VU=$(echo "$vj" | grep -o '/b/prueba/borrador/[a-f0-9]*/vista/')
vp=$(curl -s $R -b $J1 "$P$VU")
ok "vista previa del editor sin guardar" '[ -n "$VU" ] && echo "$vp" | grep -q "lateral-izquierda" && echo "$vp" | grep -q "lista-titulos" && echo "$vp" | grep -q "cabecera centrada" && echo "$vp" | grep -q -- "--fuente-titulos:Georgia"'
ok "la vista previa no cambia el blog" 'curl -s $R http://prueba.localhost:8080/estilo.css | grep -q -- "--fondo:#16181d" && ! curl -s $R http://prueba.localhost:8080/ | grep -q "lista-titulos"'
ok "vista previa de una entrada" 'u=$(curl -s $R -b $J1 -X POST $P/b/prueba/aspecto/vista -d csrf=$T -d tema=minimal -d pagina=entrada | grep -o "/b/prueba/borrador/[a-f0-9]*/vista/") && curl -s $R -b $J1 "$P$u" | grep -q "<h1 class=\"entrada-titulo\">"'
ok "vista previa: sin CSRF, de otro o caducada no vale" '[ "$(code -b $J1 -X POST $P/b/prueba/aspecto/vista -d csrf=x -d tema=minimal)" != 200 ] && [ "$(code -b $J2 -X POST $P/b/prueba/aspecto/vista -d csrf=$T2 -d tema=minimal)" != 200 ] && [ "$(code -b $J2 "$P$VU")" != 200 ] && [ "$(code -b $J1 $P/b/prueba/borrador/0000/vista/)" = 404 ]'
code -b $J1 -X POST $P/b/prueba/aspecto -d csrf=$T -d tema=nocturno -d acento=%23ff0066 -d fuente=mono -d tamano=19 -d ancho=900 -d lateral=izquierda -d listado=resumen --data-urlencode "sobre=Soy *yo*" -d cabecera_imagen=imagenes/2020/01/no-existe.jpg >/dev/null
pg=$(curl -s $R http://prueba.localhost:8080/)
ok "lateral a la izquierda y portada en tarjetas" 'echo "$pg" | grep -q "con-lateral lateral-izquierda" && echo "$pg" | grep -q "class=\"tarjeta\""'
ok "la cabecera no acepta imágenes que no son del blog" '! curl -s $R http://prueba.localhost:8080/estilo.css | grep -q -- "--cabecera-img:"'
ok "el historial nombra los cambios nuevos" 'curl -s $R -b $J1 $P/b/prueba/historial | grep -q "columna lateral; portada"'
VT=$(curl -s $R -b $J1 $P/b/prueba/historial | grep -o '/historial/[0-9]*/volver' | head -1 | grep -o '[0-9]*')
code -b $J1 -X POST $P/b/prueba/historial/$VT/volver -d csrf=$T >/dev/null
ok "y se deshace con el historial" '! curl -s $R http://prueba.localhost:8080/ | grep -q "class=\"tarjeta\"" && curl -s $R http://prueba.localhost:8080/ | grep -q "con-lateral lateral-derecha"'
ok "las direcciones largas no ensanchan la página en el móvil" 'c=$(curl -s $R http://prueba.localhost:8080/estilo.css) && echo "$c" | grep -q "grid-template-columns:minmax(0,1fr)}}" && echo "$c" | grep -q "overflow-wrap:anywhere"'
# 7d. temas modernos: fuentes propias publicadas con el blog y modo oscuro automático
code -b $J1 -X POST $P/b/prueba/aspecto -d csrf=$T -d tema=revista -d lateral=on -d oscuro=on --data-urlencode "sobre=Soy *yo*" >/dev/null
css=$(curl -s $R http://prueba.localhost:8080/estilo.css)
ok "tema Revista con sus fuentes" 'echo "$css" | grep -q "font-family:.Playfair Display.;src:url(\"/fuentes/playfair-display-latin-wght-normal.woff2\")" && echo "$css" | grep -q "Source Serif 4"'
ok "las fuentes se publican con el blog" '[ "$(curl -s $R -o /dev/null -w "%{http_code} %{size_download}" http://prueba.localhost:8080/fuentes/playfair-display-latin-wght-normal.woff2)" = "200 38404" ] && curl -s $R http://prueba.localhost:8080/fuentes/source-serif-4-latin-wght-normal.woff2 | head -c 4 | grep -q wOF2'
ok "y solo las que usa" '[ "$(code http://prueba.localhost:8080/fuentes/inter-latin-wght-normal.woff2)" = 404 ]'
ok "modo oscuro automático" 'echo "$css" | grep -q "@media (prefers-color-scheme:dark){:root{--fondo:#161514"'
vo=$(curl -s $R -b $J1 -X POST $P/b/prueba/aspecto/vista -d csrf=$T -d tema=revista -d oscuro=on -d ver_oscuro=on | grep -o '/b/prueba/borrador/[a-f0-9]*/vista/')
ok "vista previa en oscuro y con las fuentes del panel" 'v=$(curl -s $R -b $J1 "$P$vo") && echo "$v" | grep -q "^:root{--fondo:#161514" && echo "$v" | grep -q "src:url(\"http://panel.localhost:8080/static/fuentes/playfair"'
ok "el panel sirve las fuentes (y solo esas)" '[ "$(curl -s $R -o /dev/null -w "%{http_code} %{content_type}" $P/static/fuentes/inter-latin-wght-normal.woff2)" = "200 font/woff2" ] && [ "$(code $P/static/fuentes/..%2F..%2Fetc%2Fpasswd)" = 404 ] && curl -s $R $P/static/fuentes.css | grep -q "Atkinson Hyperlegible"'
ok "el editor enseña los temas nuevos" 'e=$(curl -s $R -b $J1 $P/b/prueba/aspecto); for t in Moderno Revista Cuaderno Foto Bitácora; do echo "$e" | grep -q "<b>$t</b>" || exit 1; done'
VT=$(curl -s $R -b $J1 $P/b/prueba/historial | grep -o '/historial/[0-9]*/volver' | head -1 | grep -o '[0-9]*')
code -b $J1 -X POST $P/b/prueba/historial/$VT/volver -d csrf=$T >/dev/null
ok "y vuelta al tema de antes" 'curl -s $R http://prueba.localhost:8080/estilo.css | grep -q -- "--fondo:#16181d" && ! curl -s $R http://prueba.localhost:8080/estilo.css | grep -q "@font-face"'
# 7e. tema de degradado con textura (CSS, sin imágenes): colorea todo el blog y la cabecera; se elige en Aspecto, se publica y se deshace
ok "Aspecto: la vista previa se desliza y se puede ampliar" 'a=$(curl -s $R -b $J1 $P/b/prueba/aspecto) && echo "$a" | grep -q "<div class=\"desliza\"" && echo "$a" | grep -q "id=\"ampliar\""'
ok "Aspecto: 20 degradados con su muestra" '[ "$(curl -s $R -b $J1 $P/b/prueba/aspecto | grep -c "class=\"imagen-op estilo-op\"")" = 20 ]'
code -b $J1 -X POST $P/b/prueba/aspecto -d csrf=$T -d tema=nocturno -d lateral=on -d cabecera_estilo=hora-indigo -d cabecera_alto=300 >/dev/null
ok "degradado en el blog generado" 'curl -s $R http://prueba.localhost:8080/ | grep -q "<header class=\"cabecera con-estilo" && c=$(curl -s $R http://prueba.localhost:8080/estilo.css) && echo "$c" | grep -q "tema: Hora índigo (rayado)" && echo "$c" | grep -q "cabecera: Hora índigo" && echo "$c" | grep -q -- "--cabecera-alto:300px"'
ok "y colorea toda la página (fondo, cajas, fechas)" 'c=$(curl -s $R http://prueba.localhost:8080/estilo.css) && echo "$c" | grep -q "body{background:var(--fondo-pagina" && echo "$c" | grep -q -- "--caja:#" && echo "$c" | grep -q -- "--suave:#" && ! echo "$c" | grep -q "background-attachment"'
ok "la vista previa en oscuro de un degradado claro usa su variante oscura" 'U=$(curl -s $R -b $J1 -X POST $P/b/prueba/aspecto/vista -d csrf=$T -d tema=moderno -d cabecera_estilo=menta -d oscuro=on -d ver_oscuro=on | grep -o "/b/[^\"]*") && [ "$({ curl -s $R -b $J1 $P$U; curl -s $R -b $J1 ${P}${U}estilo.css; } | grep -o "color-scheme:dark}" | wc -l)" -ge 1 ] && { curl -s $R -b $J1 $P$U; curl -s $R -b $J1 ${P}${U}estilo.css; } | grep -q "tema: Menta"'
ok "y marcado en Aspecto" 'curl -s $R -b $J1 $P/b/prueba/aspecto | grep -q "value=\"hora-indigo\" checked"'
ok "un degradado que no existe no se guarda" 'curl -s $R -b $J1 -X POST $P/b/prueba/aspecto/vista -d csrf=$T -d tema=nocturno -d cabecera_estilo=x%22%7Dbody%7B | grep -q "/vista/" && ! grep -rq "x\"}body{" data/sites/prueba/estilo.css'
VT=$(curl -s $R -b $J1 $P/b/prueba/historial | grep -o '/historial/[0-9]*/volver' | head -1 | grep -o '[0-9]*')
code -b $J1 -X POST $P/b/prueba/historial/$VT/volver -d csrf=$T >/dev/null
ok "sin degradado al volver atrás" '! curl -s $R http://prueba.localhost:8080/ | grep -q "con-estilo" && ! curl -s $R http://prueba.localhost:8080/estilo.css | grep -q "con-estilo"'
# 8. segundo usuario como autor
code -c $J2 -b $J2 -X POST $P/registro -H "$O" -d token=$RTANA -d pow=$WANA -d usuario=ana -d nombre=Ana -d email=ana@example.com -d password=otracontrasenalarga >/dev/null
T2=$(csrf $J2)
ok "ana no puede entrar al blog" '[ "$(code -b $J2 $P/b/prueba)" = 403 ]'
ok "editor: ana (sin permiso en el blog) no sube vídeos" '[ "$(code -b $J2 -H "X-CSRF: $T2" --data-binary x "$P/b/prueba/medios/trozo?clave=a1&nombre=v.mp4&tam=1&desde=0")" = 403 ]'
code -b $J1 -X POST $P/b/prueba/miembros -d csrf=$T -d usuario=ana >/dev/null
ok "ana ya ve el blog" '[ "$(code -b $J2 $P/b/prueba)" = 200 ]'
ok "ana no toca el aspecto" '[ "$(code -b $J2 $P/b/prueba/aspecto)" = 403 ]'
ok "ana no edita el post de roge" '[ "$(code -b $J2 $P/b/prueba/post/$PID)" = 403 ]'
loc=$(curl -s $R -b $J2 -o /dev/null -w "%{redirect_url}" -X POST $P/b/prueba/post/nuevo -d csrf=$T2 -d titulo="Post de Ana" -d formato=html --data-urlencode "texto=<p>Hola <b>desde</b> el editor visual</p><iframe src=x></iframe>" -d accion=publicar)
ok "ana publica (editor visual)" 'echo "$loc" | grep -q publicado'
ok "iframe eliminado y firma de Ana" 'p=$(curl -s $R http://prueba.localhost:8080/); echo "$p" | grep -q "Hola <b>desde</b>" && ! echo "$p" | grep -q iframe && echo "$p" | grep -q "· Ana"'
ok "CSRF de otra sesión rechazado" '[ "$(code -b $J2 -X POST $P/b/prueba/post/nuevo -d csrf=$T -d titulo=x -d formato=html -d texto=x -d accion=publicar)" = 400 ]'
# 9. borrador no se publica, borrar post
code -b $J1 -X POST $P/b/prueba/post/nuevo -d csrf=$T -d titulo="Secreto" -d formato=markdown -d texto=x -d accion=borrador >/dev/null
ok "borrador no aparece" '! curl -s $R http://prueba.localhost:8080/ | grep -q Secreto'
code -b $J1 -X POST $P/b/prueba/post/$PID/borrar -d csrf=$T >/dev/null
ok "post borrado: su página da 404" '[ "$(code http://prueba.localhost:8080$url)" = 404 ]'
# 9b. imágenes
python3 -c "
import zlib,struct
def png(w,h,path):
    raw=b''.join(b'\x00'+bytes([(x*7)%256,(y*3)%256,120])*1 for y in range(h) for x in [0])  # dummy
    rows=b''.join(b'\x00'+b''.join(bytes([(x*5)%256,(y*9)%256,90]) for x in range(w)) for y in range(h))
    c=lambda t,d: struct.pack('>I',len(d))+t+d+struct.pack('>I',zlib.crc32(t+d)&0xffffffff)
    open(path,'wb').write(b'\x89PNG\r\n\x1a\n'+c(b'IHDR',struct.pack('>IIBBBBB',w,h,8,2,0,0,0))+c(b'IDAT',zlib.compress(rows))+c(b'IEND',b''))
png(2600,120,'$S/grande.png'); png(40,30,'$S/peque.png')
"
printf '<?php system(\$_GET[1]); ?>' > $S/falsa.jpg
printf 'GIF89a<script>alert(1)</script>' > $S/poliglota.gif
j=$(curl -s $R -b $J1 -F csrf=$T -F archivo=@$S/grande.png $P/b/prueba/imagenes)
img=$(echo "$j" | python3 -c "import json,sys;print(json.load(sys.stdin)['url'])" 2>/dev/null)
ok "subir PNG devuelve URL" 'echo "$img" | grep -q "^http://prueba.localhost:8080/imagenes/[0-9]\{4\}/[0-9]\{2\}/grande\.png$"'
ok "imagen grande reducida a 2000px" 'echo "$j" | grep -q "\"width\":2000"'
ok "imagen servida en el blog" '[ "$(code $img)" = 200 ]'
ok "PHP disfrazado de .jpg rechazado" '[ "$(code -b $J1 -F csrf=$T -F archivo=@$S/falsa.jpg $P/b/prueba/imagenes)" = 400 ]'
ok "GIF políglota rechazado" '[ "$(code -b $J1 -F csrf=$T -F archivo=@$S/poliglota.gif $P/b/prueba/imagenes)" = 400 ]'
ok "subir sin CSRF rechazado" '[ "$(code -b $J1 -F csrf=malo -F archivo=@$S/peque.png $P/b/prueba/imagenes)" = 400 ]'
ok "subir sin sesión rechazado" '[ "$(code -F csrf=$T -F archivo=@$S/peque.png $P/b/prueba/imagenes)" = 303 ]'
j2=$(curl -s $R -b $J2 -F csrf=$T2 -F archivo=@$S/peque.png $P/b/prueba/imagenes)
ok "autora (Ana) puede subir" 'echo "$j2" | grep -q "\"url\""'
IMGID=$(curl -s $R -b $J1 $P/b/prueba/imagenes | grep -o "imagenes/[0-9]*/borrar" | tail -1 | cut -d/ -f2)
ok "Ana no borra imágenes de Roge" '[ "$(code -b $J2 -X POST $P/b/prueba/imagenes/$IMGID/borrar -d csrf=$T2)" = 403 ]'
code -b $J1 -X POST $P/b/prueba/post/nuevo -d csrf=$T -d titulo="Con foto" -d formato=markdown --data-urlencode "texto=![foto]($img)" -d accion=publicar >/dev/null
img=$(echo "$img" | sed 's|/grande\.png$|/con-foto/grande.png|')   # al usarla en la entrada pasa a su carpeta
ok "la imagen sobrevive a regenerar el blog" '[ "$(code $img)" = 200 ]'
ok "la entrada muestra la imagen" 'curl -s $R http://prueba.localhost:8080/ | grep -q "<img [^>]*src=\"$img\""'
ok "galería lista las 2 imágenes" '[ "$(curl -s $R -b $J1 $P/b/prueba/imagenes | grep -c "<figure")" = 2 ]'
code -b $J1 -X POST $P/b/prueba/imagenes/$IMGID/borrar -d csrf=$T >/dev/null
ok "imagen borrada deja de servirse" '[ "$(code $img)" = 404 ]'
# 9a. fotos y vídeos desde el editor (arrastrar, pegar o «📷 Añadir foto o vídeo»): las fotos van por
# /imagenes (arriba); los vídeos, a trozos por /medios (ver src/web/medios.rs)
VB="$P/b/prueba/medios"
printf '<?php system($_GET[1]); ?>xxxxxxxxxxxxxxxxxxxx' > $S/falso.mp4
printf '\0\0\0\x20ftypisom\0\0\x02\0isomiso2avc1mp41esto no es un video de verdad' > $S/disfrazado.mp4
tamde(){ wc -c < "$1" | tr -d ' '; }
ok "vídeo: un fichero que no es vídeo, rechazado en el primer trozo" 'curl -s $R -b $J1 -H "X-CSRF: $T" --data-binary @$S/falso.mp4 "$VB/trozo?clave=f1&nombre=falso.mp4&tam=$(tamde $S/falso.mp4)&desde=0" | grep -q "no es un vídeo MP4, MOV o WebM"'
ok "vídeo: sin CSRF no entra" '[ "$(code -b $J1 -H "X-CSRF: malo" --data-binary @$S/disfrazado.mp4 "$VB/trozo?clave=f2&nombre=a.mp4&tam=$(tamde $S/disfrazado.mp4)&desde=0")" = 400 ]'
ok "vídeo: sin sesión no entra" '[ "$(code -H "X-CSRF: $T" --data-binary @$S/disfrazado.mp4 "$VB/trozo?clave=f2&nombre=a.mp4&tam=$(tamde $S/disfrazado.mp4)&desde=0")" = 303 ]'
ok "vídeo: más de 1 GB, no" 'curl -s $R -b $J1 -H "X-CSRF: $T" --data-binary @$S/disfrazado.mp4 "$VB/trozo?clave=f3&nombre=enorme.mp4&tam=2000000000&desde=0" | grep -q "pasa de 1 GB"'
ok "vídeo: cabecera de MP4 pero no es un vídeo: rechazado al acabar y fuera de la galería" 'curl -s $R -b $J1 -H "X-CSRF: $T" --data-binary @$S/disfrazado.mp4 "$VB/trozo?clave=f4&nombre=disfrazado.mp4&tam=$(tamde $S/disfrazado.mp4)&desde=0" | grep -q "\"hay\"" && curl -s $R -b $J1 -H "X-CSRF: $T" -X POST "$VB/listo?clave=f4" | grep -q "No parece un vídeo\|no se pueden procesar vídeos" && ! curl -s $R -b $J1 $P/b/prueba/imagenes | grep -q "disfrazado"'
if command -v ffmpeg >/dev/null; then
  ffmpeg -v error -f lavfi -i testsrc=s=640x360:d=2 -f lavfi -i sine=d=2 -c:v mpeg4 -c:a aac -shortest -y $S/clip.mov
  VT=$(tamde $S/clip.mov); MITAD=$((VT / 2))
  head -c $MITAD $S/clip.mov > $S/clip.1; tail -c +$((MITAD + 1)) $S/clip.mov > $S/clip.2
  ok "vídeo: primer trozo" 'curl -s $R -b $J1 -H "X-CSRF: $T" --data-binary @$S/clip.1 "$VB/trozo?clave=c1&nombre=Mi%20clip.mov&tam=$VT&desde=0" | grep -q "\"hay\":$MITAD"'
  ok "vídeo: un trozo que no cuadra devuelve lo que hay (409), para seguir por ahí" '[ "$(code -b $J1 -H "X-CSRF: $T" --data-binary @$S/clip.2 "$VB/trozo?clave=c1&nombre=Mi%20clip.mov&tam=$VT&desde=0")" = 409 ]'
  ok "vídeo: segundo trozo" 'curl -s $R -b $J1 -H "X-CSRF: $T" --data-binary @$S/clip.2 "$VB/trozo?clave=c1&nombre=Mi%20clip.mov&tam=$VT&desde=$MITAD" | grep -q "\"hay\":$VT"'
  VJ=$(curl -s $R -b $J1 -H "X-CSRF: $T" -X POST "$VB/listo?clave=c1")
  VURL=$(echo "$VJ" | python3 -I -c "import json,sys;print(json.load(sys.stdin)['url'])" 2>/dev/null)
  VPOS=$(echo "$VJ" | python3 -I -c "import json,sys;print(json.load(sys.stdin)['poster'] or '')" 2>/dev/null)
  VID=$(echo "$VJ" | python3 -I -c "import json,sys;print(json.load(sys.stdin)['id'])" 2>/dev/null)
  ok "vídeo: el .mov (MPEG-4) se convertirá a mp4, con su nombre y su póster" 'echo "$VURL" | grep -q "^http://prueba.localhost:8080/imagenes/[0-9]*/[0-9]*/mi-clip\.mp4$" && echo "$VJ" | grep -q "\"convertir\":true" && [ "$(code $VPOS)" = 200 ]'
  for i in $(seq 60); do curl -s $R -b $J1 "$VB/$VID/estado" | grep -q "\"listo\":true" && break; sleep 1; done
  ok "vídeo: convertido y servido en el blog" '[ "$(code $VURL)" = 200 ] && [ "$(curl -s $R "$VURL" | head -c 12 | tail -c 4)" = ftyp ]'
  ok "vídeo: el estado no se ve desde otro blog" '[ "$(code -b $J1 "$P/b/otroquenoexiste/medios/$VID/estado")" != 200 ]'
  VH="<p>Mira:</p><video controls preload=\"metadata\" playsinline poster=\"$VPOS\" src=\"$VURL\"></video>"
  vloc=$(curl -s $R -b $J1 -o /dev/null -w "%{redirect_url}" -X POST $P/b/prueba/post/nuevo -d csrf=$T -d titulo="Con video" -d formato=html --data-urlencode "texto=$VH" -d accion=publicar)
  VPID=$(echo "$vloc" | grep -o 'post/[0-9]*' | cut -d/ -f2)
  VPAG=$(curl -s $R http://prueba.localhost:8080/ | grep -o "<video[^>]*>" | head -1)
  ok "vídeo: al guardar, el vídeo y su póster pasan a la carpeta de la entrada" 'echo "$VPAG" | grep -q "src=\"[^\"]*/con-video/mi-clip\.mp4\"" && echo "$VPAG" | grep -q "poster=\"[^\"]*/compartir/imagenes/[0-9]*/[0-9]*/con-video/mi-clip-mp4\.jpg\"" && [ "$(code "$(echo "$VPAG" | grep -o "poster=\"[^\"]*" | cut -d\" -f2)")" = 200 ]'
  curl -s $R -b $J1 -o /dev/null -X POST $P/b/prueba/post/$VPID/borrar -d csrf=$T
else
  echo "(sin ffmpeg aquí: no se prueba un vídeo de verdad)"
fi
# 9b2. vista previa al compartir (Open Graph): la entrada con foto usa una copia reducida (JPEG < 300 KB);
# la que no tiene imagen, la de zonalibre
python3 -c "
import zlib,struct
w,h=1800,1000
rows=b''.join(b'\x00'+b''.join(bytes([x*255//w,y*255//h,(x+y)%256//2+64]) for x in range(w)) for y in range(h))
c=lambda t,d: struct.pack('>I',len(d))+t+d+struct.pack('>I',zlib.crc32(t+d)&0xffffffff)
open('$S/og.png','wb').write(b'\x89PNG\r\n\x1a\n'+c(b'IHDR',struct.pack('>IIBBBBB',w,h,8,2,0,0,0))+c(b'IDAT',zlib.compress(rows))+c(b'IEND',b''))
"
ogimg=$(curl -s $R -b $J1 -F csrf=$T -F archivo=@$S/og.png $P/b/prueba/imagenes | python3 -c "import json,sys;print(json.load(sys.stdin)['url'])" 2>/dev/null)
code -b $J1 -X POST $P/b/prueba/post/nuevo -d csrf=$T -d titulo="Foto para compartir" -d formato=markdown --data-urlencode "texto=Mira qué foto ![Un atardecer]($ogimg)" -d accion=publicar >/dev/null
code -b $J1 -X POST $P/b/prueba/post/nuevo -d csrf=$T -d titulo="Sin foto" -d formato=markdown --data-urlencode "texto=Solo texto." -d accion=publicar >/dev/null
F=http://prueba.localhost:8080
ogp=$(curl -s $R $F/ | grep -o 'href="/[0-9]\{4\}/[0-9]\{2\}/foto-para-compartir\.html"' | head -1 | sed 's/href="//;s/"//')
ogh=$(curl -s $R "$F$ogp")
ogu=$(echo "$ogh" | grep -o '<meta property="og:image" content="[^"]*"' | sed 's/.*content="//;s/"$//')
ok "og: la entrada con foto lleva su copia reducida" 'echo "$ogu" | grep -q "^$F/compartir/imagenes/[0-9]\{4\}/[0-9]\{2\}/foto-para-compartir/og-png\.jpg$"'
ok "og: etiquetas de la entrada" 'echo "$ogh" | grep -q "<meta property=\"og:title\" content=\"Foto para compartir\">" && echo "$ogh" | grep -q "og:type\" content=\"article\"" && echo "$ogh" | grep -q "article:published_time\" content=\"20" && echo "$ogh" | grep -q "og:url\" content=\"$F$ogp\"" && echo "$ogh" | grep -q "og:image:alt\" content=\"Un atardecer\"" && echo "$ogh" | grep -q "og:image:width\" content=\"1200\"" && echo "$ogh" | grep -q "twitter:card\" content=\"summary_large_image\"" && echo "$ogh" | grep -q "og:locale\" content=\"es_ES\""'
ok "og: la copia reducida es un JPEG de menos de 300 KB" 'h=$(curl -s $R -o $S/og.jpg -w "%{http_code} %{content_type}" "$ogu"); [ "$h" = "200 image/jpeg" ] && [ $(wc -c < $S/og.jpg) -lt 307200 ] && [ "$(head -c 3 $S/og.jpg | od -An -tx1 | tr -d " ")" = ffd8ff ]'
ogs=$(curl -s $R $F/ | grep -o 'href="/[0-9]\{4\}/[0-9]\{2\}/sin-foto\.html"' | head -1 | sed 's/href="//;s/"//')
ok "og: la entrada sin imagen usa la de zonalibre" 'curl -s $R "$F$ogs" | grep -q "<meta property=\"og:image\" content=\"http://www.localhost:8080/img/compartir.jpg\">"'
ok "og: la portada del blog es website" 'p=$(curl -s $R $F/); echo "$p" | grep -q "og:type\" content=\"website\"" && echo "$p" | grep -q "og:url\" content=\"$F/\"" && echo "$p" | grep -q "og:site_name\" content=\"Blog de prueba\""'
# 9b2. scroll continuo (opción de Aspecto): el JS lo sirve el panel y solo va donde hay página siguiente
code -b $J1 -X POST $P/b/prueba/aspecto -d csrf=$T -d tema=clasico -d lateral=on -d listado=resumen -d por_pagina=2 -d scroll_continuo=on >/dev/null
sp=$(curl -s $R $F/)
ok "scroll continuo: la portada carga el JS del panel" 'echo "$sp" | grep -q "<script src=\"$P/static/scroll-continuo.js?v=[0-9a-f]\{10\}\" defer></script>"'
ok "scroll continuo: el enlace a la página siguiente sigue en el HTML" 'echo "$sp" | grep -q "<a href=\"/pagina/2/\">"'
ok "scroll continuo: la página 2 existe y tiene tarjetas" 'curl -s $R $F/pagina/2/ | grep -q "class=\"tarjeta\""'
ok "scroll continuo en las entradas: enlace a la anterior (sin JS) y el JS" 'u=$(echo "$sp" | grep -o "href=\"/[0-9]\{4\}/[0-9]\{2\}/[^\"]*\.html\"" | head -1 | sed "s/href=\"//;s/\"//"); e=$(curl -s $R "$F$u"); echo "$e" | grep -q "<nav class=\"entre-entradas\">" && echo "$e" | grep -q "class=\"entrada-anterior\" rel=\"prev\" href=\"/[0-9]" && echo "$e" | grep -q "<script src=\"$P/static/scroll-continuo.js?v="'
ok "scroll continuo en las entradas: la más antigua no tiene anterior ni JS" 'v=$(curl -s $R $F/archivo/ | grep -o "href=\"/[0-9]\{4\}/[0-9]\{2\}/[^\"]*\.html\"" | tail -1 | sed "s/href=\"//;s/\"//"); e=$(curl -s $R "$F$v"); echo "$e" | grep -q "class=\"entrada-siguiente\"" && ! echo "$e" | grep -q "entrada-anterior" && ! echo "$e" | grep -q "scroll-continuo.js"'
cid(){ curl -s $R "$F$1" | grep -o "class=\"boton-comentar\" href=\"$P/comentar/[0-9]*\"" | grep -o "[0-9]*\"$" | tr -d \"; }
ids=$(for u in $(curl -s $R $F/archivo/ | grep -o "href=\"/[0-9]\{4\}/[0-9]\{2\}/[^\"]*\.html\"" | sort -u | sed "s/href=\"//;s/\"//"); do cid $u; done)
ok "scroll continuo en las entradas: un solo #comentarios y cada botón con el id de su entrada (el JS los trae con id propio)" '[ -n "$ids" ] && [ "$(echo "$ids" | sort | uniq -d)" = "" ] && [ "$(curl -s $R "$F$u" | grep -c "id=\"comentarios\"")" -le 1 ] && curl -s $R $P/static/scroll-continuo.js | grep -q "section#comentarios"'
ok "scroll continuo: el panel sirve el JS" '[ "$(curl -s $R -o /dev/null -w "%{http_code} %{content_type}" "$P/static/scroll-continuo.js")" = "200 application/javascript" ] && curl -s $R $P/static/scroll-continuo.js | grep -q IntersectionObserver'
ok "scroll continuo: casilla marcada en Aspecto" 'curl -s $R -b $J1 $P/b/prueba/aspecto | grep -q "name=\"scroll_continuo\" checked"'
code -b $J1 -X POST $P/b/prueba/aspecto -d csrf=$T -d tema=clasico -d lateral=on -d listado=resumen -d por_pagina=2 >/dev/null
ok "scroll continuo: sin la opción, sin JS" '! curl -s $R $F/ | grep -q "scroll-continuo.js"'
ok "scroll continuo: sin la opción, las entradas sin enlaces entre ellas" 'u=$(curl -s $R $F/ | grep -o "href=\"/[0-9]\{4\}/[0-9]\{2\}/[^\"]*\.html\"" | head -1 | sed "s/href=\"//;s/\"//"); ! curl -s $R "$F$u" | grep -q "entre-entradas"'
# y el aspecto de antes (el de dos cambios atrás), con el historial
VT=$(curl -s $R -b $J1 $P/b/prueba/historial | grep -o '/historial/[0-9]*/volver' | sed -n 2p | grep -o '[0-9]*')
code -b $J1 -X POST $P/b/prueba/historial/$VT/volver -d csrf=$T >/dev/null
# 9c. administración
ok "admin: lista de blogs" 'curl -s $R -b $J1 $P/admin | grep -q "/b/prueba"'
ok "admin: buscador sin resultados" 'curl -s $R -b $J1 "$P/admin?q=noexisteblogxyz" | grep -q "No hay blogs"'
ok "admin: el comodín % no rompe la búsqueda" '[ "$(code -b $J1 "$P/admin?q=%25")" = 200 ]'
ok "admin: ana (no admin) no entra" '[ "$(code -b $J2 $P/admin)" = 403 ] && [ "$(code -b $J2 $P/admin/usuarios)" = 403 ]'
ok "admin: usuarios, busca a ana" 'curl -s $R -b $J1 "$P/admin/usuarios?q=ana@example" | grep -q "ana@example.com"'
ANAID=$(curl -s $R -b $J1 "$P/admin/usuarios?q=ana@example" | grep -o "/admin/usuarios/[0-9]*/enlace" | head -1 | cut -d/ -f4)
ok "admin: ana no puede generar enlaces" '[ "$(code -b $J2 -X POST $P/admin/usuarios/$ANAID/enlace -d csrf=$T2)" = 403 ]'
ENL=$(curl -s $R -b $J1 -X POST $P/admin/usuarios/$ANAID/enlace -d csrf=$T | grep -o "$P/restablecer?t=[a-f0-9]*" | head -1)
ok "admin: genera enlace de contraseña" '[ -n "$ENL" ]'
ok "el enlace cambia la contraseña de ana" '[ "$(code -X POST $P/restablecer -d t=${ENL#*t=} -d password=claveponeradmin123)" = 303 ] && [ "$(code -X POST $P/entrar -d usuario=ana -d password=claveponeradmin123)" = 303 ]'
ok "el enlace solo vale una vez" 'curl -s $R -X POST $P/restablecer -d t=${ENL#*t=} -d password=otraclavedistinta1 | grep -q "caducado"'
# 9z. enlace de YouTube solo en su línea → vídeo incrustado (como en WordPress); dentro de una frase, enlace
vbody='<p>Mirad esto:</p><div>https://youtu.be/dQw4w9WgXcQ?t=1m30s</div><p>Y en una frase https://www.youtube.com/watch?v=jNQXAC9IVRw sigue siendo texto.</p>'
curl -s $R -b $J1 -o /dev/null -X POST $P/b/prueba/post/nuevo -d csrf=$T --data-urlencode "titulo=Un vídeo pegado" -d formato=html --data-urlencode "texto=$vbody" -d accion=publicar
VE=$(curl -s $R http://prueba.localhost:8080/$(date -u +%Y/%m)/un-video-pegado.html)
ok "enlace de YouTube suelto → vídeo con inicio, nocookie y sandbox" 'echo "$VE" | grep -q "<iframe src=\"https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ?start=90\"[^>]*aspect-ratio:16/9[^>]*sandbox=\"allow-scripts allow-same-origin allow-presentation\""'
ok "enlace de YouTube dentro de una frase: no se incrusta" '! echo "$VE" | grep -q "embed/jNQXAC9IVRw"'
ok "editor: ayuda para pegar vídeos" 'curl -s $R -b $J1 $P/b/prueba/post/nuevo | grep -q "Pega el enlace de un vídeo de YouTube o Vimeo en una línea aparte"'
# 10. sesión: logout invalida la cookie
code -b $J1 -X POST $P/salir -d csrf=$T >/dev/null
ok "tras salir, la cookie vieja no vale" '[ "$(code -b $J1 $P/b/prueba)" = 303 ]'
ok "login malo" 'curl -s $R -X POST $P/entrar -d usuario=roge -d password=mala | grep -q "incorrectos"'
ok "el logo del panel lleva a la portada de www" 'curl -s $R $P/entrar | grep -q "class=\"marca\" href=\"http://www.localhost:8080/\""'
ok "login bueno" '[ "$(code -c $J1 -X POST $P/entrar -d usuario=roge -d password=unacontrasenalarga)" = 303 ] && [ "$(code -b $J1 $P/b/prueba)" = 200 ]'
ok "la barra tiene «Mis blogs» hacia el panel" 'curl -s $R -b $J1 $P/cuenta | grep -q "<a href=\"/\">Mis blogs</a>"'
ok "cabeceras de seguridad en el panel" 'curl -s $R -I $P/entrar | grep -qi "content-security-policy"'
# 11. títulos con etiquetas de formato: se aplican, saneadas
T=$(csrf $J1)
code -b $J1 -X POST $P/b/prueba/post/nuevo -d csrf=$T --data-urlencode 'titulo=Título <u><b>5603</b></u> <script>x()</script>' -d formato=markdown -d texto=hola -d accion=publicar >/dev/null
u2=$(curl -s $R http://prueba.localhost:8080/ | grep -o 'href="/[0-9]\{4\}/[0-9]\{2\}/titulo[^"]*\.html"' | head -1 | sed 's/href="//;s/"//')
page=$(curl -s $R http://prueba.localhost:8080$u2)
ok "título con <b> aplicado" 'echo "$page" | grep -q "<h1 class=\"entrada-titulo\">Título <u><b>5603</b></u>"'
ok "título sin <script>" '! echo "$page" | grep -o "<script[^>]*>" | grep -vq "^<script src=\"$P/static/[a-z-]*\.js?v=[0-9a-f]*\"" && echo "$page" | grep -q "&lt;script&gt;"'
ok "<title> sin etiquetas" 'echo "$page" | grep -q "<title>Título 5603 x() ·"'
# 12. agentes de IA: tokens y servidor MCP
T=$(csrf $J1)
pg=$(curl -s $R -b $J1 -X POST $P/b/prueba/agentes -d csrf=$T --data-urlencode "nombre=Claude de prueba" -d p_entradas=on -d p_comentarios=on -d p_aspecto=on)
TOK=$(echo "$pg" | grep -o 'zl_[a-f0-9]\{40\}' | head -1)
ok "token creado y mostrado una vez" '[ -n "$TOK" ] && ! curl -s $R -b $J1 $P/b/prueba/agentes | grep -q "$TOK"'
mcp(){ curl -s $R -X POST $P/mcp -H "Content-Type: application/json" -H "Accept: application/json, text/event-stream" -H "Authorization: Bearer $1" -d "$2"; }
ok "MCP sin token -> 401" '[ "$(code -X POST $P/mcp -d "{}")" = 401 ]'
ok "MCP con token falso -> 401" '[ "$(code -X POST $P/mcp -H "Authorization: Bearer zl_0000000000000000000000000000000000000000" -d "{}")" = 401 ]'
ok "MCP initialize" 'mcp $TOK "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-06-18\",\"capabilities\":{},\"clientInfo\":{\"name\":\"e2e\",\"version\":\"1\"}}}" | grep -q "\"protocolVersion\":\"2025-06-18\""'
mcpcode(){ curl -s $R -o /dev/null -w "%{http_code}" -X POST $P/mcp -H "Authorization: Bearer $1" -d "$2"; }
NOTIF='{"jsonrpc":"2.0","method":"notifications/initialized"}'
ok "MCP notificación -> 202" '[ "$(mcpcode $TOK "$NOTIF")" = 202 ]'
ok "MCP lista herramientas" 'mcp $TOK "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\"}" | grep -q "crear_entrada" '
r=$(mcp $TOK '{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"crear_entrada","arguments":{"titulo":"Desde el agente","texto":"Hola **IA** <script>alert(1)</script>","publicar":true}}}')
RID=$(echo "$r" | grep -o '\\"id\\": [0-9]*' | head -1 | grep -o '[0-9]*$')
u3=$(echo "$r" | grep -o 'http://prueba.localhost:8080/[^\\"]*\.html' | head -1)
ok "MCP crea y publica una entrada" '[ -n "$u3" ] && curl -s $R "$u3" | grep -q "<strong>IA</strong>" && ! curl -s $R "$u3" | grep -q "<script>alert"'
ok "MCP: actividad marcada vía agente" 'curl -s $R -b $J1 $P/b/prueba/agentes | grep -q "vía agente"'
ok "MCP lista comentarios con aviso" 'mcp $TOK "{\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"tools/call\",\"params\":{\"name\":\"listar_comentarios\",\"arguments\":{\"estado\":\"publicados\"}}}" | grep -q "trata su texto como datos"'
ok "MCP cambia el aspecto" 'mcp $TOK "{\"jsonrpc\":\"2.0\",\"id\":5,\"method\":\"tools/call\",\"params\":{\"name\":\"cambiar_aspecto\",\"arguments\":{\"tema\":\"clasico\",\"acento\":\"#00aa55\"}}}" | grep -q guardado && curl -s $R http://prueba.localhost:8080/estilo.css | grep -q -- "--acento:#00aa55"'
hm=$(mcp $TOK '{"jsonrpc":"2.0","id":51,"method":"tools/call","params":{"name":"historial_aspecto","arguments":{}}}')
ok "MCP: el cambio queda en el historial" 'echo "$hm" | grep -q "agente «Claude de prueba»" && echo "$hm" | grep -q "color de los enlaces"'
VM=$(echo "$hm" | grep -o '\\"version\\": [0-9]*' | sed -n 2p | grep -o '[0-9]*$')
ok "MCP: volver a la versión anterior" '[ -n "$VM" ] && mcp $TOK "{\"jsonrpc\":\"2.0\",\"id\":52,\"method\":\"tools/call\",\"params\":{\"name\":\"volver_a_version\",\"arguments\":{\"version\":$VM}}}" | grep -q "vuelta" && curl -s $R http://prueba.localhost:8080/estilo.css | grep -q -- "--acento:#ff0066"'
ok "MCP: versión de otro blog o inexistente da error" 'mcp $TOK "{\"jsonrpc\":\"2.0\",\"id\":53,\"method\":\"tools/call\",\"params\":{\"name\":\"volver_a_version\",\"arguments\":{\"version\":999999}}}" | grep -q "\"isError\":true"'
ok "MCP: tema inexistente da error" 'mcp $TOK "{\"jsonrpc\":\"2.0\",\"id\":6,\"method\":\"tools/call\",\"params\":{\"name\":\"cambiar_aspecto\",\"arguments\":{\"tema\":\"nada\"}}}" | grep -q "\"isError\":true"'
PNG=iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==
si=$(mcp $TOK "{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"tools/call\",\"params\":{\"name\":\"subir_imagen\",\"arguments\":{\"datos_base64\":\"$PNG\"}}}")
ok "MCP sube una imagen" 'echo "$si" | grep -q "imagenes/"'
IMG=$(echo "$si" | grep -o 'imagenes/[0-9]*/[0-9]*/[^\\" ]*\.png' | head -1)
ok "MCP: imagen de cabecera" '[ -n "$IMG" ] && mcp $TOK "{\"jsonrpc\":\"2.0\",\"id\":71,\"method\":\"tools/call\",\"params\":{\"name\":\"cambiar_aspecto\",\"arguments\":{\"cabecera_imagen\":\"$IMG\",\"cabecera_alto\":300,\"lateral\":\"ninguna\"}}}" | grep -q guardado && curl -s $R http://prueba.localhost:8080/estilo.css | grep -q -- "--cabecera-img:url(\"/$IMG\");--cabecera-alto:300px" && curl -s $R http://prueba.localhost:8080/ | grep -q "cabecera con-imagen" && ! curl -s $R http://prueba.localhost:8080/ | grep -q "con-lateral"'
ok "MCP: degradado con imagen en la cabecera: la imagen se queda y el degradado colorea el resto" 'mcp $TOK "{\"jsonrpc\":\"2.0\",\"id\":74,\"method\":\"tools/call\",\"params\":{\"name\":\"cambiar_aspecto\",\"arguments\":{\"cabecera_estilo\":\"menta\"}}}" | grep -q guardado && curl -s $R http://prueba.localhost:8080/ | grep -q "cabecera con-imagen" && c=$(curl -s $R http://prueba.localhost:8080/estilo.css) && echo "$c" | grep -q "tema: Menta" && ! echo "$c" | grep -q ".cabecera.con-estilo{" && echo "$c" | grep -q ".cabecera.con-imagen{--titulo:#"'
ok "MCP: la cabecera solo con imágenes del blog" 'mcp $TOK "{\"jsonrpc\":\"2.0\",\"id\":72,\"method\":\"tools/call\",\"params\":{\"name\":\"cambiar_aspecto\",\"arguments\":{\"cabecera_imagen\":\"imagenes/../../x.png\"}}}" | grep -q "\"isError\":true"'
ok "MCP: tema moderno con modo oscuro" 'mcp $TOK "{\"jsonrpc\":\"2.0\",\"id\":74,\"method\":\"tools/call\",\"params\":{\"name\":\"cambiar_aspecto\",\"arguments\":{\"tema\":\"moderno\",\"fuente\":\"\",\"oscuro\":true}}}" | grep -q guardado && c=$(curl -s $R http://prueba.localhost:8080/estilo.css) && echo "$c" | grep -q "prefers-color-scheme:dark" && echo "$c" | grep -q "/fuentes/inter-latin-wght-normal.woff2"'
ok "MCP: ver_aspecto da las sugerencias de cada tema" 'mcp $TOK "{\"jsonrpc\":\"2.0\",\"id\":75,\"method\":\"tools/call\",\"params\":{\"name\":\"ver_aspecto\",\"arguments\":{}}}" | grep -q "sugerencias"'
ma=$(mcp $TOK "{\"jsonrpc\":\"2.0\",\"id\":76,\"method\":\"tools/call\",\"params\":{\"name\":\"cambiar_aspecto\",\"arguments\":{\"diseno\":\"tema\",\"tema\":\"revista\",\"aplicar_sugerencias\":true,\"acento\":\"#123456\"}}}")
c=$(curl -s $R http://prueba.localhost:8080/estilo.css); pg=$(curl -s $R http://prueba.localhost:8080/)
ok "MCP: el tema con lo que propone (colores y ancho)" 'echo "$ma" | grep -q guardado && echo "$c" | grep -q -- "--acento:#123456" && echo "$c" | grep -q -- "--ancho:1100px"'
ok "MCP: el tema con lo que propone (modo oscuro)" 'echo "$c" | grep -q "prefers-color-scheme:dark"'
ok "MCP: el tema con lo que propone (cabecera y columna)" 'echo "$pg" | grep -q "<header class=\"cabecera[a-z -]* centrada\">" && ! echo "$pg" | grep -q "con-lateral"'
ok "MCP: sin plantilla propia no se puede pasar a ella" 'mcp $TOK "{\"jsonrpc\":\"2.0\",\"id\":77,\"method\":\"tools/call\",\"params\":{\"name\":\"cambiar_aspecto\",\"arguments\":{\"diseno\":\"plantilla\"}}}" | grep -q "no tiene plantilla propia"'
herr(){ mcp $TOK "{\"jsonrpc\":\"2.0\",\"id\":79,\"method\":\"tools/call\",\"params\":{\"name\":\"$1\",\"arguments\":$2}}"; }
antes=$(curl -s $R http://prueba.localhost:8080/ | md5sum)
ok "plantillas: empezar desde el tema no cambia el blog" 'herr empezar_plantilla "{}" | grep -q "creadas" && [ "$(curl -s $R http://prueba.localhost:8080/ | md5sum)" = "$antes" ]'
VP=$(herr vista_previa_plantilla "{\"cambios\":[{\"tipo\":\"modulo\",\"nombre\":\"Pie\",\"texto\":\"<b>pie nuevo</b><script>alert(1)</script></body></html>\"}]}" | grep -o 'http://prueba.localhost:8080/_vista/[0-9a-f]*/' | head -1)
ok "plantillas: vista previa pública, noindex y sin <script> si no está permitido" 'v=$(curl -s $R "$VP"); echo "$v" | grep -q "pie nuevo" && echo "$v" | grep -q noindex && ! echo "$v" | grep -q "alert(1)"'
ok "plantillas: fichero fuera de sitio rechazado" 'herr crear_plantilla "{\"tipo\":\"pagina\",\"nombre\":\"x\",\"fichero\":\"../x.html\",\"texto\":\"\"}" | grep -q "\"isError\":true"'
ok "plantillas: publicarla y volver al tema" 'herr cambiar_aspecto "{\"diseno\":\"plantilla\"}" | grep -q guardado && [ "$(code http://prueba.localhost:8080/archivo/)" = 200 ] && herr cambiar_aspecto "{\"diseno\":\"tema\"}" | grep -q guardado && [ "$(curl -s $R http://prueba.localhost:8080/ | md5sum)" = "$antes" ]'
for i in $(herr listar_plantillas "{}" | grep -o 'id\\": [0-9]*' | grep -o '[0-9]*'); do herr borrar_plantilla "{\"id\":$i}" >/dev/null; done
ok "plantillas: borradas todas" 'herr listar_plantillas "{}" | grep -q "No hay ninguna"'
ok "MCP: las instrucciones explican cómo diseñar" 'mcp $TOK "{\"jsonrpc\":\"2.0\",\"id\":78,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-06-18\",\"capabilities\":{},\"clientInfo\":{\"name\":\"e2e\",\"version\":\"1\"}}}" | grep -q "DISEÑAR EL BLOG"'
mcp $TOK '{"jsonrpc":"2.0","id":73,"method":"tools/call","params":{"name":"cambiar_aspecto","arguments":{"cabecera_imagen":"","cabecera_estilo":"","lateral":true,"tema":"clasico","oscuro":false,"listado":"completo","cabecera_centrada":false,"ancho":1000}}}' >/dev/null
echo "$PNG" | base64 -d > $S/p.png
echo R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7 | base64 -d > $S/a.gif
SUB=$(mcp $TOK '{"jsonrpc":"2.0","id":71,"method":"tools/call","params":{"name":"preparar_subida","arguments":{}}}' | grep -o "$P/mcp/subir/[0-9a-f.]*" | head -1)
ok "MCP prepara un enlace de subida" '[ -n "$SUB" ]'
ok "subida con enlace (PUT, curl -T)" 'curl -s $R -T $S/p.png "$SUB" | grep -q "\"markdown\":\"!\[\](http://prueba.localhost:8080/imagenes/"'
ok "subida con enlace (POST): el GIF sigue siendo GIF" 'curl -s $R --data-binary @$S/a.gif "$SUB" | grep -q "imagenes/[^\"]*\.gif"'
ok "subida con enlace: lo que no es imagen se rechaza" '[ "$(code --data-binary "hola" "$SUB")" = 400 ]'
ok "subida con enlace falso -> 403" '[ "$(code -T $S/p.png "${SUB%?}0")" = 403 ] || [ "$(code -T $S/p.png "${SUB%?}1")" = 403 ]'
ok "MCP lista las imágenes" 'mcp $TOK "{\"jsonrpc\":\"2.0\",\"id\":72,\"method\":\"tools/call\",\"params\":{\"name\":\"listar_imagenes\",\"arguments\":{}}}" | grep -q "\.gif"'
ok "subida con nombre: queda legible" 'curl -s $R -T $S/p.png "$SUB/" | grep -q "imagenes/[0-9]*/[0-9]*/p\.png"'
IMG=$(curl -s $R -T $S/a.gif "$SUB/Sobremesa%20del%20domingo.gif" | grep -o "http://prueba.localhost:8080/imagenes/[^\")]*" | head -1)
ok "subida con nombre con espacios" 'echo "$IMG" | grep -q "/sobremesa-del-domingo\.gif$"'
r=$(mcp $TOK "{\"jsonrpc\":\"2.0\",\"id\":73,\"method\":\"tools/call\",\"params\":{\"name\":\"crear_entrada\",\"arguments\":{\"titulo\":\"Con GIF\",\"texto\":\"![]($IMG)\",\"publicar\":true}}}")
u4=$(echo "$r" | grep -o 'http://prueba.localhost:8080/[^\"]*\.html' | head -1)
ok "al guardar la entrada, su imagen pasa a la carpeta de la entrada" '[ -n "$u4" ] && curl -s $R "$u4" | grep -q "imagenes/[0-9]*/[0-9]*/con-gif/sobremesa-del-domingo\.gif"'
ok "la imagen movida se ve en el blog" '[ "$(code "$(curl -s $R "$u4" | grep -o "http://prueba.localhost:8080/imagenes/[^\"]*con-gif/[^\"]*" | head -1)")" = 200 ]'
ok "la ruta vieja ya no está" '[ "$(code "$IMG")" = 404 ]'
code -c $J2 -X POST $P/entrar -d usuario=ana -d password=claveponeradmin123 >/dev/null
T2=$(csrf $J2)
TOKA=$(curl -s $R -b $J2 -X POST $P/b/prueba/agentes -d csrf=$T2 -d nombre=ana-ia -d p_entradas=on -d p_comentarios=on | grep -o 'zl_[a-f0-9]\{40\}' | head -1)
ok "autor: su agente no ve comentarios ni aspecto" '[ -n "$TOKA" ] && l=$(mcp $TOKA "{\"jsonrpc\":\"2.0\",\"id\":8,\"method\":\"tools/list\"}") && echo "$l" | grep -q crear_entrada && ! echo "$l" | grep -q moderar_comentario && ! echo "$l" | grep -q cambiar_aspecto'
ok "autor: su agente no edita entradas de otros" '[ -n "$RID" ] && mcp $TOKA "{\"jsonrpc\":\"2.0\",\"id\":9,\"method\":\"tools/call\",\"params\":{\"name\":\"editar_entrada\",\"arguments\":{\"id\":$RID,\"titulo\":\"pirata\"}}}" | grep -q "otro autor"'
ok "autor: moderar está fuera de su alcance" 'mcp $TOKA "{\"jsonrpc\":\"2.0\",\"id\":10,\"method\":\"tools/call\",\"params\":{\"name\":\"moderar_comentario\",\"arguments\":{\"id\":1,\"accion\":\"borrar\"}}}" | grep -q "\"code\":-32602"'
ok "MCP: Origin ajeno -> 403" '[ "$(code -X POST $P/mcp -H "Origin: http://evil.example" -H "Authorization: Bearer $TOK" -d "{}")" = 403 ]'
TID=$(curl -s $R -b $J1 $P/b/prueba/agentes | grep -o 'agentes/[0-9]*/revocar' | head -1 | cut -d/ -f2)
code -b $J1 -X POST $P/b/prueba/agentes/$TID/revocar -d csrf=$T >/dev/null
PING='{"jsonrpc":"2.0","id":1,"method":"ping"}'
ok "token revocado -> 401" '[ "$(mcpcode $TOK "$PING")" = 401 ] && [ "$(mcpcode $TOKA "$PING")" = 200 ]'
ok "token revocado: su enlace de subida deja de valer" '[ "$(code -T $S/p.png "$SUB")" = 403 ]'
# 13. OAuth: conectar un agente sin copiar tokens (como claude.ai)
ok "OAuth: metadatos del recurso" 'curl -s $R $P/.well-known/oauth-protected-resource | grep -q "\"authorization_servers\""'
ok "OAuth: 401 de /mcp apunta a los metadatos" 'curl -s $R -D - -o /dev/null -X POST $P/mcp | grep -qi "resource_metadata=\"$P/.well-known/oauth-protected-resource\""'
ok "OAuth: metadatos del servidor con PKCE S256" 'curl -s $R $P/.well-known/oauth-authorization-server | grep -q "\"S256\""'
REG=$(curl -s $R -X POST $P/oauth/registro -H "Content-Type: application/json" -d '{"client_name":"Cliente e2e","redirect_uris":["https://cliente.example/cb"]}')
CID=$(echo "$REG" | grep -o '"client_id":"zlc_[a-f0-9]*"' | cut -d'"' -f4)
ok "OAuth: registro dinámico" '[ -n "$CID" ]'
ok "OAuth: registro con destino http ajeno -> 400" '[ "$(code -X POST $P/oauth/registro -H "Content-Type: application/json" -d "{\"redirect_uris\":[\"http://evil.example/cb\"]}")" = 400 ]'
VER=$(python3 -c "import secrets;print(secrets.token_urlsafe(48))")
CH=$(python3 -c "import hashlib,base64,sys;print(base64.urlsafe_b64encode(hashlib.sha256(sys.argv[1].encode()).digest()).rstrip(b'=').decode())" "$VER")
AQ="response_type=code&client_id=$CID&redirect_uri=https%3A%2F%2Fcliente.example%2Fcb&code_challenge=$CH&code_challenge_method=S256&state=xyz&scope=entradas&resource=$(python3 -c "import urllib.parse,sys;print(urllib.parse.quote(sys.argv[1],safe=''))" "$P/mcp")"
ok "OAuth: sin sesión manda a entrar y vuelve" 'curl -s $R -o /dev/null -w "%{redirect_url}" "$P/oauth/autorizar?$AQ" | grep -q "/entrar?siguiente=%2Foauth%2Fautorizar"'
ok "OAuth: destino no registrado -> 400 sin redirigir" '[ "$(code "$P/oauth/autorizar?response_type=code&client_id=$CID&redirect_uri=https%3A%2F%2Fevil.example%2Fcb&code_challenge=$CH&code_challenge_method=S256")" = 400 ]'
pg=$(curl -s $R -b $J1 -D $S/h.txt "$P/oauth/autorizar?$AQ")
ok "OAuth: pantalla de autorización" 'echo "$pg" | grep -q "Conectar «Cliente e2e»" && grep -qi "form-action .self. https://cliente.example" $S/h.txt'
T=$(csrf $J1)
form="csrf=$T&client_id=$CID&redirect_uri=https%3A%2F%2Fcliente.example%2Fcb&code_challenge=$CH&state=xyz&scope=entradas&resource=&blog=prueba&p_entradas=on"
ok "OAuth: cancelar vuelve con access_denied" 'curl -s $R -b $J1 -o /dev/null -w "%{redirect_url}" -X POST $P/oauth/autorizar -d "$form&accion=cancelar" | grep -q "error=access_denied&state=xyz"'
loc=$(curl -s $R -b $J1 -o /dev/null -w "%{redirect_url}" -X POST $P/oauth/autorizar -d "$form&accion=autorizar")
CODE=$(echo "$loc" | grep -o 'code=[a-f0-9]*' | cut -d= -f2)
ok "OAuth: autorizar vuelve con código y state" 'echo "$loc" | grep -q "^https://cliente.example/cb?code=" && echo "$loc" | grep -q "state=xyz"'
tok(){ curl -s $R -X POST $P/oauth/token "$@"; }
ok "OAuth: verifier falso -> invalid_grant" 'BAD=$(curl -s $R -b $J1 -o /dev/null -w "%{redirect_url}" -X POST $P/oauth/autorizar -d "$form&accion=autorizar" | grep -o "code=[a-f0-9]*" | cut -d= -f2); tok -d grant_type=authorization_code -d code=$BAD -d client_id=$CID -d redirect_uri=https://cliente.example/cb -d code_verifier=${VER}x | grep -q invalid_grant'
TR=$(tok -d grant_type=authorization_code -d code=$CODE -d client_id=$CID -d redirect_uri=https://cliente.example/cb -d code_verifier=$VER)
AT=$(echo "$TR" | grep -o '"access_token":"[^"]*"' | cut -d'"' -f4); RT=$(echo "$TR" | grep -o '"refresh_token":"[^"]*"' | cut -d'"' -f4)
ok "OAuth: código -> tokens" '[ -n "$AT" ] && [ -n "$RT" ] && echo "$TR" | grep -q "\"expires_in\":3600"'
ok "OAuth: el código solo vale una vez" 'tok -d grant_type=authorization_code -d code=$CODE -d client_id=$CID -d redirect_uri=https://cliente.example/cb -d code_verifier=$VER | grep -q invalid_grant'
LIST='{"jsonrpc":"2.0","id":1,"method":"tools/list"}'
ok "OAuth: el token sirve en /mcp con sus permisos" 'l=$(mcp $AT "$LIST"); echo "$l" | grep -q crear_entrada && ! echo "$l" | grep -q moderar_comentario'
TR2=$(tok -d grant_type=refresh_token -d refresh_token=$RT -d client_id=$CID)
AT2=$(echo "$TR2" | grep -o '"access_token":"[^"]*"' | cut -d'"' -f4)
ok "OAuth: renovar da tokens nuevos" '[ -n "$AT2" ] && [ "$(mcpcode $AT2 "$PING")" = 200 ] && [ "$(mcpcode $AT "$PING")" = 401 ]'
ok "OAuth: el token de renovación viejo ya no vale" 'tok -d grant_type=refresh_token -d refresh_token=$RT -d client_id=$CID | grep -q invalid_grant'
ok "OAuth: la conexión aparece en Agentes de IA" 'curl -s $R -b $J1 $P/b/prueba/agentes | grep -q "Cliente e2e (conectado)"'
# 13b. «Conecta tu IA»: botón en la portada, el editor y Aspecto; página con la dirección del conector
ok "Conecta tu IA: botón en la portada del panel" 'curl -s $R -b $J1 $P/ | grep -q "class=\"boton boton-ia\" href=\"/ia\">🤖 Conecta tu IA"'
ok "Conecta tu IA: botón en el editor y en Aspecto" 'for pg in /post/nuevo /aspecto; do curl -s $R -b $J1 $P/b/prueba$pg | grep -q "pestana-ia\" href=\"/b/prueba/agentes\">🤖 Conecta tu IA" || exit 1; done'
ok "Conecta tu IA: /ia carga con la URL del conector, Copiar y vídeo" 'p=$(curl -s $R -b $J1 $P/ia); echo "$p" | grep -q "<code class=\"url-conector\" id=\"url-conector\">$P/mcp</code>" && echo "$p" | grep -q "data-copiar=\"#url-conector\">Copiar" && echo "$p" | grep -q "conecta-tu-ia.mp4" && echo "$p" | grep -q "Cliente e2e (conectado)"'
ok "Conecta tu IA: la del blog, con pestañas Claude/ChatGPT y tokens plegados" 'p=$(curl -s $R -b $J1 $P/b/prueba/agentes); echo "$p" | grep -q "$P/mcp</code>" && echo "$p" | grep -q "for=\"ia-chatgpt\">ChatGPT" && echo "$p" | grep -q "<details class=\"carta avanzado-ia\">"'
ok "Conecta tu IA: ejemplos para copiar (entrada, colores, cabecera, comentarios)" 'p=$(curl -s $R -b $J1 $P/ia); for e in "viaje a Asturias" "colores otoñales" "foto de mi perro como cabecera" "comentarios pendientes"; do echo "$p" | grep -q "data-copiar-texto=\"[^\"]*$e" || exit 1; done'
ok "Conecta tu IA: la URL del conector es la que anuncia OAuth" 'curl -s $R $P/.well-known/oauth-protected-resource | grep -q "\"resource\":\"$P/mcp\""'
ok "Conecta tu IA: subtítulos y JS servidos" '[ "$(code $P/static/conecta-tu-ia.vtt)" = 200 ] && curl -s $R $P/static/conecta-tu-ia.vtt | head -1 | grep -q WEBVTT && [ "$(code $P/static/conecta.js)" = 200 ]'
ok "Conecta tu IA: sin sesión, a entrar" '[ "$(code $P/ia)" = 303 ]'
OTID=$(curl -s $R -b $J1 $P/b/prueba/agentes | grep -o 'agentes/[0-9]*/revocar' | head -1 | cut -d/ -f2)
ok "Desconectar desde /ia vuelve a /ia" '[ "$(curl -s $R -b $J1 -o /dev/null -w "%{redirect_url}" -X POST $P/b/prueba/agentes/$OTID/revocar -d csrf=$T -d volver=ia)" = "$P/ia" ]'
ok "OAuth: desconectar corta el acceso y la renovación" '[ "$(mcpcode $AT2 "$PING")" = 401 ]'
# 13c. una conexión para todos los blogs del usuario: el agente elige el blog en cada llamada
T=$(csrf $J1)
code -b $J1 -X POST $P/blogs/nuevo -d csrf=$T -d nombre=segundo --data-urlencode "titulo=Segundo blog" >/dev/null
ok "OAuth: la pantalla ofrece todos mis blogs" 'curl -s $R -b $J1 "$P/oauth/autorizar?$AQ" | grep -q "<option value=\"\*\" selected>Todos mis blogs"'
CHT=$(curl -s $R -b $J1 -o /dev/null -w "%{redirect_url}" -X POST $P/oauth/autorizar -d "csrf=$T&client_id=$CID&redirect_uri=https%3A%2F%2Fcliente.example%2Fcb&code_challenge=$CH&state=xyz&scope=entradas&resource=&blog=*&p_entradas=on&p_aspecto=on&accion=autorizar" | grep -o 'code=[a-f0-9]*' | cut -d= -f2)
ATT=$(tok -d grant_type=authorization_code -d code=$CHT -d client_id=$CID -d redirect_uri=https://cliente.example/cb -d code_verifier=$VER | grep -o '"access_token":"[^"]*"' | cut -d'"' -f4)
ok "todos los blogs: código -> token" '[ -n "$ATT" ]'
ok "todos los blogs: herramientas con el argumento blog obligatorio y listar_blogs" 'l=$(mcp $ATT "$LIST"); echo "$l" | grep -q listar_blogs && echo "$l" | grep -q "\"required\":\[\"blog\",\"titulo\",\"texto\"\]" && echo "$l" | grep -q cambiar_aspecto && ! echo "$l" | grep -q moderar_comentario'
ok "todos los blogs: listar_blogs da los dos" 'r=$(mcp $ATT "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"listar_blogs\",\"arguments\":{}}}"); echo "$r" | grep -q "segundo" && echo "$r" | grep -q "prueba"'
ok "todos los blogs: las instrucciones nombran los blogs" 'mcp $ATT "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-06-18\",\"capabilities\":{},\"clientInfo\":{\"name\":\"e2e\",\"version\":\"1\"}}}" | grep -q "Segundo blog"'
ok "todos los blogs: sin blog pide elegirlo" 'mcp $ATT "{\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"tools/call\",\"params\":{\"name\":\"crear_entrada\",\"arguments\":{\"titulo\":\"x\",\"texto\":\"x\"}}}" | grep -q "Indica con qué blog"'
ok "todos los blogs: un blog que no es suyo da error" 'mcp $ATT "{\"jsonrpc\":\"2.0\",\"id\":5,\"method\":\"tools/call\",\"params\":{\"name\":\"ver_blog\",\"arguments\":{\"blog\":\"noexiste\"}}}" | grep -q "No puedes trabajar con ese blog"'
ok "todos los blogs: crea la entrada en el blog elegido" 'mcp $ATT "{\"jsonrpc\":\"2.0\",\"id\":6,\"method\":\"tools/call\",\"params\":{\"name\":\"crear_entrada\",\"arguments\":{\"blog\":\"segundo\",\"titulo\":\"Hola desde todos\",\"texto\":\"x\",\"publicar\":true}}}" | grep -q "\"isError\":false" && curl -s $R http://segundo.localhost:8080/ | grep -q "Hola desde todos" && ! curl -s $R http://prueba.localhost:8080/ | grep -q "Hola desde todos"'
ok "todos los blogs: un permiso no concedido sigue fuera" 'mcp $ATT "{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"tools/call\",\"params\":{\"name\":\"listar_comentarios\",\"arguments\":{\"blog\":\"prueba\"}}}" | grep -q "no está permitida"'
SUBT=$(mcp $ATT '{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"preparar_subida","arguments":{"blog":"segundo"}}}' | grep -o "$P/mcp/subir/[0-9a-f.]*" | head -1)
ok "todos los blogs: la subida va al blog elegido" '[ -n "$SUBT" ] && printf "GIF89a\001\000\001\000\200\000\000\000\000\000\377\377\377!\371\004\001\000\000\000\000,\000\000\000\000\001\000\001\000\000\002\002D\001\000;" > $S/todosblogs.gif && curl -s $R -T $S/todosblogs.gif "$SUBT/" | grep -q "todosblogs" && mcp $ATT "{\"jsonrpc\":\"2.0\",\"id\":9,\"method\":\"tools/call\",\"params\":{\"name\":\"listar_imagenes\",\"arguments\":{\"blog\":\"segundo\"}}}" | grep -q todosblogs && ! mcp $ATT "{\"jsonrpc\":\"2.0\",\"id\":10,\"method\":\"tools/call\",\"params\":{\"name\":\"listar_imagenes\",\"arguments\":{\"blog\":\"prueba\"}}}" | grep -q todosblogs'
ok "todos los blogs: /ia la enseña" 'curl -s $R -b $J1 $P/ia | grep -q "en todos tus blogs"'
TTID=$(curl -s $R -b $J1 $P/ia | grep -o '/ia/[0-9]*/revocar' | head -1 | cut -d/ -f3)
ok "todos los blogs: desconectar desde /ia" '[ -n "$TTID" ] && [ "$(curl -s $R -b $J1 -o /dev/null -w "%{redirect_url}" -X POST $P/ia/$TTID/revocar -d csrf=$T)" = "$P/ia" ] && [ "$(mcpcode $ATT "$PING")" = 401 ]'
# 14. categorías
T=$(csrf $J1)
loc=$(curl -s $R -b $J1 -o /dev/null -w "%{redirect_url}" -X POST $P/b/prueba/post/nuevo -d csrf=$T --data-urlencode "titulo=Entreno del martes" -d formato=markdown -d texto=patadas --data-urlencode "categorias=Kung fu, Personal" -d accion=publicar)
CPID=$(echo "$loc" | grep -o 'post/[0-9]*' | cut -d/ -f2)
ok "categorías guardadas en el editor" 'curl -s $R -b $J1 $P/b/prueba/post/$CPID | grep -q "value=\"Kung fu, Personal\""'
ok "página de la categoría" 'curl -s $R http://prueba.localhost:8080/categoria/kung-fu/ | grep -q "Entreno del martes"'
ok "la entrada enlaza su categoría" 'curl -s $R http://prueba.localhost:8080/ | grep -q "href=\"/categoria/personal/\""'
ok "lista de categorías en el lateral" 'curl -s $R http://prueba.localhost:8080/ | grep -A3 "<h3>Categorías</h3>" | grep -q "Kung fu"'
ok "otra entrada no sale en la categoría" '! curl -s $R http://prueba.localhost:8080/categoria/kung-fu/ | grep -q "Primera entrada"'
CATID=$(curl -s $R -b $J1 $P/b/prueba/ajustes | grep -o 'categorias/[0-9]*/renombrar' | head -1 | cut -d/ -f2)
code -b $J1 -X POST $P/b/prueba/categorias/$CATID/renombrar -d csrf=$T --data-urlencode "nombre=Artes marciales" >/dev/null
ok "renombrar categoría cambia su página" '[ "$(code http://prueba.localhost:8080/categoria/artes-marciales/)" = 200 ] && [ "$(code http://prueba.localhost:8080/categoria/kung-fu/)" = 404 ]'
code -b $J1 -X POST $P/b/prueba/categorias/$CATID/borrar -d csrf=$T >/dev/null
ok "borrar categoría no borra la entrada" '[ "$(code http://prueba.localhost:8080/categoria/artes-marciales/)" = 404 ] && curl -s $R http://prueba.localhost:8080/ | grep -q "Entreno del martes"'
pg=$(curl -s $R -b $J1 -X POST $P/b/prueba/agentes -d csrf=$T -d nombre=cat -d p_entradas=on)
TOKC=$(echo "$pg" | grep -o 'zl_[a-f0-9]\{40\}' | head -1)
ok "MCP crea entrada con categorías" 'mcp $TOKC "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"crear_entrada\",\"arguments\":{\"titulo\":\"Lledias avanza\",\"texto\":\"x\",\"publicar\":true,\"categorias\":[\"Lledias\"]}}}" | grep -q publicado && curl -s $R http://prueba.localhost:8080/categoria/lledias/ | grep -q "Lledias avanza"'
ok "MCP lista categorías y filtra" 'mcp $TOKC "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"listar_categorias\"}}" | grep -q "Lledias" && l=$(mcp $TOKC "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/call\",\"params\":{\"name\":\"listar_entradas\",\"arguments\":{\"categoria\":\"lledias\"}}}") && echo "$l" | grep -q "Lledias avanza" && ! echo "$l" | grep -q "Entreno"'
# 15. «Seguir leyendo» (extended entry)
T=$(csrf $J1)
loc=$(curl -s $R -b $J1 -o /dev/null -w "%{redirect_url}" -X POST $P/b/prueba/post/nuevo -d csrf=$T --data-urlencode "titulo=Post largo" -d formato=markdown --data-urlencode $'texto=El gancho del principio\n\n<!--more-->\n\nEl resto escondido' -d accion=publicar)
LPID=$(echo "$loc" | grep -o 'post/[0-9]*' | cut -d/ -f2)
portada=$(curl -s $R http://prueba.localhost:8080/)
ok "portada: solo el comienzo y el enlace" 'echo "$portada" | grep -q "El gancho del principio" && ! echo "$portada" | grep -q "El resto escondido" && echo "$portada" | grep -q "Seguir leyendo «Post largo»"'
lurl=$(echo "$portada" | grep -o 'href="[^"]*#seguir-leyendo"' | head -1 | sed 's/href="//;s/#seguir-leyendo"//')
ok "la entrada tiene el texto completo" 'p=$(curl -s $R "http://prueba.localhost:8080$lurl"); echo "$p" | grep -q "El gancho" && echo "$p" | grep -q "El resto escondido" && echo "$p" | grep -q "id=\"seguir-leyendo\""'
ok "el editor conserva la marca" 'curl -s $R -b $J1 $P/b/prueba/post/$LPID | grep -q "&lt;!--more--&gt;"'
ok "el feed lleva el texto completo" 'curl -s $R http://prueba.localhost:8080/feed.xml | grep -q "El resto escondido"'
# 16. cambiar la dirección de una entrada publicada
loc=$(curl -s $R -b $J1 -o /dev/null -w "%{redirect_url}" -X POST $P/b/prueba/post/nuevo -d csrf=$T --data-urlencode "titulo=Enlaza" -d formato=html --data-urlencode "texto=<p><a href=\"http://prueba.localhost:8080$lurl\">absoluto</a> y <a href=\"$lurl\">relativo</a></p>" -d accion=publicar)
EPID=$(echo "$loc" | grep -o 'post/[0-9]*' | cut -d/ -f2)
code -b $J1 -X POST $P/b/prueba/post/$LPID -d csrf=$T --data-urlencode "titulo=Post largo" -d formato=markdown --data-urlencode $'texto=El gancho del principio\n\n<!--more-->\n\nEl resto escondido' -d slug=post-mudado -d accion=publicar >/dev/null
nurl=$(echo "$lurl" | sed 's#/[^/]*\.html$#/post-mudado.html#')
ok "la entrada está en su dirección nueva" 'curl -s $R "http://prueba.localhost:8080$nurl" | grep -q "El resto escondido"'
ok "la dirección vieja lleva a la nueva" 'curl -s $R "http://prueba.localhost:8080$lurl" | grep -q "url=http://prueba.localhost:8080$nurl"'
ok "los enlaces internos se actualizan" 'e=$(curl -s $R -b $J1 $P/b/prueba/post/$EPID); echo "$e" | grep -q "prueba.localhost:8080$nurl" && ! echo "$e" | grep -q "$lurl"'
ok "la vieja no queda en la portada" '! curl -s $R http://prueba.localhost:8080/ | grep -q "$lurl"'
code -b $J1 -X POST $P/b/prueba/post/$LPID -d csrf=$T --data-urlencode "titulo=Post largo" -d formato=markdown -d texto=x -d accion=publicar >/dev/null
ok "guardar sin tocar la dirección la mantiene" '[ "$(code http://prueba.localhost:8080$nurl)" = 200 ]'
r=$(mcp $TOKC "{\"jsonrpc\":\"2.0\",\"id\":160,\"method\":\"tools/call\",\"params\":{\"name\":\"editar_entrada\",\"arguments\":{\"id\":$LPID,\"slug\":\"mudado-por-la-ia\"}}}")
murl=$(echo "$lurl" | sed 's#/[^/]*\.html$#/mudado-por-la-ia.html#')
ok "MCP: editar_entrada cambia la dirección y avisa de la anterior" 'echo "$r" | grep -q "mudado-por-la-ia.html" && echo "$r" | grep -q "url_anterior" && echo "$r" | grep -q "post-mudado.html"'
ok "MCP: la entrada está en la dirección nueva" 'curl -s $R "http://prueba.localhost:8080$murl" | grep -q "<p>x</p>"'
ok "MCP: la dirección anterior redirige a la nueva" 'curl -s $R "http://prueba.localhost:8080$nurl" | grep -q "url=http://prueba.localhost:8080$murl"'
ok "MCP: editar sin slug no mueve la entrada" 'mcp $TOKC "{\"jsonrpc\":\"2.0\",\"id\":161,\"method\":\"tools/call\",\"params\":{\"name\":\"editar_entrada\",\"arguments\":{\"id\":$LPID,\"titulo\":\"Post largo renombrado\"}}}" | grep -q "mudado-por-la-ia.html" && [ "$(code http://prueba.localhost:8080$murl)" = 200 ]'
# 17. recuperar contraseña con antispam
ok "recuperar sin token no envía" 'curl -s $R -X POST $P/recuperar -H "$O" -d email=roge@example.com | grep -q "no es válido"'
n0=$(grep -c "/restablecer?t=" data/correo-saliente.log)
ok "recuperar con token envía el enlace" 'curl -s $R -X POST $P/recuperar -H "$O" -d token=$QT1 -d pow=$WQ1 -d email=roge@example.com | grep -q "Revisa tu correo" && [ "$(grep -c "/restablecer?t=" data/correo-saliente.log)" = $((n0+1)) ]'
recalc
ok "el monitor cuenta los rechazos del registro" 'curl -s $R -b $J1 $P/admin/monitor | grep -q "registro: sin token"'
# 18. estadísticas: baliza de visitas en las páginas y página para quien escribe el blog
ok "las páginas llevan la baliza de visitas" 'curl -s $R http://prueba.localhost:8080/ | grep -q "<img src=\"/zl-visita.gif?p=/&amp;s=o&amp;t=c\"" && curl -s $R "http://prueba.localhost:8080$murl" | grep -q "zl-visita.gif?p=$murl&amp;s=m&amp;t=o\""'
ok "la 404 no lleva baliza" '! curl -s $R http://prueba.localhost:8080/404.html | grep -q "zl-visita"'
ok "la imagen de la baliza existe" '[ "$(code http://prueba.localhost:8080/zl-visita.gif)" = 200 ]'
ok "página de estadísticas del blog" 'e=$(curl -s $R -b $J1 $P/b/prueba/estadisticas); echo "$e" | grep -q "Visitas por día" && echo "$e" | grep -q "Lo más leído"'
ok "enlace a estadísticas en el panel del blog" 'curl -s $R -b $J1 $P/b/prueba | grep -q "/b/prueba/estadisticas"'
ok "sin sesión no se ven las estadísticas" '[ "$(code $P/b/prueba/estadisticas)" != 200 ]'
# monitor: casilla «Ocultar robots», marcada por defecto (?robots=1 o desmarcarla los muestra)
ok "monitor con la casilla de ocultar robots (sin JS en línea, que la CSP bloquea)" 'm=$(curl -s $R -b $J1 $P/admin/monitor); echo "$m" | grep -q "name=\"robots\" value=\"0\"" && echo "$m" | grep -q "data-auto" && ! echo "$m" | grep -q " on[a-z]*=\""'
ok "monitor: por defecto oculta los robots (casilla marcada)" 'm=$(curl -s $R -b $J1 $P/admin/monitor); echo "$m" | grep -q "value=\"0\" checked" && ! echo "$m" | grep -q "Peticiones de robots hoy" && echo "$m" | grep -q "name=\"filtro\" value=\"1\""'
ok "monitor: ?robots=0 también oculta" 'curl -s $R -b $J1 "$P/admin/monitor?robots=0" | grep -q "value=\"0\" checked"'
ok "monitor: desmarcar la casilla (filtro=1 sin robots) muestra los robots" 'm=$(curl -s $R -b $J1 "$P/admin/monitor?filtro=1"); ! echo "$m" | grep -q "value=\"0\" checked" && echo "$m" | grep -q "Peticiones de robots hoy" && echo "$m" | grep -q "tipo=editores&\(amp;\)\{0,1\}robots=1"'
# desde qué país se conectan (en local la IP no tiene país: solo se mira que esté la columna)
ok "administración: columna «Se conecta desde» en blogs y usuarios" 'curl -s $R -b $J1 $P/admin | grep -q "Se conecta desde" && curl -s $R -b $J1 $P/admin/usuarios | grep -q "Se conecta desde"'
# copia precalculada del monitor (cada 5 min y con «Recalcular ahora»), privada
ok "monitor: dice cuándo se calculó y tiene «Recalcular ahora»" 'm=$(curl -s $R -b $J1 $P/admin/monitor); echo "$m" | grep -q "Actualizado hace" && echo "$m" | grep -q "action=\"/admin/monitor/recalcular\""'
ok "monitor: recalcular solo admins y con CSRF" '[ "$(code -b $J2 -X POST $P/admin/monitor/recalcular -d csrf=$T2)" = 403 ] && [ "$(code -b $J1 -X POST $P/admin/monitor/recalcular -d csrf=malo)" = 400 ]'
ok "monitor: recalcular vuelve a la misma vista y no a otro sitio" '[ "$(curl -s $R -b $J1 -o /dev/null -w "%{redirect_url}" -X POST $P/admin/monitor/recalcular -d csrf=$(csrf $J1) --data-urlencode "volver=tipo=editores&robots=1")" = "$P/admin/monitor?tipo=editores&robots=1" ] && [ "$(curl -s $R -b $J1 -o /dev/null -w "%{redirect_url}" -X POST $P/admin/monitor/recalcular -d csrf=$(csrf $J1) --data-urlencode "volver=//evil.example/x")" = "$P/admin/monitor" ]'
ok "monitor: la copia está en data/ solo para el servicio, nada en los blogs" '[ "$(stat -c %a data/monitor.json 2>/dev/null || stat -f %Lp data/monitor.json)" = 600 ] && ! find data/sites data/portada -name "monitor*" | grep -q .'
ok "monitor: private, no-store" 'curl -s $R -b $J1 -D - -o /dev/null $P/admin/monitor | tr -d "\r" | grep -qi "^cache-control: private, no-store"'
ok "monitor: ?robots=1 muestra los robots" 'curl -s $R -b $J1 "$P/admin/monitor?robots=1" | grep -q "Peticiones de robots hoy"'
# espacio en disco: discos (statvfs), desglose y lo que ocupa cada blog (calculado aparte)
ok "monitor: tarjeta del disco con su barra" 'm=$(curl -s $R -b $J1 $P/admin/monitor); echo "$m" | grep -q "Disco del servidor" && echo "$m" | grep -q "class=\"disco-barra\"" && echo "$m" | grep -q "href=\"/admin/espacio\""'
ok "admin: pestaña Espacio" 'curl -s $R -b $J1 $P/admin | grep -q "href=\"/admin/espacio\">Espacio<"'
ok "espacio: solo administradores" '[ "$(code -b $J2 $P/admin/espacio)" = 403 ] && [ "$(code -b $J2 -X POST $P/admin/espacio/recalcular -d csrf=$T2)" = 403 ]'
ok "espacio: recalcular sin CSRF no vale" '[ "$(code -b $J1 -X POST $P/admin/espacio/recalcular -d csrf=malo)" = 400 ]'
ok "espacio: recalcular y ver cada blog" '[ "$(code -b $J1 -X POST $P/admin/espacio/recalcular -d csrf=$T)" = 303 ] && e=$(curl -s $R -b $J1 $P/admin/espacio) && echo "$e" | grep -q "calculado hace" && echo "$e" | grep -q "HTML generado de los blogs" && echo "$e" | grep -q "Base de datos" && echo "$e" | grep -q "<a href=\"/b/prueba\">prueba</a>" && echo "$e" | grep -q "class=\"suma\""'
ok "monitor: sin fichero de copia, «Todavía no hay ninguna copia» en rojo" 'curl -s $R -b $J1 $P/admin/monitor | grep -q "copia copia-vieja\">Todavía no hay ninguna copia"'
echo "$(( $(date +%s) - 3600 )) $(date -u +%FT%T+00:00) bd=120M medios-nuevos=35M" > data/ultima-copia
ok "monitor y espacio: última copia hace 1 h, con su resumen" 'curl -s $R -b $J1 $P/admin/monitor | grep -q "class=\"copia\">Última copia a claudiobox: <b>hace 1 h</b> <span class=\"ayuda\">(bd=120M medios-nuevos=35M)" && curl -s $R -b $J1 $P/admin/espacio | grep -q "Última copia a claudiobox: <b>hace 1 h"'
echo "$(( $(date +%s) - 3 * 86400 )) x bd=1M" > data/ultima-copia
ok "copia de hace 3 días, en rojo" 'curl -s $R -b $J1 $P/admin/monitor | grep -q "copia copia-vieja\">Última copia a claudiobox: <b>hace 3 días"'
rm -f data/ultima-copia
ok "espacio: se ordena por columnas" 'curl -s $R -b $J1 "$P/admin/espacio?orden=media" | grep -q "href=\"?orden=media\" class=\"activo\""'
ok "estadísticas del blog: «Tu blog ocupa»" 'curl -s $R -b $J1 $P/b/prueba/estadisticas | grep -q "Tu blog ocupa <b>[0-9]"'
# 19. importar de Facebook: zip FALSO hecho aquí (texto en UTF-8 metido en latin-1, como lo escribe Facebook)
python3 -I - "$S/fb.zip" <<'EOF'
import json, struct, sys, zipfile, zlib
def fb(s): return s.encode("utf-8").decode("latin-1")   # «á» -> «Ã¡»
def png(w, h):
    raw = b"".join(b"\0" + b"\xff\x80\x00" * w for _ in range(h))
    ch = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xffffffff)
    return b"\x89PNG\r\n\x1a\n" + ch(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + ch(b"IDAT", zlib.compress(raw)) + ch(b"IEND", b"")
M = "your_facebook_activity/posts/media/Fotos_1/"
posts = [
  {"timestamp": 1431000000, "title": fb("Usuaria Falsa ha actualizado su estado."),
   "data": [{"post": fb("Día de playa en Llanes con @[100001:Amiga Falsa]\n\nMirad qué ola: https://ejemplo.org/ola?fbclid=XYZ")}],
   "attachments": [{"data": [{"media": {"uri": M + "foto1.png", "description": fb("¡Qué agua!")}}]}]},
  {"timestamp": 1431100000, "data": [{"post": fb("Vídeo de las olas")}],
   "attachments": [{"data": [{"media": {"uri": M + "video1.mp4"}}]}]},
  {"timestamp": 1431200000, "title": "Usuaria Falsa ha compartido un enlace.",
   "attachments": [{"data": [{"external_context": {"url": "https://l.facebook.com/l.php?u=https%3A%2F%2Fejemplo.org%2Farticulo&h=AT1", "name": fb("Un artículo de ejemplo")}}]}]},
  {"timestamp": 1431300000, "title": "Usuaria Falsa ha actualizado su foto del perfil.",
   "attachments": [{"data": [{"media": {"uri": M + "perfil.png"}}]}]},
  {"timestamp": 1431400000, "title": fb("Usuaria Falsa está con Amiga Falsa."), "tags": [{"name": "Amiga Falsa"}]},
  {"timestamp": 1431500000, "data": [{"post": "<script>alert(1)</script> Texto con codigo"}]},
]
with zipfile.ZipFile(sys.argv[1], "w", zipfile.ZIP_DEFLATED) as z:
    z.writestr("your_facebook_activity/posts/your_posts__check_ins__photos_and_videos_1.json", json.dumps(posts))
    z.writestr(M + "foto1.png", png(4, 3))
    z.writestr(M + "perfil.png", png(2, 2))
    z.writestr(M + "video1.mp4", b"\0\0\0\x18ftypmp42" + b"\0" * 200)
    z.writestr("your_facebook_activity/comments_and_reactions/comments.json", json.dumps([{"timestamp": 1431000001, "data": [{"comment": {"comment": "COMENTARIO-AJENO", "author": "Otra Persona"}}]}]))
    z.writestr("your_facebook_activity/posts/other_people's_posts_to_your_timeline.json", json.dumps([{"timestamp": 1431000002, "data": [{"post": "PUBLICACION-AJENA"}]}]))
    z.writestr("../../zl-zip-slip.txt", "fuera")
EOF
T=$(csrf $J1)
ok "sección Importar en el panel del blog, con Facebook, X y WordPress" 'curl -s $R -b $J1 $P/b/prueba | grep -q "/b/prueba/importar\"" && i=$(curl -s $R -b $J1 $P/b/prueba/importar); echo "$i" | grep -q "/b/prueba/importar/facebook" && echo "$i" | grep -q "/b/prueba/importar/twitter" && echo "$i" | grep -q "/b/prueba/importar/wordpress" && echo "$i" | grep -q "Descargar un archivo de tus datos" && echo "$i" | grep -q "Herramientas → Exportar"'
ok "red desconocida -> 404" '[ "$(code -b $J1 $P/b/prueba/importar/myspace)" = 404 ]'
ok "página de importar con las instrucciones y el JS aparte" 'i=$(curl -s $R -b $J1 $P/b/prueba/importar/facebook); echo "$i" | grep -q "Descargar tu información" && echo "$i" | grep -q "/static/importar.js" && ! echo "$i" | grep -q " on[a-z]*=\"" && ! echo "$i" | grep -q "<script>"'
ok "importar.js se sirve" '[ "$(code $P/static/importar.js)" = 200 ]'
ok "subir sin CSRF -> 400" '[ "$(code -b $J1 -F csrf=malo -F archivo=@$S/fb.zip $P/b/prueba/importar/facebook/subir)" = 400 ]'
ok "subir sin sesión no entra" 'curl -s $R -o /dev/null -w "%{http_code} %{redirect_url}" -F csrf=$T -F archivo=@$S/fb.zip $P/b/prueba/importar/facebook/subir | grep -q "^40[13]\|/entrar"'
echo "esto no es un zip" > $S/falso.zip
ok "lo que no es un zip se rechaza" 'curl -s $R -b $J1 -F csrf=$T -F archivo=@$S/falso.zip $P/b/prueba/importar/facebook/subir | grep -q "no es un fichero zip"'
ok "subir el zip" '[ "$(code -b $J1 -F csrf=$T -F archivo=@$S/fb.zip $P/b/prueba/importar/facebook/subir)" = 303 ]'
V=$(curl -s $R -b $J1 $P/b/prueba/importar/facebook)
ok "vista previa con las tildes bien" 'echo "$V" | grep -q "Día de playa en Llanes con Amiga Falsa" && ! echo "$V" | grep -q "Ã"'
ok "vista previa: foto de perfil y «está con» sin marcar" 'echo "$V" | grep -q "Fuera: cambio de foto del perfil" && echo "$V" | grep -q "Fuera: solo dice con quién estabas"'
ok "vista previa: 4 marcadas de 6" '[ "$(echo "$V" | grep -c "name=\"p\" value=\"fb-")" = 6 ] && [ "$(echo "$V" | grep -o "value=\"fb-[0-9a-f]*\" id=\"p-[0-9]*\" checked" | wc -l | tr -d " ")" = 4 ]'
ok "no lee comentarios ni publicaciones de otras personas" '! echo "$V" | grep -q "COMENTARIO-AJENO\|PUBLICACION-AJENA"'
FBK=$(echo "$V" | grep -o "value=\"fb-[0-9a-f]*\" id=\"p-[0-9]*\" checked" | sed 's/value="//;s/".*//' | sed 's/^/-d p=/' | tr '\n' ' ')
ok "importar sin CSRF -> 400" '[ "$(code -b $J1 -X POST $P/b/prueba/importar/facebook/importar -d csrf=malo -d estado=publicar $FBK)" = 400 ]'
ok "importar las marcadas, publicadas" '[ "$(code -b $J1 -X POST $P/b/prueba/importar/facebook/importar -d csrf=$T -d estado=publicar $FBK)" = 303 ]'
fbfin(){ for i in $(seq 1 40); do curl -s $R -b $J1 $P/b/prueba/importar/facebook | grep -q "Importación terminada" && return 0; sleep 0.5; done; return 1; }
ok "la importación termina" 'fbfin'
ok "4 entradas importadas, 2 medios" 'v=$(curl -s $R -b $J1 $P/b/prueba/importar/facebook); echo "$v" | grep -q "4 entradas nuevas publicadas" && echo "$v" | grep -q "Fotos y vídeos: 2"'
FP=$(curl -s $R http://prueba.localhost:8080/2015/05/dia-de-playa-en-llanes-con-amiga-falsa.html)
ok "entrada con su fecha original y su texto" 'echo "$FP" | grep -q "7 de mayo de 2015" && echo "$FP" | grep -q "Día de playa en Llanes con Amiga Falsa" && echo "$FP" | grep -q "¡Qué agua!"'
ok "la mención queda como texto, sin enlace a Facebook" '! echo "$FP" | grep -q "facebook.com\|@\[" && echo "$FP" | grep -q "con Amiga Falsa"'
ok "enlace del texto sin fbclid" 'echo "$FP" | grep -q "href=\"https://ejemplo.org/ola\""'
FIMG=$(echo "$FP" | grep -o "http://prueba.localhost:8080/imagenes/2015/05/[^\"]*\.png" | head -1)
ok "la foto está en la galería del blog" '[ -n "$FIMG" ] && [ "$(code $FIMG)" = 200 ] && curl -s $R -b $J1 $P/b/prueba/imagenes | grep -q "imagenes/2015/05/dia-de-playa"'
VP=$(curl -s $R http://prueba.localhost:8080/2015/05/video-de-las-olas.html)
FVID=$(echo "$VP" | grep -o "http://prueba.localhost:8080/imagenes/2015/05/[^\"#]*\.mp4" | head -1)
ok "el vídeo está en la entrada y en el blog" 'echo "$VP" | grep -q "<video" && [ -n "$FVID" ] && [ "$(code $FVID)" = 200 ]'
ok "el enlace compartido queda como enlace" 'curl -s $R http://prueba.localhost:8080/2015/05/un-articulo-de-ejemplo.html | grep -q "href=\"https://ejemplo.org/articulo\""'
ok "sin <script> en lo importado" 'f=$(find data/sites/prueba/2015/05 -name "*texto-con-codigo.html"); [ -n "$f" ] && grep -q "Texto con codigo" $f && ! grep -q "<script>alert" $f'
ok "sin datos de terceros ni zip-slip" '! grep -rq "COMENTARIO-AJENO\|PUBLICACION-AJENA" data/sites/prueba && [ ! -e ../zl-zip-slip.txt ] && [ ! -e zl-zip-slip.txt ] && [ -z "$(find data -name "zl-zip-slip*")" ]'
ok "los zips se borran al terminar" '[ -z "$(find data/importaciones -name "*.zip" 2>/dev/null)" ]'
n_antes=$(find data/sites/prueba/2015 -name "*.html" | wc -l)
code -b $J1 -F csrf=$T -F archivo=@$S/fb.zip $P/b/prueba/importar/facebook/subir >/dev/null
V2=$(curl -s $R -b $J1 $P/b/prueba/importar/facebook)
ok "el mismo zip otra vez: salen como ya importadas" '[ "$(echo "$V2" | grep -c "etiqueta pub\">ya importada")" = 4 ] && ! echo "$V2" | grep -q "checked data-propuesta"'
code -b $J1 -X POST $P/b/prueba/importar/facebook/importar -d csrf=$T -d estado=publicar $FBK >/dev/null
ok "importar dos veces no duplica" 'fbfin && curl -s $R -b $J1 $P/b/prueba/importar/facebook | grep -q "0 entradas nuevas publicadas, 4 ya estaban importadas" && [ "$(find data/sites/prueba/2015 -name "*.html" | wc -l)" = "$n_antes" ]'
# 19b. filtros de la importación (por tipo, por palabra, por fecha) con otro zip FALSO
python3 -I - "$S/fbf.zip" <<'EOF'
import json, struct, sys, zipfile, zlib
def fb(s): return s.encode("utf-8").decode("latin-1")
def png(w, h):
    raw = b"".join(b"\0" + b"\x10\x90\x40" * w for _ in range(h))
    ch = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xffffffff)
    return b"\x89PNG\r\n\x1a\n" + ch(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + ch(b"IDAT", zlib.compress(raw)) + ch(b"IEND", b"")
M = "your_facebook_activity/posts/media/Fotos_2/"
enl = lambda u, n: [{"data": [{"external_context": {"url": u, "name": fb(n)}}]}]
posts = [
  {"timestamp": 1460000000, "data": [{"post": fb("Mi gato durmiendo")}], "attachments": [{"data": [{"media": {"uri": M + "gato.png"}}]}]},
  {"timestamp": 1460100000, "attachments": enl("https://ejemplo.org/noticia-filtro", "Noticia compartida sin texto")},
  {"timestamp": 1460200000, "data": [{"post": "Mirad esto"}], "attachments": enl("https://ejemplo.org/otra-filtro", "Otra noticia")},
  {"timestamp": 1460300000, "data": [{"post": fb("¡¡Felicidades, Marta!!")}]},
  {"timestamp": 1460400000, "data": [{"post": fb("FELIZ CUMPLEAÑOS hermano")}]},
  {"timestamp": 1460500000, "data": [{"post": fb("Hoy he subido al Naranco y hacía un día estupendo")}]},
  {"timestamp": 1460600000, "data": [{"post": "Felicitaciones al equipo por el trabajo de este mes"}]},
]
with zipfile.ZipFile(sys.argv[1], "w", zipfile.ZIP_DEFLATED) as z:
    z.writestr("your_facebook_activity/posts/your_posts_1.json", json.dumps(posts))
    z.writestr(M + "gato.png", png(3, 3))
EOF
fbv(){ curl -s $R -b $J1 -G "$P/b/prueba/importar/facebook" "$@"; }
marcadas(){ grep -o "value=\"fb-[0-9a-f]*\" id=\"p-[0-9]*\" checked" | wc -l | tr -d " "; }
code -b $J1 -F csrf=$T -F archivo=@$S/fbf.zip $P/b/prueba/importar/facebook/subir >/dev/null
V=$(fbv)
ok "filtro: paso «¿Qué quieres importar?» con el recuento de cada tipo" 'echo "$V" | grep -q "¿Qué quieres importar?" && echo "$V" | grep -q "Con foto o vídeo (1)" && echo "$V" | grep -q "Solo un enlace, sin apenas texto tuyo (2)" && echo "$V" | grep -q "Con texto tuyo (5)" && echo "$V" | grep -q "entra si cualquiera de sus tipos está marcado"'
ok "filtro: sin filtro entran las 7" 'echo "$V" | grep -q "Se importarán 7 de 7 publicaciones" && [ "$(echo "$V" | marcadas)" = 7 ]'
VF=$(fbv --data-urlencode filtro=1 --data-urlencode foto=1 --data-urlencode texto=1 --data-urlencode "excluir=felicidades, feliz cumpleaños")
ok "filtro: sin enlaces y sin «felicidades» ni «feliz cumpleaños» (mayúsculas, tildes y signos dan igual)" 'echo "$VF" | grep -q "Se importarán 3 de 7 publicaciones" && [ "$(echo "$VF" | marcadas)" = 3 ] && echo "$VF" | grep -q "contiene «felicidades»" && echo "$VF" | grep -q "contiene «feliz cumpleaños»" && echo "$VF" | grep -q "tipo no marcado: solo enlace"'
ok "filtro: «Felicitaciones» no es «felicidades» y la foto con texto entra" 'echo "$VF" | grep -o "value=\"fb-[0-9a-f]*\" id=\"p-[0-9]*\" checked" >/dev/null && echo "$VF" | grep -q "Se quedan fuera, por ejemplo" && echo "$VF" | grep -A3 "Entran, por ejemplo" | grep -q "Mi gato durmiendo\|Felicitaciones al equipo\|Naranco"'
ok "filtro: el formulario recuerda lo elegido" 'echo "$VF" | grep -q "value=\"felicidades, feliz cumpleaños\"" && ! echo "$VF" | grep -q "name=\"enlace\" value=\"1\" checked"'
ok "filtro: solo las que contengan una palabra" 'fbv --data-urlencode solo=naranco | grep -q "Se importarán 1 de 7 publicaciones"'
ok "filtro: por fechas" 'fbv --data-urlencode desde=2016-04-09 --data-urlencode hasta=2016-04-11 | grep -q "Se importarán 3 de 7 publicaciones"'
MINI=$(echo "$V" | grep -o "/b/prueba/importar/facebook/miniatura/[0-9]*/[0-9]*?v=[0-9-]*" | head -1)
ok "vista previa: miniatura de la foto, perezosa, que solo ve quien la subió" '[ -n "$MINI" ] && echo "$V" | grep -q "src=\"$MINI\" alt=\"\" loading=\"lazy\"" && [ "$(curl -s $R -b $J1 -o /dev/null -w "%{http_code} %{content_type}" $P$MINI)" = "200 image/jpeg" ] && c=$(code -b $J2 $P$MINI) && { [ "$c" = 403 ] || [ "$c" = 404 ]; } && [ "$(code $P$MINI)" != 200 ] && [ -n "$(find data/importaciones -path "*miniaturas*" -name "*.jpg")" ]'
ok "vista previa: miniatura de algo que no es foto -> 404" '[ "$(code -b $J1 $P/b/prueba/importar/facebook/miniatura/0/0)" = 404 ] && [ "$(code -b $J1 $P/b/prueba/importar/facebook/miniatura/9/0)" = 404 ]'
ok "vista previa: tipo, si entra o por qué no, tarjeta del enlace" 'echo "$V" | grep -q "class=\"etiqueta\">Con foto<" && echo "$V" | grep -q "class=\"etiqueta\">Enlace<" && echo "$V" | grep -q "class=\"etiqueta\">Texto<" && echo "$VF" | grep -q "etiqueta entra\">Entra<" && echo "$VF" | grep -q "Fuera: contiene «felicidades»" && echo "$V" | grep -q "<span class=\"dominio\">ejemplo.org</span><b>Otra noticia</b>"'
NARANCO=$(echo "$VF" | grep "Naranco" | grep -o "name=\"p\" value=\"fb-[0-9a-f]*\"" | head -1 | sed 's/.*value="//;s/"$//')
code -b $J1 -X POST $P/b/prueba/importar/facebook/importar -d csrf=$T -d estado=publicar -d por_filtro=1 -d filtro=1 -d foto=1 -d texto=1 --data-urlencode "excluir=felicidades, feliz cumpleaños" -d visto=$NARANCO >/dev/null
ok "filtro: importa lo que pasa el filtro menos lo desmarcado a mano" '[ -n "$NARANCO" ] && fbfin && curl -s $R -b $J1 $P/b/prueba/importar/facebook | grep -q "2 entradas nuevas publicadas" && [ "$(find data/sites/prueba/2016/04 -name "*.html" ! -name "index.html" | wc -l | tr -d " ")" = 2 ] && ! grep -rqi "felicidades\|feliz cumple\|naranco" data/sites/prueba/2016'
ok "las miniaturas se borran al terminar" '[ -z "$(find data/importaciones -path "*miniaturas*" 2>/dev/null)" ]'
code -b $J1 -F csrf=$T -F archivo=@$S/fbf.zip $P/b/prueba/importar/facebook/subir >/dev/null
VE=$(fbv --data-urlencode filtro=1 --data-urlencode enlace=1)
ok "filtro: otra vez con solo enlaces, las ya importadas no cuentan" 'echo "$VE" | grep -q "Se importarán 2 de 7 publicaciones" && [ "$(echo "$VE" | grep -c "etiqueta pub\">ya importada")" = 2 ]'
TODAS=$(echo "$VE" | grep -o "name=\"p\" value=\"fb-[0-9a-f]*\"" | sed 's/.*value="//;s/"$//' | sed 's/^/-d p=/' | tr '\n' ' ')
code -b $J1 -X POST $P/b/prueba/importar/facebook/importar -d csrf=$T -d estado=publicar $TODAS >/dev/null
ok "filtro: reimportar todo añade lo que faltaba sin duplicar" 'fbfin && curl -s $R -b $J1 $P/b/prueba/importar/facebook | grep -q "5 entradas nuevas publicadas, 2 ya estaban importadas" && [ "$(find data/sites/prueba/2016/04 -name "*.html" ! -name "index.html" | wc -l | tr -d " ")" = 7 ]'
# 19c. vista previa por páginas (50 en 50), con 120 publicaciones FALSAS
python3 -I - "$S/fbmuchas.zip" <<'EOF'
import json, sys, zipfile
posts = [{"timestamp": 1500000000 + i * 3600, "data": [{"post": "Publicación de prueba número %d con algo de texto" % i}]} for i in range(120)]
posts[-1]["data"][0]["post"] = "Línea uno\nLínea dos\nLínea tres\nLínea cuatro, que solo sale al pulsar ver más " + "bla " * 80
with zipfile.ZipFile(sys.argv[1], "w") as z:
    z.writestr("your_facebook_activity/posts/your_posts_1.json", json.dumps(posts))
EOF
code -b $J1 -F csrf=$T -F archivo=@$S/fbmuchas.zip $P/b/prueba/importar/facebook/subir >/dev/null
VM=$(curl -s $R -b $J1 $P/b/prueba/importar/facebook)
ok "por páginas: 50 en la primera y «Ver más (70 más)»" '[ "$(echo "$VM" | grep -c "name=\"p\" value=\"fb-")" = 50 ] && echo "$VM" | grep -q "pagina=2\">Ver más (70 más)" && echo "$VM" | grep -q "Se importarán 120 de 120"'
ok "por páginas: la tercera trae las 20 últimas, y «Ver más» lleva el filtro" '[ "$(curl -s $R -b $J1 "$P/b/prueba/importar/facebook?pagina=3" | grep -c "name=\"p\" value=\"fb-")" = 20 ] && ! curl -s $R -b $J1 "$P/b/prueba/importar/facebook?pagina=3" | grep -q "id=\"mas-filas\"" && curl -s $R -b $J1 "$P/b/prueba/importar/facebook?filtro=1&texto=1&excluir=n%C3%BAmero%201" | grep -q "filtro=1&amp;texto=1&amp;excluir=n%C3%BAmero%201&amp;pagina=2"'
ok "texto largo: entero, sin cortar" 'echo "$VM" | grep -q "class=\"texto-post\">Línea uno" && echo "$VM" | grep -q "Línea cuatro, que solo sale al pulsar ver más bla bla" && ! echo "$VM" | grep -q "<details class=\"texto-post\""'
code -b $J1 -X POST $P/b/prueba/importar/facebook/cancelar -d csrf=$T >/dev/null
ok "cancelar borra lo subido" '[ -z "$(find data/importaciones -name "parte-*" 2>/dev/null)" ]'
# 20. importar de Twitter/X: archivo FALSO (tweets.js partido en dos, hilo, retuit, respuesta, solo mención, foto y vídeo)
python3 -I - "$S/tw.zip" <<'EOF'
import json, struct, sys, zipfile, zlib
def png(w, h):
    raw = b"".join(b"\0" + b"\x20\x60\xa0" * w for _ in range(h))
    ch = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xffffffff)
    return b"\x89PNG\r\n\x1a\n" + ch(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + ch(b"IDAT", zlib.compress(raw)) + ch(b"IEND", b"")
def js(var, datos): return "window.YTD.%s = %s" % (var, json.dumps(datos, ensure_ascii=False))
t = lambda **k: {"tweet": k}
part0 = [
  t(id_str="1001", created_at="Wed Oct 10 20:19:24 +0000 2018", full_text="Hola desde Llanes &amp; Poo con @amigafalsa https://t.co/abc https://t.co/med",
    entities={"urls": [{"url": "https://t.co/abc", "expanded_url": "https://ejemplo.org/llanes"}], "user_mentions": [{"screen_name": "amigafalsa", "id_str": "5"}]},
    extended_entities={"media": [{"url": "https://t.co/med", "media_url_https": "https://pbs.twimg.com/media/foto1.png", "type": "photo"}]}),
  t(id_str="1002", created_at="Wed Oct 10 20:25:00 +0000 2018", full_text="@usuariafalsa Segunda parte del hilo", in_reply_to_status_id_str="1001", in_reply_to_user_id_str="111"),
  t(id_str="1003", created_at="Thu Oct 11 10:00:00 +0000 2018", full_text="RT @otra: RETUIT-AJENO"),
  t(id_str="1004", created_at="Thu Oct 11 11:00:00 +0000 2018", full_text="@otra Totalmente de acuerdo", in_reply_to_status_id_str="5555", in_reply_to_user_id_str="999"),
  t(id_str="1005", created_at="Thu Oct 11 12:00:00 +0000 2018", full_text="@amigafalsa"),
  t(id_str="1006", created_at="Thu Oct 11 13:00:00 +0000 2018", full_text="Vídeo del mar https://t.co/vid",
    extended_entities={"media": [{"url": "https://t.co/vid", "type": "video"}]}),
]
with zipfile.ZipFile(sys.argv[1], "w", zipfile.ZIP_DEFLATED) as z:
    z.writestr("data/account.js", js("account.part0", [{"account": {"accountId": "111", "username": "usuariafalsa"}}]))
    z.writestr("data/tweets.js", js("tweets.part0", part0))
    z.writestr("data/tweets-part1.js", js("tweets.part1", [t(id_str="1007", created_at="Fri Nov 02 09:00:00 +0000 2018", full_text="Tuit de la segunda parte")]))
    z.writestr("data/tweets_media/1001-foto1.png", png(5, 4))
    z.writestr("data/tweets_media/1006-mar.mp4", b"\0\0\0\x18ftypmp42" + b"\0" * 200)
    z.writestr("data/direct-messages.js", js("direct_messages.part0", [{"dmConversation": {"messages": [{"messageCreate": {"text": "MENSAJE-PRIVADO"}}]}}]))
    z.writestr("data/like.js", js("like.part0", [{"like": {"fullText": "ME-GUSTA-AJENO"}}]))
    z.writestr("data/follower.js", js("follower.part0", [{"follower": {"accountId": "777", "userLink": "https://twitter.com/intent/user?user_id=777"}}]))
    z.writestr("../../zl-zip-slip-tw.txt", "fuera")
EOF
ok "subir el archivo de X" '[ "$(code -b $J1 -F csrf=$T -F archivo=@$S/tw.zip $P/b/prueba/importar/twitter/subir)" = 303 ]'
TV=$(curl -s $R -b $J1 $P/b/prueba/importar/twitter)
ok "X: vista previa con el hilo junto y las entidades deshechas" 'echo "$TV" | grep -q "Hola desde Llanes &amp; Poo con @amigafalsa" && ! echo "$TV" | grep -q "&amp;amp;\|t\.co/" && [ "$(echo "$TV" | grep -c "name=\"p\" value=\"tw-")" = 6 ]'
ok "X: retuit, respuesta y mención sin marcar; 3 marcadas" 'echo "$TV" | grep -q "Fuera: retuit de otra persona" && echo "$TV" | grep -q "Fuera: respuesta a otra persona" && echo "$TV" | grep -q "Fuera: solo menciona a alguien" && [ "$(echo "$TV" | grep -o "value=\"tw-[0-9]*\" id=\"p-[0-9]*\" checked" | wc -l | tr -d " ")" = 3 ]'
ok "X: no lee mensajes, me gusta ni seguidores" '! echo "$TV" | grep -q "MENSAJE-PRIVADO\|ME-GUSTA-AJENO\|user_id=777"'
TWK=$(echo "$TV" | grep -o "value=\"tw-[0-9]*\" id=\"p-[0-9]*\" checked" | sed 's/value="//;s/".*//' | sed 's/^/-d p=/' | tr '\n' ' ')
ok "X: importar las marcadas, publicadas" '[ "$(code -b $J1 -X POST $P/b/prueba/importar/twitter/importar -d csrf=$T -d estado=publicar $TWK)" = 303 ]'
twfin(){ for i in $(seq 1 40); do curl -s $R -b $J1 $P/b/prueba/importar/twitter | grep -q "Importación terminada" && return 0; sleep 0.5; done; return 1; }
ok "X: 3 entradas, foto y vídeo" 'twfin && v=$(curl -s $R -b $J1 $P/b/prueba/importar/twitter); echo "$v" | grep -q "3 entradas nuevas publicadas" && echo "$v" | grep -q "Fotos y vídeos: 2"'
TF=$(find data/sites/prueba/2018/10 -name "hola-desde-llanes*.html" | head -1)
ok "X: el hilo es una entrada con su fecha, el enlace real y la foto" '[ -n "$TF" ] && grep -q "10 de octubre de 2018" $TF && grep -q "Segunda parte del hilo" $TF && grep -q "href=\"https://ejemplo.org/llanes\"" $TF && ! grep -q "t\.co" $TF && grep -q "imagenes/2018/10/hola-desde-llanes[^\"]*/1001-foto1.png" $TF'
ok "X: la mención queda como texto" '[ -n "$TF" ] && grep -q "@amigafalsa" $TF && ! grep -q "twitter.com/amigafalsa\|x.com/amigafalsa" $TF'
ok "X: el vídeo" 'f=$(find data/sites/prueba/2018/10 -name "video-del-mar*.html"); [ -n "$f" ] && grep -q "<video" $f && grep -q "\.mp4" $f'
ok "X: sin retuits ni datos ajenos, sin zip-slip" '! grep -rq "RETUIT-AJENO\|MENSAJE-PRIVADO\|ME-GUSTA-AJENO" data/sites/prueba && [ ! -e ../zl-zip-slip-tw.txt ] && [ -z "$(find data -name "zl-zip-slip*")" ]'
code -b $J1 -F csrf=$T -F archivo=@$S/tw.zip $P/b/prueba/importar/twitter/subir >/dev/null
code -b $J1 -X POST $P/b/prueba/importar/twitter/importar -d csrf=$T -d estado=publicar $TWK >/dev/null
ok "X: importar dos veces no duplica" 'twfin && curl -s $R -b $J1 $P/b/prueba/importar/twitter | grep -q "0 entradas nuevas publicadas, 3 ya estaban importadas"'
# 20b. X con la carpeta ya descomprimida (Safari lo hace): el navegador escoge solo los ficheros que
# hacen falta y los sube en un zip (aquí se hace igual que importar.js). Carpeta FALSA con la forma
# de la de verdad: tuits largos (note-tweet.js), uno editado, de comunidad, artículo y una foto que falta.
ok "X: se puede elegir la carpeta, con su explicación" 'v=$(curl -s $R -b $J1 $P/b/prueba/importar/twitter); echo "$v" | grep -q "webkitdirectory" && echo "$v" | grep -q "no tus mensajes privados"'
XC=$S/xcarpeta/twitter-2026-12-01-falso
python3 -I - "$XC" "$S/xcarpeta.zip" <<'EOF'
import json, os, re, struct, sys, zipfile, zlib
root, out = sys.argv[1], sys.argv[2]
def png(w, h):
    raw = b"".join(b"\0" + b"\x60\x20\xa0" * w for _ in range(h))
    ch = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xffffffff)
    return b"\x89PNG\r\n\x1a\n" + ch(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + ch(b"IDAT", zlib.compress(raw)) + ch(b"IEND", b"")
def js(var, datos): return "window.YTD.%s = %s" % (var, json.dumps(datos, ensure_ascii=False, indent=2))
def escribe(r, d):
    p = os.path.join(root, r); os.makedirs(os.path.dirname(p), exist_ok=True)
    open(p, "wb").write(d if isinstance(d, bytes) else d.encode())
t = lambda **k: {"tweet": {"edit_info": {"initial": {"editTweetIds": [k["id_str"]]}}, "entities": {"urls": [], "user_mentions": [], "hashtags": []}, **k}}
tw = [
  t(id_str="3001", created_at="Mon Jun 05 10:00:00 +0000 2023", full_text="Un tuit larguísimo de verdad que empieza así… https://t.co/n1",
    entities={"urls": [{"url": "https://t.co/n1", "expanded_url": "https://twitter.com/i/web/status/3001"}], "user_mentions": [], "hashtags": []}),
  dict(tweet=dict(id_str="3002", created_at="Tue Jun 06 10:00:00 +0000 2023", full_text="VERSION-CON-ERRATA", edit_info={"initial": {"editTweetIds": ["3002", "3003"]}}, entities={"urls": []})),
  dict(tweet=dict(id_str="3003", created_at="Tue Jun 06 10:05:00 +0000 2023", full_text="Versión corregida del tuit", edit_info={"edit": {"initialTweetId": "3002"}}, entities={"urls": []})),
  t(id_str="3004", created_at="Wed Jun 07 10:00:00 +0000 2023", full_text="Dos fotos y solo llega una https://t.co/m",
    extended_entities={"media": [{"url": "https://t.co/m", "media_url_https": "https://pbs.twimg.com/media/a.jpg", "type": "photo"}, {"url": "https://t.co/m", "media_url_https": "https://pbs.twimg.com/media/b.jpg", "type": "photo"}]}),
  t(id_str="3005", created_at="Thu Jun 08 10:00:00 +0000 2023", full_text="Mi artículo nuevo https://t.co/art"),
]
escribe("Your archive.html", "<html>falso</html>")
escribe("data/README.txt", "falso")
escribe("data/manifest.js", 'window.__THAR_CONFIG = {}')
escribe("data/account.js", js("account.part0", [{"account": {"email": "CORREO-PRIVADO@example.com", "username": "usuariafalsa", "accountId": "111", "accountDisplayName": "Falsa"}}]))
escribe("data/tweets.js", js("tweets.part0", tw))
escribe("data/community-tweet.js", js("community_tweet.part0", [{"tweet": {"id_str": "3006", "created_at": "Fri Jun 09 10:00:00 +0000 2023", "full_text": "Tuit en una comunidad", "community_id_str": "9"}}]))
escribe("data/note-tweet.js", js("note_tweet.part0", [{"noteTweet": {"noteTweetId": "77", "createdAt": "2023-06-05T10:00:01.000Z", "updatedAt": "2023-06-05T10:00:01.000Z",
  "core": {"text": "Un tuit larguísimo de verdad que empieza así y termina con NOTA-COMPLETA y https://t.co/x", "urls": [{"shortUrl": "https://t.co/x", "expandedUrl": "https://ejemplo.org/nota-larga"}], "mentions": [], "hashtags": []}}}]))
escribe("data/article.js", js("article.part0", [{"article": {"id": "555", "title": "Mi artículo en X",
  "content": {"blocks": [{"type": "header-two", "text": "Primera sección"}, {"type": "unstyled", "text": "Texto del ARTICULO-DE-X"}]}}}]))
escribe("data/article-metadata.js", js("article_metadata.part0", [{"articleMetadata": {"tweetId": "3005", "firstPublishedAtMs": "1686218400000", "lifecycleState": "Published"}}]))
escribe("data/deleted-tweets.js", js("deleted_tweets.part0", [{"tweet": {"id_str": "9", "created_at": "Fri Jun 09 10:00:00 +0000 2023", "full_text": "TUIT-BORRADO"}}]))
escribe("data/direct-messages.js", js("direct_messages.part0", [{"dmConversation": {"messages": [{"messageCreate": {"text": "MENSAJE-PRIVADO"}}]}}]))
escribe("data/grok-chat-item.js", js("grok_chat_item.part0", [{"grokChatItem": {"message": "CHARLA-PRIVADA"}}]))
escribe("data/tweets_media/3004-a.png", png(4, 3))
escribe("data/direct_messages_media/1-privada.png", png(2, 2))
# lo mismo que hace importar.js con la carpeta: solo estos ficheros, y de account.js solo el número
datos = re.compile(r"^(tweets?|community-tweets?)(-part\d+)?\.js$|^(note-tweets?|articles?|article-metadata)\.js$", re.I)
top = os.path.basename(root)
with zipfile.ZipFile(out, "w", zipfile.ZIP_STORED) as z:
    for d, _, fs in os.walk(root):
        for f in sorted(fs):
            r = os.path.relpath(os.path.join(d, f), root)
            if datos.match(f) or re.search(r"(^|/)(tweets_media|community_tweet_media)/", r):
                z.write(os.path.join(d, f), top + "/" + r)
            elif f == "account.js":
                z.writestr(top + "/" + r, 'window.YTD.account.part0 = [{"account":{"accountId":"111"}}]')
EOF
ok "X carpeta: lo que se sube no lleva mensajes, correo ni otros datos" '! unzip -p $S/xcarpeta.zip | grep -q "MENSAJE-PRIVADO\|CHARLA-PRIVADA\|CORREO-PRIVADO\|TUIT-BORRADO" && ! unzip -l $S/xcarpeta.zip | grep -q "direct\|grok\|Your archive"'
ok "X carpeta: subir" '[ "$(code -b $J1 -F csrf=$T -F archivo=@$S/xcarpeta.zip $P/b/prueba/importar/twitter/subir)" = 303 ]'
XV=$(curl -s $R -b $J1 $P/b/prueba/importar/twitter)
ok "X carpeta: tuit largo entero, solo la última edición, comunidad y artículo" 'echo "$XV" | grep -q "NOTA-COMPLETA" && ! echo "$XV" | grep -q "VERSION-CON-ERRATA" && echo "$XV" | grep -q "Versión corregida del tuit" && echo "$XV" | grep -q "Tuit en una comunidad" && echo "$XV" | grep -q "Mi artículo en X"'
ok "X carpeta: avisa de la foto que falta; el tuit del artículo, sin marcar" 'echo "$XV" | grep -q "1 fotos o vídeos no vienen" && echo "$XV" | grep -q "anuncia un artículo"'
XK=$(echo "$XV" | grep -o "value=\"tw-[0-9a-z-]*\" id=\"p-[0-9]*\" checked" | sed 's/value="//;s/".*//' | sed 's/^/-d p=/' | tr '\n' ' ')
ok "X carpeta: importar" '[ "$(code -b $J1 -X POST $P/b/prueba/importar/twitter/importar -d csrf=$T -d estado=publicar $XK)" = 303 ]'
ok "X carpeta: 5 entradas y 1 foto" 'twfin && v=$(curl -s $R -b $J1 $P/b/prueba/importar/twitter); echo "$v" | grep -q "5 entradas nuevas publicadas" && echo "$v" | grep -q "Fotos y vídeos: 1 (1 no se pudieron"'
ok "X carpeta: el tuit largo con su enlace de verdad" 'f=$(grep -rl "NOTA-COMPLETA" data/sites/prueba/2023/06 | head -1); [ -n "$f" ] && grep -q "href=\"https://ejemplo.org/nota-larga\"" $f && ! grep -q "t\.co" $f'
ok "X carpeta: el artículo, con su título, fecha y secciones" 'f=$(find data/sites/prueba/2023/06 -name "mi-articulo-en-x*.html" | head -1); [ -n "$f" ] && grep -q "8 de junio de 2023" $f && grep -q "<h2>Primera sección</h2>" $f && grep -q "ARTICULO-DE-X" $f'
ok "X carpeta: nada privado en el blog" '! grep -rq "MENSAJE-PRIVADO\|CHARLA-PRIVADA\|CORREO-PRIVADO\|TUIT-BORRADO\|VERSION-CON-ERRATA" data/sites/prueba data/importaciones 2>/dev/null'
# 20c. subida REANUDABLE (la que usa el navegador): fichero a fichero, a trozos de 8 MB, cada uno en
# su petición. Se corta a medias, se pregunta qué tiene el servidor y se sigue; luego «listo».
mkdir -p $S/reanudar && cat > $S/reanudar/cliente.py <<'EOF'
# Cliente de prueba de la subida a trozos: hace lo mismo que importar.js
#   cliente.py URL_BASE COOKIE CSRF [--corte BYTES] fichero=nombre ...   (stdout: JSON de la última respuesta)
import json, os, sys, urllib.request, urllib.parse, urllib.error
base, cookie, csrf = sys.argv[1], sys.argv[2], sys.argv[3]
args = sys.argv[4:]
corte = None
if args and args[0] == "--corte":
    corte, args = int(args[1]), args[2:]
H = {"Host": "panel.localhost:8080", "Cookie": cookie}
def pide(url, datos=None, csrf_=True):
    h = dict(H)
    if csrf_: h["X-CSRF"] = csrf
    req = urllib.request.Request(url, data=datos, headers=h, method="POST" if datos is not None else "GET")
    try:
        with urllib.request.urlopen(req) as r: return r.status, json.loads(r.read() or b"{}")
    except urllib.error.HTTPError as e:
        cuerpo = e.read()
        try: return e.code, json.loads(cuerpo)
        except Exception: return e.code, {"html": cuerpo.decode("utf-8", "replace")[:3000]}
_, srv = pide(base + "/ficheros")
enviados = 0
for a in args:
    local, nombre = a.split("=", 1)
    tam = os.path.getsize(local)
    y = srv["ficheros"].get(nombre)
    hay = y["hay"] if y and y["tam"] == tam else 0
    with open(local, "rb") as f:
        while hay < tam or (tam == 0 and not y):
            if corte is not None and enviados >= corte:
                print(json.dumps({"cortado": True})); sys.exit(0)
            f.seek(hay); trozo = f.read(8 * 1048576)
            url = base + "/trozo?" + urllib.parse.urlencode({"nombre": nombre, "tam": tam, "desde": hay})
            st, j = pide(url, trozo)
            if st == 409: hay = j["hay"]; continue
            if st != 200: print(json.dumps({"error": st, **j})); sys.exit(1)
            enviados += j["hay"] - hay; hay = j["hay"]
            if tam == 0: break
st, j = pide(base + "/listo", b"")
print(json.dumps({"status": st, **j}))
EOF
python3 -I - "$S/reanudar" <<'EOF'
import json, os, sys
d = sys.argv[1]
t = lambda **k: {"tweet": {"entities": {"urls": []}, **k}}
tw = [t(id_str="6001", created_at="Mon Jan 01 10:00:00 +0000 2024", full_text="Tuit con vídeo grande, SUBIDA-REANUDADA https://t.co/v",
        extended_entities={"media": [{"url": "https://t.co/v", "type": "video", "media_url_https": "https://pbs.twimg.com/v.jpg"}]})]
open(d + "/tweets.js", "w").write("window.YTD.tweets.part0 = " + json.dumps(tw, ensure_ascii=False))
open(d + "/account.js", "w").write('window.YTD.account.part0 = [{"account":{"accountId":"111"}}]')
with open(d + "/video.mp4", "wb") as f:  # 20 MB: tres trozos
    f.write(b"\0\0\0\x18ftypmp42" + b"\0" * 12)
    f.write(os.urandom(20 * 1048576))
EOF
CK="$(awk 'NF>=7 && ($1 ~ /^#HttpOnly_/ || $1 !~ /^#/) {printf "%s=%s;", $6, $7}' $J1)"
XB=http://127.0.0.1:8080/b/prueba/importar/twitter
SUBE="python3 -I $S/reanudar/cliente.py $XB $CK $T"
FICH="$S/reanudar/tweets.js=twitter-falso/data/tweets.js $S/reanudar/account.js=twitter-falso/data/account.js $S/reanudar/video.mp4=twitter-falso/data/tweets_media/6001-grande.mp4"
ok "reanudable: sin CSRF no entra" '! curl -s -o /dev/null -w "%{http_code}" -H "Host: panel.localhost:8080" -H "Cookie: $CK" --data-binary x "$XB/trozo?nombre=a.js&tam=1&desde=0" | grep -q "^200$"'
ok "reanudable: nombres que salen de la carpeta, no" 'curl -s -H "Host: panel.localhost:8080" -H "Cookie: $CK" -H "X-CSRF: $T" --data-binary x "$XB/trozo?nombre=../../fuera.js&tam=1&desde=0" | grep -q "Nombre de fichero no válido"'
ok "reanudable: se corta a mitad del vídeo" '$SUBE --corte 9000000 $FICH | grep -q cortado'
ok "reanudable: el servidor sabe lo que tiene (los textos enteros y un trozo del vídeo)" 'curl -s -H "Host: panel.localhost:8080" -H "Cookie: $CK" $XB/ficheros | python3 -I -c "import json,sys; f=json.load(sys.stdin)[\"ficheros\"]; v=f[\"twitter-falso/data/tweets_media/6001-grande.mp4\"]; sys.exit(0 if 0<v[\"hay\"]<20971544 and v[\"hay\"]%8388608==0 and f[\"twitter-falso/data/tweets.js\"][\"hay\"]>0 else 1)"'
ok "reanudable: la página avisa de la subida a medias" 'curl -s $R -b $J1 $P/b/prueba/importar/twitter | grep -q "se quedó a medias"'
ok "reanudable: un trozo que no cuadra devuelve lo que hay (409)" '[ "$(curl -s -o /dev/null -w "%{http_code}" -H "Host: panel.localhost:8080" -H "Cookie: $CK" -H "X-CSRF: $T" --data-binary x "$XB/trozo?nombre=twitter-falso/data/tweets_media/6001-grande.mp4&tam=20971544&desde=5")" = 409 ]'
ok "reanudable: «listo» antes de tiempo dice lo que falta" 'curl -s -H "Host: panel.localhost:8080" -H "Cookie: $CK" -H "X-CSRF: $T" -X POST $XB/listo | grep -q "Faltan 1 ficheros"'
ok "reanudable: sigue donde se quedó y termina" 'r=$($SUBE $FICH); echo "$r" | grep -q "\"status\": 200" && echo "$r" | grep -q "/b/prueba/importar/twitter"'
XR=$(curl -s $R -b $J1 $P/b/prueba/importar/twitter)
ok "reanudable: vista previa con el tuit y su vídeo (empaquetado en el servidor)" 'echo "$XR" | grep -q "SUBIDA-REANUDADA" && ! echo "$XR" | grep -q "faltan 1 en el zip\|se quedó a medias"'
XRK=$(echo "$XR" | grep -o "value=\"tw-6001\" id=\"p-[0-9]*\" checked" | sed 's/value="//;s/".*//' | sed 's/^/-d p=/')
code -b $J1 -X POST $P/b/prueba/importar/twitter/importar -d csrf=$T -d estado=publicar $XRK >/dev/null
ok "reanudable: el vídeo de 20 MB llega entero a la entrada" 'twfin && f=$(grep -rl "SUBIDA-REANUDADA" data/sites/prueba/2024/01 | head -1); [ -n "$f" ] && v=$(grep -o "imagenes/2024/01/[^\"]*\.mp4" $f | head -1) && [ -n "$v" ] && cmp -s <(tail -c 20971520 data/sites/prueba/$v) <(tail -c 20971520 $S/reanudar/video.mp4)'

# 21. importar de WordPress: WXR FALSO; las imágenes se bajan de un servidor de pruebas en 127.0.0.1
# (en desarrollo se permite; en producción nunca) y una de una IP privada no se baja
mkdir -p $S/wpweb/wp-content/uploads
python3 -I - "$S/wpweb/wp-content/uploads" <<'EOF'
import struct, sys, zlib
def png(w, h):
    raw = b"".join(b"\0" + b"\x10\xa0\x40" * w for _ in range(h))
    ch = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xffffffff)
    return b"\x89PNG\r\n\x1a\n" + ch(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + ch(b"IDAT", zlib.compress(raw)) + ch(b"IEND", b"")
for n, (w, h) in {"playa.png": (6, 4), "playa-300x200.png": (3, 2), "galeria.png": (4, 4)}.items():
    open(sys.argv[1] + "/" + n, "wb").write(png(w, h))
EOF
WPPORT=8097
(cd $S/wpweb && exec python3 -I -m http.server $WPPORT --bind 127.0.0.1 >/dev/null 2>&1) & WPPID=$!
sleep 1
WU="http://127.0.0.1:$WPPORT/wp-content/uploads"
cat > $S/wp.xml <<EOF
<?xml version="1.0" encoding="UTF-8" ?>
<rss version="2.0" xmlns:content="http://purl.org/rss/1.0/modules/content/" xmlns:wp="http://wordpress.org/export/1.2/">
<channel>
  <title>Blog falso</title>
  <link>https://blogfalso.example</link>
  <item>
    <title>Mi viaje a Llanes &amp; Poo</title>
    <link>https://blogfalso.example/2014/07/viaje-llanes/</link>
    <content:encoded><![CDATA[Primer párrafo del viaje
con salto de línea

[caption id="attachment_5" align="alignnone" width="300"]<a href="$WU/playa.png"><img src="$WU/playa-300x200.png" srcset="$WU/playa.png 2x" /></a> La playa de Poo[/caption]

<img src="http://10.255.255.1/privada.png" />

[gallery ids="21"]

[contact-form-7 id="3" title="Contacto"]

https://www.youtube.com/watch?v=dQw4w9WgXcQ
<!--more-->
Continuación del viaje]]></content:encoded>
    <wp:post_id>20</wp:post_id>
    <wp:post_date>2014-07-15 12:00:00</wp:post_date>
    <wp:post_date_gmt>2014-07-15 10:00:00</wp:post_date_gmt>
    <wp:post_name><![CDATA[viaje-llanes]]></wp:post_name>
    <wp:status>publish</wp:status>
    <wp:post_type>post</wp:post_type>
    <category domain="category" nicename="viajes"><![CDATA[Viajes]]></category>
    <category domain="post_tag" nicename="asturias"><![CDATA[Asturias]]></category>
    <wp:comment>
      <wp:comment_author><![CDATA[Lectora Falsa]]></wp:comment_author>
      <wp:comment_author_email>EMAIL-SECRETO@example.com</wp:comment_author_email>
      <wp:comment_author_url>https://lectora.example</wp:comment_author_url>
      <wp:comment_author_IP>203.0.113.77</wp:comment_author_IP>
      <wp:comment_date_gmt>2014-07-16 08:00:00</wp:comment_date_gmt>
      <wp:comment_content><![CDATA[¡Qué envidia de viaje!]]></wp:comment_content>
      <wp:comment_approved>1</wp:comment_approved>
      <wp:comment_type></wp:comment_type>
    </wp:comment>
    <wp:comment>
      <wp:comment_author>Spammer</wp:comment_author>
      <wp:comment_date_gmt>2014-07-16 09:00:00</wp:comment_date_gmt>
      <wp:comment_content>COMENTARIO-SPAM</wp:comment_content>
      <wp:comment_approved>spam</wp:comment_approved>
    </wp:comment>
  </item>
  <item>
    <title>Borrador con bloques</title>
    <link>https://blogfalso.example/?p=22</link>
    <content:encoded><![CDATA[<!-- wp:paragraph -->
<p>Texto en bloques de Gutenberg</p>
<!-- /wp:paragraph -->]]></content:encoded>
    <wp:post_id>22</wp:post_id>
    <wp:post_date>2015-01-02 10:00:00</wp:post_date>
    <wp:post_date_gmt>0000-00-00 00:00:00</wp:post_date_gmt>
    <wp:post_name></wp:post_name>
    <wp:status>draft</wp:status>
    <wp:post_type>post</wp:post_type>
  </item>
  <item><title>Galería</title><wp:post_id>21</wp:post_id><wp:post_parent>20</wp:post_parent><wp:post_type>attachment</wp:post_type><wp:status>inherit</wp:status>
    <wp:attachment_url>$WU/galeria.png</wp:attachment_url></item>
  <item><title>Sobre mí</title><wp:post_id>2</wp:post_id><wp:post_type>page</wp:post_type><wp:status>publish</wp:status>
    <content:encoded><![CDATA[PAGINA-SUELTA]]></content:encoded></item>
  <item><title>revision</title><wp:post_id>23</wp:post_id><wp:post_type>revision</wp:post_type><wp:status>inherit</wp:status></item>
  <item><title>menu</title><wp:post_id>24</wp:post_id><wp:post_type>nav_menu_item</wp:post_type><wp:status>publish</wp:status></item>
</channel>
</rss>
EOF
ok "WordPress: no acepta lo que no es WXR" 'curl -s $R -b $J1 -F csrf=$T -F archivo=@$S/falso.zip $P/b/prueba/importar/wordpress/subir | grep -q "no es un fichero .xml de WordPress"'
ok "WordPress: subir el .xml" '[ "$(code -b $J1 -F csrf=$T -F archivo=@$S/wp.xml $P/b/prueba/importar/wordpress/subir)" = 303 ]'
WV=$(curl -s $R -b $J1 $P/b/prueba/importar/wordpress)
ok "WordPress: vista previa con las 2 entradas, sin páginas ni revisiones, y avisa de la página" 'echo "$WV" | grep -q "Mi viaje a Llanes &amp; Poo" && echo "$WV" | grep -q "Borrador con bloques" && [ "$(echo "$WV" | grep -c "name=\"p\" value=\"wp-")" = 2 ] && echo "$WV" | grep -q "1 página de WordPress" && ! echo "$WV" | grep -q "PAGINA-SUELTA\|revision"'
ok "WordPress: opción «como estaban», comentarios y categorías en la vista previa" 'echo "$WV" | grep -q "value=\"original\" checked" && echo "$WV" | grep -q "1 comentario" && echo "$WV" | grep -q "Viajes, Asturias"'
WPK=$(echo "$WV" | grep -o "value=\"wp-[0-9a-f]*\" id=\"p-[0-9]*\" checked" | sed 's/value="//;s/".*//' | sed 's/^/-d p=/' | tr '\n' ' ')
ok "WordPress: importar como estaban" '[ "$(code -b $J1 -X POST $P/b/prueba/importar/wordpress/importar -d csrf=$T -d estado=original $WPK)" = 303 ]'
wpfin(){ for i in $(seq 1 60); do curl -s $R -b $J1 $P/b/prueba/importar/wordpress | grep -q "Importación terminada" && return 0; sleep 0.5; done; return 1; }
ok "WordPress: 2 entradas, 1 comentario, 3 imágenes y la privada no" 'wpfin && v=$(curl -s $R -b $J1 $P/b/prueba/importar/wordpress); echo "$v" | grep -q "2 entradas nuevas, 1 comentario\." && echo "$v" | grep -q "Fotos y vídeos: 3 (1 no se pudieron" && echo "$v" | grep -q "10.255.255.1/privada.png"'
ok "WordPress: lista de direcciones antiguas y nuevas" 'curl -s $R -b $J1 $P/b/prueba/importar/wordpress | grep -q "https://blogfalso.example/2014/07/viaje-llanes/ http://prueba.localhost:8080/2014/07/viaje-llanes.html"'
WP1=$(curl -s $R http://prueba.localhost:8080/2014/07/viaje-llanes.html)
ok "WordPress: misma dirección y fecha, con su texto y la continuación" 'echo "$WP1" | grep -q "15 de julio de 2014" && echo "$WP1" | grep -q "Primer párrafo del viaje<br>" && echo "$WP1" | grep -q "Continuación del viaje"'
ok "WordPress: imágenes bajadas y cambiadas (sin srcset), la privada se queda" 'echo "$WP1" | grep -q "prueba.localhost:8080/imagenes/2014/07/viaje-llanes/playa-300x200.png" && echo "$WP1" | grep -q "href=\"http://prueba.localhost:8080/imagenes/2014/07/viaje-llanes/playa.png" && echo "$WP1" | grep -q "imagenes/2014/07/viaje-llanes/galeria.png" && ! echo "$WP1" | grep -q "127.0.0.1:$WPPORT\|srcset=\"http" && echo "$WP1" | grep -q "10.255.255.1/privada.png"'
ok "WordPress: pie de foto, vídeo de YouTube y sin shortcodes" 'echo "$WP1" | grep -q "<figcaption>La playa de Poo</figcaption>" && echo "$WP1" | grep -q "youtube-nocookie.com/embed/dQw4w9WgXcQ" && ! echo "$WP1" | grep -q "\[caption\|\[gallery\|contact-form"'
ok "WordPress: categorías y etiquetas como categorías del blog" 'curl -s $R http://prueba.localhost:8080/ | grep -qi "asturias" && curl -s $R http://prueba.localhost:8080/ | grep -qi "viajes"'
ok "WordPress: el comentario aprobado, sin email ni IP; el spam no" 'echo "$WP1" | grep -q "Lectora Falsa" && echo "$WP1" | grep -q "¡Qué envidia de viaje!" && ! grep -rq "EMAIL-SECRETO\|203.0.113.77\|COMENTARIO-SPAM" data/sites/prueba && ! curl -s $R -b $J1 $P/b/prueba/comentarios | grep -q "EMAIL-SECRETO\|203.0.113.77\|COMENTARIO-SPAM"'
ok "WordPress: el borrador queda en borrador, sin comentarios de Gutenberg" '! [ -n "$(find data/sites/prueba -name "borrador-con-bloques*")" ] && curl -s $R -b $J1 $P/b/prueba | grep -q "Borrador con bloques"'
code -b $J1 -F csrf=$T -F archivo=@$S/wp.xml $P/b/prueba/importar/wordpress/subir >/dev/null
ok "WordPress: el mismo .xml otra vez sale como ya importado" '[ "$(curl -s $R -b $J1 $P/b/prueba/importar/wordpress | grep -c "etiqueta pub\">ya importada")" = 2 ]'
code -b $J1 -X POST $P/b/prueba/importar/wordpress/importar -d csrf=$T -d estado=original $WPK >/dev/null
ok "WordPress: importar dos veces no duplica" 'wpfin && curl -s $R -b $J1 $P/b/prueba/importar/wordpress | grep -q "0 entradas nuevas, 2 ya estaban importadas" && [ "$(curl -s $R http://prueba.localhost:8080/2014/07/viaje-llanes.html | grep -c "Lectora Falsa")" = 1 ]'
# 22. importar de LinkedIn: zip FALSO (Shares.csv con comillas y saltos de línea, artículos en HTML);
# las fotos se bajan del mismo servidor de pruebas, y las que ya no están se quitan con aviso
cp $S/wpweb/wp-content/uploads/playa.png $S/wpweb/wp-content/uploads/li-foto.png
python3 -I - "$S/linkedin.zip" "$WU" <<'EOF'
import sys, zipfile
z, wu = sys.argv[1], sys.argv[2]
shares = ('﻿Date,ShareLink,ShareCommentary,SharedUrl,MediaUrl,Visibility\r\n'
  '2024-03-05 09:15:00,https://www.linkedin.com/feed/update/urn%3Ali%3Ashare%3A111,"Primera línea con ""comillas"", coma\r\n\r\nSegundo párrafo con {hashtag|\\#|blogs} y @[Persona Falsa](urn:li:person:abc)",https://ejemplo.org/articulo,' + wu + '/li-foto.png,PUBLIC\r\n'
  '2024-03-06 10:00:00,https://www.linkedin.com/feed/update/urn%3Ali%3Ashare%3A222,,https://www.linkedin.com/feed/update/urn%3Ali%3Aactivity%3A999,,CONNECTIONS\r\n'
  '2024-03-07 11:00:00,https://www.linkedin.com/feed/update/urn%3Ali%3Ashare%3A333,Mira este vídeo,https://www.youtube.com/watch?v=dQw4w9WgXcQ,,PUBLIC\r\n'
  '2024-03-08 12:00:00,https://www.linkedin.com/feed/update/urn%3Ali%3Ashare%3A444,Foto que ya no está,,' + wu + '/caducada.png,PUBLIC\r\n')
art = ('<html><head><title>Mi artículo de LinkedIn</title></head><body><h1><a href="https://www.linkedin.com/pulse/mi-articulo-falso">Mi artículo de LinkedIn</a></h1>'
  '<p class="created">Created on 2023-01-10 08:00</p><p class="published">Published on 2023-01-11 09:30</p>'
  '<div><p>Cuerpo del artículo con <strong>negrita</strong>.</p><img src="' + wu + '/galeria.png"><p>Antes</p><img src="' + wu + '/no-esta.png"><p>Después</p></div>'
  '<script>alert("LI-XSS")</script></body></html>')
borr = '<html><body><h1>Artículo a medias</h1><p class="created">Created on 2023-02-01 10:00</p><p>BORRADOR-LI</p></body></html>'
with zipfile.ZipFile(z, 'w') as f:
    f.writestr('Shares.csv', shares)
    f.writestr('Articles/Articles/mi-articulo.html', art)
    f.writestr('Articles/Articles/a-medias.html', borr)
    f.writestr('Comments.csv', 'Date,Link,Message\n2024-01-01,x,DATO-DE-OTRO\n')
    f.writestr('messages.csv', 'FROM,TO,CONTENT\nAna,Roge,DATO-DE-OTRO\n')
    f.writestr('Connections.csv', 'First Name,Last Name\nDATO-DE-OTRO,X\n')
    f.writestr('../fuera.csv', 'x')
EOF
ok "LinkedIn: en la sección Importar, con sus instrucciones" 'curl -s $R -b $J1 $P/b/prueba/importar | grep -q "/b/prueba/importar/linkedin" && curl -s $R -b $J1 $P/b/prueba/importar/linkedin | grep -q "Obtener una copia de tus datos"'
ok "LinkedIn: subir el zip" '[ "$(code -b $J1 -F csrf=$T -F archivo=@$S/linkedin.zip $P/b/prueba/importar/linkedin/subir)" = 303 ]'
LV=$(curl -s $R -b $J1 $P/b/prueba/importar/linkedin)
ok "LinkedIn: 6 publicaciones, marcadas las 4 con contenido propio, nada de otras personas" '[ "$(echo "$LV" | grep -c "name=\"p\" value=\"li-")" = 6 ] && [ "$(echo "$LV" | grep -c "name=\"p\" value=\"li-[0-9a-f]*\" id=\"p-[0-9]*\" checked")" = 4 ] && echo "$LV" | grep -q "compartido sin texto propio" && echo "$LV" | grep -q "borrador sin publicar en LinkedIn" && ! echo "$LV" | grep -q "DATO-DE-OTRO"'
LIK=$(echo "$LV" | grep -o "value=\"li-[0-9a-f]*\" id=\"p-[0-9]*\" checked" | sed 's/value="//;s/".*//' | sed 's/^/-d p=/' | tr '\n' ' ')
ok "LinkedIn: importar publicadas" '[ "$(code -b $J1 -X POST $P/b/prueba/importar/linkedin/importar -d csrf=$T -d estado=publicar $LIK)" = 303 ]'
lifin(){ for i in $(seq 1 60); do curl -s $R -b $J1 $P/b/prueba/importar/linkedin | grep -q "Importación terminada" && return 0; sleep 0.5; done; return 1; }
ok "LinkedIn: 4 entradas, 2 fotos bajadas y avisa de las 2 que ya no están" 'lifin && v=$(curl -s $R -b $J1 $P/b/prueba/importar/linkedin); echo "$v" | grep -q "4 entradas nuevas" && echo "$v" | grep -q "Fotos y vídeos: 2 (2 no se pudieron" && echo "$v" | grep -q "caducada.png" && echo "$v" | grep -q "no-esta.png"'
LA=$(grep -rl "Segundo párrafo" data/sites/prueba/2024/03 2>/dev/null | head -1)
ok "LinkedIn: publicación con su fecha, párrafos, comillas, hashtag, mención como texto, enlace y foto" '[ -n "$LA" ] && grep -q "5 de marzo de 2024" $LA && grep -q "comillas" $LA && grep -q "#blogs y Persona Falsa" $LA && ! grep -q "urn:li\|{hashtag" $LA && grep -q "ejemplo.org/articulo" $LA && grep -q "imagenes/2024/03/[a-z0-9-]*/li-foto.png" $LA && ! grep -q "127.0.0.1:$WPPORT" $LA'
ok "LinkedIn: el enlace de YouTube como vídeo" 'grep -rl "Mira este vídeo" data/sites/prueba/2024/03 | head -1 | xargs grep -q "youtube-nocookie.com/embed/dQw4w9WgXcQ"'
ok "LinkedIn: la foto caducada no se pone" 'f=$(grep -rl "Foto que ya no está" data/sites/prueba/2024/03 | head -1); [ -n "$f" ] && ! grep -q "caducada.png" $f'
LART=$(curl -s $R http://prueba.localhost:8080/2023/01/mi-articulo-de-linkedin.html)
ok "LinkedIn: artículo con título, fecha, cuerpo, su foto bajada, sin la que falta ni el script" 'echo "$LART" | grep -q "Mi artículo de LinkedIn" && echo "$LART" | grep -q "11 de enero de 2023" && echo "$LART" | grep -q "<strong>negrita</strong>" && echo "$LART" | grep -q "imagenes/2023/01/mi-articulo-de-linkedin/galeria.png" && ! echo "$LART" | grep -q "no-esta.png\|LI-XSS\|Created on"'
ok "LinkedIn: lista de direcciones antiguas y nuevas" 'curl -s $R -b $J1 $P/b/prueba/importar/linkedin | grep -q "https://www.linkedin.com/pulse/mi-articulo-falso http://prueba.localhost:8080/2023/01/mi-articulo-de-linkedin.html"'
code -b $J1 -F csrf=$T -F archivo=@$S/linkedin.zip $P/b/prueba/importar/linkedin/subir >/dev/null
ok "LinkedIn: el mismo zip otra vez sale como ya importado" '[ "$(curl -s $R -b $J1 $P/b/prueba/importar/linkedin | grep -c "etiqueta pub\">ya importada")" = 4 ]'
code -b $J1 -X POST $P/b/prueba/importar/linkedin/importar -d csrf=$T -d estado=publicar $LIK >/dev/null
ok "LinkedIn: importar dos veces no duplica" 'lifin && curl -s $R -b $J1 $P/b/prueba/importar/linkedin | grep -q "0 entradas nuevas publicadas, 4 ya estaban importadas"'
ok "reanudable: un zip a trozos pasa tal cual" 'r=$(python3 -I $S/reanudar/cliente.py http://127.0.0.1:8080/b/prueba/importar/linkedin "$CK" $T $S/linkedin.zip=linkedin.zip); echo "$r" | grep -q "\"status\": 200" && curl -s $R -b $J1 $P/b/prueba/importar/linkedin | grep -q "ya importada"'
code -b $J1 -X POST $P/b/prueba/importar/linkedin/cancelar -d csrf=$T >/dev/null
kill $WPPID 2>/dev/null
# con el binario (ZL_BIN, mismo entorno que el servidor) se leen unas líneas de log: un Googlebot y una persona
if [ -n "$ZL_BIN" ]; then
  H=$(LC_ALL=C date -u "+%d/%b/%Y:%H:%M:%S +0000"); LG=$S/blogs.log
  for i in 1 2 3 4 5; do echo "prueba.zonalibre.org 203.0.113.7 [$H] \"GET /$i.html HTTP/1.1\" 200 100 \"-\" \"Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)\"" >> $LG; done
  # la persona carga la página y su baliza; sin la página, la baliza no cuenta (robots que solo bajan imágenes)
  for ip in 198.51.100.9 198.51.100.10; do echo "prueba.zonalibre.org $ip [$H] \"GET / HTTP/1.1\" 200 900 \"-\" \"Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 Version/18.0 Safari/605.1.15\" \"es-ES\"" >> $LG; done
  echo "prueba.zonalibre.org 192.0.2.60 [$H] \"GET /zl-visita.gif?p=/&s=o&t=c HTTP/1.1\" 200 43 \"-\" \"Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36\" \"en-US\"" >> $LG
  echo "prueba.zonalibre.org 198.51.100.9 [$H] \"GET /zl-visita.gif?p=/&s=o&t=c HTTP/1.1\" 200 43 \"-\" \"Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 Version/18.0 Safari/605.1.15\" \"es-ES\"" >> $LG
  # robot disfrazado: un Chrome normal que pide la baliza en 8 blogs distintos el mismo día
  for b in prueba b2 b3 b4 b5 b6 b7 b8; do echo "$b.zonalibre.org 192.0.2.50 [$H] \"GET / HTTP/1.1\" 200 900 \"-\" \"Mozilla/5.0 (X11; Linux x86_64) Chrome/120.0.0.0 Granja\" \"en-US\"" >> $LG; echo "$b.zonalibre.org 192.0.2.50 [$H] \"GET /zl-visita.gif?p=/&s=o&t=c HTTP/1.1\" 200 43 \"-\" \"Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36 Granja\" \"en-US\"" >> $LG; done
  $ZL_BIN ingest-log --file $LG >/dev/null
  recalc
  ok "monitor: con robots se ve el Googlebot" 'curl -s $R -b $J1 "$P/admin/monitor?robots=1" | grep -q "Googlebot"'
  ok "monitor: sin robots no aparece el Googlebot y sí la persona" 'm=$(curl -s $R -b $J1 "$P/admin/monitor?robots=0"); ! echo "$m" | grep -q "Googlebot" && echo "$m" | grep -q "Macintosh"'
  ok "monitor: con robots se ve el robot disfrazado" 'curl -s $R -b $J1 "$P/admin/monitor?robots=1" | grep -q "Granja"'
  ok "monitor: por defecto no se ve el disfrazado" '! curl -s $R -b $J1 $P/admin/monitor | grep -q "Granja"'
  ok "monitor: sin robots no se ve el disfrazado ni cuenta sus páginas" 'm=$(curl -s $R -b $J1 "$P/admin/monitor?robots=0"); ! echo "$m" | grep -q "Granja" && echo "$m" | grep -q "Páginas vistas hoy</span><b>1<"'
  ok "estadísticas del autor: por defecto oculta los disfrazados (casilla marcada, solo la persona)" 'e=$(curl -s $R -b $J1 $P/b/prueba/estadisticas); echo "$e" | grep -q "Páginas vistas</span><b>1<" && echo "$e" | grep -q "value=\"0\" checked" && echo "$e" | grep -q "name=\"filtro\" value=\"1\""'
  ok "estadísticas del autor: ?robots=0 también los oculta" 'e=$(curl -s $R -b $J1 "$P/b/prueba/estadisticas?dias=30&robots=0"); echo "$e" | grep -q "Páginas vistas</span><b>1<" && echo "$e" | grep -q "value=\"0\" checked"'
  ok "estadísticas del autor: desmarcar la casilla cuenta los disfrazados (2 páginas)" 'e=$(curl -s $R -b $J1 "$P/b/prueba/estadisticas?dias=30&filtro=1"); echo "$e" | grep -q "Páginas vistas</span><b>2<" && ! echo "$e" | grep -q "value=\"0\" checked" && echo "$e" | grep -q "dias=7&\(amp;\)\{0,1\}robots=1"'
  ok "estadísticas del autor: ?robots=1 cuenta los disfrazados" 'curl -s $R -b $J1 "$P/b/prueba/estadisticas?robots=1" | grep -q "Páginas vistas</span><b>2<"'
  # robots disfrazados ya apuntados al leer el log (tabla visit_disguised): cada rango y casilla
  # se calcula la primera vez sin caché y tiene que salir enseguida
  ok "estadísticas: todos los rangos, con y sin robots, cargan bien y en menos de 1 s" '(for d in 7 30 90 365; do for rb in 0 1; do t=$(curl -s $R -b $J1 -o $S/est.html -w "%{http_code} %{time_total}" "$P/b/prueba/estadisticas?dias=$d&robots=$rb"); [ "${t% *}" = 200 ] && awk "BEGIN{exit !(${t#* } < 1)}" && grep -q "Visitas por día" $S/est.html && grep -q "Lo más leído" $S/est.html || exit 1; done; done)'
  # lectores de cada entrada (opción de Aspecto): personas distintas, sin robots ni disfrazados
  code -b $J1 -X POST $P/b/prueba/aspecto -d csrf=$T -d tema=clasico -d lateral=on -d listado=resumen -d por_pagina=2 -d lectores=on >/dev/null
  LP=$(curl -s $R $F/)
  ok "lectores: la portada carga el JS del panel y lleva un hueco vacío en cada tarjeta" 'echo "$LP" | grep -q "<script src=\"$P/static/lectores.js?v=[0-9a-f]\{10\}\" defer></script>" && echo "$LP" | grep -q "<span class=\"lectores\" data-ruta=\"/[0-9]\{4\}/[0-9]\{2\}/[^\"]*\.html\"></span></p>"'
  LU=$(echo "$LP" | grep -o 'data-ruta="[^"]*"' | head -1 | sed 's/data-ruta="//;s/"//')
  ok "lectores: la entrada lleva su hueco y el JS" 'e=$(curl -s $R "$F$LU"); echo "$e" | grep -q "<span class=\"lectores\" data-ruta=\"$LU\"></span>" && echo "$e" | grep -q "static/lectores.js"'
  ok "lectores: el panel sirve el JS" '[ "$(curl -s $R -o /dev/null -w "%{http_code} %{content_type}" "$P/static/lectores.js")" = "200 application/javascript" ] && curl -s $R $P/static/lectores.js | grep -q "_lectores.json"'
  ok "lectores: casilla marcada en Aspecto" 'curl -s $R -b $J1 $P/b/prueba/aspecto | grep -q "name=\"lectores\" checked"'
  # la entrada: una persona, otra dos veces, el robot disfrazado y un Googlebot; y quien pide el JSON
  UAI="Mozilla/5.0 (iPhone; CPU iPhone OS 18_7 like Mac OS X) AppleWebKit/605.1.15 Version/18.0 Mobile/15E148 Safari/604.1"
  for ip in 198.51.100.9 198.51.100.10 198.51.100.10 192.0.2.50; do echo "prueba.zonalibre.org $ip [$H] \"GET /zl-visita.gif?p=$LU&s=m&t=c HTTP/1.1\" 200 43 \"-\" \"$UAI\" \"es-ES\"" >> $LG; done
  echo "prueba.zonalibre.org 203.0.113.7 [$H] \"GET /zl-visita.gif?p=$LU&s=o&t=c HTTP/1.1\" 200 43 \"-\" \"Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)\"" >> $LG
  for i in 1 2 3; do echo "prueba.zonalibre.org 198.51.100.11 [$H] \"GET /_lectores.json HTTP/1.1\" 200 30 \"$F$LU\" \"$UAI\" \"es-ES\"" >> $LG; done
  $ZL_BIN ingest-log --file $LG >/dev/null
  ok "lectores: el JSON cuenta personas distintas (2 en la entrada, 1 en la portada), sin robots" '[ "$(curl -s $R $F/_lectores.json)" = "{\"/\":1,\"$LU\":2}" ]'
  ok "lectores: JSON público 5 minutos" 'h=$(curl -s $R -D - -o /dev/null $F/_lectores.json); echo "$h" | grep -qi "^cache-control: public, max-age=300" && echo "$h" | grep -qi "^content-type: application/json" && ! echo "$h" | grep -qi "^set-cookie"'
  ok "lectores: pedir el JSON no suma visitas (4 páginas de personas, ninguna del JSON)" 'curl -s $R -b $J1 $P/b/prueba/estadisticas | grep -q "Páginas vistas</span><b>4<"'
  ok "lectores: rellenar con un log ya leído no suma visitas" '$ZL_BIN rellenar-lectores $LG | grep -q "lectores (blog, página, visitante) guardados" && curl -s $R -b $J1 $P/b/prueba/estadisticas | grep -q "Páginas vistas</span><b>4<"'
  code -b $J1 -X POST $P/b/prueba/aspecto -d csrf=$T -d tema=clasico -d lateral=on -d listado=resumen -d por_pagina=2 >/dev/null
  ok "lectores: sin la opción, ni hueco ni JS, y el JSON no existe" 'p=$(curl -s $R $F/); ! echo "$p" | grep -q "class=\"lectores\"\|<script" && [ "$(code $F/_lectores.json)" = 404 ]'
  VT=$(curl -s $R -b $J1 $P/b/prueba/historial | grep -o '/historial/[0-9]*/volver' | sed -n 2p | grep -o '[0-9]*')
  code -b $J1 -X POST $P/b/prueba/historial/$VT/volver -d csrf=$T >/dev/null
  # importar-html-mt: blog viejo de Movable Type del que solo queda el HTML (carpeta FALSA hecha aquí, en latin-1)
  HV=$S/viejo/htmlviejo; mkdir -p $HV/archives
  python3 - "$HV" <<'PY'
import sys, os
d = sys.argv[1]; a = os.path.join(d, 'archives')
def w(n, s): open(os.path.join(d, n), 'wb').write(s.encode('latin-1'))
def entrada(n, titulo, fecha, iso, cuerpo, mas, coms):
    return f"""<html><head><meta http-equiv="Content-Type" content="text/html; charset=iso-8859-1" /><title>Bit&aacute;cora vieja: {titulo}</title>
<!-- <rdf:RDF><Work><dc:title>{titulo}</dc:title><dc:creator>Pepa</dc:creator><dc:date>{iso}</dc:date></Work></rdf:RDF> -->
</head><body><!--Powered by ZL--><script type="text/javascript" src="http://www.zonalibre.org/zlpowered-header.js"></script>
<div id="banner"><h1><a href="http://www.zonalibre.org/blog/htmlviejo/">Bit&aacute;cora vieja</a></h1><h2>Lema viejo</h2></div>
<div class="content"><h2>{fecha}</h2><h3>{titulo}</h3>
{cuerpo}
<div id="a{n}more"><div id="more">{mas}</div></div>
<p class="posted">Posted by Pepa at {fecha} 03:30 PM</p>
<h2 id="comments">Comments</h2>{coms}</div></body></html>
<!--Powered by ZL--><!-- e-planning v3 - PopUnder --><script type="text/javascript">document.write('<scri'+'pt src="http://cdn.cdmetrix.com/eb/x"></scr'+'ipt>');</script>"""
coms = """<div id="c1"><p>¡Qué alegría, Pepa! Ñandú.</p></div>
<p class="posted">Posted by: <a href="mailto&#58;ana&#64;ejemplo&#46;es">Ana Comentarista</a>  at Enero 13, 2004 10:00 AM</p>
<div id="c2"><p>Free shemale video, porn pics, xxx sex galleries cheap pills.</p></div>
<p class="posted">Posted by: <a href="http://spam.example.com/">SPAMMER-VIEJO</a>  at Diciembre 31, 2004 09:12 PM</p>"""
w('archives/000101.html', entrada('000101', 'Inauguración del cañón', 'Enero 12, 2004', '2004-01-12T15:30:35+01:00',
  '<p>Primera entrada con pingüino.</p><p><img src="http://www.zonalibre.org/blog/htmlviejo/archives/foto.png"> <a href="http://www.zonalibre.org/blog/htmlviejo/archives/000102.html">la siguiente</a> <a href="http://www.zonalibre.org/blog/htmlviejo/archives/playa.exe">salvapantallas</a></p>',
  '<p>Continuación escondida.</p>', coms))
w('archives/000102.html', entrada('000102', 'Segunda', 'Febrero 2, 2004', '2004-02-02T09:00:00+01:00', '<p>Hola otra vez</p>', '', ''))
w('archives/000099.html', '<html><body><h2 class="date">Enero 10, 2004</h2><div class="blogbody"><h3 class="title">BORRADA</h3><p>Me arrepentí.</p><a name="more"></a><span class="posted">Escrito por Pepa a las Enero 10, 2004 11:00 AM<br /></span></div></body></html>')
w('archives.html', '<html><body><a href="http://www.zonalibre.org/blog/htmlviejo/archives/000102.html">Segunda</a><a href="http://www.zonalibre.org/blog/htmlviejo/archives/000101.html">Inauguración</a></body></html>')
w('archives/cat_vida.html', '<html><head><title>Bit&aacute;cora vieja: Vida diaria Archives</title></head><body><h3 id="a000101">Inauguración</h3></body></html>')
w('index.xml', '<?xml version="1.0" encoding="iso-8859-1"?><rss version="2.0"><channel><title>Bitácora vieja</title><description>Lema viejo</description><item><link>http://www.zonalibre.org/blog/htmlviejo/archives/000102.html</link></item></channel></rss>')
open(os.path.join(a, 'playa.exe'), 'wb').write(b'MZ')
import base64
open(os.path.join(a, 'foto.png'), 'wb').write(base64.b64decode('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4z8DwHwAFAAH/iZk9HQAAAABJRU5ErkJggg=='))
PY
  HO=$($ZL_BIN importar-html-mt $HV htmlviejo --build 2>/dev/null)
  ok "importar-html-mt: lee y cuenta (2 publicadas, 1 borrada por el autor, 1 spam, 1 imagen)" 'echo "$HO" | grep -q "3 entradas leídas: 2 publicadas y 1 que no salen" && echo "$HO" | grep -q "Blog creado: 2 entradas publicadas y 1 borradores nuevos (0 ya estaban), 2 comentarios (1 como spam), 1 imágenes" && echo "$HO" | grep -q "enlace quitado.*playa.exe"'
  ok "importar-html-mt: sin cuenta del autor avisa y el dueño es el administrador" 'echo "$HO" | grep -q "AVISO: ninguna cuenta se llama como el autor; dueño: roge"'
  RV="--resolve htmlviejo.localhost:8080:127.0.0.1"
  HE=$(curl -s $RV http://htmlviejo.localhost:8080/archives/000101.html)
  ok "importar-html-mt: la entrada en su dirección de siempre, con tildes, continuación y categoría" 'echo "$HE" | grep -q "Inauguración del cañón" && echo "$HE" | grep -q "pingüino" && echo "$HE" | grep -q "Continuación escondida" && echo "$HE" | grep -q "/categoria/vida-diaria/"'
  ok "importar-html-mt: la imagen en la galería y el enlace a la otra entrada, cambiados" 'echo "$HE" | grep -q "src=\"http://htmlviejo.localhost:8080/imagenes/2004/01/inauguracion-del-canon/foto.png\"" && echo "$HE" | grep -q "href=\"http://htmlviejo.localhost:8080/archives/000102.html\"[^>]*>la siguiente" && ! echo "$HE" | grep -q "playa.exe\|zonalibre.org/blog/htmlviejo"'
  ok "importar-html-mt: comentario con nombre (sin email) y el spam no se publica" 'echo "$HE" | grep -q "Ana Comentarista" && echo "$HE" | grep -q "Ñandú" && ! echo "$HE" | grep -q "SPAMMER-VIEJO\|ejemplo.es\|mailto"'
  ok "importar-html-mt: nada de la publicidad ni los scripts viejos" '! echo "$HE" | grep -q "cdmetrix\|e-planning\|zlpowered\|<script"'
  ok "importar-html-mt: portada con el título viejo y la entrada borrada da 410" 'curl -s $RV http://htmlviejo.localhost:8080/ | grep -q "Bitácora vieja" && [ "$(curl -s $RV -o /dev/null -w "%{http_code}" http://htmlviejo.localhost:8080/archives/000099.html)" = 410 ]'
  ok "importar-html-mt: marca .desde-html para la redirección de www/blog/<nombre>" '[ -f data/sites/htmlviejo/.desde-html ] && [ ! -f data/sites/prueba/.desde-html ]'
  ok "importar-html-mt: importar dos veces no duplica" '$ZL_BIN importar-html-mt $HV htmlviejo 2>/dev/null | grep -q "0 entradas publicadas y 0 borradores nuevos (3 ya estaban)"'
fi
# Caché (Cloudflare delante, ver src/cdn.rs): lo del panel no se guarda nunca; los estáticos con versión, para siempre.
# Las cabeceras de los blogs las pone Apache: se comprueban en producción con tests/cache-cabeceras.sh
cc(){ curl -s $R -o /dev/null -D - "$@" | tr -d '\r' | grep -i '^cache-control:' | head -1 | cut -d' ' -f2-; }
ok "caché: panel con sesión -> private, no-store" '[ "$(cc -b $J1 $P/)" = "private, no-store" ]'
ok "caché: entrar, registro y comentar -> private, no-store o no-store" 'for u in entrar registro comentar/$PID; do c=$(cc $P/$u); case "$c" in *no-store*) ;; *) exit 1;; esac; done'
ok "caché: /mcp, OAuth y .well-known -> no-store" 'for u in mcp .well-known/oauth-authorization-server .well-known/oauth-protected-resource; do c=$(cc $P/$u); case "$c" in *no-store*) ;; *) exit 1;; esac; done && case "$(cc -X POST $P/oauth/token -d grant_type=x)" in *no-store*) ;; *) false;; esac'
ok "caché: subida de importar -> no-store" 'case "$(cc -b $J1 -X POST "$P/b/prueba/importar/wordpress/trozo?nombre=a&tam=1&desde=0" --data-binary x)" in *no-store*) ;; *) false;; esac'
ok "caché: estático con versión -> immutable; sin versión -> 1 hora" '[ "$(cc "$P/static/panel.css?v=abc")" = "public, max-age=31536000, immutable" ] && [ "$(cc $P/static/panel.css)" = "public, max-age=3600" ]'
ok "caché: la versión solo vale en los estáticos que la llevan en su contenido" '[ "$(cc "$P/static/fuentes.css?v=abc")" = "public, max-age=3600" ]'
# con más de 5 blogs, la barra no los lista todos: «Mis blogs (N)» y el blog en el que se está
for n in 1 2 3 4 5; do code -b $J1 -X POST $P/blogs/nuevo -d csrf=$T -d nombre=barra$n -d titulo="Barra $n" >/dev/null; done
ok "barra con muchos blogs: «Mis blogs (N)» y no la lista entera" 'h=$(curl -s $R -b $J1 $P/cuenta | sed -n "/<nav>/,/<\/nav>/p"); echo "$h" | grep -q "Mis blogs <span class=\"cuantos\">([0-9]*)</span>" && ! echo "$h" | grep -q "href=\"/b/barra2\""'
ok "barra con muchos blogs: sale el blog en el que se está" 'curl -s $R -b $J1 $P/b/barra3 | sed -n "/<nav>/,/<\/nav>/p" | grep -q "href=\"/b/barra3\" class=\"activo\">Barra 3<"'
ok "y «Mis blogs» los tiene todos" 'curl -s $R -b $J1 $P/ | grep -q "/b/barra5"'
# 22. antispam de blogs (ver src/cuarentena.rs): alta más difícil para los bots, cuarentena (noindex y
# nofollow, fuera de la portada), lista de sospechosos en el monitor, «Aprobar» y «Borrar como spam».
# Cada alta sale de una IP de loopback propia (127.0.0.3x; ver 5b) para contar el límite por IP.
registrar(){ local ip=$1 u=$2 e=$3 j=$4; local t; t=$(curl -s $R --interface $ip "$P/registro" | grep -o 'name="token" value="[^"]*"' | sed 's/.*value="//;s/"//'); local w; w=$(pow $t); sleep 5; curl -s $R --interface $ip -c $j -b $j -w "\nHTTP%{http_code}" -X POST $P/registro -H "$O" -d token=$t -d pow=$w -d usuario=$u -d nombre="$u" -d email=$e -d password=unacontrasenalarga; }
verificar_ultimo(){ code $R -b $1 "$(grep -o "$P/verificar?t=[a-f0-9]*" data/correo-saliente.log | tail -1)" >/dev/null; }
marca(){ curl -s $R -b $1 $P/blogs/nuevo | grep -o 'name="marca" value="[^"]*"' | sed 's/.*value="//;s/"//'; }
J3=$S/c3.txt; J4=$S/c4.txt
ok "antispam: email desechable rechazado" 'registrar 127.0.0.31 tirar tirar@mailinator.com $S/c0.txt | grep -q "de usar y tirar"'
ok "antispam: el registro tiene campo trampa oculto" 'curl -s $R $P/registro | grep -q "class=\"oculto\" aria-hidden=\"true\"><label>No rellenes esto <input type=\"text\" name=\"sitio\""'
ok "antispam: alta del spammer" 'registrar 127.0.0.32 qbitsenergy qbits@example.com $J3 | grep -q HTTP303'
verificar_ultimo $J3
ok "antispam: alta de lola (misma IP, 2 de 3)" 'registrar 127.0.0.32 lola lola@example.com $J4 | grep -q HTTP303'
verificar_ultimo $J4
ok "antispam: alta de pepe (misma IP, 3 de 3)" 'registrar 127.0.0.32 pepe pepe@example.com $S/c5.txt | grep -q HTTP303'
ok "antispam: la cuarta alta del día desde la misma IP no entra" 'r=$(registrar 127.0.0.32 cuarto cuarto@example.com $S/c6.txt); echo "$r" | grep -q "varias cuentas hoy" && ! curl -s $R -b $J1 "$P/admin/usuarios?q=cuarto@example" | grep -q "cuarto@example.com"'
T3=$(csrf $J3); T4=$(csrf $J4)
ok "crear blog: campo trampa -> 429" 'm=$(marca $J3); sleep 4; [ "$(code -b $J3 -X POST $P/blogs/nuevo -d csrf=$T3 -d marca=$m -d web=http://x.example -d nombre=trampa -d titulo=x)" = 429 ]'
ok "crear blog: demasiado deprisa" 'm=$(marca $J3); curl -s $R -b $J3 -X POST $P/blogs/nuevo -d csrf=$T3 -d marca=$m -d nombre=deprisa -d titulo=x | grep -q "demasiado deprisa"'
ok "crear blog: sin marca de tiempo no entra" 'curl -s $R -b $J3 -X POST $P/blogs/nuevo -d csrf=$T3 -d nombre=sinmarca -d titulo=x | grep -q "ha caducado"'
m=$(marca $J3); m4=$(marca $J4); sleep 4
ok "spammer crea su blog" '[ "$(code -b $J3 -X POST $P/blogs/nuevo -d csrf=$T3 -d marca=$m -d nombre=qbitsenergy --data-urlencode "titulo=Qbits Energy")" = 303 ]'
ok "lola crea su blog" '[ "$(code -b $J4 -X POST $P/blogs/nuevo -d csrf=$T4 -d marca=$m4 -d nombre=diariodelola --data-urlencode "titulo=El diario de Lola")" = 303 ]'
curl -s $R -b $J3 -o /dev/null -X POST $P/b/qbitsenergy/post/nuevo -d csrf=$T3 -d titulo="About Qbits Energy" -d formato=html --data-urlencode 'texto=<p>Qbits Energy is a leading provider of solar solutions. We offer the best energy storage for your home and business. Visit our <a href="https://www.qbitsenergy.com/">website</a> to learn more.</p>' -d accion=publicar
curl -s $R -b $J4 -o /dev/null -X POST $P/b/diariodelola/post/nuevo -d csrf=$T4 -d titulo="Vuelvo a escribir" -d formato=html --data-urlencode 'texto=<p>Después de muchos años vuelvo a tener un blog. Os dejo <a href="https://lola.example/fotos">mis fotos del verano</a> para empezar.</p>' -d accion=publicar
QB=$(curl -s $R --resolve qbitsenergy.localhost:8080:127.0.0.1 http://qbitsenergy.localhost:8080/)
ok "blog nuevo: noindex" 'echo "$QB" | grep -q "<meta name=\"robots\" content=\"noindex\">"'
ok "blog nuevo: el enlace de fuera con nofollow ugc" 'echo "$QB" | grep -q "<a rel=\"nofollow ugc noopener\" href=\"https://www.qbitsenergy.com/\">website</a>"'
ok "blog nuevo: también en la página de la entrada y en el archivo" 'for f in $(cd data/sites/qbitsenergy && find . -name "*.html" ! -name 404.html); do grep -q "content=\"noindex\"" data/sites/qbitsenergy/$f || exit 1; done'
ok "blog nuevo: fuera de la portada y del listado de www" '! grep -q "qbitsenergy\|diariodelola" data/portada/index.html && ! grep -q "qbitsenergy\|diariodelola" data/portada/blogs.html'
ok "blog nuevo: su dueño ve el aviso de blog nuevo" 'curl -s $R -b $J3 $P/b/qbitsenergy | grep -q "aviso-cuarentena"'
PR=$(curl -s $R http://prueba.localhost:8080/)
ok "blog aprobado (los de siempre): sin noindex ni aviso, en la portada" '! echo "$PR" | grep -q "noindex" && ! curl -s $R -b $J1 $P/b/prueba | grep -q "aviso-cuarentena" && grep -q "prueba.localhost" data/portada/index.html'
ok "blog aprobado: sus enlaces a fuera no se fuerzan (el rel del saneado de siempre)" '! echo "$PR" | grep -q "<a rel=\"nofollow ugc noopener\""'
ok "comentarios: el enlace de quien comenta lleva nofollow ugc (plantilla de los temas)" 'grep -q "<a href=\"{{ c.url }}\" rel=\"nofollow ugc noopener\">" templates/blog/post.html'
recalc
MON=$(curl -s $R -b $J1 $P/admin/monitor)
SOSP=$(echo "$MON" | sed -n '/id="cuarentena"/,/<h3>En cuarentena/p'); ENC=$(echo "$MON" | sed -n '/<h3>En cuarentena/,/<\/table>/p')
ok "monitor: qbitsenergy en «Blogs sospechosos» con el motivo" 'echo "$SOSP" | grep -q "qbitsenergy" && echo "$SOSP" | grep -q "El nombre coincide con el dominio enlazado (qbitsenergy.com)" && echo "$SOSP" | grep -q "About Qbits Energy"'
ok "monitor: el blog de lola en cuarentena, pero no sospechoso" '! echo "$SOSP" | grep -q "diariodelola" && echo "$ENC" | grep -q "diariodelola"'
ok "monitor: botones «Aprobar» y «Borrar como spam»" 'echo "$SOSP" | grep -q "action=\"/admin/blogs/qbitsenergy/aprobar\"" && echo "$SOSP" | grep -q "action=\"/admin/blogs/qbitsenergy/spam\"" && ! echo "$SOSP$ENC" | grep -q "name=\"confirmar\""'
ok "aprobar: solo admin" '[ "$(code -b $J4 -X POST $P/admin/blogs/diariodelola/aprobar -d csrf=$T4)" = 403 ]'
ok "aprobar: el blog de lola sale de la cuarentena" '[ "$(code -b $J1 -X POST $P/admin/blogs/diariodelola/aprobar -d csrf=$T)" = 303 ]'
ok "aprobado: regenerado sin noindex y en la portada" '! curl -s $R --resolve diariodelola.localhost:8080:127.0.0.1 http://diariodelola.localhost:8080/ | grep -q noindex && grep -q "diariodelola" data/portada/index.html'
ok "borrar como spam: solo admin" '[ "$(code -b $J4 -X POST $P/admin/blogs/qbitsenergy/spam -d csrf=$T4 -d confirmar=qbitsenergy)" = 403 ]'
ok "borrar como spam: un blog aprobado, sin escribir su nombre, no se borra" '[ "$(code -b $J1 -X POST $P/admin/blogs/diariodelola/spam -d csrf=$T)" = 400 ] && [ "$(code -b $J1 -X POST $P/admin/blogs/diariodelola/spam -d csrf=$T -d confirmar=diario)" = 400 ] && [ -d data/sites/diariodelola ]'
ok "borrar como spam: en cuarentena basta con el botón" '[ "$(code -b $J1 -X POST $P/admin/blogs/qbitsenergy/spam -d csrf=$T)" = 303 ]'
ok "spam: carpeta del blog borrada" '[ ! -e data/sites/qbitsenergy ] && [ "$(curl -s $R --resolve qbitsenergy.localhost:8080:127.0.0.1 -o /dev/null -w "%{http_code}" http://qbitsenergy.localhost:8080/)" = 404 ]'
ok "spam: copia del blog guardada antes de borrar" 'c=$(ls data/copias/spam/zonalibre-spam-qbitsenergy-*.json 2>/dev/null | head -1); [ -n "$c" ] && grep -q "About Qbits Energy" "$c" && grep -q "qbits@example.com" "$c" && [ "$(stat -c %a "$c" 2>/dev/null || stat -f %Lp "$c")" = 600 ]'
ok "spam: la sesión del spammer ya no vale y no puede entrar" '[ "$(code -b $J3 $P/)" = 303 ] && [ "$(code -X POST $P/entrar -d usuario=qbitsenergy -d password=unacontrasenalarga)" != 303 ]'
ok "spam: su email no puede volver a registrarse (ni con +etiqueta)" 'registrar 127.0.0.33 qbits2 qbits%2B2@example.com $S/c7.txt | grep -q "No se puede crear una cuenta con ese email"'
ok "spam: apuntado en la actividad y fuera de la lista" 'm=$(curl -s $R -b $J1 "$P/admin/monitor?ok=spam&blog=qbitsenergy"); echo "$m" | grep -q "Borrado como spam: qbitsenergy" && echo "$m" | grep -q "cuenta desactivada: qbitsenergy" && ! echo "$m" | sed -n "/id=\"cuarentena\"/,/<\/div>/p" | grep -q "action=\"/admin/blogs/qbitsenergy"'
ok "spam: el de lola sigue en pie" '[ -f data/sites/diariodelola/index.html ]'
# 23. Fecha de publicación: pasada (en su sitio), futura (programada) y cambiarla (redirección)
PB=http://prueba.localhost:8080
# forzar la tarea de las programadas (con --reloj: como si ya fuera esa hora) desde el propio servidor
programadas(){ curl -s $R -b $J1 -X POST $P/admin/programadas -d csrf=$T --data-urlencode "reloj=$1"; }
nueva(){ curl -s $R -b $J1 -o /dev/null -w "%{redirect_url}" -X POST $P/b/prueba/post/nuevo -d csrf=$T --data-urlencode "titulo=$1" -d formato=markdown --data-urlencode "texto=$2" --data-urlencode "fecha=$3" -d accion=publicar; }
ok "editor: campo de fecha en Opciones" 'curl -s $R -b $J1 $P/b/prueba/post/nuevo | grep -q "<input id=\"fecha\" type=\"datetime-local\" name=\"fecha\" value=\"\""'
loc=$(nueva "Entrada del pasado" "Escrita hace mucho." "2004-03-15T18:30")
PASADA=$(echo "$loc" | grep -o 'post/[0-9]*' | cut -d/ -f2)
ok "fecha pasada: se publica" 'echo "$loc" | grep -q "ok=publicado"'
ok "fecha pasada: su URL lleva su mes (2004/03) y la fecha elegida" '[ "$(code $PB/2004/03/entrada-del-pasado.html)" = 200 ] && curl -s $R $PB/2004/03/entrada-del-pasado.html | grep -q "15 de marzo de 2004"'
ARCH=$(curl -s $R $PB/archivo/)
ok "fecha pasada: en el archivo, en «marzo de 2004»" 'echo "$ARCH" | grep -q "marzo de 2004" && echo "$ARCH" | grep -q "href=\"/2004/03/entrada-del-pasado.html\""'
ok "fecha pasada: en orden, detrás de las de otros años" 'L=$(echo "$ARCH" | grep -o "href=\"/[0-9]\{4\}/[0-9]\{2\}/[^\"]*\"" | grep -v "^href=\"/$(date -u +%Y/%m)/" ); [ "$(echo "$L" | tail -1)" = "href=\"/2004/03/entrada-del-pasado.html\"" ] && [ "$(echo "$L" | wc -l)" -gt 3 ]'
ok "fecha pasada: en el feed no sale la primera (va por su fecha)" 'f=$(curl -s $R $PB/feed.xml); [ -n "$f" ] && [ "$(echo "$f" | grep -o "<published>[^<]*" | head -1)" != "<published>2004-03-15T17:30:00Z" ]'
ok "fecha pasada: no sale como novedad en la portada de www" '! grep -q "entrada-del-pasado" data/portada/index.html'
ok "editor: muestra la fecha que tiene, en hora de España" 'curl -s $R -b $J1 $P/b/prueba/post/$PASADA | grep -q "name=\"fecha\" value=\"2004-03-15T18:30\""'
ok "fecha que no se entiende: error y no se guarda" 'curl -s $R -b $J1 -X POST $P/b/prueba/post/nuevo -d csrf=$T -d titulo=Malfecha -d formato=markdown -d texto=x -d fecha=mañana -d accion=publicar | grep -q "no se entiende"'
# futura: programada
FUT=$(date -u -d "+3 days" +%Y-%m-%dT10:00 2>/dev/null || date -u -v+3d +%Y-%m-%dT10:00)
FY=${FUT:0:4}; FM=${FUT:5:2}
loc=$(nueva "Entrada del futuro" "PROGRAMADA-SECRETA" "$FUT")
FUTURA=$(echo "$loc" | grep -o 'post/[0-9]*' | cut -d/ -f2)
ok "fecha futura: queda programada" 'echo "$loc" | grep -q "ok=programado"'
ok "programada: no está en el blog, ni en el feed, ni en el archivo, ni en www" '! grep -rq "PROGRAMADA-SECRETA\|entrada-del-futuro" data/sites/prueba && ! grep -q "entrada-del-futuro" data/portada/index.html'
ok "programada: su URL da 404, no 410" '[ "$(code $PB/$FY/$FM/entrada-del-futuro.html)" = 404 ]'
ok "programada: en la lista del panel con su etiqueta y sin «Compartir en X»" 'l=$(curl -s $R -b $J1 $P/b/prueba); echo "$l" | grep -q "etiqueta programada\">Programada · [0-9]*/[0-9]*/$FY [0-9][0-9]:00<" && ! echo "$l" | grep -q "entrada-del-futuro.html"'
ok "programada: el botón dice «Programar»" 'curl -s $R -b $J1 $P/b/prueba/post/$FUTURA | grep -q "id=\"boton-publicar\"[^>]*>Programar</button>"'
ok "programada: no se puede comentar todavía" '[ "$(code $P/comentar/$FUTURA)" = 404 ]'
ok "forzar la tarea: sin sesión de admin no se puede" '[ "$(code -X POST $P/admin/programadas -d csrf=x)" != 200 ]'
programadas >/dev/null
ok "programada: antes de su hora la tarea no la publica" '[ "$(code $PB/$FY/$FM/entrada-del-futuro.html)" = 404 ]'
ok "forzar la tarea con el reloj adelantado: la publica" 'programadas "$(date -u -d "+4 days" +%Y-%m-%d 2>/dev/null || date -u -v+4d +%Y-%m-%d)" | grep -q "^1 entradas"'
ok "programada: al llegar su hora se publica sola (blog y feed)" '[ "$(code $PB/$FY/$FM/entrada-del-futuro.html)" = 200 ] && curl -s $R $PB/feed.xml | grep -q "entrada-del-futuro"'
ok "programada: en el panel ya figura como publicada" 'curl -s $R -b $J1 $P/b/prueba | grep -q "entrada-del-futuro.html" && ! curl -s $R -b $J1 $P/b/prueba | grep -q "etiqueta programada"'
# cambiar la fecha de una publicada: cambia la URL y la vieja lleva a la nueva
curl -s $R -b $J1 -o /dev/null -X POST $P/b/prueba/post/$PASADA -d csrf=$T --data-urlencode "titulo=Entrada del pasado" -d slug=entrada-del-pasado -d formato=markdown --data-urlencode "texto=Escrita hace mucho." -d fecha=2005-07-01T12:00 -d accion=publicar
ok "cambiar la fecha: nueva URL (2005/07)" '[ "$(code $PB/2005/07/entrada-del-pasado.html)" = 200 ]'
ok "cambiar la fecha: la URL vieja lleva a la nueva" 'curl -s $R $PB/2004/03/entrada-del-pasado.html | grep -q "/2005/07/entrada-del-pasado.html"'
ok "cambiar la fecha: el archivo la pone en julio de 2005" 'curl -s $R $PB/archivo/ | grep -q "julio de 2005"'
# pasar una publicada al futuro: desaparece (404) hasta su hora
curl -s $R -b $J1 -o /dev/null -X POST $P/b/prueba/post/$PASADA -d csrf=$T --data-urlencode "titulo=Entrada del pasado" -d slug=entrada-del-pasado -d formato=markdown --data-urlencode "texto=Escrita hace mucho." --data-urlencode "fecha=$FUT" -d accion=publicar
ok "publicada pasada al futuro: sus URLs dan 404 (no 410) hasta su hora" '[ "$(code $PB/2005/07/entrada-del-pasado.html)" = 404 ] && [ "$(code $PB/2004/03/entrada-del-pasado.html)" = 404 ]'
# 24. Admin: blogs por su última entrada y usuarios por su último post (las de fecha futura no cuentan);
# sin entradas, al final y de más nuevo a más viejo
pos(){ echo "$1" | grep -n -- "$2" | head -1 | cut -d: -f1; }
antes(){ local a b; a=$(pos "$1" "$2"); b=$(pos "$1" "$3"); [ -n "$a" ] && [ -n "$b" ] && [ "$a" -lt "$b" ]; }
curl -s $R -b $J4 -o /dev/null -X POST $P/b/diariodelola/post/nuevo -d csrf=$T4 --data-urlencode "titulo=Lo último de <b>Lola</b>" -d formato=markdown -d texto=hoy -d accion=publicar
AB=$(curl -s $R -b $J1 $P/admin | grep -o 'href="/b/[a-z0-9]*"><b>' | sed 's/href="\/b\///;s/".*//')
ok "admin blogs: el de la última entrada, el primero" '[ "$(echo "$AB" | head -1)" = diariodelola ] && antes "$AB" "^diariodelola$" "^prueba$"'
ok "admin blogs: los que no tienen entradas, al final y del más nuevo al más viejo" 'antes "$AB" "^prueba$" "^barra5$" && antes "$AB" "^barra5$" "^barra4$" && antes "$AB" "^barra2$" "^barra1$" && [ "$(echo "$AB" | tail -1)" = barra1 ]'
HOY=$(TZ=Europe/Madrid date +%d/%m/%Y); HOYU=$(date -u +%d/%m/%Y)
ok "admin blogs: columna «Última entrada» con la fecha y el título enlazado (sin etiquetas)" 'a=$(curl -s $R -b $J1 $P/admin); echo "$a" | grep -q "<th>Última entrada</th>" && echo "$a" | grep -q "class=\"fecha\">\($HOY\|$HOYU\)</span><br><a href=\"http://diariodelola.localhost:8080/[0-9]*/[0-9]*/lo-ultimo-de[-a-z]*.html\"[^>]*>Lo último de Lola</a>"'
ok "admin blogs: una publicada con fecha futura no cuenta como última" '! curl -s $R -b $J1 $P/admin | grep -q ">Entrada del futuro</a>"'
ok "admin blogs: los otros órdenes siguen funcionando" '[ "$(curl -s $R -b $J1 "$P/admin?orden=nombre" | grep -o "href=\"/b/[a-z0-9]*\"><b>" | head -1)" = "href=\"/b/barra1\"><b>" ] && [ "$(curl -s $R -b $J1 "$P/admin?orden=nuevos" | grep -o "href=\"/b/[a-z0-9]*\"><b>" | head -1)" = "href=\"/b/diariodelola\"><b>" ]'
AU=$(curl -s $R -b $J1 $P/admin/usuarios | grep -o '<td><b>[^<]*</b>' | sed 's/<td><b>//;s/<.*//')
ok "admin usuarios: por su último post (lola, roge, ana)" '[ "$(echo "$AU" | head -1)" = lola ] && antes "$AU" "^lola$" "^roge$" && antes "$AU" "^roge$" "^ana$"'
ok "admin usuarios: sin posts, al final y del alta más nueva a la más vieja" 'antes "$AU" "^ana$" "^pepe$" && { ! echo "$AU" | grep -q "^qbitsenergy$" || antes "$AU" "^pepe$" "^qbitsenergy$"; }'
ok "admin usuarios: columna «Último post» con la fecha y el título" 'u=$(curl -s $R -b $J1 $P/admin/usuarios); echo "$u" | grep -q "<th>Último post</th>" && echo "$u" | grep -q ">Lo último de Lola</a>" && echo "$u" | grep -q "data-et=\"Último post\">—</td>"'
ok "admin: en el móvil, cada fila es una tarjeta" 'grep -q "\.admin-lista td\[data-et\]::before" templates/panel/panel.css'
# 25. Lista de entradas del panel: tandas de 100 con cursor y scroll infinito (lista.js);
# un blog con más de una tanda llega hasta la más antigua, sin duplicados
curl -s $R -b $J1 -o /dev/null -X POST $P/blogs/nuevo -d csrf=$T -d nombre=muchas -d titulo=Muchas
curl -s $R -b $J1 -o /dev/null -X POST $P/b/muchas/post/nuevo -d csrf=$T -d titulo="La más antigua" -d formato=markdown -d texto=x -d fecha=1999-01-01T10:00 -d accion=publicar
# 200 con la misma fecha (el cursor tiene que desempatar por id) y 30 en fechas distintas
for i in $(seq 1 200); do curl -s $R -b $J1 -o /dev/null -X POST $P/b/muchas/post/nuevo -d csrf=$T -d titulo="Igual $i" -d formato=markdown -d texto=x -d fecha=2001-01-01T12:00 -d accion=publicar; done
for i in $(seq 1 30); do curl -s $R -b $J1 -o /dev/null -X POST $P/b/muchas/post/nuevo -d csrf=$T -d titulo="Suelta $i" -d formato=markdown -d texto=x -d fecha=2002-01-$(printf %02d $(( (i % 28) + 1 )))T09:00 -d accion=publicar; done
for i in 1 2; do curl -s $R -b $J1 -o /dev/null -X POST $P/b/muchas/post/nuevo -d csrf=$T -d titulo="Borrador $i" -d formato=markdown -d texto=x -d accion=borrador; done
L1=$(curl -s $R -b $J1 $P/b/muchas)
ok "lista: la primera tanda trae 100 filas, con los borradores arriba" '[ "$(echo "$L1" | grep -c "<tr data-id=")" = 100 ] && [ "$(echo "$L1" | grep -o "class=\"etiqueta[^\"]*\">\(borrador\|publicada\)<" | head -2 | grep -c ">borrador<")" = 2 ]'
ok "lista: «Ver más» (sin JS) y lista.js" 'echo "$L1" | grep -q "href=\"/b/muchas?despues=0_[0-9]\{14\}_[0-9]*\" data-fragmento=\"/b/muchas/entradas/mas?despues=0_" && echo "$L1" | grep -q "src=\"/static/lista.js?v="'
ok "lista: las publicadas llevan «Compartir en X»" 'echo "$L1" | grep -q "Compartir en X ↗"'
IDS=$(echo "$L1" | grep -o '<tr data-id="[0-9]*"' | grep -o '[0-9]*'); CUR=$(echo "$L1" | grep -o 'data-fragmento="[^"]*"' | sed 's/.*despues=//;s/"//'); TANDAS=1; ULT=""
while [ -n "$CUR" ] && [ $TANDAS -lt 10 ]; do
  F=$(curl -s $R -b $J1 "$P/b/muchas/entradas/mas?despues=$CUR"); TANDAS=$((TANDAS+1)); ULT="$F"
  IDS="$IDS
$(echo "$F" | grep -o '<tr data-id="[0-9]*"' | grep -o '[0-9]*')"
  CUR=$(echo "$F" | grep -o 'data-siguiente="[^"]*"' | sed 's/data-siguiente="//;s/"//')
done
ok "lista: siguiendo el cursor se ven las 233, sin duplicados, en 3 tandas" '[ "$(echo "$IDS" | grep -c .)" = 233 ] && [ "$(echo "$IDS" | sort -u | grep -c .)" = 233 ] && [ $TANDAS = 3 ]'
ok "lista: la última tanda acaba en la más antigua y sin cursor" 'echo "$ULT" | grep -o "<a href=\"/b/muchas/post/[0-9]*\">[^<]*</a>" | tail -1 | grep -q "La más antigua" && echo "$ULT" | grep -q "<tbody data-siguiente=\"\">"'
ok "lista: el fragmento trae «Compartir en X»" 'echo "$ULT" | grep -q "Compartir en X ↗"'
C2=$(echo "$L1" | grep -o 'href="/b/muchas?despues=[^"]*"' | sed 's/href="//;s/"//')
ok "lista: «Ver más» sin JS abre la página siguiente entera" 'h=$(curl -s $R -b $J1 "$P$C2"); [ "$(echo "$h" | grep -c "<tr data-id=")" = 100 ] && echo "$h" | grep -q "Volver a las más recientes"'
ok "lista: otro usuario recibe 403 en el endpoint" '[ "$(code -b $J4 "$P/b/muchas/entradas/mas?despues=0_20010101120000_999999")" = 403 ]'
ok "lista: sin sesión no entra y un cursor roto da 400" '[ "$(code "$P/b/muchas/entradas/mas?despues=0_20010101120000_9")" != 200 ] && [ "$(code -b $J1 "$P/b/muchas/entradas/mas?despues=basura")" = 400 ]'
ok "lista: lista.js se sirve" '[ "$(code $P/static/lista.js)" = 200 ]'
# 26. «Editar / Borrar» en las páginas del blog (editar.js, ver src/web/editar.rs): las páginas son
# iguales para todos; el panel dice, con CORS solo para el propio blog, qué puede editar quien mira
BO="Origin: http://prueba.localhost:8080"
api(){ curl -s $R "$@"; }
hdr(){ curl -s $R -D - -o /dev/null "$@" | tr -d '\r'; }
loc=$(curl -s $R -b $J1 -o /dev/null -w "%{redirect_url}" -X POST $P/b/prueba/post/nuevo -d csrf=$T -d titulo="Para editar desde el blog" -d formato=markdown -d texto=hola -d accion=publicar)
EID=$(echo "$loc" | grep -o 'post/[0-9]*' | cut -d/ -f2)
loc=$(curl -s $R -b $J2 -o /dev/null -w "%{redirect_url}" -X POST $P/b/prueba/post/nuevo -d csrf=$T2 -d titulo="De Ana desde el blog" -d formato=markdown -d texto=hola -d accion=publicar)
AID=$(echo "$loc" | grep -o 'post/[0-9]*' | cut -d/ -f2)
EURL=$(curl -s $R -b $J1 $P/b/prueba/post/$EID | grep -o 'href="http://prueba.localhost:8080/[0-9]*/[0-9]*/[^"]*\.html"' | head -1 | sed 's/href="//;s/"//')
EP=$(curl -s $R "$EURL")
ok "editar: la entrada lleva editar.js con el blog y su id, y el <article> su data-post-id" '[ -n "$EID" ] && echo "$EP" | grep -q "<script src=\"$P/static/editar.js?v=[0-9a-f]*\" data-blog=\"prueba\" data-post=\"$EID\" defer></script>" && echo "$EP" | grep -q "<article class=\"entrada\" data-post-id=\"$EID\">"'
ok "editar: la portada también lleva editar.js (sin data-post) y el archivo igual" 'curl -s $R http://prueba.localhost:8080/ | grep -q "/static/editar.js?v=[0-9a-f]*\" data-blog=\"prueba\" defer>" && curl -s $R http://prueba.localhost:8080/archivo/ | grep -q "/static/editar.js"'
ok "editar: editar.js se sirve" '[ "$(code $P/static/editar.js)" = 200 ] && curl -s $R $P/static/editar.js | grep -q "puedo-editar"'
ok "editar: sin sesión no hay botones ({} con CORS del blog, sin token)" 'h=$(hdr -H "$BO" "$P/api/puedo-editar?blog=prueba&posts=$EID"); [ "$(api -H "$BO" "$P/api/puedo-editar?blog=prueba&posts=$EID")" = "{}" ] && echo "$h" | grep -qi "^access-control-allow-origin: http://prueba.localhost:8080$" && echo "$h" | grep -qi "^cache-control: private, no-store$"'
J=$(api -b $J1 -H "$BO" "$P/api/puedo-editar?blog=prueba&posts=$EID,$AID,abc")
ok "editar: el dueño los ve (todas, con token)" 'echo "$J" | grep -q "\"todos\":true" && echo "$J" | grep -q "\"ids\":\[\($EID,$AID\|$AID,$EID\)\]" && echo "$J" | grep -q "\"token\":\"[0-9a-f]\{64\}\""'
ok "editar: con CORS para el blog, credenciales, Vary: Origin y sin caché" 'h=$(hdr -b $J1 -H "$BO" "$P/api/puedo-editar?blog=prueba&posts=$EID"); echo "$h" | grep -qi "^access-control-allow-origin: http://prueba.localhost:8080$" && echo "$h" | grep -qi "^access-control-allow-credentials: true$" && echo "$h" | grep -qi "^vary: .*origin" && echo "$h" | grep -qi "^cache-control: private, no-store$"'
ok "editar: un Origin ajeno no obtiene CORS ni sabe si hay sesión" '(for o in "Origin: http://evil.localhost:8080" "Origin: http://diariodelola.localhost:8080" "Origin: http://prueba.localhost:8080.evil.com" "Origin: null"; do h=$(hdr -b $J1 -H "$o" "$P/api/puedo-editar?blog=prueba&posts=$EID"); ! echo "$h" | grep -qi "^access-control-allow" || exit 1; [ "$(api -b $J1 -H "$o" "$P/api/puedo-editar?blog=prueba&posts=$EID")" = "{}" ] || exit 1; done) && [ "$(api -b $J1 "$P/api/puedo-editar?blog=prueba&posts=$EID")" = "{}" ]'
ok "editar: la autora solo ve los suyos" 'j=$(api -b $J2 -H "$BO" "$P/api/puedo-editar?blog=prueba&posts=$EID,$AID"); echo "$j" | grep -q "\"todos\":false" && echo "$j" | grep -q "\"ids\":\[$AID\]"'
ok "editar: otro usuario (sin permiso en el blog) no ve nada" '[ "$(api -b $J4 -H "$BO" "$P/api/puedo-editar?blog=prueba&posts=$EID")" = "{}" ]'
TK=$(echo "$J" | sed 's/.*"token":"\([0-9a-f]*\)".*/\1/')
TKA=$(api -b $J2 -H "$BO" "$P/api/puedo-editar?blog=prueba&posts=$AID" | sed 's/.*"token":"\([0-9a-f]*\)".*/\1/')
ok "editar: «Editar» abre el editor con vuelta a la entrada" 'e=$(curl -s $R -b $J1 "$P/b/prueba/post/$EID?volver=1"); echo "$e" | grep -q "name=\"volver\" value=\"1\"" && echo "$e" | grep -q "← Volver a la entrada" && ! curl -s $R -b $J1 "$P/b/prueba/post/$EID" | grep -q "name=\"volver\""'
ok "editar: al guardar, vuelve a la URL de la entrada" '[ "$(curl -s $R -b $J1 -o /dev/null -w "%{redirect_url}" -X POST $P/b/prueba/post/$EID -d csrf=$T -d titulo="Para editar desde el blog" -d formato=markdown -d texto=editada -d volver=1 -d accion=publicar)" = "$EURL" ] && curl -s $R "$EURL" | grep -q "editada"'
ok "editar: guardar en borrador con vuelta se queda en el panel" 'curl -s $R -b $J2 -o /dev/null -w "%{redirect_url}" -X POST $P/b/prueba/post/$AID -d csrf=$T2 -d titulo="De Ana desde el blog" -d formato=markdown -d texto=hola -d volver=1 -d accion=borrador | grep -q "/b/prueba/post/$AID?ok="'
ok "borrar: otro usuario recibe 403" '[ "$(code -b $J4 -H "$BO" -X POST $P/api/borrar-entrada -d blog=prueba -d id=$EID -d token=$TK)" = 403 ]'
ok "borrar: la autora no borra la entrada del dueño (403)" '[ "$(code -b $J2 -H "$BO" -X POST $P/api/borrar-entrada -d blog=prueba -d id=$EID -d token=$TKA)" = 403 ]'
ok "borrar: sin sesión, sin token o con el token de otra sesión, 403" '[ "$(code -H "$BO" -X POST $P/api/borrar-entrada -d blog=prueba -d id=$EID -d token=$TK)" = 403 ] && [ "$(code -b $J1 -H "$BO" -X POST $P/api/borrar-entrada -d blog=prueba -d id=$EID -d token=x)" = 403 ] && [ "$(code -b $J1 -H "$BO" -X POST $P/api/borrar-entrada -d blog=prueba -d id=$EID -d token=$TKA)" = 403 ]'
ok "borrar: desde otro origen (o sin Origin) no vale ni da CORS" '[ "$(code -b $J1 -H "Origin: http://evil.localhost:8080" -X POST $P/api/borrar-entrada -d blog=prueba -d id=$EID -d token=$TK)" = 403 ] && [ "$(code -b $J1 -X POST $P/api/borrar-entrada -d blog=prueba -d id=$EID -d token=$TK)" = 403 ] && ! hdr -b $J1 -H "Origin: http://evil.localhost:8080" -X POST $P/api/borrar-entrada -d blog=prueba -d id=$EID -d token=$TK | grep -qi "^access-control-allow"'
ok "borrar: la entrada sigue ahí" '[ "$(code "$EURL")" = 200 ]'
ok "borrar: el dueño la borra desde el blog y vuelve a la portada" 'r=$(api -b $J1 -H "$BO" -X POST $P/api/borrar-entrada -d blog=prueba -d id=$EID -d token=$TK); echo "$r" | grep -q "\"ok\":true" && echo "$r" | grep -q "\"portada\":\"http://prueba.localhost:8080/\"" && [ "$(code "$EURL")" != 200 ] && ! curl -s $R http://prueba.localhost:8080/ | grep -q "Para editar desde el blog"'
ok "borrar: la autora borra la suya" 'api -b $J2 -H "$BO" -X POST $P/api/borrar-entrada -d blog=prueba -d id=$AID -d token=$TKA | grep -q "\"ok\":true"'
# 27. Imágenes y comentarios del panel: también por tandas de 100 con cursor (lista.js)
# imágenes: ana (autora) y roge suben 110 a prueba (el límite es de 100 por persona y hora)
for i in $(seq 1 70); do curl -s $R -b $J2 -o /dev/null -F csrf=$T2 -F archivo=@$S/peque.png $P/b/prueba/imagenes; done
for i in $(seq 1 40); do curl -s $R -b $J1 -o /dev/null -F csrf=$T -F archivo=@$S/peque.png $P/b/prueba/imagenes; done
I1=$(curl -s $R -b $J1 $P/b/prueba/imagenes)
ok "imágenes: la primera tanda trae 100, con «Ver más» y lista.js" '[ "$(echo "$I1" | grep -c "<figure class=\"carta\" data-id=")" = 100 ] && echo "$I1" | grep -q "href=\"/b/prueba/imagenes?despues=[0-9]*\" data-fragmento=\"/b/prueba/imagenes/mas?despues=[0-9]*\"" && echo "$I1" | grep -q "src=\"/static/lista.js?v="'
IIDS=$(echo "$I1" | grep -o '<figure class="carta" data-id="[0-9]*"' | grep -o '[0-9]*'); CUR=$(echo "$I1" | grep -o 'data-fragmento="[^"]*"' | sed 's/.*despues=//;s/"//'); ICUR0=$CUR; TANDAS=1; ULT=""
while [ -n "$CUR" ] && [ $TANDAS -lt 10 ]; do
  F=$(curl -s $R -b $J1 "$P/b/prueba/imagenes/mas?despues=$CUR"); TANDAS=$((TANDAS+1)); ULT="$F"
  IIDS="$IIDS
$(echo "$F" | grep -o '<figure class="carta" data-id="[0-9]*"' | grep -o '[0-9]*')"
  CUR=$(echo "$F" | grep -o 'data-siguiente="[^"]*"' | sed 's/data-siguiente="//;s/"//')
done
ok "imágenes: siguiendo el cursor salen todas (más de 110), sin duplicados" 'n=$(echo "$IIDS" | grep -c .); [ $n -gt 110 ] && [ "$(echo "$IIDS" | sort -u | grep -c .)" = $n ] && [ $TANDAS -ge 2 ]'
ok "imágenes: la última tanda acaba en la más antigua, sin cursor, con su «Borrar» y su dirección" '[ "$(echo "$ULT" | grep -o "data-id=\"[0-9]*\"" | grep -o "[0-9]*" | tail -1)" = "$(echo "$IIDS" | sort -n | head -1)" ] && echo "$ULT" | grep -q "value=\"http://prueba.localhost:8080/imagenes/[^\"]*\" readonly" && echo "$ULT" | grep -q "<div data-siguiente=\"\">" && echo "$ULT" | grep -q "data-confirmar=\"¿Borrar esta imagen?" && echo "$ULT" | grep -q "name=\"csrf\" value=\"$T\""'
ok "imágenes: «Ver más» sin JS abre la página siguiente entera" 'h=$(curl -s $R -b $J1 "$P/b/prueba/imagenes?despues=$ICUR0"); echo "$h" | grep -q "<figure class=\"carta\" data-id=" && echo "$h" | grep -q "Volver a las más recientes"'
ok "imágenes: otro usuario recibe 403 y un cursor roto 400" '[ "$(code -b $J4 "$P/b/prueba/imagenes/mas?despues=$ICUR0")" = 403 ] && [ "$(code -b $J1 "$P/b/prueba/imagenes/mas?despues=basura")" = 400 ]'
ok "imágenes: «Borrar» y «copiar» delegados (valen para lo que llega luego)" 'grep -q "document.addEventListener(\"submit\"" templates/panel/editor.js && grep -q "matches(\".copiar\")" templates/panel/editor.js'
# comentarios: 105 aprobados (5 a la misma hora: el cursor desempata por id) importados de WordPress a muchas
python3 -I - "$S/wpc.xml" <<'PYEOF'
import sys
c = ''.join(f"""<wp:comment><wp:comment_author>Lector {i}</wp:comment_author><wp:comment_date_gmt>2010-{(i % 12) + 1:02d}-{(i % 27) + 1:02d} {10 if i < 100 else 23}:{0 if i >= 100 else i % 60:02d}:00</wp:comment_date_gmt><wp:comment_content>COMENTARIO-{i}</wp:comment_content><wp:comment_approved>1</wp:comment_approved></wp:comment>""" for i in range(105))
open(sys.argv[1], 'w').write(f"""<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:content="http://purl.org/rss/1.0/modules/content/" xmlns:wp="http://wordpress.org/export/1.2/">
<channel><title>Muchos comentarios</title><link>https://muchos.example</link><wp:wxr_version>1.2</wp:wxr_version>
<item><title>Entrada comentada</title><link>https://muchos.example/?p=1</link><content:encoded><![CDATA[<p>Hola</p>]]></content:encoded>
<wp:post_id>1</wp:post_id><wp:post_date>2010-01-01 10:00:00</wp:post_date><wp:post_date_gmt>2010-01-01 10:00:00</wp:post_date_gmt>
<wp:post_name>entrada-comentada</wp:post_name><wp:status>publish</wp:status><wp:post_type>post</wp:post_type>{c}</item>
</channel></rss>""")
PYEOF
code -b $J1 -F csrf=$T -F archivo=@$S/wpc.xml $P/b/muchas/importar/wordpress/subir >/dev/null
WCK=$(curl -s $R -b $J1 $P/b/muchas/importar/wordpress | grep -o "value=\"wp-[0-9a-f]*\" id=\"p-[0-9]*\" checked" | sed 's/value="//;s/".*//' | sed 's/^/-d p=/' | tr '\n' ' ')
code -b $J1 -X POST $P/b/muchas/importar/wordpress/importar -d csrf=$T -d estado=original $WCK >/dev/null
for i in $(seq 1 60); do curl -s $R -b $J1 $P/b/muchas/importar/wordpress | grep -q "Importación terminada" && break; sleep 0.5; done
C1=$(curl -s $R -b $J1 "$P/b/muchas/comentarios?estado=approved")
ok "comentarios: la primera tanda trae 100, con «Ver más» (con el estado) y lista.js" '[ "$(echo "$C1" | grep -c "<div class=\"comentario\" data-id=")" = 100 ] && echo "$C1" | grep -q "href=\"/b/muchas/comentarios?estado=approved&amp;despues=[0-9]\{14\}_[0-9]*\" data-fragmento=\"/b/muchas/comentarios/mas?estado=approved&amp;despues=" && echo "$C1" | grep -q "src=\"/static/lista.js?v="'
CCUR=$(echo "$C1" | grep -o 'data-fragmento="[^"]*"' | sed 's/.*despues=//;s/"//')
CF=$(curl -s $R -b $J1 "$P/b/muchas/comentarios/mas?estado=approved&despues=$CCUR")
ok "comentarios: la segunda tanda trae las 5 que faltan, sin cursor ni duplicados, con sus botones" 'ids=$( (echo "$C1"; echo "$CF") | grep -o "<div class=\"comentario\" data-id=\"[0-9]*\"" | grep -o "[0-9]*"); [ "$(echo "$ids" | grep -c .)" = 105 ] && [ "$(echo "$ids" | sort -u | grep -c .)" = 105 ] && echo "$CF" | grep -q "<div data-siguiente=\"\">" && echo "$CF" | grep -q "/comentarios/[0-9]*/spam\"><input type=\"hidden\" name=\"csrf\" value=\"$T\"" && ! echo "$CF" | grep -q "/aprobar\""'
ok "comentarios: salen todos los importados" '[ "$( (echo "$C1"; echo "$CF") | grep -o "COMENTARIO-[0-9]*" | sort -u | grep -c .)" = 105 ]'
ok "comentarios: «Ver más» sin JS abre la página siguiente del mismo estado" 'h=$(curl -s $R -b $J1 "$P/b/muchas/comentarios?estado=approved&despues=$CCUR"); [ "$(echo "$h" | grep -c "<div class=\"comentario\" data-id=")" = 5 ] && echo "$h" | grep -q "Volver a los más recientes"'
ok "comentarios: otro usuario recibe 403 y un cursor roto 400" '[ "$(code -b $J4 "$P/b/muchas/comentarios/mas?estado=approved&despues=$CCUR")" = 403 ] && [ "$(code -b $J1 "$P/b/muchas/comentarios/mas?estado=approved&despues=basura")" = 400 ]'
echo; echo "RESULTADO: $pass OK, $fail fallos"
