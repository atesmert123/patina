//! Built-in `patina://` pages, the error page and the toolbar menu.
//!
//! Pure HTML builders: they read settings and return a document, nothing else. Everything that
//! came from a website (titles, addresses, file names) is embedded as script-safe JSON or
//! HTML-escaped text, and the page scripts only ever show it through `textContent`.
use crate::settings::Settings;
use serde_json::{json, Value};

const SHELL_HTML: &str = include_str!("ui/page.html");
const SETTINGS_HTML: &str = include_str!("ui/settings.html");
const HISTORY_HTML: &str = include_str!("ui/history.html");
const DOWNLOADS_HTML: &str = include_str!("ui/downloads.html");
const BOOKMARKS_HTML: &str = include_str!("ui/bookmarks.html");
const MENU_HTML: &str = include_str!("ui/menu.html");
const ERROR_HTML: &str = include_str!("ui/error.html");
const PROFILES_HTML: &str = include_str!("ui/profiles.html");
/// Draws the pictures of profiles.
const LUCIDE_JS: &str = include_str!("ui/lucide.js");
/// Action names and default shortcuts, plus the key-combination reader the recorder uses.
const KEYMAP_JS: &str = include_str!("ui/keymap.js");

/// History entries sent to the Library section of Settings; the History page has all of them.
const LIBRARY_HISTORY: usize = 200;
/// The stored accent that means "use the theme's own accent".
const DEFAULT_ACCENT: &str = "#b8d0aa";

// ---------------------------------------------------------------------------------------------
// Colours
// ---------------------------------------------------------------------------------------------

/// Colours of one theme. Serialises to `{bg, fg, mut, line, acc, on_acc, dark}`, the shape the
/// menu and the suggestion overlay take as `theme`.
#[derive(serde::Serialize, Clone, Debug, PartialEq)]
pub struct Palette {
    pub bg: String,
    pub fg: String,
    #[serde(rename = "mut")]
    pub mut_: String,
    pub line: &'static str,
    pub acc: String,
    /// Text colour that is readable on `acc`.
    pub on_acc: &'static str,
    pub dark: bool,
}

/// (name, background, text, muted text, accent, dark). Backgrounds and accents match the toolbar.
type ThemeRow = (&'static str, &'static str, &'static str, &'static str, &'static str, bool);
const THEMES: [ThemeRow; 12] = [
    ("dark", "#202420", "#eceee6", "#9aa398", "#b8d0aa", true),
    ("light", "#f0f1ed", "#242720", "#5d6455", "#71875d", false),
    ("moss", "#1d2a21", "#e6efe4", "#96a998", "#a4cc91", true),
    ("dusk", "#2b2430", "#f0e9f1", "#ab9db0", "#c8a2c8", true),
    ("paper", "#efe7d8", "#302a21", "#6b5f4d", "#a9875e", false),
    ("ocean", "#1c3441", "#e6f1f5", "#97b2bf", "#77c6de", true),
    ("rose", "#3a2832", "#f6e9ee", "#c0a0ad", "#f0a9ba", true),
    ("lavender", "#322d43", "#eeebf7", "#aba3c4", "#c7b6f2", true),
    ("ember", "#38271f", "#f7ebe4", "#c4a492", "#ed9b65", true),
    ("graphite", "#2c3037", "#eceef1", "#a3a9b4", "#b3bac6", true),
    ("sakura", "#3d2c35", "#f8ebf0", "#c4a5b3", "#f3bfd4", true),
    ("nord", "#2d3948", "#e9eef5", "#a0b0c4", "#a4bed8", true),
];

pub fn is_hex_color(value: &str) -> bool {
    value.len() == 7 && value.starts_with('#') && value[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

/// WCAG relative luminance of `#rrggbb`.
fn luminance(hex: &str) -> f64 {
    let channel = |at: usize| {
        let value = f64::from(u8::from_str_radix(&hex[at..at + 2], 16).unwrap_or(0)) / 255.0;
        if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * channel(1) + 0.7152 * channel(3) + 0.0722 * channel(5)
}

fn make_palette(bg: &str, fg: &str, mut_: &str, acc: &str, dark: bool) -> Palette {
    let on_acc = if luminance(acc) > 0.18 { "#14170f" } else { "#ffffff" };
    let line = if dark { "rgba(255,255,255,.1)" } else { "rgba(0,0,0,.12)" };
    Palette { bg: bg.into(), fg: fg.into(), mut_: mut_.into(), line, acc: acc.into(), on_acc, dark }
}

fn theme_palette(row: &ThemeRow, accent: Option<&str>) -> Palette {
    let &(_, bg, fg, mut_, theme_accent, dark) = row;
    make_palette(bg, fg, mut_, accent.unwrap_or(theme_accent), dark)
}

/// Is white text easier to read on this than black?
pub fn is_dark(color: &str) -> bool { luminance(color) < 0.18 }

fn contrast(a: &str, b: &str) -> f64 {
    let (a, b) = (luminance(a) + 0.05, luminance(b) + 0.05);
    if a > b { a / b } else { b / a }
}

/// `part` of `a`, the rest of `b`.
fn mix(a: &str, b: &str, part: f64) -> String {
    let channel = |color: &str, at: usize| f64::from(u8::from_str_radix(&color[at..at + 2], 16).unwrap_or(0));
    [1, 3, 5].iter().fold("#".to_string(), |out, &at| out + &format!("{:02x}", (channel(a, at) * part + channel(b, at) * (1.0 - part)).round() as u8))
}

/// Someone's own colours. Text that could not be read on the background is moved towards black
/// or white until it can.
pub fn custom_palette(theme: &crate::themes::CustomTheme, accent: Option<&str>) -> Palette {
    let dark = is_dark(&theme.bg);
    let end = if dark { "#ffffff" } else { "#000000" };
    let fg = (0..=10).map(|step| mix(end, &theme.fg, f64::from(step) / 10.0)).find(|fg| contrast(fg, &theme.bg) >= 4.6).unwrap_or_else(|| end.into());
    let muted = (12..=20).map(|step| mix(&fg, &theme.bg, f64::from(step) / 20.0)).find(|m| contrast(m, &theme.bg) >= 4.5).unwrap_or_else(|| fg.clone());
    make_palette(&theme.bg, &fg, &muted, accent.unwrap_or(&theme.accent), dark)
}

/// The colours for the chosen theme and accent.
pub fn palette(settings: &Settings) -> Palette {
    let accent = settings.home.toolbar_accent.as_str();
    let own = (is_hex_color(accent) && !accent.eq_ignore_ascii_case(DEFAULT_ACCENT)).then_some(accent);
    if let Some(theme) = settings.custom_themes.iter().find(|theme| theme.id == settings.home.theme && theme.is_valid()) { return custom_palette(theme, own); }
    theme_palette(THEMES.iter().find(|row| row.0 == settings.home.theme).unwrap_or(&THEMES[0]), own)
}

/// Every built-in theme with its own accent, so Settings can repaint itself without a round trip.
pub fn all_palettes() -> Value {
    // Built by hand to keep the display order; serde_json maps sort their keys.
    json!(THEMES.iter().map(|row| json!([row.0, theme_palette(row, None)])).collect::<Vec<_>>())
}

// ---------------------------------------------------------------------------------------------
// Templates
// ---------------------------------------------------------------------------------------------

/// Replace each `__NAME__` in one pass. Inserted text is never scanned again, so a bookmark
/// called `__BODY__` stays a bookmark called `__BODY__`.
fn fill(template: &str, values: &[(&str, &str)]) -> String {
    let extra: usize = values.iter().map(|(_, value)| value.len()).sum();
    let mut out = String::with_capacity(template.len() + extra);
    let mut rest = template;
    while let Some(start) = rest.find("__") {
        let (before, marker) = rest.split_at(start);
        out.push_str(before);
        let found = values.iter().find(|(name, _)| marker[2..].starts_with(name) && marker[2 + name.len()..].starts_with("__"));
        match found {
            Some((name, value)) => {
                out.push_str(value);
                rest = &marker[name.len() + 4..];
            }
            None => {
                out.push('_');
                rest = &marker[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// JSON that can sit inside `<script>` whatever the strings contain.
fn script_json(value: &Value) -> String {
    serde_json::to_string(value)
        .unwrap_or_else(|_| "null".into())
        .replace('&', "\\u0026")
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// Fill a full document (shell, menu or error page) with the theme colours and `values`.
fn themed(template: &str, settings: &Settings, values: &[(&str, &str)]) -> String {
    let colors = palette(settings);
    let mut all = vec![
        ("MODE", if colors.dark { "dark" } else { "light" }),
        ("BG", colors.bg.as_str()),
        ("FG", colors.fg.as_str()),
        ("MUT", colors.mut_.as_str()),
        ("LINE", colors.line),
        ("ACC", colors.acc.as_str()),
        ("ONACC", colors.on_acc),
    ];
    all.extend_from_slice(values);
    fill(template, &all)
}

fn page(settings: &Settings, current: &str, title: &str, body: &str) -> String {
    themed(SHELL_HTML, settings, &[("TITLE", title), ("CURRENT", current), ("BODY", body)])
}

/// The persistent toolbar menu. Native fills it with `menu.show(data)`.
pub fn menu_html(settings: &Settings) -> String {
    let flag = |on: bool| if on { "true" } else { "false" };
    let vertical = settings.home.tab_layout == "vertical";
    themed(MENU_HTML, settings, &[
        ("BOTTOM", flag(settings.home.chrome_bottom && !vertical)),
        ("LEFT", flag(vertical)),
        ("LUCIDE", LUCIDE_JS),
    ])
}

/// The profile window. `data` comes from `App::picker_data`.
pub fn profiles_html(settings: &Settings, data: &Value) -> String {
    themed(PROFILES_HTML, settings, &[
        ("LUCIDE", LUCIDE_JS),
        ("ICON", &crate::icons::preview_url(&settings.home.app_icon)),
        ("ICON_NAME", &escape_html(&settings.home.app_icon)),
        ("THEMES", &script_json(&all_palettes())),
        ("DATA", &script_json(data)),
    ])
}

// ---------------------------------------------------------------------------------------------
// Pages
// ---------------------------------------------------------------------------------------------

/// Everything the Settings page shows. The page starts with this; native sends the same value to
/// `patinaSettings(data)` after a change.
pub fn settings_data(settings: &Settings) -> Value {
    let home = &settings.home;
    let recent = settings.history.len().saturating_sub(LIBRARY_HISTORY);
    let history: Vec<Value> = settings.history[recent..].iter().map(|visit| json!({"title": visit.title, "url": visit.url, "ts": visit.ts})).collect();
    // The cookie-store id of a space stays in native.
    let spaces: Vec<Value> = settings.spaces.iter()
        .map(|space| json!({"id": space.id, "name": space.name, "color": space.color, "isolated": space.isolated})).collect();
    let startup = match settings.startup {
        crate::settings::Startup::NewTab => "newtab",
        crate::settings::Startup::Homepage => "homepage",
        crate::settings::Startup::RestoreSession => "restore",
    };
    let mut data = json!({
        "theme": home.theme,
        "app_icon": home.app_icon,
        "startup": startup,
        "homepage": settings.homepage,
        "previous_tabs": settings.previous_session.tabs.len(),
        "new_tab_opens_search": settings.new_tab_opens_search,
        "download_dir": settings.download_dir,
        "search_engine": settings.search_engine,
        "search_template": settings.search_template,
        "search_engines": settings.search_engines,
        "search_opens_new_tab": settings.search_opens_new_tab,
        "search_suggestions": settings.search_suggestions,
        "suggestion_count": settings.suggestion_count,
        "record_history": settings.record_history,
        "https_first": settings.https_first,
        "minimal_chrome": settings.minimal_chrome,
        "bookmarks_bar": settings.bookmarks_bar,
        "tab_sleep": settings.tab_sleep,
        "sleep_minutes": settings.perf.suspend_after_secs.div_ceil(60),
        "never_sleep": settings.never_sleep,
        "spaces": spaces,
        "desktop_mode": settings.desktop_mode,
        "zoom": settings.zoom,
        "site_zoom": settings.site_zoom,
        "site_permissions": settings.site_permissions,
    });
    let more = json!({
        "adblock_enabled": settings.adblock_enabled,
        "adblock_cosmetic": settings.adblock_cosmetic,
        "adblock_youtube": settings.adblock_youtube,
        "adblock_strict": settings.adblock_strict,
        "adblock_allowlist": settings.adblock_allowlist,
        "adblock_custom": settings.adblock_custom,
        "discord_app_id": settings.discord_app_id,
        "rich_presence_enabled": settings.rich_presence_enabled,
        "bookmarks": settings.bookmarks,
        "history": history,
        "downloads": settings.downloads,
        "extensions": crate::extension_names(),
        "keybinds": settings.keybinds,
        "keybinds_enabled": settings.keybinds_enabled,
        "chrome": home.extra.get("chrome").cloned().unwrap_or_else(|| json!({})),
        "home": {
            "toolbar_scale": home.toolbar_scale,
            "chrome_bottom": home.chrome_bottom,
            "ui_style": home.ui_style,
            "toolbar_accent": home.toolbar_accent,
            "toolbar_opacity": home.toolbar_opacity,
            "toolbar_icon_scale": home.toolbar_icon_scale,
            "tab_density": home.tab_density,
            "tab_style": home.tab_style,
            "tab_layout": home.tab_layout,
            "tab_icon_scale": home.tab_icon_scale,
        },
    });
    let mut more = more;
    more["custom_themes"] = crate::themes::list(settings);
    more["extension_updates"] = settings.extension_updates.into();
    more["webext"] = crate::addons::page_data();
    more["profiles"] = crate::profiles::page_data(&crate::profiles::Registry::load());
    // Two halves only because one `json!` this long exceeds the macro recursion limit.
    if let (Some(data), Value::Object(more)) = (data.as_object_mut(), more) { data.extend(more); }
    data
}

fn settings_panel(settings: &Settings, icon_options_html: &str, panel: &str) -> String {
    // The panel comes from the address; anything unexpected opens the first section.
    let panel = if panel.bytes().all(|b| b.is_ascii_lowercase() || b == b'-') { panel } else { "" };
    let themes = format!("Object.fromEntries({})", script_json(&all_palettes()));
    let body = fill(SETTINGS_HTML, &[
        ("ICON_OPTIONS", icon_options_html),
        ("KEYMAP", KEYMAP_JS),
        ("LUCIDE", LUCIDE_JS),
        ("THEMES", &themes),
        ("DATA", &script_json(&settings_data(settings))),
        ("PANEL", panel),
    ]);
    page(settings, "settings", "Settings", &body)
}

fn history(settings: &Settings) -> String {
    let visits: Vec<Value> = settings.history.iter().rev().map(|visit| json!([visit.title, visit.url, visit.ts])).collect();
    page(settings, "history", "History", &fill(HISTORY_HTML, &[("DATA", &script_json(&Value::Array(visits)))]))
}

fn downloads(settings: &Settings) -> String {
    let newest_first: Vec<Value> = settings.downloads.iter().rev().map(|item| json!(item)).collect();
    page(settings, "downloads", "Downloads", &fill(DOWNLOADS_HTML, &[("DATA", &script_json(&Value::Array(newest_first)))]))
}

fn bookmarks(settings: &Settings) -> String {
    page(settings, "bookmarks", "Bookmarks", &fill(BOOKMARKS_HTML, &[("DATA", &script_json(&json!(settings.bookmarks)))]))
}

fn about(settings: &Settings) -> String {
    let engine = if cfg!(target_os = "macos") {
        "WebKit (WKWebView)"
    } else if cfg!(target_os = "windows") {
        "Microsoft Edge WebView2"
    } else {
        "WebKitGTK"
    };
    let system = if cfg!(target_os = "macos") { "macOS" } else { std::env::consts::OS };
    let folder = crate::patina_config_dir().map(|path| path.to_string_lossy().into_owned()).unwrap_or_else(|| "Unavailable".into());
    let rows = [
        ("Version", env!("CARGO_PKG_VERSION").to_string()),
        ("Engine", engine.to_string()),
        ("System", format!("{system} ({})", std::env::consts::ARCH)),
        ("Data folder", folder),
    ];
    let rows: String = rows.iter()
        .map(|(key, value)| format!(r#"<div class="row"><span class="k">{key}</span><span class="v">{}</span></div>"#, escape_html(value)))
        .collect();
    let body = format!(
        r#"<main>
  <h1>Patina</h1>
  <p class="lead">A small, fast browser built with Rust. Your history, bookmarks and settings stay on this device.</p>
  <div class="card">{rows}</div>
</main>"#
    );
    page(settings, "about", "About Patina", &body)
}

fn shortcuts(settings: &Settings) -> String {
    const BODY: &str = r#"<main>
  <header class="bar"><h1>Keyboard shortcuts</h1><button id="edit" class="primary" style="margin-left:auto">Edit shortcuts</button></header>
  <p id="off" class="lead" hidden>Shortcuts are turned off in Settings.</p>
  <div id="groups"></div>
</main>
<script>__KEYMAP__</script>
<script>
(() => {
  const changed = __DATA__;
  $('off').hidden = __ENABLED__;
  const groups = new Map();
  for (const [id, , standard, label, group] of window.__patinaKeyActions || []) {
    if (!groups.has(group)) groups.set(group, []);
    groups.get(group).push([label, typeof changed[id] === 'string' ? changed[id] : standard]);
  }
  groups.set('Also available', [
    ['Go to tab 1–8, or 9 for the last tab', 'Mod+1–9'],
    ['Open what you typed in the address bar in a new tab', 'Alt+Enter'],
  ]);
  $('groups').append(...[...groups].flatMap(([group, rows]) => [
    el('h2', { text: group }),
    el('div', { class: 'card' }, ...rows.map(([label, combo]) => el('div', { class: 'row' },
      el('span', { class: 'v', text: label }),
      el('span', {}, ...(combo ? keycaps(combo).flatMap(cap => [cap, ' ']) : [el('span', { class: 'sub', text: 'Off' })]))))),
  ]));
  $('edit').addEventListener('click', () => post('page|settings/shortcuts'));
})();
</script>"#;
    let body = fill(BODY, &[
        ("KEYMAP", KEYMAP_JS),
        ("DATA", &script_json(&json!(settings.keybinds))),
        ("ENABLED", if settings.keybinds_enabled { "true" } else { "false" }),
    ]);
    page(settings, "shortcuts", "Keyboard shortcuts", &body)
}

fn extensions(settings: &Settings) -> String {
    const BODY: &str = r#"<main>
  <header class="bar"><h1>Extensions</h1><button id="manage" class="primary" style="margin-left:auto">Manage extensions</button></header>
  <p class="lead">Extensions add functions to Patina. User scripts change single websites.</p>
  <div id="list" class="card"></div>
  <p class="sub">__FOLDER__</p>
</main>
<script>
(() => {
  const extensions = __DATA__;
  $('list').append(...(extensions.length
    ? extensions.map(({ name, enabled, script }) => el('div', { class: 'row' }, el('span', { class: 'v', text: name }), script && el('span', { class: 'badge', text: 'Script' }), el('span', { class: 'badge' + (enabled ? ' on' : ''), text: enabled ? 'On' : 'Off' })))
    : [el('div', { class: 'empty' }, el('b', { text: 'No extensions yet' }), 'Add one from the Chrome Web Store, Firefox Add-ons or a file in Settings.')]));
  $('manage').addEventListener('click', () => post('page|settings/integrations'));
})();
</script>"#;
    let folder = crate::patina_config_dir().map(|path| format!("Stored in {}", path.join("extensions").display())).unwrap_or_default();
    let mut list: Vec<Value> = crate::extensions::installed().into_iter().map(|e| json!({ "name": e.name, "enabled": e.enabled })).collect();
    list.extend(crate::extension_names().into_iter().map(|mut script| { script["script"] = true.into(); script }));
    let body = fill(BODY, &[("FOLDER", &escape_html(&folder)), ("DATA", &script_json(&json!(list)))]);
    page(settings, "extensions", "Extensions", &body)
}

fn clear_data(settings: &Settings) -> String {
    const BODY: &str = r#"<style>
.choice { align-items: flex-start; padding: 12px 16px; cursor: pointer; }
.choice input { margin-top: 3px; }
.choice small { display: block; color: var(--mut); font-size: 12.5px; }
#msg { min-height: 20px; margin-top: 14px; color: var(--acc-text); }
</style>
<main>
  <h1>Delete browsing data</h1>
  <p class="lead">Choose what to remove from this device. This can’t be undone.</p>
  <div class="card">
    <label class="row choice"><input type="checkbox" id="c-history" checked><span>Browsing history<small>Pages you visited, and suggestions made from them.</small></span></label>
    <label class="row choice"><input type="checkbox" id="c-downloads" checked><span>Download list<small>The files themselves stay on disk.</small></span></label>
    <label class="row choice"><input type="checkbox" id="c-site"><span>Cookies and site data<small>Includes the cache. You will be signed out of most websites.</small></span></label>
    <label class="row choice"><input type="checkbox" id="c-bookmarks"><span>Bookmarks<small>Every saved bookmark, in every folder.</small></span></label>
  </div>
  <button id="run" class="primary">Delete data</button>
  <p id="msg" role="status"></p>
</main>
<script>
(() => {
  const kinds = ['history', 'downloads', 'site', 'bookmarks'], boxes = kinds.map(kind => $('c-' + kind));
  const update = () => { $('run').disabled = !boxes.some(box => box.checked); };
  boxes.forEach(box => box.addEventListener('change', update));
  confirmTwice($('run'), 'Delete for good?', () => {
    $('msg').textContent = 'Deleting…';
    post('cd-run|' + JSON.stringify(Object.fromEntries(kinds.map((kind, i) => [kind, boxes[i].checked]))));
  });
  window.clearDone = text => { $('msg').textContent = text; };
})();
</script>"#;
    page(settings, "clear-data", "Delete browsing data", BODY)
}

/// HTML for a built-in page address, or `None` if `url` is not one of these pages.
/// Accepts a trailing slash, and a section for Settings (`patina://settings/shortcuts`).
pub fn for_url(url: &str, settings: &Settings, icon_options: &str) -> Option<String> {
    let address = url.strip_prefix("patina://")?;
    let (name, rest) = match address.find(['/', '?', '#']) {
        Some(at) => (&address[..at], address[at + 1..].trim_end_matches('/')),
        None => (address, ""),
    };
    match name {
        "settings" => Some(settings_panel(settings, icon_options, rest)),
        "history" => Some(history(settings)),
        "downloads" => Some(downloads(settings)),
        "bookmarks" => Some(bookmarks(settings)),
        "about" => Some(about(settings)),
        "shortcuts" => Some(shortcuts(settings)),
        "extensions" => Some(extensions(settings)),
        "clear-data" => Some(clear_data(settings)),
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------------
// Error page
// ---------------------------------------------------------------------------------------------

/// Why a page could not be shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind { Offline, Dns, Refused, Timeout, Lost, Certificate, Insecure, Redirects, BadAddress, MissingFile, Crashed, Other }

impl ErrorKind {
    /// Classify a WebKit load failure (`LoadError { domain, code, is_cert, .. }`).
    pub fn from_native(domain: &str, code: i64, is_cert: bool) -> Self {
        if is_cert { return Self::Certificate; }
        if domain != "NSURLErrorDomain" { return if domain == "WebKitErrorDomain" && code == 101 { Self::BadAddress } else { Self::Other }; }
        match code {
            -1009 | -1018 | -1019 | -1020 => Self::Offline,
            -1003 | -1006 => Self::Dns,
            -1004 => Self::Refused,
            -1001 => Self::Timeout,
            -1005 => Self::Lost,
            -1206..=-1200 => Self::Certificate,
            -1022 => Self::Insecure,
            -1007 | -1010 => Self::Redirects,
            -1000 | -1002 => Self::BadAddress,
            -1100 | -1101 | -1102 => Self::MissingFile,
            _ => Self::Other,
        }
    }

    /// Best guess from the wording of an error, for callers that only have text.
    fn from_text(text: &str) -> Self {
        let text = text.to_ascii_lowercase();
        let has = |words: &[&str]| words.iter().any(|word| text.contains(word));
        if has(&["crash", "stopped working", "ran out of memory"]) { Self::Crashed }
        else if has(&["certificate", "ssl", "tls", "secure connection"]) { Self::Certificate }
        else if has(&["offline", "not connected to the internet", "no internet"]) { Self::Offline }
        else if has(&["hostname", "could not be found", "dns", "can't find the server", "can’t find the server"]) { Self::Dns }
        else if has(&["could not connect", "refused"]) { Self::Refused }
        else if has(&["timed out", "timeout", "too long"]) { Self::Timeout }
        else if has(&["connection was lost", "reset"]) { Self::Lost }
        else if has(&["redirect"]) { Self::Redirects }
        else { Self::Other }
    }

    const ALL: [Self; 12] = [Self::Offline, Self::Dns, Self::Refused, Self::Timeout, Self::Lost, Self::Certificate, Self::Insecure, Self::Redirects, Self::BadAddress, Self::MissingFile, Self::Crashed, Self::Other];

    fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.key() == key && *kind != Self::Other)
    }

    fn key(self) -> &'static str {
        match self {
            Self::Offline => "offline",
            Self::Dns => "dns",
            Self::Refused => "refused",
            Self::Timeout => "timeout",
            Self::Lost => "lost",
            Self::Certificate => "certificate",
            Self::Insecure => "insecure",
            Self::Redirects => "redirects",
            Self::BadAddress => "address",
            Self::MissingFile => "file",
            Self::Crashed => "crashed",
            Self::Other => "other",
        }
    }

    /// (heading, explanation, things to try). `{}` becomes the site name.
    fn copy(self) -> (&'static str, &'static str, &'static [&'static str]) {
        match self {
            Self::Offline => ("You’re offline", "This device isn’t connected to the internet. Check Wi-Fi or the network cable.", &[]),
            Self::Dns => ("Can’t find {}", "No website was found at this address.", &["Check the address for typing mistakes.", "If other sites don’t load either, check your connection or DNS settings."]),
            Self::Refused => ("{} isn’t accepting connections", "The server was found, but it refused to connect. It may be down or restarting.", &["Try again in a minute.", "If this is a server on your own computer or network, check that it’s running and that the port is right."]),
            Self::Timeout => ("{} took too long to answer", "The site may be busy, or your connection may be slow.", &["Try again in a minute.", "If you use a VPN or proxy, check that it’s working."]),
            Self::Lost => ("The connection was interrupted", "{} stopped responding while the page was loading.", &["Try again. If it keeps happening, check your connection."]),
            Self::Certificate => ("The connection to {} isn’t secure", "The site couldn’t prove its identity, so Patina didn’t open it. Someone could be intercepting the connection, or the site’s certificate may be expired or set up incorrectly.", &["Check that your computer’s date and time are right.", "On public Wi-Fi, you may need to sign in to the network first.", "Otherwise, wait for the site’s owner to fix it. Don’t enter passwords or payment details there."]),
            Self::Insecure => ("{} doesn’t support secure connections", "This page is only available over an unencrypted connection, which was blocked.", &[]),
            Self::Redirects => ("{} redirected too many times", "The site keeps sending the browser in a circle.", &["Deleting this site’s cookies often fixes this. You can do that in Delete browsing data."]),
            Self::BadAddress => ("This address can’t be opened", "Patina doesn’t know how to open this kind of address.", &["Check the address for typing mistakes."]),
            Self::MissingFile => ("File not found", "It may have been moved, renamed or deleted, or Patina may not have permission to read it.", &[]),
            Self::Crashed => ("This page stopped working", "Something on the page crashed or used too much memory. Your other tabs aren’t affected.", &["Reload to try again. Anything you typed on the page may be lost."]),
            Self::Other => ("This page couldn’t be loaded", "Something went wrong while opening {}.", &["Try again in a minute."]),
        }
    }

    /// Lucide icons.
    fn icon(self) -> &'static str {
        match self {
            Self::Offline => r#"<path d="M12 20h.01"/><path d="M8.5 16.429a5 5 0 0 1 7 0"/><path d="M5 12.859a10 10 0 0 1 5.17-2.69"/><path d="M19 12.859a10 10 0 0 0-2.007-1.523"/><path d="M2 8.82a15 15 0 0 1 4.177-2.643"/><path d="M22 8.82a15 15 0 0 0-11.288-3.764"/><path d="m2 2 20 20"/>"#,
            Self::Certificate | Self::Insecure => r#"<path d="M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z"/><path d="M12 8v4"/><path d="M12 16h.01"/>"#,
            Self::Refused => r#"<path d="m19 5 3-3"/><path d="m2 22 3-3"/><path d="M6.3 20.3a2.4 2.4 0 0 0 3.4 0L12 18l-6-6-2.3 2.3a2.4 2.4 0 0 0 0 3.4Z"/><path d="M7.5 13.5 10 11"/><path d="M10.5 16.5 13 14"/><path d="m12 6 6 6 2.3-2.3a2.4 2.4 0 0 0 0-3.4l-2.6-2.6a2.4 2.4 0 0 0-3.4 0Z"/>"#,
            Self::Crashed => r#"<path d="M12 20v-9"/><path d="M14 7a4 4 0 0 1 4 4v3a6 6 0 0 1-12 0v-3a4 4 0 0 1 4-4z"/><path d="M14.12 3.88 16 2"/><path d="M21 21a4 4 0 0 0-3.81-4"/><path d="M21 5a4 4 0 0 1-3.55 3.97"/><path d="M22 13h-4"/><path d="M3 21a4 4 0 0 1 3.81-4"/><path d="M3 5a4 4 0 0 0 3.55 3.97"/><path d="M6 13H2"/><path d="m8 2 1.88 1.88"/><path d="M9 7.13V6a3 3 0 1 1 6 0v1.13"/>"#,
            Self::MissingFile => r#"<path d="M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.704.706l3.588 3.588A2.4 2.4 0 0 1 20 8v12a2 2 0 0 1-2 2z"/><path d="M14 2v5a1 1 0 0 0 1 1h5"/><path d="m14.5 12.5-5 5"/><path d="m9.5 12.5 5 5"/>"#,
            Self::Timeout => r#"<circle cx="12" cy="12" r="10"/><path d="M12 6v6l4 2"/>"#,
            _ => r#"<circle cx="12" cy="12" r="10"/><path d="M12 2a14.5 14.5 0 0 0 0 20 14.5 14.5 0 0 0 0-20"/><path d="M2 12h20"/>"#,
        }
    }
}

/// The friendly page for a known kind of failure. `detail` is the engine's own message, shown
/// under "Technical details". The button posts `error-retry`.
pub fn error_page(settings: &Settings, url: &str, kind: ErrorKind, detail: &str) -> String {
    let can_retry = kind != ErrorKind::BadAddress;
    render_error(settings, url, kind, None, detail, can_retry)
}

/// Error page from plain text. `title` is a kind (`offline`, `dns`, `refused`, `timeout`, `lost`,
/// `certificate`, `crashed`, …, or `failed` when unknown) or free text. The kind is recognised
/// from the wording if needed; free text that matches no kind becomes the heading.
pub fn error_html(settings: &Settings, url: &str, title: &str, detail: &str, can_retry: bool) -> String {
    let title = title.trim();
    // "failed" and "other" are bare markers for "no better idea", not headings to show.
    let bare = matches!(title, "" | "failed" | "other");
    let kind = ErrorKind::from_key(title).unwrap_or_else(|| match ErrorKind::from_text(title) {
        ErrorKind::Other => ErrorKind::from_text(detail),
        kind => kind,
    });
    let heading = (kind == ErrorKind::Other && !bare).then_some(title);
    render_error(settings, url, kind, heading, detail, can_retry)
}

fn render_error(settings: &Settings, url: &str, kind: ErrorKind, heading: Option<&str>, detail: &str, can_retry: bool) -> String {
    let site = url::Url::parse(url).ok()
        .and_then(|parsed| parsed.host_str().map(|host| host.trim_start_matches("www.").to_string()))
        .filter(|host| !host.is_empty());
    let site = site.as_deref().unwrap_or("this page");
    let (standard, explanation, steps) = kind.copy();
    let mut heading = heading.map(str::to_string).unwrap_or_else(|| standard.replace("{}", site));
    if heading.starts_with("this page") { heading.replace_range(..1, "T"); }

    let mut advice = format!("<p>{}</p>", escape_html(&explanation.replace("{}", site)));
    if let [step] = steps {
        advice.push_str(&format!("<p>{}</p>", escape_html(step)));
    } else if !steps.is_empty() {
        let items: String = steps.iter().map(|step| format!("<li>{}</li>", escape_html(step))).collect();
        advice.push_str(&format!("<ul>{items}</ul>"));
    }
    let technical: Vec<&str> = [detail.trim(), url.trim()].into_iter().filter(|text| !text.is_empty()).collect();
    let technical = technical.iter().map(|text| escape_html(text)).collect::<Vec<_>>().join("<br>");
    let heading = escape_html(&heading);
    let hidden = |yes: bool| if yes { "hidden" } else { "" };
    themed(ERROR_HTML, settings, &[
        ("TITLE", &heading),
        ("KIND", kind.key()),
        ("ICON", kind.icon()),
        ("HEADING", &heading),
        ("ADVICE", &advice),
        ("RETRY_HIDDEN", hidden(!can_retry)),
        ("RETRY", if kind == ErrorKind::Crashed { "Reload" } else { "Try again" }),
        ("DETAIL_HIDDEN", hidden(technical.is_empty())),
        ("DETAIL", &technical),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGES: [&str; 8] = ["settings", "history", "downloads", "bookmarks", "about", "shortcuts", "extensions", "clear-data"];
    const HOSTILE: &str = "</script><img src=x onerror=alert(1)>\u{2028}__BODY__ __DATA__ \"'&";

    /// Settings built through JSON, so this does not depend on every field of every struct.
    fn with(patch: Value) -> Settings {
        let mut value = serde_json::to_value(Settings::default()).unwrap();
        for (key, new) in patch.as_object().unwrap() {
            match (value.get_mut(key), new) {
                (Some(Value::Object(old)), Value::Object(new)) => old.extend(new.clone()),
                _ => value[key] = new.clone(),
            }
        }
        let mut settings: Settings = serde_json::from_value(value).unwrap();
        // History may live outside settings.json, so set it directly.
        if let Some(history) = patch.get("history") { settings.history = serde_json::from_value(history.clone()).unwrap(); }
        settings
    }

    fn hostile() -> Settings {
        let url = format!("https://example.com/?q={HOSTILE}");
        with(json!({
            "homepage": url,
            "history": [{"title": HOSTILE, "url": url, "ts": 1}],
            "bookmarks": [{"title": HOSTILE, "url": url, "folder": HOSTILE}],
            "downloads": [{"url": url, "path": format!("/tmp/{HOSTILE}"), "status": HOSTILE}],
            "keybinds": {"new_tab": HOSTILE},
        }))
    }

    #[test]
    fn every_theme_has_its_own_readable_colors() {
        let mut seen = std::collections::BTreeSet::new();
        for row in &THEMES {
            let colors = palette(&with(json!({"home": {"theme": row.0}})));
            assert!(seen.insert((colors.bg.clone(), colors.acc.clone())), "{} looks like another theme", row.0);
            assert!(contrast(&colors.fg, &colors.bg) > 9.0, "{} text", row.0);
            assert!(contrast(&colors.mut_, &colors.bg) > 4.5, "{} muted text", row.0);
            assert!(contrast(colors.on_acc, &colors.acc) > 4.5, "{} button text", row.0);
        }
        assert_eq!(seen.len(), 12);
    }

    #[test]
    fn own_themes_stay_readable() {
        for (bg, fg) in [("#101820", "#eeeeee"), ("#101820", "#202020"), ("#f4f0e0", "#ffffff"), ("#808080", "#7f7f7f"), ("#ff0000", "#00ff00")] {
            let id = "custom-0123456789ab";
            let colors = palette(&with(json!({"home": {"theme": id}, "custom_themes": [{"id": id, "name": "A", "bg": bg, "fg": fg, "accent": "#77c6de"}]})));
            assert_eq!((colors.bg.as_str(), colors.acc.as_str()), (bg, "#77c6de"));
            assert!(contrast(&colors.fg, bg) >= 4.5 && contrast(&colors.mut_, bg) >= 4.5, "{fg} on {bg}: {colors:?}");
        }
        assert_eq!(palette(&with(json!({"home": {"theme": "custom-0123456789ab"}}))).bg, THEMES[0].1, "deleted");
    }

    #[test]
    fn a_chosen_accent_wins_and_a_broken_one_is_ignored() {
        let accent = |value: &str| palette(&with(json!({"home": {"theme": "ocean", "toolbar_accent": value}}))).acc;
        assert_eq!(accent("#112233"), "#112233");
        assert_eq!(accent(DEFAULT_ACCENT), "#77c6de");
        assert_eq!(accent("red;}</style>"), "#77c6de");
        assert_eq!(accent("#12345é"), "#77c6de");
    }

    #[test]
    fn templates_are_filled_once() {
        assert_eq!(fill("a __X__ __Y__ ____X__ __Z__", &[("X", "__Y__"), ("Y", "2")]), "a __Y__ 2 ____Y__ __Z__");
        assert_eq!(fill("window.__patinaKeyActions __", &[("X", "1")]), "window.__patinaKeyActions __");
    }

    #[test]
    fn pages_exist_and_have_no_leftover_markers() {
        let settings = with(json!({}));
        for name in PAGES {
            let html = for_url(&format!("patina://{name}"), &settings, "<b id=icons></b>").unwrap_or_else(|| panic!("{name} missing"));
            assert!(html.contains("<nav class=\"pages\""), "{name}");
            for marker in ["BODY", "DATA", "BG", "TITLE", "CURRENT", "MODE", "ONACC", "ICON_OPTIONS", "THEMES", "PANEL", "KEYMAP", "ENABLED", "FOLDER"] {
                assert!(!html.contains(&format!("__{marker}__")), "{name} still has {marker}");
            }
            assert!(for_url(&format!("patina://{name}/"), &settings, "").is_some());
        }
        assert!(for_url("patina://settings", &settings, "<b id=icons></b>").unwrap().contains("<b id=icons></b>"));
        for other in ["patina://nope", "patina://newtab", "patina://", "https://settings", "patina:settings"] {
            assert!(for_url(other, &settings, "").is_none(), "{other}");
        }
        let menu = menu_html(&settings);
        assert!(!menu.contains("__LUCIDE__"));
        let hostile = json!({ "list": [{ "name": HOSTILE }] });
        let window = profiles_html(&settings, &hostile);
        for marker in ["LUCIDE", "ICON", "THEMES", "BG", "MODE"] { assert!(!window.contains(&format!("__{marker}__")), "{marker}"); }
        assert_eq!(window.matches("</script").count(), PROFILES_HTML.matches("</script").count());
        assert!(menu.contains("id=\"menu\"") && !menu.contains("__BOTTOM__") && !menu.contains("__BG__"));
    }

    #[test]
    fn settings_opens_the_section_in_the_address() {
        let settings = with(json!({}));
        let html = |url| for_url(url, &settings, "").unwrap();
        assert!(html("patina://settings/shortcuts").contains("let start = 'shortcuts'"));
        assert!(html("patina://settings#tabs").contains("let start = 'tabs'"));
        assert!(html("patina://settings/';alert(1)//").contains("let start = ''"));
    }

    #[test]
    fn text_from_websites_cannot_leave_its_place() {
        let (nasty, plain) = (hostile(), with(json!({})));
        let count = |html: &str, what: &str| html.matches(what).count();
        for name in PAGES {
            let url = format!("patina://{name}");
            let (html, reference) = (for_url(&url, &nasty, "").unwrap(), for_url(&url, &plain, "").unwrap());
            assert_eq!(count(&html, "</script"), count(&reference, "</script"), "{name}");
            assert_eq!(count(&html, "<img"), count(&reference, "<img"), "{name}");
            assert!(!html.contains('\u{2028}'), "{name}");
        }
        // The marker-like text is still there, untouched.
        assert!(for_url("patina://bookmarks", &nasty, "").unwrap().contains("__BODY__ __DATA__"));
    }

    #[test]
    fn error_pages_explain_and_escape() {
        let settings = with(json!({}));
        let html = error_html(&settings, "https://a.test/<b>", HOSTILE, HOSTILE, true);
        assert!(!html.contains("<img") && !html.contains("<b>") && html.contains("&lt;img"));
        let cert = error_page(&settings, "https://bad.example/", ErrorKind::from_native("NSURLErrorDomain", -1202, true), "x");
        assert!(cert.contains("The connection to bad.example isn’t secure"));
        assert_eq!(cert.matches("<button").count(), 1, "no way around a certificate error");
        assert!(error_page(&settings, "", ErrorKind::Timeout, "").contains("This page took too long"));
        assert!(error_html(&settings, "https://a.test/", "", "The request timed out.", true).contains("a.test took too long"));
        assert!(error_html(&settings, "https://a.test/", "lost", "", true).contains("The connection was interrupted"));
        assert!(error_html(&settings, "https://a.test/", "failed", "odd", true).contains("<h1 id=\"heading\">This page couldn’t be loaded"));
        assert!(error_html(&settings, "https://a.test/", "", "", false).contains(r#"class="actions" hidden"#));
    }

    #[test]
    fn native_error_codes_are_recognised() {
        let kind = |code| ErrorKind::from_native("NSURLErrorDomain", code, false);
        assert_eq!(kind(-1009), ErrorKind::Offline);
        assert_eq!(kind(-1003), ErrorKind::Dns);
        assert_eq!(kind(-1004), ErrorKind::Refused);
        assert_eq!(kind(-1001), ErrorKind::Timeout);
        assert_eq!(kind(-1201), ErrorKind::Certificate);
        assert_eq!(kind(-42), ErrorKind::Other);
    }
}
