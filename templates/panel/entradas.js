// Scroll infinito de la lista de entradas del panel (blog_home.html).
// Mejora progresiva: el enlace «Ver más» abre la página siguiente sin JS. Con JS, al acercarse al
// final se piden las filas siguientes (GET /b/<blog>/entradas/mas?despues=<cursor>, un <tbody> con
// data-siguiente) y se añaden a la tabla. Si una carga falla, se para y queda «Ver más».
(function () {
  "use strict";
  var caja = document.getElementById("mas-entradas");
  var tabla = document.getElementById("entradas");
  if (!caja || !tabla || !window.fetch || !("IntersectionObserver" in window)) return;
  var cuerpo = tabla.tBodies[0];
  var enlace = caja.querySelector("a");
  var url = enlace && enlace.getAttribute("data-fragmento");
  var cargando = false;
  var pedidas = {}; // cursores ya pedidos: nunca dos veces la misma tanda

  function base(despues) { return enlace.getAttribute("href").split("?")[0] + "?despues=" + encodeURIComponent(despues); }

  function estado(texto) {
    var p = caja.querySelector(".estado");
    if (!p) { p = document.createElement("span"); p.className = "estado"; caja.appendChild(p); }
    p.textContent = texto;
  }

  function cargar() {
    if (cargando || !url || pedidas[url]) return;
    cargando = true;
    pedidas[url] = true;
    enlace.hidden = true;
    estado("Cargando…");
    fetch(url, { credentials: "same-origin" })
      .then(function (r) {
        if (!r.ok) throw new Error("HTTP " + r.status);
        return r.text();
      })
      .then(function (html) {
        var t = document.createElement("template");
        t.innerHTML = "<table>" + html + "</table>";
        var nuevo = t.content.querySelector("tbody");
        if (!nuevo) throw new Error("sin filas");
        var filas = nuevo.querySelectorAll("tr[data-id]");
        for (var i = 0; i < filas.length; i++) {
          // por si acaso: una fila que ya está no se repite
          if (!cuerpo.querySelector('tr[data-id="' + filas[i].getAttribute("data-id") + '"]')) cuerpo.appendChild(filas[i]);
        }
        var sig = nuevo.getAttribute("data-siguiente");
        cargando = false;
        if (sig) {
          url = url.split("?")[0] + "?despues=" + encodeURIComponent(sig);
          enlace.href = base(sig);
          estado("");
          enlace.hidden = false;
          requestAnimationFrame(comprobar); // si aún no se llena la pantalla, sigue
        } else {
          url = null;
          enlace.remove();
          estado("No hay más entradas");
          observador.disconnect();
        }
      })
      .catch(function () {
        // se queda «Ver más» (página siguiente entera, sin JS)
        cargando = false;
        url = null;
        observador.disconnect();
        estado("");
        enlace.hidden = false;
      });
  }

  function comprobar() {
    var r = caja.getBoundingClientRect();
    if (r.top < window.innerHeight + 600) cargar();
  }

  var observador = new IntersectionObserver(function (es) {
    if (es.some(function (e) { return e.isIntersecting; })) cargar();
  }, { rootMargin: "0px 0px 600px 0px" });
  observador.observe(caja);
})();
