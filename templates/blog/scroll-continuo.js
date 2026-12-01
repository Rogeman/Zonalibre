// Scroll continuo en la portada (y las páginas de categoría) de los blogs de zonalibre.
// Mejora progresiva: el enlace «Entradas anteriores» sigue en el HTML (sin JS, buscadores);
// con JS se oculta y, al acercarse al final, se trae la página siguiente y se añaden sus entradas.
// Lo activa el ajuste «Scroll continuo en la portada» (Aspecto); lo sirve el panel y la CSP de
// los blogs solo deja ejecutar este fichero (deploy/apache-zonalibre-blogs-nuevos.conf).
// Las páginas traídas no cuentan como visita: su baliza (/zl-visita.gif) no se copia.
(function () {
  "use strict";
  if (!("IntersectionObserver" in window) || !window.fetch || !window.DOMParser || !document.querySelector) return;

  var nav = document.querySelector("main nav.paginas");
  if (!nav) return;
  var siguiente = nav.querySelector("a:not(.mas-nuevas)");
  if (!siguiente) return;
  var principal = nav.parentNode;

  // Las entradas y dónde van, según el listado de la portada
  function lista(raiz) {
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
  var tandas = [{ url: location.pathname + location.search, el: actual.items[0] }];

  // El aviso de estado sustituye a «Entradas anteriores»; «Entradas más recientes» se queda
  siguiente.hidden = true;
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
    pon("Cargando más entradas…", "cargando");
    var pedida = url;
    fetch(pedida, { credentials: "same-origin" })
      .then(function (r) {
        if (!r.ok) throw new Error("HTTP " + r.status);
        return r.text();
      })
      .then(function (html) {
        var doc = new DOMParser().parseFromString(html, "text/html");
        var nueva = lista(doc);
        var mas = doc.querySelector("main nav.paginas a:not(.mas-nuevas)");
        var ruta = new URL(pedida, location.href).pathname;
        if (!vistas[ruta]) {
          vistas[ruta] = true;
          var primero = null;
          nueva.items.forEach(function (it) {
            var n = document.importNode(it, true);
            var imgs = n.querySelectorAll("img");
            for (var i = 0; i < imgs.length; i++) imgs[i].setAttribute("loading", "lazy");
            if (actual.cont) actual.cont.appendChild(n);
            else principal.insertBefore(n, nav);
            if (!primero) primero = n;
          });
          if (primero) tandas.push({ url: ruta, el: primero });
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
      var u = tandas[0].url;
      for (var i = 0; i < tandas.length; i++) {
        if (tandas[i].el.getBoundingClientRect().top < window.innerHeight / 3) u = tandas[i].url;
      }
      if (u !== marcada && history.replaceState) {
        marcada = u;
        try { history.replaceState(history.state, "", u); } catch (e) {}
      }
    });
  }, { passive: true });
})();
