// «✏️ Editar · 🗑 Borrar» junto a cada entrada, solo para quien puede editarla (dueño o autor del
// blog, como en el panel). Las páginas son estáticas e iguales para todos: este script pregunta al
// panel (una petición; con CORS solo para el propio blog y la cookie de sesión del panel) y, si no
// hay sesión o permiso, no hace nada visible. Ver src/web/editar.rs.
// Entradas de la página: los <article data-post-id> de los temas y, en las páginas de una entrada,
// data-post en este <script> (también con plantillas de Movable Type). Las que añade el scroll
// continuo al bajar se miran al llegar (sin otra petición si se pueden editar todas).
(function () {
  "use strict";
  var yo = document.currentScript;
  if (!yo || !window.fetch || !window.URL || !document.querySelector) return;
  var blog = yo.getAttribute("data-blog");
  var panel;
  try { panel = new URL(yo.src).origin; } catch (e) { return; }
  if (!blog) return;
  var pagina = yo.getAttribute("data-post");

  var permiso = null; // {todos, ids, token} si hay sesión con algún permiso en el blog
  var hechos = {};    // elementos ya mirados (por id de entrada y elemento)
  var pidiendo = false, pendientes = [];

  // [{id, el}] de las entradas de un trozo de la página que aún no tienen botones
  function entradas(raiz) {
    var r = [];
    var arts = raiz.querySelectorAll ? raiz.querySelectorAll("[data-post-id]") : [];
    for (var i = 0; i < arts.length; i++) r.push({ id: arts[i].getAttribute("data-post-id"), el: arts[i] });
    if (raiz.getAttribute && raiz.getAttribute("data-post-id")) r.push({ id: raiz.getAttribute("data-post-id"), el: raiz });
    return r.filter(function (e) {
      if (!/^[0-9]{1,12}$/.test(e.id) || e.el.zlEditar) return false;
      e.el.zlEditar = true;
      return true;
    });
  }

  function pedir(lista) {
    var ids = [];
    lista.forEach(function (e) { if (ids.indexOf(e.id) < 0) ids.push(e.id); });
    if (!ids.length) return;
    pidiendo = true;
    fetch(panel + "/api/puedo-editar?blog=" + encodeURIComponent(blog) + "&posts=" + ids.slice(0, 100).join(","), {
      credentials: "include",
      cache: "no-store",
    })
      .then(function (r) { return r.ok ? r.json() : {}; })
      .then(function (j) {
        pidiendo = false;
        if (!j || !j.token) { permiso = false; return; } // sin sesión o sin permiso: nada, nunca
        if (!permiso) permiso = { todos: !!j.todos, ids: {}, token: j.token };
        (j.ids || []).forEach(function (id) { permiso.ids[id] = true; });
        lista.forEach(poner);
        var p = pendientes; pendientes = [];
        if (p.length) llegan(p);
      })
      .catch(function () { pidiendo = false; permiso = false; });
  }

  function puede(id) { return permiso && (permiso.todos || permiso.ids[id]); }

  function boton(texto, etiqueta) {
    var b = document.createElement(etiqueta);
    b.textContent = texto;
    b.style.cssText = "display:inline-flex;align-items:center;min-height:36px;padding:4px 12px;border:1px solid currentColor;border-radius:999px;background:transparent;color:inherit;font:inherit;line-height:1.2;text-decoration:none;cursor:pointer;opacity:.75";
    return b;
  }

  function poner(e) {
    if (!puede(e.id) || !e.el.isConnected) return;
    var barra = document.createElement("div");
    barra.className = "zl-editar";
    barra.setAttribute("data-nosnippet", "");
    barra.style.cssText = "display:flex;flex-wrap:wrap;gap:8px;margin:8px 0;font:14px/1.2 system-ui,-apple-system,sans-serif;clear:both";
    var editar = boton("✏️ Editar", "a");
    editar.href = panel + "/b/" + encodeURIComponent(blog) + "/post/" + e.id + "?volver=1";
    var borrar = boton("🗑 Borrar", "button");
    borrar.type = "button";
    borrar.addEventListener("click", function () { quitar(e, borrar); });
    barra.appendChild(editar);
    barra.appendChild(borrar);
    // debajo de la fecha (o del título) de la entrada; en la página de una entrada con plantilla
    // de MT, al principio de la página (el marcado es libre)
    var ancla = e.el === document.body ? null : e.el.querySelector(".fecha") || e.el.querySelector("h1, h2");
    if (ancla && ancla.parentNode) ancla.parentNode.insertBefore(barra, ancla.nextSibling);
    else e.el.insertBefore(barra, e.el.firstChild);
  }

  // Tras borrar: en la página de esa entrada, a la portada; en la portada, categorías o entradas
  // traídas por el scroll continuo, la entrada se desvanece y se quita sin recargar (sigues donde
  // estabas). El servidor ya ha regenerado el blog y purgado la caché: al recargar no vuelve.
  function desaparecer(el) {
    var duro = el.offsetHeight;
    el.style.overflow = "hidden";
    el.style.maxHeight = duro + "px";
    el.style.transition = "opacity .25s ease, transform .25s ease, max-height .3s ease .2s, margin .3s ease .2s, padding .3s ease .2s";
    el.offsetHeight; // fija el punto de partida antes de animar
    el.style.opacity = "0";
    el.style.transform = "scale(.97)";
    el.style.maxHeight = "0px";
    el.style.marginTop = el.style.marginBottom = "0px";
    el.style.paddingTop = el.style.paddingBottom = "0px";
    var hecho = false;
    function fuera() { if (!hecho) { hecho = true; el.remove(); } }
    el.addEventListener("transitionend", function (ev) { if (ev.target === el && ev.propertyName === "max-height") fuera(); });
    setTimeout(fuera, 700); // por si no llega transitionend (pestaña en segundo plano, sin transiciones)
  }

  function quitar(e, b) {
    var id = e.id;
    if (!confirm("¿Borrar esta entrada y sus comentarios? No se puede deshacer.")) return;
    b.disabled = true;
    b.textContent = "Borrando…";
    var datos = "blog=" + encodeURIComponent(blog) + "&id=" + encodeURIComponent(id) + "&token=" + encodeURIComponent(permiso.token);
    fetch(panel + "/api/borrar-entrada", {
      method: "POST",
      credentials: "include",
      headers: { "Content-Type": "application/x-www-form-urlencoded" },
      body: datos,
    })
      .then(function (r) { return r.json().then(function (j) { return { ok: r.ok, j: j }; }); })
      .then(function (x) {
        if (!x.ok || !x.j.ok) throw new Error((x.j && x.j.error) || "error");
        if (e.el === document.body || id === pagina || !e.el.isConnected) location.href = x.j.portada || "/";
        else desaparecer(e.el);
      })
      .catch(function (err) {
        b.disabled = false;
        b.textContent = "🗑 Borrar";
        alert("No se pudo borrar: " + (err && err.message !== "error" ? err.message : "inténtalo desde el panel."));
      });
  }

  // entradas que llegan con el scroll continuo
  function llegan(lista) {
    if (permiso === false || !lista.length) return;
    if (pidiendo || permiso === null) { pendientes = pendientes.concat(lista); return; }
    if (permiso.todos) { lista.forEach(poner); return; }
    pedir(lista);
  }

  var inicio = entradas(document);
  if (pagina && /^[0-9]{1,12}$/.test(pagina) && !inicio.some(function (e) { return e.id === pagina; })) {
    inicio.push({ id: pagina, el: document.body });
  }
  if (!inicio.length) return; // sin entradas en la página: ni se pregunta
  pedir(inicio);

  if ("MutationObserver" in window) {
    new MutationObserver(function (ms) {
      if (permiso === false) return;
      var nuevas = [];
      ms.forEach(function (m) {
        for (var i = 0; i < m.addedNodes.length; i++) {
          var n = m.addedNodes[i];
          if (n.nodeType === 1 && !(n.classList && n.classList.contains("zl-editar"))) nuevas = nuevas.concat(entradas(n));
        }
      });
      llegan(nuevas);
    }).observe(document.body, { childList: true, subtree: true });
  }
})();
