"""Graba video.html fotograma a fotograma (render(t) determinista) con Chrome sin ventana.
uso: grabar.py <dir> [fps]           -> <dir>/frames/f00000.png ...
     grabar.py <dir> --ver 9.4 15 ... -> <dir>/ver/t<seg>.png (vistas sueltas)
"""
import sys, pathlib
from playwright.sync_api import sync_playwright

d = pathlib.Path(sys.argv[1]).resolve()
url = (d / "video.html").as_uri() + "?grabar=1"
with sync_playwright() as p:
    b = p.chromium.launch(channel="chrome", headless=True)
    pg = b.new_page(viewport={"width": 1080, "height": 1080}, device_scale_factor=1)
    pg.goto(url)
    pg.wait_for_load_state("networkidle")
    if len(sys.argv) > 2 and sys.argv[2] == "--ver":
        out = d / "ver"; out.mkdir(exist_ok=True)
        for t in sys.argv[3:]:
            pg.evaluate(f"render({float(t)})")
            pg.screenshot(path=str(out / f"t{t}.png"))
    else:
        fps = int(sys.argv[2]) if len(sys.argv) > 2 else 25
        dur = pg.evaluate("DUR")
        out = d / "frames"; out.mkdir(exist_ok=True)
        for i in range(int(dur * fps)):
            pg.evaluate(f"render({i / fps})")
            pg.screenshot(path=str(out / f"f{i:05d}.png"))
    b.close()
