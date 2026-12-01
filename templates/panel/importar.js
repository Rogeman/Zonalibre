// Importar de Facebook (templates/panel/importar.html). Sin JS también funciona: esto añade
// la barra de progreso de la subida, los botones de marcar y la recarga mientras se importa.
(function () {
  "use strict";

  // mientras se importa, la página se recarga sola
  if (document.querySelector("#progreso[data-activo]")) {
    setTimeout(function () { location.reload(); }, 3000);
  }

  // subida con barra de progreso (los zips pueden pesar varios GB)
  var fs = document.getElementById("form-subida");
  if (fs && window.FormData && window.XMLHttpRequest) {
    fs.addEventListener("submit", function (ev) {
      var input = fs.querySelector("input[type=file]");
      if (!input.files.length) return;
      ev.preventDefault();
      var barra = document.getElementById("subida-progreso");
      var estado = document.getElementById("subida-estado");
      var boton = fs.querySelector("button");
      boton.disabled = true;
      barra.hidden = false;
      var mb = function (b) { return (b / 1048576).toFixed(0); };
      var xhr = new XMLHttpRequest();
      xhr.open("POST", fs.action);
      xhr.upload.onprogress = function (e) {
        if (!e.lengthComputable) return;
        barra.value = Math.round(e.loaded * 100 / e.total);
        estado.textContent = "Subidos " + mb(e.loaded) + " de " + mb(e.total) + " MB. No cierres esta página.";
      };
      xhr.onload = function () {
        if (xhr.status >= 200 && xhr.status < 300) {
          estado.textContent = "Subido. Leyendo el zip…";
          location.href = xhr.responseURL || location.href;
          return;
        }
        var msg = "No se ha podido subir (error " + xhr.status + ").";
        try {
          var doc = new DOMParser().parseFromString(xhr.responseText, "text/html");
          var p = doc.querySelector(".error, main p");
          if (p && p.textContent.trim()) msg = p.textContent.trim();
        } catch (e) { /* sin mensaje */ }
        if (xhr.status === 413) msg = "El zip es demasiado grande para subirlo de una vez. Pide la descarga a Facebook en partes más pequeñas.";
        estado.textContent = msg;
        boton.disabled = false;
        barra.hidden = true;
      };
      xhr.onerror = function () {
        estado.textContent = "La subida se ha cortado. Comprueba la conexión y vuelve a intentarlo.";
        boton.disabled = false;
        barra.hidden = true;
      };
      xhr.send(new FormData(fs));
    });
  }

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
