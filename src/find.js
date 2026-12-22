// Find in page, evaluated on demand as `(<this file>)(query, direction)`.
// direction: 1 next, -1 previous, 0 stay. An empty query clears everything.
// Posts `find-result|index|total` (index is 1-based; 0|0 when nothing matches).
(function (query, direction) {
  const KEY = Symbol.for('patina.find');
  const MAX_COUNT = 10000; // matches counted
  const MAX_PAINT = 400;   // matches painted around the current one: painting cost grows with ranges
  const canPaint = typeof Highlight === 'function' && CSS.highlights && 'adoptedStyleSheets' in document;
  const post = (index, total) => {
    try { window.ipc.postMessage('find-result|' + index + '|' + total); } catch (_) {}
  };
  let state = window[KEY];

  if (!query) {
    if (state) {
      state.observer.disconnect();
      if (canPaint) {
        CSS.highlights.delete('patina-find');
        CSS.highlights.delete('patina-find-now');
        for (const root of state.roots) root.adoptedStyleSheets = root.adoptedStyleSheets.filter(sheet => sheet !== state.sheet);
      }
      delete window[KEY];
    }
    post(0, 0);
    return;
  }

  if (!state) {
    state = { query: '', matches: [], current: -1, dirty: true, text: '', nodes: [], starts: [], roots: new Set(), sheet: null };
    state.observer = new MutationObserver(() => { state.dirty = true; });
    if (canPaint) {
      state.sheet = new CSSStyleSheet();
      state.sheet.replaceSync('::highlight(patina-find){background-color:#ffe169;color:#1a1a1a}' +
        '::highlight(patina-find-now){background-color:#ff8a1f;color:#000}');
    }
    Object.defineProperty(window, KEY, { value: state, configurable: true, enumerable: false });
  }

  // One string of all visible text, plus where each text node starts in it. Inline elements join
  // without a gap; \0 separates blocks so that a match never spans two paragraphs.
  function index() {
    const nodes = [], starts = [], parts = [];
    let length = 0;
    const push = text => { parts.push(text); length += text.length; };
    const SKIP = /^(script|style|noscript|template|head|title|textarea|select|option|iframe|object|video|audio|canvas|svg|math)$/i;
    const addRoot = root => {
      state.roots.add(root);
      if (state.sheet && !root.adoptedStyleSheets.includes(state.sheet)) root.adoptedStyleSheets = [...root.adoptedStyleSheets, state.sheet];
    };
    const visit = node => {
      if (node.nodeType === 3) {
        if (node.data) { nodes.push(node); starts.push(length); push(node.data); }
        return;
      }
      if (node.nodeType !== 1) return;
      const name = node.localName;
      if (name === 'br' || name === 'wbr') { if (name === 'br') push('\n'); return; }
      if (SKIP.test(name)) return;
      const style = getComputedStyle(node), display = style.display;
      if (display === 'none') return;
      // visibility can be switched back on by a child, so only text directly inside is skipped.
      const unseen = style.visibility !== 'visible';
      // Screen-reader-only text: a clipped 1px box.
      if (style.position === 'absolute' && node.offsetWidth <= 1 && node.offsetHeight <= 1 && style.overflow !== 'visible') return;
      const block = !/^(inline|contents|ruby)/.test(display);
      if (block) push('\0');
      let children = node.childNodes;
      if (node.shadowRoot) { addRoot(node.shadowRoot); children = node.shadowRoot.childNodes; }
      else if (name === 'slot' && node.assignedNodes().length) children = node.assignedNodes();
      for (const child of children) {
        if (unseen && child.nodeType === 3) continue;
        if (name === 'details' && !node.open && child.localName !== 'summary') continue;
        visit(child);
      }
      if (block) push('\0');
    };
    addRoot(document);
    state.observer.disconnect();
    if (document.body) visit(document.body);
    state.text = parts.join('');
    state.nodes = nodes;
    state.starts = starts;
    for (const root of state.roots) state.observer.observe(root === document ? document.documentElement : root, { childList: true, characterData: true, subtree: true, attributes: true, attributeFilter: ['class', 'style', 'hidden', 'open'] });
    state.dirty = false;
  }

  function search() {
    // The i flag keeps offsets intact, which lower-casing does not. Quotes and dashes match their
    // typographic forms, and any run of white space matches any other.
    const source = query.trim() ? query : '\u00a0';
    const pattern = source.replace(/[.*+?^${}()|[\]\\/]/g, '\\$&').replace(/\s+/g, '\\s+')
      .replace(/['‘’]/g, "['‘’]").replace(/["“”]/g, '["“”]').replace(/[-‐‑–—]/g, '[-‐‑–—]');
    const regex = new RegExp(pattern, 'gi'), found = [];
    let match;
    while (found.length < MAX_COUNT * 2 && (match = regex.exec(state.text))) found.push(match.index, match.index + match[0].length);
    state.matches = found; // flat: start, end, start, end...
  }

  function locate(offset, isEnd) {
    let low = 0, high = state.starts.length - 1;
    while (low < high) {
      const mid = (low + high + 1) >> 1;
      if (isEnd ? state.starts[mid] < offset : state.starts[mid] <= offset) low = mid; else high = mid - 1;
    }
    const node = state.nodes[low];
    return [node, Math.max(0, Math.min(offset - state.starts[low], node.data.length))];
  }
  function rangeOf(i, live) {
    const [startContainer, startOffset] = locate(state.matches[i * 2], false);
    const [endContainer, endOffset] = locate(state.matches[i * 2 + 1], true);
    if (!live) return new StaticRange({ startContainer, startOffset, endContainer, endOffset });
    const range = document.createRange();
    range.setStart(startContainer, startOffset);
    range.setEnd(endContainer, endOffset);
    return range;
  }

  const total = () => state.matches.length / 2;
  const changed = query !== state.query;
  const anchor = state.current >= 0 ? state.matches[state.current * 2] : -1;
  const rebuilt = state.dirty;
  if (state.dirty) index();
  if (changed || rebuilt) {
    state.query = query;
    search();
  }
  const count = total();
  if (!count) {
    state.current = -1;
    if (canPaint) { CSS.highlights.delete('patina-find'); CSS.highlights.delete('patina-find-now'); }
    post(0, 0);
    return;
  }

  const firstFrom = offset => { // first match at or after a text offset
    for (let i = 0; i < count; i++) if (state.matches[i * 2] >= offset) return i;
    return 0;
  };
  if (state.current < 0) {
    // Start from what is on screen, as people expect.
    state.current = 0;
    for (let i = 0; i < Math.min(count, 1500); i++) {
      const box = rangeOf(i, true).getBoundingClientRect();
      if (box.bottom > 0 && box.width) { state.current = i; break; }
    }
  } else if (changed) {
    state.current = firstFrom(anchor); // typing more keeps the place
  } else {
    if (rebuilt) state.current = firstFrom(anchor);
    state.current = (state.current + Math.sign(direction || 0) + count) % count;
  }

  const range = rangeOf(state.current, true);
  if (canPaint) {
    const from = Math.max(0, Math.min(state.current - MAX_PAINT / 2, count - MAX_PAINT));
    const others = new Highlight();
    for (let i = from; i < Math.min(count, from + MAX_PAINT); i++) if (i !== state.current) others.add(rangeOf(i, false));
    const now = new Highlight(range);
    now.priority = 1;
    CSS.highlights.set('patina-find', others);
    CSS.highlights.set('patina-find-now', now);
  } else {
    const selection = getSelection();
    selection.removeAllRanges();
    selection.addRange(range);
  }

  // Bring it into view: each scrolling ancestor first, then the page.
  const margin = 80;
  const parentOf = node => node.parentElement || (node.getRootNode().host || null);
  for (let box = parentOf(range.startContainer); box && box !== document.body && box !== document.documentElement; box = parentOf(box)) {
    const style = getComputedStyle(box);
    if (/(auto|scroll)/.test(style.overflowY) && box.scrollHeight > box.clientHeight + 1) {
      const rect = range.getBoundingClientRect(), frame = box.getBoundingClientRect();
      if (rect.top < frame.top || rect.bottom > frame.bottom) box.scrollBy({ top: rect.top - frame.top - box.clientHeight / 2, behavior: 'instant' });
    }
    if (/(auto|scroll)/.test(style.overflowX) && box.scrollWidth > box.clientWidth + 1) {
      const rect = range.getBoundingClientRect(), frame = box.getBoundingClientRect();
      if (rect.left < frame.left || rect.right > frame.right) box.scrollBy({ left: rect.left - frame.left - box.clientWidth / 2, behavior: 'instant' });
    }
  }
  const rect = range.getBoundingClientRect();
  const outY = rect.top < margin || rect.bottom > innerHeight - margin, outX = rect.left < 0 || rect.right > innerWidth;
  if (outY || outX) scrollBy({ top: outY ? rect.top - innerHeight / 2 : 0, left: outX ? rect.left - innerWidth / 2 : 0, behavior: 'instant' });

  post(state.current + 1, count);
})
