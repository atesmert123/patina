/* glow, grain, layout */
const PALS = {
  aurora: ['#38f2a8', '#3aa6ff', '#7b6cff', '#1fe0c8', '#9dffcf', '#4d7cff'],
  rainbow: ['#ff4d4d', '#ffa31a', '#ffe14d', '#3ddc84', '#3aa0ff', '#a463ff'],
  pastel: ['#ffd1dc', '#c9e8ff', '#e4d6ff', '#d3f5dd', '#fff0bf', '#ffd9c7'],
  sunset: ['#ff8a5b', '#ff4f79', '#ffb86b', '#9a4fb0', '#ffd36e', '#ff6a4d'],
  ocean: ['#1fd1f9', '#2f6bff', '#00c9a7', '#6ae3ff', '#1b4bff', '#27e6d0'],
  neon: ['#ff2bd6', '#00f0ff', '#b6ff00', '#ff7a00', '#8a2bff', '#00ff9d'],
  ember: ['#ff5a1f', '#ffb347', '#d6336c', '#ffd9a0', '#ff7b54', '#c1121f'],
  mono: ['#ffffff', '#9aa0a6', '#d8dce0', '#6b7075', '#ffffff', '#b8bcc0'],
  patina: ['#2f7d70', '#7fb3a5', '#9c542c', '#d6e8df', '#3f9a8a', '#c27a4c'],
};
const PNAMES = {
  aurora: 'Aurora',
  rainbow: 'Rainbow',
  pastel: 'Pastel',
  sunset: 'Sunset',
  ocean: 'Ocean',
  neon: 'Neon',
  ember: 'Ember',
  mono: 'Mono',
  patina: 'Patina',
  custom: 'Custom',
};
const palCols = (g) => (g.palette === 'custom' ? [...g.custom, ...g.custom] : PALS[g.palette]);
function applyGlow() {
  const g = X().glow,
    el = $('glow'),
    cols = palCols(g),
    bd = document.body;
  if (!cols) {
    el.style.display = 'none';
    el.style.opacity = 0;
  } else {
    cols.forEach((c, i) => bd.style.setProperty('--g' + (i + 1), c));
    el.style.display = 'block';
    el.style.opacity = g.intensity;
  }
  bd.classList.toggle('glowing', !!cols);
  $('grain').style.display = g.grain > 0 ? 'block' : '';
  el.classList.toggle('full', g.area === 'full');
  el.classList.toggle('shift', !!g.shift);
  el.classList.toggle('paused', !g.speed);
  bd.style.setProperty('--gblur', g.blur + 'px');
  bd.style.setProperty('--gspeed', 70 - g.speed * 0.62 + 's');
  bd.style.setProperty('--grain', g.grain);
  wake();
}
function renderPals() {
  const p = $('pals'),
    g = X().glow;
  clearNode(p);
  ['off', ...Object.keys(PALS), 'custom'].forEach((id) => {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'pal' + (g.palette === id ? ' sel' : '') + (id === 'off' ? ' off' : '');
    b.textContent = id === 'off' ? 'Off' : PNAMES[id];
    const cols = id === 'off' ? null : id === 'custom' ? g.custom : PALS[id];
    if (cols) {
      b.style.background = `linear-gradient(90deg,${cols.slice(0, 4).join(',')})`;
      const l = cols.slice(0, 4).reduce((a, c) => a + lum(rgb(c)), 0) / 4;
      if (l > 0.62) b.classList.add('dk');
    }
    b.onclick = () => {
      g.palette = id;
      $('gcustom').hidden = id !== 'custom';
      renderPals();
      paint(draft);
      liveSave();
    };
    p.appendChild(b);
  });
}
function syncGlow() {
  const g = X().glow;
  renderPals();
  $('gcustom').hidden = g.palette !== 'custom';
  [0, 1, 2].forEach((i) => ($('gc' + i).value = g.custom[i]));
  $('g-area').value = g.area;
  $('g-int').value = g.intensity;
  $('g-blur').value = g.blur;
  $('g-speed').value = g.speed;
  $('g-shift').checked = !!g.shift;
  $('g-grain').value = g.grain;
}
function wireGlow() {
  [0, 1, 2].forEach(
    (i) =>
      ($('gc' + i).oninput = () => {
        X().glow.custom[i] = $('gc' + i).value;
        renderPals();
        paint(draft);
        liveSave();
      }),
  );
  $('g-area').onchange = () => {
    X().glow.area = $('g-area').value;
    paint(draft);
    liveSave();
  };
  $('g-shift').onchange = () => {
    X().glow.shift = $('g-shift').checked;
    paint(draft);
    liveSave();
  };
  [
    ['g-int', 'intensity'],
    ['g-blur', 'blur'],
    ['g-speed', 'speed'],
    ['g-grain', 'grain'],
  ].forEach(
    ([id, k]) =>
      ($(id).oninput = () => {
        X().glow[k] = Number($(id).value);
        paint(draft);
        liveSave();
      }),
  );
}
