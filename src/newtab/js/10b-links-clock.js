/* frequently visited tiles, bookmarks, clock */
const openUrl = (url) => {
  flushSave();
  postIpc('go|' + encodeURIComponent(url));
};
/* A real link, so that Cmd-click, middle-click, dragging and the context menu work. */
function siteLink(item, className) {
  const a = document.createElement('a');
  a.className = className;
  a.title = item.url;
  a.href = /^(https?|file|patina):/i.test(item.url) ? item.url : '#';
  a.onclick = (e) => {
    if (a.href.startsWith('http') && (e.metaKey || e.ctrlKey || e.shiftKey)) return;
    e.preventDefault();
    openUrl(item.url);
  };
  return a;
}
let linksKey = '';
function renderLinks(s) {
  const bookmarks = (s.bookmarks || []).filter((b) => b && b.url),
    marked = new Set(bookmarks.map((b) => b.url)),
    top = X().topSites ? (s.top_sites || []).filter((t) => t && t.url && !marked.has(t.url)).slice(0, 8) : [],
    key = JSON.stringify([bookmarks, top]);
  if (key === linksKey) return; // paint() runs on every slider step
  linksKey = key;

  const links = $('bookmark-links');
  clearNode(links);
  bookmarks.slice(0, 12).forEach((b) => {
    const a = siteLink(b, 'bookmark-link');
    a.textContent = b.title || b.url;
    links.appendChild(a);
  });
  if (bookmarks.length > 12) {
    const more = siteLink({ url: 'patina://bookmarks' }, 'bookmark-link');
    more.textContent = `${bookmarks.length - 12} more`;
    links.appendChild(more);
  }
  links.style.display = bookmarks.length ? 'flex' : 'none';

  const tiles = $('top-sites');
  clearNode(tiles);
  top.forEach((site) => {
    let host = site.url;
    try {
      host = new URL(site.url).hostname.replace(/^www\./, '') || host;
    } catch (e) {}
    const a = siteLink(site, 'tile'),
      icon = document.createElement('i'),
      name = document.createElement('span');
    let hue = 0;
    for (const ch of host) hue = (hue * 31 + ch.codePointAt(0)) % 360;
    icon.textContent = [...host][0].toUpperCase();
    icon.setAttribute('aria-hidden', 'true');
    icon.style.setProperty('--h', hue);
    name.textContent = site.title || host;
    a.append(icon, name);
    tiles.appendChild(a);
  });
  tiles.hidden = !top.length;
}
/* Arrow keys move inside a group of links or options, by position on screen. */
function arrowMove(e) {
  const group = e.target.closest && e.target.closest('#bookmark-links, #top-sites, #engine-pop');
  if (!group || e.target === group || e.metaKey || e.ctrlKey || e.altKey) return false;
  const items = [...group.children],
    at = items.indexOf(e.target.closest('a, button'));
  let next = null;
  if (e.key === 'ArrowRight') next = items[at + 1];
  else if (e.key === 'ArrowLeft') next = items[at - 1];
  else if (e.key === 'Home') next = items[0];
  else if (e.key === 'End') next = items[items.length - 1];
  else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
    const down = e.key === 'ArrowDown',
      box = items[at].getBoundingClientRect(),
      center = (r) => r.left + r.width / 2;
    let best = Infinity;
    items.forEach((item) => {
      const r = item.getBoundingClientRect(),
        dy = down ? r.top - box.top : box.top - r.top,
        distance = dy * 10 + Math.abs(center(r) - center(box));
      if (dy > 4 && distance < best) {
        best = distance;
        next = item;
      }
    });
  } else return false;
  e.preventDefault();
  if (next) next.focus();
  return true;
}

let clockTimer = 0;
function tickClock() {
  clearTimeout(clockTimer);
  const on = X().clock;
  $('clock').hidden = !on;
  if (!on || document.hidden) return;
  const now = new Date(),
    hour = now.getHours();
  $('clock-time').textContent = now.toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' });
  $('clock-greeting').textContent =
    hour < 5 ? 'Good night' : hour < 12 ? 'Good morning' : hour < 18 ? 'Good afternoon' : 'Good evening';
  clockTimer = setTimeout(tickClock, 60050 - (now.getSeconds() * 1000 + now.getMilliseconds()));
}
/* Decorative motion stops while the page is hidden or after a minute without input. */
let restTimer = 0;
function wake() {
  const body = document.body;
  if (body.classList.contains('resting')) body.classList.remove('resting');
  clearTimeout(restTimer);
  if (body.classList.contains('glowing') || X().glow.grain > 0)
    restTimer = setTimeout(() => body.classList.add('resting'), 60000);
}
let lastWake = 0;
['pointermove', 'keydown', 'pointerdown'].forEach((type) =>
  addEventListener(
    type,
    (e) => {
      if (e.timeStamp - lastWake < 1000) return;
      lastWake = e.timeStamp;
      wake();
    },
    { passive: true },
  ),
);
document.addEventListener('visibilitychange', () => {
  if (document.hidden) {
    clearTimeout(restTimer);
    document.body.classList.add('resting');
    flushSave();
  } else wake();
  tickClock();
});
