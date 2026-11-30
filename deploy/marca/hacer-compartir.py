#!/usr/bin/env python3
"""Genera deploy/www/img/compartir.jpg (la imagen por defecto al compartir un enlace de zonalibre:
Open Graph, 1200x630) a partir del logo templates/panel/marca-claro.png. Requiere Pillow.
La hizo Codex."""

from pathlib import Path

from PIL import Image, ImageDraw


def main():
    carpeta = Path(__file__).resolve().parent
    raiz = carpeta.parent.parent
    destino = raiz / "deploy/www/img/compartir.jpg"
    ancho, alto = 1200, 630
    calidad = 80
    limite_bytes = 200_000

    # Dibuja las curvas a doble resolución para suavizar los bordes.
    fondo = Image.new("RGB", (ancho * 2, alto * 2), "#f3f0ed")
    dibujo = ImageDraw.Draw(fondo)
    for limites, color in (
        ((-291, -383, 426, 144), "#f7e6d5"),
        ((-326, -428, 328, 83), "#f9d6b0"),
        ((756, 460, 1566, 1020), "#f7e6d5"),
        ((888, 506, 1528, 964), "#f9d6b0"),
    ):
        dibujo.ellipse(tuple(coordenada * 2 for coordenada in limites), fill=color)
    imagen = fondo.resize((ancho, alto), Image.Resampling.LANCZOS).convert("RGBA")

    with Image.open(raiz / "templates/panel/marca-claro.png") as original:
        logo = original.convert("RGBA")
    logo = logo.crop(logo.getchannel("A").getbbox())
    ancho_logo = round(ancho * 0.70)
    alto_logo = round(logo.height * ancho_logo / logo.width)
    logo = logo.resize((ancho_logo, alto_logo), Image.Resampling.LANCZOS)
    imagen.alpha_composite(logo, ((ancho - ancho_logo) // 2, (alto - alto_logo) // 2))

    imagen.convert("RGB").save(
        destino, format="JPEG", quality=calidad, subsampling=0, optimize=True
    )
    peso = destino.stat().st_size
    with Image.open(destino) as jpeg:
        jpeg.load()
        if jpeg.format != "JPEG" or jpeg.size != (ancho, alto) or peso >= limite_bytes:
            raise SystemExit("El archivo no cumple las especificaciones.")
    print(f"{destino.name}: JPEG de {ancho} × {alto} px, calidad {calidad}, {peso} bytes")


if __name__ == "__main__":
    main()
