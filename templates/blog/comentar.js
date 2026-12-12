// Comentar dentro de la propia entrada. Va en el mismo fichero que editar.js (ver
// src/web/editar.rs y src/web/comments.rs). La página trae el enlace «Escribe un comentario» al
// formulario del panel (/comentar/<id>); con JavaScript, al pulsarlo se abre aquí debajo el mismo
// formulario (Nombre, Email, Web, Comentario) y se envía al panel sin salir del blog, con el mismo
// antispam: token firmado (GET /comentar/<id>/token) y prueba de trabajo calculada mientras se escribe.
// Sin JavaScript, o si el panel no contesta, el enlace lleva a la página del panel como siempre.
(function () {
  "use strict";
  var yo = document.currentScript;
  if (!yo || !window.fetch || !window.URL || !window.URLSearchParams || !document.querySelector) return;
  var panel;
  try { panel = new URL(yo.src).origin; } catch (e) { return; }

  // prueba de trabajo: la misma que templates/panel/comentar.js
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

  var GUARDADO = "zl-comentarista"; // nombre, email y web de la última vez (solo en este navegador)
  function recordado() {
    try { return JSON.parse(localStorage.getItem(GUARDADO)) || {}; } catch (e) { return {}; }
  }
  function recordar(f) {
    try { localStorage.setItem(GUARDADO, JSON.stringify({ nombre: f.nombre.value, email: f.email.value, web: f.web.value })); } catch (e) {}
  }

  var estilo = false;
  function poner_estilo() {
    if (estilo) return;
    estilo = true;
    // especificidad cero (:where): manda el CSS del tema (.form-comentario) si lo tiene
    var s = document.createElement("style");
    s.textContent =
      ":where(.zl-form-comentario input,.zl-form-comentario textarea){box-sizing:border-box;width:100%;max-width:40em;padding:8px;font:inherit;border:1px solid rgba(127,127,127,.5);border-radius:4px;background:transparent;color:inherit}" +
      ":where(.zl-form-comentario button){font:inherit;padding:8px 18px;cursor:pointer}" +
      ":where(.zl-form-comentario label){display:block}" +
      ".zl-form-comentario .zl-error{color:#d33}" +
      ".zl-form-comentario button[disabled]{opacity:.6;cursor:wait}" +
      ":where(.zl-comentario-nuevo){animation:zl-nuevo 2.5s ease-out}" +
      "@keyframes zl-nuevo{from{background:rgba(255,210,0,.25)}to{background:transparent}}";
    document.head.appendChild(s);
  }

  var HTML =
    '<p><label>Nombre<br><input name="nombre" type="text" required maxlength="60" autocomplete="name"></label></p>' +
    '<p><label>Email <small>(no se publica)</small><br><input name="email" type="email" maxlength="120" autocomplete="email"></label></p>' +
    '<p><label>Web <small>(opcional)</small><br><input name="web" type="text" inputmode="url" autocomplete="url" autocapitalize="off" spellcheck="false" maxlength="200"></label></p>' +
    '<p aria-hidden="true" style="position:absolute;left:-9999px"><label>No rellenes esto<input name="sitio" tabindex="-1" autocomplete="off"></label></p>' +
    '<p><label>Comentario<br><textarea name="texto" rows="6" required maxlength="5000"></textarea></label></p>' +
    '<p><button type="submit">Enviar comentario</button> <span class="zl-estado" role="status"></span></p>' +
    '<p class="aviso zl-aviso"><small></small></p>';

  // enlace al formulario del panel -> id de la entrada
  function id_de(a) {
    if (!a || !a.href) return null;
    var u;
    try { u = new URL(a.href, location.href); } catch (e) { return null; }
    if (u.origin !== panel) return null;
    var m = /^\/comentar\/([0-9]{1,12})$/.exec(u.pathname);
    return m ? m[1] : null;
  }

  document.addEventListener("click", function (ev) {
    if (ev.defaultPrevented || ev.button !== 0 || ev.metaKey || ev.ctrlKey || ev.shiftKey || ev.altKey) return;
    var a = ev.target && ev.target.closest ? ev.target.closest("a[href]") : null;
    var id = id_de(a);
    if (!id) return;
    ev.preventDefault();
    abrir(a, id);
  });

  function abrir(enlace, id) {
    if (enlace.zlForm) { enlace.zlForm.elements.nombre.focus(); return; }
    poner_estilo();
    var hueco = enlace.parentNode && enlace.parentNode.tagName === "P" ? enlace.parentNode : enlace;
    // el «¡Gracias!» de un comentario anterior
    var antes = hueco.previousElementSibling;
    if (antes && antes.className === "aviso zl-aviso") antes.parentNode.removeChild(antes);
    var form = document.createElement("form");
    form.className = "form-comentario zl-form-comentario";
    form.setAttribute("action", enlace.href);
    form.setAttribute("method", "post");
    form.innerHTML = HTML;
    var r = recordado();
    ["nombre", "email", "web"].forEach(function (k) { if (typeof r[k] === "string") form.elements[k].value = r[k]; });
    var estado = form.querySelector(".zl-estado");
    var boton = form.querySelector("button");
    var aviso = form.querySelector(".zl-aviso small");

    // token, prueba de trabajo y si hay que enviar en cuanto esté
    var t = { token: null, pow: null, desde: 0, espera: 5, bits: 18, ronda: 0, enviar: false };

    function decir(texto, error) {
      estado.textContent = texto || "";
      estado.className = "zl-estado" + (error ? " zl-error" : "");
    }

    function calcular(token) {
      t.token = token; t.pow = null; t.desde = Date.now();
      var ronda = ++t.ronda, n = 0, prefijo = token + ":";
      var limite = t.bits >= 32 ? 0 : (0xffffffff >>> t.bits);
      (function paso() {
        if (ronda !== t.ronda) return;
        var fin = Date.now() + 40;
        while (Date.now() < fin) {
          for (var k = 0; k < 2000; k++, n++) {
            if (sha256w0(prefijo + n) <= limite) {
              t.pow = String(n);
              if (t.enviar) enviar();
              return;
            }
          }
        }
        setTimeout(paso, 0);
      })();
    }

    function cerrar(mensaje) {
      t.ronda++;
      var p = document.createElement("p");
      p.className = "aviso zl-aviso";
      p.textContent = mensaje;
      form.parentNode.removeChild(form);
      hueco.parentNode.insertBefore(p, hueco);
      enlace.zlForm = null;
      hueco.style.display = "";
      return p;
    }

    function enviar() {
      if (!t.token || !t.pow) { t.enviar = true; return; }
      var falta = t.espera * 1000 + 300 - (Date.now() - t.desde);
      if (falta > 0) { t.enviar = true; setTimeout(enviar, falta); return; }
      if (!t.enviar) return;
      t.enviar = false;
      var e = form.elements;
      var datos = new URLSearchParams();
      ["nombre", "email", "web", "texto", "sitio"].forEach(function (k) { datos.append(k, e[k].value); });
      datos.append("token", t.token);
      datos.append("pow", t.pow);
      datos.append("ajax", "1");
      decir("Enviando…");
      fetch(panel + "/comentar/" + id, { method: "POST", body: datos, credentials: "omit", cache: "no-store" })
        .then(function (res) { return res.json(); })
        .then(function (j) {
          if (j.estado === "publicado" && j.comentario) {
            publicado(j.comentario);
            cerrar("¡Gracias! Tu comentario ya está publicado.");
          } else if (j.estado === "pendiente") {
            cerrar(j.mensaje || "¡Gracias! Tu comentario se publicará cuando lo revise el autor del blog.");
          } else if (j.cerrados) {
            cerrar(j.error);
          } else {
            boton.disabled = false;
            decir(j.error || "No se ha podido enviar. Vuelve a intentarlo.", true);
            if (j.token) calcular(j.token);
          }
        })
        .catch(function () {
          boton.disabled = false;
          decir("No se ha podido enviar. Vuelve a intentarlo.", true);
        });
    }

    // el comentario nuevo en la página, como lo pinta post.html (la página del blog ya se ha rehecho)
    function publicado(c) {
      var div = document.createElement("div");
      div.className = "comentario zl-comentario-nuevo";
      div.id = "c" + c.id;
      var autor = document.createElement("p");
      autor.className = "comentario-autor";
      var nombre = document.createElement(c.url ? "a" : "span");
      nombre.textContent = c.nombre;
      if (c.url) { nombre.href = c.url; nombre.rel = "nofollow ugc noopener"; }
      var fecha = document.createElement("span");
      fecha.className = "fecha";
      fecha.textContent = c.fecha;
      autor.appendChild(nombre);
      autor.appendChild(document.createTextNode(" "));
      autor.appendChild(fecha);
      var cuerpo = document.createElement("div");
      cuerpo.className = "comentario-cuerpo";
      cuerpo.innerHTML = c.html; // escapado en el panel (render::comment_html)
      div.appendChild(autor);
      div.appendChild(cuerpo);
      hueco.parentNode.insertBefore(div, hueco);
      // «N comentarios» del título de la sección
      var sec = hueco.closest ? hueco.closest("section, #comments, .zl-comentarios") : null;
      var h = sec && sec.querySelector("h2, h3");
      var m = h && /^\s*(\d+) comentarios?\s*$/.exec(h.textContent);
      if (m) { var n = +m[1] + 1; h.textContent = n + (n === 1 ? " comentario" : " comentarios"); }
      if (div.scrollIntoView) div.scrollIntoView({ block: "nearest", behavior: "smooth" });
    }

    form.addEventListener("submit", function (ev) {
      ev.preventDefault();
      if (form.reportValidity && !form.reportValidity()) return;
      if (!form.elements.nombre.value.trim() || !form.elements.texto.value.trim()) {
        decir("Hacen falta un nombre y un comentario.", true);
        return;
      }
      recordar(form.elements);
      boton.disabled = true;
      t.enviar = true;
      if (!t.token || !t.pow) decir("Preparando el envío…");
      enviar();
    });

    hueco.parentNode.insertBefore(form, hueco.nextSibling);
    hueco.style.display = "none";
    enlace.zlForm = form;
    form.elements[form.elements.nombre.value ? "texto" : "nombre"].focus();

    fetch(panel + "/comentar/" + id + "/token", { credentials: "omit", cache: "no-store" })
      .then(function (res) { return res.json(); })
      .then(function (j) {
        if (j.cerrados) { cerrar(j.error); return; }
        if (!j.token) throw new Error(j.error || "sin token");
        if (j.bits) t.bits = j.bits;
        if (j.espera) t.espera = j.espera;
        if (j.aviso) aviso.textContent = j.aviso + " No guardamos tu IP.";
        calcular(j.token);
      })
      .catch(function () {
        // el panel no contesta aquí (otra dirección, sin CORS...): a su página, como sin JavaScript
        if (!form.elements.texto.value) location.href = enlace.href;
        else decir("No se ha podido preparar el formulario. Copia tu comentario y vuelve a cargar la página.", true);
      });
  }
})();
