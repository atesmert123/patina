//! Ad and tracker blocking: rules for WebKit's content blocker and host lookups.
//!
//! The host list is embedded as sorted text and searched in place, so nothing has to be
//! built in memory. Only third-party subresources are blocked, never a page itself.

/// One host per line, sorted by bytes. Shared with adblock.js.
pub static HOST_RULES: &str = include_str!("../assets/ublock-origin/host-rules.txt");

/// Ad networks missing from the list because its sources write their rules differently.
/// Keep in step with `adHosts` in adblock.js.
pub const AD_HOSTS: &[&str] = &[
    "doubleclick.net", "googlesyndication.com", "adservice.google.com", "adnxs.com", "adsrvr.org", "criteo.com",
    "taboola.com", "outbrain.com", "scorecardresearch.com", "quantserve.com", "adform.net", "amazon-adsystem.com",
    "googletagservices.com", "googleadservices.com", "pubmatic.com", "openx.net", "rubiconproject.com",
    "casalemedia.com", "bidswitch.net", "sharethrough.com", "yieldmo.com", "advertising.com", "media.net",
    "zemanta.com", "revcontent.com", "mgid.com",
];

/// Extra hosts of strict mode. Keep in step with `trackerHosts` in adblock.js.
pub const TRACKER_HOSTS: &[&str] = &[
    "googletagmanager.com", "google-analytics.com", "facebook.net", "hotjar.com", "segment.io", "segment.com",
    "mixpanel.com", "amplitude.com", "clarity.ms", "newrelic.com", "sentry.io", "branch.io", "adjust.com",
    "matomo.org", "onesignal.com",
];

/// Listed hosts that are never blocked: fraud and robot checks of sign-in and payment
/// pages. Without them logins and purchases get refused.
const EXEMPT: &[&str] = &[
    "a.hcaptcha.com", "beacon.riskified.com", "client.perimeterx.net", "fpt.microsoft.com", "fst-ec.perimeterx.net",
    "i.paypal.com", "imgs.signifyd.com",
];

/// Hosts where a path that looks like an advert is not one, or matters too much to guess.
const PATHS_ALLOWED: &[&str] = &[
    "youtube.com", "youtube-nocookie.com", "ytimg.com", "googlevideo.com", "accounts.google.com", "gstatic.com",
    "recaptcha.net", "hcaptcha.com", "challenges.cloudflare.com", "stripe.com", "paypal.com", "paypalobjects.com",
    "braintreegateway.com", "adyen.com", "klarna.com", "apple.com", "icloud.com", "login.microsoftonline.com",
    "live.com", "github.com", "githubusercontent.com", "jsdelivr.net", "unpkg.com", "cdnjs.cloudflare.com",
];

/// Path words of ad servers, as in `adPath` in adblock.js.
const AD_PATHS: &[&str] = &[
    "pagead", "adsbygoogle", "adservice", "adserver", "ad-server", "googleads", "prebid", "adsystem", "admanager",
];

/// Folder names blocked in strict mode, as in `strictPath` in adblock.js.
const STRICT_PATHS: &[&str] = &["ads?", "adv", "adverts?", "advertising", "banners?", "sponsor", "sponsored"];

/// WebKit refuses lists with more rules.
const MAX_RULES: usize = 150_000;

/// Change this when the shape of the rules changes, so compiled lists are renewed.
const FORMAT: u64 = 2;

/// Is this host (or a parent of it) on the standard list?
pub fn is_blocked_host(host: &str) -> bool {
    let host = normalize(host);
    if on_list(&host, |h| EXEMPT.contains(&h)) {
        return false;
    }
    on_list(&host, |h| sorted_contains(HOST_RULES, h) || AD_HOSTS.contains(&h))
}

/// The standard list for the page script that blocks requests where WebKit's rule lists do not exist.
#[cfg(not(target_os = "macos"))]
pub fn page_host_rules() -> String {
    HOST_RULES.lines().filter(|host| !EXEMPT.contains(host)).collect::<Vec<_>>().join("\n")
}

/// Is this host on the additional list of strict mode?
pub fn is_tracker_host(host: &str) -> bool {
    on_list(&normalize(host), |h| TRACKER_HOSTS.contains(&h))
}

/// Changes whenever the lists do; use it in the ids of compiled rule lists.
pub fn version() -> String {
    static VERSION: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    let hash = VERSION.get_or_init(|| {
        let mut hash = 0xcbf2_9ce4_8422_2325 ^ FORMAT;
        let lists = [AD_HOSTS, TRACKER_HOSTS, EXEMPT, PATHS_ALLOWED, AD_PATHS, STRICT_PATHS];
        let words = lists.iter().flat_map(|list| list.iter().copied());
        for text in words.chain([HOST_RULES, crate::filters::NETWORK, crate::filters::COSMETIC]) {
            for chunk in text.as_bytes().chunks(8) {
                let mut word = [0; 8];
                word[..chunk.len()].copy_from_slice(chunk);
                hash = (hash ^ u64::from_le_bytes(word)).wrapping_mul(0x100_0000_01b3).rotate_left(23);
            }
        }
        hash
    });
    format!("{hash:016x}")
}

/// The standard rules: the embedded list, the ad networks and ad server paths.
pub fn standard_rules_json() -> String {
    let mut rules = host_rules(HOST_RULES, AD_HOSTS);
    crate::filters::exceptions(&mut rules, crate::filters::NETWORK);
    // Last, so that it also holds where a parent of the host is listed.
    rules.allow(EXEMPT);
    rules.finish()
}

/// Addresses on sites that show their own ads, or on hosts that serve other things as well.
pub fn address_rules_json() -> String {
    let mut rules = Rules::new(crate::filters::NETWORK.len() * 5);
    crate::filters::network_rules(&mut rules, crate::filters::NETWORK);
    rules.allow(EXEMPT);
    rules.finish()
}

/// What to hide: the boxes ads leave behind, and ads that are part of the page.
pub fn cosmetic_rules_json() -> String {
    let mut rules = Rules::new(crate::filters::COSMETIC.len() * 2);
    crate::filters::cosmetic_rules(&mut rules, crate::filters::COSMETIC);
    rules.finish()
}

/// WebKit content rules that block `host_rules` (one host per line, sorted) and `extra`,
/// each with its subdomains, plus typical ad server paths.
fn host_rules(host_rules: &str, extra: &[&str]) -> Rules {
    let mut rules = Rules::new(host_rules.len() * 9);
    for word in AD_PATHS {
        // The word may be anywhere in the path, but must stand alone.
        rules.block(&format!("^[^:]+://[^/?]+/([^?]*[/_.-])?{word}[/_.?-]"));
        rules.block(&format!("^[^:]+://[^/?]+/([^?]*[/_.-])?{word}$"));
    }
    // Cancels the rules above, so it has to come before the hosts.
    rules.allow(PATHS_ALLOWED);
    let listed = |host: &str| sorted_contains(host_rules, host) || extra.contains(&host);
    for (index, host) in extra.iter().copied().chain(host_rules.lines()).enumerate() {
        let host = host.trim();
        let repeated = index >= extra.len() && extra.contains(&host);
        let parent = host.split_once('.').is_some_and(|(_, parent)| on_list(parent, listed));
        if valid_host(host) && !repeated && !parent && !EXEMPT.contains(&host) {
            rules.block_host(host);
        }
    }
    rules
}

/// The same rules without embedded frames, for systems whose WebKit does not know the type
/// "child-document" and therefore refuses the whole list. adblock.js still removes frames.
pub fn without_frames(json: &str) -> String {
    // A rule only for frames would be left without a type, which means all of them.
    json.replace("\"resource-type\":[\"child-document\"]", "\"resource-type\":[\"svg-document\"]").replace(",\"child-document\"", "").replace("\"child-document\",", "")
}

/// Additional rules of strict mode: trackers and paths that look like adverts.
pub fn strict_rules_json() -> String {
    let mut rules = Rules::new(8 * 1024);
    for word in STRICT_PATHS {
        rules.block(&format!("^[^:]+://[^/?]+/([^?]*/)?{word}[/._-]"));
    }
    rules.allow(PATHS_ALLOWED);
    for host in TRACKER_HOSTS {
        rules.block_host(host);
    }
    rules.finish()
}

/// A list in WebKit's format, written as text because it is long.
pub struct Rules {
    json: String,
    count: usize,
}

impl Rules {
    pub fn new(capacity: usize) -> Self {
        let mut json = String::with_capacity(capacity);
        json.push('[');
        Self { json, count: 0 }
    }

    pub fn len(&self) -> usize { self.count }

    pub fn add(&mut self, trigger: serde_json::Value, action: serde_json::Value) {
        if self.count >= MAX_RULES { return; }
        if self.count > 0 { self.json.push(','); }
        self.count += 1;
        self.json.push_str(&serde_json::json!({ "trigger": trigger, "action": action }).to_string());
    }

    fn block_host(&mut self, host: &str) {
        self.block(&host_filter(host));
    }

    /// Embedded frames count, but not "top-document" and "popup": pages always open, also
    /// those in new windows.
    fn block(&mut self, filter: &str) {
        self.push(
            filter,
            r#","load-type":["third-party"],"resource-type":["image","style-sheet","script","font","raw","svg-document","media","child-document"]"#,
            "block",
        );
    }

    fn allow(&mut self, hosts: &[&str]) {
        for host in hosts {
            self.push(&host_filter(host), "", "ignore-previous-rules");
        }
    }

    fn push(&mut self, filter: &str, conditions: &str, action: &str) {
        if self.count >= MAX_RULES {
            return;
        }
        if self.count > 0 {
            self.json.push(',');
        }
        self.count += 1;
        self.json.push_str(r#"{"trigger":{"url-filter":""#);
        for c in filter.chars() {
            if c == '\\' {
                self.json.push('\\');
            }
            self.json.push(c);
        }
        self.json.push('"');
        self.json.push_str(conditions);
        self.json.push_str(r#"},"action":{"type":""#);
        self.json.push_str(action);
        self.json.push_str("\"}}");
    }

    pub fn finish(mut self) -> String {
        self.json.push(']');
        self.json
    }
}

/// The host itself and its subdomains, on any scheme and port.
fn host_filter(host: &str) -> String {
    format!(r"^[^:]+://([^/:]+\.)?{}[/:]", host.replace('.', r"\."))
}

fn valid_host(host: &str) -> bool {
    !host.is_empty()
        && host.contains('.')
        && host.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'_'))
}

fn normalize(host: &str) -> std::borrow::Cow<'_, str> {
    let host = host.trim_end_matches('.');
    if host.bytes().any(|b| b.is_ascii_uppercase()) {
        host.to_ascii_lowercase().into()
    } else {
        host.into()
    }
}

/// Test a host and its parents, down to two labels.
fn on_list(host: &str, listed: impl Fn(&str) -> bool) -> bool {
    let mut rest = host;
    while rest.contains('.') {
        if listed(rest) {
            return true;
        }
        rest = rest.split_once('.').map_or("", |(_, parent)| parent);
    }
    false
}

/// Binary search for a whole line in sorted text.
fn sorted_contains(text: &str, line: &str) -> bool {
    let (text, line) = (text.as_bytes(), line.as_bytes());
    let (mut low, mut high) = (0, text.len());
    while low < high {
        let middle = (low + high) / 2;
        let start = text[low..middle].iter().rposition(|b| *b == b'\n').map_or(low, |at| low + at + 1);
        let end = text[middle..].iter().position(|b| *b == b'\n').map_or(text.len(), |at| middle + at);
        match text[start..end].cmp(line) {
            std::cmp::Ordering::Equal => return true,
            std::cmp::Ordering::Less => low = end + 1,
            std::cmp::Ordering::Greater => high = start,
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filters(json: &str) -> Vec<(String, String)> {
        let rules: Vec<serde_json::Value> = serde_json::from_str(json).unwrap();
        rules
            .iter()
            .map(|rule| {
                let trigger = &rule["trigger"];
                let action = rule["action"]["type"].as_str().unwrap();
                if action == "block" {
                    assert_eq!(trigger["load-type"], serde_json::json!(["third-party"]));
                    let types = trigger["resource-type"].as_array().unwrap();
                    assert!(!types.is_empty() && types.iter().all(|t| t != "document" && t != "top-document" && t != "popup"));
                }
                (trigger["url-filter"].as_str().unwrap().to_string(), action.to_string())
            })
            .collect()
    }

    #[test]
    fn list_is_sorted_and_clean() {
        let hosts: Vec<&str> = HOST_RULES.lines().collect();
        assert!(hosts.len() > 80_000);
        assert!(hosts.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(hosts.iter().all(|host| valid_host(host)));
        assert!(hosts.iter().all(|host| sorted_contains(HOST_RULES, host)));
        assert!(EXEMPT.iter().all(|host| on_list(host, |h| sorted_contains(HOST_RULES, h))), "an exemption is not needed any more");
    }

    #[test]
    fn lookups() {
        for host in ["doubleclick.net", "ad.doubleclick.net", "Stats.G.DoubleClick.net.", "0.myikas.com",
            "zzzmxvoxooaat.site", "googletagmanager.com", "0.0.0.1"] {
            assert!(is_blocked_host(host), "{host}");
        }
        for host in ["", ".", "net", "com", "example.com", "notdoubleclick.net", "doubleclick.net.example.com"] {
            assert!(!is_blocked_host(host), "{host}");
        }
        assert!(is_tracker_host("cdn.onesignal.com") && !is_blocked_host("cdn.onesignal.com"));
        for text in ["", "\n", "a.b", "a.b\n", "a.b\nc.d", "\na.b\nc.d\n"] {
            assert_eq!(sorted_contains(text, "a.b"), text.contains("a.b"));
            assert!(!sorted_contains(text, "b.c"));
        }
    }

    #[test]
    fn important_sites_are_not_blocked() {
        for host in [
            "youtube.com", "www.youtube.com", "i.ytimg.com", "yt3.ggpht.com", "rr1---sn-4g5e6nez.googlevideo.com",
            "www.youtube-nocookie.com", "google.com", "www.google.com", "accounts.google.com", "apis.google.com",
            "oauth2.googleapis.com", "ajax.googleapis.com", "fonts.googleapis.com", "fonts.gstatic.com",
            "www.gstatic.com", "ssl.gstatic.com", "www.recaptcha.net", "hcaptcha.com", "js.hcaptcha.com",
            "newassets.hcaptcha.com", "a.hcaptcha.com", "challenges.cloudflare.com", "client-api.arkoselabs.com",
            "geo.captcha-delivery.com", "js.stripe.com", "m.stripe.network", "api.stripe.com", "www.paypal.com",
            "www.paypalobjects.com", "i.paypal.com", "js.braintreegateway.com", "checkoutshopper-live.adyen.com",
            "x.klarnacdn.net", "appleid.apple.com", "appleid.cdn-apple.com", "login.microsoftonline.com",
            "aadcdn.msauth.net", "login.live.com", "fpt.microsoft.com", "cdn.jsdelivr.net", "unpkg.com",
            "cdnjs.cloudflare.com", "code.jquery.com", "stackpath.bootstrapcdn.com", "use.fontawesome.com",
            "use.typekit.net", "d1.cloudfront.net", "s3.amazonaws.com", "github.githubassets.com",
            "raw.githubusercontent.com", "static.xx.fbcdn.net", "abs.twimg.com", "cdn.shopify.com",
            "cdn.discordapp.com", "static-cdn.jtvnw.net", "player.vimeo.com", "open.spotify.com", "i.scdn.co",
            "cdn.auth0.com", "global.oktacdn.com", "cdn.cookielaw.org", "a.slack-edge.com", "upload.wikimedia.org",
        ] {
            assert!(!is_blocked_host(host), "{host}");
        }
    }

    #[test]
    fn rules_are_deduplicated_and_escaped() {
        let json = host_rules("a.ads.example\nads.example\nbad\"host.example\nx.net\nz.x.net\n", &["x.net", "y.x.net"]).finish();
        let hosts: Vec<String> = filters(&json).into_iter().map(|(f, _)| f).filter(|f| f.ends_with("[/:]")).collect();
        assert_eq!(hosts.iter().filter(|f| f.contains("example")).count(), 1);
        assert_eq!(hosts.iter().filter(|f| f.contains(r"x\.net")).count(), 1);
        assert!(hosts.contains(&r"^[^:]+://([^/:]+\.)?ads\.example[/:]".to_string()));
        // An advert path on a protected host is allowed before any host is blocked.
        let all = filters(&json);
        let last_allowed = all.iter().rposition(|(_, action)| action == "ignore-previous-rules").unwrap();
        let first_host = all.iter().position(|(f, _)| f.contains(r"x\.net")).unwrap();
        assert!(last_allowed < first_host);
        assert!(json.contains("child-document"));
        assert_eq!(filters(&without_frames(&json)).len(), all.len());
        assert!(!without_frames(&json).contains("child-document"));
    }

    #[test]
    fn full_lists_fit() {
        let rules = filters(&standard_rules_json());
        assert!(rules.len() > 88_000 && rules.len() < MAX_RULES);
        assert!(!rules.iter().any(|(f, a)| a == "block" && f.contains(r"a\.hcaptcha")));
        // Only what WebKit's rule compiler understands.
        for (filter, _) in rules.iter().chain(&filters(&strict_rules_json())) {
            assert!(filter.is_ascii(), "{filter}");
            assert!(!["|", "(?", "{", r"\d", r"\w", r"\b"].iter().any(|bad| filter.contains(bad)), "{filter}");
        }
        assert_eq!(version().len(), 16);
    }
}
