//! Address-bar input classification: decides what pressing Enter on typed text does.
use crate::settings::Settings;
use std::net::{Ipv4Addr, Ipv6Addr};
use url::Url;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolved {
    Url(String),
    Search(String),
}

/// What typed text means, including search keywords.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Intent {
    Url(String),
    Search {
        query: String,
        /// Name of the engine, for display.
        engine: String,
        /// The results page.
        url: String,
    },
}

pub const NEW_TAB: &str = "patina://newtab";

/// (keyword, name, template, works without `!`). Only keywords that are not words people
/// search for work without `!`; engines added by the user always do.
const KEYWORDS: &[(&str, &str, &str, bool)] = &[
    ("yt", "YouTube", "https://www.youtube.com/results?search_query={}", true),
    ("ddg", "DuckDuckGo", "https://duckduckgo.com/?q={}", true),
    ("gh", "GitHub", "https://github.com/search?q={}", true),
    ("mdn", "MDN", "https://developer.mozilla.org/en-US/search?q={}", true),
    ("g", "Google", "https://www.google.com/search?q={}", false),
    ("b", "Bing", "https://www.bing.com/search?q={}", false),
    ("w", "Wikipedia", "https://en.wikipedia.org/w/index.php?search={}", false),
    ("wiki", "Wikipedia", "https://en.wikipedia.org/w/index.php?search={}", false),
    ("r", "Reddit", "https://www.reddit.com/search/?q={}", false),
    ("a", "Amazon", "https://www.amazon.com/s?k={}", false),
    ("so", "Stack Overflow", "https://stackoverflow.com/search?q={}", false),
    ("maps", "Google Maps", "https://www.google.com/maps/search/{}", false),
    ("imdb", "IMDb", "https://www.imdb.com/find/?q={}", false),
    ("npm", "npm", "https://www.npmjs.com/search?q={}", false),
    ("crates", "crates.io", "https://crates.io/search?q={}", false),
];

/// Endings of file names that are not top-level domains: "node.js" is a search.
const FILE_ENDINGS: &[&str] = &[
    "asp", "aspx", "bak", "cfg", "class", "conf", "cpp", "css", "csv", "dll", "dmg", "doc", "docx", "exe", "gif",
    "go", "gz", "hpp", "htm", "html", "ini", "ipynb", "iso", "jar", "java", "jpeg", "jpg", "js", "json", "jsp",
    "jsx", "kt", "lock", "log", "lua", "mp3", "mp4", "pdf", "php", "pkg", "png", "ppt", "pptx", "rb", "sql", "svg",
    "swift", "tar", "tmp", "toml", "ts", "tsx", "txt", "wav", "webp", "xls", "xlsx", "xml", "yaml", "yml",
];

/// Endings that only exist on local networks; these machines rarely have certificates.
const LOCAL_ENDINGS: &[&str] = &["localhost", "local", "lan", "internal", "intranet", "home", "corp", "test"];

/// Turn typed text into an address, without search keywords.
#[cfg(test)]
pub fn resolve(input: &str, search_template: &str) -> String {
    match classify(input) {
        Resolved::Url(url) => url,
        Resolved::Search(query) => fill_template(search_template, &query),
    }
}

/// Turn typed text into the address Enter opens.
pub fn resolve_with(input: &str, settings: &Settings) -> String {
    match intent(input, settings) {
        Intent::Url(url) | Intent::Search { url, .. } => url,
    }
}

pub fn intent(input: &str, settings: &Settings) -> Intent {
    if let Some(search) = keyword_search(input, settings) {
        return search;
    }
    match classify(input) {
        Resolved::Url(url) => Intent::Url(url),
        Resolved::Search(query) => Intent::Search {
            url: fill_template(&settings.search_template, &query),
            engine: engine_name(settings).into(),
            query,
        },
    }
}

/// "yt cats", "!w rust": a keyword, a space and something to search for.
fn keyword_search(input: &str, settings: &Settings) -> Option<Intent> {
    let (word, query) = input.trim().split_once(char::is_whitespace)?;
    let query = query.trim();
    let bang = word.starts_with('!');
    let word = word.strip_prefix(['!', '@']).unwrap_or(word).to_lowercase();
    let own = settings
        .search_engines
        .iter()
        .find(|engine| engine.keyword == word)
        .map(|engine| (engine.name.as_str(), engine.template.as_str()));
    let (engine, template) = own.or_else(|| {
        KEYWORDS
            .iter()
            .find(|(keyword, _, _, bare)| *keyword == word && (bang || *bare))
            .map(|(_, name, template, _)| (*name, *template))
    })?;
    Some(Intent::Search {
        query: query.into(),
        engine: engine.into(),
        url: fill_template(template, query),
    })
}

/// Name of the default search engine, for display.
pub fn engine_name(settings: &Settings) -> &str {
    match settings.search_engine.as_str() {
        "duckduckgo" => "DuckDuckGo",
        "google" => "Google",
        "bing" => "Bing",
        "yahoo" => "Yahoo",
        "brave" => "Brave",
        "ecosia" => "Ecosia",
        other => settings
            .search_engines
            .iter()
            .find(|engine| engine.keyword == other)
            .map(|engine| engine.name.as_str())
            .unwrap_or("the web"),
    }
}

/// Decide whether typed text is an address or a search.
pub fn classify(input: &str) -> Resolved {
    let s = input.trim();
    if s.is_empty() {
        return Resolved::Url(NEW_TAB.into());
    }
    match address(s) {
        Some(url) => Resolved::Url(url),
        None => Resolved::Search(s.to_string()),
    }
}

fn address(s: &str) -> Option<String> {
    let lower = s.to_ascii_lowercase();
    let spaced = s.contains(char::is_whitespace);
    if lower.starts_with("patina://") {
        return (!spaced).then(|| format!("patina://{}", &s["patina://".len()..]));
    }
    // Explicit addresses. Every other scheme (javascript:, data:, view-source:, ...) is
    // searched for: pasted script must never run in the current page.
    if lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("file://") {
        return Url::parse(s).ok().map(|url| tidy(s, url));
    }
    if spaced {
        return None;
    }
    if lower == "about:blank" {
        return Some(lower);
    }
    if let Some(url) = popular_site(&lower) {
        return Some(url.into());
    }
    if s.parse::<Ipv6Addr>().is_ok() {
        return Some(format!("http://[{s}]"));
    }

    let end = s.find(['/', '?', '#']).unwrap_or(s.len());
    let (authority, rest) = s.split_at(end);
    if authority.starts_with('[') {
        let url = Url::parse(&format!("http://{s}")).ok()?;
        return Some(tidy(&format!("http://{s}"), url));
    }
    let (host, port) = match authority.split_once(':') {
        Some((host, port)) => {
            port.parse::<u16>().ok().filter(|port| *port > 0)?;
            (host, Some(port))
        }
        None => (authority, None),
    };
    let is_ip = host.parse::<Ipv4Addr>().is_ok();
    if !is_ip && !valid_host(host) {
        return None;
    }
    let ending = host.rsplit('.').next().unwrap_or(host).to_lowercase();
    let local = LOCAL_ENDINGS.contains(&ending.as_str()) && (host.contains('.') || ending == "localhost");
    let scheme = if is_ip || local {
        "http"
    } else if host.contains('.') {
        let numeric = ending.bytes().all(|b| b.is_ascii_digit());
        // A path, port or "www." shows that an address is meant.
        let explicit = port.is_some() || !rest.is_empty() || lower.starts_with("www.");
        if numeric || (!explicit && FILE_ENDINGS.contains(&ending.as_str())) {
            return None;
        }
        "https"
    } else {
        // Machines on the local network: "nas:5000" and "router/", but not "and/or" or "5:30".
        let named = host.contains(|c: char| c.is_alphabetic());
        let port = port.is_some_and(|port| port.len() >= 2);
        if !named || !(port || rest == "/") {
            return None;
        }
        "http"
    };
    let text = format!("{scheme}://{s}");
    let url = Url::parse(&text).ok()?;
    Some(tidy(&text, url))
}

/// Keep the text as typed when it is plain; otherwise the encoded form, because the
/// system web views only accept ASCII addresses.
fn tidy(text: &str, url: Url) -> String {
    let plain = text.bytes().all(|b| b.is_ascii_graphic() && b != b'\\');
    if plain { text.to_string() } else { url.into() }
}

fn valid_host(host: &str) -> bool {
    host.len() <= 253
        && host.split('.').all(|label| {
            !label.is_empty()
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_') || !c.is_ascii())
        })
}

fn popular_site(lower: &str) -> Option<&'static str> {
    Some(match lower.trim_end_matches('/') {
        "spotify" => "https://www.spotify.com",
        "youtube" => "https://www.youtube.com",
        "google" => "https://www.google.com",
        "reddit" => "https://www.reddit.com",
        "instagram" => "https://www.instagram.com",
        "tiktok" => "https://www.tiktok.com",
        "discord" => "https://www.discord.com",
        "netflix" => "https://www.netflix.com",
        "amazon" => "https://www.amazon.com",
        "wikipedia" => "https://www.wikipedia.org",
        "github" => "https://www.github.com",
        "twitch" => "https://www.twitch.tv",
        "pinterest" => "https://www.pinterest.com",
        "linkedin" => "https://www.linkedin.com",
        _ => return None,
    })
}

/// Put a query into a search address.
pub fn fill_template(template: &str, query: &str) -> String {
    let Some(at) = template.find("{}") else { return template.to_string() };
    // "+" only means a space after the "?".
    let space = if template[..at].contains('?') { "+" } else { "%20" };
    template.replace("{}", &percent_encode(query, space))
}

fn percent_encode(s: &str, space: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push_str(space),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::SearchEngine;
    const T: &str = "https://duckduckgo.com/?q={}";

    fn url(input: &str) -> Option<String> {
        match classify(input) {
            Resolved::Url(url) => Some(url),
            Resolved::Search(query) => {
                assert_eq!(query, input.trim());
                None
            }
        }
    }

    #[test]
    fn cases() {
        assert_eq!(resolve("example.com", T), "https://example.com");
        assert_eq!(resolve("localhost:3000", T), "http://localhost:3000");
        assert_eq!(resolve("https://a.b/c", T), "https://a.b/c");
        assert_eq!(resolve("rust lifetimes", T), "https://duckduckgo.com/?q=rust+lifetimes");
        assert_eq!(resolve("hello", T), "https://duckduckgo.com/?q=hello");
        assert_eq!(resolve("patina://history", T), "patina://history");
        assert_eq!(resolve("  ", T), NEW_TAB);
        assert_eq!(resolve("a&b=c", T), "https://duckduckgo.com/?q=a%26b%3Dc");
    }

    #[test]
    fn addresses() {
        for (input, expected) in [
            ("Example.com/Path?q=1#x", "https://Example.com/Path?q=1#x"),
            ("example.com:8443/x", "https://example.com:8443/x"),
            ("HTTPS://example.com", "HTTPS://example.com"),
            ("https://example.com/a b", "https://example.com/a%20b"),
            ("127.0.0.1", "http://127.0.0.1"),
            ("192.168.1.1:8080/admin", "http://192.168.1.1:8080/admin"),
            ("::1", "http://[::1]"),
            ("[::1]:3000/x", "http://[::1]:3000/x"),
            ("localhost", "http://localhost"),
            ("app.localhost:5173", "http://app.localhost:5173"),
            ("printer.local", "http://printer.local"),
            ("nas:5000/photos", "http://nas:5000/photos"),
            ("router/", "http://router/"),
            ("bücher.de", "https://xn--bcher-kva.de/"),
            ("example.com/ü", "https://example.com/%C3%BC"),
            ("docs.rs", "https://docs.rs"),
            ("www.node.js", "https://www.node.js"),
            ("example.com/node.js", "https://example.com/node.js"),
            ("about:blank", "about:blank"),
            ("file:///tmp/a.html", "file:///tmp/a.html"),
            ("PATINA://settings", "patina://settings"),
            ("youtube", "https://www.youtube.com"),
        ] {
            assert_eq!(url(input).as_deref(), Some(expected), "{input}");
        }
    }

    #[test]
    fn searches() {
        for input in [
            "javascript:alert(1)", "JavaScript:alert(1)", " javascript:alert(document.cookie)", "data:text/html,<b>x",
            "vbscript:x", "blob:https://a.b/c", "view-source:https://a.b", "about:config", "mailto:me@example.com",
            "node.js", "Cargo.toml", "3.14", "1.2.3", "5:30", "re:zero", "john:3", "and/or", "tcp/ip", "me@example.com",
            "e.g.", ".net", "a..b", "foo.bar()", "https://", "https://foo bar.com", "http:foo", "C:\\Windows", "c++",
            "example.com is down", "nas:99999", "nas:0", "[not ipv6]", "\u{130}", "€", "-", "?", "/", ":", "[", "https:",
            "patina://a b",
        ] {
            assert_eq!(url(input), None, "{input}");
        }
    }

    #[test]
    fn keywords() {
        let mut settings = Settings::default();
        settings.search_engines.push(SearchEngine::new("Docs", "D", "https://docs.example/find/%s").unwrap());
        settings.search_engines.push(SearchEngine::new("Own YT", "yt", "https://yt.example/?s={}").unwrap());
        for (input, expected) in [
            ("d a b", "https://docs.example/find/a%20b"),
            ("!d a", "https://docs.example/find/a"),
            ("yt cats", "https://yt.example/?s=cats"),
            ("GH patina", "https://github.com/search?q=patina"),
            ("!w rust", "https://en.wikipedia.org/w/index.php?search=rust"),
            ("w rust", "https://duckduckgo.com/?q=w+rust"),
            ("so cute", "https://duckduckgo.com/?q=so+cute"),
            ("!unknown x", "https://duckduckgo.com/?q=%21unknown+x"),
            ("yt", "https://duckduckgo.com/?q=yt"),
            ("yt ", "https://duckduckgo.com/?q=yt"),
            ("gh example.com", "https://github.com/search?q=example.com"),
        ] {
            assert_eq!(resolve_with(input, &settings), expected, "{input}");
        }
        assert!(matches!(intent("!w rust", &settings), Intent::Search { query, engine, .. }
            if query == "rust" && engine == "Wikipedia"));
    }

    #[test]
    fn search_engine_validation() {
        assert!(SearchEngine::new("X", "x", "https://x.example/?q={}").is_ok());
        assert!(SearchEngine::new("X", "x", "https://x.example/").is_err());
        assert!(SearchEngine::new("X", "x", "javascript:alert({})").is_err());
        assert!(SearchEngine::new("X", "x y", "https://x.example/?q={}").is_err());
        assert!(SearchEngine::new("", "x", "https://x.example/?q={}").is_err());
    }
}
