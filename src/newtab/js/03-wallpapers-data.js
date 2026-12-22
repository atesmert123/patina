/* wallpapers: id, name, category, css background, tone, [cat color, cat opacity] */
const CATS = [
  ['cat', 'Cat'],
  ['color', 'Color'],
  ['gradient', 'Gradient'],
  ['nature', 'Nature'],
  ['water', 'Water'],
  ['sky', 'Sky'],
  ['city', 'City'],
];
const WALLS = [
  ['cat-black', 'Black cat', 'cat', '#0a0a0a', 'dark', ['#ffffff', 0.14]],
  ['cat-night', 'Ink cat', 'cat', '#151716', 'dark', ['#ffffff', 0.1]],
  ['cat-moss', 'Moss cat', 'cat', '#2b3a2e', 'dark', ['#bfd5b7', 0.2]],
  ['cat-copper', 'Copper cat', 'cat', 'linear-gradient(160deg,#a35a35,#6b3219)', 'dark', ['#f6dcc6', 0.22]],
  ['cat-mist', 'Mist cat', 'cat', '#d4e1db', 'light', ['#1f6157', 0.22]],
  ['cat-sand', 'Sand cat', 'cat', '#e6dfd0', 'light', ['#9c542c', 0.22]],
  [
    'cat-verdigris',
    'Verdigris cat',
    'cat',
    'linear-gradient(160deg,#d6e8df,#7fb3a5)',
    'light',
    ['#1f6157', 0.28],
  ],
  ['cat-slate', 'Slate cat', 'cat', 'linear-gradient(160deg,#39424d,#14181d)', 'dark', ['#cfd8e3', 0.16]],
  ['theme', 'Match theme', 'color', '', 'theme', ['', 0.05]],
  ['solid-black', 'Black', 'color', '#050505', 'dark'],
  ['solid-ink', 'Ink', 'color', '#151716', 'dark'],
  ['solid-slate', 'Slate', 'color', '#262d34', 'dark'],
  ['solid-moss', 'Moss', 'color', '#2b3a2e', 'dark'],
  ['solid-blue', 'Navy', 'color', '#1c2e4a', 'dark'],
  ['solid-copper', 'Copper', 'color', '#8c4a2b', 'dark'],
  ['solid-sand', 'Sand', 'color', '#e6dfd0', 'light'],
  ['solid-mist', 'Mist', 'color', '#d4e1db', 'light'],
  ['solid-rose', 'Blush', 'color', '#efd6d8', 'light'],
  ['solid-white', 'White', 'color', '#f5f5f2', 'light'],
  [
    'dusk',
    'Dusk',
    'gradient',
    'radial-gradient(ellipse at 50% 35%,#51404c 0%,#29212b 42%,#151319 100%)',
    'dark',
  ],
  [
    'forest',
    'Forest',
    'gradient',
    'radial-gradient(ellipse at 50% 35%,#344b3f 0%,#1b2b25 45%,#111715 100%)',
    'dark',
  ],
  [
    'night',
    'Night',
    'gradient',
    'radial-gradient(ellipse at 50% 30%,#343743 0%,#1b1d26 48%,#101115 100%)',
    'dark',
  ],
  ['grad-mono', 'Mono', 'gradient', 'linear-gradient(160deg,#2c2c2c,#080808)', 'dark'],
  ['grad-dawn', 'Dawn', 'gradient', 'linear-gradient(160deg,#f3dccb,#d8a48a)', 'light'],
  ['grad-verdigris', 'Verdigris', 'gradient', 'linear-gradient(160deg,#d6e8df,#7fb3a5)', 'light'],
  ['grad-ember', 'Ember', 'gradient', 'linear-gradient(160deg,#7b4126,#1d1512)', 'dark'],
  ['grad-ocean', 'Ocean', 'gradient', 'linear-gradient(160deg,#2f5d70,#0f1a22)', 'dark'],
  ['grad-sunset', 'Sunset', 'gradient', 'linear-gradient(170deg,#f2b27d,#a4506a 55%,#241c33)', 'dark'],
];
const PHOTOS = [
  ['nature', 'Foggy hills', 'photo-1470071459604-3b5ec3a7fe05'],
  ['nature', 'Forest light', 'photo-1441974231531-c6227db76b6e'],
  ['nature', 'Valley sun', 'photo-1469474968028-56623f02e42e'],
  ['nature', 'Snowy peaks', 'photo-1506905925346-21bda4d32df4'],
  ['nature', 'Green valley', 'photo-1426604966848-d7adac402bff'],
  ['nature', 'Mountain deer', 'photo-1472396961693-142e6e269027'],
  ['water', 'Ocean wave', 'photo-1518837695005-2083093ee35b'],
  ['water', 'Beach', 'photo-1507525428034-b723cf961d3e'],
  ['water', 'Mountain lake', 'photo-1501785888041-af3ef285b470'],
  ['water', 'Open ocean', 'photo-1505118380757-91f5f5632de0'],
  ['sky', 'Milky Way', 'photo-1419242902214-272b3f66ee7a'],
  ['sky', 'Nebula', 'photo-1534796636912-3b95b3ab5986'],
  ['sky', 'Sunrise', 'photo-1494548162494-384bba4ab999'],
  ['sky', 'Moon', 'photo-1502134249126-9f3755a50d78'],
  ['city', 'City skyline', 'photo-1477959858617-67f85cf4f1df'],
  ['city', 'Night street', 'photo-1449824913935-59a10b8d2000'],
  ['city', 'City lights', 'photo-1514565131-fce0801e5785'],
];
const purl = (id, w, q) => `https://images.unsplash.com/${id}?auto=format&fit=crop&w=${w}&q=${q}`;
const BYID = {};
WALLS.forEach(
  (w) =>
    (BYID[w[0]] = {
      id: w[0],
      n: w[1],
      c: w[2] === 'gradient' ? 'color' : w[2],
      bg: w[3],
      tone: w[4],
      cat: w[5],
    }),
);
PHOTOS.forEach(
  (p) => (BYID['photo:' + p[2]] = { id: 'photo:' + p[2], n: p[1], c: 'photo', photo: p[2], tone: 'dark' }),
);
const wallId = (s) => (!s.wallpaper || s.wallpaper === 'grain' ? 'theme' : s.wallpaper);
