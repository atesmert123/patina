window.HOME_SETTINGS={};window.ICON_OPTIONS=[];
const defaultHomeSettings = {
  show_brand: true,
  show_motto: true,
  show_search: true,
  show_shortcuts: false,
  wallpaper: 'theme',
  custom_wallpaper_url: '',
  theme: 'dark',
  toolbar_scale: 1,
  chrome_bottom: false,
  crosshair: 'off',
  ui_style: 'soft',
  app_icon: 'patina_bare',
  toolbar_accent: '#b8d0aa',
  toolbar_opacity: 0.96,
  tab_density: 'comfortable',
  tab_style: 'solid',
  tab_layout: 'horizontal',
  tab_icon_scale: 1,
  toolbar_icon_scale: 1,
  search_engine: 'duckduckgo',
  bookmarks: [],
  top_sites: [],
  extra: {},
  palette: { bg: '#202420', fg: '#eceee6', mut: '#9aa398', line: 'rgba(255,255,255,.1)', acc: '#b8d0aa', on_acc: '#14170f', dark: true },
  palettes: [],
  themes: [],
};
const homeSettings = Object.assign({}, defaultHomeSettings, window.HOME_SETTINGS || {});
let draft = { ...homeSettings };
const $ = (id) => document.getElementById(id),
  postIpc = (m) => {
    try {
      window.ipc.postMessage(m);
    } catch (e) {}
  },
  esc = (t) =>
    String(t).replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]);
function clearNode(node) {
  while (node.firstChild) node.removeChild(node.firstChild);
}
/* extra settings live in homeSettings.extra (one JSON field) and are mirrored to localStorage */
const DX = {
  colors: {},
  layout: {},
  cs: 'line',
  glow: {
    palette: 'off',
    intensity: 0.7,
    blur: 90,
    speed: 50,
    shift: true,
    area: 'outer',
    grain: 0,
    custom: ['#ff6ec7', '#7cf0ff', '#ffe66d'],
  },
  title: { icon: 1.5, gap: 0.24, text: true },
  sb: { style: 'glass', shape: 'round', size: 'comfortable', width: 680, opacity: 0.45 },
  autocorrect: true,
  chrome: {},
  engines: [],
  active: '',
  topSites: true,
  clock: false,
};
/* Fills gaps and copies nested objects, so that edits never reach DX. Unknown keys are kept. */
function normalizeExtra(x) {
  x = x && typeof x === 'object' ? x : {};
  const obj = (value) => (value && typeof value === 'object' && !Array.isArray(value) ? value : {});
  const glow = { ...DX.glow, ...obj(x.glow) };
  const custom = Array.isArray(glow.custom) ? glow.custom : [];
  glow.custom = DX.glow.custom.map((color, i) => custom[i] || color);
  return {
    ...x,
    colors: { ...obj(x.colors) },
    layout: { ...obj(x.layout) },
    cs: x.cs || DX.cs,
    glow,
    title: { ...DX.title, ...obj(x.title) },
    sb: { ...DX.sb, ...obj(x.sb) },
    autocorrect: x.autocorrect !== false,
    chrome: obj(x.chrome),
    engines: Array.isArray(x.engines) ? x.engines.filter((e) => e && e.id && e.name && e.url).slice(0, 8) : [],
    active: x.active || '',
    topSites: x.topSites !== false,
    clock: x.clock === true,
  };
}
{
  let saved = homeSettings.extra;
  if (!saved || !Object.keys(saved).length)
    try {
      saved = JSON.parse(localStorage.getItem('patina_extra') || 'null');
    } catch (e) {}
  homeSettings.extra = normalizeExtra(saved);
}
const X = () => homeSettings.extra;
/* Heavy parts of the page wait as inert text in <script type="text/plain">. Each is read once. */
function lazyText(id) {
  const node = $('lazy-' + id);
  const text = node ? node.textContent.trim() : '';
  if (node) node.remove();
  return text;
}
let panelBuilt = false;
