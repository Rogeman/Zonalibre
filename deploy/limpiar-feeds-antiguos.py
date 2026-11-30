#!/usr/bin/env python3
"""Quita los emails y el «generator» de Movable Type de los feeds congelados del archivo antiguo
(los blogs que no se importaron al sistema nuevo siguen sirviendo sus index.xml, atom.xml...).

    limpiar-feeds-antiguos.py [--aplicar] [--copia FICHERO.tar.gz] CARPETA

- Solo ficheros .xml/.rdf/.rss que son feeds (<rss, <feed o <rdf:RDF), hasta 3 niveles por blog.
- Quita <webMaster>, <managingEditor> y <email> con una dirección; en <dc:creator>, <name> y
  <author> quita la dirección (si no queda nada, <dc:creator> se va y <name> pasa a «Autor»).
- El generador de Movable Type pasa a «zonalibre» (<generator>, admin:generatorAgent y el
  comentario <!-- generator="Movable Type/..." -->).
- No toca el texto de las entradas (títulos, resúmenes, contenido): eso lo publicó cada autor.
- Trabaja con bytes (hay feeds en latin1); conserva permisos, dueño y fecha de modificación.
- Sin --aplicar solo cuenta. Con --copia guarda antes los ficheros que cambian (tar.gz).
"""
import os, re, sys, tarfile

EMAIL = re.compile(rb'\(?\s*(?:mailto:)?[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\s*\)?')
QUITAR = re.compile(rb'(?is)[ \t]*<(webMaster|managingEditor|email)>([^<]*)</\1>[ \t]*\r?\n?')
NOMBRES = re.compile(rb'(?is)([ \t]*)<(dc:creator|name|author)>([^<]*)</\2>([ \t]*\r?\n?)')
COMENTARIO = re.compile(rb'(?i)[ \t]*<!--\s*generator="[^"]*movable[^"]*"\s*-->[ \t]*\r?\n?')
GENERADOR = re.compile(rb'(?is)<generator\b[^>]*>[^<]*</generator>')
AGENTE = re.compile(rb'(?i)(<admin:generatorAgent\s+rdf:resource=")[^"]*(")')
MT = re.compile(rb'(?i)movable\s*type|movabletype|sixapart')


def limpiar(t):
    t = QUITAR.sub(lambda m: m.group(0) if b'@' not in m.group(2) else b'', t)

    def nombre(m):
        sangria, tag, valor, fin = m.groups()
        if b'@' not in valor:
            return m.group(0)
        v = EMAIL.sub(b'', valor).strip(b' \t,;-')
        if not v:
            if tag.lower() == b'dc:creator':
                return b''
            v = b'Autor'
        return sangria + b'<' + tag + b'>' + v + b'</' + tag + b'>' + fin
    t = NOMBRES.sub(nombre, t)
    t = COMENTARIO.sub(b'', t)
    t = GENERADOR.sub(lambda m: b'<generator>zonalibre</generator>' if MT.search(m.group(0)) else m.group(0), t)
    t = AGENTE.sub(lambda m: m.group(1) + b'https://www.zonalibre.org/' + m.group(2) if MT.search(m.group(0)) else m.group(0), t)
    return t


def feeds(raiz):
    for blog in sorted(os.listdir(raiz)):
        base = os.path.join(raiz, blog)
        if not os.path.isdir(base) or os.path.islink(base):
            continue
        for d, sub, fs in os.walk(base):
            if d[len(base):].count(os.sep) >= 2:
                sub[:] = []
            for f in fs:
                p = os.path.join(d, f)
                if f.lower().endswith(('.xml', '.rdf', '.rss')) and f != 'rsd.xml' and os.path.isfile(p) and not os.path.islink(p):
                    yield p


def main():
    args = sys.argv[1:]
    aplicar = '--aplicar' in args
    copia = args[args.index('--copia') + 1] if '--copia' in args else None
    raiz = [a for i, a in enumerate(args) if not a.startswith('--') and (i == 0 or args[i - 1] != '--copia')][0]
    vistos = cambian = 0
    cambios = []
    for p in feeds(raiz):
        with open(p, 'rb') as fh:
            t = fh.read()
        if not re.search(rb'(?i)<(rss|feed|rdf:RDF)\b', t[:4000]):
            continue
        vistos += 1
        n = limpiar(t)
        if n != t:
            cambian += 1
            cambios.append((p, n))
    print(f'{vistos} feeds, {cambian} cambian')
    if not aplicar:
        return
    if copia:
        with tarfile.open(copia, 'w:gz') as tar:
            for p, _ in cambios:
                tar.add(p)
        print(f'copia: {copia}')
    for p, n in cambios:
        st = os.stat(p)
        tmp = p + '.zl-tmp'
        with open(tmp, 'wb') as fh:
            fh.write(n)
        os.chmod(tmp, st.st_mode & 0o7777)
        os.chown(tmp, st.st_uid, st.st_gid)
        os.utime(tmp, ns=(st.st_atime_ns, st.st_mtime_ns))
        os.replace(tmp, p)
    print('aplicado')


if __name__ == '__main__':
    main()
