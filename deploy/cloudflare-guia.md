# Poner Cloudflare (gratis) delante de zonalibre.org

El servidor ya está preparado:

- Apache se fía de la IP que manda Cloudflare y sólo de sus rangos, que se actualizan a diario.
- zonalibre purga la caché cada vez que publicas.
- Las cabeceras de caché son las correctas.
- El plugin de certbot para Cloudflare está instalado.

Sólo falta lo de tu cuenta. Tardas unos 20 minutos, más lo que tarde el registrador en cambiar los nameservers (de minutos a unas horas).

## 1. Crear la cuenta y añadir el dominio

1. Entra en https://dash.cloudflare.com/sign-up y crea la cuenta.
2. Pulsa **Add a domain** (o *Onboard a domain*). Escribe `zonalibre.org` y deja marcado **Quick scan for DNS records**.
3. Elige el plan **Free**.

## 2. Revisar los registros DNS (importante)

Cloudflare copia los registros que encuentra, pero el comodín a veces se le escapa. Comprueba que están **todos** estos. Si falta alguno, añádelo a mano. La nube naranja (*Proxied*) quiere decir que el registro pasa por Cloudflare. La gris (*DNS only*) quiere decir que va directo.

| Tipo | Nombre | Valor | Proxy |
|---|---|---|---|
| A | `zonalibre.org` (@) | 157.90.236.160 | 🟠 Proxied |
| A | `www` | 157.90.236.160 | 🟠 Proxied |
| A | `*` | 157.90.236.160 | 🟠 Proxied (de aquí salen todos los blogs y el panel) |
| MX | @ | `mx1.improvmx.com` prioridad 10 | (los MX nunca pasan por Cloudflare) |
| MX | @ | `mx2.improvmx.com` prioridad 20 | |
| TXT | @ | `v=spf1 include:spf.improvmx.com include:spf.brevo.com ~all` | |
| TXT | @ | `brevo-code:0c46c8f12ee1f3d8b3b72d5a38e8c8e2` | |
| TXT | `_dmarc` | `v=DMARC1; p=none; rua=mailto:rua@dmarc.brevo.com` | |
| CNAME | `brevo1._domainkey` | `b1.zonalibre-org.dkim.brevo.com` | ⚪ **DNS only** |
| CNAME | `brevo2._domainkey` | `b2.zonalibre-org.dkim.brevo.com` | ⚪ **DNS only** |
| CNAME | `mail` | `mail-zonalibre-org.brand.brevosend.com` | ⚪ **DNS only** |
| CNAME | `img.mail` | `mail-zonalibre-org.img.brand.brevosend.com` | ⚪ **DNS only** |
| CNAME | `r.mail` | `mail-zonalibre-org.r.brand.brevosend.com` | ⚪ **DNS only** |

Los registros de correo de Brevo (DKIM y los `mail`) tienen que quedar en **gris**. Si salen en naranja, el correo de zonalibre deja de verificarse. No añadas un registro `panel`: ya lo cubre `*`.

## 3. Ajustes de Cloudflare (antes de cambiar los nameservers)

En el menú de la izquierda, dentro de zonalibre.org:

- **SSL/TLS → Overview**: elige **Full (strict)**. El certificado del servidor es de Let's Encrypt y vale.
- **SSL/TLS → Edge Certificates**: activa **Always Use HTTPS**. Pon **Minimum TLS Version** en 1.2.
- **Speed → Optimization** (o *Settings*): **Rocket Loader** desactivado. Mete JavaScript en las páginas, y los blogs no lo admiten.
- **Scrape Shield**: **Email Address Obfuscation** desactivado, por el mismo motivo.
- **Security → Bots**: **Bot Fight Mode** desactivado. Si no, bloquea a los lectores de feeds, al hub WebSub y a los agentes de IA (MCP).
- **Caching → Cache Rules → Create rule** (hace falta: Cloudflare no guarda HTML por su cuenta):
  - Nombre: `Blogs`.
  - *Custom filter expression*: **Hostname** · *does not equal* · `panel.zonalibre.org`.
  - *Cache eligibility*: **Eligible for cache**.
  - *Edge TTL*: **Use cache-control header if present, bypass cache if not**.
  - *Browser TTL*: **Respect origin TTL**.
  - Guarda con **Deploy**.

  El tiempo de cada cosa lo dicen las cabeceras del servidor:

  | Qué | En Cloudflare | En el navegador |
  |---|---|---|
  | Páginas y feeds | 1 día (se purga al publicar) | pregunta siempre |
  | Imágenes | 1 mes | 1 semana |
  | Panel, comentarios, `/mcp` y baliza de visitas | nunca | nunca |

## 4. Token para purgar la caché (lo pegas tú en el servidor)

1. Ve a **My Profile → API Tokens → Create Token → Create Custom Token**.
   - Nombre: `zonalibre purga`.
   - Permissions: **Zone · Cache Purge · Purge**.
   - Zone Resources: **Include · Specific zone · zonalibre.org**.
   - Pulsa **Continue to summary → Create Token** y copia el token (sólo se ve una vez).
2. Copia también el **Zone ID**: está en la portada de la zona (*Overview*), abajo a la derecha, en *API*.
3. En tu terminal ejecuta lo siguiente. Pide el token, que no se ve al pegarlo, y el Zone ID. Lo comprueba con Cloudflare, lo guarda en `/etc/zonalibre/zonalibre.env` y reinicia zonalibre:

```bash
ssh -t zonalibre sudo zonalibre-cloudflare purga
```

No pegues el token en ningún chat.

## 5. Cambiar los nameservers en el registrador

Cloudflare te da dos nameservers, del tipo `xxx.ns.cloudflare.com`. En la web de tu registrador de zonalibre.org, cambia los tres de Hetzner (`hydrogen.ns.hetzner.com`, `oxygen.ns.hetzner.com`, `helium.ns.hetzner.de`) por esos dos. Si el registrador tiene **DNSSEC** activado, desactívalo antes del cambio. Cuando Cloudflare diga *Active*, se puede volver a activar desde Cloudflare.

**No borres la zona de Hetzner**: es la vuelta atrás.

Cloudflare te avisa por email cuando la zona pasa a *Active*.

## 6. Certificado `*.zonalibre.org` (después del cambio)

Hoy el comodín se renueva creando un registro en el DNS de Hetzner. Cuando los nameservers sean de Cloudflare, eso deja de valer. El certificado caduca el 26/02/2027 y certbot intenta renovarlo un mes antes, así que hay margen. Aun así, hazlo el mismo día:

1. Crea otro token: **Create Custom Token**.
   - Nombre: `zonalibre certbot`.
   - Permissions: **Zone · DNS · Edit**.
   - Zone Resources: **Specific zone · zonalibre.org**.
2. Ejecuta esto. Pide el token, hace una renovación de prueba y, si sale bien, deja la renovación por Cloudflare:

```bash
ssh -t zonalibre sudo zonalibre-cloudflare certificado
```

Para ver cómo queda todo:

```bash
ssh -t zonalibre sudo zonalibre-cloudflare estado
```

## 7. Comprobar que funciona

```bash
dig +short NS zonalibre.org
```

Tienen que salir los de Cloudflare.

```bash
curl -sI https://roge.zonalibre.org/ | grep -i -E "^server|cf-cache-status|cache-control"
```

Debe decir `server: cloudflare`. Si lo repites, `cf-cache-status` pasa de `MISS` a `HIT`.

```bash
curl -sI https://panel.zonalibre.org/entrar | grep -i -E "cf-cache-status|cache-control"
```

Aquí tiene que salir `private, no-store` y `cf-cache-status: DYNAMIC` (no se guarda).

Además:

- Publica algo en tu blog y recarga. Tiene que salir enseguida, porque zonalibre purga la caché en unos segundos. En el servidor lo ves con:

  ```bash
  ssh zonalibre 'sudo journalctl -u zonalibre --since "-10 min" | grep Cloudflare'
  ```

- En **Estadísticas**, las visitas tienen que seguir saliendo con su país, no todas de Cloudflare.
- **Antes de guardar el HTML en la caché de Cloudflare hay que cambiar el filtro de visitas:** desde el 23/12/2026 la
  baliza solo cuenta si la misma IP ha cargado una página en Apache (`src/visitas.rs`), y las que sirva Cloudflare desde
  su caché no llegan a Apache: esas visitas dejarían de contar.
- Mándate un correo de recuperar contraseña desde el panel: tiene que llegar, porque Brevo sigue bien.

## 8. Volver atrás si algo falla

- **Rápido (un par de minutos)**: en Cloudflare → **DNS**, pon en gris (*DNS only*) los registros `@`, `www` y `*`. El tráfico vuelve a ir directo al servidor y todo funciona como antes, sin tocar nada más.
- **Del todo**: en el registrador, vuelve a poner los nameservers de Hetzner. La zona sigue allí con los mismos registros. Tarda lo que tarden los DNS en propagarse.

  Si ya habías hecho el paso 6, vuelve a la renovación por Hetzner:

  ```bash
  ssh zonalibre 'sudo cp -a /etc/letsencrypt/renewal/www.zonalibre.org.conf.antes-cloudflare /etc/letsencrypt/renewal/www.zonalibre.org.conf'
  ```

- Si sólo quieres que zonalibre deje de purgar, quita `ZL_CF_TOKEN` y `ZL_CF_ZONE` de `/etc/zonalibre/zonalibre.env` y ejecuta:

  ```bash
  ssh zonalibre 'sudo systemctl restart zonalibre'
  ```

  Hay una copia del fichero de antes en `/etc/zonalibre/zonalibre.env.antes-cloudflare`.

Lo que el servidor ya tiene puesto (mod_remoteip y cabeceras) funciona igual con Cloudflare y sin él: no hay que quitarlo para volver atrás.

## 9. Turnstile: la casilla «no soy un robot» en el registro (opcional)

zonalibre ya lo tiene preparado en dos formularios: **crear cuenta** y **crear blog**. Está apagado
mientras no haya claves. No hace falta haber hecho los pasos anteriores: Turnstile funciona aunque
el dominio todavía no pase por Cloudflare.

Sin él, el alta ya tiene campo trampa, tiempo mínimo, prueba de trabajo en el navegador, límite de
3 cuentas al día por conexión y lista de emails desechables (`src/emails_desechables.txt`).
Actívalo si aun así entran cuentas de bots.

1. En el panel de Cloudflare: **Turnstile → Add widget**.
   - Nombre: `zonalibre`.
   - Hostname: `panel.zonalibre.org`.
   - Widget mode: **Managed** (casi siempre no pide nada; solo enseña la casilla si duda).
   - Pre-clearance: **No**.
2. Te da dos claves: **Site Key** (pública) y **Secret Key** (secreta).
3. Pégalas en el servidor (la secreta no la pegues en ningún chat ni la subas al repo):

   ```bash
   ssh zonalibre 'sudo cp -a /etc/zonalibre/zonalibre.env /etc/zonalibre/zonalibre.env.antes-turnstile && sudo nano /etc/zonalibre/zonalibre.env'
   ```

   y añade al final:

   ```
   ZL_TURNSTILE_SITE=la-site-key
   ZL_TURNSTILE_SECRET=la-secret-key
   ```

4. Reinicia:

   ```bash
   ssh zonalibre 'sudo systemctl restart zonalibre'
   ```

5. Comprueba que sale la casilla en https://panel.zonalibre.org/registro y crea una cuenta de
   prueba. En el monitor, los rechazos salen como `registro_turnstile` y `blog_turnstile`.

Para apagarlo: quita las dos líneas (o vuelve a la copia `.antes-turnstile`) y reinicia. Si
Cloudflare no contesta, zonalibre deja pasar el alta (el resto del antispam sigue funcionando).
