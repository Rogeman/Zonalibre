# Plantillas propias en zonalibre

Una plantilla propia es un juego de plantillas que genera TODO el HTML del blog. Las páginas son estáticas: se generan al publicar o al guardar. Controlas el documento entero, de <!doctype html> a </html>.

## Cómo trabajar

1. listar_plantillas. Si no hay ninguna, empezar_plantilla crea un juego completo que se ve como el tema actual del blog: es la forma más corta de cambiar solo una parte (por ejemplo, la cabecera: módulo «Cabecera»). Para hacerlo todo desde cero, usa crear_plantilla.
2. Cambia lo que quieras con guardar_plantilla, crear_plantilla y borrar_plantilla. Mientras el blog use un tema, nada de esto se ve en público.
3. vista_previa_plantilla da una dirección que se abre sin contraseña. Ábrela también en un ancho de móvil. Mira los avisos: dicen qué etiquetas no existen.
4. cambiar_aspecto diseno="plantilla" la publica. Pide permiso al usuario antes de hacerlo. Si el blog ya usaba su plantilla, cada guardar_plantilla se publica al momento: prueba antes con «cambios» en vista_previa_plantilla.
5. Cada paso guarda una versión: volver_a_version deshace cualquier cosa, también lo borrado. diseno="tema" vuelve al tema.

## Tipos

- pagina: un fichero suelto; «fichero» dice dónde. index.html es la portada (obligatoria). También en/index.html, sobre-mi.html, estilo.css, js/menu.js, 404.html, archivo/index.html...
- entrada: la página de cada entrada. categoria: la de cada categoría (/categoria/<nombre>/). mes: la de cada mes (/archivo/AAAA/MM/); si no la hay, no se generan páginas de mes.
- modulo: un trozo que se incluye en otras con <$MTInclude module="Nombre"$>.

Las direcciones de las entradas no cambian al cambiar de diseño. El feed (/feed.xml) y las etiquetas para compartir en redes los pone zonalibre.

## Etiquetas (las de Movable Type)

<$MTAlgo$> pone un valor. <MTAlgo>...</MTAlgo> repite o decide. Dentro de una condición, <MTElse> separa el «si no».

Blog: <$MTBlogName$> <$MTBlogURL$> (acaba en /) <$MTBlogDescription$> <$MTBlogEntryCount$>
Enlace a una plantilla de tipo pagina por su nombre: <$MTLink template="Estilos"$>

Listas de entradas:
<MTEntries lastn="5"> las 5 últimas; offset="5" salta; category="Viajes" o category="Viajes OR Fotos"; sort_order="ascend".
<MTEntries paginar="1"> reparte todas en páginas (/pagina/2/...): lastn = cuántas por página. En una plantilla de categoría, solo las suyas. Con <MTIfMoreResults><a href="<$MTNextLink$>">Anteriores</a></MTIfMoreResults>, <MTIfPreviousResults><a href="<$MTPreviousLink$>">Más recientes</a></MTIfPreviousResults>, <$MTCurrentPage$>, <$MTTotalPages$>.
<MTDateHeader>...</MTDateHeader> solo en la primera entrada de cada día.

Dentro de una entrada (en MTEntries o en la plantilla de entrada):
<$MTEntryTitle$> <$MTEntryPermalink$> <$MTEntryBody$> <$MTEntryMore$> (lo que va tras «seguir leyendo») <MTEntryIfExtended>...</MTEntryIfExtended> <$MTEntryExcerpt words="30"$> <$MTEntryImage$> (dirección de su primera imagen, vacío si no hay) <$MTEntryDate format="%d/%m/%Y"$> <$MTEntryAuthor$> <$MTEntryBasename$> <$MTEntryCommentCount$> <$MTEntryZLID$> (su id)
<MTEntryCategories glue=", "><a href="<$MTCategoryArchiveLink$>"><$MTCategoryLabel$></a></MTEntryCategories>
<MTEntryIfCategory label="English">...<MTElse>...</MTEntryIfCategory>
<MTEntryPrevious>...</MTEntryPrevious> <MTEntryNext>...</MTEntryNext> (dentro, las mismas etiquetas de entrada)
Pon data-post-id="<$MTEntryZLID$>" en el <article>: así el dueño ve los botones de editar y borrar.

Comentarios (plantilla de entrada): <MTComments> <$MTCommentAuthorLink$> <$MTCommentDate$> <$MTCommentBody$> <$MTCommentID$> </MTComments>. <MTEntryIfCommentsOpen><p class="zl-comentar"><a href="<$MTEntryCommentURL$>">Comentar</a></p></MTEntryIfCommentsOpen>. Si no los pones, zonalibre los añade al final.

Categorías: <MTCategories> <$MTCategoryLabel$> <$MTCategoryArchiveLink$> <$MTCategoryCount$> <$MTCategoryDescription$> </MTCategories>
Meses: <MTArchiveList archive_type="Monthly"> <$MTArchiveTitle$> <MTEntries>...</MTEntries> </MTArchiveList>

Variables (se ven dentro de los módulos que se incluyan después):
<$MTSetVar name="idioma" value="en"$> <MTSetVarBlock name="titulo">...</MTSetVarBlock> <$MTGetVar name="idioma"$>
<MTIf name="idioma" eq="en">...<MTElse>...</MTIf> <MTUnless name="x">...</MTUnless> <MTIfNonEmpty tag="EntryImage">...</MTIfNonEmpty>

Modificadores: remove_html="1" encode_html="1" encode_js="1" encode_url="1" words="20" trim_to="80" lower_case="1" upper_case="1" default="..."
Fechas: %d %m %Y %e %B %b %A %H %M.

## Blog en dos idiomas

No hay traducción automática: cada idioma son sus propias entradas. Lo normal es una categoría por idioma («English») y una portada para cada uno: index.html con <MTEntries category="Español" paginar="1"> y en/index.html con <MTEntries category="English" paginar="1">. El selector ES/EN son enlaces a las dos portadas. Con <$MTSetVar name="idioma" value="en"$> al principio de cada página, el módulo de la cabecera sabe qué idioma marcar y en cuál escribir el menú. En la plantilla de entrada, <MTEntryIfCategory label="English"> decide el idioma.

## JavaScript

listar_plantillas dice en «javascript» si este blog lo tiene permitido. Lo activa quien administra zonalibre en el panel (Plantillas), nunca un agente.
- Si no está permitido, los <script> se quitan. Casi todo se puede hacer sin él: menú móvil con <details><summary>, selector de idioma con enlaces, pestañas con :target, animaciones con CSS y @media.
- Si está permitido, usa <script src="/js/menu.js" defer></script> con una plantilla de tipo pagina, o un <script> dentro de la página (zonalibre lo saca a un fichero). También scripts e iframes de otras webs por https. No funcionan los atributos onclick, onload...: usa addEventListener. Tampoco eval.

## Diseño

- Pon siempre <meta name="viewport" content="width=device-width, initial-scale=1">.
- Imágenes: rutas del blog (/imagenes/AAAA/MM/x.jpg, ver listar_imagenes y preparar_subida).
- Tipografías de zonalibre: url("/fuentes/..."), como las que salen en el CSS de empezar_plantilla. También valen las de otras webs por https.
- Límites: 200 plantillas y 2 MB por plantilla.
