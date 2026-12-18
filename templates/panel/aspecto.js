// Editor visual del aspecto: vista previa en vivo del blog mientras se cambian los ajustes.
// Cada cambio pide al panel una vista previa (sin guardar nada) y la carga en uno de los dos iframes;
// cuando termina de cargar se cambia por el otro, así no parpadea y se conserva el desplazamiento.
// Historial al día sin recargar a mano: cuando se publica un aspecto (o se vuelve a una versión) en
// una pestaña, las demás pestañas con el historial de ese blog se recargan solas; y si el navegador
// enseña el historial de su caché al ir «atrás», se pide de nuevo.
(function () {
  "use strict";
  var m = /^\/b\/([^/]+)\//.exec(location.pathname);
  if (!m) return;
  var clave = "zl-aspecto-cambiado-" + m[1];
  var ok = new URLSearchParams(location.search).get("ok");
  if (ok === "guardado" || ok === "vuelta") {
    try { localStorage.setItem(clave, String(Date.now())); } catch (e) {}
  }
  if (!document.querySelector(".historial")) return;
  window.addEventListener("storage", function (e) { if (e.key === clave) location.reload(); });
  window.addEventListener("pageshow", function (e) { if (e.persisted) location.reload(); });
})();

(function () {
  "use strict";
  var form = document.getElementById("aspecto");
  if (!form) return;
  var frames = form.querySelectorAll(".marco iframe");
  var estado = document.getElementById("estado-vista");
  var activo = 0, temporizador = null, pidiendo = false, otra = false, cambiado = false;

  function campo(n) { return form.elements[n]; }

  function pedir() {
    if (pidiendo) { otra = true; return; }
    pidiendo = true;
    estado.textContent = "Actualizando…";
    fetch(form.getAttribute("data-vista"), {
      method: "POST",
      body: new URLSearchParams(new FormData(form)),
      credentials: "same-origin",
      headers: { "Accept": "application/json" }
    })
      .then(function (r) { if (!r.ok) throw new Error(r.status); return r.json(); })
      .then(function (j) { cargar(j.url); })
      .catch(function () { estado.textContent = "No se pudo actualizar la vista previa."; })
      .then(function () {
        pidiendo = false;
        if (otra) { otra = false; pedir(); }
      });
  }

  // la vista previa se desliza en .desliza: cada iframe mide lo que su página (así se puede hacer
  // scroll también en el iPhone) y al cambiar de iframe el desplazamiento se queda donde estaba
  var desliza = form.querySelector(".desliza"), marco = form.querySelector(".marco");
  var observador = window.ResizeObserver ? new ResizeObserver(function () { medir(frames[activo]); }) : null;
  function medir(f) {
    try {
      var d = f.contentDocument;
      if (!d || !d.body) return;
      var h = Math.max(d.body.scrollHeight, d.documentElement.offsetHeight);
      f.style.height = Math.min(Math.max(h, desliza.clientHeight), 60000) + "px";
    } catch (e) {}
    finDesliza();
  }
  function finDesliza() {
    marco.classList.toggle("al-final", desliza.scrollTop + desliza.clientHeight >= desliza.scrollHeight - 4);
  }
  desliza.addEventListener("scroll", finDesliza, { passive: true });
  window.addEventListener("resize", function () { medir(frames[activo]); });

  function cargar(url) {
    var viejo = frames[activo], nuevo = frames[1 - activo];
    // que mida su página desde el alto de la caja (si no, una página más corta no encogería)
    nuevo.style.height = desliza.clientHeight + "px";
    nuevo.onload = function () {
      nuevo.onload = null;
      medir(nuevo);
      nuevo.classList.add("visible"); nuevo.removeAttribute("aria-hidden");
      viejo.classList.remove("visible"); viejo.setAttribute("aria-hidden", "true");
      viejo.style.height = "";
      activo = 1 - activo;
      if (observador) {
        observador.disconnect();
        try { observador.observe(nuevo.contentDocument.body); } catch (e) {}
      }
      // las imágenes cambian el alto al ir llegando
      try {
        nuevo.contentDocument.querySelectorAll("img").forEach(function (i) {
          i.loading = "eager";
          if (!i.complete) i.addEventListener("load", function () { medir(nuevo); });
        });
      } catch (e) {}
      if (!pidiendo) estado.textContent = "";
    };
    nuevo.src = url;
  }

  // ampliar la vista previa a toda la pantalla (en el móvil se ve mucho mejor); Esc la cierra
  var ampliar = document.getElementById("ampliar"), vista = form.querySelector(".vista");
  function ponerAmpliada(si) {
    vista.classList.toggle("ampliada", si);
    document.body.classList.toggle("con-vista-ampliada", si);
    ampliar.textContent = si ? "Cerrar" : "Ampliar";
    ampliar.setAttribute("aria-pressed", si ? "true" : "false");
    medir(frames[activo]);
  }
  ampliar.addEventListener("click", function () { ponerAmpliada(!vista.classList.contains("ampliada")); });
  document.addEventListener("keydown", function (e) { if (e.key === "Escape" && vista.classList.contains("ampliada")) ponerAmpliada(false); });

  function refrescar() {
    clearTimeout(temporizador);
    temporizador = setTimeout(pedir, 300);
  }

  // números de los deslizadores
  function numeros() {
    form.querySelectorAll("input[type=range]").forEach(function (r) {
      var o = form.querySelector("output[for=" + r.id + "]");
      if (o) o.textContent = r.value + (r.getAttribute("data-unidad") || "");
    });
  }

  // lo que solo cambia cómo se mira la vista previa, no el aspecto
  function soloVista(e) { return e.target.name === "pantalla" || e.target.name === "ver_oscuro"; }
  form.addEventListener("input", function (e) {
    if (e.target.name === "pantalla" || e.target.id === "subir-cabecera") return;
    if (!soloVista(e)) cambiado = true;
    numeros(); refrescar();
  });
  form.addEventListener("change", function (e) {
    if (e.target.name === "pantalla" || e.target.id === "subir-cabecera") return;
    if (!soloVista(e)) cambiado = true;
    refrescar();
  });

  function ponerColores(d) {
    ["fondo", "texto", "titulo", "acento"].forEach(function (k) { campo(k).value = d.getAttribute("data-" + k); });
  }

  function marcar(nombre, valor) {
    var r = form.querySelector("input[name=" + nombre + "][value='" + valor + "']");
    if (r) r.checked = true;
  }

  // el modo oscuro solo en los temas que tienen colores oscuros
  function modoOscuro() {
    var t = form.querySelector("input[name=tema]:checked");
    var tiene = t && t.getAttribute("data-tiene-oscuro") === "true";
    var c = document.getElementById("oscuro");
    c.disabled = !tiene;
    c.parentNode.classList.toggle("apagado", !tiene);
    document.getElementById("ayuda-oscuro").textContent = tiene
      ? "Si el lector tiene el móvil o el ordenador en modo oscuro, el blog se ve con los colores oscuros del tema. Pruébalo con el botón «Oscuro» de la vista previa."
      : "Este tema ya es oscuro.";
  }

  // al cambiar de tema se carga cómo está pensado: colores, letra y disposición (luego se puede cambiar todo)
  form.querySelectorAll("input[name=tema]").forEach(function (r) {
    r.addEventListener("change", function () {
      ponerColores(r);
      campo("fuente").value = r.getAttribute("data-fuente");
      campo("fuente_titulos").value = "";
      marcar("lateral", r.getAttribute("data-lateral"));
      marcar("listado", r.getAttribute("data-listado"));
      campo("cabecera_centrada").checked = r.getAttribute("data-centrada") === "true";
      campo("ancho").value = r.getAttribute("data-ancho");
      campo("tamano").value = r.getAttribute("data-tamano");
      document.getElementById("oscuro").checked = r.getAttribute("data-oscuro") === "true";
      modoOscuro();
      numeros();
    });
  });
  modoOscuro();

  form.querySelectorAll(".paleta").forEach(function (b) {
    b.addEventListener("click", function () { ponerColores(b); cambiado = true; refrescar(); });
  });

  document.getElementById("colores-tema").addEventListener("click", function () {
    var t = form.querySelector("input[name=tema]:checked");
    if (t) { ponerColores(t); cambiado = true; refrescar(); }
  });

  // portada o una entrada
  form.querySelectorAll("button.pagina").forEach(function (b) {
    b.addEventListener("click", function () {
      form.querySelectorAll("button.pagina").forEach(function (x) { x.classList.toggle("activa", x === b); });
      document.getElementById("pagina").value = b.getAttribute("data-pagina");
      pedir();
    });
  });

  // que la imagen de cabecera elegida se vea aunque esté abajo en la rejilla (tiene scroll propio)
  var rejilla = document.getElementById("imagenes-cabecera");
  var elegida = rejilla && rejilla.querySelector("input:checked");
  if (elegida && elegida.value) {
    var op = elegida.parentNode;
    if (op.offsetTop > rejilla.clientHeight) rejilla.scrollTop = op.offsetTop - 8;
  }

  var estilos = document.getElementById("estilos-cabecera");
  var estiloElegido = estilos && estilos.querySelector("input:checked");
  if (estiloElegido && estiloElegido.value) {
    var opE = estiloElegido.parentNode;
    if (opE.offsetTop > estilos.clientHeight) estilos.scrollTop = opE.offsetTop - 8;
  }

  // subir una imagen para la cabecera
  var subir = document.getElementById("subir-cabecera");
  var estadoSubida = document.getElementById("estado-subida");
  subir.addEventListener("change", function () {
    var f = subir.files[0];
    if (!f) return;
    var fd = new FormData();
    fd.append("csrf", campo("csrf").value);
    fd.append("archivo", f);
    estadoSubida.textContent = "Subiendo " + f.name + "…";
    fetch("/b/" + encodeURIComponent(form.getAttribute("data-blog")) + "/imagenes", { method: "POST", body: fd, credentials: "same-origin" })
      .then(function (r) {
        if (r.ok) return r.json();
        return r.text().then(function (t) {
          var m = /<p>([^<]+)<\/p>/.exec(t);
          throw new Error(m ? m[1] : "No se pudo subir la imagen (" + r.status + ").");
        });
      })
      .then(function (j) {
        var base = form.getAttribute("data-blog-url") + "/";
        var ruta = j.url.indexOf(base) === 0 ? j.url.slice(base.length) : j.url;
        var l = document.createElement("label");
        l.className = "imagen-op";
        var i = document.createElement("input");
        i.type = "radio"; i.name = "cabecera_imagen"; i.value = ruta; i.checked = true;
        var img = document.createElement("img");
        img.src = j.url; img.alt = "";
        l.appendChild(i); l.appendChild(img);
        var lista = document.getElementById("imagenes-cabecera");
        lista.insertBefore(l, lista.children[1] || null);
        // también se puede elegir como icono de la pestaña (sin marcarla)
        var iconos = document.getElementById("imagenes-favicon");
        if (iconos) {
          var l2 = l.cloneNode(true);
          var i2 = l2.querySelector("input");
          i2.name = "favicon"; i2.checked = false;
          iconos.insertBefore(l2, iconos.children[1] || null);
        }
        estadoSubida.textContent = "Imagen subida.";
        subir.value = "";
        cambiado = true; refrescar();
      })
      .catch(function (e) { estadoSubida.textContent = e.message; });
  });

  // no perder cambios sin publicar
  form.addEventListener("submit", function () { cambiado = false; });
  window.addEventListener("beforeunload", function (e) {
    if (cambiado) { e.preventDefault(); e.returnValue = ""; }
  });

  numeros();
  pedir();
})();
