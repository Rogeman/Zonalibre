// Editor del panel. Sin dependencias: contenteditable + execCommand.
// El HTML que sale de aquí no es de fiar: el servidor lo sanea siempre antes de publicar.
(function () {
  "use strict";

  // Confirmación en formularios peligrosos (borrar entrada, blog...)
  // (delegado en el documento: vale también para lo que llega luego con el scroll infinito, lista.js)
  document.addEventListener("submit", function (e) {
    var f = e.target;
    if (f.matches && f.matches("form[data-confirmar]") && !confirm(f.getAttribute("data-confirmar"))) e.preventDefault();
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
  document.addEventListener("click", function (e) {
    var i = e.target;
    if (!i.matches || !i.matches(".copiar")) return;
    i.select();
    if (navigator.clipboard) navigator.clipboard.writeText(i.value);
  });

  var form = document.getElementById("form-post");
  if (!form) return;
  var blogName = form.dataset.blog, csrfToken = form.dataset.csrf;
  var rangoGuardado = null;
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

  // dónde estaba el cursor en el editor visual (al pulsar un botón o abrir el selector de fotos
  // del móvil se pierde el foco)
  document.addEventListener("selectionchange", function () {
    var sel = window.getSelection();
    if (sel.rangeCount && visual.contains(sel.anchorNode)) rangoGuardado = sel.getRangeAt(0).cloneRange();
  });

  // Pegar como texto limpio para no arrastrar estilos de Word o de otras webs (las imágenes
  // pegadas se suben: ver «Fotos y vídeos» más abajo)
  visual.addEventListener("paste", function (e) {
    if (!e.clipboardData) return;
    e.preventDefault();
    var fs = medios.deLista(e.clipboardData.files);
    if (fs.length) { medios.subirTodos(fs, null); return; }
    var t = e.clipboardData.getData("text/plain");
    document.execCommand("insertText", false, t);
  });
  md.addEventListener("paste", function (e) {
    var fs = e.clipboardData ? medios.deLista(e.clipboardData.files) : [];
    if (!fs.length) return;
    e.preventDefault();
    medios.subirTodos(fs, null);
  });

  form.addEventListener("submit", function (e) {
    if (medios.enCurso() && !confirm("Aún se están subiendo fotos o vídeos. Si guardas ahora, esos no entrarán en la entrada. ¿Guardar igualmente?")) {
      e.preventDefault();
      e.stopImmediatePropagation();
      return;
    }
    oculto.value = formato() === "markdown" ? medios.sinMarcadoresMd(md.value) : medios.sinMarcadoresHtml(visual);
  });

  // Avisar si se sale con cambios sin guardar
  var sucio = false;
  [visual, md, document.getElementById("titulo")].forEach(function (el) {
    el.addEventListener("input", function () { sucio = true; });
  });
  form.addEventListener("submit", function () { sucio = false; });

  // Un solo envío: un doble toque en Publicar mandaba la entrada dos veces seguidas. Los botones se
  // desactivan (el pulsado deja su «accion» en un campo oculto: un botón desactivado no se envía).
  var enviando = false;
  form.addEventListener("submit", function (e) {
    if (e.defaultPrevented) return;
    if (enviando) { e.preventDefault(); return; }
    enviando = true;
    var b = e.submitter;
    if (b && b.name) {
      var h = document.createElement("input");
      h.type = "hidden"; h.name = b.name; h.value = b.value; h.className = "envio-accion";
      form.appendChild(h);
    }
    setTimeout(function () {
      form.querySelectorAll("button[name=accion]").forEach(function (x) { x.disabled = true; });
      if (b) { b.dataset.antes = b.textContent; b.textContent = "Guardando…"; }
    }, 0);
  });
  // al volver atrás (página guardada en el navegador), los botones otra vez útiles
  window.addEventListener("pageshow", function (e) {
    if (!e.persisted) return;
    enviando = false;
    form.querySelectorAll(".envio-accion").forEach(function (h) { h.remove(); });
    form.querySelectorAll("button[name=accion]").forEach(function (x) {
      x.disabled = false;
      if (x.dataset.antes) { x.textContent = x.dataset.antes; delete x.dataset.antes; }
    });
  });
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

  // ---------------------------------------------------------------- Fotos y vídeos
  // Arrastrar (uno o varios ficheros) sobre el texto, pegar una captura o el botón «📷 Añadir
  // foto o vídeo» (en el iPhone abre el carrete o la cámara). Cada fichero deja un marcador
  // («Subiendo foto.jpg…») donde va, una barra de progreso debajo del editor, y al acabar el
  // marcador pasa a ser la imagen o el vídeo. Las fotos van de una vez a /imagenes; los vídeos a
  // trozos de 8 MB (si se corta, se sigue por donde iba; ver src/web/medios.rs).
  var medios = (function () {
    var lista = document.getElementById("subidas");
    var entrada = document.getElementById("archivo-medios");
    var enMarcha = 0, cuenta = 0;
    var TROZO = 8 * 1048576;
    var MAX_FOTO = 15 * 1048576, MAX_VIDEO = 1024 * 1048576;
    var base = "/b/" + encodeURIComponent(blogName);

    function ext(f) { var m = /\.([a-z0-9]+)$/i.exec(f.name || ""); return m ? m[1].toLowerCase() : ""; }
    function esVideo(f) { return /^video\//.test(f.type) || /^(mp4|m4v|mov|webm)$/.test(ext(f)); }
    function esHeic(f) { return /hei[cf]/i.test(f.type) || /^hei[cf]$/.test(ext(f)); }
    function esFoto(f) { return /^image\//.test(f.type) || /^(jpe?g|png|gif|webp|hei[cf])$/.test(ext(f)); }
    function deLista(fl) {
      return Array.prototype.filter.call(fl || [], function (f) { return esVideo(f) || esFoto(f); });
    }
    function escapar(t) { return String(t).replace(/[&<>"]/g, function (c) { return { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]; }); }
    function mensajeDe(texto, status) {
      try { var j = JSON.parse(texto); if (j && j.error) return j.error; } catch (e) { /* no es JSON */ }
      var m = /<p>([^<]+)<\/p>/.exec(texto || "");
      if (m) return m[1].replace(/&quot;/g, '"').replace(/&amp;/g, "&");
      if (status === 413) return "Es demasiado grande.";
      return "No se pudo subir (" + (status || "sin conexión") + ").";
    }
    function nombreDe(f) {
      // las capturas pegadas se llaman todas image.png
      if (!f.name || /^image\.(png|jpe?g|gif)$/i.test(f.name)) return "captura." + (ext(f) || (f.type.split("/")[1] || "png"));
      return f.name;
    }

    // --- dónde va: un marcador en el texto
    function marcador(nombre, rango) {
      var k = "s" + (++cuenta) + "-" + Date.now().toString(36);
      var texto = "⏳ Subiendo " + nombre + "…";
      if (formato() === "markdown") {
        var pos = typeof md.selectionStart === "number" ? md.selectionEnd : md.value.length;
        var antes = md.value.slice(0, pos), despues = md.value.slice(pos);
        var t = (antes && !/\n$/.test(antes) ? "\n" : "") + "[" + texto + "](#" + k + ")\n";
        md.value = antes + t + despues;
        md.selectionStart = md.selectionEnd = pos + t.length;
        return { k: k, md: true };
      }
      var span = document.createElement("span");
      span.className = "zl-subiendo";
      span.setAttribute("contenteditable", "false");
      span.setAttribute("data-sube", k);
      span.textContent = texto;
      var r = rango;
      if (!r && rangoGuardado && visual.contains(rangoGuardado.startContainer)) r = rangoGuardado.cloneRange();
      if (!r) { r = document.createRange(); r.selectNodeContents(visual); r.collapse(false); }
      r.collapse(false);
      r.insertNode(span);
      // el siguiente, detrás de este
      var tras = document.createRange();
      tras.setStartAfter(span); tras.collapse(true);
      rangoGuardado = tras;
      return { k: k, md: false, el: span, rango: tras };
    }
    function textoMd(m) { return new RegExp("\\[⏳ Subiendo [^\\]]*\\]\\(#" + m.k + "\\)\\n?"); }
    // pone `html` (visual) o `mdTexto` (Markdown) en lugar del marcador; si ya no está, nada
    function sustituir(m, html, mdTexto) {
      if (m.md) {
        var re = textoMd(m);
        if (re.test(md.value)) md.value = md.value.replace(re, mdTexto ? mdTexto + "\n" : "");
      } else if (m.el.parentNode) {
        if (html) {
          var t = document.createElement("template");
          t.innerHTML = html;
          var nodos = Array.prototype.slice.call(t.content.childNodes);
          nodos.forEach(function (n) { m.el.parentNode.insertBefore(n, m.el); });
        }
        m.el.parentNode.removeChild(m.el);
      }
      sucio = true;
    }

    // --- la barra de progreso de cada fichero
    function fila(nombre) {
      var li = document.createElement("li");
      li.innerHTML = '<span class="nombre"></span> <progress max="100" value="0"></progress> <span class="cuanto"></span>';
      li.querySelector(".nombre").textContent = nombre;
      lista.appendChild(li);
      return {
        pct: function (p) { li.querySelector("progress").value = p; li.querySelector(".cuanto").textContent = Math.round(p) + " %"; },
        texto: function (t) { li.querySelector(".cuanto").textContent = t; },
        hecho: function (t) {
          li.className = "hecho";
          li.querySelector("progress").value = 100;
          li.querySelector(".cuanto").textContent = t || "✓";
          setTimeout(function () { if (li.parentNode) li.parentNode.removeChild(li); }, 2500);
        },
        error: function (t) {
          li.className = "error";
          var p = li.querySelector("progress");
          if (p) p.parentNode.removeChild(p);
          li.querySelector(".cuanto").textContent = t;
          var x = document.createElement("button");
          x.type = "button"; x.className = "enlace"; x.textContent = "✕"; x.title = "Quitar";
          x.addEventListener("click", function () { li.parentNode.removeChild(li); });
          li.appendChild(x);
        }
      };
    }

    // --- fotos
    // HEIC (iPhone) o enormes: si el navegador sabe leerlas (Safari sí), se pasan aquí a JPEG
    function prepararFoto(f) {
      if (!(esHeic(f) || f.size > MAX_FOTO) || !window.createImageBitmap) return Promise.resolve(f);
      return createImageBitmap(f).then(function (bmp) {
        var lado = 2000, k = Math.min(1, lado / Math.max(bmp.width, bmp.height));
        var c = document.createElement("canvas");
        c.width = Math.round(bmp.width * k); c.height = Math.round(bmp.height * k);
        c.getContext("2d").drawImage(bmp, 0, 0, c.width, c.height);
        return new Promise(function (ok) {
          c.toBlob(function (b) {
            if (!b) return ok(f);
            var n = f.name.replace(/\.[^.]*$/, "") + ".jpg";
            try { ok(new File([b], n, { type: "image/jpeg" })); } catch (e) { b.name = n; ok(b); }
          }, "image/jpeg", 0.9);
        });
      }).catch(function () { return f; }); // no sabe: que lo intente el servidor
    }
    function subirFoto(f, nombre, m, barra) {
      return prepararFoto(f).then(function (f2) {
        if (f2.size > MAX_FOTO) throw new Error("La foto pasa de 15 MB.");
        return new Promise(function (ok, mal) {
          var fd = new FormData();
          fd.append("csrf", csrfToken);
          // con el nombre que se ve (las capturas pegadas: «captura.png»; las HEIC pasadas aquí: .jpg)
          fd.append("archivo", f2, f2 === f ? nombre : nombre.replace(/\.[^.]*$/, "") + ".jpg");
          var x = new XMLHttpRequest();
          x.open("POST", base + "/imagenes");
          x.upload.onprogress = function (e) { if (e.lengthComputable) barra.pct(e.loaded / e.total * 100); };
          x.onload = function () {
            if (x.status >= 200 && x.status < 300) {
              try { ok(JSON.parse(x.responseText)); } catch (e) { mal(new Error("Respuesta rara del servidor.")); }
            } else mal(new Error(mensajeDe(x.responseText, x.status)));
          };
          x.onerror = function () { mal(new Error("Se cortó la conexión. Vuelve a intentarlo.")); };
          x.send(fd);
        });
      }).then(function (j) {
        sustituir(m, '<img src="' + escapar(j.url) + '" alt="">', "![](" + j.url + ")");
        barra.hecho();
      });
    }

    // --- vídeos, a trozos
    function espera(ms) { return new Promise(function (r) { setTimeout(r, ms); }); }
    function peticion(url, op, intentos) {
      intentos = intentos || 0;
      return fetch(url, op).then(function (r) {
        if (r.status >= 500 || r.status === 408 || r.status === 429) throw { reintentar: true, status: r.status };
        return r;
      }).catch(function (e) {
        var reintentar = (e && e.reintentar) || e instanceof TypeError;
        if (!reintentar || intentos >= 12) throw new Error(e && e.status ? "El servidor no responde (" + e.status + ")." : "Se cortó la conexión. Vuelve a soltar el vídeo y seguirá por donde iba.");
        return espera(Math.min(30000, 1000 * Math.pow(2, intentos))).then(function () { return peticion(url, op, intentos + 1); });
      });
    }
    function comprobar(r) {
      if (r.ok || r.status === 409) return r.json();
      return r.text().then(function (t) { throw new Error(mensajeDe(t, r.status)); });
    }
    function subirVideo(f, nombre, m, barra) {
      if (f.size > MAX_VIDEO) return Promise.reject(new Error("El vídeo pasa de 1 GB, el máximo."));
      var clave = nombre + "|" + f.size + "|" + (f.lastModified || 0);
      var q = "clave=" + encodeURIComponent(clave) + "&nombre=" + encodeURIComponent(nombre) + "&tam=" + f.size;
      var cab = { "X-CSRF": csrfToken };
      var hay = 0;
      function siguiente() {
        if (hay >= f.size && f.size > 0) return Promise.resolve();
        var cuerpo = f.slice(hay, hay + TROZO);
        return peticion(base + "/medios/trozo?" + q + "&desde=" + hay, { method: "POST", body: cuerpo, headers: cab, credentials: "same-origin" })
          .then(comprobar)
          .then(function (j) { hay = j.hay; barra.pct(hay / f.size * 100); return siguiente(); });
      }
      // primero se pregunta (sin mandar nada) cuánto tiene ya el servidor: si se cortó antes,
      // se sigue por ahí sin volver a mandar el primer trozo
      return peticion(base + "/medios/trozo?" + q + "&desde=0", { method: "POST", body: new Blob([]), headers: cab, credentials: "same-origin" })
        .then(comprobar)
        .then(function (j) { hay = j.hay || 0; if (hay) barra.pct(hay / f.size * 100); return siguiente(); })
        .then(function () {
        barra.texto("Preparando el vídeo…");
        return peticion(base + "/medios/listo?clave=" + encodeURIComponent(clave), { method: "POST", headers: cab, credentials: "same-origin" }).then(comprobar);
      }).then(function (j) {
        var poster = j.poster ? ' poster="' + escapar(j.poster) + '"' : "";
        var html = '<video controls preload="metadata" playsinline' + poster + ' src="' + escapar(j.url) + '"></video>';
        sustituir(m, html, "\n" + html + "\n");
        return esperarVideo(j, barra);
      });
    }
    // el servidor lo deja en su sitio en segundo plano (reempaquetar: segundos; convertir: minutos)
    function esperarVideo(j, barra) {
      barra.texto(j.convertir ? "Convirtiéndolo para que se vea en todos los navegadores (puede tardar unos minutos)…" : "Preparando el vídeo…");
      function mirar() {
        return peticion(base + "/medios/" + j.id + "/estado", { credentials: "same-origin" }).then(comprobar).then(function (e) {
          if (e.error) {
            // fuera del texto: ese vídeo no va a estar
            visual.querySelectorAll('video[src="' + j.url + '"]').forEach(function (v) { v.parentNode.removeChild(v); });
            md.value = md.value.split("\n").filter(function (l) { return l.indexOf(j.url) < 0 || l.indexOf("<video") < 0; }).join("\n");
            throw new Error(e.error);
          }
          if (!e.listo) return espera(4000).then(mirar);
          visual.querySelectorAll('video[src="' + j.url + '"]').forEach(function (v) { v.load(); });
          barra.hecho("✓ listo");
        });
      }
      return mirar();
    }

    // de uno en uno (en el móvil, varios a la vez se estorban); los marcadores, ya todos
    function subirTodos(fs, rango) {
      var cola = Promise.resolve();
      var r = rango;
      fs.forEach(function (f) {
        var nombre = nombreDe(f);
        var m = marcador(nombre, r);
        if (m.rango) r = m.rango;
        var barra = fila(nombre);
        barra.texto("En espera…");
        enMarcha++;
        cola = cola.then(function () {
          barra.pct(0);
          var p = esVideo(f) ? subirVideo(f, nombre, m, barra) : subirFoto(f, nombre, m, barra);
          return p.catch(function (e) {
            sustituir(m, "", "");
            barra.error(e && e.message ? e.message : "No se pudo subir.");
          }).then(function () { enMarcha--; });
        });
      });
      sucio = true;
    }

    // --- arrastrar
    function conFicheros(e) {
      var t = e.dataTransfer && e.dataTransfer.types;
      return !!t && Array.prototype.indexOf.call(t, "Files") >= 0;
    }
    // soltar fuera del editor no abre el fichero en la pestaña (y se pierde lo escrito)
    window.addEventListener("dragover", function (e) { if (conFicheros(e)) e.preventDefault(); });
    window.addEventListener("drop", function (e) { if (conFicheros(e)) e.preventDefault(); });
    [zonaVisual, zonaMd].forEach(function (zona) {
      var dentro = 0;
      zona.addEventListener("dragenter", function (e) { if (!conFicheros(e)) return; dentro++; zona.classList.add("arrastrando"); });
      zona.addEventListener("dragleave", function (e) { if (!conFicheros(e)) return; if (--dentro <= 0) { dentro = 0; zona.classList.remove("arrastrando"); } });
      zona.addEventListener("dragover", function (e) {
        if (!conFicheros(e)) return;
        e.preventDefault();
        e.dataTransfer.dropEffect = "copy";
      });
      zona.addEventListener("drop", function (e) {
        if (!conFicheros(e)) return;
        e.preventDefault();
        dentro = 0;
        zona.classList.remove("arrastrando");
        var fs = deLista(e.dataTransfer.files);
        var otros = (e.dataTransfer.files || []).length - fs.length;
        if (otros) fila("").error(otros === 1 ? "Ese fichero no es una foto ni un vídeo." : otros + " ficheros no son fotos ni vídeos.");
        if (!fs.length) return;
        // donde se soltó (en el editor visual)
        var r = null;
        if (zona === zonaVisual && visual.contains(e.target)) {
          if (document.caretRangeFromPoint) r = document.caretRangeFromPoint(e.clientX, e.clientY);
          else if (document.caretPositionFromPoint) {
            var cp = document.caretPositionFromPoint(e.clientX, e.clientY);
            if (cp) { r = document.createRange(); r.setStart(cp.offsetNode, cp.offset); r.collapse(true); }
          }
          if (r && !visual.contains(r.startContainer)) r = null;
        }
        subirTodos(fs, r);
      });
    });

    // --- el botón (y el selector del sistema: carrete o cámara en el móvil)
    var boton = document.getElementById("boton-medios");
    if (boton && entrada) {
      boton.addEventListener("mousedown", function (e) { e.preventDefault(); }); // no perder el cursor
      boton.addEventListener("click", function () { entrada.click(); });
      entrada.addEventListener("change", function () {
        var fs = deLista(entrada.files);
        entrada.value = "";
        if (fs.length) subirTodos(fs, null);
      });
    }

    return {
      deLista: deLista,
      subirTodos: subirTodos,
      enCurso: function () { return enMarcha > 0; },
      sinMarcadoresMd: function (t) { return t.replace(/\[⏳ Subiendo [^\]]*\]\(#s[0-9]+-[a-z0-9]+\)\n?/g, ""); },
      sinMarcadoresHtml: function (v) {
        var c = v.cloneNode(true);
        c.querySelectorAll(".zl-subiendo").forEach(function (n) { n.parentNode.removeChild(n); });
        return c.innerHTML;
      }
    };
  })();
})();
