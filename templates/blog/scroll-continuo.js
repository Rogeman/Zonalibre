// Scroll continuo en la portada, las páginas de categoría y las entradas de los blogs de zonalibre.
// Mejora progresiva: el enlace «Entradas anteriores» (o, en una entrada, el de la entrada anterior)
// sigue en el HTML (sin JS, buscadores); con JS se oculta y, al acercarse al final, se trae la
// página siguiente y se añaden sus entradas (en una entrada: la anterior, más antigua, entera).
// Lo activa el ajuste «Scroll continuo en la portada» (Aspecto); lo sirve el panel y la CSP de
// los blogs solo deja ejecutar este fichero (deploy/apache-zonalibre-blogs-nuevos.conf).
// En una entrada, cada anterior trae también sus comentarios y su botón para comentar.
// Visitas: las páginas de la portada traídas no cuentan (su baliza no se copia); cada entrada
// traída cuenta como vista de esa entrada cuando aparece en pantalla (se pide su baliza).
(function () {
  "use strict";
  if (!("IntersectionObserver" in window) || !window.fetch || !window.DOMParser || !document.querySelector) return;

  // En una entrada: nav.entre-entradas (a.entrada-anterior = la más antigua)
  var navEntrada = document.querySelector("main nav.entre-entradas");
  var enEntrada = !!(navEntrada && navEntrada.querySelector("a.entrada-anterior"));
  var nav = enEntrada ? navEntrada : document.querySelector("main nav.paginas");
  if (!nav) return;
  var siguiente = nav.querySelector(enEntrada ? "a.entrada-anterior" : "a:not(.mas-nuevas)");
  if (!siguiente) return;
  var principal = nav.parentNode;
  var SEL_SIGUIENTE = enEntrada ? "main nav.entre-entradas a.entrada-anterior" : "main nav.paginas a:not(.mas-nuevas)";

  // Las entradas y dónde van, según el listado de la portada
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
  function hijos(el, sel) {
    var r = [];
    for (var i = 0; i < el.children.length; i++) if (el.children[i].matches(sel)) r.push(el.children[i]);
    return r;
  }
  var actual = lista(principal);
  if (!actual.items.length) return;

  var url = siguiente.href;
  var vistas = {};
  vistas[location.pathname] = true;
  var cargando = false;
  var parado = false; // tras un fallo, solo con el botón «Cargar más»
  var tandas = [{ url: location.pathname + location.search, el: actual.items[0], titulo: document.title }];

  // El aviso de estado sustituye a «Entradas anteriores»; «Entradas más recientes» se queda
  // (en una entrada se oculta toda la navegación: las anteriores van saliendo debajo)
  siguiente.hidden = true;
  if (enEntrada) nav.hidden = true;
  var estado = document.createElement("p");
  estado.className = "scroll-estado";
  estado.setAttribute("aria-live", "polite");
  nav.parentNode.insertBefore(estado, nav.nextSibling);
  var centinela = document.createElement("div");
  centinela.className = "scroll-centinela";
  centinela.setAttribute("aria-hidden", "true");
  estado.parentNode.insertBefore(centinela, estado);

  function pon(texto, clase) {
    estado.textContent = texto;
    estado.className = "scroll-estado" + (clase ? " " + clase : "");
  }

  function cargar() {
    if (cargando || !url) return;
    cargando = true;
    pon(enEntrada ? "Cargando la entrada anterior…" : "Cargando más entradas…", "cargando");
    var pedida = url;
    fetch(pedida, { credentials: "same-origin" })
      .then(function (r) {
        if (!r.ok) throw new Error("HTTP " + r.status);
        return r.text();
      })
      .then(function (html) {
        var doc = new DOMParser().parseFromString(html, "text/html");
        var nueva = lista(doc);
        var mas = doc.querySelector(SEL_SIGUIENTE);
        var ruta = new URL(pedida, location.href).pathname;
        if (!vistas[ruta]) {
          vistas[ruta] = true;
          var primero = null;
          nueva.items.forEach(function (it) {
            var n = document.importNode(it, true);
            var imgs = n.querySelectorAll("img");
            for (var i = 0; i < imgs.length; i++) imgs[i].setAttribute("loading", "lazy");
            if (enEntrada) preparaEntrada(n, doc, ruta);
            if (actual.cont) actual.cont.appendChild(n);
            else principal.insertBefore(n, nav);
            if (!primero) primero = n;
          });
          if (primero) {
            tandas.push({ url: ruta, el: primero, titulo: enEntrada ? doc.title : null });
          }
        }
        url = mas ? new URL(mas.getAttribute("href"), new URL(pedida, location.href)).href : null;
        cargando = false;
        if (url) {
          pon("");
          siguiente.href = url;
          // si la pantalla aún no se llena, sigue cargando
          requestAnimationFrame(comprobar);
        } else {
          fin();
        }
      })
      .catch(function () {
        cargando = false;
        parado = true;
        pon("");
        estado.className = "scroll-estado error";
        estado.appendChild(document.createTextNode("No se pudieron cargar más entradas. "));
        var b = document.createElement("button");
        b.type = "button";
        b.className = "scroll-mas";
        b.textContent = "Cargar más";
        b.addEventListener("click", function () { parado = false; cargar(); });
        estado.appendChild(b);
      });
  }

  // Una entrada traída: título enlazado (h2, no un segundo h1) y sus comentarios debajo, como en su
  // página (con su propio botón «Escribe un comentario», que ya lleva el id de esa entrada). Los ids
  // se cambian por unos propios de la entrada (dos #comentarios en la página llevarían siempre al
  // de la primera) y los enlaces «#...» van a esos ids, o a su permalink si no hay.
  var numCargada = 0;
  function preparaEntrada(n, doc, ruta) {
    numCargada++;
    var sufijo = "-e" + numCargada;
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
    var ids = {};
    var conId = n.querySelectorAll("[id]");
    for (var i = 0; i < conId.length; i++) {
      var viejo = conId[i].id;
      // los de cada comentario (c123) ya son únicos en todo zonalibre
      if (/^c[0-9]+$/.test(viejo)) { ids[viejo] = viejo; continue; }
      ids[viejo] = viejo + sufijo;
      conId[i].id = viejo + sufijo;
    }
    var locales = n.querySelectorAll('a[href^="#"]');
    for (var j = 0; j < locales.length; j++) {
      var h = locales[j].getAttribute("href").slice(1);
      locales[j].setAttribute("href", ids[h] ? "#" + ids[h] : new URL(ruta + "#" + h, location.href).href);
    }
  }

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

  function fin() {
    obs.disconnect();
    centinela.remove();
    siguiente.remove();
    pon("No hay más entradas.", "fin");
  }

  function comprobar() {
    if (!url || cargando || parado) return;
    if (centinela.getBoundingClientRect().top < window.innerHeight + 900) cargar();
  }

  var obs = new IntersectionObserver(function (es) {
    if (es.some(function (e) { return e.isIntersecting; })) comprobar();
  }, { rootMargin: "0px 0px 900px 0px" });
  obs.observe(centinela);

  // La dirección sigue a la tanda que se está leyendo: al recargar o volver se abre esa página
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
        if (enEntrada && k > 0) baliza(tandas[k]);
      }
    });
  }, { passive: true });
})();
