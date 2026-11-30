# zonalibre

Software de blogs de zonalibre.org, en Rust.

- **Panel** (`panel.zonalibre.org`): la única parte dinámica. Registro, login, blogs, entradas, aspecto, comentarios.
- **Blogs** (`<nombre>.zonalibre.org`): HTML estático generado al publicar. Sin PHP ni nada que se ejecute.
- **Base de datos**: MariaDB (10.5 o superior).
- **Imágenes**: se suben desde el panel o por MCP (`subir_imagen` en base64, o `preparar_subida`: un enlace temporal para subir el fichero con `curl -T`), se recodifican (sin metadatos, máx. 2000 px; los GIF conservan la animación) y se guardan fuera de la carpeta generada, con su nombre en `imagenes/AAAA/MM/`. Al guardar una entrada, las imágenes sueltas que usa pasan a `imagenes/AAAA/MM/<slug-de-la-entrada>/` y su texto se corrige (salvo las que ya use otra entrada o el aspecto del blog).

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
- Los comentarios son texto plano escapado. Trampa anti-bots, límite por IP y moderación opcional.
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
src/themes.rs      temas y ajustes de aspecto
src/generator.rs   genera cada blog como HTML estático
src/mailer.rs      envío de emails (SMTP, o a un log si no hay)
src/media.rs       procesado de imágenes subidas
src/web/           servidor HTTP: panel y recepción de comentarios
templates/blog/    plantillas de los blogs
templates/panel/   plantillas, CSS y JS del panel
migrations/        esquema de la base de datos
```

## Producción

- Servicio `zonalibre` (systemd, usuario `zonalibre`), binario en `/usr/local/bin/zonalibre`, configuración en `/etc/zonalibre/zonalibre.env`.
- Blogs generados en `/var/www/zonalibre-blogs/<nombre>/`, servidos por Apache; imágenes en `/var/lib/zonalibre/uploads/`.
- Apache: `panel.zonalibre.org` hace de proxy al servicio; en `*.zonalibre.org`, si existe la carpeta del blog nuevo se sirve esa y si no, la del blog antiguo. Copias de estos ficheros en `deploy/`.
- Los nombres de los blogs antiguos están en `reserved_names` para que nadie los registre.
- Desplegar una versión nueva: `deploy/deploy.sh` (compila en claudiobox un binario estático, lo instala y vuelve al anterior si no arranca).
