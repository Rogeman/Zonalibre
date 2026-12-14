// Calculadora de SHA-256 de las entradas: la marca [calculadora-sha256] del texto (ver
// src/render.rs, calculadoras). Va en el mismo fichero que editar.js. Con crypto.subtle, en el
// navegador: lo que se escribe no se envía a ningún sitio. Escucha en el documento, así también
// funciona en las entradas que añade el scroll continuo.
(function () {
  "use strict";
  if (!window.crypto || !crypto.subtle || !window.TextEncoder || !document.addEventListener) return;
  function hex(buf) {
    var b = new Uint8Array(buf), s = "", i;
    for (i = 0; i < b.length; i++) s += (b[i] < 16 ? "0" : "") + b[i].toString(16);
    return s;
  }
  function calcular(caja) {
    var input = caja.querySelector("input"), salida = caja.querySelector("[data-hash]");
    var copiar = caja.querySelector("[data-copiar]");
    if (!input || !salida) return;
    var texto = input.value, pedido = (caja.zlPedido = (caja.zlPedido || 0) + 1);
    if (!texto) {
      salida.textContent = "Escribe arriba y aquí saldrá el hash.";
      if (copiar) copiar.hidden = true;
      return;
    }
    crypto.subtle.digest("SHA-256", new TextEncoder().encode(texto)).then(function (h) {
      if (pedido !== caja.zlPedido) return; // ya se ha escrito otra cosa
      salida.textContent = hex(h);
      if (copiar) { copiar.hidden = false; copiar.textContent = "Copiar hash"; }
    });
  }
  document.addEventListener("input", function (e) {
    var caja = e.target && e.target.closest && e.target.closest("[data-zl-sha256]");
    if (caja) calcular(caja);
  });
  document.addEventListener("click", function (e) {
    var b = e.target && e.target.closest && e.target.closest("[data-zl-sha256] [data-copiar]");
    if (!b) return;
    var salida = b.closest("[data-zl-sha256]").querySelector("[data-hash]");
    if (!navigator.clipboard) return;
    navigator.clipboard.writeText(salida.textContent).then(function () { b.textContent = "Copiado ✓"; });
  });
  // por si el navegador ha rellenado el campo al volver a la página
  function inicio() {
    var cajas = document.querySelectorAll("[data-zl-sha256]"), i;
    for (i = 0; i < cajas.length; i++) if (cajas[i].querySelector("input").value) calcular(cajas[i]);
  }
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", inicio);
  else inicio();
})();
