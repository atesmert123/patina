// Page half of the ad blocker: hides ad boxes, skips YouTube ads and reports what was blocked.
// Network blocking is done natively on macOS and by adblock_network.js elsewhere.
// Placeholders: the enabled flag (bool) and the options ({cosmetic, youtube, strict, allow:[hosts]}).
// Leaves no globals. Re-running it with new values updates the first run through a private DOM event.
(() => {
  const CHANNEL = '\u2063patina-blocker';
  const raw = __BLOCK_OPTIONS__;

  // Pausing a site also pauses the third-party frames inside it.
  const ancestors = location.ancestorOrigins;
  let siteHost = location.hostname;
  try { if (ancestors && ancestors.length) siteHost = new URL(ancestors[ancestors.length - 1]).hostname; } catch (_) {}
  const allow = Array.isArray(raw.allow) ? raw.allow : [];
  const next = {
    on: __BLOCK_ENABLED__ && !allow.some(host => siteHost === host || siteHost.endsWith('.' + host)),
    cosmetic: raw.cosmetic !== false,
    youtube: raw.youtube !== false,
    strict: raw.strict === true
  };
  // Already running here: the listener takes the new options and cancels the event.
  if (!document.dispatchEvent(new CustomEvent(CHANNEL, { detail: next, cancelable: true }))) return;
  if (!next.on) return;

  let options = next;
  const pageHost = location.hostname;
  const isYouTube = /(^|\.)youtube(-nocookie)?\.com$/.test(pageHost);

  // --- 1. Cosmetic rules -------------------------------------------------------------------
  // Only ad-network markup and unambiguous ad-slot names. Words that also describe real content
  // (.advertising, .advert, [data-ad], "ad") are never enough on their own.
  const GENERIC = 'ins.adsbygoogle,ins[data-ad-slot],ins[data-ad-client],[id^="google_ads_iframe"],[id^="div-gpt-ad"],' +
    '[id^="aswift_"],[data-google-query-id],iframe[src*="doubleclick.net/"],iframe[src*="googlesyndication.com/"],' +
    'iframe[src*="amazon-adsystem.com/"],iframe[src*="taboola.com/"],iframe[src*="outbrain.com/"],' +
    '[id^="taboola-"],.trc_rbox_container,.OUTBRAIN,[id^="outbrain_widget"],' +
    ':is(div,aside,section):is(.ad-slot,.ad-unit,.ad-banner,.banner-ad,.ad-container,.ad-wrapper,.ad-placeholder,' +
    '.ads-container,.sidebar-ad,.leaderboard-ad,.dfp-ad,.gpt-ad,.google-ad),:is(div,aside).advertisement';
  // Strict adds the vague names, but only when the box really holds an ad frame or script.
  const STRICT = ':is(div,aside,section,li):is(.ad,.ads,.advert,.advertising,.advertisement,.sponsored,.top-ad,#ad,#ads)' +
    ':has(>iframe,>ins,>script,>*>iframe,>*>ins)';
  const YOUTUBE = '#masthead-ad,#player-ads,ytd-ad-slot-renderer,ytd-in-feed-ad-layout-renderer,ytd-banner-promo-renderer,' +
    'ytd-statement-banner-renderer,ytd-display-ad-renderer,ytd-promoted-sparkles-web-renderer,ytd-promoted-video-renderer,' +
    'ytd-companion-slot-renderer,ytd-action-companion-ad-renderer,ytd-player-legacy-desktop-watch-ads-renderer,' +
    '.ytp-ad-overlay-container,.ytp-ad-image-overlay';
  const HIDE = '{display:none!important}';

  // A constructed sheet paints from the first frame, ignores the page's CSP and adds no node that
  // could upset hydration. Old engines get a <style> element.
  const constructed = 'adoptedStyleSheets' in document && 'replaceSync' in CSSStyleSheet.prototype;
  const sheet = constructed ? new CSSStyleSheet() : document.createElement('style');
  function applyCss() {
    let css = '';
    if (options.on && options.cosmetic) {
      css = GENERIC + HIDE;
      if (options.strict) css += STRICT + HIDE;
      if (isYouTube && options.youtube) css += YOUTUBE + HIDE;
    }
    if (constructed) sheet.replaceSync(css); else sheet.textContent = css;
    attachCss();
  }
  function attachCss() {
    if (!constructed) {
      if (!sheet.isConnected) (document.head || document.documentElement).appendChild(sheet);
    } else if (!document.adoptedStyleSheets.includes(sheet)) {
      document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
    }
  }
  applyCss();
  // Pages that assign their own adoptedStyleSheets while loading drop ours: put it back.
  addEventListener('DOMContentLoaded', attachCss, { once: true });
  addEventListener('load', attachCss, { once: true });

  // --- 2. Reporting -------------------------------------------------------------------------
  // Sends the hosts of failed third-party loads. Native code decides which were really blocked.
  const seen = new Set();
  let queue = [], timer = 0;
  function flush() {
    timer = 0;
    const message = 'adblock-check|' + queue.splice(0, 60).join(',');
    try { (window.ipc || window.webkit.messageHandlers.ipc).postMessage(message); } catch (_) { queue = []; }
    if (queue.length) timer = setTimeout(flush, 500);
  }
  function note(address) {
    if (!options.on || !address || seen.size > 2000) return;
    let url;
    try { url = new URL(address, location.href); } catch (_) { return; }
    const host = url.hostname, key = host + url.pathname;
    if (!/^http/.test(url.protocol) || !host || seen.has(key) || host === pageHost ||
        host.endsWith('.' + pageHost) || pageHost.endsWith('.' + host)) return;
    seen.add(key);
    queue.push(host);
    if (!timer) timer = setTimeout(flush, 500);
  }
  const LOADERS = { SCRIPT: 'src', IMG: 'src', IFRAME: 'src', LINK: 'href' };
  addEventListener('error', event => {
    const node = event.target, attribute = node && LOADERS[node.tagName];
    if (attribute) note((attribute === 'src' && node.currentSrc) || node[attribute]);
  }, true);
  // Blocked frames fire no error event.
  addEventListener('load', () => document.querySelectorAll('iframe[src]').forEach(frame => note(frame.src)), { once: true });
  // Rejected fetches are not observed: that needs a wrapped window.fetch, which bot checks notice
  // (its toString changes), and the scripts that would call trackers are themselves blocked.

  // --- 3. googletag stand-in ----------------------------------------------------------------
  // Pages that queue work on Google's ad library keep working although it never loads.
  let standIn = null;
  function setGoogletag() {
    try {
      if (!options.on) {
        if (standIn && window.googletag === standIn) delete window.googletag;
        return;
      }
      if (window.googletag) return;
      const run = callback => { if (typeof callback === 'function') queueMicrotask(() => { try { callback(); } catch (_) {} }); return 1; };
      const known = { cmd: { push: (...callbacks) => callbacks.map(run).length }, apiReady: true, pubadsReady: true };
      standIn = new Proxy(function () {}, {
        get: (_, key) => (key in known ? known[key] : key === Symbol.toPrimitive ? () => '' : key === 'then' ? undefined : standIn),
        apply: () => standIn,
        construct: () => standIn
      });
      Object.defineProperty(window, 'googletag', { value: standIn, writable: true, configurable: true, enumerable: false });
    } catch (_) {}
  }
  setGoogletag();

  // --- 4. YouTube ---------------------------------------------------------------------------
  // Driven only by media events and the player's class attribute: nothing runs while idle.
  if (isYouTube) {
    const players = new WeakMap();
    const step = player => {
      const state = players.get(player), video = player.querySelector('video');
      if (!video) return;
      const showing = player.classList.contains('ad-showing') && options.on && options.youtube;
      if (showing) {
        if (!state.saved) {
          state.saved = { rate: video.playbackRate || 1, muted: video.muted };
          queue.push('g.doubleclick.net'); // counts the skipped ad
          if (!timer) timer = setTimeout(flush, 500);
        }
        const skip = player.querySelector('.ytp-skip-ad-button,.ytp-ad-skip-button,.ytp-ad-skip-button-modern,.ytp-ad-skip-button-slot button');
        if (skip) skip.click();
        if (!video.muted) video.muted = true;
        try { if (video.playbackRate !== 16) video.playbackRate = 16; } catch (_) {}
        if (isFinite(video.duration) && video.currentTime < video.duration - 0.2) video.currentTime = video.duration - 0.1;
      } else if (state.saved) {
        video.playbackRate = state.saved.rate;
        video.muted = state.saved.muted;
        state.saved = null;
      }
    };
    const onMedia = event => {
      const player = event.target.closest && event.target.closest('.html5-video-player');
      if (!player) return;
      let state = players.get(player);
      if (!state) {
        players.set(player, state = { saved: null });
        new MutationObserver(() => step(player)).observe(player, { attributes: true, attributeFilter: ['class'] });
        step(player);
      } else if (state.saved || event.type !== 'timeupdate') step(player);
    };
    for (const type of ['loadstart', 'durationchange', 'playing', 'timeupdate']) document.addEventListener(type, onMedia, true);
  }

  document.addEventListener(CHANNEL, event => {
    if (!event.detail) return;
    event.preventDefault();
    options = event.detail;
    applyCss();
    setGoogletag();
  });
})();
