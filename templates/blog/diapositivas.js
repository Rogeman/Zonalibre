// Pase de diapositivas de las entradas: el <div data-zl-diapositivas> que pone zonalibre con
// [diapositivas] ... [/diapositivas] (ver src/render.rs, diapositivas). Va en el mismo fichero que
// editar.js. Enseña sus bloques de uno en uno con «‹ Anterior · 2 / 6 · Siguiente ›»; también con
// las flechas del teclado, deslizando el dedo o tocando la imagen. Sin JavaScript se ven todos.
// Las entradas que añade el scroll continuo se preparan al llegar (MutationObserver).
(function () {
  "use strict";
  if (!document.querySelectorAll || !document.createElement) return;
  var BOTON = "font:inherit;cursor:pointer;padding:.35em .9em;border:1px solid rgba(128,128,128,.5);border-radius:6px;background:transparent;color:inherit";

  function preparar(caja) {
    if (caja.zlPase) return;
    var hojas = [], i;
    for (i = 0; i < caja.children.length; i++) hojas.push(caja.children[i]);
    if (hojas.length < 2) return;
    caja.zlPase = true;
    var actual = 0;
    var nav = document.createElement("div");
    nav.setAttribute("style", "display:flex;align-items:center;justify-content:center;gap:.8em;margin-top:.5em;user-select:none");
    var atras = document.createElement("button"), alante = document.createElement("button");
    var cuenta = document.createElement("span");
    atras.type = alante.type = "button";
    atras.textContent = "‹ Anterior";
    alante.textContent = "Siguiente ›";
    atras.setAttribute("style", BOTON);
    alante.setAttribute("style", BOTON);
    cuenta.setAttribute("aria-live", "polite");
    cuenta.setAttribute("style", "min-width:4em;text-align:center;font-variant-numeric:tabular-nums");
    nav.appendChild(atras); nav.appendChild(cuenta); nav.appendChild(alante);
    caja.appendChild(nav);
    caja.setAttribute("tabindex", "0");
    caja.setAttribute("role", "region");
    caja.setAttribute("aria-roledescription", "pase de diapositivas");
    caja.style.outline = "none";

    function ir(n) {
      actual = Math.max(0, Math.min(hojas.length - 1, n));
      for (var j = 0; j < hojas.length; j++) hojas[j].style.display = j === actual ? "" : "none"; // no hidden: el CSS del tema puede ganarle
      cuenta.textContent = (actual + 1) + " / " + hojas.length;
      atras.disabled = actual === 0;
      alante.disabled = actual === hojas.length - 1;
      atras.style.opacity = atras.disabled ? ".4" : "1";
      alante.style.opacity = alante.disabled ? ".4" : "1";
    }
    atras.addEventListener("click", function () { ir(actual - 1); });
    alante.addEventListener("click", function () { ir(actual + 1); });
    caja.addEventListener("keydown", function (e) {
      if (e.key === "ArrowLeft") { ir(actual - 1); e.preventDefault(); }
      else if (e.key === "ArrowRight") { ir(actual + 1); e.preventDefault(); }
    });
    // tocar la imagen pasa a la siguiente (salvo si es un enlace)
    caja.addEventListener("click", function (e) {
      if (e.target.tagName === "IMG" && !e.target.closest("a")) ir(actual + 1 < hojas.length ? actual + 1 : 0);
    });
    var x0 = null;
    caja.addEventListener("touchstart", function (e) { x0 = e.touches.length === 1 ? e.touches[0].clientX : null; }, { passive: true });
    caja.addEventListener("touchend", function (e) {
      if (x0 === null) return;
      var dx = e.changedTouches[0].clientX - x0;
      x0 = null;
      if (Math.abs(dx) > 40) ir(actual + (dx < 0 ? 1 : -1));
    });
    ir(0);
  }
  function todas(raiz) {
    var cajas = (raiz || document).querySelectorAll("[data-zl-diapositivas]");
    for (var i = 0; i < cajas.length; i++) preparar(cajas[i]);
  }
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", function () { todas(); });
  else todas();
  if (window.MutationObserver) {
    new MutationObserver(function (cambios) {
      for (var i = 0; i < cambios.length; i++)
        for (var j = 0; j < cambios[i].addedNodes.length; j++) {
          var n = cambios[i].addedNodes[j];
          if (n.nodeType === 1) { if (n.matches && n.matches("[data-zl-diapositivas]")) preparar(n); else todas(n); }
        }
    }).observe(document.documentElement, { childList: true, subtree: true });
  }
})();
