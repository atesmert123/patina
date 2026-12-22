/* wallpaper + theme pickers */
let wview = null,
  GAL = [];
/* stored images can be megabytes, so they are only read when the customizer opens */
function loadGallery() {
  try {
    GAL = JSON.parse(localStorage.getItem('patina_gallery') || '[]').filter(
      (u) => typeof u === 'string' && u.startsWith('data:image/'),
    );
  } catch (e) {}
  const current = homeSettings.custom_wallpaper_url;
  if (current && !GAL.includes(current)) GAL.unshift(current);
  GAL = GAL.slice(0, 8);
}
const saveGal = () => {
  try {
    localStorage.setItem('patina_gallery', JSON.stringify(GAL));
    return true;
  } catch (e) {
    return false;
  }
};
/* localStorage can be unavailable in an embedded web view. Uploads then stay usable for this session
   (Patina itself stores the wallpaper that is currently selected); with storage, the oldest images are
   dropped until the gallery fits. */
const storageOK = () => {
  try {
    localStorage.setItem('patina_probe', '1');
    localStorage.removeItem('patina_probe');
    return true;
  } catch (e) {
    return false;
  }
};
function persistGal() {
  if (!storageOK()) return;
  while (!saveGal() && GAL.length > 1) GAL.pop();
}
const FOLDERS = [
  ['cat', 'Cats'],
  ['color', 'Colors'],
  ['photo', 'Photos'],
  ['custom', 'Custom'],
];
const plusSvg =
  '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 12h14"/><path d="M12 5v14"/></svg>';
const PHOTO_COLORS = [
  'linear-gradient(#9fb4bd,#5d7a66)',
  'linear-gradient(#7fa65a,#2f4a2c)',
  'linear-gradient(#e9b872,#6b5a48)',
  'linear-gradient(#a9c4e4,#5c6f8c)',
];
const itemsOf = (id) =>
  id === 'custom'
    ? GAL.map((u, i) => ({ id: 'u:' + i, n: 'Image ' + (GAL.length - i), c: 'custom', url: u, i }))
    : Object.values(BYID).filter((w) => w.c === id);
const isSel = (w, sel, d) => (w.url ? sel === 'custom' && d.custom_wallpaper_url === w.url : w.id === sel);
function paintCell(el, w, px) {
  if (w.url) {
    el.style.backgroundImage = 'url(' + JSON.stringify(w.url) + ')';
    return;
  }
  if (w.photo) {
    const im = new Image();
    im.onload = () => (el.style.backgroundImage = `url(${im.src})`);
    im.onerror = () => {
      if (el.classList.contains('wp')) el.remove();
    };
    im.src = purl(w.photo, px, 55);
    return;
  }
  el.style.background = w.id === 'theme' ? palette(draft).bg : w.bg;
  if (w.cat) {
    el.classList.add('cat');
    el.style.setProperty('--c', w.cat[0]);
    el.style.setProperty('--o', Math.min(1, w.cat[1] * 3));
  }
}
function renderWalls(anim) {
  const g = $('walls'),
    sel = wallId(draft),
    f = FOLDERS.find((x) => x[0] === wview);
  if (!f) wview = null;
  g.className = 'walls ' + (f ? 'gallery' : 'folders') + (anim === false ? ' noanim' : '');
  clearNode(g);
  $('wback').hidden = !f;
  $('wtitle').textContent = f ? f[1] : 'Folders';
  if (!f) {
    FOLDERS.forEach(([id, n], i) => {
      const items = itemsOf(id),
        b = document.createElement('button');
      b.type = 'button';
      b.className = 'folder' + (items.some((w) => isSel(w, sel, draft)) ? ' has' : '');
      b.style.setProperty('--i', i);
      const m = document.createElement('div');
      m.className = 'mosaic';
      if (!items.length) {
        const c = document.createElement('div');
        c.className = 'cell empty';
        c.innerHTML = plusSvg;
        m.appendChild(c);
      }
      items.slice(0, 4).forEach((w, n) => {
        const c = document.createElement('div');
        c.className = 'cell';
        // No photo is requested before its folder is opened: show scenery colours instead.
        if (w.photo) c.style.background = PHOTO_COLORS[n];
        else paintCell(c, w, 180);
        m.appendChild(c);
      });
      b.appendChild(m);
      const l = document.createElement('div');
      l.className = 'flabel';
      l.innerHTML = `<span>${n}</span><em>${items.length}</em>`;
      b.appendChild(l);
      b.onclick = () => {
        wview = id;
        renderWalls(true);
      };
      g.appendChild(b);
    });
    return;
  }
  let k = 0;
  if (f[0] === 'custom' && GAL.length < 8) {
    const a = document.createElement('button');
    a.type = 'button';
    a.className = 'wp add';
    a.style.setProperty('--i', k++);
    a.innerHTML = plusSvg + '<span>Add image</span>';
    a.onclick = () => $('image-file').click();
    g.appendChild(a);
  }
  itemsOf(f[0]).forEach((w) => {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'wp' + (isSel(w, sel, draft) ? ' sel' : '');
    b.style.setProperty('--i', k++);
    b.title = b.ariaLabel = w.n;
    paintCell(b, w, 320);
    const cp = document.createElement('span');
    cp.className = 'cap';
    cp.textContent = w.n;
    b.appendChild(cp);
    if (w.url) {
      const r = document.createElement('span');
      r.className = 'rm';
      r.innerHTML = cross;
      r.title = 'Remove';
      r.onclick = (e) => {
        e.stopPropagation();
        removeImg(w.i);
      };
      b.appendChild(r);
    }
    b.onclick = () => (w.url ? chooseCustom(w.url) : chooseWallpaper(w.id));
    g.appendChild(b);
  });
}
function chooseCustom(u) {
  draft.wallpaper = 'custom';
  draft.custom_wallpaper_url = u;
  $('wallpaper-name').textContent = 'Your image';
  paint(draft);
  renderWalls(false);
  liveSave();
}
function removeImg(i) {
  const u = GAL[i];
  GAL.splice(i, 1);
  saveGal();
  if (draft.custom_wallpaper_url === u) {
    draft.wallpaper = 'theme';
    draft.custom_wallpaper_url = '';
  }
  paint(draft);
  renderWalls(false);
  liveSave();
}
function chooseWallpaper(id) {
  draft.wallpaper = id;
  $('wallpaper-name').textContent =
    id === 'custom'
      ? 'Your image'
      : BYID[id] && BYID[id].photo
        ? 'Photo from Unsplash'
        : 'Opening the Photos folder loads small previews from Unsplash (free to use).';
  paint(draft);
  renderWalls(false);
  liveSave();
}
function wireWallpapers() {
  $('wback').onclick = () => {
    wview = null;
    renderWalls(true);
  };
  $('image-file').addEventListener('change', (e) => {
    const f = e.target.files && e.target.files[0];
    e.target.value = '';
    if (!f) return;
    if (!['image/png', 'image/jpeg', 'image/webp', 'image/gif'].includes(f.type) || f.size > 25 * 1024 * 1024) {
      $('error').textContent = 'Choose a PNG, JPEG, WebP, or GIF under 25 MB.';
      return;
    }
    const r = new FileReader();
    r.onload = () => {
      const img = new Image();
      img.onload = () => {
        const k = Math.min(1, 2560 / Math.max(img.width, img.height)),
          c = document.createElement('canvas');
        c.width = Math.max(1, Math.round(img.width * k));
        c.height = Math.max(1, Math.round(img.height * k));
        const x = c.getContext('2d');
        x.fillStyle = '#171916';
        x.fillRect(0, 0, c.width, c.height);
        x.drawImage(img, 0, 0, c.width, c.height);
        const u = [0.82, 0.7, 0.5].map((q) => c.toDataURL('image/jpeg', q)).find((u) => u.length < 5e6) || c.toDataURL('image/jpeg', 0.3);
        GAL.unshift(u);
        GAL = GAL.slice(0, 8);
        persistGal();
        $('error').textContent = '';
        wview = 'custom';
        chooseCustom(u);
        renderWalls(true);
      };
      img.onerror = () => ($('error').textContent = 'That image could not be opened.');
      img.src = String(r.result);
    };
    r.onerror = () => ($('error').textContent = 'That image could not be opened.');
    r.readAsDataURL(f);
  });
}
