const svg = (id, k) => {
  const [, vb, body] = ENGINES[id],
    u = body
      .replace(/id="([^"]+)"/g, `id="$1${k}"`)
      .replace(/url\(#([^)]+)\)/g, `url(#$1${k})`)
      .replace(/href="#([^"]+)"/g, `href="#$1${k}"`);
  return `<svg viewBox="${vb}" aria-hidden="true">${u}</svg>`;
};
const chev =
  '<svg class="chev" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m6 9 6 6 6-6"/></svg>';
const cross =
  '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M18 6 6 18"/><path d="m6 6 12 12"/></svg>';
const arrow =
  '<svg class="arrow" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 12h14"/><path d="m12 5 7 7-7 7"/></svg>';
const plus =
  '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 12h14"/><path d="M12 5v14"/></svg>';
function engMeta(id, k) {
  if (ENGINES[id]) return [ENGINES[id][0], svg(id, k)];
  const c = X().engines.find((e) => e.id === id);
  if (!c) return engMeta('duckduckgo', k);
  let h = 0;
  for (const ch of c.name) h = (h * 31 + ch.charCodeAt(0)) % 360;
  return [
    c.name,
    `<svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="11" fill="hsl(${h} 42% 40%)"/><text x="12" y="16.4" text-anchor="middle" font-family="system-ui,sans-serif" font-weight="700" font-size="12.5" fill="#fff">${esc(c.name[0].toUpperCase())}</text></svg>`,
  ];
}
const curEngine = () =>
  X().active && X().engines.some((e) => e.id === X().active)
    ? X().active
    : ENGINES[homeSettings.search_engine]
      ? homeSettings.search_engine
      : 'duckduckgo';
function renderEngines() {
  const [name, icon] = engMeta(curEngine(), 'b'),
    button = $('engine-btn');
  button.innerHTML = icon + chev;
  button.dataset.tip = name;
  button.setAttribute('aria-label', 'Search engine: ' + name);
  if (!$('engine-pop').hidden) renderEngineList();
}
/* the list is only built while it is open */
function renderEngineList() {
  const pop = $('engine-pop');
  clearNode(pop);
  const ids = [...Object.keys(ENGINES), ...X().engines.map((e) => e.id)],
    cur = curEngine();
  ids.forEach((id) => {
    const [n, ic] = engMeta(id, 'p'),
      b = document.createElement('button');
    b.type = 'button';
    b.className = 'engine-opt' + (id === cur ? ' sel' : '');
    b.dataset.id = id;
    b.setAttribute('aria-label', n);
    b.innerHTML = ic + `<span class="engine-name">${esc(n)}</span>`;
    b.onclick = () => {
      setEngine(id, true);
      popEngine(false);
      $('q').focus();
    };
    pop.appendChild(b);
  });
  const a = document.createElement('button');
  a.type = 'button';
  a.className = 'engine-opt';
  a.setAttribute('aria-label', 'Add search engine');
  a.innerHTML = plus + '<span class="engine-name">Add search engine</span>';
  a.onclick = () => {
    popEngine(false);
    openCustomizer();
    $('sec-search').open = true;
    setTimeout(() => $('ce-name').focus(), 50);
  };
  pop.appendChild(a);
}
function setEngine(id, post) {
  if (id.startsWith('c:')) {
    X().active = id;
  } else {
    X().active = '';
    if (ENGINES[id]) {
      homeSettings.search_engine = draft.search_engine = id;
      if (post) postIpc('engine|' + id);
    }
  }
  renderEngines();
  if (post) liveSave();
}
function popEngine(open) {
  const pop = $('engine-pop');
  if (pop.hidden === !open) return;
  pop.hidden = !open;
  $('engine-btn').setAttribute('aria-expanded', open);
  if (open) {
    renderEngineList();
    (pop.querySelector('.sel') || pop.firstChild).focus({ preventScroll: true });
  } else if (pop.contains(document.activeElement)) $('engine-btn').focus();
}
$('engine-btn').onclick = (e) => {
  e.stopPropagation();
  popEngine($('engine-pop').hidden);
};
document.addEventListener('click', (e) => {
  if (!e.target.closest('.engine')) popEngine(false);
});
function addEngine() {
  const n = $('ce-name').value.trim(),
    u = $('ce-url').value.trim(),
    er = $('ce-error');
  if (!n) {
    er.textContent = 'Give the engine a name.';
    return;
  }
  if (!/^https?:\/\/[^\s]+$/i.test(u) || !u.includes('%s')) {
    er.textContent = 'Enter a web address that includes %s.';
    return;
  }
  if (X().engines.length >= 8) {
    er.textContent = 'You can add up to 8 engines.';
    return;
  }
  er.textContent = '';
  const id = 'c:' + Date.now().toString(36);
  X().engines.push({ id, name: n, url: u });
  X().active = id;
  $('ce-name').value = $('ce-url').value = '';
  renderEngines();
  renderEngList();
  liveSave();
}
function removeEngine(id) {
  const x = X();
  x.engines = x.engines.filter((e) => e.id !== id);
  if (x.active === id) x.active = '';
  renderEngines();
  renderEngList();
  liveSave();
}
function renderEngList() {
  const l = $('engs');
  clearNode(l);
  X().engines.forEach((e) => {
    const r = document.createElement('div');
    r.className = 'eng-row';
    r.innerHTML = `<span>${esc(e.name)}</span>`;
    const b = document.createElement('button');
    b.className = 'rst';
    b.textContent = 'Remove';
    b.onclick = () => removeEngine(e.id);
    r.appendChild(b);
    l.appendChild(r);
  });
}
