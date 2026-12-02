#!/bin/bash
# frames (25 fps) + música -> conecta-tu-ia.mp4 (H.264, faststart) y póster
set -e
cd "$(dirname "$0")"
V=${PYTHON:-python3}  # con playwright instalado
rm -rf frames; $V -I grabar.py . 25
ffmpeg -loglevel error -y -framerate 25 -i frames/f%05d.png -i musica.m4a -map 0:v -map 1:a \
  -c:v libx264 -preset slow -crf 23 -pix_fmt yuv420p -profile:v high -level 4.0 -vf scale=1080:1080 \
  -c:a aac -b:a 64k -shortest -movflags +faststart conecta-tu-ia.mp4
ffmpeg -loglevel error -y -i frames/f00075.png -q:v 4 conecta-tu-ia.jpg
ls -la conecta-tu-ia.mp4 conecta-tu-ia.jpg
