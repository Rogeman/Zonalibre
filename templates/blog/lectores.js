// Lectores de cada entrada en los blogs de zonalibre: «· 134 lectores» junto a la fecha y el autor,
// con su mismo color y tamaño (va dentro de <p class="fecha">), sin icono ni negrita.
// Las páginas llevan un hueco vacío (<span class="lectores" data-ruta="/2026/12/x.html">) y este
// JS lo rellena con /_lectores.json ({ruta: personas distintas}, ver src/web/lectores.rs).
// Si algo falla, o la entrada no tiene lectores todavía, el hueco se queda vacío: no se ve nada.
// También rellena las tarjetas que añade el scroll continuo. Pedir el JSON no cuenta como visita.
(function () {
  "use strict";
  if (!window.fetch || !document.querySelectorAll) return;
  var datos = null;

  function cifra(n) {
    function dec(x) { return (Math.round(x * 10) / 10).toString().replace(".", ","); }
    if (n < 1000) return String(n);
    if (n < 1000000) return (n < 10000 ? dec(n / 1000) : Math.round(n / 1000)) + " mil";
    return (n < 10000000 ? dec(n / 1000000) : Math.round(n / 1000000)) + " M";
  }

  function rellenar() {
    if (!datos) return;
    var huecos = document.querySelectorAll("span.lectores[data-ruta]:not([data-hecho])");
    for (var i = 0; i < huecos.length; i++) {
      var h = huecos[i];
      h.setAttribute("data-hecho", "");
      var n = datos[h.getAttribute("data-ruta")];
      if (typeof n !== "number" || n < 1) continue;
      var texto = cifra(n) + (n === 1 ? " lector" : " lectores");
      h.title = n === 1 ? "1 persona ha leído esta entrada" : n.toLocaleString("es-ES") + " personas distintas han leído esta entrada";
      h.appendChild(document.createTextNode(" · "));
      var dentro = document.createElement("span");
      dentro.className = "lectores-n";
      dentro.appendChild(document.createTextNode(texto));
      h.appendChild(dentro);
    }
  }

  if (!document.querySelector("span.lectores[data-ruta]")) return;
  fetch("/_lectores.json", { credentials: "omit" })
    .then(function (r) {
      if (!r.ok) throw new Error("HTTP " + r.status);
      return r.json();
    })
    .then(function (d) {
      if (!d || typeof d !== "object") return;
      datos = d;
      rellenar();
      // las tarjetas que llegan con el scroll continuo
      if (window.MutationObserver) {
        var main = document.querySelector("main") || document.body;
        new MutationObserver(rellenar).observe(main, { childList: true, subtree: true });
      }
    })
    .catch(function () {});
})();
