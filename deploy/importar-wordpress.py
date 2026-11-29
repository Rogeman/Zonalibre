#!/usr/bin/env python3
"""Prepara la importación de un blog de WordPress.com a un blog de zonalibre.

Lee los posts y comentarios públicos con la API de WordPress.com, descarga las imágenes y los
vídeos, adapta el HTML (YouTube, Gists, vídeos, «more», enlaces internos) y deja en DIR:
  importar.sql   inserta posts, categorías, imágenes y comentarios (se puede repetir: no duplica)
  archivos/      imagenes/AAAA/MM/<slug>/... para copiar a uploads/<blog>/
Después, en el servidor: mariadb < importar.sql; copiar archivos; zonalibre resanitize --blog <blog>;
zonalibre build <blog>.

La fecha y hora de cada post es la de publicación original tal como la mostraba WordPress (hora local).

Uso: importar-wordpress.py SITIO BLOG DIR [slugs_existentes.txt]
"""
import html
import json
import os
import re
import sys
import unicodedata
import urllib.parse
import urllib.request

SITIO, BLOG, DIR = sys.argv[1], sys.argv[2], sys.argv[3]
EXISTENTES = set(open(sys.argv[4]).read().split()) if len(sys.argv) > 4 else set()
API = f"https://public-api.wordpress.com/rest/v1.1/sites/{SITIO}"
UA = {"User-Agent": "zonalibre-importador/1.0"}


def get_json(url):
    with urllib.request.urlopen(urllib.request.Request(url, headers=UA), timeout=60) as r:
        return json.load(r)


def descargar(url, destino):
    if os.path.exists(destino):
        return True
    os.makedirs(os.path.dirname(destino), exist_ok=True)
    try:
        with urllib.request.urlopen(urllib.request.Request(url, headers=UA), timeout=120) as r:
            datos = r.read()
        with open(destino, "wb") as f:
            f.write(datos)
        return True
    except Exception as e:
        print(f"  no se pudo bajar {url}: {e}", file=sys.stderr)
        return False


def slugify(s):
    s = unicodedata.normalize("NFKD", html.unescape(s)).encode("ascii", "ignore").decode().lower()
    s = re.sub(r"[^a-z0-9]+", "-", s).strip("-")[:80].strip("-")
    return s or "post"


def sql(s):
    if s is None:
        return "NULL"
    return "CONVERT(X'" + s.encode("utf-8").hex() + "' USING utf8mb4) COLLATE utf8mb4_unicode_ci"


def fecha_local(iso):
    # "2016-07-12T19:10:09+02:00" -> "2016-07-12 19:10:09" (la hora que se veía en el blog)
    return iso[:19].replace("T", " ")


posts = []
pagina = 1
while True:
    d = get_json(f"{API}/posts?number=100&order=ASC&page={pagina}")
    posts += d["posts"]
    if len(posts) >= d["found"] or not d["posts"]:
        break
    pagina += 1
comentarios = []
pagina = 1
while True:
    d = get_json(f"{API}/comments?number=100&order=ASC&status=approved&page={pagina}")
    comentarios += d["comments"]
    if len(comentarios) >= d["found"] or not d["comments"]:
        break
    pagina += 1
print(f"{len(posts)} posts, {len(comentarios)} comentarios", file=sys.stderr)

# slug de zonalibre de cada post (únicos dentro del blog) y su nueva URL, para los enlaces internos
slugs = {}
usados = set(EXISTENTES)
for p in posts:
    base = slugify(p["slug"] or p["title"])
    s, i = base, 2
    while s in usados:
        s, i = f"{base}-{i}", i + 1
    usados.add(s)
    slugs[p["ID"]] = s
nueva_url = {}
for p in posts:
    f = fecha_local(p["date"])
    nueva_url[p["URL"].rstrip("/").split("://", 1)[1]] = f"/{f[:4]}/{f[5:7]}/{slugs[p['ID']]}.html"

DOMINIOS_WP = re.compile(r"https?://(?:rogeman\.files\.wordpress\.com|rogeman\.wordpress\.com/wp-content/uploads|i[0-9]\.wp\.com/[^\"' ]*?wp-content/uploads|rogeliorodriguez\.net/wp-content/uploads|videos\.files\.wordpress\.com)[^\"'\s<>)]*")


def adaptar(p, carpeta, archivos):
    h = p["content"]
    # «Leer más» de WordPress -> el de zonalibre
    h = re.sub(r'<span id="more-\d+"></span>', "<!--more-->", h)
    # YouTube: miniatura que enlaza al vídeo (los iframes no se permiten)
    def yt(m):
        vid = m.group(1)
        return f'<a href="https://www.youtube.com/watch?v={vid}"><img src="https://img.youtube.com/vi/{vid}/hqdefault.jpg" alt="Vídeo de YouTube"></a>'
    h = re.sub(r'<iframe[^>]*src="https://www\.youtube\.com/embed/([\w-]+)[^"]*"[^>]*>\s*</iframe>', yt, h)
    # notebooks de GitHub Gist incrustados -> enlace al gist
    def nb(m):
        q = urllib.parse.parse_qs(html.unescape(m.group(1)))
        nwo = q.get("nwo", [""])[0]
        nombre = q.get("path", ["notebook"])[0]
        return f'<p><a href="https://gist.github.com/{nwo}">Notebook: {html.escape(nombre)} (GitHub Gist)</a></p>' if nwo else ""
    h = re.sub(r'<iframe[^>]*src="https://notebooks\.githubusercontent\.com/view/ipynb\?([^"]*)"[^>]*>\s*</iframe>', nb, h)
    h = re.sub(r'<script[^>]*src="https://gist\.github\.com/([\w/]+?)\.js"[^>]*>\s*</script>', lambda m: f'<p><a href="https://gist.github.com/{m.group(1)}">Código en GitHub Gist</a></p>', h)
    h = re.sub(r"<script\b.*?</script>", "", h, flags=re.S)
    # notebooks de Gist con todo su «cargando…»: fuera hasta el iframe; queda el pie con el enlace al gist
    h = re.sub(r'<div class="gist-data">.*?</iframe>', "", h, flags=re.S)
    # VideoPress: el mp4 original, con <video>
    def videopress(m):
        try:
            v = get_json(f"https://public-api.wordpress.com/rest/v1.1/videos/{m.group(1)}")
            url = v.get("original") or (v.get("files") or {}).get("hd", {}).get("mp4") or ""
        except Exception as e:
            print(f"  VideoPress {m.group(1)}: {e}", file=sys.stderr)
            url = ""
        return f'<video controls src="{url}"></video>' if url.startswith("http") else f'<p><a href="https://video.wordpress.com/v/{m.group(1)}">Vídeo</a></p>'
    h = re.sub(r"<iframe[^>]*src='https://video\.wordpress\.com/embed/(\w+)[^']*'[^>]*>\s*</iframe>", videopress, h)
    # imágenes: el original de data-orig-file si lo hay; fuera srcset/sizes
    h = re.sub(r'<img\b[^>]*?data-orig-file="([^"]+)"[^>]*?src="[^"]*"', lambda m: m.group(0).replace(m.group(0)[m.group(0).rfind('src="'):], f'src="{m.group(1)}"'), h)
    h = re.sub(r'\s(srcset|sizes|data-[\w-]+)="[^"]*"', "", h)
    # descargar lo que esté en WordPress y apuntarlo a zonalibre
    def local(m):
        url = html.unescape(m.group(0)).split("?")[0]
        nombre = os.path.basename(urllib.parse.urlparse(url).path) or "fichero"
        nombre = re.sub(r"[^A-Za-z0-9._-]", "_", nombre)
        rel = f"{carpeta}/{nombre}"
        if descargar(url, os.path.join(DIR, "archivos", rel)):
            archivos.add(rel)
            return f"https://{BLOG}.zonalibre.org/{rel}"
        return m.group(0)
    h = DOMINIOS_WP.sub(local, h)
    # enlaces a otros posts del mismo blog -> su nueva dirección
    def interno(m):
        destino = nueva_url.get(m.group(1).rstrip("/"))
        return f'href="https://{BLOG}.zonalibre.org{destino}"' if destino else m.group(0)
    h = re.sub(r'href="https?://(?:www\.)?(' + re.escape(SITIO) + r'/\d{4}/\d{2}/\d{2}/[^"#?]+)[^"]*"', interno, h)
    return h


por_post = {}
for c in comentarios:
    por_post.setdefault(c["post"]["ID"], []).append(c)

out = [f"SET @b := (SELECT id FROM blogs WHERE name = {sql(BLOG)});",
       "SET @u := (SELECT user_id FROM blog_members WHERE blog_id = @b AND role = 'owner' ORDER BY user_id LIMIT 1);"]
n_archivos = 0
for p in posts:
    f = fecha_local(p["date"])
    fm = fecha_local(p["modified"])
    carpeta = f"imagenes/{f[:4]}/{f[5:7]}/{slugs[p['ID']]}"
    archivos = set()
    cuerpo = adaptar(p, carpeta, archivos)
    if p.get("featured_image") and p["featured_image"].split("?")[0].rsplit("/", 1)[-1] not in cuerpo:
        img = adaptar({"content": f'<img src="{p["featured_image"]}" alt="">'}, carpeta, archivos)
        cuerpo = f"<p>{img}</p>\n{cuerpo}"
    titulo = html.unescape(p["title"]).strip() or "(sin título)"
    out.append(
        f"INSERT INTO posts (blog_id, author_id, title, slug, format, body_source, body_html, status, comments_enabled, published_at, created_at, updated_at) "
        f"SELECT @b, @u, {sql(titulo)}, {sql(slugs[p['ID']])}, 'html', {sql(cuerpo)}, '', 'published', 1, '{f}', '{f}', '{fm}' "
        f"FROM DUAL WHERE NOT EXISTS (SELECT 1 FROM posts WHERE blog_id = @b AND title = {sql(titulo)} AND published_at = '{f}');")
    out.append(f"SET @p := (SELECT id FROM posts WHERE blog_id = @b AND title = {sql(titulo)} AND published_at = '{f}' LIMIT 1);")
    cats = [html.unescape(k) for k in p["categories"] if k.lower() != "uncategorized"]
    for i, cat in enumerate(cats):
        out.append(f"INSERT IGNORE INTO categories (blog_id, name, slug) VALUES (@b, {sql(cat)}, {sql(slugify(cat))});")
        out.append(f"INSERT IGNORE INTO post_categories (post_id, category_id, is_primary) SELECT @p, id, {1 if i == 0 else 0} FROM categories WHERE blog_id = @b AND slug = {sql(slugify(cat))};")
    for rel in sorted(archivos):
        tam = os.path.getsize(os.path.join(DIR, "archivos", rel))
        out.append(f"INSERT INTO media (blog_id, user_id, post_id, path, width, height, bytes) SELECT @b, @u, @p, {sql(rel)}, 0, 0, {tam} FROM DUAL WHERE NOT EXISTS (SELECT 1 FROM media WHERE blog_id = @b AND path = {sql(rel)});")
        n_archivos += 1
    for c in por_post.get(p["ID"], []):
        texto = html.unescape(re.sub(r"<[^>]+>", "", re.sub(r"(?i)<br\s*/?>|</p>", "\n", c["content"]))).strip()
        autor = html.unescape(c["author"].get("name") or "Anónimo")[:60]
        web = c["author"].get("URL") or ""
        fc = fecha_local(c["date"])
        out.append(
            f"INSERT INTO comments (post_id, author_name, author_email, author_url, body, status, ip, country, city, created_at) "
            f"SELECT @p, {sql(autor)}, '', {sql(web[:200])}, {sql(texto)}, 'approved', '', '', '', '{fc}' FROM DUAL "
            f"WHERE NOT EXISTS (SELECT 1 FROM comments WHERE post_id = @p AND author_name = {sql(autor)} AND created_at = '{fc}');")
os.makedirs(DIR, exist_ok=True)
open(os.path.join(DIR, "importar.sql"), "w").write("\n".join(out) + "\n")
print(f"listo: {len(posts)} posts, {sum(len(v) for v in por_post.values())} comentarios, {n_archivos} ficheros", file=sys.stderr)
