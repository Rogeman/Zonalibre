// Prueba de trabajo de los formularios con antispam (comentarios, registro, recuperar; ver src/antispam.rs):
// busca n tal que sha256(token + ":" + n) empiece por `bits` bits a cero.
// Se calcula en cuanto se abre la página, mientras la persona escribe.
(function () {
  "use strict";
  var form = document.querySelector("form[data-bits]");
  if (!form) return;
  var bits = parseInt(form.getAttribute("data-bits"), 10) || 18;
  var token = form.elements.token.value;
  var estado = document.getElementById("estado-pow");
  var listo = false, enviar = false;

  var K = new Uint32Array([
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2]);
  var W = new Uint32Array(64);

  // primera palabra (32 bits) de sha256 de una cadena ASCII; basta para contar los ceros
  function sha256w0(s) {
    var n = s.length, bloques = ((n + 9 + 63) >> 6), i, j;
    var m = new Uint8Array(bloques * 64);
    for (i = 0; i < n; i++) m[i] = s.charCodeAt(i);
    m[n] = 0x80;
    var lb = n * 8, f = m.length;
    m[f - 4] = lb >>> 24; m[f - 3] = lb >>> 16; m[f - 2] = lb >>> 8; m[f - 1] = lb;
    var h0 = 0x6a09e667, h1 = 0xbb67ae85, h2 = 0x3c6ef372, h3 = 0xa54ff53a,
        h4 = 0x510e527f, h5 = 0x9b05688c, h6 = 0x1f83d9ab, h7 = 0x5be0cd19;
    for (var b = 0; b < bloques; b++) {
      for (j = 0; j < 16; j++) {
        var o = b * 64 + j * 4;
        W[j] = (m[o] << 24) | (m[o + 1] << 16) | (m[o + 2] << 8) | m[o + 3];
      }
      for (j = 16; j < 64; j++) {
        var x = W[j - 15], y = W[j - 2];
        var s0 = ((x >>> 7) | (x << 25)) ^ ((x >>> 18) | (x << 14)) ^ (x >>> 3);
        var s1 = ((y >>> 17) | (y << 15)) ^ ((y >>> 19) | (y << 13)) ^ (y >>> 10);
        W[j] = (W[j - 16] + s0 + W[j - 7] + s1) | 0;
      }
      var a = h0, bb = h1, c = h2, d = h3, e = h4, ff = h5, g = h6, h = h7;
      for (j = 0; j < 64; j++) {
        var S1 = ((e >>> 6) | (e << 26)) ^ ((e >>> 11) | (e << 21)) ^ ((e >>> 25) | (e << 7));
        var t1 = (h + S1 + ((e & ff) ^ (~e & g)) + K[j] + W[j]) | 0;
        var S0 = ((a >>> 2) | (a << 30)) ^ ((a >>> 13) | (a << 19)) ^ ((a >>> 22) | (a << 10));
        var t2 = (S0 + ((a & bb) ^ (a & c) ^ (bb & c))) | 0;
        h = g; g = ff; ff = e; e = (d + t1) | 0; d = c; c = bb; bb = a; a = (t1 + t2) | 0;
      }
      h0 = (h0 + a) | 0; h1 = (h1 + bb) | 0; h2 = (h2 + c) | 0; h3 = (h3 + d) | 0;
      h4 = (h4 + e) | 0; h5 = (h5 + ff) | 0; h6 = (h6 + g) | 0; h7 = (h7 + h) | 0;
    }
    return h0 >>> 0;
  }
  window.zlSha256w0 = sha256w0;

  var limite = bits >= 32 ? 0 : (0xffffffff >>> bits); // primera palabra <= limite <=> bits ceros (bits <= 32)
  var n = 0, prefijo = token + ":";
  function paso() {
    var fin = Date.now() + 40;
    while (Date.now() < fin) {
      for (var k = 0; k < 2000; k++, n++) {
        if (sha256w0(prefijo + n) <= limite) {
          form.elements.pow.value = String(n);
          listo = true;
          if (estado) estado.textContent = "";
          if (enviar) form.submit();
          return;
        }
      }
    }
    setTimeout(paso, 0);
  }
  setTimeout(paso, 0);

  // nombre, email y web de la última vez (solo en este navegador; lo mismo hace el formulario
  // dentro de las páginas de los blogs, templates/blog/comentar.js)
  var comentar = form.id === "form-comentar";
  if (comentar) {
    try {
      var r = JSON.parse(localStorage.getItem("zl-comentarista")) || {};
      ["nombre", "email", "web"].forEach(function (k) { if (!form.elements[k].value && typeof r[k] === "string") form.elements[k].value = r[k]; });
    } catch (e) {}
  }

  form.addEventListener("submit", function (ev) {
    var comentar = form.id === "form-comentar";
  if (comentar) {
      try { localStorage.setItem("zl-comentarista", JSON.stringify({ nombre: form.elements.nombre.value, email: form.elements.email.value, web: form.elements.web.value })); } catch (e) {}
    }
    if (listo) return;
    ev.preventDefault();
    enviar = true;
    var boton = form.querySelector("button");
    if (boton) boton.disabled = true;
    if (estado) estado.textContent = "Preparando el envío…";
  });
})();
