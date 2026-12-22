document.addEventListener('keydown', (e) => {
  if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'l') {
    e.preventDefault();
    postIpc('focus-address');
  }
  if (!editing && arrowMove(e)) return;
  if (editing && e.target.classList && e.target.classList.contains('move') && e.key.startsWith('Arrow')) {
    e.preventDefault();
    const k = e.target.dataset.k,
      L = X().layout[k] || { x: 0, y: 0 },
      st = e.shiftKey ? 2 : 0.5;
    X().layout[k] = {
      x: +(L.x + (e.key === 'ArrowRight' ? st : e.key === 'ArrowLeft' ? -st : 0)).toFixed(2),
      y: +(L.y + (e.key === 'ArrowDown' ? st : e.key === 'ArrowUp' ? -st : 0)).toFixed(2),
    };
    applyLayout();
    liveSave();
    return;
  }
  if (e.key === 'Escape') {
    if (!$('engine-pop').hidden) {
      popEngine(false);
      return;
    }
    if (editing) {
      setEdit(false);
      return;
    }
    closeCustomizer();
  }
});
