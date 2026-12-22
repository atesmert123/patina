/* Added by Patina to each extension, before its own scripts. Many extensions use parts of Chrome's
   API that WebKit lacks, and stop at the first one. These stand-ins let them go on: they answer
   "nothing there" or "not possible" and never pretend that something happened to a page. */
(() => {
  const api = globalThis.browser || globalThis.chrome;
  if (!api || !api.runtime || globalThis.__patinaCompat) return;
  // WebKit makes the objects of its API again when nobody holds them, and what was added is lost.
  const kept = [api];
  Object.defineProperty(globalThis, '__patinaCompat', { value: kept });
  const keep = (from, depth) => {
    for (const name of Object.getOwnPropertyNames(from)) {
      let part;
      try { part = from[name]; } catch (e) { continue; }
      if (part && typeof part === 'object' && !Array.isArray(part)) { kept.push(part); if (depth) keep(part, depth - 1); }
    }
  };
  keep(api, 1);
  const manifest = api.runtime.getManifest();
  const asked = new Set([...(manifest.permissions || []), ...(manifest.optional_permissions || [])]);
  // A package from a store is made for that store's browser, and picks its code by this name. Seen
  // by the extension's own pages only, never by websites.
  const chrome = /google\.com/.test(manifest.update_url || ''), firefox = !chrome && !!(manifest.browser_specific_settings || manifest.applications || {}).gecko;
  const agent = chrome ? 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36'
    : firefox ? 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10.15; rv:140.0) Gecko/20100101 Firefox/140.0' : '';
  if (agent) try { Object.defineProperty(Object.getPrototypeOf(navigator), 'userAgent', { get: () => agent, configurable: true }); } catch (e) { /* stays Safari */ }
  const event = () => {
    const all = new Set();
    return { addListener: f => { all.add(f); }, removeListener: f => { all.delete(f); }, hasListener: f => all.has(f), hasListeners: () => all.size > 0 };
  };
  /** Works with a callback and with a promise, like the real ones. */
  const gives = value => (...args) => {
    const done = args[args.length - 1], result = typeof value === 'function' ? value(...args) : value;
    if (typeof done === 'function') { queueMicrotask(() => done(result)); return undefined; }
    return Promise.resolve(result);
  };
  const add = (target, extra) => {
    if (!target) return;
    for (const [name, value] of Object.entries(extra)) {
      try { if (target[name] === undefined) target[name] = value; } catch (e) { /* read only */ }
    }
  };
  const list = (...names) => Object.fromEntries(names.map(name => [name.toUpperCase().replace(/[^A-Z0-9]/g, '_'), name]));

  add(api.runtime, {
    onSuspend: event(), onSuspendCanceled: event(), onUpdateAvailable: event(), onRestartRequired: event(), onUserScriptMessage: event(), onUserScriptConnect: event(),
    requestUpdateCheck: gives({ status: 'no_update' }),
    getContexts: gives([]),
    PlatformOs: list('mac', 'win', 'android', 'cros', 'linux', 'openbsd'),
    PlatformArch: list('arm', 'arm64', 'x86-32', 'x86-64'),
    OnInstalledReason: list('install', 'update', 'chrome_update', 'shared_module_update'),
    ContextType: { TAB: 'TAB', POPUP: 'POPUP', BACKGROUND: 'BACKGROUND', OFFSCREEN_DOCUMENT: 'OFFSCREEN_DOCUMENT', SIDE_PANEL: 'SIDE_PANEL' },
  });
  if (firefox) add(api.runtime, { getBrowserInfo: gives({ name: 'Firefox', vendor: 'Mozilla', version: '140.0', buildID: '' }) });
  add(api.action, { getUserSettings: gives({ isOnToolbar: true }), setBadgeTextColor: gives(undefined), getBadgeTextColor: gives([255, 255, 255, 255]), onUserSettingsChanged: event() });
  add(api.browserAction, { setBadgeTextColor: gives(undefined), getBadgeTextColor: gives([255, 255, 255, 255]) });
  add(api.tabs, {
    onZoomChange: event(), onHighlighted: event(), onReplaced: event(), TAB_INDEX_NONE: -1,
    TabStatus: list('unloaded', 'loading', 'complete'), MutedInfoReason: list('user', 'capture', 'extension'), WindowType: list('normal', 'popup', 'panel', 'app', 'devtools'),
  });
  add(api.windows, { onBoundsChanged: event(), WindowType: list('normal', 'popup', 'panel', 'app', 'devtools'), WindowState: list('normal', 'minimized', 'maximized', 'fullscreen') });
  add(api.commands, { onChanged: event() });
  add(api.scripting, { ExecutionWorld: { ISOLATED: 'ISOLATED', MAIN: 'MAIN' }, StyleOrigin: { AUTHOR: 'AUTHOR', USER: 'USER' } });
  add(api.storage, {
    managed: { get: gives(keys => keys && typeof keys === 'object' && !Array.isArray(keys) ? { ...keys } : {}), getBytesInUse: gives(0), onChanged: event() },
    AccessLevel: { TRUSTED_CONTEXTS: 'TRUSTED_CONTEXTS', TRUSTED_AND_UNTRUSTED_CONTEXTS: 'TRUSTED_AND_UNTRUSTED_CONTEXTS' },
  });
  for (const area of ['local', 'sync', 'session']) add(api.storage && api.storage[area], { setAccessLevel: gives(undefined) });
  add(api.extension, { ViewType: { TAB: 'tab', POPUP: 'popup' } });
  add(api.contextMenus, { ContextType: list('all', 'page', 'frame', 'selection', 'link', 'editable', 'image', 'video', 'audio', 'launcher', 'browser_action', 'page_action', 'action'), ItemType: list('normal', 'checkbox', 'radio', 'separator') });
  add(api.webNavigation, { onHistoryStateUpdated: event(), onReferenceFragmentUpdated: event(), onCreatedNavigationTarget: event(), onTabReplaced: event() });
  add(api.declarativeNetRequest, {
    ResourceType: list('main_frame', 'sub_frame', 'stylesheet', 'script', 'image', 'font', 'object', 'xmlhttprequest', 'ping', 'csp_report', 'media', 'websocket', 'other'),
    RuleActionType: { BLOCK: 'block', REDIRECT: 'redirect', ALLOW: 'allow', UPGRADE_SCHEME: 'upgradeScheme', MODIFY_HEADERS: 'modifyHeaders', ALLOW_ALL_REQUESTS: 'allowAllRequests' },
    HeaderOperation: list('append', 'set', 'remove'), DomainType: { FIRST_PARTY: 'firstParty', THIRD_PARTY: 'thirdParty' },
    getAvailableStaticRuleCount: gives(30000), getDisabledRuleIds: gives([]), DYNAMIC_RULESET_ID: '_dynamic', SESSION_RULESET_ID: '_session',
  });

  if (asked.has('notifications')) add(api, { notifications: {
    create: gives(id => typeof id === 'string' ? id : String(Date.now())), update: gives(false), clear: gives(false), getAll: gives({}), getPermissionLevel: gives('denied'),
    onClicked: event(), onClosed: event(), onButtonClicked: event(), onPermissionLevelChanged: event(), onShowSettings: event(),
    TemplateType: list('basic', 'image', 'list', 'progress'), PermissionLevel: list('granted', 'denied'),
  } });
  if (asked.has('idle')) add(api, { idle: { queryState: gives('active'), setDetectionInterval: () => {}, getAutoLockDelay: gives(0), onStateChanged: event(), IdleState: list('active', 'idle', 'locked') } });
  // Settings of the browser that an extension can neither read nor change here.
  if (asked.has('privacy')) {
    const setting = () => ({ get: gives({ value: false, levelOfControl: 'not_controllable' }), set: gives(undefined), clear: gives(undefined), onChange: event() });
    const group = () => { const known = {}; return new Proxy(known, { get: (all, name) => typeof name === 'string' && name !== 'then' ? all[name] || (all[name] = setting()) : undefined }); };
    add(api, { privacy: { network: group(), services: group(), websites: group(), IPHandlingPolicy: list('default', 'default_public_and_private_interfaces', 'default_public_interface_only', 'disable_non_proxied_udp') } });
  }
  add(api, { management: {
    getSelf: gives(() => ({ id: api.runtime.id, name: manifest.name, version: manifest.version, description: manifest.description || '', enabled: true, mayDisable: true, type: 'extension', installType: 'normal', permissions: manifest.permissions || [], hostPermissions: manifest.host_permissions || [] })),
    getAll: gives([]), onInstalled: event(), onUninstalled: event(), onEnabled: event(), onDisabled: event(),
  } });

  // One rule that WebKit cannot read would make it refuse all the others with it.
  for (const name of ['updateDynamicRules', 'updateSessionRules']) {
    const rules = api.declarativeNetRequest, real = rules && rules[name];
    if (typeof real !== 'function' || typeof rules.isRegexSupported !== 'function') continue;
    const checked = async options => {
      const wanted = options && options.addRules;
      if (!Array.isArray(wanted) || !wanted.some(rule => rule && rule.condition && rule.condition.regexFilter)) return real.call(rules, options);
      const good = await Promise.all(wanted.map(async rule => {
        const condition = rule && rule.condition;
        if (!condition || !condition.regexFilter) return true;
        try { return (await rules.isRegexSupported({ regex: condition.regexFilter, isCaseSensitive: condition.isUrlFilterCaseSensitive === true })).isSupported; } catch (e) { return false; }
      }));
      const left = wanted.filter((_, i) => good[i]);
      if (left.length < wanted.length) console.warn(`Patina: ${wanted.length - left.length} rules were left out, WebKit cannot read them.`);
      return real.call(rules, { ...options, addRules: left });
    };
    rules[name] = (options, done) => typeof done === 'function' ? void checked(options).then(() => done(), error => { console.error(error); done(); }) : checked(options);
  }

  // WebKit only reports requests to background pages that always run.
  const background = manifest.background || {};
  const persistent = manifest.manifest_version === 2 && background.persistent !== false;
  if (!persistent) {
    if (asked.has('webRequest')) add(api, { webRequest: {} });
    if (api.webRequest) for (const name of ['onBeforeRequest', 'onBeforeSendHeaders', 'onSendHeaders', 'onHeadersReceived', 'onAuthRequired', 'onResponseStarted', 'onBeforeRedirect', 'onCompleted', 'onErrorOccurred']) {
      const own = event();
      // The events themselves cannot be replaced, their functions can.
      if (api.webRequest[name]) Object.assign(api.webRequest[name], own); else add(api.webRequest, { [name]: own });
    }
  }
  add(api.webRequest, {
    handlerBehaviorChanged: gives(undefined), MAX_HANDLER_BEHAVIOR_CHANGED_CALLS_PER_10_MINUTES: 20,
    ResourceType: list('main_frame', 'sub_frame', 'stylesheet', 'script', 'image', 'font', 'object', 'xmlhttprequest', 'ping', 'csp_report', 'media', 'websocket', 'other'),
    OnBeforeRequestOptions: { BLOCKING: 'blocking', REQUEST_BODY: 'requestBody', EXTRA_HEADERS: 'extraHeaders' },
    OnBeforeSendHeadersOptions: { REQUEST_HEADERS: 'requestHeaders', BLOCKING: 'blocking', EXTRA_HEADERS: 'extraHeaders' },
    OnSendHeadersOptions: { REQUEST_HEADERS: 'requestHeaders', EXTRA_HEADERS: 'extraHeaders' }, OnAuthRequiredOptions: { RESPONSE_HEADERS: 'responseHeaders', BLOCKING: 'blocking', ASYNC_BLOCKING: 'asyncBlocking', EXTRA_HEADERS: 'extraHeaders' },
    OnResponseStartedOptions: { RESPONSE_HEADERS: 'responseHeaders', EXTRA_HEADERS: 'extraHeaders' }, OnBeforeRedirectOptions: { RESPONSE_HEADERS: 'responseHeaders', EXTRA_HEADERS: 'extraHeaders' }, OnCompletedOptions: { RESPONSE_HEADERS: 'responseHeaders', EXTRA_HEADERS: 'extraHeaders' },
    OnHeadersReceivedOptions: { BLOCKING: 'blocking', RESPONSE_HEADERS: 'responseHeaders', EXTRA_HEADERS: 'extraHeaders' },
  });

  // WebKit throws when a background script that can be paused adds a listener after its start, and
  // that ends the script. Tab changes are taken from the start and passed on; for anything else the
  // late listener is left out.
  const inBackground = typeof document === 'undefined' || location.pathname.includes('_generated_background_page');
  if (!persistent && inBackground) {
    let early = true;
    setTimeout(() => { early = false; });
    const late = (target, name) => {
      const real = target && target[name];
      if (!real || typeof real.addListener !== 'function') return;
      const direct = real.addListener.bind(real), relayed = target === api.tabs && ['onUpdated', 'onActivated', 'onRemoved', 'onCreated'].includes(name) && asked.has('tabs');
      if (relayed) {
        const listeners = new Set();
        direct((...args) => { for (const f of [...listeners]) { try { f(...args); } catch (e) { console.error(e); } } });
        Object.assign(real, { addListener: f => { listeners.add(f); }, removeListener: f => { listeners.delete(f); }, hasListener: f => listeners.has(f), hasListeners: () => listeners.size > 0 });
        return;
      }
      real.addListener = (...args) => {
        try { return direct(...args); } catch (error) { if (early) throw error; console.warn(`Patina: ${name} was left out, it was added too late.`); return undefined; }
      };
    };
    for (const part of ['tabs', 'windows', 'runtime', 'alarms', 'commands', 'contextMenus', 'webNavigation', 'cookies', 'permissions', 'action']) {
      if (api[part]) for (const name of Object.getOwnPropertyNames(api[part])) if (/^on[A-Z]/.test(name)) late(api[part], name);
    }
  }
})();
