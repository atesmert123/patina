/* autocorrect: edit distance 1 against a word list that is parsed on the first keystroke */
let RANK = null,
  SORTED = [];
function loadWords() {
  if (RANK) return;
  const words = lazyText('words').split(/\s+/);
  RANK = new Map(words.map((w, i) => [w, i]));
  SORTED = words.sort();
}
/* whether a known word starts with p (the word may still be being typed) */
function isPrefix(p) {
  let low = 0,
    high = SORTED.length;
  while (low < high) {
    const mid = (low + high) >> 1;
    if (SORTED[mid] < p) low = mid + 1;
    else high = mid;
  }
  return low < SORTED.length && SORTED[low].startsWith(p);
}
const AL = 'abcdefghijklmnopqrstuvwxyz';
function edits1(w) {
  const o = [];
  for (let i = 0; i <= w.length; i++) {
    const a = w.slice(0, i),
      b = w.slice(i);
    if (b) o.push(a + b.slice(1));
    if (b.length > 1) o.push(a + b[1] + b[0] + b.slice(2));
    for (const c of AL) {
      if (b) o.push(a + c + b.slice(1));
      o.push(a + c + b);
    }
  }
  return o;
}
function fixWord(w, last) {
  if (w.length < 3 || !/^[a-z]+$/.test(w) || RANK.has(w) || (last && isPrefix(w))) return null;
  let best = null,
    br = 1e9;
  for (const c of edits1(w)) {
    const r = RANK.get(c);
    if (r !== undefined && r < br) {
      br = r;
      best = c;
    }
  }
  if (best && w.length === 3 && br > 1500) return null;
  return best;
}
function autoc(q, final) {
  loadWords();
  const parts = q.split(/(\s+)/),
    ends = /\s$/.test(q),
    out = [],
    changes = [];
  let li = -1;
  for (let i = 0; i < parts.length; i++) if (parts[i] && !/^\s+$/.test(parts[i])) li = i;
  parts.forEach((p, i) => {
    if (!p || /^\s+$/.test(p)) {
      out.push(p);
      return;
    }
    const f = fixWord(p, !final && !ends && i === li);
    if (f) {
      out.push(f);
      changes.push([p, f]);
    } else out.push(p);
  });
  return { out: out.join(''), changes };
}
let skipFix = false;
function showFix(q) {
  const f = $('fix');
  if (!X().autocorrect || !q.trim()) {
    f.hidden = true;
    return;
  }
  if (skipFix) {
    f.hidden = false;
    f.innerHTML = '<span class="tag">Autocorrect off</span><span>for this search</span>';
    return;
  }
  const r = autoc(q, false);
  if (!r.changes.length) {
    f.hidden = true;
    return;
  }
  f.hidden = false;
  f.innerHTML =
    '<span class="tag">Autocorrect</span>' +
    r.changes
      .slice(0, 3)
      .map(
        (c) =>
          `<span><span class="from">${esc(c[0])}</span> ${arrow} <b>${esc(c[1])}</b></span>`,
      )
      .join('') +
    '<button type="button" id="undo-fix">Undo</button>';
  $('undo-fix').onclick = () => {
    skipFix = true;
    showFix($('q').value);
    $('q').focus();
  };
}
let ft;
$('q').addEventListener('input', () => {
  skipFix = false;
  clearTimeout(ft);
  ft = setTimeout(() => showFix($('q').value), 90);
});
