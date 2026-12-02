# Vídeo «Conecta tu IA»

Fuentes del vídeo de https://panel.zonalibre.org/ia (80 s, 1080×1080): ejemplos de lo que hace la IA (cada uno con una herramienta MCP real: crear_entrada + subir_imagen, cambiar_aspecto, cambiar_aspecto con cabecera_imagen, responder_comentario), los pasos para conectarla, un repaso y el cierre.

- `video.html`: la animación (se genera con `python3 armar.py` a partir de `estilo.css`, `ejemplos.css`, `cuerpo.html`, `pasos.html` y `guion.js`) (maquetas HTML/CSS de las pantallas, subtítulos en `SUBS`). Ábrelo en el navegador para verla; `?t=12.5` congela un instante.
- Ilustraciones (`intro.png`, `fin.png`, `fondo.png`, `asturias.png`, `perro.png`, `covadonga.png`, `sidra.png`): hechas con Codex.
- `musica.py`: el colchón musical (senos, libre de derechos): `python3 musica.py musica.wav` y pasarlo a `musica.m4a` (AAC 64k).
- `grabar.py` + `montar.sh`: graban fotograma a fotograma con Chrome (playwright, `channel="chrome"`) y montan el MP4 y el póster con ffmpeg.
- Si cambian los subtítulos, regenera también `templates/panel/conecta-tu-ia.vtt` con los mismos tiempos.
- El resultado va a `deploy/www/video/` y se sube a mano a `/opt/zonalibre/produccion/www/html/video/`.
