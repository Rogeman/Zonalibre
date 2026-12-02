// Fecha de publicación del editor: con una fecha futura el botón dice «Programar».
(function () {
  var campo = document.getElementById("fecha");
  var boton = document.getElementById("boton-publicar");
  if (!campo || !boton) return;
  function mirar() {
    // datetime-local va en la hora del aparato; para el botón basta (el servidor la lee en hora de España)
    var v = campo.value ? new Date(campo.value) : null;
    boton.textContent = v && v.getTime() > Date.now() ? "Programar" : boton.dataset.normal;
  }
  campo.addEventListener("input", mirar);
  campo.addEventListener("change", mirar);
  mirar();
})();
