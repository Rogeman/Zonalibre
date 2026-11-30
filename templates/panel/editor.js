// Editor del panel. Sin dependencias: contenteditable + execCommand.
// El HTML que sale de aquí no es de fiar: el servidor lo sanea siempre antes de publicar.
(function () {
  "use strict";

  // Confirmación en formularios peligrosos (borrar entrada, blog...)
  document.querySelectorAll("form[data-confirmar]").forEach(function (f) {
    f.addEventListener("submit", function (e) {
      if (!confirm(f.getAttribute("data-confirmar"))) e.preventDefault();
    });
  });

  // Formularios que se envían solos al cambiar (la casilla «Ocultar robots» del monitor).
  // Sin JavaScript llevan su botón en <noscript>. Nada de onchange en línea: la CSP lo bloquea.
  document.querySelectorAll("form[data-auto]").forEach(function (f) {
    f.addEventListener("change", function () { f.submit(); });
  });

  document.querySelectorAll("button[data-confirmar]").forEach(function (b) {
    b.addEventListener("click", function (e) {
      if (!confirm(b.getAttribute("data-confirmar"))) e.preventDefault();
    });
  });

  // Sube una imagen al blog y devuelve (por callback) su URL pública.
  function subir(file, blog, csrf, estado, ok) {
    var fd = new FormData();
    fd.append("csrf", csrf);
    fd.append("archivo", file);
    if (estado) estado.textContent = "Subiendo " + file.name + "…";
    fetch("/b/" + encodeURIComponent(blog) + "/imagenes", { method: "POST", body: fd, credentials: "same-origin" })
      .then(function (r) {
        if (r.ok) return r.json();
        return r.text().then(function (t) {
          var m = /<p>([^<]+)<\/p>/.exec(t);
          throw new Error(m ? m[1] : "No se pudo subir la imagen (" + r.status + ").");
        });
      })
      .then(function (j) { if (estado) estado.textContent = ""; ok(j.url); })
      .catch(function (e) { if (estado) estado.textContent = e.message; else alert(e.message); });
  }

  // Página de imágenes: subir varias y recargar
  var zonaSubida = document.getElementById("subida");
  if (zonaSubida) {
    var input = document.getElementById("archivo");
    var est = document.getElementById("estado-subida");
    input.addEventListener("change", function () {
      var files = Array.prototype.slice.call(input.files);
      var pendientes = files.length;
      files.forEach(function (f) {
        subir(f, zonaSubida.dataset.blog, zonaSubida.dataset.csrf, est, function () {
          if (--pendientes === 0) location.reload();
        });
      });
    });
  }
  document.querySelectorAll(".copiar").forEach(function (i) {
    i.addEventListener("click", function () {
      i.select();
      if (navigator.clipboard) navigator.clipboard.writeText(i.value);
    });
  });

  var form = document.getElementById("form-post");
  if (!form) return;
  var blogName = form.dataset.blog, csrfToken = form.dataset.csrf;
  var archivoEditor = document.getElementById("archivo-editor");
  var estadoSubida = document.getElementById("estado-subida");
  var destinoSubida = "visual";
  var rangoGuardado = null;

  function guardarSeleccion() {
    var sel = window.getSelection();
    if (sel.rangeCount && visual.contains(sel.anchorNode)) rangoGuardado = sel.getRangeAt(0).cloneRange();
  }
  function insertarImagen(url) {
    if (destinoSubida === "md") {
      var pos = md.selectionStart || md.value.length;
      var txt = "![](" + url + ")";
      md.value = md.value.slice(0, pos) + txt + md.value.slice(pos);
      md.focus();
      md.selectionStart = md.selectionEnd = pos + txt.length;
    } else {
      visual.focus();
      if (rangoGuardado) {
        var sel = window.getSelection();
        sel.removeAllRanges();
        sel.addRange(rangoGuardado);
      }
      document.execCommand("insertImage", false, url);
    }
    sucio = true;
  }
  archivoEditor.addEventListener("change", function () {
    Array.prototype.forEach.call(archivoEditor.files, function (f) {
      subir(f, blogName, csrfToken, estadoSubida, insertarImagen);
    });
    archivoEditor.value = "";
  });
  var subirMd = form.querySelector('[data-accion="subir-md"]');
  if (subirMd) subirMd.addEventListener("click", function () { destinoSubida = "md"; archivoEditor.click(); });
  var visual = document.getElementById("visual");
  var md = document.getElementById("texto-md");
  var oculto = document.getElementById("texto");
  var zonaVisual = document.getElementById("zona-visual");
  var zonaMd = document.getElementById("zona-md");

  function formato() {
    var r = form.querySelector('input[name="formato"]:checked');
    return r ? r.value : "html";
  }

  form.querySelectorAll('input[name="formato"]').forEach(function (r) {
    r.addEventListener("change", function () {
      if (formato() === "markdown") {
        // pasar el HTML del editor visual al textarea (Markdown admite HTML)
        if (!md.value.trim()) md.value = visual.innerHTML.trim();
        zonaVisual.classList.add("oculto");
        zonaMd.classList.remove("oculto");
      } else {
        if (!visual.innerHTML.trim() && md.value.trim()) {
          alert("El texto en Markdown se convertirá al guardar. Si quieres verlo en el editor visual, guarda primero.");
        }
        zonaMd.classList.add("oculto");
        zonaVisual.classList.remove("oculto");
      }
    });
  });

  document.querySelectorAll(".herramientas button").forEach(function (b) {
    b.addEventListener("mousedown", function (e) { e.preventDefault(); }); // no perder la selección
    b.addEventListener("click", function () {
      visual.focus();
      var cmd = b.getAttribute("data-cmd");
      var block = b.getAttribute("data-block");
      var accion = b.getAttribute("data-accion");
      if (cmd) document.execCommand(cmd, false, null);
      if (block) document.execCommand("formatBlock", false, block);
      if (accion === "enlace") {
        var url = prompt("Dirección del enlace (https://…)");
        if (url && /^(https?:|mailto:)/i.test(url)) document.execCommand("createLink", false, url);
      }
      if (accion === "subir") {
        guardarSeleccion();
        destinoSubida = "visual";
        archivoEditor.click();
        return;
      }
      if (accion === "mas") {
        // una sola marca: si ya había una, se mueve aquí
        visual.querySelectorAll("hr#seguir-leyendo").forEach(function (h) { h.remove(); });
        document.execCommand("insertHTML", false, '<hr id="seguir-leyendo">');
        sucio = true;
      }
      if (accion === "imagen") {
        var src = prompt("Dirección de la imagen (https://…)");
        if (src && /^https?:/i.test(src)) document.execCommand("insertImage", false, src);
      }
    });
  });

  // Pegar como texto limpio para no arrastrar estilos de Word o de otras webs
  function imagenesDe(dt) {
    return dt ? Array.prototype.filter.call(dt.files || [], function (f) { return /^image\//.test(f.type); }) : [];
  }
  visual.addEventListener("drop", function (e) {
    var imgs = imagenesDe(e.dataTransfer);
    if (!imgs.length) return;
    e.preventDefault();
    guardarSeleccion();
    destinoSubida = "visual";
    imgs.forEach(function (f) { subir(f, blogName, csrfToken, estadoSubida, insertarImagen); });
  });
  visual.addEventListener("paste", function (e) {
    if (!e.clipboardData) return;
    e.preventDefault();
    var imgs = imagenesDe(e.clipboardData);
    if (imgs.length) {
      guardarSeleccion();
      destinoSubida = "visual";
      imgs.forEach(function (f) { subir(f, blogName, csrfToken, estadoSubida, insertarImagen); });
      return;
    }
    var t = e.clipboardData.getData("text/plain");
    document.execCommand("insertText", false, t);
  });

  form.addEventListener("submit", function () {
    oculto.value = formato() === "markdown" ? md.value : visual.innerHTML;
  });

  // Avisar si se sale con cambios sin guardar
  var sucio = false;
  [visual, md, document.getElementById("titulo")].forEach(function (el) {
    el.addEventListener("input", function () { sucio = true; });
  });
  form.addEventListener("submit", function () { sucio = false; });
  window.addEventListener("beforeunload", function (e) {
    if (sucio) { e.preventDefault(); e.returnValue = ""; }
  });
  // categorías: un clic en una del blog la añade (o la quita) del campo
  var campoCat = document.getElementById("categorias");
  document.querySelectorAll(".chip-categoria").forEach(function (b) {
    b.addEventListener("click", function () {
      var nombre = b.getAttribute("data-categoria");
      var lista = campoCat.value.split(",").map(function (x) { return x.trim(); }).filter(function (x) { return x; });
      var i = lista.map(function (x) { return x.toLowerCase(); }).indexOf(nombre.toLowerCase());
      if (i >= 0) lista.splice(i, 1); else lista.push(nombre);
      campoCat.value = lista.join(", ");
      sucio = true;
    });
  });
  // «Seguir leyendo» en Markdown: la marca <!--more--> donde está el cursor (solo una)
  var botonMasMd = document.querySelector('[data-accion="mas-md"]');
  if (botonMasMd) botonMasMd.addEventListener("click", function () {
    var marca = "<!--more-->";
    var pos = md.selectionStart;
    var antes = md.value.slice(0, pos), despues = md.value.slice(pos);
    var quitar = function (t) { return t.replace(/\n*<!--\s*(more|m[aá]s)\s*-->\n*/gi, "\n\n"); };
    antes = quitar(antes); despues = quitar(despues);
    md.value = antes.replace(/\s*$/, "") + "\n\n" + marca + "\n\n" + despues.replace(/^\s*/, "");
    md.focus();
    sucio = true;
  });
})();
