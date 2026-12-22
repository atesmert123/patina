const ICON_STYLES = [
  'patina_bare', 'patina_circle_blurple', 'patina_circle_fuchsia', 'patina_circle_green', 'patina_circle_yellow',
  'patina_discord', 'patina_discord_dark', 'patina_ink', 'patina_night', 'patina_rust', 'patina_rust_dark',
  'patina_rust_patina', 'patina_solid', 'patina_sticker', 'patina_verdigris',
];
function renderAppIcons() {
  const node = document.querySelector('.icon-choices');
  if (!node) return;
  clearNode(node);
  (window.ICON_OPTIONS || []).forEach((option) => {
    if (!option || !ICON_STYLES.includes(option.id)) return;
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'icon-choice';
    button.dataset.icon = option.id;
    button.title = option.name || option.id;
    button.setAttribute('aria-label', button.title);
    button.style.backgroundImage = 'url(' + JSON.stringify(option.url || option.src || '') + ')';
    button.onclick = () => chooseIcon(option.id);
    node.appendChild(button);
  });
  updateIconChoice();
}
function chooseIcon(id) {
  if (!ICON_STYLES.includes(id)) return;
  draft.app_icon = id;
  homeSettings.app_icon = id;
  updateIconChoice();
  liveSave();
}
function updateIconChoice() {
  document.querySelectorAll('.icon-choice').forEach((button) =>
    button.classList.toggle('selected', button.dataset.icon === (draft.app_icon || 'patina_bare')),
  );
}
