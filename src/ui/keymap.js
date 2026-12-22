// Shortcut catalogue and combo helpers for trusted patina:// pages (never injected into websites).
// A is the single source of action ids: [id, message key, default combo, label, group].
// '' as the combo means "no default shortcut". Rust parses the rows, so keep each on one line, and
// keep the defaults equal to the COMMANDS table in macos.rs. ui/page.js repeats the defaults for non-mac websites.
(() => {
  if (window.__patinaKeyLayer) return;
  window.__patinaKeyLayer = 1;
  const A = [
    ['new_tab', 't', 'Mod+T', 'New tab', 'Tabs'],
    ['close_tab', 'w', 'Mod+W', 'Close tab', 'Tabs'],
    ['reopen', 'shift+t', 'Mod+Shift+T', 'Reopen closed tab', 'Tabs'],
    ['duplicate', 'shift+d', 'Mod+Shift+D', 'Duplicate tab', 'Tabs'],
    ['next_tab', 'tab', 'Mod+Tab', 'Next tab', 'Tabs'],
    ['prev_tab', 'shift+tab', 'Mod+Shift+Tab', 'Previous tab', 'Tabs'],
    ['cycle_tab', 'e', 'Mod+E', 'Next tab (alternate)', 'Tabs'],
    ['tab_search', 'k', 'Mod+K', 'Find a tab', 'Tabs'],
    ['private', 'shift+n', 'Mod+Shift+N', 'New private tab', 'Tabs'],
    ['pin_tab', 'pin_tab', '', 'Pin or unpin tab', 'Tabs'],
    ['mute_tab', 'mute_tab', 'Mod+Shift+M', 'Mute or unmute tab', 'Tabs'],
    ['sleep_tab', 'sleep_tab', '', 'Put tab to sleep', 'Tabs'],
    ['group_tab', 'group_tab', '', 'Add tab to a group', 'Tabs'],
    ['split', 'split', '', 'Split view', 'Tabs'],
    ['new_space', 'new_space', '', 'New space', 'Tabs'],
    ['next_space', 'next_space', '', 'Next space', 'Tabs'],
    ['profiles', 'profiles', '', 'Switch or manage profiles', 'Tabs'],
    ['guest', 'guest', '', 'Open a guest window', 'Tabs'],

    ['focus_address', 'l', 'Mod+L', 'Focus address bar', 'Navigation'],
    ['palette', 'palette', 'Mod+Shift+P', 'Command palette', 'Navigation'],
    ['reload', 'r', 'Mod+R', 'Reload', 'Navigation'],
    ['hard_reload', 'hard_reload', 'Mod+Alt+R', 'Reload without cache', 'Navigation'],
    ['stop', 'stop', 'Mod+.', 'Stop loading', 'Navigation'],
    ['back', '[', 'Mod+[', 'Back', 'Navigation'],
    ['forward', ']', 'Mod+]', 'Forward', 'Navigation'],
    ['home', 'shift+h', 'Mod+Shift+H', 'Go to homepage', 'Navigation'],
    ['copy_url', 'copy_url', 'Mod+Shift+C', 'Copy page address', 'Navigation'],

    ['find', 'f', 'Mod+F', 'Find in page', 'Page'],
    ['find_next', 'find_next', 'Mod+G', 'Find next', 'Page'],
    ['find_prev', 'find_prev', 'Mod+Shift+G', 'Find previous', 'Page'],
    ['reader', 'shift+r', 'Mod+Shift+R', 'Reader mode', 'Page'],
    ['print', 'p', 'Mod+P', 'Print', 'Page'],
    ['zoom_in', '+', 'Mod+=', 'Zoom in', 'Page'],
    ['zoom_out', '-', 'Mod+-', 'Zoom out', 'Page'],
    ['zoom_reset', '0', 'Mod+0', 'Reset zoom', 'Page'],
    ['fullscreen', 'shift+f', 'Mod+Shift+F', 'Full screen', 'Page'],
    ['mini_player', 'mini_player', '', 'Video mini-player', 'Page'],
    ['screenshot', 'screenshot', 'Mod+Shift+S', 'Screenshot of the visible page', 'Page'],
    ['screenshot_full', 'screenshot_full', 'Mod+Alt+Shift+S', 'Screenshot of the full page', 'Page'],
    ['save_pdf', 'save_pdf', '', 'Save page as PDF', 'Page'],
    ['translate', 'translate', '', 'Translate page with Google', 'Page'],

    ['bookmark', 'd', 'Mod+D', 'Bookmark page', 'Browser'],
    ['bookmarks', 'bookmarks', 'Mod+Alt+B', 'Show bookmarks', 'Browser'],
    ['history', 'y', 'Mod+Y', 'History', 'Browser'],
    ['downloads', 'downloads', 'Mod+Alt+L', 'Downloads', 'Browser'],
    ['settings', ',', 'Mod+,', 'Settings', 'Browser'],
    ['clear_data', 'clear_data', 'Mod+Shift+Backspace', 'Clear browsing data', 'Browser'],
    ['inspect', 'inspect', 'F12', 'Developer tools', 'Browser'],
    ['about', 'about', '', 'About Patina', 'Browser']
  ];
  window.__patinaKeyActions = A;

  let map = {}, enabled = true;
  window.__patinaSetKeymap = options => {
    options = options || {};
    map = options.map && typeof options.map === 'object' ? options.map : {};
    enabled = options.enabled !== false;
  };

  const CODES = {
    BracketLeft: '[', BracketRight: ']', Equal: '=', Minus: '-', Comma: ',', Period: '.', Slash: '/',
    Semicolon: ';', Quote: "'", Backquote: '`', Backslash: '\\', Space: 'Space'
  };
  /** 'Mod+Shift+T' for a key event, or '' while only modifiers are down. */
  window.__patinaCombo = event => {
    const typed = event.key || '', code = event.code || '';
    if (['Meta', 'Control', 'Shift', 'Alt', 'OS', 'AltGraph'].includes(typed)) return '';
    let key = /^Key[A-Z]$/.test(code) ? code.slice(3)
      : /^Digit[0-9]$/.test(code) ? code.slice(5)
      : CODES[code] || (typed.length === 1 ? typed.toUpperCase() : typed);
    if (key === '+') key = '=';
    return (event.metaKey || event.ctrlKey ? 'Mod+' : '') + (event.altKey ? 'Alt+' : '') + (event.shiftKey ? 'Shift+' : '') + key;
  };

  window.addEventListener('keydown', event => {
    if (window.__patinaRecording && window.__patinaRecord) { // the settings page is recording a shortcut
      event.preventDefault();
      event.stopImmediatePropagation();
      event.__patinaDone = 1;
      window.__patinaRecord(event);
      return;
    }
    const combo = window.__patinaCombo(event);
    if (!combo) return;
    if (!enabled) {
      if (A.some(action => action[2] === combo)) event.stopImmediatePropagation();
      return;
    }
    const swallow = () => { event.preventDefault(); event.stopImmediatePropagation(); };
    const chosen = A.find(action => map[action[0]] === combo);
    if (chosen) {
      swallow();
      if (window.ipc) window.ipc.postMessage('shortcut|' + chosen[1]);
      return;
    }
    // A default the user moved elsewhere must not fire any more.
    if (A.some(action => action[2] === combo && typeof map[action[0]] === 'string')) swallow();
  }, true);
})();
