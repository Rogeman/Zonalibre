#!/usr/bin/env python3
"""Pasa a .html los documentos .php de la web antigua (ya son HTML estático desde que se quitó PHP).

- Raíz de www: zonalibre, blog, blogs, faq, legal, index (.php -> .html) y randomcabecera.php -> .jpg
- Copia antigua de los blogs (www/html/blog/<nombre>/...): todos los .php -> .html
- Cambia los enlaces internos (href/src/action/background) que apuntan a esos ficheros.
Las URLs viejas las redirige Apache (301). Uso: php-a-html.py [--hacer]  (sin --hacer, solo cuenta)
"""
import os, re, sys

RAIZ = "/opt/zonalibre/produccion/www/html"
BLOGS = os.path.join(RAIZ, "blog")
DOC_RAIZ = ["zonalibre", "blog", "blogs", "faq", "legal", "index"]
HACER = "--hacer" in sys.argv
LISTA = "--lista" in sys.argv  # imprime los ficheros que se tocarían (para la copia de seguridad)
tocados = []

# 1. qué se renombra: ruta absoluta vieja -> nueva
renombrar = {}
for n in DOC_RAIZ:
    v = os.path.join(RAIZ, n + ".php")
    if os.path.isfile(v):
        renombrar[v] = os.path.join(RAIZ, n + ".html")
cab = os.path.join(RAIZ, "randomcabecera.php")
if os.path.isfile(cab):
    renombrar[cab] = os.path.join(RAIZ, "randomcabecera.jpg")
conflictos = 0
duplicados = []
for d, _, fs in os.walk(BLOGS):
    for f in fs:
        if f.lower().endswith(".php"):
            v = os.path.join(d, f)
            n = v[:-4] + ".html"
            if os.path.exists(n):
                # el mismo artículo con las dos extensiones: se queda el .html y el .php se quita
                conflictos += 1
                duplicados.append(v)
            renombrar[v] = n

# 2. resolver enlaces
ATTR = re.compile(rb"""(?i)\b(href|src|action|background)(\s*=\s*["']?)([^"'\s>]*?\.php)([?#"'\s>])""")
HOST = re.compile(r"(?i)^(?:https?:)?//([a-z0-9-]+)\.zonalibre\.org(/.*)?$")

def destino(fichero, url):
    """Ruta absoluta en disco a la que apunta `url` desde `fichero` (o None si es de fuera)."""
    m = HOST.match(url)
    if m:
        sub, ruta = m.group(1).lower(), m.group(2) or "/"
        if sub == "www":
            return os.path.normpath(RAIZ + ruta)
        return os.path.normpath(os.path.join(BLOGS, sub) + ruta)
    if "://" in url or url.startswith("//") or ":" in url.split("/")[0]:
        return None
    if url.startswith("/"):
        # en una página de blog, "/" es la raíz del blog; en la raíz de www, la de www
        rel = os.path.relpath(fichero, BLOGS)
        base = RAIZ if rel.startswith("..") else os.path.join(BLOGS, rel.split(os.sep)[0])
        return os.path.normpath(base + url)
    return os.path.normpath(os.path.join(os.path.dirname(fichero), url))

def nuevo_url(url, viejo, nuevo):
    return url[: -len(".php")] + (".jpg" if nuevo.endswith(".jpg") else ".html")

cambiados = enlaces = 0
for d, _, fs in os.walk(RAIZ):
    if "/MT" in d[len(RAIZ):len(RAIZ) + 3] or "/." in d:
        continue
    for f in fs:
        fl = f.lower()
        if not (fl.endswith((".html", ".htm", ".php", ".shtml"))):
            continue
        p = os.path.join(d, f)
        if os.path.relpath(p, RAIZ).count(os.sep) == 0 and fl.endswith(".php") and p not in renombrar:
            continue  # scripts de la raíz que no se sirven
        try:
            b = open(p, "rb").read()
        except OSError:
            continue
        if b".php" not in b.lower():
            continue
        n = [0]
        def rep(m):
            url = m.group(3).decode("latin-1")
            t = destino(p, url)
            if t and t in renombrar:
                n[0] += 1
                return m.group(1) + m.group(2) + nuevo_url(url, t, renombrar[t]).encode("latin-1") + m.group(4)
            return m.group(0)
        nb = ATTR.sub(rep, b)
        if n[0]:
            tocados.append(p)
            cambiados += 1
            enlaces += n[0]
            if HACER:
                st = os.stat(p)
                open(p, "wb").write(nb)
                os.utime(p, (st.st_atime, st.st_mtime))

if LISTA:
    print("\n".join(sorted(set(tocados) | set(renombrar))))
    sys.exit(0)
if HACER:
    for v, n in renombrar.items():
        if v in duplicados:
            os.remove(v)
        else:
            os.rename(v, n)

print(f"{'HECHO' if HACER else 'PRUEBA'}: {len(renombrar)} ficheros a renombrar, {conflictos} ya tenían .html (se quita el .php), "
      f"{enlaces} enlaces cambiados en {cambiados} ficheros")
