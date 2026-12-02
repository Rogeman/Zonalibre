// Sección «Importar» del panel (templates/panel/importar.html). Sin JS también funciona: esto añade
// la barra de progreso de la subida, los botones de marcar y la recarga mientras se importa.
(function () {
  "use strict";

  // mientras se importa, la página se recarga sola
  if (document.querySelector("#progreso[data-activo]")) {
    setTimeout(function () { location.reload(); }, 3000);
  }

  // ---------------------------------------------------------------- carpeta ya descomprimida
  // Safari descomprime los zips al bajarlos. Si se elige la carpeta, aquí se escogen SOLO los
  // ficheros que lee el importador (nada de mensajes privados ni otros datos) y solo esos se suben;
  // el servidor los empaqueta en un zip como el original.

  var REGLAS = {
    twitter: function (r, b) {
      if (/^(tweets?|community-tweets?)(-part\d+)?\.js$/i.test(b) || /^(note-tweets?|articles?|article-metadata)\.js$/i.test(b)) return "datos";
      if (b === "account.js") return "cuenta";
      if (/(^|\/)(tweets_media|community_tweet_media)\//.test(r) && /\.(jpe?g|png|gif|webp|mp4|mov|m4v)$/i.test(b)) return "medio";
      return null;
    },
    facebook: function (r, b) {
      if (/^(your_posts[a-z_]*(_\d+)?|posts(_\d+)?|status_updates(_v2)?(_\d+)?)\.json$/i.test(b)) return "datos";
      if (/\.html?$/i.test(b) && /^(your_posts|posts)/i.test(b)) return "html";
      return "quizas"; // fotos y vídeos: solo los que nombran tus publicaciones
    },
    linkedin: function (r, b) {
      if (/^shares(_\d+)?\.csv$/i.test(b)) return "datos";
      if (/(^|\/)articles\//i.test(r) && /\.html?$/i.test(b)) return "datos";
      return null;
    }
  };

  function ruta(f) { return (f.webkitRelativePath || f.name).replace(/^\/+/, ""); }
  function base(r) { return r.split("/").pop(); }

  // Escoge los ficheros de la carpeta: [{nombre, blob}]
  function escoger(red, ficheros) {
    var regla = REGLAS[red];
    var datos = [], medios = [], quizas = [], html = 0, cuenta = null;
    ficheros.forEach(function (f) {
      var r = ruta(f), b = base(r);
      if (b.charAt(0) === "." || r.indexOf("..") >= 0) return;
      var t = regla(r, b);
      if (t === "datos") datos.push(f);
      else if (t === "medio") medios.push(f);
      else if (t === "cuenta") cuenta = f;
      else if (t === "html") html++;
      else if (t === "quizas" && /\.(jpe?g|png|gif|webp|heic|mp4|mov|m4v|webm)$/i.test(b)) quizas.push(f);
    });
    if (!datos.length) {
      return Promise.reject(new Error(html && red === "facebook"
        ? "Esta carpeta está en HTML. Pide otra vez la descarga a Facebook en formato JSON."
        : "En esta carpeta no están tus publicaciones. ¿Es la carpeta que te dio " + ({ twitter: "X", facebook: "Facebook", linkedin: "LinkedIn" })[red] + "?"));
    }
    var sale = datos.concat(medios).map(function (f) { return { nombre: ruta(f), blob: f }; });
    var tareas = [];
    // de account.js solo hace falta el número de la cuenta (para saber qué respuestas son tuyas)
    if (cuenta) {
      tareas.push(cuenta.text().then(function (t) {
        var m = t.match(/"accountId"\s*:\s*"(\d+)"/);
        if (m) sale.push({ nombre: ruta(cuenta), blob: new Blob(['window.YTD.account.part0 = [{"account":{"accountId":"' + m[1] + '"}}]']) });
      }));
    }
    // Facebook: las fotos y vídeos que nombran tus publicaciones («uri»)
    if (quizas.length) {
      tareas.push(Promise.all(datos.map(function (f) { return f.text(); })).then(function (textos) {
        var uris = {};
        textos.forEach(function (t) {
          var re = /"uri"\s*:\s*"((?:[^"\\]|\\.)*)"/g, m;
          while ((m = re.exec(t))) {
            try { uris[JSON.parse('"' + m[1] + '"').replace(/^\.?\/+/, "")] = 1; } catch (e) { /* uri rara */ }
          }
        });
        quizas.forEach(function (f) {
          var partes = ruta(f).split("/");
          for (var i = 0; i < partes.length; i++) {
            if (uris[partes.slice(i).join("/")]) { sale.push({ nombre: ruta(f), blob: f }); return; }
          }
        });
      }));
    }
    return Promise.all(tareas).then(function () { return sale; });
  }

  // ---------------------------------------------------------------- subida reanudable
  // Cada fichero va a trozos, cada uno en su petición. Si uno falla se reintenta con espera
  // creciente; si se cierra la pestaña, al volver a elegir lo mismo el servidor dice qué tiene y se
  // sigue por ahí. Primero lo pequeño (los textos), luego las fotos y vídeos.

  var form = document.getElementById("form-subida");
  function csrf() { return form.querySelector("input[name=csrf]").value; }
  function base_url() { return form.action.replace(/\/subir$/, ""); }
  function espera(ms) { return new Promise(function (r) { setTimeout(r, ms); }); }

  // fetch con reintentos ante cortes y errores del servidor (5xx); 4xx no se reintenta
  function pedir(url, op, aviso) {
    var intento = 0;
    function uno() {
      return fetch(url, op).then(function (r) {
        if (r.redirected && /\/entrar/.test(r.url)) throw new Error("Tu sesión ha caducado. Entra otra vez y vuelve a elegir lo mismo: seguirá donde se quedó.");
        if (r.status >= 500 || r.status === 408 || r.status === 429) throw { reintentar: true, msg: "error " + r.status };
        return r;
      }).catch(function (e) {
        if (e && e.reintentar === undefined && !(e instanceof TypeError)) throw e;
        intento++;
        if (intento > 40) throw new Error("La conexión falla demasiado. Vuelve a elegir lo mismo más tarde: seguirá donde se quedó.");
        var s = Math.min(60, Math.pow(2, Math.min(intento, 6)));
        aviso("Se ha cortado la conexión. Reintento " + intento + " en " + s + " s… (lo ya subido no se pierde)");
        return espera(s * 1000).then(uno);
      });
    }
    return uno();
  }

  function mensaje(r) {
    return r.text().then(function (t) {
      try {
        var doc = new DOMParser().parseFromString(t, "text/html");
        var p = doc.querySelector(".error, main p");
        if (p && p.textContent.trim()) return p.textContent.trim();
      } catch (e) { /* sin mensaje */ }
      return "No se ha podido subir (error " + r.status + ").";
    });
  }

  function duracion(s) {
    if (!isFinite(s) || s <= 0) return "";
    if (s < 90) return "menos de 2 min";
    if (s < 3600) return Math.round(s / 60) + " min";
    return Math.floor(s / 3600) + " h " + Math.round((s % 3600) / 60) + " min";
  }

  // sube [{nombre, blob}] y deja todo listo; resuelve con la dirección a la que ir
  function subirFicheros(lista, pinta) {
    lista = lista.slice().sort(function (a, b) {
      var ma = /_media\/|\/media\//.test(a.nombre) ? 1 : 0, mb2 = /_media\/|\/media\//.test(b.nombre) ? 1 : 0;
      return ma - mb2 || a.blob.size - b.blob.size;
    });
    var total = lista.reduce(function (s, f) { return s + f.blob.size; }, 0);
    var hechos = 0, bytes = 0, inicio = Date.now(), bytesAlEmpezar = 0, trozo = 8 * 1048576;
    var cab = { "X-CSRF": csrf() };
    return pedir(base_url() + "/ficheros", { credentials: "same-origin" }, pinta.aviso).then(function (r) {
      if (!r.ok) return mensaje(r).then(function (m) { throw new Error(m); });
      return r.json();
    }).then(function (srv) {
      trozo = Math.min(trozo, srv.max_trozo || trozo);
      var ya = srv.ficheros || {};
      lista.forEach(function (f) {
        var y = ya[f.nombre];
        f.hay = y && y.tam === f.blob.size ? y.hay : 0;
        bytes += f.hay;
      });
      bytesAlEmpezar = bytes;
      var i = 0;
      function progreso() {
        var s = (Date.now() - inicio) / 1000, v = (bytes - bytesAlEmpezar) / Math.max(s, 1);
        pinta.progreso(hechos, lista.length, bytes, total, v > 0 && s > 3 ? (total - bytes) / v : NaN);
      }
      function siguiente() {
        if (i >= lista.length) return Promise.resolve();
        var f = lista[i++];
        function trozoDe() {
          if (f.hay >= f.blob.size && !(f.blob.size === 0 && !ya[f.nombre])) { hechos++; progreso(); return siguiente(); }
          var desde = f.hay, cuerpo = f.blob.slice(desde, desde + trozo);
          var url = base_url() + "/trozo?nombre=" + encodeURIComponent(f.nombre) + "&tam=" + f.blob.size + "&desde=" + desde;
          return pedir(url, { method: "POST", credentials: "same-origin", headers: cab, body: cuerpo }, pinta.aviso).then(function (r) {
            if (r.status === 409) return r.json().then(function (j) { bytes += j.hay - f.hay; f.hay = j.hay; });
            if (!r.ok) return mensaje(r).then(function (m) { throw new Error(m); });
            return r.json().then(function (j) {
              bytes += j.hay - f.hay; f.hay = j.hay;
              if (f.blob.size === 0) ya[f.nombre] = { tam: 0, hay: 0 };
            });
          }).then(function () { progreso(); return trozoDe(); });
        }
        return trozoDe();
      }
      progreso();
      return siguiente();
    }).then(function () {
      pinta.aviso("Subido. Preparando lo recibido…");
      return pedir(base_url() + "/listo", { method: "POST", credentials: "same-origin", headers: cab }, pinta.aviso);
    }).then(function (r) {
      if (!r.ok) return mensaje(r).then(function (m) { throw new Error(m); });
      return r.json().then(function (j) { return j.ir; });
    });
  }

  // ---------------------------------------------------------------- formulario de subida
  var fs = form;
  if (fs && window.fetch && window.Promise && window.Blob && window.DOMParser) {
    var red = fs.getAttribute("data-red");
    var input = document.getElementById("archivo");
    var carpeta = document.getElementById("carpeta");
    var barra = document.getElementById("subida-progreso");
    var estado = document.getElementById("subida-estado");
    var boton = fs.querySelector("button");
    var mb = function (b) { return (b / 1048576).toFixed(0); };
    var puedeCarpeta = carpeta && REGLAS[red] && Blob.prototype.text;
    if (puedeCarpeta) {
      document.getElementById("elegir-carpeta").hidden = false;
      input.removeAttribute("required");
      input.addEventListener("change", function () { if (input.files.length) carpeta.value = ""; });
      carpeta.addEventListener("change", function () { if (carpeta.files.length) input.value = ""; });
    }
    var subiendo = false;
    window.addEventListener("beforeunload", function (e) {
      if (subiendo) { e.preventDefault(); e.returnValue = ""; }
    });
    var pinta = {
      aviso: function (t) { estado.textContent = t; },
      progreso: function (hechos, n, bytes, total, quedan) {
        barra.value = Math.round(bytes * 100 / Math.max(total, 1));
        var q = duracion(quedan);
        estado.textContent = hechos + " de " + n + " ficheros, " + mb(bytes) + " de " + mb(total) + " MB" + (q ? ", quedan " + q : "") +
          ". Si se corta o cierras la página, vuelve a elegir lo mismo y seguirá donde se quedó.";
      }
    };

    fs.addEventListener("submit", function (ev) {
      var listaCarpeta = puedeCarpeta && carpeta.files.length ? Array.prototype.slice.call(carpeta.files) : null;
      var f = input.files[0];
      ev.preventDefault();
      if (!listaCarpeta && !f) { estado.textContent = "Elige el archivo o la carpeta."; return; }
      boton.disabled = true;
      barra.hidden = false;
      barra.value = 0;
      subiendo = true;
      var preparar;
      if (listaCarpeta) {
        estado.textContent = "Buscando tus publicaciones en la carpeta…";
        preparar = escoger(red, listaCarpeta);
      } else {
        preparar = Promise.resolve([{ nombre: f.name.replace(/[\/\\]/g, "_"), blob: f }]);
      }
      preparar.then(function (lista) { return subirFicheros(lista, pinta); }).then(function (ir) {
        subiendo = false;
        estado.textContent = "Subido. Leyendo lo subido…";
        location.href = ir || location.href;
      }, function (e) {
        subiendo = false;
        estado.textContent = e.message || String(e);
        boton.disabled = false;
        barra.hidden = true;
      });
    });
  }

  // para las pruebas
  window.zlImportar = { escoger: escoger, subirFicheros: subirFicheros };

  // el filtro se aplica en cuanto se cambia algo
  var ff = document.getElementById("filtro");
  if (ff) {
    ff.addEventListener("change", function () { ff.submit(); });
  }

  // miniatura que no se pudo hacer (vídeo sin póster…): queda el recuadro, sin icono de imagen rota
  document.addEventListener("error", function (e) {
    var t = e.target;
    if (t && t.tagName === "IMG" && t.parentNode && t.parentNode.classList.contains("foto-imp")) t.style.visibility = "hidden";
  }, true);

  // marcar / desmarcar las de la lista, volver al filtro, y cuántas se importarán (las que pasan el
  // filtro, más o menos lo cambiado a mano en las que se han visto)
  var fi = document.getElementById("form-importar");
  if (!fi) return;
  var entran = parseInt(fi.getAttribute("data-entran"), 10) || 0;
  var contador = document.getElementById("contador");
  function casillas() {
    return Array.prototype.slice.call(fi.querySelectorAll("input[name=p]:not([disabled])"));
  }
  function contar() {
    var n = entran;
    casillas().forEach(function (c) {
      var propuesta = c.hasAttribute("data-propuesta");
      if (c.checked && !propuesta) n++;
      if (!c.checked && propuesta) n--;
    });
    contador.textContent = "Se importarán " + n;
  }
  fi.addEventListener("change", contar);
  Array.prototype.forEach.call(fi.querySelectorAll("[data-marcar]"), function (b) {
    b.addEventListener("click", function () {
      var modo = b.getAttribute("data-marcar");
      casillas().forEach(function (c) {
        c.checked = modo === "todas" || (modo === "propuestas" && c.hasAttribute("data-propuesta"));
      });
      contar();
    });
  });
  // «Ver más»: trae la página siguiente y la añade a la lista, sin perder lo marcado
  fi.addEventListener("click", function (e) {
    var a = e.target.closest ? e.target.closest("#mas-filas") : null;
    if (!a) return;
    e.preventDefault();
    a.textContent = "Cargando…";
    fetch(a.href, { credentials: "same-origin" }).then(function (r) {
      if (!r.ok) throw new Error(r.status);
      return r.text();
    }).then(function (html) {
      var doc = new DOMParser().parseFromString(html, "text/html");
      var lista = document.getElementById("filas");
      Array.prototype.forEach.call(doc.querySelectorAll("#filas > li"), function (li) {
        lista.appendChild(document.importNode(li, true));
      });
      var otro = doc.getElementById("mas-filas");
      var p = a.parentNode;
      if (otro) p.parentNode.replaceChild(document.importNode(otro.parentNode, true), p);
      else p.parentNode.removeChild(p);
      contar();
    }).catch(function () {
      window.location.href = a.href;
    });
  });
  contar();
})();
