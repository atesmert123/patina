// Reader view. Evaluated on demand; evaluating it again closes the reader.
// The preferences placeholder takes a JSON object {theme, size, font, width} or null. Changes are posted as
// `reader-prefs|<json>`; nothing is ever stored in the website's own storage.
// Everything lives in a closed shadow root so page styles and scripts cannot reach it, and the
// article is rebuilt node by node from an allow-list: no page markup is copied.
(() => {
  const ID = 'patina-reader';
  const open = document.getElementById(ID);
  if (open) { open.dispatchEvent(new Event('patina-close')); return; }

  const make = (tag, props, ...children) => {
    const node = Object.assign(document.createElement(tag), props);
    node.append(...children);
    return node;
  };
  const clean = text => (text || '').replace(/\s+/g, ' ').trim();
  const textOf = node => clean(node && node.textContent);
  const isShown = node => { const style = getComputedStyle(node); return style.display !== 'none' && style.visibility !== 'hidden'; };

  // ----- 1. Find the article ---------------------------------------------------------------
  const NEVER = 'script,style,noscript,template,nav,aside,footer,form,button,input,select,textarea,dialog,canvas,object,embed,svg,' +
    '[role=navigation],[role=banner],[role=complementary],[role=dialog],[role=search],[aria-hidden=true],[hidden]';
  const UNLIKELY = /\b(comments?|disqus|share|sharing|social|related|recommend\w*|newsletter|subscribe|promo\w*|sponsor\w*|advert\w*|breadcrumbs?|sidebar|toolbar|cookie|popup|modal|pagination|author-bio|read-?more)\b/i;
  const LIKELY = /\b(article|content|entry|post|story|body|text|main|prose|markdown)\b/i;
  const nameOf = node => (node.id + ' ' + (node.getAttribute('class') || '')).replace(/[_-]+/g, ' ');
  const linkDensity = node => {
    let linked = 0;
    for (const link of node.querySelectorAll('a')) linked += textOf(link).length;
    return linked / (textOf(node).length || 1);
  };
  const scores = new Map();
  for (const block of document.querySelectorAll('p,pre,blockquote,td,div')) {
    if (block.closest(NEVER)) continue;
    let text;
    if (block.tagName === 'DIV') { // only text written straight into the div
      text = clean([...block.childNodes].filter(node => node.nodeType === 3).map(node => node.data).join(' '));
      if (text.length < 80) continue;
    } else text = textOf(block);
    if (text.length < 25 || !isShown(block)) continue;
    const points = 1 + (text.match(/[,，、;]/g) || []).length + Math.min(text.length / 100, 4);
    let parent = block.tagName === 'DIV' ? block : block.parentElement;
    for (let level = 0; parent && level < 3; level++, parent = parent.parentElement) {
      if (!scores.has(parent)) {
        const name = nameOf(parent);
        scores.set(parent, (/^(ARTICLE|MAIN)$/.test(parent.tagName) ? 10 : 0) + (LIKELY.test(name) ? 10 : 0) - (UNLIKELY.test(name) ? 25 : 0));
      }
      scores.set(parent, scores.get(parent) + points / (level + 1));
    }
  }
  let best = null, bestScore = 0;
  for (const [node, score] of scores) {
    if (score <= bestScore * 0.5) continue; // cannot win: skip the costly link check
    const final = score * (1 - Math.min(0.9, linkDensity(node)));
    if (final > bestScore) { bestScore = final; best = node; }
  }

  const toast = message => {
    const host = make('div');
    const box = make('div', { textContent: message });
    box.setAttribute('role', 'status');
    box.style.cssText = 'position:fixed;left:50%;bottom:28px;transform:translateX(-50%);z-index:2147483647;padding:10px 16px;border-radius:10px;background:#252a25;color:#edf1e8;font:13px system-ui;box-shadow:0 8px 24px #0006';
    host.attachShadow({ mode: 'closed' }).append(box);
    document.documentElement.append(host);
    setTimeout(() => host.remove(), 2500);
  };
  if (!best || textOf(best).length < 250 || linkDensity(best) > 0.6) { toast('Reader view is not available for this page'); return; }

  // An article split over sibling sections: use the parent when several children score well.
  const parent = best.parentElement;
  if (parent && parent !== document.documentElement) {
    const strong = [...parent.children].filter(node => node === best || (scores.get(node) || 0) > Math.max(8, bestScore * 0.25)).length;
    if (strong > 1 && !UNLIKELY.test(nameOf(parent)) && linkDensity(parent) < 0.35) best = parent;
  }

  // ----- 2. Rebuild it safely ---------------------------------------------------------------
  const heading = [...document.querySelectorAll('h1')].find(node => textOf(node) && isShown(node) && !node.closest('nav,footer,aside'));
  const meta = name => { const node = document.querySelector(`meta[property="${name}"],meta[name="${name}"]`); return clean(node && node.content); };
  const title = textOf(heading) || meta('og:title') || document.title || location.hostname;
  const totalText = textOf(best).length;

  const INLINE = { b: 'strong', strong: 'strong', i: 'em', em: 'em', dfn: 'em', cite: 'cite', code: 'code', tt: 'code', kbd: 'kbd', samp: 'samp', var: 'var', sub: 'sub', sup: 'sup', mark: 'mark', s: 's', strike: 's', del: 'del', ins: 'ins', u: 'u', small: 'small', q: 'q' };
  const BLOCK = { p: 'p', h1: 'h2', h2: 'h2', h3: 'h3', h4: 'h4', h5: 'h5', h6: 'h6', ul: 'ul', ol: 'ol', li: 'li', blockquote: 'blockquote', dl: 'dl', dt: 'dt', dd: 'dd', figure: 'figure', figcaption: 'figcaption', table: 'table', caption: 'caption', thead: 'thead', tbody: 'tbody', tfoot: 'tfoot', tr: 'tr', th: 'th', td: 'td' };
  // Parts that only make sense inside their own container.
  const ROWS = /^(thead|tbody|tfoot)$/, CELLS = /^tr$/, TABLE = /^table$/;
  const PARENTS = { caption: TABLE, thead: TABLE, tbody: TABLE, tfoot: TABLE, tr: ROWS, th: CELLS, td: CELLS, li: /^(ul|ol)$/ };
  const PHRASING = /^(p|h[2-6]|dt|figcaption|caption)$/;      // hold text and inline nodes only
  const FLOW = /^(article|li|blockquote|dd|figure|td|th)$/;    // hold paragraphs
  const webUrl = (value, images) => {
    try {
      const url = new URL(value, document.baseURI);
      if (url.protocol === 'http:' || url.protocol === 'https:') return url.href;
      if (images && /^data:image\/(png|jpe?g|gif|webp|avif)/i.test(value)) return value;
    } catch (_) {}
    return '';
  };
  const copyImage = node => {
    const lazy = node.getAttribute('data-src') || node.getAttribute('data-original') || node.getAttribute('data-lazy-src');
    const set = node.getAttribute('data-srcset') || '';
    const loaded = node.naturalWidth > 1 && node.currentSrc;
    const src = webUrl(loaded || lazy || set.trim().split(/\s+/)[0] || node.currentSrc || node.src, true);
    const width = node.naturalWidth > 1 ? node.naturalWidth : parseInt(node.getAttribute('width'), 10) || 999;
    if (!src || width < 90) return null;
    return make('img', { src, alt: node.alt || '', loading: 'lazy', decoding: 'async' });
  };
  const usable = node => {
    if (node.matches(NEVER) || !isShown(node)) return false;
    // Share bars, related links and the like: by name, unless they hold a good part of the text.
    return !(UNLIKELY.test(nameOf(node)) && textOf(node).length < totalText * 0.3 && !/^(p|a|em|strong|b|i|span|h\d)$/.test(node.localName));
  };

  // `out` is the container being filled; `line` the open inline target inside it.
  function convert(source, out) {
    let line = null; // paragraph collecting loose text in a flow container
    const flow = FLOW.test(out.localName), phrasing = PHRASING.test(out.localName);
    const target = () => (phrasing || !flow ? out : line || (line = out.appendChild(make('p'))));
    const walk = (node, into) => {
      if (node.nodeType === 3) {
        if (into || clean(node.data) || (line && line.childNodes.length)) {
          if (flow || phrasing || into) (into || target()).append(node.data.replace(/\s+/g, ' '));
        }
        return;
      }
      if (node.nodeType !== 1 || !usable(node)) return;
      const name = node.localName;
      if (name === 'br') {
        const place = into || (flow ? line : phrasing && out);
        if (!place) return;
        if (!into && flow && place.lastChild && place.lastChild.localName === 'br') { place.lastChild.remove(); line = null; } // <br><br> = new paragraph
        else place.append(make('br'));
        return;
      }
      if (name === 'img') {
        const image = copyImage(node);
        if (!image) return;
        if (flow && !into && out.localName !== 'figure') { out.append(make('figure', {}, image)); line = null; }
        else if (flow || phrasing || into) (into || out).append(image);
        return;
      }
      if (name === 'hr') { if (flow && !into) { out.append(make('hr')); line = null; } return; }
      if (name === 'a' || INLINE[name]) {
        const href = name === 'a' && !(node.getAttribute('href') || '#').startsWith('#') ? webUrl(node.getAttribute('href')) : '';
        // A block wrapped in a link or <b> keeps its structure and loses the wrapper.
        if ((name === 'a' && !href) || (!into && !phrasing && node.querySelector('p,div,ul,ol,table,h1,h2,h3,h4,figure,pre'))) {
          for (const child of node.childNodes) walk(child, into);
          return;
        }
        if (!flow && !phrasing && !into) return;
        const copy = make(name === 'a' ? 'a' : INLINE[name]);
        if (href) { copy.href = href; copy.rel = 'noreferrer'; }
        for (const child of node.childNodes) walk(child, copy);
        if (copy.textContent || copy.querySelector('img')) (into || target()).append(copy);
        return;
      }
      if (name === 'pre' && flow && !into) {
        const text = node.innerText.replace(/\s+$/, '');
        if (text) out.append(make('pre', {}, make('code', { textContent: text })));
        line = null;
        return;
      }
      let tag = into || phrasing ? '' : BLOCK[name];
      if (tag === 'h2' && name === 'h1' && textOf(node) === title) return;
      // Tables used only for layout are read as plain content.
      if (tag === 'table' && (node.querySelector('table') || !node.rows.length || node.rows[0].cells.length < 2)) tag = '';
      if (PARENTS[tag] && !PARENTS[tag].test(out.localName)) tag = '';
      if (tag) {
        line = null;
        const copy = make(tag);
        for (const span of ['colSpan', 'rowSpan']) if (node[span] > 1) copy[span] = Math.min(node[span], 50);
        if (tag === 'ol' && node.start !== 1) copy.start = node.start;
        convert(node, copy);
        if (textOf(copy) || copy.querySelector('img')) out.append(copy);
        return;
      }
      // div, span, section, custom elements...: see through them; block ones break the line.
      const breaks = !into && flow && !/^(inline|contents)/.test(getComputedStyle(node).display);
      if (breaks) line = null;
      for (const child of node.childNodes) walk(child, into);
      if (breaks) line = null;
    };
    for (const child of source.childNodes) walk(child, null);
    if (flow) for (const p of [...out.children]) if (p.localName === 'p' && !textOf(p) && !p.querySelector('img')) p.remove();
    // A list item or cell with one paragraph does not need the paragraph.
    if (/^(li|td|th|dd)$/.test(out.localName) && out.firstElementChild && out.firstElementChild.localName === 'p' && !out.querySelector(':scope > p ~ p')) {
      out.firstElementChild.replaceWith(...out.firstElementChild.childNodes);
    }
  }
  const article = make('article');
  convert(best, article);
  for (const table of article.querySelectorAll('table')) { // wide tables scroll on their own
    const frame = make('div', { className: 'table', tabIndex: 0 });
    table.replaceWith(frame);
    frame.append(table);
  }

  // Reading time: 230 words a minute, or 450 characters for scripts without spaces.
  const body = textOf(article);
  if (body.length < 200) { toast('Reader view is not available for this page'); return; }
  const cjk = (body.match(/[\u3040-\u30ff\u3400-\u9fff\uac00-\ud7af]/g) || []).length;
  const words = body.replace(/[\u3040-\u30ff\u3400-\u9fff\uac00-\ud7af]/g, ' ').split(/\s+/).filter(Boolean).length;
  const minutes = Math.max(1, Math.round(words / 230 + cjk / 450));
  const byline = clean(meta('author') || textOf(document.querySelector('[rel=author],[itemprop=author],.byline'))).slice(0, 80);
  const stamp = meta('article:published_time') || ((best.querySelector('time[datetime]') || document.querySelector('article time[datetime]') || document.createElement('time')).dateTime);
  // A bare date is local, not midnight UTC (which can be the day before).
  const when = new Date(/^\d{4}-\d\d-\d\d$/.test(stamp) ? stamp + 'T00:00' : stamp);
  const date = stamp && !isNaN(when) ? when.toLocaleDateString(undefined, { dateStyle: 'long' }) : '';
  const lang = document.documentElement.lang || '';
  article.prepend(
    make('h1', { textContent: title }),
    make('p', { className: 'info', textContent: [meta('og:site_name') || location.hostname.replace(/^www\./, ''), /^https?:/.test(byline) ? '' : byline, date, minutes + ' min read'].filter(Boolean).join(' · ') })
  );
  if (lang) article.lang = lang;
  article.dir = getComputedStyle(best).direction;

  // ----- 3. The view ------------------------------------------------------------------------
  const THEMES = { light: 'Light', sepia: 'Sepia', dark: 'Dark', black: 'Black' };
  const WIDTHS = { narrow: '34rem', medium: '42rem', wide: '56rem' };
  const prefs = Object.assign({ theme: matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'sepia', size: 19, font: 'serif', width: 'medium' }, __READER_PREFS__);
  if (!THEMES[prefs.theme]) prefs.theme = 'sepia';
  if (!WIDTHS[prefs.width]) prefs.width = 'medium';
  if (prefs.font !== 'sans') prefs.font = 'serif';
  prefs.size = Math.max(14, Math.min(30, Number(prefs.size) || 19));

  const CSS_TEXT = `
    .view{position:fixed;inset:0;overflow:auto;overscroll-behavior:contain;background:var(--bg);color:var(--fg);outline:0;color-scheme:var(--scheme);-webkit-text-size-adjust:none}
    .light{--bg:#fbfbf8;--fg:#1f221d;--mut:#646a5f;--line:#0000001f;--fill:#0000000d;--link:#2c5f8a;--now:#ffe58a;--scheme:light}
    .sepia{--bg:#f3ead8;--fg:#3b3226;--mut:#77684f;--line:#5a43202e;--fill:#5a432014;--link:#8a4b1f;--now:#ecd08c;--scheme:light}
    .dark{--bg:#1a1d19;--fg:#dfe3d9;--mut:#9aa294;--line:#ffffff24;--fill:#ffffff12;--link:#9cc7e8;--now:#4c5a2f;--scheme:dark}
    .black{--bg:#000;--fg:#d2d4cf;--mut:#8b9087;--line:#ffffff2b;--fill:#ffffff17;--link:#8fbfe6;--now:#3d4a24;--scheme:dark}
    .bar{position:sticky;top:0;z-index:1;display:flex;flex-wrap:wrap;gap:6px;align-items:center;padding:10px 16px;background:var(--bg);border-bottom:1px solid var(--line);font:13px system-ui,sans-serif}
    .left{margin-right:auto;color:var(--mut)}
    button{height:28px;min-width:32px;padding:0 10px;border:1px solid var(--line);border-radius:8px;background:none;color:inherit;font:inherit;cursor:pointer}
    button svg{display:block;width:17px;height:17px;fill:none;stroke:currentColor;stroke-width:1.8;stroke-linecap:round;stroke-linejoin:round}
    button:hover{background:var(--fill)}
    button:focus-visible,a:focus-visible{outline:2px solid var(--link);outline-offset:2px}
    article{box-sizing:border-box;margin:0 auto;padding:32px 24px 120px;line-height:1.65;overflow-wrap:break-word}
    .serif article{font-family:ui-serif,"New York",Georgia,serif}
    .sans article{font-family:system-ui,-apple-system,"Segoe UI",sans-serif}
    h1{font-size:1.85em;line-height:1.2;margin:0 0 .3em}
    h2,h3,h4,h5,h6{line-height:1.3;margin:1.7em 0 .5em}
    h2{font-size:1.4em}h3{font-size:1.2em}h4,h5,h6{font-size:1em}
    .info{margin:0 0 2em;color:var(--mut);font:.75em system-ui,sans-serif}
    p,ul,ol,dl,pre,blockquote,figure,.table{margin:0 0 1.1em}
    li{margin:.3em 0}li>ul,li>ol{margin:.3em 0}
    dt{font-weight:600}dd{margin:0 0 .6em 1.4em}
    a{color:var(--link);text-underline-offset:.15em}
    blockquote{padding-inline-start:1em;border-inline-start:3px solid var(--line);color:var(--mut)}
    pre{overflow:auto;padding:14px 16px;border-radius:10px;background:var(--fill);line-height:1.5;tab-size:4}
    code,kbd,samp{font-family:ui-monospace,Menlo,Consolas,monospace;font-size:.85em}
    :not(pre)>code,kbd{padding:.1em .35em;border-radius:5px;background:var(--fill)}
    img{display:block;max-width:100%;height:auto;margin:0 auto;border-radius:8px}
    p img,li img{display:inline;vertical-align:middle}
    figcaption{margin-top:8px;color:var(--mut);font:.75em/1.5 system-ui,sans-serif;text-align:center}
    .table{overflow-x:auto}
    table{border-collapse:collapse;font-size:.88em;line-height:1.45}
    th,td{padding:7px 12px;border:1px solid var(--line);text-align:start;vertical-align:top}
    th{background:var(--fill)}
    hr{margin:2em auto;width:40%;border:0;border-top:1px solid var(--line)}
    .now{background:var(--now);border-radius:4px;box-shadow:0 0 0 4px var(--now)}`;

  const post = message => { try { window.ipc.postMessage(message); } catch (_) {} };
  const host = make('div', { id: ID });
  host.style.cssText = 'all:initial!important;position:fixed!important;inset:0!important;z-index:2147483647!important;display:block!important';
  const root = host.attachShadow({ mode: 'closed' });
  // A constructed sheet is not subject to the page's Content-Security-Policy.
  if ('adoptedStyleSheets' in root) { const sheet = new CSSStyleSheet(); sheet.replaceSync(CSS_TEXT); root.adoptedStyleSheets = [sheet]; }
  else root.append(make('style', { textContent: CSS_TEXT }));

  const bar = make('div', { className: 'bar' });
  const left = make('span', { className: 'left' });
  const view = make('div', { tabIndex: -1 }, bar, article);
  view.setAttribute('role', 'dialog');
  view.setAttribute('aria-modal', 'true');
  view.setAttribute('aria-label', 'Reader: ' + title);
  bar.append(left);
  const button = (label, hint, action) => {
    const node = make('button', { type: 'button', textContent: label, title: hint, onclick: action });
    node.setAttribute('aria-label', hint);
    bar.append(node);
    return node;
  };
  /** Built node by node: a page may forbid innerHTML (Trusted Types). `art` is Lucide markup. */
  const iconButton = (art, hint, action) => {
    const ns = 'http://www.w3.org/2000/svg', svg = document.createElementNS(ns, 'svg');
    svg.setAttribute('viewBox', '0 0 24 24');
    for (const [, d] of art.matchAll(/ d="([^"]+)"/g)) {
      const path = document.createElementNS(ns, 'path');
      path.setAttribute('d', d);
      svg.append(path);
    }
    button('', hint, action).append(svg);
  };
  const cycle = (table, value) => { const keys = Object.keys(table); return keys[(keys.indexOf(value) + 1) % keys.length]; };
  const paint = () => {
    view.className = `view ${prefs.theme} ${prefs.font}`;
    article.style.fontSize = prefs.size + 'px';
    article.style.maxWidth = `calc(${WIDTHS[prefs.width]} * ${prefs.size / 19})`;
    fontButton.textContent = prefs.font === 'serif' ? 'Serif' : 'Sans';
    widthButton.textContent = prefs.width[0].toUpperCase() + prefs.width.slice(1);
    themeButton.textContent = THEMES[prefs.theme];
  };
  const change = values => {
    Object.assign(prefs, values);
    paint();
    post('reader-prefs|' + JSON.stringify({ theme: prefs.theme, size: prefs.size, font: prefs.font, width: prefs.width }));
  };

  // Read aloud, one block at a time. Pausing remembers the block: speechSynthesis.pause() is
  // unreliable, so continuing starts the current block again.
  const synth = window.speechSynthesis;
  let speaking = false, position = 0, turn = 0, utterance = null, marked = null;
  const speechOf = node => { // a list item without the list nested in it, which is read on its own
    const copy = node.cloneNode(true);
    copy.querySelectorAll('ul,ol').forEach(list => list.remove());
    return textOf(copy);
  };
  const spoken = [...article.querySelectorAll('h1,h2,h3,h4,h5,h6,p:not(.info),li,dt,dd,figcaption,blockquote')]
    .filter(node => !node.querySelector('p') && speechOf(node));
  const mark = node => {
    if (marked) marked.classList.remove('now');
    marked = node;
    if (!node) return;
    node.classList.add('now');
    const box = node.getBoundingClientRect();
    if (box.top < 60 || box.bottom > innerHeight - 40) node.scrollIntoView({ block: 'center' });
  };
  const hush = () => { speaking = false; turn++; synth.cancel(); listen.textContent = 'Listen'; mark(null); };
  const speak = () => {
    if (position >= spoken.length) { position = 0; hush(); return; }
    const mine = ++turn, node = spoken[position];
    utterance = new SpeechSynthesisUtterance(speechOf(node)); // kept in a variable: a collected one never ends
    if (lang) utterance.lang = lang;
    utterance.onend = () => { if (mine === turn && speaking) { position++; speak(); } };
    utterance.onerror = () => { if (mine === turn && speaking) hush(); };
    mark(node);
    synth.speak(utterance);
  };
  const listen = synth && window.SpeechSynthesisUtterance ? button('Listen', 'Read aloud', () => {
    if (speaking) { hush(); return; }
    // Start at the first block on screen unless the last stop is still visible.
    const visible = node => { const box = node.getBoundingClientRect(); return box.bottom > 60 && box.top < innerHeight; };
    if (!spoken[position] || !visible(spoken[position])) position = Math.max(0, spoken.findIndex(visible));
    speaking = true;
    listen.textContent = 'Stop';
    synth.cancel();
    speak();
  }) : null;
  iconButton('<path d="m14 12 4 4 4-4"/><path d="M18 16V7"/><path d="m2 16 4.039-9.69a.5.5 0 0 1 .923 0L11 16"/><path d="M3.304 13h6.392"/>', 'Smaller text', () => change({ size: Math.max(14, prefs.size - 1) }));
  iconButton('<path d="m14 11 4-4 4 4"/><path d="M18 16V7"/><path d="m2 16 4.039-9.69a.5.5 0 0 1 .923 0L11 16"/><path d="M3.304 13h6.392"/>', 'Larger text', () => change({ size: Math.min(30, prefs.size + 1) }));
  const fontButton = button('', 'Change font', () => change({ font: prefs.font === 'serif' ? 'sans' : 'serif' }));
  const widthButton = button('', 'Change text width', () => change({ width: cycle(WIDTHS, prefs.width) }));
  const themeButton = button('', 'Change colors', () => change({ theme: cycle(THEMES, prefs.theme) }));

  const element = document.documentElement, before = document.activeElement;
  const overflow = [element.style.getPropertyValue('overflow'), element.style.getPropertyPriority('overflow')];
  const close = () => {
    if (synth) { turn++; if (speaking) synth.cancel(); }
    host.remove();
    element.style.setProperty('overflow', ...overflow);
    removeEventListener('keydown', onKey, true);
    removeEventListener('popstate', close);
    removeEventListener('pagehide', close);
    if (before && before.focus) before.focus({ preventScroll: true });
  };
  const onKey = event => {
    // The page's own shortcuts must not fire behind the reader.
    event.stopImmediatePropagation();
    if (event.key === 'Escape') { event.preventDefault(); close(); return; }
    if (event.key !== 'Tab') return;
    const stops = [...view.querySelectorAll('button,a[href],.table')], at = stops.indexOf(root.activeElement);
    event.preventDefault();
    const next = event.shiftKey ? (at <= 0 ? stops.length - 1 : at - 1) : (at + 1) % stops.length;
    stops[next].focus();
  };
  button('Close', 'Close reader', close);
  host.addEventListener('patina-close', close);

  let framed = 0;
  const progress = () => {
    framed = 0;
    const room = view.scrollHeight - view.clientHeight;
    const rest = Math.ceil(minutes * (1 - (room > 0 ? view.scrollTop / room : 1)));
    left.textContent = room > 0 && rest ? `${rest} min left` : 'Finished';
  };
  view.addEventListener('scroll', () => { if (!framed) framed = requestAnimationFrame(progress); }, { passive: true });

  paint();
  root.append(view);
  element.append(host);
  element.style.setProperty('overflow', 'hidden', 'important');
  addEventListener('keydown', onKey, true);
  addEventListener('popstate', close);
  addEventListener('pagehide', close);
  view.focus({ preventScroll: true });
  progress();
})();
