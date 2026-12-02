// «Conecta tu IA»: botones Copiar (la dirección del conector y los ejemplos).
(function () {
  function copiar(texto, boton) {
    var hecho = function () {
      var antes = boton.dataset.antes || boton.textContent;
      boton.dataset.antes = antes;
      boton.classList.add('copiado');
      if (boton.classList.contains('boton-copiar')) boton.textContent = '¡Copiado!';
      else boton.setAttribute('data-aviso', '¡Copiado!');
      setTimeout(function () {
        boton.classList.remove('copiado');
        if (boton.classList.contains('boton-copiar')) boton.textContent = antes;
        boton.removeAttribute('data-aviso');
      }, 1800);
    };
    if (navigator.clipboard && window.isSecureContext) {
      navigator.clipboard.writeText(texto).then(hecho, function () { aMano(texto); hecho(); });
    } else { aMano(texto); hecho(); }
  }
  function aMano(texto) {
    var t = document.createElement('textarea');
    t.value = texto; t.setAttribute('readonly', ''); t.style.position = 'fixed'; t.style.opacity = '0';
    document.body.appendChild(t); t.select();
    try { document.execCommand('copy'); } catch (e) {}
    document.body.removeChild(t);
  }
  document.addEventListener('click', function (e) {
    var b = e.target.closest('[data-copiar],[data-copiar-texto]');
    if (!b) return;
    var texto = b.dataset.copiarTexto;
    if (texto === undefined) { var el = document.querySelector(b.dataset.copiar); texto = el ? el.textContent.trim() : ''; }
    copiar(texto, b);
  });
})();
