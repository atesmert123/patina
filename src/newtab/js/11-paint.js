function paint(s) {
  $('brand').style.display = s.show_brand ? 'flex' : 'none';
  $('motto').style.display = s.show_motto ? 'block' : 'none';
  $('search').style.display = s.show_search ? 'flex' : 'none';
  $('shortcuts').style.display = s.show_shortcuts ? 'block' : 'none';
  renderLinks(s);
  tickClock();
  const P = palette(s),
    id = wallId(s),
    val = s.custom_wallpaper_url || '',
    custom = id === 'custom' && (val.startsWith('data:image/') || /^https?:\/\//i.test(val)),
    w = custom ? null : BYID[id] || BYID.theme,
    bd = document.body,
    C = X().colors,
    layer = $('wallpaper-layer');
  const themed = w && w.id === 'theme',
    photo = w && w.photo;
  const own = P.dark ? 'dark' : 'light',
    tone = custom ? (probed[0] === val ? probed[1] : 'dark') : photo ? 'dark' : themed ? own : w.tone,
    // Where the background has the theme's brightness, text has the theme's colour.
    fgd = tone === own ? P.fg : tone === 'light' ? '#1d2a26' : '#f0f1eb',
    mud = themed ? P.mut : tone === 'light' ? '#3f4b46' : custom || photo ? '#d5d8d0' : '#b4b8af';
  bd.dataset.tone = tone;
  bd.dataset.wallpaper = custom ? 'custom' : photo ? 'photo' : themed ? 'theme' : 'preset';
  document.documentElement.style.colorScheme = tone;
  bd.style.background = custom || photo || themed ? P.bg : w.bg;
  bd.style.setProperty('--fg', fgd);
  bd.style.setProperty('--muted', mud);
  const look = X().chrome || {},
    radius = s.ui_style === 'sharp' ? 4 : s.ui_style === 'pill' ? 22 : Number(look.radius ?? 11);
  for (const [k, v] of Object.entries({ '--r': radius + 'px', '--bg': P.bg, '--pop-fg': P.fg, '--pop-line': P.line, '--on-accent': P.on_acc })) bd.style.setProperty(k, v);
  if (custom) layer.style.backgroundImage = 'url(' + JSON.stringify(val) + ')';
  else if (photo) {
    const u = purl(w.photo, 2000, 75);
    layer.style.backgroundImage = `linear-gradient(#00000059,#00000059),url(${u})`;
    const t = new Image();
    t.onerror = () => {
      if (layer.style.backgroundImage.includes(w.photo)) {
        layer.style.backgroundImage = 'none';
      }
    };
    t.src = u;
  } else layer.style.backgroundImage = 'none';
  const cm = $('catmark'),
    cc = w && w.cat,
    gl = X().cs === 'glass';
  if (cc) {
    cm.style.display = 'block';
    cm.classList.toggle('glassy', gl);
    cm.style.background = gl ? '' : C.cat || cc[0] || P.fg;
    cm.style.opacity = gl ? 1 : cc[1];
  } else cm.style.display = 'none';
  const set = (k, v) => (v ? bd.style.setProperty(k, v) : bd.style.removeProperty(k));
  set('--brand-c', C.brand);
  set('--motto-c', C.motto);
  set('--search-text', C.searchtext);
  set('--accent', C.accent || P.acc);
  set('--chip-bg', C.chips ? `rgba(${rgb(C.chips)},.6)` : '');
  const tt = X().title,
    ic = tt.text === false && tt.icon <= 0 ? 1.5 : tt.icon;
  bd.dataset.cs = X().cs;
  if (X().cs !== 'line' && !bd.style.getPropertyValue('--catf')) bd.style.setProperty('--catf', `url(${lazyText('cat-filled')})`);
  $('mark').classList.toggle('glassy', X().cs === 'glass');
  $('brand-text').style.display = tt.text === false ? 'none' : '';
  bd.style.setProperty('--mark-w', ic + 'em');
  bd.style.setProperty('--mark-gap', (ic > 0 && tt.text !== false ? tt.gap : 0) + 'em');
  const sb = X().sb,
    sr = $('search'),
    h = { compact: 44, comfortable: 52, large: 64 }[sb.size] || 52,
    r = sb.shape === 'pill' ? 999 : sb.shape === 'square' ? 4 : radius * 1.4,
    base = C.searchbg || (tone === own ? P.bg : tone === 'light' ? '#ffffff' : '#0f130e'),
    al = sb.style === 'outline' || sb.style === 'minimal' ? 0 : sb.opacity;
  sr.dataset.style = sb.style;
  sr.style.setProperty('--sb-h', h + 'px');
  sr.style.setProperty('--sb-r', r + 'px');
  // On the theme's own colour the bar looks like the address bar above it.
  sr.style.setProperty('--sb-bg', themed && !C.searchbg && al ? 'var(--field)' : `rgba(${rgb(base)},${al})`);
  document.documentElement.style.setProperty('--sb-w', sb.width + 'px');
  if (custom) probe(val);
  tintPanel(P);
  applyGlow();
  applyLayout();
}
