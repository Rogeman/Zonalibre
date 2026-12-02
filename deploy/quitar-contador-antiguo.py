#!/usr/bin/env python3
"""Quita de las plantillas propias el contador antiguo de zonalibre (PowerPhlogger,
www.zonalibre.org/contador/pphlogger.php): el bloque «Zonalibre.org Contador», sus <script>,
<noscript> e <img>, y deja en un comentario la plantilla que generaba pphlogger.js. Los contadores
de terceros (keylantracker, estats4all) no se tocan.
  sudo python3 quitar-contador-antiguo.py [--aplicar]   (antes: zonalibre-copia-puntual ... mt_templates)
"""
import re, subprocess, sys
APLICAR='--aplicar' in sys.argv
def filas(q):
    out=subprocess.run(['mysql','zonalibre','-B','-N','--raw','-e',q],capture_output=True,check=True).stdout.decode()
    return [l.split('\t') for l in out.splitlines()]
Z=r'zonalibre\.org/contador/'
NS=r'(?:(?!</%s>).)*?'
PATS=[r'<!--\s*Zonalibre\.org Contador INICIO\s*-->.*?<!--\s*Zonalibre\.org Contador FIN\s*-->\n?',
      r'<script[^>]*>\s*showme\s*=[^<]*</script>\n?',
      r'<script[^>]*src=["\'][^"\']*pphlogger\.js["\'][^>]*>\s*</script>\n?',
      r'<script[^>]*src=["\'][^"\']*'+Z+r'[^"\']*["\'][^>]*>\s*</script>\n?',
      r'<script[^>]*>'+(NS%'script')+Z+(NS%'script')+r'</script>\n?',
      r'<noscript>'+(NS%'noscript')+Z+(NS%'noscript')+r'</noscript>\n?',
      r'<a\s[^<]*?'+Z+r'[^<]*?(?:<img[^>]*>\s*)?</a>\n?',
      r'<img[^>]*'+Z+r'[^>]*>\n?']
upd=[]; resto=0; blogs=set()
for tid,blog,h in filas("SELECT t.id,b.name,HEX(t.text) FROM mt_templates t JOIN blogs b ON b.id=t.blog_id WHERE t.text LIKE '%pphlogger%' OR t.text LIKE '%zonalibre.org/contador/%'"):
    t=bytes.fromhex(h).decode('utf-8','replace'); n=t
    for p in PATS: n=re.sub(p,'',n,flags=re.S|re.I)
    if 'POWER PHLOGGER' in n and re.search(Z,n): n='/* El contador antiguo de zonalibre (PowerPhlogger) se ha retirado. */\n'
    for m in re.finditer(r'.{0,120}(pphlogger|zonalibre\.org/contador/).{0,120}',n,re.S):
        resto+=1; print('QUEDA',blog,tid,repr(m.group(0)))
    if n!=t:
        upd.append("UPDATE mt_templates SET text=UNHEX('%s'), updated_at=NOW() WHERE id=%s;"%(n.encode().hex(),tid)); blogs.add(blog)
print(len(upd),'plantillas en',len(blogs),'blogs; quedan',resto)
print(' '.join(sorted(blogs)))
if APLICAR and upd: subprocess.run(['mysql','zonalibre'],input='\n'.join(upd).encode(),check=True); print('aplicado')
