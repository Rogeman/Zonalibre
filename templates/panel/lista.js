// Scroll infinito de las listas largas del panel: entradas (blog_home.html), imágenes (images.html)
// y comentarios (comments.html).
// Mejora progresiva: el enlace «Ver más» (.mas-lista) abre la página siguiente sin JS. Con JS, al
// acercarse al final se pide su data-fragmento: un elemento con data-siguiente (el cursor de la
// tanda siguiente, vacío si no hay más) cuyos hijos [data-id] se añaden a la lista
// (data-lista: id del contenedor; si es una tabla, a su <tbody>). Si una carga falla, queda «Ver más».
(function () {
  "use strict";
  var caja = document.querySelector(".mas-lista[data-lista]");
  var lista = caja && document.getElementById(caja.getAttribute("data-lista"));
  if (!lista || !window.fetch || !("IntersectionObserver" in window)) return;
  var destino = lista.tBodies ? lista.tBodies[0] : lista;
  var enlace = caja.querySelector("a");
  var url = enlace && enlace.getAttribute("data-fragmento");
  if (!url) return;
  var cargando = false;
  var pedidas = {}; // fragmentos ya pedidos: nunca dos veces la misma tanda
  var vistos = {}; // ids que ya están en la lista
  Array.prototype.forEach.call(destino.children, function (el) { if (el.dataset.id) vistos[el.dataset.id] = true; });

  function conCursor(u, sig) {
    // cambia solo despues=, deja el resto (?estado=... en comentarios)
    var partes = u.split("?"), q = (partes[1] || "").split("&").filter(function (p) { return p && p.indexOf("despues=") !== 0; });
    q.push("despues=" + encodeURIComponent(sig));
    return partes[0] + "?" + q.join("&");
  }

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
        t.innerHTML = html; // dentro de <template> se puede un <tbody> suelto
        var nuevo = t.content.querySelector("[data-siguiente]");
        if (!nuevo) throw new Error("sin lista");
        Array.prototype.slice.call(nuevo.children).forEach(function (el) {
          var id = el.dataset.id;
          if (!id || vistos[id]) return; // por si acaso: lo que ya está no se repite
          vistos[id] = true;
          destino.appendChild(el);
        });
        var sig = nuevo.getAttribute("data-siguiente");
        cargando = false;
        if (sig) {
          url = conCursor(url, sig);
          enlace.href = conCursor(enlace.getAttribute("href"), sig);
          estado("");
          enlace.hidden = false;
          requestAnimationFrame(comprobar); // si aún no se llena la pantalla, sigue
        } else {
          url = null;
          enlace.remove();
          estado(caja.getAttribute("data-fin") || "No hay más");
          observador.disconnect();
        }
      })
      .catch(function () {
        cargando = false;
        url = null;
        observador.disconnect();
        estado("");
        enlace.hidden = false;
      });
  }

  function comprobar() {
    if (caja.getBoundingClientRect().top < window.innerHeight + 600) cargar();
  }

  var observador = new IntersectionObserver(function (es) {
    if (es.some(function (e) { return e.isIntersecting; })) cargar();
  }, { rootMargin: "0px 0px 600px 0px" });
  observador.observe(caja);
})();
