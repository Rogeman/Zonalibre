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
  // ficheros que lee el importador (nada de mensajes privados ni otros datos) y se empaquetan en
  // un zip sin comprimir, en el navegador, para subirlo como si fuera el zip original.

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

  // CRC-32 (lo pide el formato zip)
  var TABLA = (function () {
    var t = new Uint32Array(256);
    for (var n = 0; n < 256; n++) {
      var c = n;
      for (var k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
      t[n] = c >>> 0;
    }
    return t;
  })();
  function crc32(blob, avance) {
    var crc = 0xffffffff, pos = 0, TROZO = 8 * 1048576;
    function sigue() {
      if (pos >= blob.size) return Promise.resolve((crc ^ 0xffffffff) >>> 0);
      return blob.slice(pos, pos + TROZO).arrayBuffer().then(function (ab) {
        var b = new Uint8Array(ab);
        for (var i = 0; i < b.length; i++) crc = TABLA[(crc ^ b[i]) & 0xff] ^ (crc >>> 8);
        pos += b.length;
        avance(b.length);
        return sigue();
      });
    }
    return sigue();
  }

  var MAX_ZIP = 3500 * 1048576; // cada zip por debajo de 4 GB (sin zip64)
  var MAX_ENTRADAS = 60000;

  // Empaqueta en zips sin comprimir (uno o varios, si pasa de 3,5 GB): Promise<[Blob]>
  function empaquetar(ficheros, avance) {
    var total = ficheros.reduce(function (s, f) { return s + f.blob.size; }, 0), leido = 0;
    var zips = [], actual = null;
    function nuevo() { actual = { partes: [], central: [], pos: 0, n: 0 }; zips.push(actual); }
    function cerrar(z) {
      var cd = 0;
      z.central.forEach(function (c) { cd += c.length; });
      var fin = new DataView(new ArrayBuffer(22));
      fin.setUint32(0, 0x06054b50, true);
      fin.setUint16(8, z.n, true); fin.setUint16(10, z.n, true);
      fin.setUint32(12, cd, true); fin.setUint32(16, z.pos, true);
      return new Blob(z.partes.concat(z.central, [fin.buffer]), { type: "application/zip" });
    }
    var enc = new TextEncoder();
    var i = 0;
    nuevo();
    function sigue() {
      if (i >= ficheros.length) return Promise.resolve(zips.map(cerrar));
      var f = ficheros[i++];
      var nombre = enc.encode(f.nombre);
      if (actual.n && (actual.pos + f.blob.size + 200 > MAX_ZIP || actual.n >= MAX_ENTRADAS)) nuevo();
      if (f.blob.size + 200 > MAX_ZIP) return Promise.reject(new Error("El fichero " + f.nombre + " es demasiado grande."));
      return crc32(f.blob, function (n) { leido += n; avance(leido, total); }).then(function (crc) {
        var h = new DataView(new ArrayBuffer(30));
        h.setUint32(0, 0x04034b50, true); h.setUint16(4, 20, true); h.setUint16(6, 0x0800, true);
        h.setUint16(12, 0x21, true); h.setUint32(14, crc, true);
        h.setUint32(18, f.blob.size, true); h.setUint32(22, f.blob.size, true); h.setUint16(26, nombre.length, true);
        var c = new DataView(new ArrayBuffer(46));
        c.setUint32(0, 0x02014b50, true); c.setUint16(4, 20, true); c.setUint16(6, 20, true); c.setUint16(8, 0x0800, true);
        c.setUint16(14, 0x21, true); c.setUint32(16, crc, true);
        c.setUint32(20, f.blob.size, true); c.setUint32(24, f.blob.size, true); c.setUint16(28, nombre.length, true);
        c.setUint32(42, actual.pos, true);
        actual.partes.push(h.buffer, nombre, f.blob);
        actual.central.push(new Blob([c.buffer, nombre]));
        actual.pos += 30 + nombre.length + f.blob.size;
        actual.n++;
        return sigue();
      });
    }
    return sigue();
  }

  // ---------------------------------------------------------------- subida con barra de progreso
  var fs = document.getElementById("form-subida");
  if (fs && window.FormData && window.XMLHttpRequest) {
    var red = fs.getAttribute("data-red");
    var input = document.getElementById("archivo");
    var carpeta = document.getElementById("carpeta");
    var barra = document.getElementById("subida-progreso");
    var estado = document.getElementById("subida-estado");
    var boton = fs.querySelector("button");
    var mb = function (b) { return (b / 1048576).toFixed(0); };
    var puedeCarpeta = carpeta && REGLAS[red] && window.Blob && Blob.prototype.arrayBuffer && window.TextEncoder && window.Promise;
    if (puedeCarpeta) {
      document.getElementById("elegir-carpeta").hidden = false;
      input.removeAttribute("required");
      // una cosa u otra
      input.addEventListener("change", function () { if (input.files.length) carpeta.value = ""; });
      carpeta.addEventListener("change", function () { if (carpeta.files.length) input.value = ""; });
    }

    function fallo(msg) {
      estado.textContent = msg;
      boton.disabled = false;
      barra.hidden = true;
    }

    // sube un zip (o el .xml); resuelve con la dirección a la que lleva
    function subir(blob, nombre, rotulo) {
      return new Promise(function (ok, mal) {
        var fd = new FormData();
        fd.append("csrf", fs.querySelector("input[name=csrf]").value);
        fd.append("archivo", blob, nombre);
        var xhr = new XMLHttpRequest();
        xhr.open("POST", fs.action);
        xhr.upload.onprogress = function (e) {
          if (!e.lengthComputable) return;
          barra.value = Math.round(e.loaded * 100 / e.total);
          estado.textContent = rotulo + "Subidos " + mb(e.loaded) + " de " + mb(e.total) + " MB. No cierres esta página.";
        };
        xhr.onload = function () {
          if (xhr.status >= 200 && xhr.status < 300) return ok(xhr.responseURL || location.href);
          var msg = "No se ha podido subir (error " + xhr.status + ").";
          try {
            var doc = new DOMParser().parseFromString(xhr.responseText, "text/html");
            var p = doc.querySelector(".error, main p");
            if (p && p.textContent.trim()) msg = p.textContent.trim();
          } catch (e) { /* sin mensaje */ }
          if (xhr.status === 413) msg = "El archivo es demasiado grande para subirlo de una vez. Pide la descarga en partes más pequeñas.";
          mal(new Error(msg));
        };
        xhr.onerror = function () { mal(new Error("La subida se ha cortado. Comprueba la conexión y vuelve a intentarlo.")); };
        xhr.send(fd);
      });
    }

    function subirTodos(zips) {
      var i = 0, destino = location.href;
      function sigue() {
        if (i >= zips.length) return Promise.resolve(destino);
        var rotulo = zips.length > 1 ? "Parte " + (i + 1) + " de " + zips.length + ". " : "";
        var z = zips[i++];
        return subir(z, "carpeta-" + i + ".zip", rotulo).then(function (d) { destino = d; return sigue(); });
      }
      return sigue();
    }

    function preparar(ficheros) {
      estado.textContent = "Buscando tus publicaciones en la carpeta…";
      return escoger(red, ficheros).then(function (elegidos) {
        return empaquetar(elegidos, function (hecho, total) {
          barra.value = Math.round(hecho * 100 / Math.max(total, 1));
          estado.textContent = "Preparando " + elegidos.length + " ficheros (" + mb(hecho) + " de " + mb(total) + " MB). Solo se suben tus publicaciones y sus fotos.";
        });
      });
    }

    fs.addEventListener("submit", function (ev) {
      var listaCarpeta = puedeCarpeta && carpeta.files.length ? Array.prototype.slice.call(carpeta.files) : null;
      var f = input.files[0];
      if (!listaCarpeta && !f) {
        ev.preventDefault();
        estado.textContent = "Elige el archivo o la carpeta.";
        return;
      }
      ev.preventDefault();
      boton.disabled = true;
      barra.hidden = false;
      barra.value = 0;
      var trabajo;
      if (listaCarpeta) {
        trabajo = preparar(listaCarpeta).then(subirTodos);
      } else if (puedeCarpeta && !/\.(zip|xml)$/i.test(f.name)) {
        // un fichero suelto (tweets.js, Shares.csv…): se empaqueta solo
        trabajo = preparar([f]).then(subirTodos);
      } else {
        trabajo = subir(f, f.name, "");
      }
      trabajo.then(function (destino) {
        estado.textContent = "Subido. Leyendo lo subido…";
        location.href = destino;
      }, function (e) { fallo(e.message); });
    });
  }

  // para las pruebas (tests/e2e.sh las lanza en el navegador)
  window.zlImportar = { escoger: escoger, empaquetar: empaquetar };

  // marcar todas / ninguna / las propuestas
  var fi = document.getElementById("form-importar");
  if (!fi) return;
  var casillas = Array.prototype.slice.call(fi.querySelectorAll("input[name=p]:not([disabled])"));
  var contador = document.getElementById("contador");
  function contar() {
    var n = casillas.filter(function (c) { return c.checked; }).length;
    contador.textContent = n + " marcadas";
  }
  fi.addEventListener("change", contar);
  Array.prototype.forEach.call(fi.querySelectorAll("[data-marcar]"), function (b) {
    b.addEventListener("click", function () {
      var modo = b.getAttribute("data-marcar");
      casillas.forEach(function (c) {
        c.checked = modo === "todas" || (modo === "propuestas" && c.hasAttribute("data-propuesta"));
      });
      contar();
    });
  });
  contar();
})();
