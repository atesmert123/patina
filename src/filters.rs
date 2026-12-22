//! Filters in the common Adblock Plus format, turned into rules for WebKit's content blocker.
//!
//! WebKit compiles the rules once and applies them itself, so no script runs in any page.
//! What it cannot express is skipped. The lists come from `scripts/update-filters.py`; people
//! can add their own filters in Settings.
use crate::blocker::Rules;
use serde_json::{json, Value};

/// Addresses to block, then the exceptions.
pub static NETWORK: &str = include_str!("../assets/filters/network.txt");
/// Elements to hide.
pub static COSMETIC: &str = include_str!("../assets/filters/cosmetic.txt");

/// Everything but pages themselves: those always open.
const TYPES: &[(&str, &str)] = &[
    ("script", "script"), ("image", "image"), ("stylesheet", "style-sheet"), ("subdocument", "child-document"), ("media", "media"), ("font", "font"),
    ("xmlhttprequest", "raw"), ("ping", "raw"), ("websocket", "raw"), ("other", "raw"), ("object", "media"),
];
/// Selectors per rule. Long enough to keep the number of rules low.
const GROUP: usize = 60;

/// Rules for the lines of `text` that block addresses or allow them again. Exceptions come last,
/// because in WebKit they cancel only what is before them.
pub fn network_rules(rules: &mut Rules, text: &str) {
    for allow in [false, true] {
        for line in lines(text).filter(|line| line.starts_with("@@") == allow && !is_cosmetic(line)) {
            if let Some((trigger, _)) = network_rule(line) {
                rules.add(trigger, json!({ "type": if allow { "ignore-previous-rules" } else { "block" } }));
            }
        }
    }
}

/// Only the exceptions, for a list that blocks hosts by other means.
pub fn exceptions(rules: &mut Rules, text: &str) {
    for line in lines(text).filter(|line| line.starts_with("@@")) {
        if let Some((trigger, _)) = network_rule(line) { rules.add(trigger, json!({ "type": "ignore-previous-rules" })); }
    }
}

/// Rules that hide elements: general ones first, then the sites where those do harm, then the
/// ones for single sites.
pub fn cosmetic_rules(rules: &mut Rules, text: &str) {
    let mut groups: Vec<(&str, Vec<&str>)> = Vec::new();
    for line in lines(text) {
        let Some((place, selector)) = line.split_once("##").filter(|_| is_cosmetic(line)) else { continue; };
        if !is_selector(selector) { continue; }
        match groups.last_mut() {
            Some((last, selectors)) if *last == place && selectors.len() < GROUP => selectors.push(selector),
            _ => groups.push((place, vec![selector])),
        }
    }
    let general = |place: &str| place.is_empty() || place.starts_with('~');
    let hide = |rules: &mut Rules, place: &str, selectors: &[&str]| {
        let mut trigger = json!({ "url-filter": ".*" });
        if !place.is_empty() && !domains(&mut trigger, place.split(',')) { return; }
        rules.add(trigger, json!({ "type": "css-display-none", "selector": selectors.join(",") }));
    };
    for (place, selectors) in groups.iter().filter(|(place, _)| general(place)) { hide(rules, place, selectors); }
    let spared: Vec<String> = lines(text).filter_map(|line| line.strip_prefix("@@||")?.strip_suffix("^$generichide")).filter(|host| is_host(host)).map(|host| format!("*{host}")).collect();
    if !spared.is_empty() { rules.add(json!({ "url-filter": ".*", "if-domain": spared }), json!({ "type": "ignore-previous-rules" })); }
    for (place, selectors) in groups.iter().filter(|(place, _)| !general(place)) { hide(rules, place, selectors); }
}

/// Someone's own filters, and the numbers of the lines that were not understood.
pub fn custom(text: &str) -> (Option<String>, Vec<usize>) {
    let bad = text.lines().enumerate().filter(|(_, line)| !line.trim().is_empty() && !is_comment(line.trim()) && !understood(line.trim())).map(|(i, _)| i + 1).collect();
    let mut rules = Rules::new(text.len() * 4);
    network_rules(&mut rules, text);
    cosmetic_rules(&mut rules, text);
    ((rules.len() > 0).then(|| rules.finish()), bad)
}

fn understood(line: &str) -> bool {
    if let Some((place, selector)) = line.split_once("##").filter(|_| is_cosmetic(line)) {
        return is_selector(selector) && (place.is_empty() || domains(&mut json!({}), place.split(',')));
    }
    line.strip_prefix("@@||").and_then(|rest| rest.strip_suffix("^$generichide")).is_some_and(is_host) || network_rule(line).is_some()
}

fn is_comment(line: &str) -> bool { line.starts_with(['!', '[']) || line.starts_with("# ") }
fn lines(text: &str) -> impl Iterator<Item = &str> { text.lines().map(str::trim).filter(|line| !line.is_empty() && !is_comment(line)) }
/// `##` also occurs in addresses, but never right after a list of hosts.
fn is_cosmetic(line: &str) -> bool { line.split_once("##").is_some_and(|(place, _)| place.bytes().all(|b| b.is_ascii_alphanumeric() || b",.-_~".contains(&b))) }
fn is_host(host: &str) -> bool { !host.is_empty() && host.len() < 254 && host.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b".-_".contains(&b)) }

/// One bad selector makes WebKit drop the whole group, and `{` could end the rule early.
fn is_selector(selector: &str) -> bool {
    !selector.trim().is_empty() && selector.is_ascii() && !selector.contains(['{', '}', '\n']) && !selector.starts_with(['+', '^', ',']) && !selector.ends_with([',', '\\', '>'])
        && is_closed(selector)
        && ![":-abp-", ":has-text", ":contains(", ":upward", ":xpath", ":matches-", ":style", ":remove", ":min-text", ":watch-attr", ":others"].iter().any(|bad| selector.contains(bad))
}

/// Are all quotes and brackets closed?
fn is_closed(selector: &str) -> bool {
    let (mut open, mut quote, mut escaped) = (Vec::new(), None, false);
    for c in selector.chars() {
        if std::mem::take(&mut escaped) { continue; }
        match (c, quote) {
            ('\\', _) => escaped = true,
            (_, Some(end)) => if c == end { quote = None; },
            ('"' | '\'', None) => quote = Some(c),
            ('(', None) => open.push(')'),
            ('[', None) => open.push(']'),
            (')' | ']', None) => if open.pop() != Some(c) { return false; },
            _ => {}
        }
    }
    open.is_empty() && quote.is_none()
}

/// Add `a.com,b.com` or `~a.com,~b.com` to a trigger. WebKit cannot mix the two.
fn domains<'a>(trigger: &mut Value, list: impl Iterator<Item = &'a str>) -> bool {
    let (mut on, mut off) = (Vec::new(), Vec::new());
    for name in list {
        let name = name.trim();
        let (target, host) = match name.strip_prefix('~') { Some(host) => (&mut off, host), None => (&mut on, name) };
        if !is_host(host) { return false; }
        target.push(format!("*{host}"));
    }
    match (on.is_empty(), off.is_empty()) {
        (false, true) => trigger["if-domain"] = on.into(),
        (true, false) => trigger["unless-domain"] = off.into(),
        _ => return false,
    }
    true
}

/// The trigger for a network filter, and whether it is an exception.
fn network_rule(line: &str) -> Option<(Value, bool)> {
    let (allow, rule) = match line.strip_prefix("@@") { Some(rule) => (true, rule), None => (false, line) };
    // `$` starts the options, unless it is part of the address.
    let (pattern, options) = match rule.rsplit_once('$') {
        Some((pattern, options)) if options.starts_with(|c: char| c == '~' || c.is_ascii_lowercase()) && !options.contains('/') => (pattern, options),
        _ => (rule, ""),
    };
    let mut trigger = json!({ "url-filter": pattern_filter(pattern)? });
    let (mut only, mut not, mut narrowed) = (Vec::new(), Vec::new(), false);
    for option in options.split(',').filter(|o| !o.is_empty()) {
        match option {
            "third-party" | "3p" => trigger["load-type"] = json!(["third-party"]),
            "~third-party" | "1p" => trigger["load-type"] = json!(["first-party"]),
            "important" => {}
            _ => if let Some(list) = option.strip_prefix("domain=") {
                if !domains(&mut trigger, list.split('|')) { return None; }
                narrowed = trigger.get("if-domain").is_some();
            } else {
                let (target, name) = match option.strip_prefix('~') { Some(name) => (&mut not, name), None => (&mut only, option) };
                target.push(TYPES.iter().find(|(known, _)| *known == name)?.1);
            }
        }
    }
    // A filter of a few letters would break nearly every site.
    if pattern.trim_matches(['*', '|', '^']).len() < 3 && !narrowed { return None; }
    let mut types: Vec<&str> = Vec::new();
    for (_, kind) in TYPES {
        if !types.contains(kind) && (only.is_empty() || only.contains(kind)) && !not.contains(kind) { types.push(kind); }
    }
    if only.is_empty() && not.is_empty() { types.push("svg-document"); }
    if types.is_empty() { return None; }
    trigger["resource-type"] = json!(types);
    Some((trigger, allow))
}

/// Translate `||host^path*` into the small part of regular expressions WebKit knows.
fn pattern_filter(pattern: &str) -> Option<String> {
    if !pattern.is_ascii() || pattern.contains(' ') || pattern.len() > 1000 { return None; }
    // Real regular expressions (`/.../`) use more than WebKit offers.
    if pattern.len() > 2 && pattern.starts_with('/') && pattern.ends_with('/') && pattern.contains(['\\', '[', '(', '+', '$']) { return None; }
    let mut out = String::with_capacity(pattern.len() + 24);
    let mut rest = pattern;
    if let Some(host) = rest.strip_prefix("||") { out.push_str(r"^[^:]+://([^/:]+\.)?"); rest = host; }
    else if let Some(start) = rest.strip_prefix('|') { out.push('^'); rest = start; }
    let (body, end) = match rest.strip_suffix('|') { Some(body) => (body, true), None => (rest, false) };
    let body = if end { body } else { body.trim_end_matches('*') };
    let body = if out.is_empty() { body.trim_start_matches('*') } else { body };
    for c in body.chars() {
        match c {
            '*' => out.push_str(".*"),
            '^' => out.push_str("[^a-zA-Z0-9_.%-]"),
            '|' => return None,
            '.' | '?' | '+' | '$' | '(' | ')' | '[' | ']' | '{' | '}' | '\\' => { out.push('\\'); out.push(c); }
            _ => out.push(c),
        }
    }
    if end { out.push('$'); }
    if out.is_empty() { out.push_str(".*"); }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trigger(line: &str) -> Value { network_rule(line).unwrap_or_else(|| panic!("{line}")).0 }

    #[test]
    fn addresses_are_translated() {
        let rule = trigger("||ads.example^$script,third-party,domain=a.com|b.org");
        assert_eq!(rule["url-filter"], r"^[^:]+://([^/:]+\.)?ads\.example[^a-zA-Z0-9_.%-]");
        assert_eq!((&rule["load-type"], &rule["resource-type"], &rule["if-domain"]), (&json!(["third-party"]), &json!(["script"]), &json!(["*a.com", "*b.org"])));
        assert_eq!(trigger("/banner/*/img^")["url-filter"], "/banner/.*/img[^a-zA-Z0-9_.%-]");
        assert_eq!(trigger("|https://x.com/a?b=1|")["url-filter"], r"^https://x\.com/a\?b=1$");
        assert_eq!(trigger("&ad_box=$~script,domain=~x.com")["unless-domain"], json!(["*x.com"]));
        assert!(!trigger("&ad_box=$~script")["resource-type"].as_array().unwrap().contains(&json!("script")));
        assert_eq!(trigger("*$image,domain=x.com")["url-filter"], ".*");
        assert_eq!(trigger("-ad.jpg$/x")["url-filter"], r"-ad\.jpg\$/x");
        for bad in ["*", "||", "ab", "*$image", "/ad[0-9]+/", "||x.com^$popup", "||x.com^$domain=a.com|~b.com", "||x.com^$redirect=noop", "||é.com^", "a b c", "||x.com^$~unknown"] {
            assert!(network_rule(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn own_filters_are_checked() {
        let text = "! mine\n\n||ads.example^\nexample.com##.promo\n##.x{}\nexample.com##+js(a)\n@@||ads.example/ok^\nwhat?\n~a.com,b.com##.y\n@@||good.example^$generichide\n##[a=\"</script>\"]";
        let (rules, bad) = custom(text);
        let rules: Vec<Value> = serde_json::from_str(&rules.unwrap()).unwrap();
        assert_eq!(bad, [5, 6, 9]);
        let kinds: Vec<&str> = rules.iter().map(|r| r["action"]["type"].as_str().unwrap()).collect();
        assert_eq!(kinds, ["block", "block", "ignore-previous-rules", "css-display-none", "ignore-previous-rules", "css-display-none"]);
        assert_eq!(custom("! nothing\n"), (None, vec![]));
    }

    #[test]
    fn the_lists_are_fully_understood() {
        assert_eq!(custom(NETWORK).1, Vec::<usize>::new());
        assert_eq!(custom(COSMETIC).1, Vec::<usize>::new());
        assert!(NETWORK.lines().count() > 10_000 && COSMETIC.lines().count() > 15_000);
        // Pages themselves are never blocked.
        let mut rules = Rules::new(1 << 20);
        network_rules(&mut rules, NETWORK);
        let rules: Vec<Value> = serde_json::from_str(&rules.finish()).unwrap();
        assert!(rules.iter().all(|r| r["trigger"]["resource-type"].as_array().is_some_and(|types| types.iter().all(|t| t != "document" && t != "top-document" && t != "popup"))));
    }
}
