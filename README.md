# zonalibre

Software de blogs de zonalibre.org, en Rust.

- **Panel** (`panel.zonalibre.org`): la única parte dinámica. Registro, login, blogs, entradas, aspecto, comentarios.
- **Blogs** (`<nombre>.zonalibre.org`): HTML estático generado al publicar. Sin PHP ni nada que se ejecute.
- **Base de datos**: MariaDB (10.5 o superior).
- **Imágenes**: se suben desde el panel o por MCP (`subir_imagen` en base64, o `preparar_subida`: un enlace temporal para subir el fichero con `curl -T`), se recodifican (sin metadatos, máx. 2000 px; los GIF conservan la animación) y se guardan fuera de la carpeta generada, con su nombre en `imagenes/AAAA/MM/`. Al guardar una entrada, las imágenes sueltas que usa pasan a `imagenes/AAAA/MM/<slug-de-la-entrada>/` y su texto se corrige (salvo las que ya use otra entrada o el aspecto del blog).
- **Editor visual del aspecto** (`/b/<blog>/aspecto`): controles a la izquierda (tema, paletas de colores, letra del texto y de los títulos, ancho, columna lateral a la izquierda/derecha/sin ella, portada con entradas completas, tarjetas o solo títulos, cabecera centrada y con imagen del blog) y a la derecha la vista previa en vivo, en ordenador o móvil y de la portada o una entrada. Cada cambio pide al panel una vista previa sin guardar (`POST /b/<blog>/aspecto/vista`), que se genera en memoria y se sirve un rato en `/b/<blog>/borrador/<nombre>/vista/`; nada cambia en el blog hasta «Publicar el aspecto». El CSS propio queda como opción avanzada. En las plantillas de Movable Type, «Vista previa sin guardar» hace lo mismo con el texto que hay en el cuadro. Por MCP, `cambiar_aspecto` admite los mismos ajustes (`lateral`, `fuente_titulos`, `cabecera_imagen`, `cabecera_alto`, `cabecera_centrada`, `listado`). Código en `src/web/editor.rs` y `templates/panel/aspecto.js`.
- **Temas**: Moderno, Revista, Cuaderno, Foto y Bitácora (adaptables al móvil, con tipografías actuales y, salvo Foto, modo oscuro automático), más los tres de siempre (Clásico, Minimal, Nocturno). Cada tema propone su disposición (columna, portada, ancho, letra), que el editor aplica al elegirlo y luego se puede cambiar. El modo oscuro usa `prefers-color-scheme`: los blogs no llevan JavaScript.
- **Tipografías propias**: once familias libres (SIL OFL) en `templates/fuentes/` (origen y licencias en su `LEEME.md`), dentro del binario. Cada blog publica en `/fuentes/` solo las que usa, así que los lectores no se conectan a Google ni a nadie más. El panel las sirve en `/static/fuentes/` para el editor y las vistas previas.
- **Diseñar con IA (MCP)**: con el permiso «aspecto», las instrucciones del servidor MCP explican a la IA cómo diseñar el blog (ver_aspecto, subir imágenes con preparar_subida, cambiar_aspecto, comprobar y deshacer con el historial). `cambiar_aspecto` admite `diseno` ("tema" o "plantilla": pasar un blog de su plantilla de Movable Type a los temas de zonalibre y volver) y `aplicar_sugerencias` (dejar el blog como propone el tema y afinar encima).
- **Plantillas propias nuevas**: cualquier blog fuera de la cuarentena puede hacerse su HTML entero, no solo los importados de Movable Type. Con el mismo intérprete (`src/mt`) y las mismas tablas; lo nuevo está en `src/nuevas.rs`. Panel: `/b/<blog>/plantillas`. MCP: `guia_plantillas` (`templates/plantilla/GUIA.md`), `empezar_plantilla` (el tema actual escrito como plantilla, `templates/plantilla/*.mtml`), `crear_plantilla`, `guardar_plantilla`, `borrar_plantilla` y `vista_previa_plantilla` (el blog generado en `<blog>/_vista/<al azar>/`, sin contraseña, noindex, caduca en un día). Se publica con `cambiar_aspecto diseno="plantilla"`. **JavaScript** (`blogs.js_propio`): solo lo activa un administrador, blog a blog, en el panel; nunca un agente, porque para el navegador los blogs y el panel son el mismo sitio. Al generar se marcan los `<script>` escritos en las plantillas (los colados en entradas o comentarios se siguen quitando), el código en línea sale a `/js/zl-<huella>.js` y el blog lleva la marca `.con-js`, con la que Apache le pone su CSP (hay que instalar `deploy/apache-zonalibre-blogs-nuevos.conf`; sin ella todo funciona menos el JavaScript).
- **Historial del aspecto**: cada cambio de aspecto (formulario de Aspecto, Plantillas, cambio de diseño, o por MCP `cambiar_aspecto` / `guardar_plantilla`) guarda una versión completa: diseño, tema, ajustes y el texto de las plantillas de Movable Type (cada texto se guarda una vez por contenido). Se guardan 200 por blog y la primera no se borra nunca. En el panel (`/b/<blog>/historial`) cada versión tiene vista previa (en un iframe sin scripts, servida por el panel con CSP `sandbox`) y «Volver a esta», que también se guarda como versión nueva; por MCP, `historial_aspecto` y `volver_a_version`. Código en `src/versiones.rs` y `src/web/historial.rs`.

## Desarrollo

Hace falta MariaDB en local (`brew install mariadb`) con una base `zonalibre` y su usuario.
La conexión va en un fichero `.env` (no se sube a git):

```
ZL_DATABASE_URL=mysql://zonalibre:CLAVE@127.0.0.1:3306/zonalibre
```

Arrancar MariaDB (sin dejarlo como servicio) y el servidor:

```bash
/opt/homebrew/opt/mariadb/bin/mariadbd-safe --datadir=/opt/homebrew/var/mysql &
cargo run -- serve
```

- Panel: http://panel.localhost:8080
- Blogs: http://&lt;nombre&gt;.localhost:8080 (en desarrollo los sirve el propio binario; en producción, Apache)
- En desarrollo, el primer usuario que se registra es administrador. En producción nunca: se nombra con `zonalibre make-admin <usuario>`.
- Emails (verificación, recuperar contraseña): en producción salen por SMTP de Brevo (`ZL_SMTP_URL`, `ZL_MAIL_FROM` en `/etc/zonalibre/zonalibre.env`). Sin SMTP, o si el envío falla, se escriben en `data/correo-saliente.log`.
- Bajas de los avisos por correo (correos que el usuario no ha pedido, como el aviso a los usuarios antiguos): cada aviso lleva un enlace firmado `panel/baja?t=…` y las cabeceras `List-Unsubscribe` + `List-Unsubscribe-Post` (botón «Cancelar suscripción» de Gmail, Yahoo y Outlook). La baja queda en `users.no_escribir` (con su motivo) y quien la tiene no recibe más avisos; los correos de su cuenta sí. Las respuestas «baja», los rebotes y las quejas se apuntan con `zonalibre baja <email> --motivo respuesta|rebote|queja`. Código en `src/bajas.rs` y `src/web/bajas.rs`.
- Aviso a los usuarios antiguos de Movable Type («tu blog sigue vivo», en texto y HTML): `zonalibre aviso-antiguos` dice cuántos quedan, `--prueba <usuario>` se lo manda solo a ese usuario y `--enviar --limite 250` manda una tanda (Brevo gratis: 300 al día). Se salta a quien ya entró en el panel, está de baja o ya lo recibió (`avisos_enviados`). Código en `src/aviso.rs`.

Pruebas:

```bash
cargo test                       # unitarias
# con la base vacía (DROP/CREATE DATABASE zonalibre) y rm -rf data:
cargo run -- serve               # y en otra terminal:
tests/e2e.sh                     # de punta a punta contra el servidor
```

Otros comandos:

```bash
cargo run -- build [blog]        # regenerar uno o todos los blogs
cargo run -- make-admin <usuario>
```

## Configuración (variables de entorno)

| Variable | Desarrollo | Producción |
|---|---|---|
| `ZL_DEV` | `1` | `0` |
| `ZL_DATABASE_URL` | `mysql://zonalibre:…@127.0.0.1:3306/zonalibre` | igual, con su clave |
| `ZL_DATA_DIR` | `data` | p. ej. `/var/lib/zonalibre` |
| `ZL_SITES_DIR` | `data/sites` | p. ej. `/var/www/zonalibre-blogs` |
| `ZL_UPLOADS_DIR` | `data/uploads` | p. ej. `/var/lib/zonalibre/uploads` |
| `ZL_BASE_DOMAIN` | `localhost:8080` | `zonalibre.org` |
| `ZL_PANEL_URL` | `http://panel.localhost:8080` | `https://panel.zonalibre.org` |
| `ZL_BIND` | `127.0.0.1:8080` | `127.0.0.1:8080` (detrás de Apache) |

## Seguridad, en resumen

- Contraseñas con Argon2id; sesiones con token aleatorio (en la base solo se guarda su hash).
- La cookie de sesión es solo de `panel.` (sin `Domain`), `HttpOnly`, `Secure` y `SameSite=Lax`.
- Todos los formularios del panel llevan token CSRF y se comprueba `Origin`, porque los blogs son subdominios del mismo sitio.
- El HTML de las entradas pasa por una lista blanca (ammonia): sin `<script>`, `<iframe>`, atributos `on*` ni `javascript:`.
- Los comentarios son texto plano escapado. Trampa anti-bots, prueba de trabajo, límite por IP y antispam (web/comments.rs): por defecto se publica al momento lo que no es spam; el dueño puede elegir revisar los de personas nuevas o con enlaces, o todos. Se escriben en la propia entrada: «Escribe un comentario» abre el formulario debajo (templates/blog/comentar.js, que va dentro de editar.js) y lo envía al panel con el mismo antispam (`GET /comentar/<id>/token` y el POST con `ajax=1`, con CORS solo para la dirección del blog). Sin JavaScript, el enlace lleva a la página del panel.
- El CSS propio de cada blog va en un fichero aparte y se le quitan `@import`, `javascript:` y `<`.
- Las rutas de los ficheros generados se validan para que nada escriba fuera de la carpeta del blog.
- Las imágenes se decodifican y se vuelven a codificar: se rechaza lo que no sea una imagen real (p. ej. PHP con extensión .jpg) y se eliminan los metadatos. Límite contra bombas de descompresión.

## Estructura

```
src/main.rs        comandos (serve, build, make-admin)
src/config.rs      variables de entorno
src/db.rs          conexión a MariaDB y consultas comunes
src/auth.rs        contraseñas, sesiones, tokens de email
src/render.rs      Markdown, saneado de HTML/CSS, slugs, validaciones
src/themes.rs      temas, tipografías y ajustes de aspecto
src/versiones.rs   historial del aspecto (versiones y vuelta atrás)
src/generator.rs   genera cada blog como HTML estático
src/mailer.rs      envío de emails (SMTP, o a un log si no hay)
src/media.rs       procesado de imágenes subidas
src/web/           servidor HTTP: panel y recepción de comentarios
templates/blog/    plantillas de los blogs
templates/panel/   plantillas, CSS y JS del panel
templates/fuentes/ tipografías de los temas (woff2) y sus licencias
migrations/        esquema de la base de datos
```

## Producción

- Servicio `zonalibre` (systemd, usuario `zonalibre`), binario en `/usr/local/bin/zonalibre`, configuración en `/etc/zonalibre/zonalibre.env`.
- Blogs generados en `/var/www/zonalibre-blogs/<nombre>/`, servidos por Apache; imágenes en `/var/lib/zonalibre/uploads/`.
- Apache: `panel.zonalibre.org` hace de proxy al servicio; en `*.zonalibre.org`, si existe la carpeta del blog nuevo se sirve esa y si no, la del blog antiguo. Copias de estos ficheros en `deploy/`.
- Los nombres de los blogs antiguos están en `reserved_names` para que nadie los registre.
- Desplegar una versión nueva: `deploy/deploy.sh` (compila en claudiobox un binario estático, lo instala y vuelve al anterior si no arranca).
