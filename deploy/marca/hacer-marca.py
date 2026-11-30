"""Genera la marca «zonalibre.org» del panel con la letra del logo oficial (Pricedown, de Typodermic).
La licencia gratuita de Pricedown solo permite imágenes fijas: la fuente NO se sube a la web ni al repositorio.
Se queda en el Mac, en ~/roge/fuentes/Pricedown/, y aquí se usa para pintar dos PNG con transparencia:
  marca-claro.png   naranja con borde blanco y «.org» gris oscuro (como el logo de la portada)
  marca-oscuro.png  igual, con «.org» gris claro para el modo oscuro
Uso (Blender 2.79 del proyecto Lledias):
  blender -b -P deploy/marca/hacer-marca.py -- ~/roge/fuentes/Pricedown/"Pricedown Bl.otf" templates/panel/
"""
import bpy, sys, os, math
argv = sys.argv[sys.argv.index('--') + 1:]
FUENTE, SALIDA = os.path.expanduser(argv[0]), argv[1]
ALTO = 84                      # px del PNG (se muestra a 28 px: 3 veces, para pantallas de alta densidad)
def lineal(hexa):
    """color web (#rrggbb, sRGB) -> lineal, que es lo que espera Blender"""
    c = [int(hexa[i:i + 2], 16) / 255.0 for i in (1, 3, 5)]
    return tuple(x / 12.92 if x <= 0.04045 else ((x + 0.055) / 1.055) ** 2.4 for x in c)
NARANJA = lineal('#f7931e')
BORDE = 0.055                  # grosor del borde blanco, en unidades de la letra

for o in list(bpy.data.objects): bpy.data.objects.remove(o, do_unlink=True)
scn = bpy.context.scene; scn.render.engine = 'BLENDER_RENDER'
scn.render.alpha_mode = 'TRANSPARENT'; scn.render.image_settings.color_mode = 'RGBA'
scn.view_settings.view_transform = 'Default'; scn.render.use_antialiasing = True; scn.render.antialiasing_samples = '16'; scn.render.resolution_percentage = 100
fuente = bpy.data.fonts.load(FUENTE)

def mat(nombre, color):
    m = bpy.data.materials.new(nombre); m.diffuse_color = color; m.use_shadeless = True; return m

def texto(cuerpo, x, color, z=0.0, borde=0.0):
    c = bpy.data.curves.new('t', 'FONT'); c.body = cuerpo; c.font = fuente; c.size = 1.0; c.offset = borde
    o = bpy.data.objects.new(cuerpo, c); scn.objects.link(o); o.location = (x, 0, z)
    c.materials.append(mat(cuerpo, color)); scn.update(); return o

def ancho(o):
    xs = [(o.matrix_world * __import__('mathutils').Vector(v)).x for v in o.bound_box]; return min(xs), max(xs)

def pintar(color_org, borde_color, fichero):
    for o in list(bpy.data.objects): bpy.data.objects.remove(o, do_unlink=True)
    a = texto('zonalibre', 0, NARANJA, z=0.01)
    x0, x1 = ancho(a)
    b = texto('.org', x1 + 0.03, color_org, z=0.01)
    # el borde: el mismo texto engordado (offset) y detrás
    if borde_color:
        texto('zonalibre', 0, borde_color, z=0.0, borde=BORDE)
        texto('.org', x1 + 0.03, borde_color, z=0.0, borde=BORDE)
    scn.update()
    todos = [o for o in bpy.data.objects if o.type == 'FONT']
    import mathutils
    pts = [o.matrix_world * mathutils.Vector(v) for o in todos for v in o.bound_box]
    xmin, xmax = min(p.x for p in pts), max(p.x for p in pts); ymin, ymax = min(p.y for p in pts), max(p.y for p in pts)
    m = 0.06; xmin -= m; xmax += m; ymin -= m; ymax += m
    cam_d = bpy.data.cameras.new('c'); cam_d.type = 'ORTHO'
    cam = bpy.data.objects.new('c', cam_d); scn.objects.link(cam); scn.camera = cam
    cam.location = ((xmin + xmax) / 2, (ymin + ymax) / 2, 10)
    w, h = xmax - xmin, ymax - ymin
    scn.render.resolution_y = ALTO; scn.render.resolution_x = int(round(ALTO * w / h))
    cam_d.ortho_scale = max(w, h)
    scn.render.filepath = os.path.join(SALIDA, fichero); bpy.ops.render.render(write_still=True)
    print('MARCA', fichero, scn.render.resolution_x, 'x', scn.render.resolution_y)

pintar(lineal('#4b4b4b'), (1.0, 1.0, 1.0), 'marca-claro.png')
pintar(lineal('#c8c8c8'), None, 'marca-oscuro.png')
