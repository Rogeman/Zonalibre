#!/usr/bin/env python3
"""Quita de las plantillas de Movable Type las referencias a Movable Type / Six Apart y pone
zonalibre.org (con su logo donde decía «Powered by»).

Lee JSON por líneas ({"id", "text", "original"}) y escribe el SQL de los UPDATE.
No toca los comentarios HTML (<!-- -->) ni los bloques <mt:Ignore>, que no se ven, ni el
id="sixapart-standard" de <html>, del que cuelgan los estilos de las plantillas de MT4.

Uso: quitar-movable-type.py plantillas.jsonl > cambios.sql
"""
import json, re, sys

LOGO = ('<a href="https://www.zonalibre.org/"><img src="https://www.zonalibre.org/img/zonalibre.gif" '
        'alt="zonalibre.org" width="90" height="19" border="0" /></a>')
TEXTO = '<a href="https://www.zonalibre.org/">zonalibre.org</a>'

ENLACE = re.compile(r'(?is)<a\b[^>]*?href\s*=\s*["\']?https?://(?:www\.)?(?:movabletype\.(?:org|com)|sixapart\.com)[^>]*>(.*?)</a>')
VERSION = re.compile(r'(?i)<\$?\s*mt:?(?:product)?version\b[^>]*?\$?>')
NOMBRE = re.compile(r'(?i)movable\s*type(?:\s*(?:\d+(?:\.\d+)*|<\$?\s*mt:?version[^>]*?\$?>))?')
URL = re.compile(r'(?i)https?://(?:www\.)?(?:movabletype\.(?:org|com)|sixapart\.com)[^\s"\'<>)]*')
OCULTO = re.compile(r'(?is)(<!--.*?-->|<mt:?ignore\b.*?</mt:?ignore>)')


def visible(trozo, tiene_logo):
    # enlaces que ya venían mal escritos en alguna plantilla («href="Movable'>http://...»)
    trozo = re.sub(r'(?i)<a href="Movable\'>[^"]*">\s*Movable Type\s*</a>', TEXTO, trozo)
    trozo = trozo.replace('href="Zonalibrehttps://', 'href="https://')
    def enlace(m):
        dentro = m.group(1)
        antes = trozo[max(0, m.start() - 60):m.start()].lower()
        if re.search(r'(?i)<img', dentro):
            return TEXTO if tiene_logo else LOGO
        if re.search(r'(?i)movable|productname|mt:?version', dentro):
            powered = re.search(r'powered|hecho con|funciona con|creado con|gracias a', antes)
            return LOGO if (powered and not tiene_logo) else TEXTO
        # otros enlaces a Six Apart («What is this?», OpenID...): se quedan con su texto
        return '<a href="https://www.zonalibre.org/">' + dentro + '</a>'
    t = ENLACE.sub(enlace, trozo)
    t = URL.sub('https://www.zonalibre.org/', t)
    t = NOMBRE.sub('zonalibre.org', t)
    t = VERSION.sub('', t)
    t = re.sub(r'(?i)six\s*apart', 'zonalibre.org', t)
    return t


def limpiar(texto):
    if not texto:
        return texto
    tiene_logo = 'img/zonalibre.gif' in texto
    partes = OCULTO.split(texto)
    # los trozos impares son comentarios o <mt:Ignore>: se quedan como están
    return ''.join(p if i % 2 else visible(p, tiene_logo) for i, p in enumerate(partes))


def sql(s):
    return "NULL" if s is None else "CONVERT(X'" + s.encode('utf-8').hex() + "' USING utf8mb4)"


n = 0
for linea in open(sys.argv[1], encoding='utf-8'):
    r = json.loads(linea)
    t, o = limpiar(r['text']), limpiar(r['original'])
    if t != r['text'] or o != r['original']:
        n += 1
        print(f"UPDATE mt_templates SET text = {sql(t)}, original = {sql(o)} WHERE id = {r['id']};")
print(f"-- {n} plantillas", file=sys.stderr)
