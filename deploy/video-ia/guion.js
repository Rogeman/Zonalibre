// Subtítulos (los mismos que la pista VTT)
const SUBS = [
  [0.3, 4.4, "Tu IA puede trabajar en tu blog.<br>Mira lo que puede hacer."],
  [4.8, 13.3, "Le pides una entrada con tus fotos…<br><b>y aparece publicada.</b>"],
  [13.7, 21.8, "Le pides colores otoñales…<br><b>y tu blog cambia de aspecto.</b>"],
  [22.2, 30.3, "Le das una foto de tu perro…<br><b>y la pone de cabecera.</b>"],
  [30.7, 38.8, "Le pides que conteste los comentarios…<br><b>y quedan respondidos.</b>"],
  [39.2, 43.3, "Conectarla es fácil. <b>1.</b> En el panel,<br>pulsa <b>«Conecta tu IA»</b>."],
  [43.6, 47.3, "<b>2.</b> Pulsa <b>«Copiar»</b>."],
  [47.6, 52.8, "<b>3.</b> En Claude, ve a <b>Conectores</b>.<br>Pulsa <b>+</b> y <b>«Añadir conector personalizado»</b>."],
  [53.1, 58.3, "<b>4.</b> Escribe <b>zonalibre</b>, pega la dirección<br>y pulsa <b>«Añadir»</b>."],
  [58.6, 64.8, "<b>5.</b> Pulsa <b>«Conectar»</b>.<br>Elige tu blog y pulsa <b>«Autorizar»</b>."],
  [65.2, 72.8, "<b>6.</b> ¡Listo! Ahora pídele lo que quieras."],
  [73.2, 79.8, "Pruébalo: en el panel, <b>«Conecta tu IA»</b>."],
];
window.SUBS = SUBS;
const DUR = 80;
const $ = s => document.querySelector(s);
const cl = (x,a=0,b=1) => Math.max(a, Math.min(b, x));
const seg = (t,a,b) => cl((t-a)/(b-a));
const ease = x => x<.5 ? 2*x*x : 1-Math.pow(-2*x+2,2)/2;
const pop = x => { const c1=1.70158, c3=c1+1; return x<=0?0:x>=1?1:1+c3*Math.pow(x-1,3)+c1*Math.pow(x-1,2); };
const mezcla = (a,b,x) => { // dos colores #rrggbb
  const p = h => [1,3,5].map(i => parseInt(h.slice(i,i+2),16));
  const A=p(a), B=p(b); return 'rgb(' + A.map((v,i)=>Math.round(v+(B[i]-v)*x)).join(',') + ')'; };
function centroDe(sel){ const r = $(sel).getBoundingClientRect(); return [r.left + r.width/2, r.top + r.height/2]; }
function toque(t, sel, tToque){
  const d = $('#dedo'), o = $('#onda');
  const llega = seg(t, tToque-0.7, tToque-0.15), va = seg(t, tToque+0.35, tToque+0.7);
  if (t < tToque-0.7 || t > tToque+0.7) return false;
  const [x,y] = centroDe(sel);
  d.style.left = (x + 60*(1-ease(llega))) + 'px'; d.style.top = (y + 90*(1-ease(llega))) + 'px';
  d.style.transform = `scale(${t>tToque-0.08 && t<tToque+0.15 ? 0.82 : 1})`;
  d.style.opacity = ease(llega)*(1-va);
  const on = seg(t, tToque, tToque+0.55);
  o.style.left = x+'px'; o.style.top = y+'px';
  o.style.transform = `scale(${1+on*1.6})`; o.style.opacity = on>0 && on<1 ? (1-on) : 0;
  return true;
}
function escribir(t, a, b, texto){ return texto.slice(0, Math.round(seg(t,a,b)*texto.length)); }

// un ejemplo: frase escrita (a+0.5 → a+2.6), herramienta (a+3), cambio antes→después (a+3.8 → a+4.8)
function ejemplo(t, id, a, frase){
  $('#'+id+'f').textContent = escribir(t, a+0.5, a+2.6, frase);
  const adj = document.querySelectorAll('#'+id+'adj img');
  adj.forEach((im,i) => { const x = seg(t, a+2.7+i*0.15, a+3.0+i*0.15); im.style.opacity = x; im.style.transform = `scale(${0.7+0.3*pop(x)})`; });
  const h = $('#'+id+'h'); h.style.opacity = t>=a+3 && t<a+5.2 ? Math.min(seg(t,a+3,a+3.3), 1-seg(t,a+4.9,a+5.2)) : 0;
  const c = ease(seg(t, a+3.8, a+4.8));
  const ea = $('#'+id+'ea'), ed = $('#'+id+'ed');
  if (ea){ ea.style.opacity = 1-c; ed.style.opacity = c; ed.style.transform = `scale(${0.8+0.2*pop(seg(t,a+3.8,a+4.4))})`; }
  return c;
}

function pasos(T){ // la animación de los pasos, en el tiempo de la primera versión (5.6 → 43)
  let dedo = false;
  const late = T>6.5 && T<9.3 ? 1+0.06*Math.sin((T-6.5)*6) : 1;
  $('#b-ia').style.transform = `scale(${late * (T>9.32&&T<9.55?0.92:1)})`;
  $('#b-ia').style.boxShadow = T>6.5 && T<11.6 ? `0 0 0 ${8+6*Math.sin(T*5)}px rgba(178,65,46,.25)` : 'none';
  dedo = toque(T,'#b-ia',9.4) || dedo;
  dedo = toque(T,'#b-copiar',15.2) || dedo;
  const cp = T>=15.25; $('#b-copiar').textContent = cp ? '✓ ¡Copiado!' : 'Copiar'; $('#b-copiar').classList.toggle('verde', cp);
  dedo = toque(T,'#lado-con',21) || dedo;
  $('#lado-con').classList.toggle('sel', T>=21.05);
  dedo = toque(T,'#b-mas',23) || dedo;
  const m = $('#menu'); m.style.opacity = T>=23.1 ? seg(T,23.1,23.4) : 0;
  m.style.transform = `translateY(${(1-seg(T,23.1,23.4))*-12}px)`;
  $('#m-perso').classList.toggle('hl', T>=24.3);
  dedo = toque(T,'#m-perso',24.9) || dedo;
  $('#modal').style.transform = `scale(${0.92+0.08*pop(seg(T,26.5,27.1))})`;
  const nom = escribir(T,27.4,29,'zonalibre');
  $('#in-nombre').innerHTML = nom + (T>27.2 && T<29.6 && Math.floor(T*2.5)%2==0 ? '<span class="caret"></span>' : '');
  $('#in-nombre').classList.toggle('foco', T>27.2 && T<29.6);
  $('#in-url').classList.toggle('foco', T>29.6 && T<32.2);
  $('#pegar').style.opacity = T>29.8 && T<30.7 ? 1 : 0;
  dedo = toque(T,'#pegar',30.5) || dedo;
  $('#in-url').textContent = T>=30.55 ? 'https://panel.zonalibre.org/mcp' : '';
  dedo = toque(T,'#b-anadir',32.6) || dedo;
  const cambio = seg(T,37,37.5);
  $('#e6a').style.opacity = 1-cambio; $('#e6b').style.opacity = cambio;
  $('#e6b').style.transform = `translateX(${(1-ease(cambio))*80}px)`;
  dedo = toque(T,'#b-conectar',36.3) || dedo;
  dedo = toque(T,'#b-autorizar',40.6) || dedo;
  const aut = T>=40.65; $('#b-autorizar').textContent = aut ? '✓ Autorizado' : 'Autorizar'; $('#b-autorizar').classList.toggle('verde', aut);
  return dedo;
}
// tiempos de los pasos: [nuevo inicio, nuevo fin, viejo inicio, viejo fin]
const TRAMOS = [[39,43.5,5.6,12],[43.5,47.5,12,19],[47.5,53,19,26.5],[53,58.5,26.5,34],[58.5,65,34,43]];
function aViejo(t){ for (const [na,nb,oa,ob] of TRAMOS) if (t>=na && t<nb) return oa + (t-na)*(ob-oa)/(nb-na); return -1; }

function render(t){
  document.querySelectorAll('.escena').forEach(e => {
    const a=+e.dataset.a, b=+e.dataset.b;
    const op = Math.min(seg(t,a,a+0.45), 1-seg(t,b-0.35,b));
    e.style.opacity = (t>=a && t<b) ? op : 0;
    e.style.transform = `translateY(${(1-ease(seg(t,a,a+0.5)))*24}px)`;
  });
  const s = SUBS.find(x => t>=x[0] && t<x[1]), sub=$('#sub');
  if (s){ sub.innerHTML = '<div>'+s[2]+'</div>'; sub.style.opacity = Math.min(seg(t,s[0],s[0]+0.25), 1-seg(t,s[1]-0.2,s[1])); } else sub.style.opacity = 0;

  $('#e1i').style.transform = `translateX(-50%) scale(${1+0.03*seg(t,0,4.6)})`;

  // ejemplo 1: la entrada nueva entra por arriba y empuja a la vieja
  let c = ejemplo(t,'x1',4.6,'«Escribe una entrada sobre mi viaje a Asturias con estas notas y estas fotos»');
  $('#x1nuevo').style.transform = `translateY(${(1-c)*-330}px)`; $('#x1nuevo').style.opacity = c;
  $('#x1viejo').style.transform = `translateY(${c*330}px)`;
  // ejemplo 2: de azul y blanco a otoño
  c = ejemplo(t,'x2',13.5,'«Pon mi blog con colores otoñales»');
  $('#x2cab').style.background = `linear-gradient(135deg, ${mezcla('#2f5f8a','#a4471f',c)}, ${mezcla('#5b8fbf','#d08a35',c)})`;
  $('#x2cuerpo').style.background = mezcla('#ffffff','#f6ead8',c);
  $('#x2t').style.color = mezcla('#22231f','#6b3416',c);
  $('#x2en').style.color = mezcla('#2f5f8a','#a4471f',c);
  document.querySelectorAll('.x2l').forEach(l => l.style.background = mezcla('#ece8de','#ead2ae',c));
  // ejemplo 3: la foto del perro entra en la cabecera de izquierda a derecha
  c = ejemplo(t,'x3',22,'«Pon esta foto de mi perro como cabecera de mi blog»');
  $('#x3foto').style.clipPath = `inset(0 ${100-100*c}% 0 0)`;
  // ejemplo 4: las respuestas aparecen una a una
  ejemplo(t,'x4',30.5,'«Responde con cariño a los comentarios pendientes»');
  [1,2,3].forEach(i => {
    const x = ease(seg(t, 34.2+i*0.7, 34.8+i*0.7));
    const r = $('#c'+i+'r'); r.style.opacity = x; r.style.maxHeight = (x*90)+'px';
    const e = $('#c'+i+'e'); const ok = x>0.5; e.textContent = ok ? 'Respondido ✓' : 'Pendiente'; e.classList.toggle('ok', ok);
  });

  // pasos
  const T = aViejo(t);
  const dedo = T >= 0 ? pasos(T) : false;

  // repaso: las cuatro tarjetas entran una a una
  [1,2,3,4].forEach(i => { const x = seg(t, 65.3+i*0.45, 65.8+i*0.45); const el=$('#t'+i);
    el.style.opacity = x; el.style.transform = `scale(${0.85+0.15*pop(x)})`; });

  if (!dedo){ $('#dedo').style.opacity = 0; $('#onda').style.opacity = 0; }
}
window.render = render; window.DUR = DUR;
const q = new URLSearchParams(location.search);
if (q.has('t')) render(+q.get('t'));
else if (!q.has('grabar')) { const t0 = performance.now(); (function f(){ render(((performance.now()-t0)/1000)%DUR); requestAnimationFrame(f); })(); }
