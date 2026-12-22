//! Persisted settings, bookmarks, session and history.
//!
//! Files in the config folder (all private to the user, all replaced atomically):
//! - `settings.json`       everything except the two big parts below
//! - `history.json`        the visit log, rewritten only when it changed
//! - `wallpaper.dat`       the custom wallpaper (data URL), rewritten only when it changed
//! - `settings.json.bak`   rolling copy of an earlier good `settings.json`
//! - `settings.json.v1.bak` the untouched file from Patina 1.x, made once when upgrading
//! - `*.corrupt-<time>`    files that could not be read; Patina never overwrites those
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Version of the settings layout. 1 = Patina 1.x (which wrote no version at all).
pub const SCHEMA: u32 = 2;
pub const HISTORY_LIMIT: usize = 2000;
pub const DOWNLOAD_LIMIT: usize = 100;
/// Id of the space that always exists.
pub const DEFAULT_SPACE: u64 = 1;
const REDIRECT_LIMIT: usize = 500;
/// How long after the first change a save is written.
const SAVE_DELAY: Duration = Duration::from_millis(800);
const DAY: u64 = 86_400;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Bookmark {
    pub title: String,
    pub url: String,
    /// Folder name; empty = not in a folder.
    pub folder: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct HistoryItem {
    pub title: String,
    pub url: String,
    /// Unix seconds of the latest visit (0 = unknown, from very old versions).
    pub ts: u64,
    /// Visits merged into this entry. 0 (old files) counts as 1; see `visit_count`.
    #[serde(skip_serializing_if = "at_most_one")]
    pub visits: u32,
}

fn at_most_one(visits: &u32) -> bool {
    *visits <= 1
}

impl HistoryItem {
    pub fn new(title: impl Into<String>, url: impl Into<String>) -> Self {
        Self { title: title.into(), url: url.into(), ts: now_secs(), visits: 1 }
    }
    pub fn visit_count(&self) -> u32 {
        self.visits.max(1)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct DownloadItem {
    /// The system's number while it runs.
    #[serde(skip)]
    pub live: Option<u64>,
    pub url: String,
    pub path: String,
    pub status: String,
    /// Size in bytes, 0 when unknown.
    pub bytes: u64,
    /// Unix seconds when the download started, 0 when unknown.
    pub ts: u64,
}

/// Where the user ended up after searching for something.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct SearchRedirect {
    pub url: String,
    pub uses: u8,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct SavedTab {
    pub url: String,
    pub title: String,
    pub pinned: bool,
    pub group: Option<u64>,
    pub space: u64,
}
impl Default for SavedTab {
    fn default() -> Self {
        Self { url: String::new(), title: String::new(), pinned: false, group: None, space: DEFAULT_SPACE }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct TabGroup {
    pub id: u64,
    pub name: String,
    /// `#rrggbb`
    pub color: String,
    pub collapsed: bool,
    pub space: u64,
}
impl Default for TabGroup {
    fn default() -> Self {
        Self { id: 0, name: String::new(), color: DEFAULT_COLOR.into(), collapsed: false, space: DEFAULT_SPACE }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Space {
    pub id: u64,
    pub name: String,
    /// `#rrggbb`
    pub color: String,
    /// Uses its own cookies and logins.
    pub isolated: bool,
    /// Identifier of the cookie jar when isolated.
    pub store: Option<[u8; 16]>,
}
impl Default for Space {
    fn default() -> Self {
        Self { id: DEFAULT_SPACE, name: "Personal".into(), color: DEFAULT_COLOR.into(), isolated: false, store: None }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Session {
    pub tabs: Vec<SavedTab>,
    pub groups: Vec<TabGroup>,
    pub active: usize,
    pub space: u64,
}
impl Default for Session {
    fn default() -> Self {
        Self { tabs: Vec::new(), groups: Vec::new(), active: 0, space: DEFAULT_SPACE }
    }
}

/// A search engine added by the user.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct SearchEngine {
    pub name: String,
    pub keyword: String,
    /// `{}` is replaced with the encoded query.
    pub template: String,
}
impl SearchEngine {
    /// Build a validated engine. `%s` (used by other browsers) is accepted for `{}`.
    pub fn new(name: &str, keyword: &str, template: &str) -> Result<Self, String> {
        let name = name.trim();
        let keyword = keyword.trim().trim_start_matches(['!', '@']).to_lowercase();
        let template = template.trim().replace("%s", "{}");
        if name.is_empty() || name.chars().count() > 60 {
            return Err("Give the search engine a name of up to 60 characters.".into());
        }
        if keyword.is_empty() || keyword.chars().count() > 20 || !keyword.chars().all(char::is_alphanumeric) {
            return Err("Use a keyword of up to 20 letters and digits, without spaces.".into());
        }
        if !valid_search_template(&template) {
            return Err("Use an http(s) address with {} where the search words go.".into());
        }
        Ok(Self { name: name.into(), keyword, template })
    }
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Theme { Dark, Light, Moss, Dusk, Paper, Ocean, Rose, Lavender, Ember, Graphite, Sakura, Nord }

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Startup { NewTab, Homepage, RestoreSession }

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Permission { Ask, Allow, Block }

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct SitePerms {
    pub camera: Permission,
    pub microphone: Permission,
    pub location: Permission,
    pub notifications: Permission,
}
impl Default for SitePerms {
    fn default() -> Self {
        Self {
            camera: Permission::Ask,
            microphone: Permission::Ask,
            location: Permission::Ask,
            notifications: Permission::Block,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct PerfSettings {
    /// Put inactive tabs to sleep after N seconds. 0 = never. See also `Settings::tab_sleep`.
    pub suspend_after_secs: u64,
    /// Lower frame rate / timers for hidden tabs that are not suspended yet.
    pub throttle_background: bool,
    /// On-disk HTTP cache limit.
    pub cache_size_mb: u32,
    /// Upper bound on renderer processes (0 = Chromium default).
    pub max_renderer_processes: u32,
    /// V8 old-space heap cap per renderer (0 = default).
    pub js_heap_limit_mb: u32,
    /// Chromium "low end device mode": trades speed for RAM.
    pub low_memory_mode: bool,
}
impl Default for PerfSettings {
    fn default() -> Self {
        Self {
            suspend_after_secs: 1800,
            throttle_background: true,
            cache_size_mb: 256,
            max_renderer_processes: 4,
            js_heap_limit_mb: 512,
            low_memory_mode: true,
        }
    }
}

const DEFAULT_COLOR: &str = "#b8d0aa";

/// Files without a version were written by Patina 1.x.
fn legacy_schema() -> u32 {
    1
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct HomeSettings {
    pub show_brand: bool,
    pub show_motto: bool,
    pub show_search: bool,
    pub show_shortcuts: bool,
    pub wallpaper: String,
    #[serde(skip_serializing_if = "stored_separately")]
    pub custom_wallpaper_url: String,
    pub toolbar_scale: f64,
    pub chrome_bottom: bool,
    pub theme: String,
    pub crosshair: String,
    pub ui_style: String,
    pub app_icon: String,
    pub toolbar_accent: String,
    pub toolbar_opacity: f64,
    pub tab_density: String,
    pub tab_layout: String,
    pub tab_style: String,
    pub tab_icon_scale: f64,
    pub toolbar_icon_scale: f64,
    pub extra: Value,
}
impl Default for HomeSettings {
    fn default() -> Self {
        Self {
            show_brand: true,
            show_motto: true,
            show_search: true,
            show_shortcuts: false,
            wallpaper: "theme".into(),
            custom_wallpaper_url: String::new(),
            toolbar_scale: 1.0,
            chrome_bottom: false,
            theme: "dark".into(),
            crosshair: "off".into(),
            ui_style: "soft".into(),
            app_icon: "patina_bare".into(),
            toolbar_accent: DEFAULT_COLOR.into(),
            toolbar_opacity: 0.96,
            tab_density: "comfortable".into(),
            tab_layout: "horizontal".into(),
            tab_style: "solid".into(),
            tab_icon_scale: 1.0,
            toolbar_icon_scale: 1.0,
            extra: serde_json::json!({}),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    #[serde(default = "legacy_schema")]
    pub schema: u32,
    pub theme: Theme,
    pub startup: Startup,
    pub homepage: String,
    /// `{}` is replaced with the percent-encoded query.
    pub search_template: String,
    pub search_engine: String,
    /// Engines added by the user, reachable by keyword.
    pub search_engines: Vec<SearchEngine>,
    pub custom_user_agent: Option<String>,
    /// Themes made by the person.
    pub custom_themes: Vec<crate::themes::CustomTheme>,
    /// Look for new versions of extensions once a day.
    pub extension_updates: bool,
    // Empty (not the built-in id) when an old file lacks it.
    #[serde(default = "String::new")]
    pub discord_app_id: String,
    pub rich_presence_enabled: bool,
    pub desktop_mode: bool,
    pub adblock_enabled: bool,
    pub adblock_cosmetic: bool,
    pub adblock_youtube: bool,
    pub adblock_strict: bool,
    pub adblock_allowlist: Vec<String>,
    /// Filters written by the person, in the common Adblock format.
    pub adblock_custom: String,
    /// Try https before http.
    pub https_first: bool,
    pub zoom: f64,
    /// Zoom per host, overriding `zoom`.
    pub site_zoom: BTreeMap<String, f64>,
    pub site_permissions: BTreeMap<String, SitePerms>,
    pub perf: PerfSettings,
    /// Put inactive tabs to sleep after `perf.suspend_after_secs`.
    pub tab_sleep: bool,
    /// Hosts whose tabs never sleep.
    pub never_sleep: Vec<String>,
    /// Patina 1.x session. Moved into `session` by `load`; written back from it so an
    /// older Patina can still open the file. Use `session` instead.
    pub last_session: Vec<String>,
    pub session: Session,
    pub previous_session: Session,
    /// Never empty after `load`.
    pub spaces: Vec<Space>,
    /// Cookie jars of deleted spaces that WebKit has not removed yet.
    pub stores_to_remove: Vec<[u8; 16]>,
    /// False while running, so the next start can tell that Patina crashed.
    pub clean_exit: bool,
    pub download_dir: Option<String>,
    pub bookmarks_bar: bool,
    pub bookmarks: Vec<Bookmark>,
    #[serde(skip_serializing_if = "stored_separately")]
    pub history: Vec<HistoryItem>,
    pub downloads: Vec<DownloadItem>,
    pub search_redirects: BTreeMap<String, SearchRedirect>,
    pub compact_chrome: bool,
    pub minimal_chrome: bool,
    pub new_tab_opens_search: bool,
    /// Master switch for browser-level keyboard shortcuts.
    pub keybinds_enabled: bool,
    /// Custom shortcut per action id, e.g. {"new_tab": "Mod+Shift+O"}. "" turns an action off.
    pub keybinds: BTreeMap<String, String>,
    /// Search bar (Cmd/Ctrl+T) opens results in a new tab.
    pub search_opens_new_tab: bool,
    pub search_suggestions: bool,
    pub suggestion_count: u8,
    pub record_history: bool,
    pub home: HomeSettings,
    /// Fields written by a newer Patina: kept as they are and written back.
    #[serde(flatten)]
    pub unknown: BTreeMap<String, Value>,
    #[serde(skip)]
    pub(crate) state: SaveState,
}

/// When the pending save started and whether history must be rewritten regardless.
#[derive(Clone, Debug, Default)]
pub(crate) struct SaveState {
    dirty: Cell<Option<Instant>>,
    history: Cell<bool>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            schema: SCHEMA,
            theme: Theme::Dark,
            startup: Startup::NewTab,
            homepage: "https://example.com".into(),
            search_template: "https://duckduckgo.com/?q={}".into(),
            search_engine: "duckduckgo".into(),
            search_engines: vec![],
            custom_user_agent: None,
            custom_themes: Vec::new(),
            extension_updates: true,
            discord_app_id: "1579201809514364930".into(),
            rich_presence_enabled: false,
            desktop_mode: true,
            adblock_enabled: true,
            adblock_cosmetic: true,
            adblock_youtube: true,
            adblock_strict: false,
            adblock_allowlist: vec![],
            adblock_custom: String::new(),
            https_first: true,
            zoom: 1.0,
            site_zoom: BTreeMap::new(),
            site_permissions: BTreeMap::new(),
            perf: PerfSettings::default(),
            tab_sleep: true,
            never_sleep: vec![],
            last_session: vec![],
            session: Session::default(),
            previous_session: Session::default(),
            spaces: vec![Space::default()],
            stores_to_remove: vec![],
            clean_exit: true,
            download_dir: None,
            bookmarks_bar: false,
            bookmarks: vec![],
            history: vec![],
            downloads: vec![],
            search_redirects: BTreeMap::new(),
            compact_chrome: false,
            minimal_chrome: false,
            new_tab_opens_search: true,
            keybinds_enabled: true,
            keybinds: BTreeMap::new(),
            search_opens_new_tab: true,
            search_suggestions: true,
            suggestion_count: 8,
            record_history: true,
            home: HomeSettings::default(),
            unknown: BTreeMap::new(),
            state: SaveState::default(),
        }
    }
}

thread_local! {
    /// Set while writing settings.json, which leaves out history and wallpaper.
    static LEAN: Cell<bool> = const { Cell::new(false) };
}
fn stored_separately<T>(_: &T) -> bool {
    LEAN.with(Cell::get)
}
struct LeanGuard;
impl LeanGuard {
    fn new() -> Self {
        LEAN.with(|lean| lean.set(true));
        Self
    }
}
impl Drop for LeanGuard {
    fn drop(&mut self) {
        LEAN.with(|lean| lean.set(false));
    }
}

/// The folder of the active profile.
pub fn config_dir() -> Option<PathBuf> {
    crate::profiles::active_dir().or_else(base_dir)
}
/// Patina's config folder: the first profile, and around it the list of all of them.
#[cfg(not(test))]
pub fn base_dir() -> Option<PathBuf> {
    dirs::config_dir().map(|dir| dir.join("patina"))
}
/// Held by tests that write to the shared folder below.
#[cfg(test)]
pub static SHARED_FOLDER: std::sync::Mutex<()> = std::sync::Mutex::new(());
/// Tests never see the real profile, whatever HOME is.
#[cfg(test)]
pub fn base_dir() -> Option<PathBuf> {
    Some(std::env::temp_dir().join(format!("patina-test-profile-{}", std::process::id())))
}

fn store() -> Result<&'static store::Store, String> {
    static STORE: std::sync::OnceLock<Option<store::Store>> = std::sync::OnceLock::new();
    STORE
        .get_or_init(|| config_dir().map(store::Store::new))
        .as_ref()
        .ok_or_else(|| "the system config folder is unavailable".to_string())
}

impl Settings {
    pub fn load() -> Self {
        store().map(|store| store.load()).unwrap_or_default()
    }

    /// The settings in another profile's folder. Changes nothing there, and leaves out the history.
    pub fn peek(dir: &std::path::Path) -> Self {
        store::peek(dir)
    }

    /// Remember that something changed. Nothing is serialised here: the event loop
    /// calls `flush_if_due`, which writes once per burst of changes.
    pub fn save(&self) {
        if self.state.dirty.get().is_none() {
            self.state.dirty.set(Some(Instant::now()));
        }
    }

    /// Write pending changes once they are old enough. Returns when to call again.
    pub fn flush_if_due(&self) -> Option<Instant> {
        let due = self.state.dirty.get()? + SAVE_DELAY;
        if Instant::now() < due {
            return Some(due);
        }
        self.queue();
        None
    }

    fn queue(&self) {
        self.state.dirty.set(None);
        match store() {
            Ok(store) => store.queue(self),
            Err(error) => eprintln!("Patina could not save settings: {error}"),
        }
    }

    /// Write pending changes and wait for the disk. For use before exiting.
    pub fn flush_now(&self) {
        if self.state.dirty.get().is_some() {
            self.queue();
        }
        flush();
    }

    /// Save right away and report the result (used by the Settings page).
    pub fn save_checked(&self) -> Result<(), String> {
        let result = store()?.write_now(self);
        // A failed save stays pending so that it is tried again.
        self.state.dirty.set(result.is_err().then(Instant::now));
        result
    }

    /// Force history.json to be rewritten by the next save. Changes are also
    /// noticed without this; it does not mark the settings as changed by itself.
    pub fn touch_history(&self) {
        self.state.history.set(true);
        self.save();
    }

    /// Record a finished navigation, honouring `record_history`.
    pub fn record_visit(&mut self, title: &str, url: &str) {
        if self.record_history && is_web_url(url) {
            push_history(&mut self.history, HistoryItem::new(title, url));
            self.save();
        }
    }

    /// Set the title of the latest visit to `url` (titles arrive after the navigation).
    pub fn update_history_title(&mut self, url: &str, title: &str) -> bool {
        let changed = update_history_title(&mut self.history, url, title);
        if changed {
            self.save();
        }
        changed
    }

    /// Add a download, dropping the oldest ones past `DOWNLOAD_LIMIT`.
    pub fn push_download(&mut self, item: DownloadItem) {
        self.downloads.push(item);
        keep_newest(&mut self.downloads, DOWNLOAD_LIMIT);
        self.save();
    }

    /// Remember which page a search led to; suggest.rs offers it next time.
    pub fn learn_redirect(&mut self, query: &str, url: &str) {
        let key = query.trim().to_lowercase();
        if key.is_empty() || key.len() > 48 || !is_web_url(url) {
            return;
        }
        if !self.search_redirects.contains_key(&key) && self.search_redirects.len() >= REDIRECT_LIMIT {
            let least_used = self.search_redirects.iter().min_by_key(|(_, r)| r.uses).map(|(k, _)| k.clone());
            if let Some(least_used) = least_used {
                self.search_redirects.remove(&least_used);
            }
        }
        let entry = self.search_redirects.entry(key).or_default();
        if entry.url == url {
            entry.uses = entry.uses.saturating_add(1);
        } else {
            *entry = SearchRedirect { url: url.into(), uses: 1 };
        }
        self.save();
    }

    /// The zoom for a host: its own if set, else the general one.
    pub fn zoom_for(&self, host: &str) -> f64 {
        self.site_zoom.get(host).copied().unwrap_or(self.zoom)
    }

    /// Everything in one readable JSON file, including history and wallpaper.
    /// Patina 1.x can import it too.
    pub fn export_backup(&self) -> String {
        serde_json::to_string_pretty(&self.to_value()).unwrap_or_default()
    }

    /// Read a file made by `export_backup` or by Patina 1.x. The result is not saved yet.
    pub fn import_backup(raw: &str) -> Result<Settings, String> {
        if raw.len() > 100_000_000 {
            return Err("This backup file is too large.".into());
        }
        let value: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
            .map_err(|_| "Could not read this backup file.".to_string())?;
        let Value::Object(map) = value else {
            return Err("This is not a Patina backup.".into());
        };
        // Written by every version, so any other JSON file is recognised as foreign.
        if !["theme", "homepage", "search_template"].iter().all(|key| map.contains_key(*key)) {
            return Err("This is not a Patina backup.".into());
        }
        let (mut settings, _) = Self::from_map(map);
        if !is_http_url(&settings.homepage) || !valid_search_template(&settings.search_template) {
            return Err("This backup has invalid browser settings.".into());
        }
        settings.normalize();
        settings.clean_exit = true;
        settings.touch_history();
        Ok(settings)
    }

    /// The JSON tree, with `last_session` filled in for Patina 1.x.
    fn to_value(&self) -> Value {
        let mut value = serde_json::to_value(self).unwrap_or_default();
        if let (Some(map), false) = (value.as_object_mut(), self.session.tabs.is_empty()) {
            let urls: Vec<&str> = self.session.tabs.iter().map(|tab| tab.url.as_str()).collect();
            map.insert("last_session".into(), serde_json::json!(urls));
        }
        value
    }

    /// The content of settings.json: everything except history and wallpaper.
    fn lean_json(&self) -> Result<Vec<u8>, String> {
        let _lean = LeanGuard::new();
        serde_json::to_vec(&self.to_value()).map_err(|error| error.to_string())
    }

    /// Read as much as possible: an unreadable value costs only itself, not the profile.
    /// Returns the names of fields that lost something.
    fn from_map(map: Map<String, Value>) -> (Self, Vec<String>) {
        let value = Value::Object(map);
        if let Ok(settings) = Self::deserialize(&value) {
            return (settings, vec![]);
        }
        let Value::Object(map) = value else { unreachable!() };
        let mut good = Map::new();
        let mut damaged = vec![];
        for (key, value) in map {
            let readable = |candidate: &Value| {
                let single = Value::Object(Map::from_iter([(key.clone(), candidate.clone())]));
                Self::deserialize(&single).is_ok()
            };
            if readable(&value) {
                good.insert(key, value);
                continue;
            }
            if let Some(repaired) = repair(value, &readable) {
                good.insert(key.clone(), repaired);
            }
            damaged.push(key);
        }
        (Self::deserialize(&Value::Object(good)).unwrap_or_default(), damaged)
    }

    /// Upgrade older layouts and put every value into a range the browser can rely on.
    /// Returns true if anything was upgraded.
    fn normalize(&mut self) -> bool {
        let upgraded = self.schema < SCHEMA;
        if upgraded {
            // Sleeping tabs did nothing in 1.x, so 300 was never a choice.
            if self.perf.suspend_after_secs == 300 {
                self.perf.suspend_after_secs = PerfSettings::default().suspend_after_secs;
            }
            // A higher number (newer Patina) is kept, so its upgrades do not run twice.
            self.schema = SCHEMA;
        }
        if self.session.tabs.is_empty() {
            self.session.tabs = self
                .last_session
                .iter()
                .map(|url| SavedTab { url: url.clone(), ..Default::default() })
                .collect();
        }
        self.last_session.clear();

        self.zoom = clamp_or(self.zoom, 0.5, 2.5, 1.0);
        self.site_zoom.retain(|host, zoom| !host.is_empty() && zoom.is_finite());
        self.site_zoom.values_mut().for_each(|zoom| *zoom = zoom.clamp(0.25, 5.0));
        if !valid_search_template(&self.search_template) {
            self.search_template = Settings::default().search_template;
            self.search_engine = Settings::default().search_engine;
        }
        self.search_engines.retain(|engine| {
            SearchEngine::new(&engine.name, &engine.keyword, &engine.template).is_ok()
        });
        self.bookmarks.retain(|bookmark| is_web_url(&bookmark.url) || bookmark.url.starts_with("patina://"));
        self.history.retain(|item| !item.url.is_empty());
        keep_newest(&mut self.history, HISTORY_LIMIT);
        keep_newest(&mut self.downloads, DOWNLOAD_LIMIT);
        for item in &mut self.downloads {
            // Transfers do not survive a restart; don't show them as active.
            if item.status == "Downloading" {
                item.status = "Interrupted".into();
            }
        }

        let mut seen = std::collections::BTreeSet::new();
        self.spaces.retain(|space| space.id != 0 && seen.insert(space.id));
        if self.spaces.is_empty() {
            self.spaces.push(Space::default());
        }
        for space in &mut self.spaces {
            fix(&mut space.color, valid_color, DEFAULT_COLOR);
            // Without a jar of its own the space would silently share logins.
            if space.isolated && space.store.is_none() {
                space.store = Some(random_store_id());
            }
        }
        let spaces: Vec<u64> = self.spaces.iter().map(|space| space.id).collect();
        self.session.normalize(&spaces);
        self.previous_session.normalize(&spaces);
        self.home.normalize();
        self.custom_themes.retain(crate::themes::CustomTheme::is_valid);
        if crate::themes::valid_id(&self.home.theme) && !self.custom_themes.iter().any(|theme| theme.id == self.home.theme) {
            self.home.theme = HomeSettings::default().theme;
        }
        upgraded
    }
}

impl Session {
    fn normalize(&mut self, spaces: &[u64]) {
        let active_url = self.tabs.get(self.active).map(|tab| tab.url.clone());
        self.tabs.retain(|tab| {
            !tab.url.is_empty() && tab.url != "about:blank" && !tab.url.to_ascii_lowercase().starts_with("javascript:")
        });
        if self.tabs.get(self.active).map(|tab| &tab.url) != active_url.as_ref() {
            self.active = self.tabs.iter().position(|tab| Some(&tab.url) == active_url.as_ref()).unwrap_or(0);
        }
        if !spaces.contains(&self.space) {
            self.space = spaces[0];
        }
        for group in &mut self.groups {
            fix(&mut group.color, valid_color, DEFAULT_COLOR);
            if !spaces.contains(&group.space) {
                group.space = spaces[0];
            }
        }
        for tab in &mut self.tabs {
            if !spaces.contains(&tab.space) {
                tab.space = spaces[0];
            }
            if !self.groups.iter().any(|group| Some(group.id) == tab.group && group.space == tab.space) {
                tab.group = None;
            }
        }
        self.groups.retain(|group| self.tabs.iter().any(|tab| tab.group == Some(group.id)));
    }
}

impl HomeSettings {
    /// These values end up in CSS and HTML, so anything unexpected goes back to its default.
    fn normalize(&mut self) {
        let default = HomeSettings::default();
        let one_of = |value: &mut String, allowed: &[&str], fallback: &str| {
            fix(value, |v| allowed.contains(&v), fallback)
        };
        fix(&mut self.theme, |v| crate::is_builtin_theme(v) || crate::themes::valid_id(v), &default.theme);
        one_of(&mut self.crosshair, &["off", "dot", "cross", "ring"], &default.crosshair);
        one_of(&mut self.ui_style, &["soft", "sharp", "pill", "minimal"], &default.ui_style);
        one_of(&mut self.tab_density, &["compact", "comfortable", "spacious"], &default.tab_density);
        one_of(&mut self.tab_style, &["solid", "glass", "clear"], &default.tab_style);
        one_of(&mut self.tab_layout, &["horizontal", "compact", "vertical"], &default.tab_layout);
        fix(&mut self.toolbar_accent, valid_color, &default.toolbar_accent);
        let word = |v: &str, extra: &[u8]| {
            !v.is_empty() && v.len() <= 100 && v.bytes().all(|b| b.is_ascii_alphanumeric() || extra.contains(&b))
        };
        fix(&mut self.app_icon, |v| word(v, b"_"), &default.app_icon);
        fix(&mut self.wallpaper, |v| word(v, b"-:"), &default.wallpaper);
        if !valid_wallpaper(&self.custom_wallpaper_url) {
            self.custom_wallpaper_url.clear();
        }
        self.toolbar_opacity = clamp_or(self.toolbar_opacity, 0.72, 1.0, default.toolbar_opacity);
        self.tab_icon_scale = clamp_or(self.tab_icon_scale, 0.75, 1.75, 1.0);
        self.toolbar_icon_scale = clamp_or(self.toolbar_icon_scale, 0.75, 1.5, 1.0);
        self.toolbar_scale = clamp_or(self.toolbar_scale, 0.8, 1.2, 1.0);
        if !self.extra.is_object() {
            self.extra = default.extra;
        }
    }
}

fn fix(value: &mut String, valid: impl Fn(&str) -> bool, fallback: &str) {
    if !valid(value) {
        *value = fallback.into();
    }
}
fn clamp_or(value: f64, low: f64, high: f64, fallback: f64) -> f64 {
    if value.is_finite() { value.clamp(low, high) } else { fallback }
}
fn valid_color(value: &str) -> bool {
    value.len() == 7 && value.starts_with('#') && value[1..].bytes().all(|b| b.is_ascii_hexdigit())
}
/// Empty, an http(s) image address, or an image data URL.
pub fn valid_wallpaper(value: &str) -> bool {
    if value.is_empty() {
        return true;
    }
    let Some(rest) = value.strip_prefix("data:image/") else { return is_http_url(value) };
    let Some((kind, data)) = rest.split_once(";base64,") else { return false };
    matches!(kind, "png" | "jpeg" | "webp" | "gif")
        && !data.is_empty()
        && data.len() <= 35_000_000
        && data.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
}
fn is_http_url(value: &str) -> bool {
    url::Url::parse(value).is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
}
/// Pages worth remembering: websites and local files.
fn is_web_url(value: &str) -> bool {
    url::Url::parse(value).is_ok_and(|url| matches!(url.scheme(), "http" | "https" | "file"))
}
pub fn valid_search_template(template: &str) -> bool {
    template.contains("{}") && is_http_url(&template.replace("{}", "patina"))
}

/// Identifier for the cookie jar of a new isolated space (a random version 4 UUID).
pub fn random_store_id() -> [u8; 16] {
    use std::hash::{BuildHasher, Hasher};
    let mut id = [0; 16];
    for half in id.chunks_mut(8) {
        // The standard library seeds this from the system's random source.
        let random = std::collections::hash_map::RandomState::new().build_hasher().finish();
        half.copy_from_slice(&random.to_ne_bytes());
    }
    id[6] = (id[6] & 0x0f) | 0x40;
    id[8] = (id[8] & 0x3f) | 0x80;
    id
}

/// Drop the parts of a value that `readable` rejects, down to single list entries.
fn repair(value: Value, readable: &dyn Fn(&Value) -> bool) -> Option<Value> {
    if readable(&value) {
        return Some(value);
    }
    let repaired = match value {
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .filter_map(|item| repair(item, &|v| readable(&Value::Array(vec![v.clone()]))))
                .collect(),
        ),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .filter_map(|(key, item)| {
                    let wrap = |v: &Value| Value::Object(Map::from_iter([(key.clone(), v.clone())]));
                    let item = repair(item, &|v| readable(&wrap(v)))?;
                    Some((key, item))
                })
                .collect(),
        ),
        _ => return None,
    };
    readable(&repaired).then_some(repaired)
}

/// Entries are pushed at the end, so the oldest are at the front.
fn keep_newest<T>(items: &mut Vec<T>, limit: usize) {
    let excess = items.len().saturating_sub(limit);
    items.drain(..excess);
}

/// Block until every queued settings write has reached the disk. Changes that are only
/// marked by `save` are not queued yet; use `Settings::flush_now` for those.
pub fn flush() {
    if let Ok(store) = store() {
        store.flush();
    }
}

/// Replace a file in one step, readable only by the user.
pub fn write_private(path: &std::path::Path, content: &[u8]) -> Result<(), String> {
    store::write_file(path, content)
}

/// Prepare the folder of a new profile: a theme, and optionally the settings, bookmarks and
/// extensions of another profile. What that one browsed, opened or signed in to is not copied.
pub fn seed(dir: &std::path::Path, from: Option<&std::path::Path>, theme: Option<&str>) -> Result<(), String> {
    let mut settings = from.map(Settings::peek).unwrap_or_default();
    settings.history.clear();
    settings.downloads.clear();
    settings.search_redirects.clear();
    settings.stores_to_remove.clear();
    settings.session = Session::default();
    settings.previous_session = Session::default();
    settings.clean_exit = true;
    for space in settings.spaces.iter_mut().filter(|space| space.isolated) {
        space.store = Some(random_store_id());
    }
    if let Some(theme) = theme {
        settings.theme = crate::theme_from(theme);
        settings.home.theme = crate::theme_key(settings.theme).into();
    }
    store::Store::new(dir.to_path_buf()).write_now(&settings)?;
    if let Some(scripts) = from.map(|from| from.join("extensions")).filter(|folder| folder.is_dir()) {
        let copy = || -> std::io::Result<()> {
            crate::extensions::copy_folder(&scripts, &dir.join("extensions"), &mut 0)
        };
        copy().map_err(|error| error.to_string())?;
    }
    if let Some(themes) = from.map(|from| from.join("themes")).filter(|folder| folder.is_dir()) {
        crate::extensions::copy_folder(&themes, &dir.join("themes"), &mut 0).map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// Delete every older copy (backups, unreadable files) and make a fresh backup, so that
/// data the user just cleared is really gone. If the change is not saved yet, the next save
/// replaces the backup once more.
pub fn purge_backups() {
    if let Ok(store) = store() {
        store.purge();
    }
}

/// Add a visit. Repeat visits to a page within a day are merged into one entry, which
/// moves to the end; reloads only refresh it. The oldest entries go past `HISTORY_LIMIT`.
pub fn push_history(history: &mut Vec<HistoryItem>, mut item: HistoryItem) {
    const RELOAD: u64 = 30 * 60;
    item.visits = item.visit_count();
    let last = history.len().wrapping_sub(1);
    let same_day = |old: &HistoryItem| old.ts.saturating_add(DAY) > item.ts;
    let earlier = history
        .iter()
        .enumerate()
        .rev()
        .take_while(|(_, old)| same_day(old))
        .find(|(_, old)| old.url == item.url)
        .map(|(index, _)| index);
    if let Some(index) = earlier {
        let old = history.remove(index);
        let reload = index == last && item.ts.saturating_sub(old.ts) < RELOAD;
        item.visits = old.visit_count().saturating_add(if reload { 0 } else { item.visits });
        item.ts = item.ts.max(old.ts);
        if item.title.is_empty() {
            item.title = old.title;
        }
    }
    history.push(item);
    keep_newest(history, HISTORY_LIMIT);
}

pub fn update_history_title(history: &mut [HistoryItem], url: &str, title: &str) -> bool {
    let title = title.trim();
    match history.iter_mut().rev().find(|item| item.url == url) {
        Some(item) if !title.is_empty() && item.title != title => {
            item.title = title.into();
            true
        }
        _ => false,
    }
}

/// Reading and writing the files of one profile folder.
mod store {
    use super::*;
    use std::collections::hash_map::DefaultHasher;
    use std::hash::Hasher;
    use std::io::{ErrorKind, Write};
    use std::path::Path;
    use std::sync::{Arc, Condvar, Mutex, MutexGuard};

    const SETTINGS: &str = "settings.json";
    const BACKUP: &str = "settings.json.bak";
    const V1_BACKUP: &str = "settings.json.v1.bak";
    const HISTORY: &str = "history.json";
    const WALLPAPER: &str = "wallpaper.dat";
    const BACKUP_EVERY: Duration = Duration::from_secs(600);

    /// New file contents. An empty wallpaper means "delete the file".
    #[derive(Default)]
    struct Files {
        settings: Option<Vec<u8>>,
        history: Option<Vec<u8>>,
        wallpaper: Option<Vec<u8>>,
        /// History entries were removed: they must not live on in a backup.
        scrub: bool,
    }
    impl Files {
        fn is_empty(&self) -> bool {
            self.settings.is_none() && self.history.is_none() && self.wallpaper.is_none()
        }
        /// Fill the gaps with older contents that never reached the disk.
        fn or(self, older: Files) -> Files {
            Files {
                settings: self.settings.or(older.settings),
                history: self.history.or(older.history),
                wallpaper: self.wallpaper.or(older.wallpaper),
                scrub: self.scrub || older.scrub,
            }
        }
    }

    /// What the newest queued or loaded contents look like, to skip needless writes.
    #[derive(Default)]
    struct Known {
        settings: Option<u64>,
        history: Option<u64>,
        history_len: usize,
        wallpaper: Option<u64>,
    }

    #[derive(Default)]
    struct State {
        pending: Files,
        requested: bool,
        writing: bool,
        worker: bool,
    }

    #[derive(Default)]
    struct Disk {
        /// Set when a damaged file could not be moved to safety: then nothing is written.
        blocked: Option<String>,
        last_backup: Option<Instant>,
        /// The user cleared data: the next save must replace the backup as well.
        scrub: bool,
        /// settings.json still has the 1.x layout.
        v1: bool,
    }

    struct Inner {
        dir: PathBuf,
        /// Held while writing. Lock order: disk, then state.
        disk: Mutex<Disk>,
        state: Mutex<State>,
        known: Mutex<Known>,
        wake: Condvar,
        idle: Condvar,
    }

    #[derive(Clone)]
    pub struct Store(Arc<Inner>);

    fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
        mutex.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn hash(bytes: &[u8]) -> u64 {
        let mut hasher = DefaultHasher::new();
        hasher.write(bytes);
        hasher.finish()
    }

    fn history_hash(history: &[HistoryItem]) -> u64 {
        let mut hasher = DefaultHasher::new();
        for item in history {
            hasher.write(item.url.as_bytes());
            hasher.write_u8(0xff);
            hasher.write(item.title.as_bytes());
            hasher.write_u8(0xff);
            hasher.write_u64(item.ts);
            hasher.write_u32(item.visits);
        }
        hasher.finish()
    }

    /// Samples the image instead of reading megabytes on every save. Two different
    /// images of the same length differ practically everywhere.
    fn wallpaper_hash(wallpaper: &str) -> u64 {
        const SAMPLE: usize = 64;
        let bytes = wallpaper.as_bytes();
        let mut hasher = DefaultHasher::new();
        hasher.write_usize(bytes.len());
        if bytes.len() <= 16 * 1024 {
            hasher.write(bytes);
        } else {
            for i in 0..128 {
                let start = (bytes.len() - SAMPLE) * i / 127;
                hasher.write(&bytes[start..start + SAMPLE]);
            }
        }
        hasher.finish()
    }

    impl Store {
        pub fn new(dir: PathBuf) -> Self {
            Self(Arc::new(Inner {
                dir,
                disk: Mutex::default(),
                state: Mutex::default(),
                known: Mutex::default(),
                wake: Condvar::new(),
                idle: Condvar::new(),
            }))
        }

        fn path(&self, name: &str) -> PathBuf {
            self.0.dir.join(name)
        }

        // ---- loading ----

        pub fn load(&self) -> Settings {
            let mut disk = lock(&self.0.disk);
            make_private(&self.0.dir);
            let mut found = None;
            for name in [SETTINGS, BACKUP, V1_BACKUP] {
                match read_object(&self.path(name)) {
                    Ok(Some(map)) => {
                        found = Some((name, map));
                        break;
                    }
                    Ok(None) => {}
                    Err(error) => {
                        eprintln!("Patina could not read {name}: {error}");
                        self.set_aside(name, &mut disk, false);
                    }
                }
            }
            let Some((name, map)) = found else {
                // No settings, but history or wallpaper may still be there.
                let mut settings = Settings::default();
                self.load_parts(&mut settings, &mut disk);
                settings.normalize();
                return settings;
            };
            let (mut settings, damaged) = Settings::from_map(map);
            if !damaged.is_empty() {
                eprintln!("Patina could not read these settings: {}", damaged.join(", "));
                self.set_aside(name, &mut disk, true);
            }
            if settings.schema > SCHEMA && name == SETTINGS {
                let copy = self.path(&format!("{SETTINGS}.v{}.bak", settings.schema));
                if !copy.exists() {
                    let _ = copy_file(&self.path(SETTINGS), &copy);
                }
            }
            disk.v1 = settings.schema < SCHEMA && name == SETTINGS;
            let inline = !settings.history.is_empty() || !settings.home.custom_wallpaper_url.is_empty();
            let (history, wallpaper) = self.load_parts(&mut settings, &mut disk);
            let upgraded = settings.normalize();
            if !damaged.is_empty() || name != SETTINGS {
                // The .bak may be the better copy, so do not replace it right away.
                disk.last_backup = Some(Instant::now());
            }

            let mut known = lock(&self.0.known);
            known.history_len = settings.history.len();
            // Unknown contents (none of these set) are written by the next save.
            known.history = history.filter(|h| *h == history_hash(&settings.history));
            known.wallpaper = wallpaper.filter(|h| *h == wallpaper_hash(&settings.home.custom_wallpaper_url));
            drop(known);
            if inline || upgraded || !damaged.is_empty() || name != SETTINGS {
                settings.save();
            }
            settings
        }

        /// Add history.json and wallpaper.dat to the settings. History inside settings.json
        /// comes from Patina 1.x (first upgrade, or an old version ran in between).
        /// Returns the hashes of what is on disk.
        fn load_parts(&self, settings: &mut Settings, disk: &mut Disk) -> (Option<u64>, Option<u64>) {
            let mut history_on_disk = None;
            match read_history(&self.path(HISTORY)) {
                Ok(Some((items, damaged))) => {
                    if damaged {
                        self.set_aside(HISTORY, disk, true);
                    } else {
                        history_on_disk = Some(history_hash(&items));
                    }
                    let inline = std::mem::replace(&mut settings.history, items);
                    merge_history(&mut settings.history, inline);
                }
                Ok(None) => {}
                Err(error) => {
                    eprintln!("Patina could not read {HISTORY}: {error}");
                    self.set_aside(HISTORY, disk, false);
                }
            }
            let mut wallpaper_on_disk = None;
            match std::fs::read_to_string(self.path(WALLPAPER)) {
                Ok(wallpaper) => {
                    wallpaper_on_disk = Some(wallpaper_hash(&wallpaper));
                    if settings.home.custom_wallpaper_url.is_empty() {
                        settings.home.custom_wallpaper_url = wallpaper;
                    }
                }
                Err(error) if error.kind() == ErrorKind::NotFound => {
                    if settings.home.custom_wallpaper_url.is_empty() {
                        wallpaper_on_disk = Some(wallpaper_hash(""));
                    }
                }
                Err(error) => {
                    eprintln!("Patina could not read {WALLPAPER}: {error}");
                    self.set_aside(WALLPAPER, disk, false);
                }
            }
            (history_on_disk, wallpaper_on_disk)
        }

        /// Keep an unreadable file under another name so no save can replace it.
        fn set_aside(&self, name: &str, disk: &mut Disk, copy: bool) {
            let from = self.path(name);
            let base = format!("{name}.corrupt-{}", now_secs());
            let to = (0..)
                .map(|n| self.path(&if n == 0 { base.clone() } else { format!("{base}-{n}") }))
                .find(|path| !path.exists())
                .expect("an unused name");
            let result = if copy { copy_file(&from, &to) } else { std::fs::rename(&from, &to) };
            if let Err(error) = result {
                disk.blocked = Some(format!(
                    "{name} is damaged and could not be moved aside ({error}), so nothing is saved"
                ));
            }
        }

        // ---- saving ----

        /// Collect what changed since the last save.
        fn snapshot(&self, settings: &Settings, always: bool) -> Result<Files, String> {
            let mut known = lock(&self.0.known);
            let mut files = Files::default();

            let history = history_hash(&settings.history);
            let forced = settings.state.history.replace(false);
            if known.history != Some(history) || forced {
                files.history = Some(serde_json::to_vec(&settings.history).map_err(|error| error.to_string())?);
                files.scrub = settings.history.len() < known.history_len;
                known.history = Some(history);
                known.history_len = settings.history.len();
            }
            let wallpaper = wallpaper_hash(&settings.home.custom_wallpaper_url);
            if known.wallpaper != Some(wallpaper) {
                files.wallpaper = Some(settings.home.custom_wallpaper_url.clone().into_bytes());
                known.wallpaper = Some(wallpaper);
            }
            let json = settings.lean_json()?;
            let signature = hash(&json);
            if known.settings != Some(signature) || always || files.scrub {
                files.settings = Some(json);
                known.settings = Some(signature);
            }
            Ok(files)
        }

        /// Hand the changes to the writer thread. The caller never waits for the disk.
        pub fn queue(&self, settings: &Settings) {
            let files = match self.snapshot(settings, false) {
                Ok(files) => files,
                Err(error) => {
                    eprintln!("Patina could not save settings: {error}");
                    return;
                }
            };
            if files.is_empty() {
                return;
            }
            let mut state = lock(&self.0.state);
            state.pending = files.or(std::mem::take(&mut state.pending));
            state.requested = true;
            if !state.worker {
                let store = self.clone();
                state.worker = std::thread::Builder::new()
                    .name("patina-settings-writer".into())
                    .spawn(move || store.work())
                    .is_ok();
            }
            let has_worker = state.worker;
            drop(state);
            if has_worker {
                self.0.wake.notify_one();
            } else if let Err(error) = self.write_pending(Files::default()) {
                eprintln!("Patina could not save settings: {error}");
            }
        }

        fn work(&self) {
            loop {
                let mut state = lock(&self.0.state);
                while !state.requested {
                    state = self.0.wake.wait(state).unwrap_or_else(|error| error.into_inner());
                }
                state.writing = true;
                drop(state);
                if let Err(error) = self.write_pending(Files::default()) {
                    eprintln!("Patina could not save settings: {error}");
                }
                lock(&self.0.state).writing = false;
                self.0.idle.notify_all();
            }
        }

        pub fn write_now(&self, settings: &Settings) -> Result<(), String> {
            let files = self.snapshot(settings, true)?;
            self.write_pending(files)
        }

        /// Write `newer` plus everything still queued. What fails stays queued for the next save.
        fn write_pending(&self, newer: Files) -> Result<(), String> {
            let mut disk = lock(&self.0.disk);
            let mut files = {
                let mut state = lock(&self.0.state);
                state.requested = false;
                newer.or(std::mem::take(&mut state.pending))
            };
            let result = self.write_files(&mut files, &mut disk);
            if result.is_err() {
                let mut state = lock(&self.0.state);
                state.pending = std::mem::take(&mut state.pending).or(files);
            }
            result
        }

        fn write_files(&self, files: &mut Files, disk: &mut Disk) -> Result<(), String> {
            if let Some(reason) = &disk.blocked {
                return Err(reason.clone());
            }
            if files.is_empty() {
                return Ok(());
            }
            std::fs::create_dir_all(&self.0.dir).map_err(|error| error.to_string())?;
            make_private(&self.0.dir);
            // settings.json comes last: until the other files are safely written, it may be
            // the only place that holds the history and wallpaper of Patina 1.x.
            if let Some(history) = &files.history {
                write_file(&self.path(HISTORY), history)?;
                files.history = None;
            }
            if let Some(wallpaper) = &files.wallpaper {
                let path = self.path(WALLPAPER);
                if wallpaper.is_empty() {
                    remove(&path)?;
                } else {
                    write_file(&path, wallpaper)?;
                }
                files.wallpaper = None;
            }
            if let Some(settings) = &files.settings {
                self.back_up(disk);
                write_file(&self.path(SETTINGS), settings)?;
                if files.scrub || disk.scrub {
                    remove(&self.path(V1_BACKUP))?;
                    write_file(&self.path(BACKUP), settings)?;
                    disk.scrub = false;
                }
                files.settings = None;
            }
            files.scrub = false;
            Ok(())
        }

        /// Keep the current settings.json before it is replaced: at the first save of a run
        /// and then every ten minutes, so a bad change can't push out the good copy at once.
        fn back_up(&self, disk: &mut Disk) {
            let current = self.path(SETTINGS);
            let backup = self.path(BACKUP);
            if std::mem::take(&mut disk.v1) {
                let _ = copy_file(&current, &self.path(V1_BACKUP));
                return;
            }
            let recent = disk.last_backup.is_some_and(|time| time.elapsed() < BACKUP_EVERY);
            if (!recent || !backup.exists()) && copy_file(&current, &backup).is_ok() {
                disk.last_backup = Some(Instant::now());
            }
        }

        pub fn flush(&self) {
            let mut state = lock(&self.0.state);
            if !state.worker {
                return;
            }
            // Give a write that failed earlier one more chance.
            if !state.pending.is_empty() {
                state.requested = true;
                self.0.wake.notify_one();
            }
            while state.requested || state.writing {
                state = self.0.idle.wait(state).unwrap_or_else(|error| error.into_inner());
            }
        }

        pub fn purge(&self) {
            self.flush();
            let mut disk = lock(&self.0.disk);
            disk.scrub = true;
            for entry in std::fs::read_dir(&self.0.dir).into_iter().flatten().flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let ours = [SETTINGS, HISTORY, WALLPAPER].iter().any(|file| name.starts_with(file));
                if ours && (name.contains(".corrupt-") || name.ends_with(".bak")) {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
            let _ = copy_file(&self.path(SETTINGS), &self.path(BACKUP));
        }
    }

    pub fn peek(dir: &Path) -> Settings {
        let map = [SETTINGS, BACKUP].iter().find_map(|name| read_object(&dir.join(name)).ok().flatten());
        let mut settings = map.map(|map| Settings::from_map(map).0).unwrap_or_default();
        if settings.home.custom_wallpaper_url.is_empty() {
            settings.home.custom_wallpaper_url = std::fs::read_to_string(dir.join(WALLPAPER)).unwrap_or_default();
        }
        settings.history.clear();
        settings.normalize();
        settings
    }

    /// `Ok(None)` when the file does not exist, `Err` when it is not a JSON object.
    fn read_object(path: &Path) -> Result<Option<Map<String, Value>>, String> {
        let Some(bytes) = read(path)? else { return Ok(None) };
        match serde_json::from_slice(strip_bom(&bytes)) {
            Ok(Value::Object(map)) => Ok(Some(map)),
            Ok(_) => Err("not a settings file".into()),
            Err(error) => Err(error.to_string()),
        }
    }

    /// The entries, and whether some of them were unreadable.
    fn read_history(path: &Path) -> Result<Option<(Vec<HistoryItem>, bool)>, String> {
        let Some(bytes) = read(path)? else { return Ok(None) };
        let bytes = strip_bom(&bytes);
        if let Ok(items) = serde_json::from_slice(bytes) {
            return Ok(Some((items, false)));
        }
        let value: Value = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
        let Value::Array(items) = value else { return Err("not a history file".into()) };
        let items = items.iter().filter_map(|item| HistoryItem::deserialize(item).ok()).collect();
        Ok(Some((items, true)))
    }

    fn read(path: &Path) -> Result<Option<Vec<u8>>, String> {
        match std::fs::read(path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.to_string()),
        }
    }

    fn strip_bom(bytes: &[u8]) -> &[u8] {
        bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)
    }

    /// Combine two visit logs in time order, without the entries both contain.
    fn merge_history(history: &mut Vec<HistoryItem>, other: Vec<HistoryItem>) {
        if other.is_empty() {
            return;
        }
        let present: std::collections::HashSet<(u64, String)> =
            history.iter().map(|item| (item.ts, item.url.clone())).collect();
        history.extend(other.into_iter().filter(|item| !present.contains(&(item.ts, item.url.clone()))));
        // Stable, so entries without a time keep their order.
        history.sort_by_key(|item| item.ts);
    }

    /// Replace a file so that a crash leaves either the old or the new content.
    pub fn write_file(path: &Path, content: &[u8]) -> Result<(), String> {
        let mut temp = path.as_os_str().to_owned();
        temp.push(".tmp");
        let temp = PathBuf::from(temp);
        let result = (|| {
            // A leftover file could have other permissions.
            let _ = std::fs::remove_file(&temp);
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            let mut file = options.open(&temp)?;
            file.write_all(content)?;
            file.sync_all()?;
            drop(file);
            std::fs::rename(&temp, path)
        })();
        result.map_err(|error: std::io::Error| {
            let _ = std::fs::remove_file(&temp);
            format!("{}: {error}", path.display())
        })
    }

    fn copy_file(from: &Path, to: &Path) -> std::io::Result<()> {
        let content = std::fs::read(from)?;
        write_file(to, &content).map_err(std::io::Error::other)
    }

    fn remove(path: &Path) -> Result<(), String> {
        match std::fs::remove_file(path) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(error.to_string()),
            _ => Ok(()),
        }
    }

    /// Only the user may look inside the folder.
    fn make_private(_dir: &Path) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Ok(metadata) = std::fs::metadata(_dir) {
                if metadata.permissions().mode() & 0o077 != 0 {
                    let _ = std::fs::set_permissions(_dir, std::fs::Permissions::from_mode(0o700));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::store::Store;
    use super::*;
    use std::fs;

    /// Written by Patina 1.10 itself (only line breaks were added).
    const V1_FILE: &str = r##"{"theme":"Ocean","startup":"RestoreSession","homepage":"https://start.example/",
"search_template":"https://search.brave.com/search?q={}","search_engine":"brave","custom_user_agent":null,
"discord_app_id":"1579201809514364930","rich_presence_enabled":false,"desktop_mode":true,
"adblock_enabled":true,"adblock_cosmetic":true,"adblock_youtube":true,"adblock_strict":false,
"adblock_allowlist":["news.example"],"zoom":1.1,"site_permissions":{"meet.example":{"camera":"Allow",
"microphone":"Ask","location":"Ask","notifications":"Block"}},"perf":{"suspend_after_secs":300,
"throttle_background":true,"cache_size_mb":256,"max_renderer_processes":4,"js_heap_limit_mb":512,
"low_memory_mode":true},"last_session":["https://a.example/","https://b.example/x?y=1"],
"bookmarks":[{"title":"Ä \"quoted\"","url":"https://b.example/"}],"history":[{"title":"First",
"url":"https://a.example/","ts":1765000000},{"title":"Second","url":"https://b.example/x","ts":1765000100}],
"downloads":[{"url":"https://b.example/f.zip","path":"/tmp/f.zip",
"status":"Complete"},{"url":"https://b.example/g.zip","path":"/tmp/g.zip","status":"Downloading"}],
"search_redirects":{"bee":{"url":"https://b.example/","uses":2}},"compact_chrome":false,
"minimal_chrome":false,"new_tab_opens_search":true,"keybinds_enabled":true,
"keybinds":{"new_tab":"Mod+Shift+O"},"search_opens_new_tab":true,"search_suggestions":true,
"suggestion_count":8,"record_history":true,"home":{"show_brand":true,"show_motto":true,"show_search":true,
"show_shortcuts":false,"wallpaper":"custom","custom_wallpaper_url":"data:image/jpeg;base64,QUJD",
"toolbar_scale":1.0,"chrome_bottom":false,"theme":"ocean","crosshair":"off","ui_style":"soft",
"app_icon":"patina_bare","toolbar_accent":"#b8d0aa","toolbar_opacity":0.96,"tab_density":"comfortable",
"tab_layout":"horizontal","tab_style":"solid","tab_icon_scale":1.0,"toolbar_icon_scale":1.0,
"extra":{"chrome":{"a":1}}}}"##;

    /// A profile folder of its own, so tests can run at the same time.
    struct Profile(PathBuf);
    impl Profile {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("patina-settings-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        /// A fresh store, as after starting Patina.
        fn open(&self) -> (Store, Settings) {
            let store = Store::new(self.0.clone());
            let settings = store.load();
            (store, settings)
        }
        fn write(&self, name: &str, content: impl AsRef<[u8]>) {
            fs::write(self.0.join(name), content).unwrap();
        }
        fn read(&self, name: &str) -> String {
            fs::read_to_string(self.0.join(name)).unwrap_or_else(|error| panic!("{name}: {error}"))
        }
        fn names(&self) -> Vec<String> {
            let mut names: Vec<String> =
                fs::read_dir(&self.0).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
            names.sort();
            names
        }
        fn corrupt(&self, name: &str) -> Vec<String> {
            let start = format!("{name}.corrupt-");
            self.names().into_iter().filter(|name| name.starts_with(&start)).collect()
        }
    }
    impl Drop for Profile {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn check_v1_content(settings: &Settings) {
        assert_eq!(settings.schema, SCHEMA);
        assert_eq!((settings.theme, settings.startup), (Theme::Ocean, Startup::RestoreSession));
        assert_eq!(settings.homepage, "https://start.example/");
        assert_eq!(settings.search_engine, "brave");
        assert_eq!(settings.zoom, 1.1);
        assert_eq!(settings.adblock_allowlist, ["news.example"]);
        assert_eq!(settings.site_permissions["meet.example"].camera, Permission::Allow);
        assert_eq!(settings.perf.suspend_after_secs, 1800);
        let tabs: Vec<_> = settings.session.tabs.iter().map(|tab| (tab.url.as_str(), tab.space)).collect();
        assert_eq!(tabs, [("https://a.example/", 1), ("https://b.example/x?y=1", 1)]);
        assert_eq!(settings.bookmarks[0].title, "Ä \"quoted\"");
        assert_eq!(settings.history.len(), 2);
        assert_eq!((settings.history[1].title.as_str(), settings.history[1].ts), ("Second", 1765000100));
        assert_eq!(settings.downloads[1].status, "Interrupted");
        assert_eq!(settings.search_redirects["bee"].uses, 2);
        assert_eq!(settings.keybinds["new_tab"], "Mod+Shift+O");
        assert_eq!(settings.home.wallpaper, "custom");
        assert_eq!(settings.home.custom_wallpaper_url, "data:image/jpeg;base64,QUJD");
        assert_eq!(settings.home.extra["chrome"]["a"], 1);
        assert_eq!(settings.spaces, [Space::default()]);
        assert!(settings.tab_sleep && settings.https_first && settings.clean_exit);
    }

    #[test]
    fn defaults_survive_json_round_trip() {
        let encoded = serde_json::to_string(&Settings::default()).expect("serialize defaults");
        let decoded: Settings = serde_json::from_str(&encoded).expect("deserialize defaults");
        assert_eq!(serde_json::to_string(&decoded).unwrap(), encoded);
        assert_eq!(decoded.schema, SCHEMA);
        assert_eq!(decoded.home.toolbar_scale, 1.0);
    }

    #[test]
    fn missing_fields_get_defaults() {
        let decoded: Settings = serde_json::from_str(r#"{"home":{"theme":"rose"},"perf":{},"bookmarks":[{"url":"u"}]}"#).unwrap();
        assert_eq!((decoded.home.theme.as_str(), decoded.home.wallpaper.as_str()), ("rose", "theme"));
        assert_eq!(decoded.bookmarks[0].url, "u");
        assert_eq!(decoded.schema, 1);
        assert!(decoded.adblock_enabled && decoded.history.is_empty());
    }

    #[test]
    fn upgrades_from_v1() {
        let profile = Profile::new("v1");
        profile.write("settings.json", V1_FILE);
        let (store, settings) = profile.open();
        check_v1_content(&settings);
        // Reading changes nothing on disk, but asks to be saved.
        assert_eq!(profile.names(), ["settings.json"]);
        assert!(settings.state.dirty.get().is_some());
        store.queue(&settings);
        store.flush();
        assert_eq!(profile.names(), ["history.json", "settings.json", "settings.json.v1.bak", "wallpaper.dat"]);
        assert_eq!(profile.read("settings.json.v1.bak"), V1_FILE);
        let json = profile.read("settings.json");
        assert!(!json.contains("\"history\"") && !json.contains("QUJD"));
        let (_, again) = profile.open();
        check_v1_content(&again);
        assert!(again.state.dirty.get().is_none());

        // The choice of 300 seconds is real from now on.
        let mut again = again;
        again.perf.suspend_after_secs = 300;
        store.write_now(&again).unwrap();
        assert_eq!(profile.open().1.perf.suspend_after_secs, 300);
    }

    #[test]
    fn history_of_an_old_version_in_between_is_merged() {
        let profile = Profile::new("downgrade");
        let (store, mut settings) = profile.open();
        settings.history = vec![
            HistoryItem { title: "Old".into(), url: "https://old.example/".into(), ts: 1764000000, visits: 4 },
            HistoryItem { title: "First".into(), url: "https://a.example/".into(), ts: 1765000000, visits: 1 },
            HistoryItem { title: "New".into(), url: "https://new.example/".into(), ts: 1766000000, visits: 1 },
        ];
        store.write_now(&settings).unwrap();
        profile.write("settings.json", V1_FILE);
        let (store, settings) = profile.open();
        let urls: Vec<_> = settings.history.iter().map(|item| item.url.as_str()).collect();
        assert_eq!(urls, ["https://old.example/", "https://a.example/", "https://b.example/x", "https://new.example/"]);
        assert_eq!(settings.history[0].visits, 4);
        store.queue(&settings);
        store.flush();
        assert_eq!(profile.open().1.history, settings.history);
    }

    #[test]
    fn damaged_file_is_kept_and_backup_used() {
        let profile = Profile::new("corrupt");
        let (store, mut settings) = profile.open();
        settings.homepage = "https://one.example/".into();
        push_history(&mut settings.history, HistoryItem::new("A", "https://a.example/"));
        store.write_now(&settings).unwrap();
        settings.homepage = "https://two.example/".into();
        store.write_now(&settings).unwrap();
        for damage in ["", "{\"theme\":\"Da", "[1,2]", "null", "\0\0\0\0"] {
            profile.write("settings.json", damage);
            let before = profile.corrupt("settings.json").len();
            let (store, settings) = profile.open();
            assert_eq!(settings.homepage, "https://one.example/", "{damage:?}");
            assert_eq!(settings.history.len(), 1);
            let corrupt = profile.corrupt("settings.json");
            assert_eq!(corrupt.len(), before + 1);
            assert!(corrupt.iter().any(|name| profile.read(name) == damage));
            // A second start before anything was saved works too.
            assert_eq!(profile.open().1.homepage, "https://one.example/");
            store.write_now(&settings).unwrap();
        }
        // Without a usable backup: defaults, and still nothing is lost.
        profile.write("settings.json", "{");
        profile.write("settings.json.bak", "x");
        let (_, settings) = profile.open();
        assert_eq!(settings.homepage, Settings::default().homepage);
        assert_eq!(settings.history.len(), 1);
        assert_eq!(profile.corrupt("settings.json.bak").len(), 1);
    }

    #[test]
    fn one_bad_value_costs_only_itself() {
        let profile = Profile::new("partial");
        let mut value: Value = serde_json::from_str(V1_FILE).unwrap();
        value["theme"] = "Holographic".into();
        value["zoom"] = "big".into();
        value["bookmarks"].as_array_mut().unwrap().push(serde_json::json!(42));
        value["history"][0]["ts"] = serde_json::json!(-5);
        value["perf"]["cache_size_mb"] = serde_json::json!("lots");
        value["perf"]["max_renderer_processes"] = serde_json::json!(9);
        value["site_permissions"]["bad.example"] = serde_json::json!({"camera": "Maybe", "location": "Block"});
        let raw = value.to_string();
        profile.write("settings.json", format!("\u{feff}{raw}"));
        let (_, settings) = profile.open();
        assert_eq!((settings.theme, settings.zoom), (Theme::Dark, 1.0));
        assert_eq!(settings.homepage, "https://start.example/");
        assert_eq!(settings.bookmarks.len(), 1);
        assert_eq!((settings.history.len(), settings.history[0].url.as_str()), (2, "https://a.example/"));
        assert_eq!((settings.perf.cache_size_mb, settings.perf.max_renderer_processes), (256, 9));
        assert_eq!(settings.site_permissions["bad.example"].location, Permission::Block);
        assert_eq!(settings.session.tabs.len(), 2);
        assert_eq!(profile.corrupt("settings.json").len(), 1);
    }

    #[test]
    fn fields_of_newer_versions_are_kept() {
        let profile = Profile::new("newer");
        profile.write("settings.json", r#"{"schema":9,"homepage":"https://h.example/","hologram":{"on":[1,2]}}"#);
        let (store, mut settings) = profile.open();
        settings.homepage = "https://changed.example/".into();
        store.write_now(&settings).unwrap();
        let value: Value = serde_json::from_str(&profile.read("settings.json")).unwrap();
        assert_eq!(value["schema"], 9);
        assert_eq!(value["hologram"]["on"][1], 2);
        assert_eq!(value["homepage"], "https://changed.example/");
        assert!(profile.read("settings.json.v9.bak").contains("h.example"));
    }

    #[test]
    fn damaged_history_is_set_aside() {
        let profile = Profile::new("history");
        let (store, mut settings) = profile.open();
        settings.homepage = "https://mine.example/".into();
        store.write_now(&settings).unwrap();
        profile.write("history.json", r#"[{"url":"https://a.example/","ts":1},{"url":3},{"url":"https://b.example/","ts":2}]"#);
        let (_, settings) = profile.open();
        assert_eq!((settings.history.len(), settings.homepage.as_str()), (2, "https://mine.example/"));
        profile.write("history.json", "[{\"url\":\"https://a.exam");
        assert!(profile.open().1.history.is_empty());
        assert_eq!(profile.corrupt("history.json").len(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn nothing_is_written_when_the_damaged_file_cannot_be_saved() {
        use std::os::unix::fs::PermissionsExt;
        let profile = Profile::new("readonly");
        profile.write("settings.json", "{broken");
        fs::set_permissions(&profile.0, fs::Permissions::from_mode(0o500)).unwrap();
        let (store, settings) = profile.open();
        fs::set_permissions(&profile.0, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(store.write_now(&settings).unwrap_err().contains("damaged"));
        store.queue(&settings);
        store.flush();
        assert_eq!(profile.read("settings.json"), "{broken");
    }

    #[test]
    fn only_changed_files_are_written() {
        let profile = Profile::new("changed");
        let (store, mut settings) = profile.open();
        settings.home.custom_wallpaper_url = format!("data:image/png;base64,{}", "A".repeat(50_000));
        settings.history.push(HistoryItem::new("A", "https://a.example/"));
        store.write_now(&settings).unwrap();
        let save = |settings: &Settings| {
            for name in ["settings.json", "history.json", "wallpaper.dat"] {
                let _ = fs::remove_file(profile.0.join(name));
            }
            store.queue(settings);
            store.flush();
            profile.names().into_iter().filter(|name| !name.ends_with(".bak")).collect::<Vec<_>>()
        };
        assert!(save(&settings).is_empty());
        settings.zoom = 1.3;
        assert_eq!(save(&settings), ["settings.json"]);
        assert!(update_history_title(&mut settings.history, "https://a.example/", "Better"));
        assert_eq!(save(&settings), ["history.json"]);
        settings.touch_history();
        assert_eq!(save(&settings), ["history.json"]);
        settings.home.custom_wallpaper_url.replace_range(30_000..30_100, &"B".repeat(100));
        settings.home.custom_wallpaper_url.push('B');
        assert_eq!(save(&settings), ["wallpaper.dat"]);
        settings.home.custom_wallpaper_url.clear();
        assert!(save(&settings).is_empty());
        // An older copy put back is a change, although it was saved before.
        let old = settings.clone();
        settings.zoom = 2.0;
        assert_eq!(save(&settings), ["settings.json"]);
        assert_eq!(save(&old), ["settings.json"]);
    }

    #[cfg(unix)]
    #[test]
    fn files_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let profile = Profile::new("private");
        profile.write("settings.json", V1_FILE);
        profile.write("settings.json.tmp", "left over");
        fs::set_permissions(&profile.0, fs::Permissions::from_mode(0o755)).unwrap();
        let (store, settings) = profile.open();
        store.write_now(&settings).unwrap();
        store.write_now(&settings).unwrap();
        assert_eq!(fs::metadata(&profile.0).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(profile.names().len(), 5);
        for name in profile.names() {
            let mode = fs::metadata(profile.0.join(&name)).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "{name}");
        }
    }

    #[test]
    fn removed_history_leaves_the_backups() {
        let profile = Profile::new("scrub");
        profile.write("settings.json", V1_FILE);
        let (store, mut settings) = profile.open();
        store.write_now(&settings).unwrap();
        settings.history.remove(0);
        store.write_now(&settings).unwrap();
        assert_eq!(profile.names(), ["history.json", "settings.json", "settings.json.bak", "wallpaper.dat"]);
        profile.write("settings.json.corrupt-1", V1_FILE);
        settings.history.clear();
        settings.session = Session::default();
        settings.search_redirects.clear();
        store.write_now(&settings).unwrap();
        store.purge();
        for name in profile.names() {
            assert!(!profile.read(&name).contains("b.example/x"), "{name}");
        }
        assert!(profile.corrupt("settings.json").is_empty());

        // Purging before the change is saved works too.
        settings.learn_redirect("secret", "https://secret.example/");
        store.write_now(&settings).unwrap();
        settings.search_redirects.clear();
        store.purge();
        store.queue(&settings);
        store.flush();
        for name in profile.names() {
            assert!(!profile.read(&name).contains("secret"), "{name}");
        }
    }

    #[test]
    fn failed_saves_are_repeated() {
        let profile = Profile::new("retry");
        let (store, mut settings) = profile.open();
        settings.history.push(HistoryItem::new("A", "https://a.example/"));
        // A folder in the way of the temporary file makes writing fail.
        fs::create_dir(profile.0.join("history.json.tmp")).unwrap();
        store.queue(&settings);
        store.flush();
        assert!(!profile.names().contains(&"settings.json".to_string()));
        fs::remove_dir(profile.0.join("history.json.tmp")).unwrap();
        store.flush();
        assert_eq!(profile.open().1.history.len(), 1);
    }

    #[test]
    fn queued_saves_coalesce_and_latest_wins() {
        let profile = Profile::new("queue");
        let (store, mut settings) = profile.open();
        let homepage = || profile.open().1.homepage;
        for i in 0..300 {
            settings.homepage = format!("https://example.com/{i}");
            store.queue(&settings);
        }
        store.flush();
        assert_eq!(homepage(), "https://example.com/299");
        settings.homepage = "https://queued.example".into();
        store.queue(&settings);
        settings.homepage = "https://sync.example".into();
        store.write_now(&settings).unwrap();
        store.flush();
        assert_eq!(homepage(), "https://sync.example");
        settings.homepage = "https://last.example".into();
        store.queue(&settings);
        store.flush();
        assert_eq!(homepage(), "https://last.example");
    }

    #[test]
    fn public_functions_save_after_a_delay() {
        let _alone = SHARED_FOLDER.lock().unwrap_or_else(|error| error.into_inner());
        let dir = config_dir().unwrap();
        assert!(dir.starts_with(std::env::temp_dir()));
        let _ = fs::remove_dir_all(&dir);
        let mut settings = Settings::load();
        assert_eq!(settings.flush_if_due(), None);
        settings.record_visit("A", "https://a.example/");
        let due = settings.flush_if_due().expect("a deadline");
        settings.save();
        assert_eq!(settings.flush_if_due(), Some(due));
        assert!(!dir.join("settings.json").exists());
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        assert_eq!(settings.flush_if_due(), None);
        flush();
        assert_eq!(Settings::load().history.len(), 1);
        settings.homepage = "https://exit.example".into();
        settings.save();
        settings.flush_now();
        assert_eq!(Settings::load().homepage, "https://exit.example");
        settings.save_checked().unwrap();
        purge_backups();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn backup_round_trip() {
        check_v1_content(&Settings::import_backup(V1_FILE).unwrap());
        let mut settings = Settings::import_backup(V1_FILE).unwrap();
        settings.spaces.push(Space { id: 2, name: "Work".into(), isolated: true, store: Some([7; 16]), ..Default::default() });
        settings.session.groups.push(TabGroup { id: 5, name: "G".into(), space: 2, ..Default::default() });
        settings.session.tabs[1] = SavedTab { url: "https://w.example/".into(), pinned: true, group: Some(5), space: 2, ..Default::default() };
        let raw = settings.export_backup();
        let value: Value = serde_json::from_str(&raw).unwrap();
        // What Patina 1.x needs.
        assert_eq!(value["last_session"][1], "https://w.example/");
        assert_eq!(value["history"].as_array().unwrap().len(), 2);
        assert!(value["home"]["custom_wallpaper_url"].is_string());
        let imported = Settings::import_backup(&raw).unwrap();
        assert_eq!(imported.export_backup(), raw);
        assert_eq!(imported.spaces, settings.spaces);
        assert_eq!(imported.session, settings.session);

        for bad in ["", "{}", "[]", "nonsense", r#"{"name":"package","version":"1"}"#] {
            assert!(Settings::import_backup(bad).is_err(), "{bad}");
        }
        for (key, bad) in [("homepage", "javascript:alert(1)"), ("search_template", "https://no.placeholder/")] {
            let mut value: Value = serde_json::from_str(V1_FILE).unwrap();
            value[key] = bad.into();
            assert!(Settings::import_backup(&value.to_string()).is_err());
        }
        let mut value: Value = serde_json::from_str(V1_FILE).unwrap();
        value["home"]["toolbar_accent"] = "red;}body{".into();
        value["home"]["custom_wallpaper_url"] = "javascript:alert(1)".into();
        value["bookmarks"][0]["url"] = "javascript:alert(1)".into();
        let imported = Settings::import_backup(&value.to_string()).unwrap();
        assert_eq!(imported.home.toolbar_accent, DEFAULT_COLOR);
        assert!(imported.home.custom_wallpaper_url.is_empty() && imported.bookmarks.is_empty());
    }

    #[test]
    fn sessions_are_made_consistent() {
        let tab = |url: &str, group, space| SavedTab { url: url.into(), group, space, ..Default::default() };
        let mut settings = Settings {
            spaces: vec![Space { id: 3, isolated: true, ..Default::default() }, Space { id: 3, ..Default::default() }],
            session: Session {
                tabs: vec![tab("", None, 3), tab("https://a.example/", Some(1), 3), tab("https://b.example/", Some(9), 8)],
                groups: vec![TabGroup { id: 1, color: "x".into(), space: 3, ..Default::default() }, TabGroup { id: 2, space: 3, ..Default::default() }],
                active: 2,
                space: 8,
            },
            ..Default::default()
        };
        settings.normalize();
        assert_eq!(settings.spaces.len(), 1);
        assert!(settings.spaces[0].store.is_some());
        let session = &settings.session;
        assert_eq!((session.active, session.space, session.tabs.len(), session.groups.len()), (1, 3, 2, 1));
        assert_eq!((session.tabs[0].group, session.tabs[1].group, session.tabs[1].space), (Some(1), None, 3));
        settings.spaces.clear();
        settings.normalize();
        assert_eq!(settings.spaces, [Space::default()]);
        assert_ne!(random_store_id(), random_store_id());
    }

    #[test]
    fn history_keeps_newest_and_merges_repeats() {
        let item = |url: &str, ts| HistoryItem { title: "t".into(), url: url.into(), ts, visits: 1 };
        let mut history = Vec::new();
        for i in 0..(HISTORY_LIMIT + 25) {
            push_history(&mut history, item(&format!("https://e.com/{i}"), 0));
        }
        assert_eq!(history.len(), HISTORY_LIMIT);
        assert_eq!(history.last().unwrap().url, format!("https://e.com/{}", HISTORY_LIMIT + 24));

        let mut history = Vec::new();
        push_history(&mut history, item("a", 1000));
        push_history(&mut history, HistoryItem { title: String::new(), ..item("a", 1010) });
        assert_eq!((history.len(), history[0].visits, history[0].ts, history[0].title.as_str()), (1, 1, 1010, "t"));
        push_history(&mut history, item("b", 2000));
        push_history(&mut history, item("a", 3000));
        assert_eq!(history.iter().map(|i| (i.url.as_str(), i.visits)).collect::<Vec<_>>(), [("b", 1), ("a", 2)]);
        // Another day gets its own entry, so the history page stays true.
        push_history(&mut history, item("a", 3000 + DAY));
        assert_eq!(history.len(), 3);
        assert!(!update_history_title(&mut history, "a", " "));
        assert!(update_history_title(&mut history, "a", "new"));
        assert_eq!((history[1].title.as_str(), history[2].title.as_str()), ("t", "new"));
    }

    #[test]
    fn downloads_and_redirects_keep_the_newest() {
        let mut settings = Settings::default();
        for i in 0..DOWNLOAD_LIMIT + 5 {
            settings.push_download(DownloadItem { path: i.to_string(), ..Default::default() });
        }
        assert_eq!(settings.downloads.len(), DOWNLOAD_LIMIT);
        assert_eq!(settings.downloads.last().unwrap().path, (DOWNLOAD_LIMIT + 4).to_string());
        for i in 0..REDIRECT_LIMIT + 5 {
            settings.learn_redirect(&format!(" Query {i}"), "https://r.example/");
        }
        assert_eq!(settings.search_redirects.len(), REDIRECT_LIMIT);
        assert!(settings.search_redirects.contains_key(&format!("query {}", REDIRECT_LIMIT + 4)));
        settings.learn_redirect("x", "javascript:alert(1)");
        assert!(!settings.search_redirects.contains_key("x"));
    }
}
