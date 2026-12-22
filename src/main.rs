//! Patina: a small native browser built directly on Winit and Wry.
//!
//! `app` runs the profile window and the browser; `profiles` keeps the list of profiles;
//! `browser` holds the windows, tabs and state; `ipc` handles messages from web views; `view`
//! creates page views and decides what they may do; `native`/`macos` talk to the system;
//! `settings` stores everything; `pages` renders the built-in `patina://` pages.
#![recursion_limit = "256"] // the Settings page data is one large `json!`
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod addons;
mod app;
mod blocker;
#[cfg(target_os = "macos")]
mod compat;
mod extensions;
mod filters;
mod browser;
mod cli;
#[cfg(unix)]
mod discord;
#[cfg(debug_assertions)]
mod driver;
mod icons;
mod instance;
mod ipc;
mod layout;
#[cfg(target_os = "macos")]
mod macos;
mod native;
mod omnibox;
mod pages;
mod profiles;
mod settings;
mod suggest;
mod themes;
mod view;
#[cfg(target_os = "macos")]
mod webext;
#[cfg(not(target_os = "macos"))]
#[path = "webext_stub.rs"]
mod webext;

use settings::{Settings, Startup, Theme};
use std::{collections::HashMap, error::Error, path::PathBuf, sync::OnceLock};
use winit::event_loop::EventLoop;

const NEWTAB_HTML: &str = include_str!("newtab/newtab.single.html");
const NEWTAB_MARKER: &str = "window.HOME_SETTINGS={};window.ICON_OPTIONS=[];";
/// A bigger wallpaper would make every new tab slow to open.
const WALLPAPER_LIMIT: usize = 6_000_000;

const THEMES: &[(Theme, &str)] = &[
    (Theme::Dark, "dark"), (Theme::Light, "light"), (Theme::Moss, "moss"), (Theme::Dusk, "dusk"), (Theme::Paper, "paper"), (Theme::Ocean, "ocean"),
    (Theme::Rose, "rose"), (Theme::Lavender, "lavender"), (Theme::Ember, "ember"), (Theme::Graphite, "graphite"), (Theme::Sakura, "sakura"), (Theme::Nord, "nord"),
];

pub fn theme_key(theme: Theme) -> &'static str {
    THEMES.iter().find(|(t, _)| *t == theme).map_or("dark", |(_, key)| key)
}
pub fn theme_from(key: &str) -> Theme {
    THEMES.iter().find(|(_, k)| *k == key).map_or(Theme::Dark, |(theme, _)| *theme)
}
pub fn is_builtin_theme(key: &str) -> bool { THEMES.iter().any(|(_, k)| *k == key) }
pub fn startup_key(startup: Startup) -> &'static str {
    match startup { Startup::NewTab => "newtab", Startup::Homepage => "homepage", Startup::RestoreSession => "restore" }
}

pub fn search_engine_template(name: &str) -> Option<&'static str> {
    Some(match name {
        "duckduckgo" => "https://duckduckgo.com/?q={}",
        "google" => "https://www.google.com/search?q={}",
        "bing" => "https://www.bing.com/search?q={}",
        "yahoo" => "https://search.yahoo.com/search?p={}",
        "brave" => "https://search.brave.com/search?q={}",
        "ecosia" => "https://www.ecosia.org/search?q={}",
        _ => return None,
    })
}

/// Shortcut catalogue: action id -> (old key name, default shortcut). Read from the page script so
/// the Settings page, menus and palette can never disagree.
fn key_table() -> &'static HashMap<&'static str, (&'static str, &'static str)> {
    static TABLE: OnceLock<HashMap<&'static str, (&'static str, &'static str)>> = OnceLock::new();
    TABLE.get_or_init(|| {
        include_str!("ui/keymap.js").lines().filter_map(|line| {
            let mut fields = line.trim().strip_prefix("['")?.split("', '");
            Some((fields.next()?, (fields.next()?, fields.next()?)))
        }).collect()
    })
}
pub fn default_key(action: &str) -> &'static str {
    key_table().get(action).map_or("", |(_, combo)| combo)
}
/// The action behind a key name sent by page scripts, such as "shift+t".
pub fn action_for_key(key: &str) -> Option<&'static str> {
    key_table().iter().find(|(_, (old, _))| *old == key).map(|(id, _)| *id)
}

/// Saved appearance has to be fully valid: it ends up in CSS and HTML.
pub fn valid_home(home: &settings::HomeSettings) -> bool {
    let in_range = |v: f64, low: f64, high: f64| v.is_finite() && (low..=high).contains(&v);
    settings::valid_wallpaper(&home.custom_wallpaper_url)
        && !home.wallpaper.is_empty() && home.wallpaper.len() <= 100
        && home.wallpaper.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b':'))
        && (is_builtin_theme(&home.theme) || themes::valid_id(&home.theme))
        && matches!(home.crosshair.as_str(), "off" | "dot" | "cross" | "ring")
        && matches!(home.ui_style.as_str(), "soft" | "sharp" | "pill" | "minimal")
        && icons::STYLES.contains(&home.app_icon.as_str())
        && browser::valid_color(&home.toolbar_accent)
        && in_range(home.toolbar_opacity, 0.72, 1.0)
        && matches!(home.tab_density.as_str(), "compact" | "comfortable" | "spacious")
        && matches!(home.tab_style.as_str(), "solid" | "glass" | "clear")
        && matches!(home.tab_layout.as_str(), "horizontal" | "compact" | "vertical")
        && in_range(home.toolbar_scale, 0.8, 1.2)
        && in_range(home.tab_icon_scale, 0.75, 1.75)
        && in_range(home.toolbar_icon_scale, 0.75, 1.5)
}

/// What the New Tab page needs to draw itself.
pub fn home_state(settings: &Settings) -> serde_json::Value {
    let mut state = serde_json::to_value(&settings.home).unwrap_or_default();
    let too_big = settings.home.custom_wallpaper_url.len() > WALLPAPER_LIMIT;
    if let Some(map) = state.as_object_mut() {
        if too_big {
            map.insert("wallpaper".into(), "theme".into());
            map.insert("custom_wallpaper_url".into(), "".into());
        }
        map.insert("palette".into(), serde_json::json!(pages::palette(settings)));
        map.insert("palettes".into(), pages::all_palettes());
        map.insert("themes".into(), themes::list(settings));
        map.insert("toolbar_scale".into(), layout::Layout::new(settings, false).scale.into());
        map.insert("search_engine".into(), settings.search_engine.clone().into());
        map.insert("bookmarks".into(), settings.bookmarks.iter().map(|b| serde_json::json!({ "title": b.title, "url": b.url })).collect::<Vec<_>>().into());
        map.insert("top_sites".into(), top_sites(settings).into());
    }
    state
}

/// Most visited sites, best first, one entry per host.
fn top_sites(settings: &Settings) -> Vec<serde_json::Value> {
    let mut hosts: HashMap<String, (u32, &settings::HistoryItem)> = HashMap::new();
    for item in settings.history.iter().filter(|h| view::is_web(&h.url)) {
        let Some(host) = view::host_of(&item.url) else { continue; };
        let entry = hosts.entry(host).or_insert((0, item));
        entry.0 += item.visit_count();
        // Prefer the shortest address: usually the site's front page.
        if item.url.len() < entry.1.url.len() { entry.1 = item; }
    }
    let mut list: Vec<_> = hosts.into_iter().filter(|(_, (count, _))| *count > 1).collect();
    list.sort_by(|a, b| b.1.0.cmp(&a.1.0).then_with(|| a.0.cmp(&b.0)));
    list.into_iter().take(8).map(|(host, (_, item))| {
        serde_json::json!({ "title": if item.title.is_empty() { &host } else { &item.title }, "url": item.url, "host": host })
    }).collect()
}

pub fn newtab_html(settings: &Settings) -> String {
    NEWTAB_HTML.replacen(NEWTAB_MARKER, &format!("window.HOME_SETTINGS={};window.ICON_OPTIONS={};", view::script_json(&home_state(settings)), icons::options_json()), 1)
}

pub fn extension_names() -> Vec<serde_json::Value> {
    let Some(folder) = patina_config_dir().map(|p| p.join("extensions")) else { return Vec::new(); };
    let Ok(entries) = std::fs::read_dir(folder) else { return Vec::new(); };
    let mut names: Vec<(String, bool)> = entries.flatten().filter_map(|entry| {
        let path = entry.path();
        let extension = path.extension()?.to_str()?;
        matches!(extension, "js" | "disabled").then_some((path.file_stem()?.to_str()?.to_string(), extension == "js"))
    }).collect();
    names.sort();
    names.into_iter().map(|(name, enabled)| serde_json::json!({ "name": name, "enabled": enabled })).collect()
}

/// Clean a user-typed list of sites: lowercase hostnames only, no duplicates, at most 500.
pub fn normalize_site_list(raw: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in raw {
        let item = item.trim().to_ascii_lowercase();
        let host = item.split("://").last().unwrap_or("").split(['/', '?', '#', ':']).next().unwrap_or("").trim_start_matches("www.").trim_matches('.');
        let valid = !host.is_empty() && host.len() <= 253 && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.');
        if valid && !out.iter().any(|existing| existing == host) { out.push(host.to_string()); }
        if out.len() >= 500 { break; }
    }
    out
}

pub fn patina_config_dir() -> Option<PathBuf> { settings::config_dir() }

fn main() -> Result<(), Box<dyn Error>> {
    let (choice, args) = cli::choose(std::env::args().skip(1).collect())?;
    // `patina <address>` opens it; anything else is a command.
    let urls: Vec<String> = args.iter().filter_map(|arg| cli::address(arg)).collect();
    if !args.is_empty() && urls.len() != args.len() { return cli::run(&args, choice); }
    let registry = profiles::Registry::load();
    let start = match choice {
        cli::Choice::Guest => app::Start::Guest,
        cli::Choice::Profile(id) => {
            // Already running: hand over the addresses, or bring its window forward.
            if app::hand_over(&id, &urls) { return Ok(()); }
            app::Start::Profile(id)
        }
        cli::Choice::Ask => {
            let running = registry.running().first().and_then(|p| p.dir()).or_else(app::picker_dir);
            if running.is_some_and(|dir| instance::send_to(&dir, "profiles").is_some()) { return Ok(()); }
            app::Start::Ask
        }
        cli::Choice::Any => {
            if registry.running().first().is_some_and(|p| app::hand_over(&p.id, &urls)) { return Ok(()); }
            if app::picker_dir().is_some_and(|dir| app::hand_over_in(&dir, &urls)) { return Ok(()); }
            if registry.asks_at_startup() { app::Start::Ask } else { app::Start::Profile(registry.last.clone()) }
        }
    };
    profiles::sweep_guests();
    let event_loop = EventLoop::<view::UserEvent>::with_user_event().build()?;
    let proxy = event_loop.create_proxy();
    let mut app = app::App::new(proxy.clone(), start, urls);
    #[cfg(debug_assertions)]
    driver::start(proxy.clone());
    native::before_run(&proxy);
    event_loop.run_app(&mut app)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn site_list_is_cleaned_and_deduplicated() {
        let raw = [" https://WWW.Example.com/path?q=1 ", "example.com", "", "bad host!", "sub.site.test:8080"].map(String::from);
        assert_eq!(normalize_site_list(&raw), ["example.com", "sub.site.test"]);
    }

    #[test]
    fn new_tab_page_receives_its_settings() {
        assert_eq!(NEWTAB_HTML.matches(NEWTAB_MARKER).count(), 1, "rebuild it with src/newtab/inline.py");
        assert!(!newtab_html(&Settings::default()).contains(NEWTAB_MARKER));
    }

    #[test]
    fn theme_keys_round_trip() {
        for (theme, key) in THEMES { assert_eq!(theme_from(theme_key(*theme)), *theme); assert_eq!(theme_key(theme_from(key)), *key); }
    }

    #[test]
    fn default_appearance_is_valid() { assert!(valid_home(&settings::HomeSettings::default())); }

    #[test]
    fn shortcut_catalogue_is_readable() {
        assert_eq!(default_key("new_tab"), "Mod+T");
        assert_eq!(action_for_key("shift+t"), Some("reopen"));
        assert!(key_table().len() > 30);
    }

    #[test]
    fn top_sites_are_counted_per_host() {
        let mut settings = Settings::default();
        for url in ["https://a.test/long/page", "https://a.test/", "https://b.test/"] { settings.history.push(settings::HistoryItem { url: url.into(), ..Default::default() }); }
        let sites = top_sites(&settings);
        assert_eq!(sites.len(), 1);
        assert_eq!(sites[0]["url"], "https://a.test/");
    }
}
