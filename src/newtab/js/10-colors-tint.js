/* element colors */
const COLORS = [
  ['brand', 'Patina title', '#f0f1eb'],
  ['motto', 'Motto', '#b4b8af'],
  ['searchbg', 'Search bar fill', '#202420'],
  ['searchtext', 'Search text', '#f0f1eb'],
  ['accent', 'Accent and focus ring', '#b8d0aa'],
  ['chips', 'Bookmark chips', '#10130f'],
  ['cat', 'Wallpaper cat', '#ffffff'],
];
function renderColors() {
  const c = $('colors');
  clearNode(c);
  COLORS.forEach(([k, n, d]) => {
    const r = document.createElement('div');
    r.className = 'row';
    r.innerHTML = `<span>${n}</span>`;
    const w = document.createElement('div');
    w.className = 'cr';
    const i = document.createElement('input');
    i.type = 'color';
    i.className = 'swatch';
    i.value = X().colors[k] || d;
    i.setAttribute('aria-label', n);
    const b = document.createElement('button');
    b.className = 'rst';
    b.textContent = 'Reset';
    b.hidden = !X().colors[k];
    i.oninput = () => {
      X().colors[k] = i.value;
      b.hidden = false;
      paint(draft);
      liveSave();
    };
    b.onclick = () => {
      delete X().colors[k];
      i.value = d;
      b.hidden = true;
      paint(draft);
      liveSave();
    };
    w.append(i, b);
    r.appendChild(w);
    c.appendChild(r);
  });
  const h = document.createElement('p');
  h.className = 'helper';
  h.textContent = 'Colors you set override the theme and wallpaper. Reset puts the default back.';
  c.appendChild(h);
}
const rgb = (h) => {
  const m = /^#?([\da-f]{2})([\da-f]{2})([\da-f]{2})/i.exec(h || '');
  return m ? [1, 2, 3].map((i) => parseInt(m[i], 16)) : [15, 19, 14];
};

const lum = (c) => (0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]) / 255;
/* The panel wears the theme's colours, like the menus and Settings. */
function tintPanel(P) {
  if (!panelBuilt) return;
  const p = $('customizer').style,
    set = (k, v) => p.setProperty(k, v);
  set('--pbg', P.bg);
  set('--pctl', P.dark ? `color-mix(in srgb, #000 16%, ${P.bg})` : '#fff');
  set('--pline', P.line);
  set('--phov', `color-mix(in srgb, ${P.fg} 8%, transparent)`);
  set('--pfg', P.fg);
  set('--pmut', P.mut);
  set('--perr', P.dark ? '#f2938b' : '#b3372c');
  set('--pacc', P.acc);
  set('--pon', P.on_acc);
  p.colorScheme = P.dark ? 'dark' : 'light';
}
let probeTok = 0;
/* Is a picture light or dark? Decides the colour of the text on it. */
let probed = ['', 'dark'];
function probe(url) {
  if (probed[0] === url) return;
  const tok = ++probeTok,
    im = new Image();
  im.onload = () => {
    if (tok !== probeTok) return;
    try {
      const c = document.createElement('canvas');
      c.width = c.height = 16;
      const x = c.getContext('2d');
      x.drawImage(im, 0, 0, 16, 16);
      const d = x.getImageData(0, 0, 16, 16).data;
      let sum = 0;
      for (let i = 0; i < d.length; i += 4) sum += lum([d[i], d[i + 1], d[i + 2]]);
      probed = [url, sum / (d.length / 4) > 0.62 ? 'light' : 'dark'];
      paint(panelOpen() ? draft : homeSettings);
    } catch (e) {}
  };
  im.src = url;
}
