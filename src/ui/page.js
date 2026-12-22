// Runs on every page, top frame only: reports the favicon and, where shortcuts are not native
// (Windows, Linux), forwards them. Leaves no globals.
(() => {
  if (window !== window.top) return;
  const post = message => { try { window.ipc.postMessage(message); } catch (_) {} };

  if (/^https?:$/.test(location.protocol)) {
    let sent = '', timer = 0;
    // SVG first, then the bitmap nearest above 32px, then unsized icons, then touch icons.
    const score = link => {
      const rel = link.rel.toLowerCase().split(/\s+/);
      if (link.media && !matchMedia(link.media).matches) return -1;
      if (rel.includes('icon')) {
        if (link.type === 'image/svg+xml' || /\.svg([?#]|$)/i.test(link.href)) return 1000;
        const size = parseInt(link.getAttribute('sizes'), 10) || 0;
        return !size ? 400 : size >= 32 ? 900 - Math.min(size, 512) : 300 + size;
      }
      return rel.some(name => name.startsWith('apple-touch-icon')) ? 200 : -1;
    };
    const report = () => {
      timer = 0;
      let best = location.origin + '/favicon.ico', top = -1;
      for (const link of document.querySelectorAll('link[rel][href]')) {
        const value = score(link);
        if (value > top && /^(https?:|data:image\/)/i.test(link.href) && link.href.length < 65536) { top = value; best = link.href; }
      }
      if (best !== sent) post('favicon|' + encodeURIComponent(sent = best));
    };
    const later = delay => { if (!timer) timer = setTimeout(report, delay); };
    const isLink = node => node.nodeName === 'LINK';
    const start = () => {
      report();
      // Later changes: single-page apps and unread badges, at most one report a second.
      if (document.head) new MutationObserver(records => {
        if (records.some(r => r.type === 'attributes' ? isLink(r.target) : [...r.addedNodes, ...r.removedNodes].some(isLink))) later(1000);
      }).observe(document.head, { childList: true, subtree: true, attributes: true, attributeFilter: ['href', 'rel', 'media'] });
    };
    if (document.readyState === 'loading') addEventListener('DOMContentLoaded', start, { once: true }); else start();
  }

  // false | true | {"enabled":bool,"map":{"<action id>":"<combo>"}} (what __patinaSetKeymap takes)
  const keys = __PATINA_KEYS__;
  if (!keys || keys.enabled === false) return;
  const custom = keys.map || {}, combos = {};
  // id=message key=default combo without "Mod+"; mirrors ui/keymap.js
  ('new_tab=t=T close_tab=w=W reopen=shift+t=Shift+T duplicate=shift+d=Shift+D next_tab=tab=Tab prev_tab=shift+tab=Shift+Tab ' +
    'cycle_tab=e=E tab_search=k=K private=shift+n=Shift+N pin_tab mute_tab==Shift+M sleep_tab group_tab split new_space ' +
    'next_space focus_address=l=L palette==Shift+P reload=r=R hard_reload==Alt+R stop==. back=[=[ forward=]=] home=shift+h=Shift+H ' +
    'copy_url==Shift+C find=f=F find_next==G find_prev==Shift+G reader=shift+r=Shift+R print=p=P zoom_in=+=Equal zoom_out=-=- ' +
    'zoom_reset=0=0 fullscreen=shift+f=Shift+F mini_player screenshot==Shift+S screenshot_full==Alt+Shift+S save_pdf translate bookmark=d=D bookmarks==Alt+B ' +
    'history=y=Y downloads==Alt+L settings=,=, clear_data==Shift+Backspace inspect=inspect about').split(' ').forEach(entry => {
    const [id, key, combo] = entry.split('=');
    const chosen = typeof custom[id] === 'string' ? custom[id] : id === 'inspect' ? 'F12' : combo && 'Mod+' + combo.replace('Equal', '=');
    if (chosen) combos[chosen] = key || id;
  });
  for (let digit = 1; digit <= 9; digit++) combos['Mod+' + digit] = combos['Mod+' + digit] || String(digit);
  const extra = { F5: 'r', F11: 'F11', 'Alt+ArrowLeft': '[', 'Alt+ArrowRight': ']', 'Mod+Shift+I': 'inspect', 'Mod+Shift+=': '+', 'Mod+Shift+]': 'tab', 'Mod+Shift+[': 'shift+tab' };
  const CODES = { BracketLeft: '[', BracketRight: ']', Equal: '=', Minus: '-', Comma: ',', Period: '.', Slash: '/', Semicolon: ';', Quote: "'", Backquote: '`', Backslash: '\\' };
  addEventListener('keydown', event => {
    // AltGr types characters on many layouts and reports itself as Ctrl+Alt.
    if (!event.isTrusted || event.getModifierState('AltGraph')) return;
    const code = event.code || '', typed = event.key || '';
    const key = /^(Key|Digit)/.test(code) ? code.slice(-1) : CODES[code] || (typed.length === 1 ? typed.toUpperCase() : typed);
    const combo = (event.metaKey || event.ctrlKey ? 'Mod+' : '') + (event.altKey ? 'Alt+' : '') + (event.shiftKey ? 'Shift+' : '') + key;
    const action = combos[combo] || extra[combo];
    if (!action) return;
    event.preventDefault();
    event.stopImmediatePropagation();
    post('shortcut|' + action);
  }, true);
})();
