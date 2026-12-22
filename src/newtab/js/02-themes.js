/* Colours come from the browser, so this page, the toolbar and Settings always match. */
const palette = (s) => s.palette || defaultHomeSettings.palette;
/* Every theme to choose from: [id, name, palette] */
const allThemes = () => [
  ...(homeSettings.palettes || []).map(([id, colors]) => [id, id[0].toUpperCase() + id.slice(1), colors]),
  ...(homeSettings.themes || []).map((t) => [t.id, t.name, t.palette]),
];
function renderThemes() {
  const box = $('themes');
  clearNode(box);
  allThemes().forEach(([id, name, colors]) => {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'palette' + (id === homeSettings.theme ? ' selected' : '');
    b.title = b.ariaLabel = name;
    b.setAttribute('aria-pressed', String(id === homeSettings.theme));
    b.style.setProperty('--p1', colors.bg);
    b.style.setProperty('--p2', colors.acc);
    b.onclick = () => {
      flushSave();
      postIpc('theme-use|' + id); // answered with new settings, see applyNativeSettings
    };
    box.appendChild(b);
  });
}
/* The next settings come from choosing a theme and have to be shown, whatever is open. */
let expectTheme = false;
