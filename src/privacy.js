// Global Privacy Control, Do Not Track, and tracking parameters removed from the address.
(() => {
  try {
    Object.defineProperty(Navigator.prototype, 'globalPrivacyControl', { get: () => true, configurable: true, enumerable: true });
    Object.defineProperty(Navigator.prototype, 'doNotTrack', { get: () => '1', configurable: true, enumerable: true });
  } catch (_) {}
  if (window !== window.top || !/^https?:$/.test(location.protocol) || location.search.length < 2) return;

  // Click and campaign ids only. Affiliate tags are left alone.
  const TRACKING = /^(utm_\w+|fbclid|gclid|gclsrc|dclid|gbraid|wbraid|gad_source|gad_campaignid|srsltid|msclkid|mc_[ce]id|igshid?|yclid|ymclid|ysclid|twclid|ttclid|li_fat_id|epik|rdt_cid|sccid|_hsenc|_hsmi|__hs(tc|sc|fp)|hsctatracking|vero_(id|conv)|oly_(enc|anon)_id|rb_clickid|wickedid|_openstat|ml_subscriber(_hash)?|_branch_(match_id|referrer)|_bta_(tid|c)|ncid|cvid|mtm_\w+|pk_(campaign|kwd|source|medium|content))$/i;
  // Meaningful names elsewhere, so only on the sites that use them for share tracking.
  const SITES = [
    [/(^|\.)(youtube\.com|youtu\.be|spotify\.com)$/, /^(si|pp)$/],
    [/(^|\.)(twitter|x)\.com$/, /^(s|t|ref_src|ref_url)$/],
    [/(^|\.)instagram\.com$/, /^(igsh|img_index_src)$/]
  ];
  // A signature may cover every parameter, and sign-in or mail-preference pages may need theirs.
  const SIGNED = /^(sig|sign|signature|hmac|hash|token|jwt|policy|key-pair-id|expires|x-(amz|goog|oss)-.*|code|state|nonce|samlrequest|samlresponse)$/i;
  if (/unsubscribe|opt-?out|preferences|oauth|authorize|callback|verify/i.test(location.pathname)) return;

  // Work on the raw text: re-encoding the parameters that stay could change their meaning.
  const parts = location.search.slice(1).split('&');
  const nameOf = part => { try { return decodeURIComponent(part.split('=')[0]); } catch (_) { return ''; } };
  if (parts.some(part => SIGNED.test(nameOf(part)))) return;
  const site = SITES.find(entry => entry[0].test(location.hostname));
  const kept = parts.filter(part => !TRACKING.test(nameOf(part)) && !(site && site[1].test(nameOf(part))));
  if (kept.length === parts.length) return;
  try { history.replaceState(history.state, '', location.pathname + (kept.length ? '?' + kept.join('&') : '') + location.hash); } catch (_) {}
})();
