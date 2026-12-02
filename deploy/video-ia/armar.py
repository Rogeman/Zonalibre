"""Junta estilo.css + ejemplos.css + cuerpo.html (con pasos.html dentro) + guion.js en video.html."""
p = open('pasos.html').read()
html = ('<!doctype html>\n<html lang="es"><head><meta charset="utf-8"><title>Conecta tu IA (vídeo)</title>\n<style>'
        + open('estilo.css').read() + open('ejemplos.css').read() + '</style></head><body>\n'
        + open('cuerpo.html').read().replace('PASOS_AQUI', p) + '<script>\n' + open('guion.js').read() + '</script>\n</body></html>\n')
open('video.html', 'w').write(html)
