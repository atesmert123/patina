//! The browser itself: windows, tabs, groups, spaces and the state shown in the toolbar.
//! Messages from web views are handled in `ipc.rs`.
use crate::{
    layout::{self, Layout},
    extensions::{self, UserScript},
    native, omnibox, pages, profiles, webext,
    settings::{self, Bookmark, SavedTab, Session, Settings, Space, TabGroup},
    suggest,
    view::{self, host_of, internal_page, is_web, script_json, UserEvent, ViewConfig, ViewContext, ViewOptions, NEWTAB},
};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    error::Error,
    rc::Rc,
    sync::{Arc, RwLock},
    time::{Duration, Instant},
};
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalSize, PhysicalSize},
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy},
    window::{Fullscreen, Window, WindowId},
};
use wry::{PageLoadEvent, Rect, WebView, WebViewBuilder};

pub const CHROME: u64 = 0;
pub const DIVIDER: u64 = u64::MAX - 1;
pub const MENU: u64 = u64::MAX - 2;
pub const OVERLAY: u64 = u64::MAX - 3;
/// Toolbars of popped-out windows use this base plus the tab id.
pub const POPUP_CHROME: u64 = u64::MAX / 2;

const CLOSED_LIMIT: usize = 25;
const DOWNLOAD_LIMIT: usize = 200;
const SLEEP_SCAN: Duration = Duration::from_secs(60);
const GROUP_COLORS: &[&str] = &["#8ab4f8", "#f0a9ba", "#f3d27a", "#a4cc91", "#c7b6f2", "#ed9b65", "#77c6de", "#b3bac6"];

pub struct Tab {
    pub id: u64,
    pub title: String,
    pub url: String,
    /// Address of the document that is really on screen. `url` can be ahead of it while loading.
    pub committed: String,
    pub favicon: String,
    pub incognito: bool,
    pub space: u64,
    pub group: Option<u64>,
    pub pinned: bool,
    pub loading: bool,
    pub progress: f64,
    pub can_back: bool,
    pub can_forward: bool,
    pub audible: bool,
    pub muted: bool,
    /// Trackers and ads stopped on this page, by host.
    pub blocked: u32,
    pub zoom: f64,
    pub error: Option<PageError>,
    pub pending_search: Option<String>,
    /// `http` address to fall back to when an automatic HTTPS upgrade fails.
    pub upgraded_from: Option<String>,
    /// Address the browser asked for and that has not started yet.
    pub requested: Option<String>,
    pub opener: Option<u64>,
    /// The view was made by `window.open` and belongs to its opener's configuration.
    pub popup: bool,
    pub blocker_on: Option<bool>,
    /// Back/forward list and scroll position kept while the tab sleeps.
    pub saved_state: Option<Vec<u8>>,
    pub last_active: Instant,
    // Dropped before `view`: it observes it.
    pub hooks: Option<native::Attached>,
    /// `None` while the tab sleeps or was restored and not opened yet.
    pub view: Option<WebView>,
}

#[derive(Clone)]
pub struct PageError {
    pub tab: u64,
    pub url: String,
    /// Only the test channel shows it.
    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    pub code: i64,
    pub message: String,
    pub kind: pages::ErrorKind,
}

impl Tab {
    fn new(id: u64, url: String, incognito: bool, space: u64) -> Self {
        Self {
            id, title: String::new(), url, committed: String::new(), favicon: String::new(), incognito, space, group: None, pinned: false, loading: false, progress: 0.0,
            can_back: false, can_forward: false, audible: false, muted: false, blocked: 0, zoom: 0.0, error: None, pending_search: None,
            upgraded_from: None, requested: None, opener: None, popup: false, blocker_on: None, saved_state: None, last_active: Instant::now(), hooks: None, view: None,
        }
    }
    /// Give up the view and its web process. A view built later is an ordinary one.
    pub fn drop_view(&mut self) { self.hooks = None; self.view = None; self.popup = false; self.requested = None; self.loading = false; self.audible = false; }
    pub fn eval(&self, script: &str) { if let Some(view) = &self.view { let _ = view.evaluate_script(script); } }
    /// Only our own New Tab page. An empty `about:blank` belongs to the website that opened it.
    pub fn is_blank(&self) -> bool { self.url == NEWTAB || self.url.is_empty() }
    /// Temporary documents (about:, blob:) cannot be opened again.
    pub fn is_lasting(&self) -> bool { is_web(&self.url) || self.url.starts_with("file:") || internal_page(&self.url).is_some() }
    pub fn label(&self) -> String {
        if self.is_blank() { return "New Tab".into(); }
        if !self.title.trim().is_empty() { return self.title.clone(); }
        host_of(&self.url).map(|h| h.trim_start_matches("www.").to_string()).unwrap_or_else(|| self.url.clone())
    }
}

pub struct Popout { pub tab: Tab, pub chrome: WebView, pub window: Rc<Window>, pub size: LogicalSize<f64> }

pub struct LiveDownload { pub path: String, pub private: bool, pub received: u64, pub total: u64 }

pub struct ClosedTab { pub title: String, pub url: String, pub space: u64, pub group: Option<u64>, pub pinned: bool, pub state: Option<Vec<u8>> }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OverlayMode { Hidden, Suggest, Palette, Search }

pub struct Overlay {
    pub view: Option<WebView>,
    pub ready: bool,
    pub mode: OverlayMode,
    pub items: Vec<suggest::Item>,
    pub selected: usize,
    pub query: String,
    pub anchor: (f64, f64, f64, f64),
    pub height: f64,
}

pub struct Browser {
    pub proxy: EventLoopProxy<UserEvent>,
    pub settings: Settings,
    pub views: ViewContext,
    pub window: Option<Rc<Window>>,
    pub chrome: Option<WebView>,
    pub chrome_ready: bool,
    pub menu: Option<WebView>,
    pub menu_ready: bool,
    pub menu_open: bool,
    pub overlay: Overlay,
    pub divider: Option<WebView>,
    pub tabs: Vec<Tab>,
    pub groups: Vec<TabGroup>,
    pub active: u64,
    pub space: u64,
    /// Last tab used in each space.
    pub space_active: HashMap<u64, u64>,
    pub popouts: Vec<Popout>,
    /// Popped-out window with keyboard focus, if any.
    pub focused_popout: Option<u64>,
    pub closed: Vec<ClosedTab>,
    pub split: Option<(u64, u64)>,
    pub split_ratio: f64,
    pub split_dragging: bool,
    pub size: LogicalSize<f64>,
    pub revealed: bool,
    /// The keyboard is in the toolbar, so the minimal toolbar has to stay visible.
    pub toolbar_busy: bool,
    pub hide_toolbar_at: Option<Instant>,
    pub live_downloads: HashMap<u64, LiveDownload>,
    /// Announced by the system but not started yet: (number, address).
    pub coming_downloads: Vec<(u64, String)>,
    /// What went wrong, by the number in `patina://error/<number>`. Kept so that going back works.
    pub errors: HashMap<u64, PageError>,
    pub blockers: Vec<String>,
    pub http_only: HashSet<String>,
    pub user_scripts: Vec<UserScript>,
    /// Extensions that are still starting; the tabs wait for them.
    pub starting: HashSet<String>,
    pub restored: bool,
    #[cfg(debug_assertions)]
    pub ready_extensions: HashSet<String>,
    /// The last answer of `extension_buttons`, and the page it was for.
    pub extension_buttons: RefCell<Option<((u64, String), serde_json::Value)>>,
    pub settings_panel: Option<String>,
    pub last_external: Option<Instant>,
    pub external_refused: HashSet<u64>,
    /// Zoom chosen in private tabs, by host. Never saved.
    pub private_zoom: HashMap<String, f64>,
    pub last_find: String,
    pub startup_urls: Vec<String>,
    /// The list of profiles, as last read.
    pub profiles: profiles::Registry,
    dirty: Cell<bool>,
    sent: RefCell<HashMap<&'static str, String>>,
    next_sleep_scan: Instant,
    next_group: u64,
    failed: bool,
    #[cfg(unix)] presence: Option<Arc<std::sync::atomic::AtomicBool>>,
    #[cfg(unix)] presence_key: (String, bool),
}

/// One round of `encodeURIComponent` decoding ('+' stays a plus).
pub fn decode(text: &str) -> String {
    url::form_urlencoded::parse(format!("v={}", text.replace('+', "%2B")).as_bytes()).next().map(|(_, v)| v.into_owned()).unwrap_or_default()
}

pub fn encode(text: &str) -> String { url::form_urlencoded::byte_serialize(text.as_bytes()).collect::<String>().replace('+', "%20") }

/// A local toolbar-type view: our own HTML, and it may never leave it.
pub fn local_view(window: &Window, bounds: Rect, html: &str, id: u64, proxy: &EventLoopProxy<UserEvent>, ready: Option<UserEvent>) -> Result<WebView, wry::Error> {
    let (ipc, loaded) = (proxy.clone(), proxy.clone());
    let ready = RefCell::new(ready);
    let builder = WebViewBuilder::new().with_incognito(profiles::is_guest());
    // The toolbar loads website icons, so it belongs to the profile as well.
    #[cfg(target_os = "macos")]
    let builder = match profiles::active_store() { Some(store) => { use wry::WebViewBuilderExtDarwin; builder.with_data_store_identifier(store) } None => builder };
    builder
        .with_bounds(bounds)
        .with_visible(false)
        .with_focused(false)
        .with_transparent(true)
        .with_accept_first_mouse(true)
        .with_html(html)
        // Dropping a link or file on the toolbar must not replace it with that page.
        .with_navigation_handler(|url| url == "about:blank" || url.is_empty())
        .with_ipc_handler(move |request| { let _ = ipc.send_event(UserEvent::Ipc { view_id: id, origin: String::new(), message: request.into_body() }); })
        .with_on_page_load_handler(move |event, _| {
            if matches!(event, PageLoadEvent::Finished) { if let Some(event) = ready.borrow_mut().take() { let _ = loaded.send_event(event); } }
        })
        .build_as_child(window)
}

impl Browser {
    pub fn new(proxy: EventLoopProxy<UserEvent>, startup_urls: Vec<String>) -> Self {
        let settings = Settings::load();
        let views = ViewContext {
            proxy: proxy.clone(),
            next_id: Rc::new(Cell::new(1)),
            spawned: Default::default(),
            rules: Arc::new(RwLock::new(settings.site_permissions.clone())),
            config: Rc::new(RefCell::new(ViewConfig::new(&settings))),
        };
        Self {
            proxy, views, window: None, chrome: None, chrome_ready: false, menu: None, menu_ready: false, menu_open: false,
            overlay: Overlay { view: None, ready: false, mode: OverlayMode::Hidden, items: Vec::new(), selected: 0, query: String::new(), anchor: (0.0, 40.0, 600.0, 30.0), height: 0.0 },
            divider: None, tabs: Vec::new(), groups: Vec::new(), active: 0, space: settings.spaces.first().map_or(1, |s| s.id), space_active: HashMap::new(),
            popouts: Vec::new(), focused_popout: None, closed: Vec::new(), split: None, split_ratio: 0.5, split_dragging: false,
            size: LogicalSize::new(1200.0, 800.0), revealed: false, toolbar_busy: false, hide_toolbar_at: None, live_downloads: HashMap::new(), coming_downloads: Vec::new(), errors: HashMap::new(),
            blockers: Vec::new(), http_only: HashSet::new(), user_scripts: extensions::user_scripts(), starting: HashSet::new(), #[cfg(debug_assertions)] ready_extensions: HashSet::new(), restored: false, extension_buttons: RefCell::default(), settings_panel: None, last_external: None, external_refused: HashSet::new(), private_zoom: HashMap::new(), last_find: String::new(),
            startup_urls, profiles: profiles::Registry::load(), dirty: Cell::new(true), sent: Default::default(), next_sleep_scan: Instant::now() + SLEEP_SCAN, next_group: 1, failed: false,
            #[cfg(unix)] presence: None, #[cfg(unix)] presence_key: (String::new(), false),
            settings,
        }
    }

    fn initialize(&mut self, event_loop: &ActiveEventLoop) -> Result<(), Box<dyn Error>> {
        if self.window.is_some() { return Ok(()); }
        self.update_presence();
        let window = Rc::new(event_loop.create_window(window_attributes(&self.window_title(), &self.settings.home.app_icon, LogicalSize::new(1200.0, 800.0), LogicalSize::new(480.0, 360.0)))?);
        self.size = window.inner_size().to_logical(window.scale_factor());
        native::set_app_icon(&self.settings.home.app_icon);
        let chrome = local_view(&window, self.layout().toolbar(self.size), &include_str!("ui/chrome.html").replace("__LUCIDE__", include_str!("ui/lucide.js")), CHROME, &self.proxy, Some(UserEvent::ChromeReady))?;
        let _ = chrome.set_visible(!self.layout().hidden);
        self.chrome = Some(chrome);
        self.window = Some(window);
        self.load_blockers(false);
        self.remove_stores();
        if !self.start_extensions() { self.restored = true; self.restore_tabs(); }
        // From here on an unexpected exit is recognisable at the next start.
        self.settings.clean_exit = false;
        self.settings.save();
        Ok(())
    }

    /// The Dock and Mission Control show it, so it tells profiles apart.
    fn window_title(&self) -> String {
        if self.profiles.profiles.len() < 2 && !profiles::is_guest() { return "Patina".into(); }
        format!("{} – Patina", profiles::current(&self.profiles).name)
    }

    pub fn set_profiles(&mut self, registry: profiles::Registry) {
        if registry == self.profiles { return; }
        self.profiles = registry;
        if let Some(window) = &self.window { window.set_title(&self.window_title()); }
        self.push_menu();
        self.sync_settings();
        self.mark();
    }

    /// Another copy of Patina may have changed the list.
    fn reload_profiles(&mut self) {
        let mut registry = profiles::Registry::load();
        if !profiles::is_guest() && registry.last != profiles::active_id() {
            registry = profiles::Registry::update(|r| r.last = profiles::active_id().into()).unwrap_or(registry);
        }
        self.set_profiles(registry);
    }

    /// Rebuild tabs from the last session. Only the visible one gets a web view.
    pub fn restore_tabs(&mut self) {
        let last = std::mem::take(&mut self.settings.session);
        let crashed = !self.settings.clean_exit && !last.tabs.is_empty();
        if !last.tabs.is_empty() { self.settings.previous_session = last.clone(); }
        let pinned_only = self.settings.startup != settings::Startup::RestoreSession && !crashed;
        self.restore(&last, pinned_only);
        let mut target = if pinned_only { None } else { self.tab_in_space(self.space, last.active) };
        let urls = std::mem::take(&mut self.startup_urls);
        if !urls.is_empty() {
            for url in urls { target = Some(self.add_tab(&url, false, None)); }
        } else if target.is_none() {
            let url = if self.settings.startup == settings::Startup::Homepage { self.settings.homepage.clone() } else { NEWTAB.to_string() };
            target = Some(self.add_tab(&url, false, None));
        }
        if let Some(id) = target { self.activate(id); }
    }

    fn tab_in_space(&self, space: u64, index: usize) -> Option<u64> {
        self.tabs.get(index).filter(|t| t.space == space).or_else(|| self.tabs.iter().rfind(|t| t.space == space)).map(|t| t.id)
    }

    /// Add the tabs of a saved session, asleep.
    pub fn restore(&mut self, session: &Session, pinned_only: bool) {
        let known: HashSet<u64> = self.settings.spaces.iter().map(|s| s.id).collect();
        let home = self.settings.spaces.first().map_or(1, |s| s.id);
        // Group ids are only unique within a session, so renumber them.
        let mut groups = HashMap::new();
        if !pinned_only {
            for group in &session.groups {
                let id = self.next_group;
                self.next_group += 1;
                groups.insert(group.id, id);
                self.groups.push(TabGroup { id, space: if known.contains(&group.space) { group.space } else { home }, ..group.clone() });
            }
            if known.contains(&session.space) { self.space = session.space; }
        }
        for saved in session.tabs.iter().filter(|t| t.pinned || !pinned_only) {
            // Pinned tabs come back at every start, so they may be open already.
            if saved.pinned && self.tabs.iter().any(|t| t.pinned && t.url == saved.url && t.space == saved.space) { continue; }
            let mut tab = Tab::new(self.views.new_id(), saved.url.clone(), false, if known.contains(&saved.space) { saved.space } else { home });
            tab.title = saved.title.clone();
            tab.pinned = saved.pinned;
            tab.group = saved.group.and_then(|g| groups.get(&g).copied());
            self.tabs.push(tab);
        }
        self.tidy_groups();
        self.mark();
    }

    // ----- lookup -------------------------------------------------------------------------

    pub fn layout(&self) -> Layout { Layout::new(&self.settings, self.revealed) }
    pub fn tab(&self, id: u64) -> Option<&Tab> { self.tabs.iter().find(|t| t.id == id).or_else(|| self.popouts.iter().map(|p| &p.tab).find(|t| t.id == id)) }
    pub fn tab_mut(&mut self, id: u64) -> Option<&mut Tab> {
        if let Some(i) = self.tabs.iter().position(|t| t.id == id) { return self.tabs.get_mut(i); }
        self.popouts.iter_mut().map(|p| &mut p.tab).find(|t| t.id == id)
    }
    pub fn all_tabs(&self) -> impl Iterator<Item = &Tab> { self.tabs.iter().chain(self.popouts.iter().map(|p| &p.tab)) }
    /// The tab commands apply to: the focused popped-out window's, else the active one.
    pub fn target(&self) -> u64 { self.focused_popout.filter(|id| self.popouts.iter().any(|p| p.tab.id == *id)).unwrap_or(self.active) }
    pub fn in_space(&self) -> impl Iterator<Item = &Tab> { let space = self.space; self.tabs.iter().filter(move |t| t.space == space) }
    pub fn space_info(&self, id: u64) -> Option<&Space> { self.settings.spaces.iter().find(|s| s.id == id) }
    fn is_shown(&self, id: u64) -> bool {
        self.popouts.iter().any(|p| p.tab.id == id) || match self.split { Some((a, b)) => id == a || id == b, None => id == self.active }
    }

    /// The toolbar will be refreshed once this batch of events is handled.
    pub fn mark(&self) { self.dirty.set(true); }

    // ----- views --------------------------------------------------------------------------

    pub fn refresh_view_config(&self) {
        let config = ViewConfig::new(&self.settings);
        let (scripts, agent) = { let old = self.views.config.borrow(); (old.scripts != config.scripts, old.user_agent != config.user_agent) };
        // Open tabs use the new scripts from their next page on, or after a reload.
        for view in self.all_tabs().filter(|_| scripts || agent).filter_map(|t| t.view.as_ref()) {
            if scripts { native::set_scripts(view, &config.scripts); }
            if agent { native::set_user_agent(view, config.user_agent.as_deref()); }
        }
        *self.views.config.borrow_mut() = config;
        if let Ok(mut rules) = self.views.rules.write() { *rules = self.settings.site_permissions.clone(); }
    }

    /// Make sure a tab has a live view, waking it if it was asleep.
    pub fn ensure_view(&mut self, id: u64) {
        if self.tab(id).is_none_or(|t| t.view.is_some()) || !self.build_view(id) { return; }
        let state = self.tab_mut(id).and_then(|t| t.saved_state.take());
        let restored = match (&state, self.tab(id).and_then(|t| t.view.as_ref())) { (Some(state), Some(view)) => native::restore_state(view, state), _ => false };
        if restored {
            if let Some(tab) = self.tab_mut(id) { tab.loading = true; tab.progress = 0.05; }
            self.mark();
        } else if let Some(url) = self.tab(id).map(|t| t.url.clone()) { self.load(id, &url); }
    }

    /// Create an empty view for a tab, in the window the tab is in.
    fn build_view(&mut self, id: u64) -> bool {
        let popout = self.popouts.iter().find(|p| p.tab.id == id).map(|p| (p.window.clone(), layout::popup_page(p.size, layout::has_frame(&self.settings))));
        let Some((window, bounds)) = popout.or_else(|| Some((self.window.clone()?, self.layout().page(self.size)))) else { return false; };
        let Some(tab) = self.tab(id) else { return false; };
        let store = self.space_info(tab.space).filter(|s| s.isolated).and_then(|s| s.store).or_else(profiles::active_store);
        match self.views.build(&window, id, &ViewOptions { incognito: tab.incognito, store, bounds, page: tab.url.clone() }) {
            Ok(view) => {
                if self.popouts.iter().any(|p| p.tab.id == id) { let _ = view.set_visible(true); }
                if let Some(tab) = self.tab_mut(id) { tab.committed.clear(); tab.requested = None; }
                self.adopt_view(id, view);
                true
            }
            Err(error) => {
                eprintln!("Patina could not create a page view: {error}");
                self.toast("This tab could not be opened. Close some tabs and try again.");
                false
            }
        }
    }

    fn adopt_view(&mut self, id: u64, view: WebView) {
        let hooks = native::attach_tab(&view, id, &self.proxy);
        if let Some(tab) = self.tab_mut(id) {
            tab.view = Some(view);
            tab.hooks = hooks;
            tab.blocker_on = None;
            tab.zoom = 0.0;
            if tab.muted { if let Some(view) = &tab.view { native::set_muted(view, true); } }
        }
        self.apply_blocker(id);
        self.apply_zoom(id);
    }

    /// Navigate a tab. All navigation the browser starts goes through here.
    pub fn load(&mut self, id: u64, url: &str) {
        let https_first = self.settings.https_first;
        self.external_refused.remove(&id);
        let mut target = url.to_string();
        let mut upgraded = None;
        if https_first && target.starts_with("http://") {
            let host = host_of(&target).unwrap_or_default();
            if !is_local_host(&host) && !self.http_only.contains(&host) && url::Url::parse(&target).is_ok_and(|u| u.port().is_none()) {
                upgraded = Some(target.clone());
                target = target.replacen("http://", "https://", 1);
            }
        }
        // A pop-up shares its opener's configuration, which cannot serve built-in pages.
        // And WebKit never answers a second request for a built-in page while the first is loading.
        let rebuild = internal_page(&target).is_some() && self.tab(id).is_some_and(|t| t.popup || t.requested.as_deref().is_some_and(|r| internal_page(r).is_some()));
        // Neither can a view for websites show the pages of an extension, or the other way round.
        let rebuild = rebuild || self.tab(id).is_some_and(|t| t.view.is_some() && webext::is_extension_page(&target) != webext::is_extension_page(&t.url));
        let Some(tab) = self.tab_mut(id) else { return; };
        if rebuild { tab.drop_view(); }
        tab.url = target.clone();
        tab.error = None;
        tab.loading = true;
        tab.progress = 0.05;
        tab.upgraded_from = upgraded;
        tab.saved_state = None;
        if internal_page(&target).is_some() { tab.favicon.clear(); }
        if tab.view.is_none() { tab.requested = None; return self.ensure_view(id); }
        tab.requested = Some(target.clone());
        self.apply_blocker(id);
        self.apply_zoom(id);
        if let Some(view) = self.tab(id).and_then(|t| t.view.as_ref()) {
            if let Err(error) = view.load_url(&target) { eprintln!("Patina could not load a page: {error}"); }
        }
        self.mark();
    }

    /// Put every view where it belongs, and show only what should be visible.
    pub fn place_views(&mut self) {
        let layout = self.layout();
        let page = layout.page(self.size);
        if let Some((a, b)) = self.split { if self.tab(a).is_none() || self.tab(b).is_none() { self.split = None; } }
        let shown: Vec<(u64, Rect)> = match self.split {
            Some((a, b)) => { let (left, _, right) = layout::split(&page, self.split_ratio); vec![(a, left), (b, right)] }
            None => vec![(self.active, page)],
        };
        for (id, _) in &shown { self.ensure_view(*id); }
        let (radius, dark) = (if layout.hidden { 0.0 } else { layout::frame_radius(&self.settings) }, pages::palette(&self.settings).dark);
        for (id, bounds) in &shown {
            if let Some(view) = self.tab(*id).and_then(|t| t.view.as_ref()) { native::round_corners(view, radius, dark); let _ = view.set_bounds(*bounds); let _ = view.set_visible(true); }
        }
        // Hide the others only after the new page is showing, so switching never flashes the window background.
        for tab in &self.tabs {
            if !shown.iter().any(|(id, _)| *id == tab.id) { if let Some(view) = &tab.view { let _ = view.set_visible(false); } }
        }
        if self.split.is_some() { self.ensure_divider(); }
        if let Some(divider) = &self.divider {
            if self.split.is_some() {
                let _ = divider.set_bounds(layout::split(&page, self.split_ratio).1);
                native::raise(divider);
            }
            let _ = divider.set_visible(self.split.is_some());
        }
        if self.menu_open { if let Some(menu) = &self.menu { let _ = menu.set_bounds(page); native::raise(menu); } }
        self.place_overlay();
    }

    fn ensure_divider(&mut self) {
        if self.divider.is_some() { return; }
        let Some(window) = &self.window else { return; };
        self.divider = local_view(window, layout::rect(0.0, 0.0, 1.0, 1.0), include_str!("ui/divider.html"), DIVIDER, &self.proxy, Some(UserEvent::PopupChromeReady)).ok();
    }

    pub fn resize(&mut self, physical: PhysicalSize<u32>) {
        let Some(window) = &self.window else { return; };
        self.size = physical.to_logical(window.scale_factor());
        self.relayout();
    }

    pub fn relayout(&mut self) {
        if !self.settings.minimal_chrome { self.revealed = false; self.hide_toolbar_at = None; }
        let layout = self.layout();
        if let Some(chrome) = &self.chrome {
            let _ = chrome.set_bounds(layout.toolbar(self.size));
            let _ = chrome.set_visible(!layout.hidden);
        }
        self.place_views();
        self.mark();
    }

    pub fn reveal_toolbar(&mut self, reveal: bool) {
        if !self.settings.minimal_chrome || (!reveal && self.toolbar_busy) { return; }
        if reveal {
            self.hide_toolbar_at = None;
            if !self.revealed { self.revealed = true; self.relayout(); }
        } else if self.revealed && self.hide_toolbar_at.is_none() {
            self.hide_toolbar_at = Some(Instant::now() + Duration::from_millis(260));
        }
        self.mark();
    }

    // ----- tabs ---------------------------------------------------------------------------

    /// Create a tab without showing it. It loads when it is first shown (or by `preload`).
    pub fn add_tab(&mut self, url: &str, incognito: bool, opener: Option<u64>) -> u64 {
        let mut tab = Tab::new(self.views.new_id(), url.to_string(), incognito, self.space);
        let id = tab.id;
        tab.opener = opener;
        // Also for pop-out windows, whose space can differ from the one on screen.
        if let Some(space) = opener.and_then(|o| self.tab(o)).map(|t| t.space) { tab.space = space; }
        let mut index = self.tabs.len();
        if let Some(from) = opener.and_then(|o| self.tabs.iter().position(|t| t.id == o)) {
            tab.group = if self.tabs[from].pinned { None } else { self.tabs[from].group };
            // After the opener and the tabs it already opened, so links keep their order.
            index = from + 1;
            while index < self.tabs.len() && (self.tabs[index].opener == opener || self.tabs[index].pinned) { index += 1; }
        }
        self.tabs.insert(index, tab);
        self.mark();
        id
    }

    pub fn open_tab(&mut self, url: &str, incognito: bool) -> u64 {
        let id = self.add_tab(url, incognito, None);
        self.activate(id);
        id
    }

    /// Open a link from page `from`, next to it and with the same privacy.
    pub fn open_from(&mut self, from: u64, url: &str, background: bool) {
        // Pages may open web addresses, never files or built-in pages.
        if !is_web(url) && !url.starts_with("about:blank") && !url.starts_with("blob:") { return; }
        let incognito = self.tab(from).is_some_and(|t| t.incognito);
        let id = self.add_tab(url, incognito, Some(from));
        if background { self.ensure_view(id); } else { self.activate(id); self.focus_main(); }
        self.save_session();
    }

    pub fn activate(&mut self, id: u64) {
        let Some(tab) = self.tabs.iter().find(|t| t.id == id) else { return; };
        let (space, previous) = (tab.space, self.active);
        if let Some((a, b)) = self.split { if id != a && id != b { self.split = None; self.split_dragging = false; } }
        if previous != id { self.clear_find(previous); }
        self.active = id;
        self.space = space;
        self.space_active.insert(space, id);
        if let Some(group) = self.tab(id).and_then(|t| t.group) { if let Some(g) = self.groups.iter_mut().find(|g| g.id == group) { g.collapsed = false; } }
        if let Some(tab) = self.tab_mut(previous) { tab.last_active = Instant::now(); }
        if let Some(tab) = self.tab_mut(id) { tab.last_active = Instant::now(); }
        self.hide_overlay();
        self.place_views();
        self.focus_page();
        self.save_session();
        self.mark();
    }

    pub fn focus_page(&mut self) {
        if self.overlay.mode != OverlayMode::Hidden || self.menu_open { return; }
        if let Some(tab) = self.tab(self.target()) {
            // A new tab starts with the cursor in the address bar only if its own search box is hidden.
            if tab.is_blank() && !self.settings.home.show_search { self.focus_address(); return; }
            if let Some(view) = &tab.view { let _ = view.focus(); }
        }
    }

    pub fn focus_main(&self) { if let Some(window) = &self.window { window.set_minimized(false); window.focus_window(); } }

    pub fn focus_address(&mut self) {
        if let Some(popout) = self.popouts.iter().find(|p| p.tab.id == self.target()) {
            let _ = popout.chrome.focus();
            let _ = popout.chrome.evaluate_script("document.getElementById('address').focus();document.getElementById('address').select()");
            return;
        }
        self.toolbar_busy = true;
        self.reveal_toolbar(true);
        if let Some(chrome) = &self.chrome { let _ = chrome.focus(); let _ = chrome.evaluate_script("patina.focusAddress()"); }
    }

    pub fn close_tab(&mut self, id: u64) {
        if self.popouts.iter().any(|p| p.tab.id == id) { return self.close_popout(id); }
        let Some(index) = self.tabs.iter().position(|t| t.id == id) else { return; };
        let next = self.neighbour(index);
        let tab = self.tabs.remove(index);
        self.space_active.retain(|_, active| *active != id);
        self.remember_closed(tab);
        self.tidy_groups();
        if self.split.is_some_and(|(a, b)| a == id || b == id) {
            let (a, b) = self.split.take().unwrap_or_default();
            self.split_dragging = false;
            if self.active == id { self.activate(if a == id { b } else { a }); }
        } else if self.active == id {
            match next { Some(next) => self.activate(next), None => { self.open_tab(NEWTAB, false); } }
        }
        self.place_views();
        self.save_session();
        self.mark();
    }

    /// Which tab to show after closing the one at `index`: its opener if they are adjacent, else the
    /// next one, else the previous, skipping other spaces.
    fn neighbour(&self, index: usize) -> Option<u64> {
        let tab = &self.tabs[index];
        let after = self.tabs[index + 1..].iter().find(|t| t.space == tab.space);
        let before = self.tabs[..index].iter().rfind(|t| t.space == tab.space);
        if let (Some(opener), Some(before)) = (tab.opener, before) {
            if before.id == opener && !after.is_some_and(|t| t.opener == Some(opener)) { return Some(opener); }
        }
        after.or(before).map(|t| t.id)
    }

    fn remember_closed(&mut self, tab: Tab) {
        self.errors.retain(|_, error| error.tab != tab.id);
        self.external_refused.remove(&tab.id);
        if !self.all_tabs().any(|t| t.incognito) { view::forget_private_jar(); self.private_zoom.clear(); }
        if tab.incognito || tab.is_blank() || !tab.is_lasting() { return; }
        // The state of an error page is useless: reopening should try the address again.
        let state = if tab.error.is_some() { None } else { tab.view.as_ref().and_then(native::session_state).or(tab.saved_state.clone()) };
        self.closed.push(ClosedTab { title: tab.label(), url: tab.url.clone(), space: tab.space, group: tab.group, pinned: tab.pinned, state });
        if self.closed.len() > CLOSED_LIMIT { self.closed.remove(0); }
    }

    pub fn reopen_closed(&mut self, index: Option<usize>) {
        let index = index.or(self.closed.len().checked_sub(1));
        let Some(closed) = index.filter(|i| *i < self.closed.len()).map(|i| self.closed.remove(i)) else { return; };
        if self.space_info(closed.space).is_some() { self.space = closed.space; }
        let id = self.add_tab(&closed.url, false, None);
        let group = closed.group.filter(|g| self.groups.iter().any(|x| x.id == *g));
        if let Some(tab) = self.tab_mut(id) { tab.title = closed.title; tab.pinned = closed.pinned; tab.group = group; tab.saved_state = closed.state; }
        self.tidy_groups();
        self.activate(id);
    }

    pub fn duplicate(&mut self, id: u64) {
        let Some(tab) = self.tab(id) else { return; };
        let (url, incognito, title) = (tab.url.clone(), tab.incognito, tab.title.clone());
        let state = if tab.error.is_none() { tab.view.as_ref().and_then(native::session_state) } else { None };
        let copy = self.add_tab(&url, incognito, Some(id));
        if let Some(tab) = self.tab_mut(copy) { tab.saved_state = state; tab.title = title; }
        self.activate(copy);
    }

    pub fn close_many(&mut self, ids: Vec<u64>) {
        // Close the active one last so intermediate tabs are not woken up just to be closed.
        let active = self.active;
        let (last, first): (Vec<u64>, Vec<u64>) = ids.into_iter().partition(|id| *id == active);
        for id in first.into_iter().chain(last) { self.close_tab(id); }
    }

    /// Move a tab before another (0 = to the end). It joins or leaves a group with its new neighbours.
    pub fn move_tab(&mut self, id: u64, before: u64) {
        if id == before { return; }
        let Some(from) = self.tabs.iter().position(|t| t.id == id) else { return; };
        let mut tab = self.tabs.remove(from);
        let index = self.tabs.iter().position(|t| t.id == before).unwrap_or(self.tabs.len());
        let left = self.tabs[..index].iter().rfind(|t| t.space == tab.space);
        let right = self.tabs[index..].iter().find(|t| t.space == tab.space);
        tab.pinned = right.is_some_and(|t| t.pinned) || (tab.pinned && left.is_none_or(|t| t.pinned));
        tab.group = match (left.and_then(|t| t.group), right.and_then(|t| t.group)) {
            (Some(a), Some(b)) if a == b => Some(a),
            // At a group's edge: stay in it if it came from it.
            (a, b) if tab.group.is_some() && (tab.group == a || tab.group == b) => tab.group,
            _ => None,
        };
        self.tabs.insert(index, tab);
        self.tidy_groups();
        self.save_session();
        self.mark();
    }

    /// Restore ordering rules: pinned tabs first, group members together, no empty groups.
    fn tidy_groups(&mut self) {
        for tab in &mut self.tabs { if tab.pinned { tab.group = None; } }
        let live: HashSet<u64> = self.tabs.iter().filter_map(|t| t.group).collect();
        self.groups.retain(|g| live.contains(&g.id));
        let order: Vec<(bool, usize)> = self.tabs.iter().enumerate().map(|(i, t)| {
            let first = t.group.and_then(|g| self.tabs.iter().position(|o| o.group == Some(g))).unwrap_or(i);
            (!t.pinned, first)
        }).collect();
        let mut keyed: Vec<((bool, usize), Tab)> = order.into_iter().zip(self.tabs.drain(..)).collect();
        keyed.sort_by_key(|(key, _)| *key);
        self.tabs = keyed.into_iter().map(|(_, tab)| tab).collect();
    }

    pub fn set_pinned(&mut self, id: u64, pinned: bool) {
        if let Some(tab) = self.tab_mut(id) { tab.pinned = pinned; }
        self.tidy_groups();
        self.save_session();
        self.mark();
    }

    pub fn set_group(&mut self, id: u64, group: Option<u64>) {
        let group = group.filter(|g| self.groups.iter().any(|x| x.id == *g));
        if let Some(tab) = self.tab_mut(id) { tab.group = group; if group.is_some() { tab.pinned = false; } }
        self.tidy_groups();
        self.save_session();
        self.mark();
    }

    pub fn new_group(&mut self, id: u64) {
        let Some(space) = self.tab(id).map(|t| t.space) else { return; };
        let gid = self.next_group;
        self.next_group += 1;
        let color = GROUP_COLORS[gid as usize % GROUP_COLORS.len()].to_string();
        let suggestion = self.tab(id).and_then(|t| host_of(&t.url)).map(|h| h.trim_start_matches("www.").split('.').next().unwrap_or("").to_string()).unwrap_or_default();
        let Some(name) = native::prompt_text("New tab group", "Name this group", &suggestion) else { return; };
        self.groups.push(TabGroup { id: gid, name: name.chars().take(40).collect(), color, collapsed: false, space });
        self.set_group(id, Some(gid));
    }

    pub fn toggle_group(&mut self, gid: u64) {
        let Some(group) = self.groups.iter_mut().find(|g| g.id == gid) else { return; };
        group.collapsed = !group.collapsed;
        let collapsed = group.collapsed;
        if collapsed && self.tab(self.active).and_then(|t| t.group) == Some(gid) {
            // The page on screen is being folded away: move to the nearest tab outside the group.
            let outside = self.in_space().find(|t| t.group != Some(gid)).map(|t| t.id);
            match outside { Some(id) => self.activate(id), None => { self.open_tab(NEWTAB, false); } }
        }
        self.save_session();
        self.mark();
    }

    // ----- spaces -------------------------------------------------------------------------

    pub fn switch_space(&mut self, id: u64) {
        if self.space_info(id).is_none() || id == self.space { return; }
        self.space = id;
        let target = self.space_active.get(&id).copied().filter(|t| self.tabs.iter().any(|x| x.id == *t && x.space == id)).or_else(|| self.tab_in_space(id, usize::MAX));
        match target { Some(tab) => self.activate(tab), None => { self.open_tab(NEWTAB, false); } }
    }

    pub fn add_space(&mut self, name: &str, color: &str, isolated: bool) -> u64 {
        let id = self.settings.spaces.iter().map(|s| s.id).max().unwrap_or(0) + 1;
        let color = if valid_color(color) { color.to_string() } else { GROUP_COLORS[id as usize % GROUP_COLORS.len()].into() };
        let name: String = name.trim().chars().take(40).collect();
        let name = if name.is_empty() { format!("Space {id}") } else { name };
        self.settings.spaces.push(Space { id, name, color, isolated, store: isolated.then(settings::random_store_id) });
        self.settings.save();
        id
    }

    pub fn remove_space(&mut self, id: u64) {
        if self.settings.spaces.len() < 2 || self.space_info(id).is_none() { return; }
        let store = self.space_info(id).and_then(|s| s.store);
        let ids: Vec<u64> = self.all_tabs().filter(|t| t.space == id).map(|t| t.id).collect();
        if self.space == id {
            let other = self.settings.spaces.iter().find(|s| s.id != id).map_or(1, |s| s.id);
            self.switch_space(other);
        }
        for tab in ids { self.close_tab(tab); }
        self.closed.retain(|c| c.space != id);
        self.settings.spaces.retain(|s| s.id != id);
        if let Some(store) = store {
            // WebKit refuses while its processes still wind down. Remembered, so that it is
            // finished at the next start at the latest.
            self.settings.stores_to_remove.push(store);
            let proxy = self.proxy.clone();
            std::thread::spawn(move || { std::thread::sleep(Duration::from_secs(4)); let _ = proxy.send_event(UserEvent::RemoveStores); });
        }
        self.settings.save();
        self.save_session();
        self.mark();
    }

    /// Delete the cookies and site data of removed spaces.
    fn remove_stores(&self) {
        for store in &self.settings.stores_to_remove { native::remove_store(*store, &self.proxy); }
    }

    // ----- sleeping tabs ------------------------------------------------------------------

    /// Free a tab's web process. Its history and scroll position come back when it is opened.
    pub fn sleep_tab(&mut self, id: u64) {
        if self.is_shown(id) { return; }
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else { return; };
        let Some(view) = tab.view.as_ref() else { return; };
        tab.saved_state = if tab.error.is_none() { native::session_state(view) } else { None };
        tab.drop_view();
        self.mark();
    }

    /// Put a tab to sleep if its page has nothing to lose. The answer arrives as `SleepCheck`.
    pub fn check_idle(&self, id: u64) {
        if self.is_shown(id) { return; }
        let Some(tab) = self.tab(id) else { return; };
        let (proxy, tab_id) = (self.proxy.clone(), id);
        if let Some(view) = &tab.view {
            let _ = view.evaluate_script_with_callback(IDLE_CHECK, move |result| { let _ = proxy.send_event(UserEvent::SleepCheck { tab_id, idle: result.trim_matches('"') == "idle" }); });
        }
    }

    /// Ask idle tabs whether they are safe to put to sleep. Returns when to look again.
    fn scan_sleep(&mut self, now: Instant) -> Option<Instant> {
        if !self.settings.tab_sleep || self.settings.perf.suspend_after_secs == 0 { return None; }
        let limit = Duration::from_secs(self.settings.perf.suspend_after_secs.max(60));
        let candidates: Vec<&Tab> = self.tabs.iter().filter(|t| t.view.is_some() && !self.is_shown(t.id)).collect();
        // Nothing in the background: no timer at all.
        if candidates.is_empty() { return None; }
        if now < self.next_sleep_scan { return Some(self.next_sleep_scan); }
        self.next_sleep_scan = now + SLEEP_SCAN;
        for tab in candidates {
            let exempt = tab.audible || tab.loading || now.duration_since(tab.last_active) < limit
                || host_of(&tab.url).is_some_and(|h| self.settings.never_sleep.iter().any(|n| host_matches(&h, n)));
            if exempt { continue; }
            self.check_idle(tab.id);
        }
        Some(self.next_sleep_scan)
    }

    // ----- ad blocking --------------------------------------------------------------------

    /// Prepare the native block lists. They are compiled once per version, kept by WebKit and
    /// shared by all profiles.
    fn load_blockers(&mut self, without_frames: bool) {
        // Older versions of a family (before the "@") are removed by `compile_blocker`.
        let lists: [(&str, fn() -> String); 4] = [
            ("standard", crate::blocker::standard_rules_json), ("addresses", crate::blocker::address_rules_json),
            ("cosmetic", crate::blocker::cosmetic_rules_json), ("strict", crate::blocker::strict_rules_json),
        ];
        for (family, rules) in lists {
            let id = format!("{family}{}@{}", if without_frames { "-noframes" } else { "" }, crate::blocker::version());
            self.load_blocker(id, without_frames, rules);
        }
        self.load_own_filters(without_frames);
    }

    fn load_blocker(&self, id: String, without_frames: bool, rules: impl FnOnce() -> String + Send + 'static) {
        #[cfg(target_os = "macos")]
        {
            let (proxy, name) = (self.proxy.clone(), id.clone());
            let json = move || if without_frames { crate::blocker::without_frames(&rules()) } else { rules() };
            crate::macos::compile_blocker(&id, json, Box::new(move |ok| { let _ = proxy.send_event(UserEvent::BlockerReady { id: name.clone(), ok }); }));
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (id, without_frames, rules);
    }

    /// Name of the list made from someone's own filters; it changes with them.
    fn own_filters_id(&self) -> String {
        use std::hash::{Hash, Hasher};
        let mut hash = std::hash::DefaultHasher::new();
        self.settings.adblock_custom.hash(&mut hash);
        format!("own-{}@{:016x}", if profiles::is_guest() { "guest" } else { profiles::active_id() }, hash.finish())
    }

    /// Returns the numbers of the lines that were not understood.
    pub fn load_own_filters(&mut self, without_frames: bool) -> Vec<usize> {
        self.blockers.retain(|id| !id.starts_with("own-"));
        let (rules, bad) = crate::filters::custom(&self.settings.adblock_custom);
        if let Some(rules) = rules { self.load_blocker(self.own_filters_id(), without_frames, move || rules); }
        bad
    }

    pub fn blocking_paused(&self, url: &str) -> bool {
        host_of(url).is_some_and(|host| self.settings.adblock_allowlist.iter().any(|entry| host_matches(&host, entry)))
    }

    /// Match the native block lists to the tab's address. Returns true if they changed.
    pub fn apply_blocker(&mut self, id: u64) -> bool {
        let Some(tab) = self.tab(id) else { return false; };
        let want = self.settings.adblock_enabled && !self.blocking_paused(&tab.url);
        if tab.blocker_on == Some(want) { return false; }
        let wanted = |list: &&str| match list.split(['@', '-']).next() { Some("strict") => self.settings.adblock_strict, Some("cosmetic") => self.settings.adblock_cosmetic, _ => true };
        let lists: Vec<&str> = if want { self.blockers.iter().map(String::as_str).filter(wanted).collect() } else { Vec::new() };
        if let Some(view) = &tab.view { native::set_blocker(view, &lists); }
        let changed = tab.blocker_on.is_some();
        if let Some(tab) = self.tab_mut(id) { tab.blocker_on = Some(want); }
        changed
    }

    pub fn refresh_blocking(&mut self) {
        self.refresh_view_config();
        // Only on or off per page: the list of paused sites is nobody else's business.
        let (on, off) = (view::adblock_script(&self.settings, Some(true)), view::adblock_script(&self.settings, Some(false)));
        let ids: Vec<u64> = self.all_tabs().filter(|t| t.view.is_some()).map(|t| t.id).collect();
        for id in ids {
            let active = self.settings.adblock_enabled && !self.tab(id).is_some_and(|t| self.blocking_paused(&t.committed));
            if let Some(tab) = self.tab_mut(id) { tab.blocker_on = None; if is_web(&tab.committed) { tab.eval(if active { &on } else { &off }); } }
            self.apply_blocker(id);
        }
        self.mark();
    }

    pub fn toggle_site_blocking(&mut self) {
        let id = self.target();
        let Some(host) = self.tab(id).and_then(|t| host_of(&t.url)) else { return; };
        let host = host.trim_start_matches("www.").to_string();
        if self.settings.adblock_allowlist.iter().any(|e| host_matches(&host, e)) { self.settings.adblock_allowlist.retain(|e| !host_matches(&host, e)); }
        else { self.settings.adblock_allowlist.push(host); }
        self.settings.save();
        self.refresh_blocking();
        self.reload(id, false);
    }

    // ----- zoom ---------------------------------------------------------------------------

    pub fn zoom_for(&self, url: &str) -> f64 {
        host_of(url).and_then(|h| self.settings.site_zoom.get(&h).copied()).unwrap_or(self.settings.zoom).clamp(0.3, 3.0)
    }

    fn zoom_of(&self, tab: &Tab) -> f64 {
        let private = if tab.incognito { host_of(&tab.url).and_then(|h| self.private_zoom.get(&h).copied()) } else { None };
        private.unwrap_or_else(|| self.zoom_for(&tab.url))
    }

    pub fn apply_zoom(&mut self, id: u64) {
        let Some(tab) = self.tab(id) else { return; };
        let zoom = self.zoom_of(tab);
        if (tab.zoom - zoom).abs() < 0.001 { return; }
        if let Some(view) = &tab.view { let _ = view.zoom(zoom); }
        if let Some(tab) = self.tab_mut(id) { tab.zoom = zoom; }
        self.mark();
    }

    pub fn refresh_zoom(&mut self) {
        let ids: Vec<u64> = self.all_tabs().filter(|t| t.view.is_some()).map(|t| t.id).collect();
        for id in ids { self.apply_zoom(id); }
    }

    /// Zoom steps are remembered per site; built-in pages change the default instead.
    pub fn change_zoom(&mut self, step: i32) {
        const STEPS: &[f64] = &[0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0];
        let Some((url, now, private)) = self.tab(self.target()).map(|t| (t.url.clone(), self.zoom_of(t), t.incognito)) else { return; };
        let next = match step {
            0 => if host_of(&url).is_some() { self.settings.zoom } else { 1.0 },
            s if s > 0 => STEPS.iter().copied().find(|z| *z > now + 0.005).unwrap_or(3.0),
            _ => STEPS.iter().rev().copied().find(|z| *z < now - 0.005).unwrap_or(0.5),
        };
        match host_of(&url) {
            Some(host) if private => { self.private_zoom.insert(host, next); }
            Some(host) => { if (next - self.settings.zoom).abs() < 0.001 { self.settings.site_zoom.remove(&host); } else { self.settings.site_zoom.insert(host, next); } }
            None => self.settings.zoom = next.clamp(0.5, 2.5),
        }
        self.settings.save();
        self.refresh_zoom();
        self.push_menu();
    }

    // ----- navigation ---------------------------------------------------------------------

    /// Open a `patina://` page, reusing its tab when it is already open.
    pub fn open_internal(&mut self, address: &str) -> bool {
        let lower = address.trim().to_ascii_lowercase();
        let Some(rest) = lower.strip_prefix("patina://") else { return false; };
        let rest = rest.trim_end_matches('/');
        let (name, sub) = rest.split_once(['/', '#', '?']).unwrap_or((rest, ""));
        let page = match name {
            "settings" | "preferences" => "settings",
            "newtab" | "home" | "" => "newtab",
            "about" | "version" => "about",
            "shortcuts" | "keys" => "shortcuts",
            "extensions" | "addons" => "extensions",
            "clear-data" | "clear" | "cleardata" => "clear-data",
            "history" => "history", "downloads" => "downloads", "bookmarks" => "bookmarks",
            "profiles" => { self.profile_event("show"); return true; }
            _ => { self.toast("There is no such patina:// page."); return true; }
        };
        self.hide_menu();
        if page == "newtab" { self.open_tab(NEWTAB, false); return true; }
        let url = format!("patina://{page}");
        let panel = match sub { "tabs" => "tabsettings", "more" => "integrations", other => other };
        let panel = (page == "settings" && !panel.is_empty() && panel.bytes().all(|b| b.is_ascii_lowercase())).then(|| panel.to_string());
        if let Some(id) = self.tabs.iter().find(|t| t.url == url && t.space == self.space).map(|t| t.id) {
            self.activate(id);
            if let Some(panel) = panel { self.show_settings_panel(&panel); }
        } else {
            self.settings_panel = panel;
            // Reuse an empty tab rather than leaving it behind.
            let current = self.active;
            if self.tab(current).is_some_and(|t| t.is_blank() && !t.incognito) { self.load(current, &url); self.place_views(); self.save_session(); } else { self.open_tab(&url, false); }
        }
        true
    }

    pub fn show_settings_panel(&self, panel: &str) { self.eval_page("settings", &format!("window.openPanel?openPanel({0}):showPanel({0},document.querySelector('.tab[data-panel='+JSON.stringify({0})+']'))", script_json(panel))); }

    /// Run a script in every open copy of a built-in page.
    pub fn eval_page(&self, page: &str, script: &str) {
        for tab in self.all_tabs().filter(|t| internal_page(&t.committed) == Some(page)) { tab.eval(script); }
    }

    /// Go where the address bar says.
    pub fn navigate(&mut self, id: u64, input: &str, new_tab: bool) {
        let input = input.trim();
        if input.is_empty() || self.open_internal(input) { return; }
        let path = std::path::Path::new(input);
        let (target, query) = if path.is_absolute() && path.exists() {
            match url::Url::from_file_path(path) { Ok(url) => (url.to_string(), None), Err(_) => return }
        } else {
            let query = match omnibox::classify(input) { omnibox::Resolved::Search(q) => Some(q), _ => None };
            (omnibox::resolve_with(input, &self.settings), query)
        };
        if target.is_empty() || target == "about:blank" { return; }
        let id = if new_tab { let from = self.tab(id).is_some_and(|t| t.incognito); let new = self.add_tab(NEWTAB, from, Some(id)); self.activate(new); new } else { id };
        if let Some(tab) = self.tab_mut(id) { tab.pending_search = query; }
        self.load(id, &target);
        self.focus_page();
        self.save_session();
    }

    /// Submit from the search bar: an empty tab is reused, otherwise results open in a new one.
    pub fn navigate_from_search(&mut self, input: &str) {
        let blank = self.tab(self.active).is_some_and(|t| t.is_blank());
        self.navigate(self.active, input, !blank && self.settings.search_opens_new_tab);
    }

    pub fn new_tab(&mut self) {
        if self.settings.new_tab_opens_search { self.show_palette(OverlayMode::Search); } else { self.open_tab(NEWTAB, false); }
    }

    pub fn reload(&mut self, id: u64, from_origin: bool) {
        self.external_refused.remove(&id);
        let Some(tab) = self.tab(id) else { return; };
        if tab.error.is_some() { let url = tab.url.clone(); return self.load(id, &url); }
        let Some(view) = &tab.view else { return self.ensure_view(id); };
        if from_origin { native::reload_from_origin(view); } else { let _ = view.reload(); }
        if let Some(tab) = self.tab_mut(id) { tab.loading = true; }
        self.mark();
    }

    // ----- page events --------------------------------------------------------------------

    fn page_started(&mut self, id: u64, url: String) {
        // WebKit refuses some addresses (such as ports used by mail servers) without reporting
        // an error: it just shows an empty page instead.
        let requested = self.tab_mut(id).and_then(|t| t.requested.take());
        if let Some(wanted) = requested.filter(|w| url == "about:blank" && is_web(w)) {
            if let Some(tab) = self.tab_mut(id) { tab.url = wanted; tab.upgraded_from = None; }
            return self.show_error(id, -1, "This address uses a port that is blocked for safety.".into(), pages::ErrorKind::Other);
        }
        let error_page = internal_page(&url) == Some("error");
        let committed = url.clone();
        let error = self.error_at(id, &url).cloned();
        let Some(tab) = self.tab_mut(id) else { return; };
        tab.loading = true;
        tab.blocked = 0;
        if let Some(error) = error { tab.url = error.url.clone(); tab.title.clear(); tab.error = Some(error); }
        if !error_page {
            tab.error = None;
            if !url.is_empty() && host_of(&tab.url) != host_of(&url) { tab.favicon.clear(); }
            if !url.is_empty() { tab.url = url; }
        }
        tab.committed = committed;
        // Entering a site where blocking is paused by following a link: its first requests may
        // already have been filtered, so load it once more without the lists.
        let was_on = tab.blocker_on == Some(true);
        if self.apply_blocker(id) && was_on && self.settings.adblock_enabled { self.reload(id, false); }
        self.apply_zoom(id);
        self.mark();
    }

    fn page_finished(&mut self, id: u64, url: String) {
        let Some(tab) = self.tab_mut(id) else { return; };
        let url = if same_document_site(&url, &tab.committed) { url } else { tab.committed.clone() };
        tab.loading = false;
        tab.progress = 1.0;
        tab.upgraded_from = None;
        if internal_page(&url) == Some("settings") {
            self.sync_settings();
            if let Some(panel) = self.settings_panel.take() { self.show_settings_panel(&panel); }
        }
        if internal_page(&url).is_some() { let keys = self.keymap_json(); if let Some(tab) = self.tab(id) { tab.eval(&format!("window.__patinaSetKeymap&&window.__patinaSetKeymap({keys})")); } }
        if is_web(&url) {
            if let Some(tab) = self.tab(id) { for script in self.user_scripts.iter().filter(|s| !s.at_start && s.runs_on(&url)) { tab.eval(&script.wrapped()); } }
            self.visited(id, url);
        }
        self.mark();
    }

    /// The address changed: a navigation, or a single-page app moving between its views.
    fn url_changed(&mut self, id: u64, url: String) {
        let Some(tab) = self.tab_mut(id) else { return; };
        if url.is_empty() || internal_page(&url) == Some("error") || tab.url == url || tab.error.is_some() && tab.loading { return; }
        // WebKit already reports where a page is *going*. Until that page is really there, showing
        // it would let a website put another site's address above its own content.
        if !same_document_site(&url, &tab.committed) { return; }
        let in_page = !tab.loading;
        if host_of(&tab.url) != host_of(&url) { tab.favicon.clear(); }
        tab.url = url.clone();
        self.apply_zoom(id);
        if in_page && is_web(&url) { self.visited(id, url); }
        self.save_session();
        self.mark();
    }

    fn visited(&mut self, id: u64, url: String) {
        let record = self.settings.record_history;
        let Some(tab) = self.tab_mut(id) else { return; };
        tab.url = url.clone();
        if tab.incognito { return; }
        let title = tab.title.clone();
        let mut learned = None;
        if !is_search_page(&url) { learned = tab.pending_search.take(); }
        if record {
            self.settings.record_visit(&title, &url);
            if let Some(query) = learned { self.settings.learn_redirect(&query, &url); }
        }
        self.save_session();
    }

    fn title_changed(&mut self, id: u64, title: String) {
        let title: String = title.trim().chars().filter(|c| !c.is_control()).take(300).collect();
        let Some(tab) = self.tab_mut(id) else { return; };
        if tab.title == title || tab.error.is_some() { return; }
        tab.title = title.clone();
        let (url, private) = (tab.url.clone(), tab.incognito);
        if !private && !title.is_empty() && is_web(&url) { self.settings.update_history_title(&url, &title); }
        if let Some(popout) = self.popouts.iter().find(|p| p.tab.id == id) { popout.window.set_title(&popout.tab.label()); }
        self.mark();
    }

    /// A load was cancelled: the page before it is still there, and so must be its address.
    fn load_stopped(&mut self, id: u64) {
        let Some(tab) = self.tab_mut(id) else { return; };
        // Cancelled only because another load replaced it?
        if tab.view.as_ref().is_some_and(native::is_loading) { return; }
        tab.loading = false;
        tab.upgraded_from = None;
        if tab.error.is_none() && !tab.committed.is_empty() { tab.url = tab.committed.clone(); }
        self.mark();
    }

    fn load_failed(&mut self, id: u64, url: String, domain: String, code: i64, message: String, certificate: bool) {
        let Some(tab) = self.tab_mut(id) else { return; };
        // The automatic HTTPS upgrade did not work out: use the address as it was typed.
        // A bad certificate is different: falling back would let an attacker strip HTTPS silently.
        if let Some(original) = tab.upgraded_from.take() {
            if !certificate {
                if let Some(host) = host_of(&original) { self.http_only.insert(host); }
                return self.load(id, &original);
            }
        }
        if !url.is_empty() { tab.url = url; }
        tab.requested = None;
        self.show_error(id, code, message, pages::ErrorKind::from_native(&domain, code, certificate));
    }

    fn show_error(&mut self, id: u64, code: i64, message: String, kind: pages::ErrorKind) {
        let key = self.views.new_id();
        let Some(tab) = self.tab_mut(id) else { return; };
        // The old page's title no longer applies; the site's name is shown instead.
        tab.title.clear();
        let error = PageError { tab: id, url: tab.url.clone(), code, message, kind };
        tab.error = Some(error.clone());
        // Pop-ups cannot show built-in pages, so they continue as ordinary tabs.
        if tab.popup { tab.drop_view(); }
        let missing = tab.view.is_none();
        tab.loading = false;
        self.errors.insert(key, error);
        if missing && !self.build_view(id) { return; }
        if let Some(view) = self.tab(id).and_then(|t| t.view.as_ref()) { let _ = view.load_url(&format!("patina://error/{key}")); }
        self.place_views();
        self.mark();
    }

    /// The error behind a `patina://error/<number>` address of this tab.
    fn error_at(&self, id: u64, url: &str) -> Option<&PageError> {
        let key = url.strip_prefix("patina://error/")?.split(['?', '#', '/']).next()?.parse().ok()?;
        self.errors.get(&key).filter(|e| e.tab == id)
    }

    fn crashed(&mut self, id: u64) {
        if self.is_shown(id) {
            if let Some(tab) = self.tab_mut(id) { tab.audible = false; }
            self.show_error(id, 0, String::new(), pages::ErrorKind::Crashed);
        } else if let Some(tab) = self.tab_mut(id) {
            // Nobody was looking: it reloads when it is opened again.
            tab.drop_view();
        }
        self.mark();
    }

    fn internal_page_html(&self, view_id: u64, url: &str) -> (u16, String) {
        let page = internal_page(url).unwrap_or("");
        if page == "newtab" { return (200, crate::newtab_html(&self.settings)); }
        if let Some(error) = self.error_at(view_id, url) { return (200, pages::error_page(&self.settings, &error.url, error.kind, &error.message)); }
        match pages::for_url(&format!("patina://{page}"), &self.settings, &crate::icons::picker_html(&self.settings.home.app_icon)) {
            Some(html) => (200, html),
            None => (404, pages::error_html(&self.settings, "", "failed", "This page is no longer available.", false)),
        }
    }

    // ----- windows ------------------------------------------------------------------------

    /// Move a tab into its own window. On macOS the live page moves; nothing reloads.
    pub fn popout(&mut self, event_loop: &ActiveEventLoop, id: u64) {
        let Some(tab) = self.tabs.iter().find(|t| t.id == id) else { return; };
        let attributes = window_attributes(&tab.label(), &self.settings.home.app_icon, LogicalSize::new(1040.0, 720.0), LogicalSize::new(480.0, 320.0));
        let window = match event_loop.create_window(attributes) { Ok(w) => Rc::new(w), Err(error) => { eprintln!("Patina could not open a window: {error}"); return; } };
        let size: LogicalSize<f64> = window.inner_size().to_logical(window.scale_factor());
        let html = include_str!("ui/popout.html").replace("__MAC__", if cfg!(target_os = "macos") { "true" } else { "false" });
        let chrome = match local_view(&window, layout::popup_toolbar(size), &html, POPUP_CHROME + id, &self.proxy, Some(UserEvent::PopupChromeReady)) {
            Ok(view) => view,
            Err(error) => { eprintln!("Patina could not open a window: {error}"); return; }
        };
        let _ = chrome.set_visible(true);
        self.ensure_view(id);
        let Some(index) = self.tabs.iter().position(|t| t.id == id) else { return; };
        let next = self.neighbour(index);
        let mut tab = self.tabs.remove(index);
        tab.group = None;
        tab.pinned = false;
        self.reparent(&mut tab, &window, layout::popup_page(size, layout::has_frame(&self.settings)));
        self.popouts.push(Popout { tab, chrome, window, size });
        self.space_active.retain(|_, active| *active != id);
        if self.split.is_some_and(|(a, b)| a == id || b == id) { self.split = None; }
        self.tidy_groups();
        if self.active == id { match next { Some(next) => self.activate(next), None => { self.open_tab(NEWTAB, false); } } }
        self.place_views();
        self.save_session();
        self.mark();
    }

    fn reparent(&mut self, tab: &mut Tab, window: &Rc<Window>, bounds: Rect) {
        let moved = tab.view.as_ref().is_some_and(|view| native::reparent(view, window));
        if !moved {
            // No live move on this platform: rebuild the page in the new window.
            let options = ViewOptions { incognito: tab.incognito, store: self.space_info(tab.space).filter(|s| s.isolated).and_then(|s| s.store).or_else(profiles::active_store), bounds, page: tab.url.clone() };
            tab.hooks = None;
            tab.view = self.views.build(window, tab.id, &options).ok();
            tab.hooks = tab.view.as_ref().and_then(|v| native::attach_tab(v, tab.id, &self.proxy));
            if let Some(view) = &tab.view { let _ = view.load_url(&tab.url); }
        }
        if let Some(view) = &tab.view { native::round_corners(view, layout::frame_radius(&self.settings), pages::palette(&self.settings).dark); let _ = view.set_bounds(bounds); let _ = view.set_visible(true); }
    }

    pub fn popin(&mut self, id: u64) {
        let Some(index) = self.popouts.iter().position(|p| p.tab.id == id) else { return; };
        let Some(window) = self.window.clone() else { return; };
        let mut popout = self.popouts.remove(index);
        let bounds = self.layout().page(self.size);
        self.reparent(&mut popout.tab, &window, bounds);
        let Popout { mut tab, .. } = popout;
        if self.space_info(tab.space).is_none() { tab.space = self.space; }
        self.focused_popout = None;
        self.tabs.push(tab);
        self.activate(id);
        self.focus_main();
    }

    fn close_popout(&mut self, id: u64) {
        let Some(index) = self.popouts.iter().position(|p| p.tab.id == id) else { return; };
        let popout = self.popouts.remove(index);
        if self.focused_popout == Some(id) { self.focused_popout = None; }
        self.remember_closed(popout.tab);
        self.save_session();
        self.mark();
    }

    pub fn toggle_split(&mut self, with: Option<u64>) {
        if self.split.is_some() && with.is_none() { self.split = None; }
        else {
            let left = self.active;
            // Prefer the tab used most recently before this one.
            let recent = self.in_space().filter(|t| t.id != left).max_by_key(|t| t.last_active).map(|t| t.id);
            let right = match with.filter(|w| *w != left).or(recent) { Some(id) => id, None => self.add_tab(NEWTAB, false, Some(left)) };
            self.split = Some((left, right));
            self.split_ratio = 0.5;
        }
        self.split_dragging = false;
        self.place_views();
        self.mark();
    }

    pub fn toggle_fullscreen(&self) {
        let window = self.popouts.iter().find(|p| p.tab.id == self.target()).map(|p| &p.window).or(self.window.as_ref());
        if let Some(window) = window { window.set_fullscreen(if window.fullscreen().is_some() { None } else { Some(Fullscreen::Borderless(None)) }); }
    }

    // ----- overlay ------------------------------------------------------------------------

    fn ensure_overlay(&mut self) {
        if self.overlay.view.is_some() { return; }
        let Some(window) = &self.window else { return; };
        self.overlay.view = local_view(window, layout::rect(0.0, 0.0, 1.0, 1.0), include_str!("ui/overlay.html"), OVERLAY, &self.proxy, Some(UserEvent::OverlayReady)).ok();
    }

    fn place_overlay(&self) {
        let Some(view) = &self.overlay.view else { return; };
        let page = self.layout().page(self.size);
        let bounds = match self.overlay.mode {
            OverlayMode::Hidden => { let _ = view.set_visible(false); return; }
            OverlayMode::Palette | OverlayMode::Search => page,
            OverlayMode::Suggest => {
                if self.overlay.items.is_empty() { let _ = view.set_visible(false); return; }
                let (x, y, w, h) = self.overlay.anchor;
                let (_, toolbar_y, _, _) = layout::parts(&self.layout().toolbar(self.size));
                // The list leaves 12px on each side for its shadow; its height already includes that.
                let width = w.max(420.0).min(self.size.width - 8.0) + 24.0;
                let x = (x - 12.0).min(self.size.width - width + 8.0).max(-8.0);
                let height = self.overlay.height.clamp(40.0, 540.0);
                let top = if self.layout().bottom && !self.layout().vertical { (toolbar_y + y - height).max(0.0) } else { toolbar_y + y + h };
                layout::rect(x, top, width, height.min(self.size.height - top))
            }
        };
        let _ = view.set_bounds(bounds);
        native::raise(view);
        let _ = view.set_visible(true);
    }

    pub fn hide_overlay(&mut self) {
        if self.overlay.mode == OverlayMode::Hidden { return; }
        let had_focus = self.overlay.mode != OverlayMode::Suggest;
        self.overlay.mode = OverlayMode::Hidden;
        self.overlay.items.clear();
        if let Some(view) = &self.overlay.view { let _ = view.evaluate_script("overlay.hide()"); let _ = view.set_visible(false); }
        if had_focus { self.focus_page(); }
    }

    fn find_items(&self, mode: OverlayMode, query: &str, exact: bool) -> Vec<suggest::Item> {
        let private = self.tab(self.active).is_some_and(|t| t.incognito);
        let tabs: Vec<suggest::TabRef> = self.tabs.iter().filter(|t| t.id != self.active || mode == OverlayMode::Palette).filter(|t| !t.incognito || private)
            .map(|t| suggest::TabRef { id: t.id, title: &t.title, url: &t.url, space: self.space_info(t.space).map_or("", |s| s.name.as_str()) }).collect();
        let actions: Vec<(&'static str, &'static str, String)> = ACTIONS.iter().map(|(id, label)| (*id, *label, pretty_keys(&self.key_label(id)))).collect();
        let closed: Vec<(String, String)> = self.closed.iter().rev().map(|c| (c.title.clone(), c.url.clone())).collect();
        let context = suggest::Context { tabs: &tabs, settings: &self.settings, actions: &actions, closed: &closed };
        let limit = self.settings.suggestion_count.clamp(3, 12) as usize;
        let mut items = match mode {
            OverlayMode::Palette => suggest::palette(&context, query, 14),
            _ if exact => suggest::omnibox_typed(&context, query, limit),
            _ => suggest::omnibox(&context, query, limit),
        };
        for item in items.iter_mut().filter(|i| i.kind == suggest::Kind::Tab) {
            if let Some(tab) = item.target.parse().ok().and_then(|id| self.tab(id)) { item.favicon = self.toolbar_icon(tab).to_string(); }
        }
        items
    }

    pub fn show_palette(&mut self, mode: OverlayMode) {
        if self.overlay.mode == mode { return self.hide_overlay(); }
        self.hide_menu();
        self.focus_main();
        self.ensure_overlay();
        self.overlay.mode = mode;
        self.overlay.query.clear();
        self.overlay.selected = 0;
        self.overlay.items = self.find_items(mode, "", false);
        self.push_overlay();
        self.place_overlay();
        if let Some(view) = &self.overlay.view { let _ = view.focus(); }
    }

    fn push_overlay(&self) {
        let Some(view) = self.overlay.view.as_ref().filter(|_| self.overlay.ready) else { return; };
        let mode = match self.overlay.mode { OverlayMode::Hidden => return, OverlayMode::Suggest => "suggest", OverlayMode::Palette => "palette", OverlayMode::Search => "search" };
        let p = pages::palette(&self.settings);
        let placeholder = if mode == "palette" { "Search tabs, actions, bookmarks and history".to_string() } else { format!("Search {} or type a URL", self.engine_name()) };
        let data = serde_json::json!({ "mode": mode, "items": self.overlay.items, "selected": self.overlay.selected, "query": self.overlay.query, "placeholder": placeholder,
            "theme": p });
        let _ = view.evaluate_script(&format!("overlay.show({})", script_json(&data)));
    }

    /// Typing in the address bar.
    pub fn suggest(&mut self, query: &str) {
        if query.trim().is_empty() || !self.settings.search_suggestions {
            if let Some(chrome) = &self.chrome { let _ = chrome.evaluate_script("patina.suggest({open:false})"); }
            return self.hide_overlay();
        }
        self.ensure_overlay();
        // While deleting, a completion would only put back what was just removed.
        let deleting = self.overlay.mode == OverlayMode::Suggest && query.len() < self.overlay.query.len() && self.overlay.query.starts_with(query);
        self.overlay.items = self.find_items(OverlayMode::Suggest, query, deleting);
        self.overlay.query = query.to_string();
        self.overlay.selected = 0;
        if self.overlay.height < 1.0 { self.overlay.height = 40.0 * self.overlay.items.len() as f64; }
        let fresh = self.overlay.mode != OverlayMode::Suggest;
        self.overlay.mode = OverlayMode::Suggest;
        if fresh { self.push_overlay(); } else { self.push_items(); }
        self.place_overlay();
        let context = suggest::Context { tabs: &[], settings: &self.settings, actions: &[], closed: &[] };
        let completion = if deleting { None } else { suggest::inline_completion(&context, query) };
        if let Some(chrome) = &self.chrome { let _ = chrome.evaluate_script(&format!("patina.suggest({})", script_json(&serde_json::json!({ "completion": completion, "query": query })))); }
    }

    fn push_items(&self) {
        if let Some(view) = self.overlay.view.as_ref().filter(|_| self.overlay.ready) {
            let _ = view.evaluate_script(&format!("overlay.items({})", script_json(&serde_json::json!({ "items": self.overlay.items, "selected": self.overlay.selected, "query": self.overlay.query }))));
        }
    }

    pub fn overlay_query(&mut self, query: &str) {
        let mode = self.overlay.mode;
        if !matches!(mode, OverlayMode::Palette | OverlayMode::Search) { return; }
        self.overlay.query = query.to_string();
        self.overlay.selected = 0;
        self.overlay.items = self.find_items(mode, query, false);
        self.push_items();
    }

    pub fn move_suggestion(&mut self, step: i32) {
        let count = self.overlay.items.len() as i32;
        if self.overlay.mode != OverlayMode::Suggest || count == 0 { return; }
        self.overlay.selected = (self.overlay.selected as i32 + step).rem_euclid(count) as usize;
        self.push_items();
        let item = &self.overlay.items[self.overlay.selected];
        let text = match item.kind { suggest::Kind::Search if self.overlay.selected == 0 => self.overlay.query.clone(), suggest::Kind::Search => item.title.clone(), suggest::Kind::Tab | suggest::Kind::Action => item.title.clone(), _ => item.target.clone() };
        if let Some(chrome) = &self.chrome { let _ = chrome.evaluate_script(&format!("patina.setText({})", script_json(&text))); }
    }

    pub fn pick(&mut self, index: usize, alternate: bool) {
        let Some(item) = self.overlay.items.get(index) else { return; };
        let (kind, target, mode) = (item.kind, item.target.clone(), self.overlay.mode);
        self.hide_overlay();
        match kind {
            suggest::Kind::Tab => { if let Ok(id) = target.parse() { self.activate(id); } }
            suggest::Kind::Action => self.action(&target),
            suggest::Kind::Closed => { let index = self.closed.iter().rposition(|c| c.url == target); self.reopen_closed(index); }
            _ if mode == OverlayMode::Suggest => self.navigate(self.active, &target, alternate),
            _ if alternate => self.navigate(self.active, &target, true),
            _ => self.navigate_from_search(&target),
        }
        self.mark();
    }

    // ----- menu ---------------------------------------------------------------------------

    pub fn toggle_menu(&mut self) { if self.menu_open { self.hide_menu(); } else { self.show_menu(); } }

    pub fn hide_menu(&mut self) {
        if !self.menu_open { return; }
        self.dismiss_menu();
        self.focus_page();
    }

    /// Hide the menu but leave the keyboard where it is.
    pub fn dismiss_menu(&mut self) {
        self.menu_open = false;
        if let Some(menu) = &self.menu { let _ = menu.set_visible(false); }
    }

    fn show_menu(&mut self) {
        self.hide_overlay();
        let Some(window) = self.window.clone() else { return; };
        if self.menu.is_none() {
            self.menu_ready = false;
            self.menu = local_view(&window, self.layout().page(self.size), &pages::menu_html(&self.settings), MENU, &self.proxy, Some(UserEvent::MenuReady)).ok();
        }
        self.menu_open = true;
        self.push_menu();
        if let Some(menu) = &self.menu {
            let _ = menu.set_bounds(self.layout().page(self.size));
            native::raise(menu);
            let _ = menu.set_visible(true);
            let _ = menu.focus();
        }
    }

    pub fn push_menu(&self) {
        let Some(menu) = self.menu.as_ref().filter(|_| self.menu_ready && self.menu_open) else { return; };
        let Some(tab) = self.tab(self.active) else { return; };
        let host = host_of(&tab.url);
        let recent: Vec<[&str; 2]> = self.settings.history.iter().rev().filter(|h| is_web(&h.url)).take(8).map(|h| [h.title.as_str(), h.url.as_str()]).collect();
        let bookmarks: Vec<[&str; 2]> = self.settings.bookmarks.iter().take(12).map(|b| [b.title.as_str(), b.url.as_str()]).collect();
        let perms = host.as_ref().map(|h| self.settings.site_permissions.get(h).cloned().unwrap_or_default());
        let keys: serde_json::Map<String, serde_json::Value> = ACTIONS.iter().map(|(id, _)| (id.to_string(), self.key_label(id).into())).collect();
        let p = pages::palette(&self.settings);
        let data = serde_json::json!({
            "zoom": (self.zoom_of(tab) * 100.0).round() as i64, "url": if tab.is_blank() { "" } else { tab.url.as_str() }, "history": recent, "bookmarks": bookmarks,
            "bookmarked": self.settings.bookmarks.iter().any(|b| b.url == tab.url), "adblock": self.settings.adblock_enabled && !self.blocking_paused(&tab.url),
            "siteAdblock": !self.blocking_paused(&tab.url), "keys": keys, "spaces": self.space_list(), "space": self.space, "host": host,
            "perms": perms.map(|p| serde_json::json!({ "camera": permission_key(p.camera), "microphone": permission_key(p.microphone), "location": permission_key(p.location), "notifications": permission_key(p.notifications) })),
            "bottom": self.settings.home.chrome_bottom && !self.layout().vertical, "left": self.layout().vertical, "canReopen": !self.closed.is_empty(), "split": self.split.is_some(),
            "profiles": profiles::page_data(&self.profiles), "me": profiles::current(&self.profiles),
            "theme": p,
        });
        let _ = menu.evaluate_script(&format!("menu.show({})", script_json(&data)));
    }

    /// The toolbar fetches icons with the normal cookies. For private tabs and spaces with separate
    /// sign-ins that would connect the two identities, so only embedded icons are shown there.
    fn toolbar_icon<'a>(&self, tab: &'a Tab) -> &'a str {
        let separate = tab.incognito || profiles::is_guest() || self.space_info(tab.space).is_some_and(|s| s.isolated);
        if separate && !tab.favicon.starts_with("data:") { "" } else { &tab.favicon }
    }

    pub fn profile_event(&self, what: impl Into<String>) { let _ = self.proxy.send_event(UserEvent::Profile(what.into())); }

    fn space_list(&self) -> Vec<serde_json::Value> {
        self.settings.spaces.iter().map(|s| serde_json::json!({ "id": s.id, "name": s.name, "color": s.color, "isolated": s.isolated })).collect()
    }

    // ----- shortcuts ----------------------------------------------------------------------

    pub fn keymap_json(&self) -> String { script_json(&serde_json::json!({ "map": self.settings.keybinds, "enabled": self.settings.keybinds_enabled })) }

    /// Shortcut currently assigned to an action, e.g. `Mod+T`; empty when it has none.
    pub fn key_label(&self, id: &str) -> String {
        if !self.settings.keybinds_enabled { return String::new(); }
        self.settings.keybinds.get(id).cloned().unwrap_or_else(|| crate::default_key(id).to_string())
    }

    pub fn push_keymap(&self) {
        native::set_menu_keys(&self.settings.keybinds, self.settings.keybinds_enabled);
        let script = format!("window.__patinaSetKeymap&&window.__patinaSetKeymap({})", self.keymap_json());
        for tab in self.all_tabs().filter(|t| cfg!(not(target_os = "macos")) || internal_page(&t.url).is_some()) { tab.eval(&script); }
        self.mark();
    }

    // ----- toolbar state ------------------------------------------------------------------

    pub fn engine_name(&self) -> String {
        let known = match self.settings.search_engine.as_str() { "google" => "Google", "bing" => "Bing", "yahoo" => "Yahoo", "brave" => "Brave", "ecosia" => "Ecosia", "duckduckgo" => "DuckDuckGo", _ => "" };
        if !known.is_empty() && crate::search_engine_template(&self.settings.search_engine) == Some(self.settings.search_template.as_str()) { return known.into(); }
        host_of(&self.settings.search_template.replace("{}", "x")).map(|h| h.trim_start_matches("www.").to_string()).unwrap_or_else(|| "the web".into())
    }

    /// Send the toolbar whatever changed since last time.
    fn push_state(&self) {
        self.dirty.set(false);
        let Some(chrome) = self.chrome.as_ref().filter(|_| self.chrome_ready) else { return; };
        let active = self.tab(self.active);
        let home = &self.settings.home;
        let layout = self.layout();
        let tabs: Vec<serde_json::Value> = self.in_space().map(|t| serde_json::json!({
            "id": t.id, "title": t.label(), "url": t.url, "active": t.id == self.active, "private": t.incognito, "loading": t.loading, "progress": (t.progress * 50.0).round() / 50.0,
            "favicon": self.toolbar_icon(t),
            "pinned": t.pinned, "group": t.group, "audible": t.audible, "muted": t.muted, "asleep": t.view.is_none(), "blank": t.is_blank(),
            "split": self.split.is_some_and(|(a, b)| a == t.id || b == t.id),
        })).collect();
        let url = active.map_or("", |t| t.url.as_str());
        let kind = match active { None => "newtab", Some(t) if t.is_blank() => "newtab", Some(t) if t.error.is_some() => "error", Some(t) => match view::scheme_of(&t.url) { "https" => "secure", "http" => "insecure", "file" => "file", _ if internal_page(&t.url).is_some() || webext::is_extension_page(&t.url) => "internal", _ => "insecure" } };
        let running = self.live_downloads.values().filter(|d| !d.private && d.total > 0);
        let (got, total) = running.fold((0u64, 0u64), |(g, t), d| (g + d.received, t + d.total));
        let downloading = self.settings.downloads.iter().filter(|d| d.status == "Downloading").count();
        let values: Vec<(&'static str, serde_json::Value)> = vec![
            ("tabs", tabs.into()),
            ("groups", self.groups.iter().filter(|g| g.space == self.space).map(|g| serde_json::json!({ "id": g.id, "name": g.name, "color": g.color, "collapsed": g.collapsed })).collect::<Vec<_>>().into()),
            ("spaces", self.space_list().into()),
            ("space", self.space.into()),
            ("profile", serde_json::json!(profiles::current(&self.profiles))),
            ("canBack", active.is_some_and(|t| t.can_back).into()),
            ("canForward", active.is_some_and(|t| t.can_forward).into()),
            ("loading", active.is_some_and(|t| t.loading).into()),
            ("address", if active.is_none_or(Tab::is_blank) { "" } else { url }.into()),
            ("kind", kind.into()),
            ("bookmarked", self.settings.bookmarks.iter().any(|b| b.url == url).into()),
            ("zoom", ((active.map_or(1.0, |t| self.zoom_of(t)) * 100.0).round() as i64).into()),
            ("split", self.split.is_some().into()),
            ("adblock", serde_json::json!({ "on": self.settings.adblock_enabled, "count": active.map_or(0, |t| t.blocked), "paused": self.blocking_paused(url) })),
            ("theme", serde_json::json!({ "name": home.theme, "colors": pages::palette(&self.settings), "framed": layout.framed && !layout.hidden, "style": home.ui_style, "opacity": home.toolbar_opacity, "density": home.tab_density,
                "mac": cfg!(target_os = "macos"), "layout": home.tab_layout, "scale": layout.scale, "bottom": home.chrome_bottom, "iconScale": home.tab_icon_scale, "toolbarIconScale": home.toolbar_icon_scale, "tabStyle": home.tab_style })),
            ("custom", home.extra.get("chrome").cloned().unwrap_or_else(|| serde_json::json!({}))),
            ("extensions", self.extension_buttons()),
            ("store", self.store_page().into()),
            ("engine", self.engine_name().into()),
            ("downloads", serde_json::json!({ "active": downloading, "progress": if total > 0 { (got as f64 / total as f64 * 50.0).round() / 50.0 } else { 0.0 } })),
            ("minimal", serde_json::json!({ "mode": self.settings.minimal_chrome, "revealed": self.revealed && self.hide_toolbar_at.is_none() })),
            ("bookmarksBar", if self.settings.bookmarks_bar { self.settings.bookmarks.iter().take(40).map(|b| serde_json::json!([b.title, b.url])).collect::<Vec<_>>().into() } else { serde_json::Value::Null }),
        ];
        let mut sent = self.sent.borrow_mut();
        let mut changed = Vec::new();
        for (key, value) in values {
            let text = script_json(&value);
            if sent.get(key) != Some(&text) { changed.push(format!("\"{key}\":{text}")); sent.insert(key, text); }
        }
        if !changed.is_empty() { let _ = chrome.evaluate_script(&format!("patina.state({{{}}})", changed.join(","))); }
        drop(sent);
        for popout in &self.popouts { let _ = popout.chrome.evaluate_script(&format!("setAddress({})", script_json(if popout.tab.is_blank() { "" } else { &popout.tab.url }))); }
    }

    pub fn toast(&self, text: &str) { if let Some(chrome) = &self.chrome { let _ = chrome.evaluate_script(&format!("patina.toast({})", script_json(text))); } }

    /// Theme the small views, and the window itself where a see-through toolbar shows it.
    fn theme_popouts(&self) {
        let p = pages::palette(&self.settings);
        if let Some(divider) = &self.divider { let _ = divider.evaluate_script(&format!("setTheme({})", script_json(&serde_json::json!({ "accent": p.acc, "framed": layout::has_frame(&self.settings) })))); }
        for window in self.window.iter().chain(self.popouts.iter().map(|p| &p.window)) { native::set_window_color(window, &p.bg); }
        let home = &self.settings.home;
        let theme = script_json(&serde_json::json!({ "colors": p, "framed": layout::has_frame(&self.settings), "radius": layout::frame_radius(&self.settings), "style": home.ui_style, "opacity": home.toolbar_opacity, "mac": cfg!(target_os = "macos") }));
        for popout in &self.popouts {
            let _ = popout.chrome.set_bounds(layout::popup_toolbar(popout.size));
            if let Some(view) = &popout.tab.view { native::round_corners(view, layout::frame_radius(&self.settings), p.dark); let _ = view.set_bounds(layout::popup_page(popout.size, layout::has_frame(&self.settings))); }
            let _ = popout.chrome.evaluate_script(&format!("window.setTheme&&setTheme({theme})"));
        }
    }

    /// Appearance changed: refresh everything that shows it.
    pub fn refresh_appearance(&mut self) {
        self.refresh_view_config();
        self.relayout();
        self.theme_popouts();
        let state = view::script_json(&crate::home_state(&self.settings));
        self.eval_page("newtab", &format!("window.__patinaApplySettings&&window.__patinaApplySettings({state})"));
        self.mark();
    }

    // ----- saving -------------------------------------------------------------------------

    pub fn save_session(&mut self) {
        // Until the last session is back, saving would lose it.
        if !self.restored { return; }
        let mut session = Session { space: self.space, groups: self.groups.clone(), ..Default::default() };
        for tab in self.all_tabs().filter(|t| !t.incognito && !t.is_blank() && t.is_lasting()) {
            if tab.id == self.active { session.active = session.tabs.len(); }
            session.tabs.push(SavedTab { url: tab.url.clone(), title: tab.title.clone(), pinned: tab.pinned, group: tab.group, space: tab.space });
        }
        self.settings.session = session;
        self.settings.save();
    }

    pub fn bookmark(&mut self) {
        let Some(tab) = self.tab(self.target()) else { return; };
        if tab.is_blank() || tab.error.is_some() || !(is_web(&tab.url) || tab.url.starts_with("file:")) { return; }
        let (url, title, private) = (tab.url.clone(), tab.label(), tab.incognito);
        if self.settings.bookmarks.iter().any(|b| b.url == url) { self.settings.bookmarks.retain(|b| b.url != url); self.toast("Bookmark removed"); }
        else if private { return self.toast("Private pages are not bookmarked"); }
        else { self.settings.bookmarks.push(Bookmark { title, url, ..Default::default() }); self.toast("Bookmark saved"); }
        self.settings.save();
        self.refresh_home();
    }

    pub fn refresh_home(&self) {
        let state = script_json(&crate::home_state(&self.settings));
        self.eval_page("newtab", &format!("window.__patinaApplySettings&&window.__patinaApplySettings({state})"));
        self.mark();
    }

    pub fn update_presence(&mut self) {
        #[cfg(unix)]
        {
            let key = (self.settings.discord_app_id.clone(), self.settings.rich_presence_enabled);
            if key == self.presence_key { return; }
            if let Some(old) = self.presence.take() { old.store(false, std::sync::atomic::Ordering::Relaxed); }
            if key.1 { self.presence = Some(crate::discord::start(key.0.clone(), true)); }
            self.presence_key = key;
        }
    }

    // ----- downloads ----------------------------------------------------------------------

    fn download_started(&mut self, url: String, path: String, private: bool) {
        let live = self.coming_downloads.iter().position(|(_, u)| *u == url).map(|i| self.coming_downloads.remove(i).0);
        if let Some(id) = live { self.live_downloads.insert(id, LiveDownload { path: path.clone(), private, received: 0, total: 0 }); }
        if private { return self.toast("Download started"); }
        self.settings.downloads.push(settings::DownloadItem { url, path, status: "Downloading".into(), ts: settings::now_secs(), live, ..Default::default() });
        let extra = self.settings.downloads.len().saturating_sub(DOWNLOAD_LIMIT);
        self.settings.downloads.drain(..extra);
        self.settings.save();
        self.push_downloads();
    }

    fn download_finished(&mut self, id: u64, success: bool) {
        self.coming_downloads.retain(|(i, _)| *i != id);
        let Some(done) = self.live_downloads.remove(&id) else { return; };
        let file = std::path::Path::new(&done.path);
        // Do not leave half a file behind. The name was unused when the download began.
        if success { native::quarantine(file); } else { let _ = std::fs::remove_file(file); }
        if done.private { return self.toast(&download_message(file, success)); }
        if let Some(index) = self.settings.downloads.iter().rposition(|d| d.live == Some(id)) { self.finish_row(index, success); }
        self.push_downloads();
    }

    /// The same for systems that only report the address.
    fn download_completed(&mut self, url: String, path: Option<String>, success: bool) {
        if let Some(index) = self.settings.downloads.iter().rposition(|d| d.url == url && d.status == "Downloading") {
            if let Some(path) = path { self.settings.downloads[index].path = path; }
            self.finish_row(index, success);
        }
        self.push_downloads();
    }

    fn finish_row(&mut self, index: usize, success: bool) {
        let item = &mut self.settings.downloads[index];
        item.live = None;
        let cancelled = item.status == "Cancelled";
        if !cancelled { item.status = if success { "Complete" } else { "Failed" }.into(); }
        if success { item.bytes = std::fs::metadata(&item.path).map(|m| m.len()).unwrap_or(0); }
        let text = download_message(std::path::Path::new(&item.path), success);
        self.settings.save();
        if !cancelled { self.toast(&text); }
    }

    pub fn push_downloads(&self) {
        self.mark();
        if self.all_tabs().any(|t| internal_page(&t.url) == Some("downloads")) {
            let list: Vec<serde_json::Value> = self.settings.downloads.iter().rev().map(|d| {
                let live = d.live.and_then(|id| self.live_downloads.get(&id));
                serde_json::json!({ "url": d.url, "path": d.path, "status": d.status, "ts": d.ts, "bytes": live.map_or(d.bytes, |l| l.received), "total": live.map_or(d.bytes, |l| l.total), "id": live.and(d.live) })
            }).collect();
            self.eval_page("downloads", &format!("window.downloadsUpdate&&downloadsUpdate({})", script_json(&list)));
        }
        self.sync_settings();
    }

    /// Refresh the Settings page, if it is open.
    pub fn sync_settings(&self) {
        if !self.all_tabs().any(|t| t.view.is_some() && internal_page(&t.url) == Some("settings")) { return; }
        let json = script_json(&self.settings_data());
        self.eval_page("settings", &format!("(s=>{{for(const f of ['loadSettings','loadManagers','loadPermissionManagers','loadCustom'])if(typeof window[f]==='function')window[f](s)}})({json})"));
    }

    fn settings_data(&self) -> serde_json::Value {
        let s = &self.settings;
        let mut data = serde_json::to_value(s).unwrap_or_default();
        let Some(map) = data.as_object_mut() else { return data; };
        for heavy in ["session", "previous_session", "last_session", "search_redirects"] { map.remove(heavy); }
        let recent: Vec<_> = s.history.iter().rev().take(200).rev().collect();
        let mut home = serde_json::to_value(&s.home).unwrap_or_default();
        if let Some(home) = home.as_object_mut() { home.remove("custom_wallpaper_url"); home.remove("extra"); }
        for (key, value) in [
            ("theme", serde_json::json!(s.home.theme)), ("custom_themes", crate::themes::list(s)), ("startup", serde_json::json!(crate::startup_key(s.startup))), ("app_icon", serde_json::json!(s.home.app_icon)),
            ("history", serde_json::json!(recent)), ("extensions", serde_json::json!(crate::extension_names())), ("home", home),
            ("chrome", s.home.extra.get("chrome").cloned().unwrap_or_else(|| serde_json::json!({}))),
            ("sleep_minutes", serde_json::json!(s.perf.suspend_after_secs / 60)), ("download_folder", serde_json::json!(view::download_dir(s))),
            ("profiles", profiles::page_data(&self.profiles)), ("webext", crate::addons::page_data()),
            ("can_restore_previous", serde_json::json!(!s.previous_session.tabs.is_empty())),
        ] { map.insert(key.into(), value); }
        data
    }
}

/// Actions offered in the command palette, and whose shortcuts menus display.
pub const ACTIONS: &[(&str, &str)] = &[
    ("new_tab", "New tab"), ("private", "New private tab"), ("close_tab", "Close tab"), ("reopen", "Reopen closed tab"), ("duplicate", "Duplicate tab"),
    ("pin_tab", "Pin or unpin tab"), ("mute_tab", "Mute or unmute tab"), ("sleep_tab", "Put other tabs to sleep"), ("group_tab", "Add tab to a new group"), ("popout_tab", "Move tab to its own window"),
    ("new_space", "New space"), ("next_space", "Next space"), ("profiles", "Switch or manage profiles"), ("guest", "Open a guest window"), ("split", "Split view"), ("reload", "Reload"), ("hard_reload", "Reload without cache"), ("home", "Go to homepage"),
    ("find", "Find in page"), ("reader", "Reader view"), ("print", "Print"), ("save_pdf", "Save page as PDF"), ("screenshot", "Screenshot visible area"), ("screenshot_full", "Screenshot full page"),
    ("translate", "Translate page with Google"), ("mini_player", "Picture in picture"), ("copy_url", "Copy page address"), ("bookmark", "Bookmark this page"), ("history", "Show history"), ("downloads", "Show downloads"),
    ("bookmarks", "Show bookmarks"), ("settings", "Settings"), ("shortcuts", "Keyboard shortcuts"), ("clear_data", "Delete browsing data"), ("adblock_site", "Pause or resume ad blocker on this site"),
    ("fullscreen", "Full screen"), ("zoom_in", "Zoom in"), ("zoom_out", "Zoom out"), ("zoom_reset", "Reset zoom"), ("inspect", "Developer tools"), ("restore_previous", "Restore previous session"), ("about", "About Patina"),
];

/// Answers "idle" only if putting the page to sleep would lose nothing: no edited form fields,
/// no playing media and no live call.
const IDLE_CHECK: &str = r#"(()=>{try{
if([...document.querySelectorAll('video,audio')].some(m=>!m.paused&&!m.ended))return 'busy';
if(document.pictureInPictureElement||document.fullscreenElement)return 'busy';
for(const e of document.querySelectorAll('input,textarea,select,[contenteditable=""],[contenteditable=true]')){
 if(e.isContentEditable){if((e.textContent||'').trim().length>0)return 'busy';continue}
 if(e.type==='hidden'||e.type==='submit'||e.type==='button')continue;
 if(e.type==='checkbox'||e.type==='radio'){if(e.checked!==e.defaultChecked)return 'busy';continue}
 if(e.tagName==='SELECT'){continue}
 if(e.type==='file'){if(e.files&&e.files.length)return 'busy';continue}
 if(e.value!==e.defaultValue&&e.value.trim())return 'busy'}
return 'idle'}catch(_){return 'busy'}})()"#;

fn download_message(file: &std::path::Path, success: bool) -> String {
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if success { format!("Downloaded {name}") } else { format!("Download failed: {name}") }
}

/// `Mod+Shift+T` the way this system writes it.
fn pretty_keys(combo: &str) -> String {
    if combo.is_empty() || !cfg!(target_os = "macos") { return combo.replace("Mod+", "Ctrl+"); }
    let has = |name: &str| combo.split('+').any(|part| part == name);
    let mut out = String::new();
    for (name, symbol) in [("Ctrl", "⌃"), ("Alt", "⌥"), ("Shift", "⇧"), ("Mod", "⌘")] { if has(name) { out.push_str(symbol); } }
    let key = combo.rsplit('+').next().filter(|k| !k.is_empty()).unwrap_or("+");
    out + match key { "Backspace" => "⌫", "Tab" => "⇥", "Enter" => "↩", other => other }
}

pub fn window_attributes(title: &str, icon: &str, size: LogicalSize<f64>, minimum: LogicalSize<f64>) -> winit::window::WindowAttributes {
    let attributes = Window::default_attributes().with_title(title).with_window_icon(Some(crate::icons::window_icon(icon))).with_inner_size(size).with_min_inner_size(minimum);
    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::WindowAttributesExtMacOS;
        attributes.with_title_hidden(true).with_titlebar_transparent(true).with_fullsize_content_view(true)
    }
    #[cfg(not(target_os = "macos"))]
    attributes
}

pub fn permission_key(p: settings::Permission) -> &'static str { match p { settings::Permission::Ask => "ask", settings::Permission::Allow => "allow", settings::Permission::Block => "block" } }

pub fn valid_color(c: &str) -> bool { c.len() == 7 && c.starts_with('#') && c[1..].bytes().all(|b| b.is_ascii_hexdigit()) }

/// `host` is `entry` or one of its subdomains (a leading `www.` is ignored).
pub fn host_matches(host: &str, entry: &str) -> bool {
    let entry = entry.trim().trim_start_matches("www.").to_ascii_lowercase();
    let host = host.trim_start_matches("www.");
    !entry.is_empty() && (host == entry || host.strip_suffix(entry.as_str()).is_some_and(|rest| rest.ends_with('.')))
}

fn is_local_host(host: &str) -> bool {
    host == "localhost" || !host.contains('.') || [".localhost", ".local", ".internal", ".test", ".lan", ".home.arpa"].iter().any(|s| host.ends_with(s))
        || host.trim_matches(['[', ']']).parse::<std::net::IpAddr>().is_ok()
}

fn is_search_page(url: &str) -> bool {
    host_of(url).is_some_and(|h| ["duckduckgo.com", "google.com", "bing.com", "yahoo.com", "brave.com", "ecosia.org"].iter().any(|root| host_matches(&h, root)))
}

impl ApplicationHandler<UserEvent> for Browser {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if let Err(error) = self.initialize(event_loop) {
            eprintln!("Patina could not start: {error}");
            self.failed = true;
            event_loop.exit();
        }
        self.push_keymap();
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        #[cfg(debug_assertions)]
        if std::env::var_os("PATINA_DRIVER_LOG").is_some() {
            match &event {
                UserEvent::PageStarted { tab_id, url } => eprintln!("page {tab_id} started {url}"),
                UserEvent::PageFinished { tab_id, url } => eprintln!("page {tab_id} finished {url}"),
                UserEvent::UrlChanged { tab_id, url } => eprintln!("page {tab_id} url {url}"),
                UserEvent::LoadFailed { tab_id, url, code, message, committed, .. } => eprintln!("page {tab_id} failed {url} {code} {message} committed={committed}"),
                _ => {}
            }
        }
        match event {
            UserEvent::Ipc { view_id, origin, message } => self.handle_ipc(view_id, &origin, &message),
            UserEvent::InternalPage { view_id, url, responder } => { let (status, html) = self.internal_page_html(view_id, &url); view::respond_html(responder, status, html); }
            UserEvent::ChromeReady => { self.chrome_ready = true; self.theme_popouts(); self.sent.borrow_mut().clear(); self.mark(); }
            UserEvent::OverlayReady => { self.overlay.ready = true; self.push_overlay(); if matches!(self.overlay.mode, OverlayMode::Palette | OverlayMode::Search) { if let Some(view) = &self.overlay.view { let _ = view.focus(); } } }
            UserEvent::MenuReady => { self.menu_ready = true; self.push_menu(); }
            #[cfg(debug_assertions)]
            UserEvent::Driver(_) => {}
            UserEvent::PopupChromeReady => { self.theme_popouts(); self.mark(); }
            UserEvent::PageStarted { tab_id, url } => self.page_started(tab_id, url),
            UserEvent::PageFinished { tab_id, url } => self.page_finished(tab_id, url),
            UserEvent::UrlChanged { tab_id, url } => self.url_changed(tab_id, url),
            UserEvent::TitleChanged { tab_id, title } => self.title_changed(tab_id, title),
            UserEvent::NavState { tab_id, back, forward } => { if let Some(tab) = self.tab_mut(tab_id) { tab.can_back = back; tab.can_forward = forward; self.mark(); } }
            UserEvent::Progress { tab_id, value } => { if let Some(tab) = self.tab_mut(tab_id) { tab.progress = value; self.mark(); } }
            UserEvent::Audio { tab_id, playing } => { if let Some(tab) = self.tab_mut(tab_id) { tab.audible = playing; self.mark(); } }
            UserEvent::LoadStopped { tab_id } => self.load_stopped(tab_id),
            UserEvent::LoadFailed { tab_id, url, domain, code, message, certificate, committed } => if committed {
                // The connection dropped midway: what already arrived stays on screen.
                if let Some(tab) = self.tab_mut(tab_id) { tab.loading = false; }
                self.mark();
            } else { self.load_failed(tab_id, url, domain, code, message, certificate) },
            UserEvent::Crashed { tab_id } => self.crashed(tab_id),
            UserEvent::CloseRequested { tab_id } => { if self.tab(tab_id).is_some_and(|t| t.popup || t.opener.is_some()) { self.close_tab(tab_id); } }
            UserEvent::OpenTab { from, url, background } => self.open_from(from, &url, background),
            UserEvent::PopupOpened { id, from } => self.adopt_popup(id, from),
            UserEvent::RemoveStores => self.remove_stores(),
            UserEvent::StoreRemoved { store } => { self.settings.stores_to_remove.retain(|s| *s != store); self.settings.save(); }
            UserEvent::SiteDataCleared { tab_id, text } => { if let Some(tab) = self.tab(tab_id) { tab.eval(&format!("clearDone({})", script_json(&text))); } }
            UserEvent::External { from, url } => self.open_external(from, &url),
            UserEvent::DownloadId { id, url } => self.coming_downloads.push((id, url)),
            UserEvent::DownloadStarted { url, path, private } => self.download_started(url, path, private),
            UserEvent::DownloadFinished { id, success } => self.download_finished(id, success),
            UserEvent::DownloadCompleted { url, path, success } => self.download_completed(url, path, success),
            UserEvent::DownloadProgress { id, received, total } => if let Some(live) = self.live_downloads.get_mut(&id) {
                live.received = received;
                live.total = total;
                if !live.private { self.push_downloads(); }
            },
            UserEvent::BlockerReady { id, ok } => {
                if self.blockers.len() == 1 { native::release_memory(); }
                // Own filters may have changed again while these were being compiled.
                if id.starts_with("own-") && id != self.own_filters_id() { return; }
                if ok { if !self.blockers.contains(&id) { self.blockers.push(id); } for tab in self.tabs.iter_mut().chain(self.popouts.iter_mut().map(|p| &mut p.tab)) { tab.blocker_on = None; } }
                else if id.starts_with("standard@") { self.load_blockers(true); } // older WebKit
                else { eprintln!("Patina could not prepare the block list {id}"); }
                let ids: Vec<u64> = self.all_tabs().map(|t| t.id).collect();
                for id in ids { self.apply_blocker(id); }
            }
            UserEvent::Saved { what, path, ok } => {
                if ok { self.settings.downloads.push(settings::DownloadItem { url: String::new(), bytes: std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0), path: path.to_string_lossy().into_owned(), status: "Complete".into(), ts: settings::now_secs(), live: None }); self.settings.save(); self.push_downloads(); }
                self.toast(&if ok { format!("{what} saved to {}", path.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Downloads".into())) } else { format!("{what} could not be saved") });
            }
            UserEvent::SleepCheck { tab_id, idle } => {
                if idle { self.sleep_tab(tab_id); }
                // Busy: do not ask again until it has been idle for another full period.
                else if let Some(tab) = self.tab_mut(tab_id) { tab.last_active = Instant::now(); }
            }
            UserEvent::Action(id) => if let Some(id) = id.strip_prefix("popout:").and_then(|v| v.parse().ok()) { self.popout(event_loop, id) } else { self.action(&id) },
            // The tabs are not back yet.
            UserEvent::OpenUrls(urls) if !self.restored => self.startup_urls.extend(urls),
            UserEvent::OpenUrls(urls) => {
                for url in urls { if is_web(&url) || url.starts_with("file://") { self.open_tab(&url, false); } }
                self.focus_main();
            }
            UserEvent::Quit => event_loop.exit(),
            UserEvent::Focus => self.focus_main(),
            UserEvent::Extension(event) => self.extension_event(event),
            UserEvent::Profile(_) | UserEvent::PickerReady => {} // the app takes these
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, window_id: WindowId, event: WindowEvent) {
        if self.window.as_ref().map(|w| w.id()) != Some(window_id) {
            let Some(index) = self.popouts.iter().position(|p| p.window.id() == window_id) else { return; };
            let id = self.popouts[index].tab.id;
            match event {
                WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                    let popout = &mut self.popouts[index];
                    popout.size = popout.window.inner_size().to_logical(popout.window.scale_factor());
                    let _ = popout.chrome.set_bounds(layout::popup_toolbar(popout.size));
                    if let Some(view) = &popout.tab.view { let _ = view.set_bounds(layout::popup_page(popout.size, layout::has_frame(&self.settings))); }
                }
                WindowEvent::Focused(true) => self.focused_popout = Some(id),
                WindowEvent::Focused(false) => if self.focused_popout == Some(id) { self.focused_popout = None; },
                WindowEvent::CloseRequested => self.close_popout(id),
                _ => {}
            }
            return;
        }
        match event {
            WindowEvent::Resized(size) => self.resize(size),
            WindowEvent::ScaleFactorChanged { .. } => { if let Some(size) = self.window.as_ref().map(|w| w.inner_size()) { self.resize(size); } }
            WindowEvent::CursorMoved { position, .. } if self.settings.minimal_chrome => {
                let Some(window) = &self.window else { return; };
                let position = position.to_logical::<f64>(window.scale_factor());
                let layout = Layout::new(&self.settings, true);
                // Distance from the edge the toolbar slides in from, and how far it reaches.
                let (distance, reach) = if layout.vertical { (position.x, layout::SIDEBAR_WIDTH) }
                    else if layout.bottom { (self.size.height - position.y, layout.toolbar_height()) } else { (position.y, layout.toolbar_height()) };
                self.reveal_toolbar(if self.revealed { distance < reach } else { distance <= 4.0 });
            }
            WindowEvent::Focused(focused) => { self.split_dragging = false; if focused { self.focused_popout = None; self.reload_profiles(); } }
            WindowEvent::CloseRequested => event_loop.exit(),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        if self.hide_toolbar_at.is_some_and(|at| at <= now) {
            self.hide_toolbar_at = None;
            self.revealed = false;
            self.relayout();
        }
        if self.dirty.get() { self.sync_extensions(); self.push_state(); }
        // Sleep until something actually happens; there is no fixed tick.
        let mut wake: Vec<Instant> = [self.hide_toolbar_at, self.settings.flush_if_due(), self.scan_sleep(now)].into_iter().flatten().collect();
        if cfg!(not(unix)) {
            if let Some(request) = crate::patina_config_dir().map(|d| d.join("quit.request")).filter(|r| r.exists()) { let _ = std::fs::remove_file(request); event_loop.exit(); }
            wake.push(now + Duration::from_secs(1));
        }
        event_loop.set_control_flow(wake.into_iter().min().map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        if self.failed { return; }
        self.save_session();
        self.settings.clean_exit = true;
        self.settings.flush_now();
        settings::flush();
        if let Some(dir) = crate::patina_config_dir() { let _ = std::fs::remove_file(dir.join("running.pid")); }
    }
}

impl Browser {
    fn adopt_popup(&mut self, id: u64, from: u64) {
        let Some(view) = self.views.spawned.borrow_mut().remove(&id) else { return; };
        let mut tab = Tab::new(id, "about:blank".into(), self.tab(from).is_some_and(|t| t.incognito), self.tab(from).map_or(self.space, |t| t.space));
        tab.opener = Some(from);
        tab.popup = true;
        tab.loading = true;
        let mut index = self.tabs.len();
        if let Some(opener) = self.tabs.iter().position(|t| t.id == from) {
            index = opener + 1;
            while index < self.tabs.len() && (self.tabs[index].opener == Some(from) || self.tabs[index].pinned) { index += 1; }
            tab.group = if self.tabs[opener].pinned { None } else { self.tabs[opener].group };
        }
        self.tabs.insert(index, tab);
        self.adopt_view(id, view);
        self.activate(id);
        self.focus_main();
    }

    /// Hand `mailto:` and app links to the system, if the user agrees.
    fn open_external(&mut self, from: u64, url: &str) {
        // Only the page someone is looking at may ask, and not again after a refusal.
        if !self.is_shown(from) || self.last_external.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) { return; }
        if self.external_refused.contains(&from) { return self.toast("This page may not open other apps. Reload it to be asked again."); }
        let scheme = view::scheme_of(url).to_ascii_lowercase();
        let site = self.tab(from).and_then(|t| host_of(&t.committed)).unwrap_or_else(|| "This page".into());
        let target = match scheme.as_str() { "mailto" => "your mail app".into(), "tel" | "facetime" | "facetime-audio" => "a phone or FaceTime call".into(), "sms" | "imessage" => "Messages".into(), other => format!("the app for “{other}” links") };
        if native::confirm("Open another app?", &format!("{site} wants to open {target}."), "Open") { native::open_external(url); } else { self.external_refused.insert(from); }
        self.last_external = Some(Instant::now());
    }
}

/// Is `url` a place the committed document could have moved to by itself? Pages can change their
/// own address within their site, never to another one.
fn same_document_site(url: &str, committed: &str) -> bool {
    let bare = |u: &str| u.split('#').next().unwrap_or("").to_string();
    if bare(url) == bare(committed) { return true; }
    if let (Some(a), Some(b)) = (internal_page(url), internal_page(committed)) { return a == b && a != "error"; }
    match (url::Url::parse(url), url::Url::parse(committed)) { (Ok(a), Ok(b)) => is_web(url) && is_web(committed) && a.origin() == b.origin(), _ => false }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_matching_respects_label_boundaries() {
        assert!(host_matches("www.example.com", "example.com") && host_matches("a.example.com", "www.example.com") && host_matches("example.com", " Example.com "));
        assert!(!host_matches("badexample.com", "example.com") && !host_matches("example.com", "") && !host_matches("com", "example.com"));
    }

    #[test]
    fn pages_can_only_rename_themselves_within_their_site() {
        assert!(same_document_site("https://a.test/x?y#z", "https://a.test/"));
        assert!(same_document_site("about:blank", "about:blank") && same_document_site("patina://settings", "patina://settings"));
        for (url, committed) in [("https://bank.test/", "https://evil.test/"), ("https://a.test/", "http://a.test/"), ("https://a.test:1/", "https://a.test/"), ("patina://settings", "https://a.test/"), ("https://a.test/", "about:blank"), ("https://a.test/", ""), ("file:///b", "file:///a")] {
            assert!(!same_document_site(url, committed), "{url} from {committed}");
        }
    }

    #[test]
    fn https_upgrade_skips_local_hosts() {
        for host in ["localhost", "router", "192.168.1.1", "[::1]", "printer.local", "app.test"] { assert!(is_local_host(host), "{host}"); }
        for host in ["example.com", "1e100.net"] { assert!(!is_local_host(host), "{host}"); }
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn shortcuts_use_mac_symbols() {
        assert_eq!(pretty_keys("Mod+Shift+T"), "⇧⌘T");
        assert_eq!(pretty_keys("Mod++"), "⌘+");
        assert_eq!(pretty_keys(""), "");
    }

    #[test]
    fn decode_round_trips() {
        for text in ["a+b c&d=e%20", "日本 https://x.y/?q=1#z", ""] { assert_eq!(decode(&encode(text)), text); }
    }

}
