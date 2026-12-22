/* Patina re-sends saved settings to every New Tab after each save, including the tab that just saved.
   Applying that echo while the panel is open (or right after a change) rebuilt the panel mid-use:
   wallpaper folders reset, colour pickers closed, sliders jumped. This page already holds the newest
   state in that case, so only bookmark changes from the toolbar are taken. */
let lastLocalSave = 0;
function applyNativeSettings(next) {
  if (!next || typeof next !== 'object') return;
  const forced = expectTheme;
  expectTheme = false;
  if (!forced && (panelOpen() || editing || Date.now() - lastLocalSave < 3000)) {
    ['bookmarks', 'top_sites', 'palette', 'palettes', 'themes', 'theme'].forEach((key) => {
      if (next[key]) homeSettings[key] = draft[key] = next[key];
    });
    renderLinks(homeSettings);
    paint(draft);
    if (panelBuilt) renderThemes();
    return;
  }
  const extra = Object.assign({}, homeSettings.extra, next.extra && typeof next.extra === 'object' ? next.extra : {});
  Object.assign(homeSettings, next, { extra: normalizeExtra(extra) });
  if (!Array.isArray(homeSettings.bookmarks)) homeSettings.bookmarks = [];
  draft = { ...homeSettings };
  fill();
  renderEngines();
  paint(homeSettings);
  if (forced && panelOpen()) renderWalls(false);
}
window.__patinaThemeChanged = () => (expectTheme = true);
window.__patinaApplySettings = applyNativeSettings;
window.openCustomizer = openCustomizer;
window.closeCustomizer = closeCustomizer;
window.liveSave = liveSave;
window.setPosition = setPosition;
window.addEngine = addEngine;
window.resetLayout = resetLayout;
window.setEdit = setEdit;
window.chooseIcon = chooseIcon;
window.__patinaNotify = (message) => {
  const text = String(message || 'Settings could not be saved.'),
    spot = panelOpen() ? $('error') : $('fix');
  spot.hidden = false;
  spot.textContent = text;
};
if (!/Mac/.test(navigator.platform)) $('shortcuts').textContent = 'Ctrl L to focus the address bar / Ctrl T for a new tab';
renderEngines();
paint(homeSettings);
