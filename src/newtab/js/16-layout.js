let editing = false;
function applyLayout() {
  document.querySelectorAll('.move').forEach((el) => {
    const L = X().layout[el.dataset.k] || { x: 0, y: 0 };
    el.style.setProperty('--mx', L.x);
    el.style.setProperty('--my', L.y);
  });
}
function resetLayout() {
  X().layout = {};
  applyLayout();
  liveSave();
}
function setEdit(on) {
  editing = on;
  document.body.classList.toggle('editing', on);
  $('editbar').hidden = !on;
  document
    .querySelectorAll('.move')
    .forEach((e) => (on ? e.setAttribute('tabindex', '0') : e.removeAttribute('tabindex')));
  if (on) {
    popEngine(false);
    closeCustomizer();
  }
}
document.addEventListener('pointerdown', (e) => {
  if (!editing) return;
  const el = e.target.closest && e.target.closest('.move');
  if (!el) return;
  e.preventDefault();
  el.focus();
  const k = el.dataset.k,
    L = X().layout[k] || { x: 0, y: 0 },
    sx = e.clientX,
    sy = e.clientY;
  el.setPointerCapture(e.pointerId);
  el.classList.add('drag');
  const mv = (ev) => {
      X().layout[k] = {
        x: +(L.x + ((ev.clientX - sx) / innerWidth) * 100).toFixed(2),
        y: +(L.y + ((ev.clientY - sy) / innerHeight) * 100).toFixed(2),
      };
      applyLayout();
    },
    up = () => {
      el.removeEventListener('pointermove', mv);
      el.removeEventListener('pointerup', up);
      el.removeEventListener('pointercancel', up);
      el.classList.remove('drag');
      liveSave();
    };
  el.addEventListener('pointermove', mv);
  el.addEventListener('pointerup', up);
  el.addEventListener('pointercancel', up);
});
