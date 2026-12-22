function collect() {
  draft.show_brand = $('show-brand').checked;
  draft.show_motto = $('show-motto').checked;
  draft.show_search = $('show-search').checked;
  draft.show_shortcuts = $('show-shortcuts').checked;
  draft.toolbar_scale = Number($('toolbar-scale').value);
  draft.crosshair = $('crosshair').value;
  draft.ui_style = $('ui-style').value;
  draft.toolbar_accent = $('toolbar-accent').value;
  draft.toolbar_opacity = Number($('toolbar-opacity').value);
  draft.tab_density = $('tab-density').value;
  draft.tab_style = $('tab-style').value;
  draft.tab_layout = $('tab-layout').value;
  draft.tab_icon_scale = Number($('tab-icon-scale').value);
  draft.toolbar_icon_scale = Number($('toolbar-icon-scale').value);
}
let saveTimer = 0;
/* Sliders fire many times a second and the message can hold a whole wallpaper, so it is sent once
   things settle; flushSave() sends it right away when the page may go away. */
function liveSave() {
  lastLocalSave = Date.now();
  if (panelBuilt) collect();
  Object.assign(homeSettings, draft, { extra: homeSettings.extra });
  clearTimeout(saveTimer);
  saveTimer = setTimeout(flushSave, 150);
}
function flushSave() {
  if (!saveTimer) return;
  clearTimeout(saveTimer);
  saveTimer = 0;
  lastLocalSave = Date.now();
  try {
    localStorage.setItem('patina_extra', JSON.stringify(homeSettings.extra));
  } catch (e) {}
  const { top_sites, palette, palettes, themes, theme, ...rest } = homeSettings; // native owns these
  postIpc('home-settings|' + JSON.stringify(rest));
}
addEventListener('pagehide', flushSave);
const CHROME_DEFAULTS = { radius: 11, tabMax: 230, font: 13, close: 'hover', marker: 'underline', url: 'full', omni: 'full', btn: 'rounded', favicons: true, anim: true, shadow: true };
const CHROME_BUTTONS = ['zoom', 'pip', 'shield', 'split', 'star'];
function fillChrome() {
  const saved = X().chrome || {};
  const c = Object.assign({}, CHROME_DEFAULTS, saved);
  const hide = saved.hide || {};
  $('c-radius').value = c.radius; $('c-tabmax').value = c.tabMax; $('c-font').value = c.font;
  $('c-close').value = c.close; $('c-marker').value = c.marker; $('c-url').value = c.url;
  $('c-omni').value = c.omni; $('c-btn').value = c.btn;
  $('c-favicons').checked = c.favicons !== false; $('c-anim').checked = c.anim !== false; $('c-shadow').checked = c.shadow !== false;
  CHROME_BUTTONS.forEach(k => { $('c-show-' + k).checked = hide[k] !== true; });
}
function setChrome() {
  const c = {
    radius: Number($('c-radius').value), tabMax: Number($('c-tabmax').value), font: Number($('c-font').value),
    close: $('c-close').value, marker: $('c-marker').value, url: $('c-url').value, omni: $('c-omni').value, btn: $('c-btn').value,
    favicons: $('c-favicons').checked, anim: $('c-anim').checked, shadow: $('c-shadow').checked, hide: {},
  };
  const prev = X().chrome || {};
  c.hide = Object.assign({}, prev.hide || {});
  CHROME_BUTTONS.forEach(k => { if ($('c-show-' + k).checked) delete c.hide[k]; else c.hide[k] = true; });
  X().chrome = Object.assign({}, prev, c);
  liveSave();
}
function resetChrome() {
  X().chrome = {};
  fillChrome();
  liveSave();
}
function fill() {
  if (!panelBuilt) return;
  fillChrome();
  $('toolbar-accent').value = draft.toolbar_accent || '#b8d0aa';
  $('toolbar-opacity').value = String(draft.toolbar_opacity || 0.96);
  $('tab-density').value = draft.tab_density || 'comfortable';
  $('tab-style').value = draft.tab_style || 'solid';
  $('tab-layout').value = draft.tab_layout || 'horizontal';
  $('tab-icon-scale').value = String(draft.tab_icon_scale || 1);
  $('toolbar-icon-scale').value = String(draft.toolbar_icon_scale || 1);
  updateIconChoice();
  $('show-brand').checked = draft.show_brand;
  $('show-motto').checked = draft.show_motto;
  $('show-search').checked = draft.show_search;
  $('show-shortcuts').checked = !!draft.show_shortcuts;
  $('show-top').checked = X().topSites;
  $('show-clock').checked = X().clock;
  $('toolbar-scale').value = String(draft.toolbar_scale || 1);
  $('crosshair').value = draft.crosshair || 'off';
  $('ui-style').value = draft.ui_style || 'soft';
  setPosition(!!draft.chrome_bottom);
  const sb = X().sb;
  $('sb-style').value = sb.style;
  $('sb-shape').value = sb.shape;
  $('sb-size').value = sb.size;
  $('sb-width').value = sb.width;
  $('sb-opacity').value = sb.opacity;
  $('autocorrect').checked = X().autocorrect;
  $('error').textContent = '';
  renderColors();
  renderThemes();
  renderEngList();
  wview = null;
  syncTitle();
  syncGlow();
}
/* The panel's markup, styles and images do not exist until it is first opened. */
function buildPanel() {
  if (panelBuilt) return;
  const style = document.createElement('style');
  style.textContent = lazyText('panel-css');
  document.head.appendChild(style);
  document.body.insertAdjacentHTML('beforeend', lazyText('panel'));
  panelBuilt = true;
  const panel = $('customizer');
  panel.addEventListener('click', (e) => {
    if (e.target === panel) closeCustomizer();
  });
  const saveOn = (selector, save) =>
    panel.querySelectorAll(selector).forEach((el) => el.addEventListener(/^(range|color)$/.test(el.type) ? 'input' : 'change', save));
  saveOn('[data-save]', () => {
    liveSave();
    paint(draft);
  });
  saveOn('[data-chrome]', setChrome);
  $('show-top').onchange = () => {
    X().topSites = $('show-top').checked;
    paint(draft);
    liveSave();
  };
  $('show-clock').onchange = () => {
    X().clock = $('show-clock').checked;
    paint(draft);
    liveSave();
  };
  loadGallery();
  wireWallpapers();
  wireSearchTitle();
  wireGlow();
  renderAppIcons();
}
const ACTIONS = {
  closeCustomizer: () => closeCustomizer(),
  editStart: () => setEdit(true),
  editDone: () => setEdit(false),
  resetLayout: () => resetLayout(),
  addEngine: () => addEngine(),
  resetChrome: () => resetChrome(),
  editThemes: () => openUrl('patina://settings/appearance'),
  positionTop: () => (setPosition(false), liveSave()),
  positionBottom: () => (setPosition(true), liveSave()),
};
document.addEventListener('click', (e) => {
  const el = e.target.closest && e.target.closest('[data-act]');
  if (el && ACTIONS[el.dataset.act]) ACTIONS[el.dataset.act]();
});
$('customize').onclick = () => openCustomizer();
const panelOpen = () => panelBuilt && !$('customizer').hidden;
function openCustomizer() {
  buildPanel();
  const c = $('customizer');
  clearTimeout(closeTimer);
  c.classList.remove('closing');
  draft = { ...homeSettings };
  fill();
  paint(draft);
  c.querySelectorAll('.panel>details').forEach((d, i) => d.style.setProperty('--n', i));
  wview = null;
  renderWalls(true);
  c.hidden = false;
  document.querySelector('main').inert = $('customize').inert = true;
  c.querySelector('.close').focus({ preventScroll: true });
}
let closeTimer = 0;
function closeCustomizer() {
  if (!panelOpen()) return;
  const c = $('customizer');
  if (c.classList.contains('closing')) return;
  liveSave();
  flushSave();
  c.classList.add('closing');
  closeTimer = setTimeout(() => {
    c.hidden = true;
    c.classList.remove('closing');
  }, 200);
  document.querySelector('main').inert = $('customize').inert = false;
  $('customize').focus({ preventScroll: true });
  draft = { ...homeSettings };
  paint(homeSettings);
}
function setPosition(bottom) {
  draft.chrome_bottom = bottom;
  if (!panelBuilt) return;
  $('position-top').classList.toggle('selected', !bottom);
  $('position-bottom').classList.toggle('selected', bottom);
}
