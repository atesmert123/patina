const looksUrl = (q) =>
  /^[a-z][a-z\d+.-]*:\/\/\S+$/i.test(q) || /^(localhost|[\w-]+(\.[\w-]+)+)(:\d+)?([/?#]\S*)?$/i.test(q);
function go(q) {
  flushSave();
  const c = X().engines.find((e) => e.id === X().active);
  if (c && !looksUrl(q)) postIpc('go|' + encodeURIComponent(c.url.replaceAll('%s', () => encodeURIComponent(q))));
  else postIpc('go|' + encodeURIComponent(q));
}
$('search').addEventListener('submit', (e) => {
  e.preventDefault();
  let q = $('q').value.trim();
  if (!q) return;
  if (X().autocorrect && !skipFix && !looksUrl(q)) {
    const r = autoc(q, true);
    if (r.changes.length) {
      $('q').value = q = r.out;
    }
  }
  go(q);
});
