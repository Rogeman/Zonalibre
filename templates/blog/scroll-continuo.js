// Scroll continuo en los blogs de zonalibre (ajuste «Scroll continuo», activado por defecto).
// Mejora progresiva: los enlaces de siempre («Entradas anteriores», la entrada anterior) siguen en
// el HTML para quien no tenga JS y para los buscadores. Con JS, al acercarse al final se trae la
// página siguiente y se añade debajo. Tres modos:
//  - portada y categorías de los temas de zonalibre (nav.paginas): se añaden sus tarjetas/entradas;
//  - entrada de los temas de zonalibre (nav.entre-entradas): debajo, la anterior (más antigua) entera,
//    con sus comentarios y su botón para comentar;
//  - entrada con plantilla propia de Movable Type (data-modo="mt" en el <script>): el marcado es
//    libre, así que se compara la página con la de la entrada anterior (<link rel="prev">) y se
//    añade la zona que cambia (la entrada y sus comentarios), sin cabecera ni columnas laterales.
//    Si no se encuentra una zona clara, no se hace nada: la página se queda como siempre.
// Lo sirve el panel y la CSP de los blogs solo deja ejecutar este fichero (y el de lectores).
// Visitas: las páginas de la portada traídas no cuentan (su baliza no se copia); cada entrada
// traída cuenta como vista de esa entrada cuando pasa a ser la que se lee (la de la dirección).
(function () {
  "use strict";
  if (!("IntersectionObserver" in window) || !window.fetch || !window.DOMParser || !window.URL || !document.querySelector) return;

  var yo = document.currentScript;
  var modo = yo && yo.getAttribute("data-modo") === "mt" ? modoMt() : modoTema();
  if (!modo) return;

  var url = modo.url;
  var vistas = {};
  vistas[location.pathname] = true;
  var cargando = false;
  var parado = false; // tras un fallo, solo con el botón «Cargar más»
  var numCargada = 0;
  var tandas = [{ url: location.pathname + location.search, el: modo.primero, titulo: document.title }];

  var estado = document.createElement("p");
  estado.className = "scroll-estado zl-scroll";
  estado.setAttribute("aria-live", "polite");
  var centinela = document.createElement("div");
  centinela.className = "scroll-centinela zl-scroll";
  centinela.setAttribute("aria-hidden", "true");
  modo.colocar(centinela, estado);

  function pon(texto, clase) {
    estado.textContent = texto;
    estado.className = "scroll-estado zl-scroll" + (clase ? " " + clase : "");
  }

  function cargar() {
    if (cargando || !url) return;
    cargando = true;
    pon(modo.cargando, "cargando");
    var pedida = url;
    fetch(pedida, { credentials: "same-origin" })
      .then(function (r) {
        if (!r.ok) throw new Error("HTTP " + r.status);
        return r.text();
      })
      .then(function (html) {
        var doc = new DOMParser().parseFromString(html, "text/html");
        var ruta = new URL(pedida, location.href).pathname;
        if (!vistas[ruta]) {
          vistas[ruta] = true;
          numCargada++;
          var t = modo.traer(doc, pedida, ruta, "-e" + numCargada);
          if (t === false) { // no se sabe dónde va: todo como estaba
            cargando = false;
            quitar();
            return;
          }
          if (t && t.primero) tandas.push({ url: ruta, el: t.primero, titulo: t.titulo });
        }
        url = modo.siguiente(doc, pedida);
        cargando = false;
        if (url) {
          pon("");
          if (modo.enlace) modo.enlace.href = url;
          requestAnimationFrame(comprobar); // si la pantalla aún no se llena, sigue
        } else {
          fin();
        }
      })
      .catch(function () {
        cargando = false;
        parado = true;
        pon("");
        estado.className = "scroll-estado zl-scroll error";
        estado.appendChild(document.createTextNode("No se pudieron cargar más entradas. "));
        var b = document.createElement("button");
        b.type = "button";
        b.className = "scroll-mas";
        b.textContent = "Cargar más";
        b.addEventListener("click", function () { parado = false; cargar(); });
        estado.appendChild(b);
      });
  }

  function fin() {
    obs.disconnect();
    centinela.remove();
    if (modo.enlace) modo.enlace.remove();
    pon("No hay más entradas.", "fin");
  }

  function quitar() {
    url = null;
    obs.disconnect();
    centinela.remove();
    estado.remove();
    if (modo.enlace) modo.enlace.hidden = false;
    if (modo.nav) modo.nav.hidden = false;
  }

  function comprobar() {
    if (!url || cargando || parado) return;
    if (centinela.getBoundingClientRect().top < window.innerHeight + 900) cargar();
  }

  var obs = new IntersectionObserver(function (es) {
    if (es.some(function (e) { return e.isIntersecting; })) comprobar();
  }, { rootMargin: "0px 0px 900px 0px" });
  obs.observe(centinela);

  // Cada entrada traída cuenta como vista de esa entrada (una vez) cuando pasa a ser la que se lee
  // (la misma que la dirección): la baliza que llevaría su página, con la pantalla y el tema del
  // lector. Las que pasan de largo en un salto no cuentan.
  function baliza(tanda) {
    if (tanda.contada) return;
    tanda.contada = true;
    var w = window.innerWidth;
    var s = w <= 600 ? "m" : w <= 1024 ? "t" : "o";
    var t = window.matchMedia && matchMedia("(prefers-color-scheme:dark)").matches ? "o" : "c";
    new Image().src = "/zl-visita.gif?p=" + encodeURI(tanda.url) + "&s=" + s + "&t=" + t;
  }

  // La dirección (y el título) siguen a la tanda que se está leyendo: al recargar o volver se abre esa
  var marcada = tandas[0].url;
  var pendiente = false;
  window.addEventListener("scroll", function () {
    if (pendiente) return;
    pendiente = true;
    requestAnimationFrame(function () {
      pendiente = false;
      // un salto grande (ir al final de golpe) puede pasar el centinela sin que lo vea el observador
      comprobar();
      var k = 0;
      for (var i = 0; i < tandas.length; i++) {
        if (tandas[i].el.getBoundingClientRect().top < window.innerHeight / 3) k = i;
      }
      var u = tandas[k].url;
      if (u !== marcada && history.replaceState) {
        marcada = u;
        try { history.replaceState(history.state, "", u); } catch (e) {}
        if (tandas[k].titulo) document.title = tandas[k].titulo;
        if (modo.cuenta && k > 0) baliza(tandas[k]);
      }
    });
  }, { passive: true });

  // ---------------------------------------------------------------- comunes

  function absoluta(href, base) {
    try { return new URL(href, base).href; } catch (e) { return null; }
  }

  // Imágenes diferidas; ids propios de la entrada traída (dos #comentarios en la página llevarían
  // siempre al de la primera) y los enlaces «#...» a esos ids, o a su página si no están
  function prepara(n, ruta, sufijo) {
    var imgs = n.querySelectorAll("img");
    for (var i = 0; i < imgs.length; i++) imgs[i].setAttribute("loading", "lazy");
    var ids = {};
    var conId = n.querySelectorAll("[id]");
    for (var j = 0; j < conId.length; j++) {
      var viejo = conId[j].id;
      if (/^c[0-9]+$/.test(viejo)) { ids[viejo] = viejo; continue; } // los comentarios ya son únicos
      ids[viejo] = viejo + sufijo;
      conId[j].id = viejo + sufijo;
    }
    var locales = n.querySelectorAll('a[href^="#"]');
    for (var k = 0; k < locales.length; k++) {
      var h = locales[k].getAttribute("href").slice(1);
      locales[k].setAttribute("href", ids[h] ? "#" + ids[h] : new URL(ruta + "#" + h, location.href).href);
    }
  }

  function hijos(el, sel) {
    var r = [];
    for (var i = 0; i < el.children.length; i++) if (el.children[i].matches(sel)) r.push(el.children[i]);
    return r;
  }

  // ---------------------------------------------------------------- temas de zonalibre

  function modoTema() {
    // En una entrada: nav.entre-entradas (a.entrada-anterior = la más antigua)
    var navEntrada = document.querySelector("main nav.entre-entradas");
    var enEntrada = !!(navEntrada && navEntrada.querySelector("a.entrada-anterior"));
    var nav = enEntrada ? navEntrada : document.querySelector("main nav.paginas");
    if (!nav) return null;
    var enlace = nav.querySelector(enEntrada ? "a.entrada-anterior" : "a:not(.mas-nuevas)");
    if (!enlace) return null;
    var principal = nav.parentNode;
    var SEL = enEntrada ? "main nav.entre-entradas a.entrada-anterior" : "main nav.paginas a:not(.mas-nuevas)";

    function lista(raiz) {
      if (enEntrada) {
        var a = raiz.querySelector("main article.entrada");
        return { cont: null, items: a ? [a] : [] };
      }
      var t = raiz.querySelector(".tarjetas");
      if (t) return { cont: t, items: hijos(t, "article") };
      var l = raiz.querySelector(".lista-titulos");
      if (l) return { cont: l, items: hijos(l, "li") };
      var m = raiz.querySelector("main") || raiz;
      return { cont: null, items: hijos(m, "article.entrada") };
    }
    var actual = lista(principal);
    if (!actual.items.length) return null;

    // El aviso de estado sustituye a «Entradas anteriores»; «Entradas más recientes» se queda
    // (en una entrada se oculta toda la navegación: las anteriores van saliendo debajo)
    enlace.hidden = true;
    if (enEntrada) nav.hidden = true;

    // Una entrada traída: título enlazado (h2, no un segundo h1) y sus comentarios debajo, como en
    // su página, con su propio botón «Escribe un comentario» (lleva el id de esa entrada)
    function preparaEntrada(n, doc, ruta) {
      n.classList.add("entrada-cargada");
      n.setAttribute("data-ruta", ruta);
      var h1 = n.querySelector("h1");
      if (h1) {
        var h2 = document.createElement("h2");
        h2.className = h1.className;
        var a = document.createElement("a");
        a.href = ruta;
        while (h1.firstChild) a.appendChild(h1.firstChild);
        h2.appendChild(a);
        h1.parentNode.replaceChild(h2, h1);
      }
      var com = doc.querySelector("main section#comentarios");
      if (com) n.appendChild(document.importNode(com, true));
    }

    return {
      url: enlace.href,
      enlace: enlace,
      nav: enEntrada ? nav : null,
      primero: actual.items[0],
      cuenta: enEntrada,
      cargando: enEntrada ? "Cargando la entrada anterior…" : "Cargando más entradas…",
      colocar: function (centinela, estado) {
        nav.parentNode.insertBefore(estado, nav.nextSibling);
        estado.parentNode.insertBefore(centinela, estado);
      },
      traer: function (doc, pedida, ruta, sufijo) {
        var primero = null;
        lista(doc).items.forEach(function (it) {
          var n = document.importNode(it, true);
          if (enEntrada) preparaEntrada(n, doc, ruta);
          prepara(n, ruta, sufijo);
          if (actual.cont) actual.cont.appendChild(n);
          else principal.insertBefore(n, nav);
          if (!primero) primero = n;
        });
        return { primero: primero, titulo: enEntrada ? doc.title : null };
      },
      siguiente: function (doc, pedida) {
        var mas = doc.querySelector(SEL);
        return mas ? absoluta(mas.getAttribute("href"), pedida) : null;
      },
    };
  }

  // ---------------------------------------------------------------- plantillas de Movable Type

  function modoMt() {
    function anterior(doc, base) {
      var l = doc.querySelector('link[rel~="prev" i][href]') || doc.querySelector('a[rel~="prev" i][href]');
      var u = l && absoluta(l.getAttribute("href"), base);
      // solo dentro del mismo blog
      return u && new URL(u).host === location.host ? u : null;
    }
    var primera = anterior(document, location.href);
    if (!primera) return null;

    // Copia de la página tal y como llegó: con ella se compara la primera entrada traída (sin la
    // barra «Editar / Borrar» de editar.js, que no está en las páginas traídas)
    var original = document.cloneNode(true);
    var barras = original.querySelectorAll(".zl-editar");
    for (var q = 0; q < barras.length; q++) barras[q].parentNode.removeChild(barras[q]);
    var ultimo = original;
    var contenedor = null; // dónde van las entradas traídas (la zona que cambia de esta página)

    var FUERA = /^(SCRIPT|STYLE|NOSCRIPT|LINK|META|TEMPLATE)$/;
    var LATERAL = /(^|[\s_-])(side|sidebar|lateral|links|menu|nav|navigation|calendar|calendario|banner|header|footer|right|left|derecha|izquierda)/i;

    // nodos que cuentan de un elemento: elementos y textos no vacíos, sin scripts, sin la baliza
    // de visitas (cambia en cada página) ni lo que pone este script
    function nodos(el) {
      var r = [];
      for (var i = 0; i < el.childNodes.length; i++) {
        var n = el.childNodes[i];
        if (n.nodeType === 3) { if (n.nodeValue.trim()) r.push(n); continue; }
        if (n.nodeType !== 1 || FUERA.test(n.tagName)) continue;
        if (n.classList.contains("zl-scroll") || n.classList.contains("zl-editar")) continue;
        if ((n.tagName === "PICTURE" || n.tagName === "IMG") && /zl-visita/.test(n.outerHTML)) continue;
        r.push(n);
      }
      return r;
    }
    // el hijo i de un elemento de la página viva, sin contar la barra de editar.js
    function hijoVivo(el, i) {
      var k = -1;
      for (var j = 0; j < el.childNodes.length; j++) {
        var n = el.childNodes[j];
        if (n.nodeType === 1 && n.classList.contains("zl-editar")) continue;
        if (++k === i) return n;
      }
      return null;
    }
    function huella(n) { return n.nodeType === 3 ? "#" + n.nodeValue.trim() : n.outerHTML; }
    function firma(n) { return n.tagName + "#" + n.id + "." + (typeof n.className === "string" ? n.className : ""); }
    function lateral(n) { return n.nodeType === 1 && LATERAL.test((n.id || "") + " " + (typeof n.className === "string" ? n.className : "")); }

    // La zona que cambia de A a B: se baja desde <body> mientras solo cambie un elemento (que no sea
    // una columna lateral); donde cambian varios, de ahí se toma desde el primero al último.
    // Devuelve el contenedor en A, su camino desde <body> y los nodos de B; null si no está claro.
    function zona(docA, docB) {
      var a = docA.body, b = docB.body, camino = [];
      for (var vuelta = 0; vuelta < 30 && a && b; vuelta++) {
        var na = nodos(a), nb = nodos(b);
        var enA = {}, enB = {};
        na.forEach(function (n) { enA[huella(n)] = true; });
        nb.forEach(function (n) { enB[huella(n)] = true; });
        var cambia = [];
        nb.forEach(function (n, i) { if (!enA[huella(n)]) cambia.push(i); });
        if (!cambia.length) return null;
        var centro = cambia.filter(function (i) { return !lateral(nb[i]); });
        if (!centro.length) return null;
        if (centro.length === 1 && nb[centro[0]].nodeType === 1) {
          var hb = nb[centro[0]];
          var pareja = na.filter(function (n) { return n.nodeType === 1 && !enB[huella(n)] && firma(n) === firma(hb); });
          if (pareja.length === 1) {
            camino.push(Array.prototype.indexOf.call(a.childNodes, pareja[0]));
            a = pareja[0];
            b = hb;
            continue;
          }
        }
        if (a === docA.body) return null; // toda la página: no se sabe dónde está la entrada
        var trozo = nb.slice(centro[0], centro[centro.length - 1] + 1);
        var texto = trozo.map(function (n) { return n.textContent; }).join("").trim();
        if (texto.length < 20) return null;
        return { a: a, camino: camino, nodos: trozo };
      }
      return null;
    }

    return {
      url: primera,
      enlace: null,
      nav: null,
      primero: document.body,
      cuenta: true,
      cargando: "Cargando la entrada anterior…",
      colocar: function (centinela, estado) {
        document.body.appendChild(centinela);
        document.body.appendChild(estado);
      },
      traer: function (doc, pedida, ruta, sufijo) {
        var z = zona(ultimo, doc);
        if (!z) return contenedor ? null : false;
        if (!contenedor) {
          // el mismo sitio en la página viva (lo de este script va al final de <body>)
          var c = document.body;
          for (var i = 0; i < z.camino.length && c; i++) c = hijoVivo(c, z.camino[i]);
          if (!c || c.nodeType !== 1 || c.tagName !== z.a.tagName) return false;
          contenedor = c;
          contenedor.appendChild(document.querySelector(".scroll-centinela.zl-scroll"));
          contenedor.appendChild(document.querySelector(".scroll-estado.zl-scroll"));
          tandas[0].el = contenedor.firstElementChild || contenedor;
        }
        var envoltorio = document.createElement("div");
        envoltorio.className = "entrada-cargada zl-entrada-cargada";
        envoltorio.setAttribute("data-ruta", ruta);
        // el id de la entrada traída (lo lleva el <script> de editar.js de su página)
        var ed = doc.querySelector("script[data-post]");
        if (ed && /^[0-9]+$/.test(ed.getAttribute("data-post"))) envoltorio.setAttribute("data-post-id", ed.getAttribute("data-post"));
        z.nodos.forEach(function (n) { envoltorio.appendChild(document.importNode(n, true)); });
        prepara(envoltorio, ruta, sufijo);
        contenedor.insertBefore(envoltorio, contenedor.querySelector(".scroll-centinela.zl-scroll"));
        ultimo = doc;
        return { primero: envoltorio, titulo: doc.title };
      },
      siguiente: function (doc, pedida) {
        return anterior(doc, pedida);
      },
    };
  }
})();
