#!/usr/bin/env python3
"""Enlaces a entradas de los blogs antiguos (www.zonalibre.org/blog/<carpeta>/...) -> su dirección nueva.

En las entradas y en las plantillas propias, cada enlace a www.zonalibre.org/blog/<carpeta>/<ruta>
se cambia por https://<blog>.zonalibre.org/<ruta nueva> cuando:
  - <carpeta> es la carpeta antigua (blogs.legacy_dir) de un blog que sigue en zonalibre, y
  - <ruta> es su portada (/, index.html, index.php) o una entrada publicada: por su dirección
    antigua (posts.legacy_path, con .php -> .html) o por una dirección que cambió (post_redirects).
Los ficheros (fotos, etc.) no: esos los trae `zonalibre traer-home --blogs-antiguos`.
Lo demás (archivos por mes, categorías, entradas que ya no están) se queda como está y se informa.

Uso, en el servidor (lee y escribe con `sudo mysql zonalibre`):
  sudo python3 enlaces-blogs-antiguos.py            # solo cuenta y enseña lo que haría
  sudo python3 enlaces-blogs-antiguos.py --aplicar  # lo cambia (antes: zonalibre-copia-puntual)
Después, `zonalibre build` de los blogs que diga.
"""
import collections
import re
import subprocess
import sys

APLICAR = "--aplicar" in sys.argv
RX = re.compile(r'''(?i)(?:https?:)?//(?:www\.)?zonalibre\.org/blog/([A-Za-z0-9_.-]+)(/[^"'\s<>]*)?''')
PORTADA = {"", "/", "/index.html", "/index.php", "/index.shtml", "/index.htm"}
MEDIOS = re.compile(r"(?i)\.(jpe?g|png|gif|webp|bmp|ico|swf|mp3|wav|avi|mov|mp4|wmv|mpe?g|pdf|zip|rar|ogg|mid|css|js)$")


def sql(q):
    return subprocess.run(["mysql", "zonalibre", "-B", "-N", "--raw", "-e", q], capture_output=True, check=True).stdout.decode("utf-8", "replace")


def filas(q, n_texto=0):
    """Filas de una consulta; las últimas n_texto columnas vienen en HEX."""
    out = []
    for linea in sql(q).splitlines():
        c = linea.split("\t")
        k = len(c) - n_texto
        out.append(c[:k] + [bytes.fromhex(x).decode("utf-8", "replace") for x in c[k:]])
    return out


def sin_php(p):
    return p[:-4] + ".html" if p.lower().endswith(".php") else p


def ruta_entrada(slug, publicada, legacy):
    if legacy and legacy != "NULL":
        lp = sin_php(legacy)
        return lp if lp.startswith("/") else "/" + lp
    return "/%s/%s/%s.html" % (publicada[:4], publicada[5:7], slug)


blogs = {}  # carpeta antigua -> (id, nombre)
for bid, nombre, carpeta in filas("SELECT id, name, IFNULL(legacy_dir, '') FROM blogs"):
    if carpeta:
        blogs[carpeta] = (int(bid), nombre)

rutas = collections.defaultdict(dict)  # blog_id -> {ruta antigua: ruta nueva}
por_id = {}
for bid, pid, slug, publicada, legacy in filas(
    "SELECT blog_id, id, slug, IFNULL(published_at, ''), IFNULL(legacy_path, 'NULL') FROM posts WHERE status = 'published'"
):
    nueva = ruta_entrada(slug, publicada, legacy)
    por_id[int(pid)] = nueva
    if legacy != "NULL":
        rutas[int(bid)][sin_php(legacy if legacy.startswith("/") else "/" + legacy)] = nueva
    rutas[int(bid)].setdefault(nueva, nueva)
for bid, ruta, pid in filas("SELECT blog_id, path, post_id FROM post_redirects"):
    if int(pid) in por_id:
        rutas[int(bid)][sin_php(ruta)] = por_id[int(pid)]


def nueva_url(m):
    carpeta, ruta = m.group(1), m.group(2) or ""
    if carpeta not in blogs:
        return None
    bid, nombre = blogs[carpeta]
    frag = ""
    if "#" in ruta:
        ruta, frag = ruta.split("#", 1)
        frag = "#" + frag
    ruta = ruta.split("?")[0].replace("&amp;", "&")
    if MEDIOS.search(ruta):
        return None
    base = "https://%s.zonalibre.org" % nombre
    if ruta in PORTADA:
        return base + "/" + frag
    nueva = rutas[bid].get(sin_php(ruta))
    return base + nueva + frag if nueva else None


hechos, quedan = collections.Counter(), collections.Counter()
ejemplos_quedan = {}
cambios = []  # (tabla, columna, id, texto nuevo)


def procesar(tabla, col, ident, blog, texto):
    def sub(m):
        n = nueva_url(m)
        if n is None:
            if not MEDIOS.search((m.group(2) or "").split("?")[0]):
                quedan[blog] += 1
                ejemplos_quedan.setdefault(blog, m.group(0))
            return m.group(0)
        hechos[blog] += 1
        return n

    nuevo = RX.sub(sub, texto)
    if nuevo != texto:
        cambios.append((tabla, col, ident, nuevo))


for pid, blog, src, html, mas in filas(
    "SELECT p.id, b.name, HEX(p.body_source), HEX(p.body_html), HEX(IFNULL(p.body_more_html, '')) FROM posts p JOIN blogs b ON b.id = p.blog_id "
    "WHERE CONCAT(p.body_source, p.body_html, IFNULL(p.body_more_html, '')) LIKE '%zonalibre.org/blog/%'",
    3,
):
    procesar("posts", "body_source", pid, blog, src)
    procesar("posts", "body_html", pid, blog, html)
    if mas:
        procesar("posts", "body_more_html", pid, blog, mas)
for tid, blog, texto in filas(
    "SELECT t.id, b.name, HEX(t.text) FROM mt_templates t JOIN blogs b ON b.id = t.blog_id WHERE t.text LIKE '%zonalibre.org/blog/%'", 1
):
    procesar("mt_templates", "text", tid, blog, texto)

print("enlaces cambiados: %d en %d blogs (%d campos)" % (sum(hechos.values()), len(hechos), len(cambios)))
print("se quedan (no son una entrada que siga publicada o su blog ya no está): %d en %d blogs" % (sum(quedan.values()), len(quedan)))
for b, n in quedan.most_common(15):
    print("  %s: %d, p. ej. %s" % (b, n, ejemplos_quedan[b]))
if APLICAR and cambios:
    lotes = []
    for tabla, col, ident, texto in cambios:
        lotes.append("UPDATE %s SET %s = UNHEX('%s') WHERE id = %d;" % (tabla, col, texto.encode("utf-8").hex(), int(ident)))
    subprocess.run(["mysql", "zonalibre"], input="\n".join(lotes).encode(), check=True)
    print("aplicado. Blogs a regenerar:", " ".join(sorted(hechos)))
