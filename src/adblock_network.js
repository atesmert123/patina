// Network half of the ad blocker for platforms without native content rules (Windows, Linux).
// Inject it next to adblock.js, in any order. Re-running adblock.js alone updates this one too;
// re-running this one is harmless. Reports `adblock-check|host,...` like adblock.js does.
(() => {
  const hostRules = __UBLOCK_HOST_RULES__; // newline-separated, sorted
  if (!hostRules) return;
  const CHANNEL = '\u2063patina-blocker', PRESENT = CHANNEL + '-network';
  // Already running here: adblock.js has passed it the new options.
  if (!document.dispatchEvent(new CustomEvent(PRESENT, { cancelable: true }))) return;
  document.addEventListener(PRESENT, event => event.preventDefault());
  const pageHost = location.hostname.toLowerCase();
  const raw = __BLOCK_OPTIONS__;
  let siteHost = location.hostname;
  const ancestors = location.ancestorOrigins;
  try { if (ancestors && ancestors.length) siteHost = new URL(ancestors[ancestors.length - 1]).hostname; } catch (_) {}
  const allow = Array.isArray(raw.allow) ? raw.allow : [];
  let options = {
    on: !allow.some(host => siteHost === host || siteHost.endsWith('.' + host)),
    strict: raw.strict === true
  };
  const verdicts = new Map();
  document.addEventListener(CHANNEL, event => {
    if (event.detail) { options = event.detail; verdicts.clear(); }
  });

  // Whole domains; the list above often names only their subdomains.
  const extraHosts = new Set(['doubleclick.net', 'googlesyndication.com', 'adservice.google.com', 'adnxs.com', 'adsrvr.org',
    'criteo.com', 'taboola.com', 'outbrain.com', 'scorecardresearch.com', 'quantserve.com', 'adform.net', 'amazon-adsystem.com',
    'googletagservices.com', 'googleadservices.com', 'pubmatic.com', 'openx.net', 'rubiconproject.com', 'casalemedia.com',
    'bidswitch.net', 'sharethrough.com', 'yieldmo.com', 'advertising.com', 'media.net', 'zemanta.com', 'revcontent.com', 'mgid.com']);
  const trackerHosts = new Set(['googletagmanager.com', 'google-analytics.com', 'facebook.net', 'hotjar.com', 'segment.io',
    'segment.com', 'mixpanel.com', 'amplitude.com', 'clarity.ms', 'newrelic.com', 'sentry.io', 'branch.io', 'adjust.com',
    'matomo.org', 'onesignal.com']);
  const adPath = /(^|[/_.-])(pagead|adsbygoogle|adservice|adserver|ad-server|googleads|prebid|adsystem|admanager)([/_.?-]|$)/i;
  const strictPath = /\/(ads?|adv|adverts?|advertising|banners?|sponsor|sponsored)[/._-]/i;

  function listed(value) {
    let low = 0, high = hostRules.length;
    while (low < high) {
      const mid = (low + high) >>> 1;
      const start = mid ? hostRules.lastIndexOf('\n', mid - 1) + 1 : 0;
      const newline = hostRules.indexOf('\n', mid);
      const end = newline < 0 ? hostRules.length : newline;
      if (hostRules.slice(start, end) < value) low = end + 1; else high = start;
    }
    return hostRules.startsWith(value, low) && (low + value.length === hostRules.length || hostRules[low + value.length] === '\n');
  }
  function hostBlocked(host) {
    let verdict = verdicts.get(host);
    if (verdict === undefined) {
      const labels = host.split('.');
      verdict = false;
      for (let i = 0; i < labels.length - 1 && !verdict; i++) {
        const name = labels.slice(i).join('.');
        verdict = listed(name) || extraHosts.has(name) || (options.strict && trackerHosts.has(name));
      }
      if (verdicts.size > 5000) verdicts.clear();
      verdicts.set(host, verdict);
    }
    return verdict;
  }
  // Same site: never blocked, so visiting a listed site itself still works.
  const sameSite = host => host === pageHost || host.endsWith('.' + pageHost) || pageHost.endsWith('.' + host);

  let queue = [], timer = 0;
  function count(host) {
    queue.push(host);
    if (!timer) timer = setTimeout(() => {
      timer = 0;
      try { window.ipc.postMessage('adblock-check|' + queue.splice(0, 60).join(',')); } catch (_) {}
      queue = [];
    }, 500);
  }
  /** The host when this address must not load, otherwise ''. */
  function blocked(input) {
    if (!options.on || !input) return '';
    let url;
    try { url = new URL(typeof input === 'string' ? input : input.url || String(input), document.baseURI); } catch (_) { return ''; }
    if (!/^(https?|wss?):$/.test(url.protocol)) return '';
    const host = url.hostname;
    if (sameSite(host)) return '';
    if (hostBlocked(host) || adPath.test(url.pathname) || (options.strict && strictPath.test(url.pathname))) return host;
    return '';
  }

  // 1. Elements: stop the load before it starts and report an error, as a failed load would.
  function refuse(element, host) {
    count(host);
    setTimeout(() => element.dispatchEvent(new Event('error')), 0);
  }
  const TAGS = { SCRIPT: 'src', IMG: 'src', IFRAME: 'src', SOURCE: 'src', VIDEO: 'src', AUDIO: 'src', EMBED: 'src', LINK: 'href', OBJECT: 'data' };
  const setAttribute = Element.prototype.setAttribute;
  Element.prototype.setAttribute = new Proxy(setAttribute, {
    apply(target, element, args) {
      const attribute = element && TAGS[element.tagName];
      if (attribute && String(args[0]).toLowerCase() === attribute) {
        const host = blocked(args[1]);
        if (host) { refuse(element, host); return; }
      }
      return Reflect.apply(target, element, args);
    }
  });
  for (const [type, property] of [['Script', 'src'], ['Image', 'src'], ['IFrame', 'src'], ['Source', 'src'], ['Media', 'src'],
    ['Embed', 'src'], ['Link', 'href'], ['Object', 'data']]) {
    const proto = (window['HTML' + type + 'Element'] || {}).prototype;
    const descriptor = proto && Object.getOwnPropertyDescriptor(proto, property);
    if (!descriptor || !descriptor.set) continue;
    Object.defineProperty(proto, property, Object.assign({}, descriptor, {
      set(value) {
        const host = blocked(value);
        if (host) refuse(this, host); else descriptor.set.call(this, value);
      }
    }));
  }

  // 2. Network APIs. They fail the way an unreachable server does.
  if (window.fetch) {
    window.fetch = new Proxy(window.fetch, {
      apply(target, self, args) {
        const host = blocked(args[0]);
        if (!host) return Reflect.apply(target, self, args);
        count(host);
        return Promise.reject(new TypeError('Failed to fetch'));
      }
    });
  }
  const refused = new WeakMap();
  const xhr = XMLHttpRequest.prototype;
  xhr.open = new Proxy(xhr.open, {
    apply(target, self, args) {
      const host = blocked(args[1]);
      if (host) refused.set(self, host); else refused.delete(self);
      return Reflect.apply(target, self, args);
    }
  });
  xhr.send = new Proxy(xhr.send, {
    apply(target, self, args) {
      const host = refused.get(self);
      if (!host) return Reflect.apply(target, self, args);
      count(host);
      setTimeout(() => {
        self.dispatchEvent(new ProgressEvent('error'));
        self.dispatchEvent(new ProgressEvent('loadend'));
      }, 0);
    }
  });
  if (navigator.sendBeacon) {
    Navigator.prototype.sendBeacon = new Proxy(Navigator.prototype.sendBeacon, {
      apply(target, self, args) {
        const host = blocked(args[0]);
        if (!host) return Reflect.apply(target, self, args);
        count(host);
        return true;
      }
    });
  }
  if (window.WebSocket) {
    window.WebSocket = new Proxy(window.WebSocket, {
      construct(target, args, self) {
        const host = blocked(args[0]);
        if (host) { count(host); throw new DOMException('The connection was refused.', 'SecurityError'); }
        return Reflect.construct(target, args, self);
      }
    });
  }

  // 3. Elements that came from HTML markup.
  const checked = new WeakMap();
  const SELECTOR = 'script[src],iframe[src],img[src],source[src],video[src],link[href]';
  function check(node) {
    const address = node.src || node.href;
    if (typeof address !== 'string' || !address || checked.get(node) === address) return;
    checked.set(node, address);
    const host = blocked(address);
    if (host) { count(host); node.remove(); }
  }
  new MutationObserver(records => {
    if (!options.on) return;
    for (const record of records) {
      if (record.type === 'attributes') { if (record.target.matches(SELECTOR)) check(record.target); continue; }
      for (const node of record.addedNodes) {
        if (node.nodeType !== 1) continue;
        if (node.matches(SELECTOR)) check(node);
        if (node.firstElementChild) node.querySelectorAll(SELECTOR).forEach(check);
      }
    }
  }).observe(document, { subtree: true, childList: true, attributes: true, attributeFilter: ['src', 'href'] });
})();
