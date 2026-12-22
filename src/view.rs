//! Builds the web views tabs live in, and decides what each page may ask the browser to do.
use crate::{profiles, settings::{Permission, Settings, SitePerms}};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex, RwLock},
};
use winit::{event_loop::EventLoopProxy, window::Window};
use wry::{
    http::{header, Response},
    NewWindowResponse, PageLoadEvent, PermissionKind, PermissionResponse, Rect, RequestAsyncResponder, WebView, WebViewBuilder,
};

pub const NEWTAB: &str = "patina://newtab";
pub const SCHEME: &str = "patina";

/// Everything that can wake the browser's event loop.
pub enum UserEvent {
    Ipc { view_id: u64, origin: String, message: String },
    /// A `patina://` page was requested; the browser answers with current data.
    InternalPage { view_id: u64, url: String, responder: RequestAsyncResponder },
    ChromeReady,
    OverlayReady,
    MenuReady,
    PopupChromeReady,
    #[cfg(debug_assertions)]
    Driver(String),
    /// Show the profile window or change profiles, see `App::profile_event`.
    Profile(String),
    PickerReady,
    Extension(crate::extensions::Event),
    PageStarted { tab_id: u64, url: String },
    PageFinished { tab_id: u64, url: String },
    UrlChanged { tab_id: u64, url: String },
    TitleChanged { tab_id: u64, title: String },
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    NavState { tab_id: u64, back: bool, forward: bool },
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Progress { tab_id: u64, value: f64 },
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Audio { tab_id: u64, playing: bool },
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    LoadFailed { tab_id: u64, url: String, domain: String, code: i64, message: String, certificate: bool, committed: bool },
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Crashed { tab_id: u64 },
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    CloseRequested { tab_id: u64 },
    OpenTab { from: u64, url: String, background: bool },
    /// `window.open` made a view that is waiting in `ViewContext::spawned`.
    PopupOpened { id: u64, from: u64 },
    External { from: u64, url: String },
    RemoveStores,
    StoreRemoved { store: [u8; 16] },
    SiteDataCleared { tab_id: u64, text: String },
    LoadStopped { tab_id: u64 },
    /// The system's number for a download that is about to start. `DownloadStarted` follows.
    DownloadId { id: u64, url: String },
    DownloadStarted { url: String, path: String, private: bool },
    DownloadFinished { id: u64, success: bool },
    DownloadCompleted { url: String, path: Option<String>, success: bool },
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    DownloadProgress { id: u64, received: u64, total: u64 },
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    BlockerReady { id: String, ok: bool },
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Saved { what: &'static str, path: PathBuf, ok: bool },
    SleepCheck { tab_id: u64, idle: bool },
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Action(String),
    OpenUrls(Vec<String>),
    Quit,
    Focus,
}

pub type SiteRules = Arc<RwLock<BTreeMap<String, SitePerms>>>;

/// Settings that are baked into a view when it is created.
pub struct ViewConfig {
    pub user_agent: Option<String>,
    pub scripts: Vec<(String, bool)>,
    pub download_dir: Option<PathBuf>,
}

impl ViewConfig {
    pub fn new(settings: &Settings) -> Self {
        // On macOS the menu bar handles shortcuts.
        let keys = if cfg!(target_os = "macos") { "false".to_string() } else { script_json(&serde_json::json!({ "map": settings.keybinds, "enabled": settings.keybinds_enabled })) };
        // (script, main frame only)
        let mut scripts: Vec<(String, bool)> = vec![
            (PANE_SCRIPT.into(), false),
            (include_str!("ui/page.js").replace("__PATINA_KEYS__", &keys), true),
            (adblock_script(settings, None), false),
        ];
        if settings.adblock_enabled { scripts.push((include_str!("privacy.js").into(), false)); }
        if let Some(script) = crate::extensions::start_script(&crate::extensions::user_scripts()) { scripts.push((script, true)); }
        if let Some(script) = permission_script(&settings.site_permissions) { scripts.push((script, false)); }
        if settings.home.crosshair != "off" && !settings.home.crosshair.is_empty() { scripts.push((crosshair_script(&settings.home.crosshair), true)); }
        Self { user_agent: user_agent(settings), scripts, download_dir: download_dir(settings) }
    }
}

/// Lets a click activate the split pane it lands in and dismiss open menus. Harmless if a page fakes it.
const PANE_SCRIPT: &str = "addEventListener('pointerdown',()=>{try{window.ipc.postMessage('pane')}catch(_){}},{capture:true,passive:true});";

/// What a view needs that outlives the settings it was made with. Shared with the
/// `window.open` callback, which must build its view synchronously.
#[derive(Clone)]
pub struct ViewContext {
    pub proxy: EventLoopProxy<UserEvent>,
    pub next_id: Rc<Cell<u64>>,
    pub spawned: Rc<RefCell<HashMap<u64, WebView>>>,
    pub rules: SiteRules,
    pub config: Rc<RefCell<ViewConfig>>,
}

pub struct ViewOptions {
    pub incognito: bool,
    /// Cookie jar of an isolated space or of the profile; `None` for the normal one.
    pub store: Option<[u8; 16]>,
    pub bounds: Rect,
    /// Address it is made for: pages of extensions need views of their own.
    pub page: String,
}

impl ViewContext {
    pub fn new_id(&self) -> u64 {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        id
    }

    /// Create an empty page view. The caller attaches native hooks and content
    /// blocking first and only then starts loading, so nothing slips past them.
    pub fn build(&self, window: &Rc<Window>, id: u64, options: &ViewOptions) -> Result<WebView, wry::Error> {
        let builder = self.builder(window, id, options);
        #[cfg(target_os = "macos")]
        let builder = {
            use wry::{WebViewBuilderExtDarwin, WebViewBuilderExtMacos};
            let mut builder = builder;
            // Private tabs share one in-memory cookie jar, which disappears with the last of them.
            if let Some(configuration) = crate::webext::page_configuration(&options.page) { builder = builder.with_webview_configuration(configuration); }
            else if options.incognito || profiles::is_guest() { builder = builder.with_webview_configuration(private_configuration(options.incognito)); }
            else if crate::webext::available() { builder = builder.with_webview_configuration(extended_configuration(options.store)); }
            else if let Some(store) = options.store { builder = builder.with_data_store_identifier(store); }
            builder
        };
        let view = builder.build_as_child(&**window)?;
        self.finish(&view);
        Ok(view)
    }

    #[cfg(target_os = "macos")]
    fn finish(&self, view: &WebView) {
        use wry::WebViewExtMacOS;
        // Pop-ups need a click. (macOS lets pages open windows on their own by default.)
        unsafe { view.webview().configuration().preferences().setJavaScriptCanOpenWindowsAutomatically(false); }
    }
    #[cfg(not(target_os = "macos"))]
    fn finish(&self, _view: &WebView) {}

    fn builder<'a>(&self, window: &Rc<Window>, id: u64, options: &ViewOptions) -> WebViewBuilder<'a> {
        let config = self.config.borrow();
        let send = |proxy: &EventLoopProxy<UserEvent>| proxy.clone();
        let (ipc, internal, load, title, started, completed, navigate, opened) = (
            send(&self.proxy), Mutex::new(send(&self.proxy)), send(&self.proxy), send(&self.proxy),
            send(&self.proxy), send(&self.proxy), send(&self.proxy), send(&self.proxy),
        );
        // Host of the committed top-level page. Permission prompts are decided by it, never by an
        // iframe's address: otherwise any site could borrow a trusted site's rules by framing it.
        let page_host = Arc::new(Mutex::new(String::new()));
        let committed_host = page_host.clone();
        let rules = self.rules.clone();
        let paths = Rc::new(RefCell::new(HashMap::<String, PathBuf>::new()));
        let finished_paths = paths.clone();
        let folder_config = self.config.clone();
        let track = !options.incognito;
        let context = self.clone();
        let popup_window = window.clone();
        let (popup_incognito, popup_store, popup_bounds) = (options.incognito, options.store, options.bounds);

        let mut builder = WebViewBuilder::new()
            .with_devtools(true)
            .with_visible(false)
            .with_focused(false)
            .with_bounds(options.bounds)
            .with_incognito(options.incognito || profiles::is_guest())
            .with_back_forward_navigation_gestures(true)
            .with_asynchronous_custom_protocol(SCHEME.into(), move |_, request, responder| {
                let Ok(proxy) = internal.lock() else { return; };
                let _ = proxy.send_event(UserEvent::InternalPage { view_id: id, url: request.uri().to_string(), responder });
            })
            .with_navigation_handler(move |url| match scheme_of(&url) {
                "http" | "https" | "about" | "blob" | "data" | "file" | SCHEME | "javascript" | "webkit-extension" => true,
                "" => false,
                _ => { let _ = navigate.send_event(UserEvent::External { from: id, url }); false }
            })
            .with_permission_handler(move |kind| {
                let host = page_host.lock().map(|h| h.clone()).unwrap_or_default();
                decide_permission(&rules, &host, &kind)
            })
            .with_ipc_handler(move |request| {
                let _ = ipc.send_event(UserEvent::Ipc { view_id: id, origin: request.uri().to_string(), message: request.into_body() });
            })
            .with_on_page_load_handler(move |event, url| {
                let _ = load.send_event(match event {
                    PageLoadEvent::Started => {
                        if let Ok(mut host) = committed_host.lock() { *host = host_of(&url).unwrap_or_default(); }
                        UserEvent::PageStarted { tab_id: id, url }
                    }
                    PageLoadEvent::Finished => UserEvent::PageFinished { tab_id: id, url },
                });
            })
            .with_document_title_changed_handler(move |text| {
                let _ = title.send_event(UserEvent::TitleChanged { tab_id: id, title: text });
            })
            .with_new_window_req_handler(move |url, features| context.open_popup(&popup_window, id, url, features, popup_incognito, popup_store, popup_bounds, &opened))
            .with_download_started_handler(move |url, target| {
                // `target` carries the name the server suggested (Content-Disposition).
                let suggested = target.file_name().and_then(|n| n.to_str()).unwrap_or_default();
                let name = safe_file_name(suggested, &url);
                let Some(folder) = folder_config.borrow().download_dir.clone() else { return false; };
                if std::fs::create_dir_all(&folder).is_err() { return false; }
                let path = unused_path(&folder, &name);
                *target = path.clone();
                paths.borrow_mut().insert(url.clone(), path.clone());
                let _ = started.send_event(UserEvent::DownloadStarted { url, path: path.to_string_lossy().into_owned(), private: !track });
                true
            })
            .with_download_completed_handler(move |url, path, success| {
                // Only the address is known here, which is not enough to tell two downloads of the
                // same file apart. macOS reports the end by number instead (`DownloadFinished`).
                if cfg!(target_os = "macos") { return; }
                let ours = finished_paths.borrow_mut().remove(&url);
                if !success { if let Some(part) = &ours { let _ = std::fs::remove_file(part); } }
                let path = ours.or(path).map(|p| p.to_string_lossy().into_owned());
                if track { let _ = completed.send_event(UserEvent::DownloadCompleted { url, path, success }); }
            });
        if let Some(agent) = &config.user_agent { builder = builder.with_user_agent(agent); }
        for (script, main_only) in &config.scripts {
            // wry's plain `with_initialization_script` skips iframes as well.
            builder = builder.with_initialization_script_for_main_only(script, *main_only);
        }
        builder
    }

    /// `window.open` / `target=_blank`: a real child view, so `window.opener` works and
    /// "Sign in with…" pop-ups can report back to the page that opened them.
    #[cfg(target_os = "macos")]
    #[allow(clippy::too_many_arguments)]
    fn open_popup(&self, window: &Rc<Window>, from: u64, url: String, features: wry::NewWindowFeatures, incognito: bool, store: Option<[u8; 16]>, bounds: Rect, proxy: &EventLoopProxy<UserEvent>) -> NewWindowResponse {
        use objc2::{rc::Retained, MainThreadMarker};
        use objc2_web_kit::WKUserContentController;
        use wry::{WebViewBuilderExtMacos, WebViewExtMacOS};
        let Some(mtm) = MainThreadMarker::new() else { return NewWindowResponse::Deny; };
        match scheme_of(&url) {
            "http" | "https" | "about" | "blob" | "" => {}
            // Built-in pages, files and scripts are not for websites to open.
            SCHEME | "file" | "data" | "javascript" | "webkit-extension" => return NewWindowResponse::Deny,
            _ => { let _ = proxy.send_event(UserEvent::External { from, url }); return NewWindowResponse::Deny; }
        }
        let configuration = features.opener.target_configuration;
        // WebKit hands us the opener's script controller. Give the new tab its own, or its
        // messages would arrive as if the opener had sent them.
        unsafe { configuration.setUserContentController(&WKUserContentController::new(mtm)); }
        let id = self.new_id();
        let options = ViewOptions { incognito, store, bounds, page: String::new() };
        match self.builder(window, id, &options).with_webview_configuration(configuration).build_as_child(&**window) {
            Ok(view) => {
                self.finish(&view);
                let native = Retained::into_super(view.webview());
                self.spawned.borrow_mut().insert(id, view);
                let _ = proxy.send_event(UserEvent::PopupOpened { id, from });
                NewWindowResponse::Create { webview: native }
            }
            Err(_) => NewWindowResponse::Deny,
        }
    }

    #[cfg(not(target_os = "macos"))]
    #[allow(clippy::too_many_arguments)]
    fn open_popup(&self, _window: &Rc<Window>, from: u64, url: String, _features: wry::NewWindowFeatures, _incognito: bool, _store: Option<[u8; 16]>, _bounds: Rect, proxy: &EventLoopProxy<UserEvent>) -> NewWindowResponse {
        let _ = proxy.send_event(UserEvent::OpenTab { from, url, background: false });
        NewWindowResponse::Deny
    }
}

#[cfg(target_os = "macos")]
thread_local! {
    /// The ordinary tabs of a guest. Lasts as long as Patina runs.
    static GUEST_JAR: RefCell<Option<objc2::rc::Retained<objc2_web_kit::WKWebsiteDataStore>>> = const { RefCell::new(None) };
    /// Shared by all private tabs, also while they sleep, and dropped with the last of them.
    static PRIVATE_JAR: RefCell<Option<objc2::rc::Retained<objc2_web_kit::WKWebsiteDataStore>>> = const { RefCell::new(None) };
}

/// The last private tab was closed: forget its cookies and site data.
pub fn forget_private_jar() {
    #[cfg(target_os = "macos")]
    PRIVATE_JAR.with(|jar| *jar.borrow_mut() = None);
}

#[cfg(target_os = "macos")]
type Jar = std::thread::LocalKey<RefCell<Option<objc2::rc::Retained<objc2_web_kit::WKWebsiteDataStore>>>>;
#[cfg(target_os = "macos")]
fn memory_jar(jar: &'static Jar, main: objc2::MainThreadMarker) -> objc2::rc::Retained<objc2_web_kit::WKWebsiteDataStore> {
    // SAFETY: main thread only, as the marker proves.
    jar.with(|jar| jar.borrow_mut().get_or_insert_with(|| unsafe { objc2_web_kit::WKWebsiteDataStore::nonPersistentDataStore(main) }).clone())
}

/// The cookies and site data of this profile's ordinary tabs.
#[cfg(target_os = "macos")]
pub fn normal_jar(main: objc2::MainThreadMarker) -> objc2::rc::Retained<objc2_web_kit::WKWebsiteDataStore> {
    use objc2_web_kit::WKWebsiteDataStore;
    if profiles::is_guest() { return memory_jar(&GUEST_JAR, main); }
    // SAFETY: main thread only, as the marker proves.
    unsafe {
        match profiles::active_store() {
            Some(id) => WKWebsiteDataStore::dataStoreForIdentifier(&objc2_foundation::NSUUID::from_bytes(id), main),
            None => WKWebsiteDataStore::defaultDataStore(main),
        }
    }
}

#[cfg(target_os = "macos")]
fn private_configuration(incognito: bool) -> objc2::rc::Retained<objc2_web_kit::WKWebViewConfiguration> {
    use objc2::MainThreadMarker;
    use objc2_web_kit::WKWebViewConfiguration;
    let mtm = MainThreadMarker::new().expect("views are built on the main thread");
    unsafe {
        let configuration = WKWebViewConfiguration::new(mtm);
        let store = memory_jar(if incognito { &PRIVATE_JAR } else { &GUEST_JAR }, mtm);
        configuration.setWebsiteDataStore(&store);
        configuration
    }
}

/// An ordinary tab in which extensions may run. `store` is the jar of an isolated space or profile.
#[cfg(target_os = "macos")]
fn extended_configuration(store: Option<[u8; 16]>) -> objc2::rc::Retained<objc2_web_kit::WKWebViewConfiguration> {
    use objc2_web_kit::{WKWebViewConfiguration, WKWebsiteDataStore};
    let mtm = objc2::MainThreadMarker::new().expect("views are built on the main thread");
    unsafe {
        let configuration = WKWebViewConfiguration::new(mtm);
        configuration.setWebsiteDataStore(&*match store { Some(id) => WKWebsiteDataStore::dataStoreForIdentifier(&objc2_foundation::NSUUID::from_bytes(id), mtm), None => normal_jar(mtm) });
        crate::webext::configure(&configuration);
        configuration
    }
}

fn decide_permission(rules: &SiteRules, host: &str, kind: &PermissionKind) -> PermissionResponse {
    let Ok(rules) = rules.read() else { return PermissionResponse::Default; };
    let Some(perms) = rules.get(host) else { return PermissionResponse::Default; };
    let choice = match kind {
        PermissionKind::Camera => perms.camera,
        PermissionKind::Microphone => perms.microphone,
        PermissionKind::Geolocation => perms.location,
        PermissionKind::Notifications => perms.notifications,
        _ => return PermissionResponse::Default,
    };
    match choice {
        Permission::Allow => PermissionResponse::Allow,
        Permission::Block => PermissionResponse::Deny,
        Permission::Ask => PermissionResponse::Default,
    }
}

pub fn scheme_of(url: &str) -> &str {
    match url.split_once(':') {
        Some((scheme, _)) if !scheme.is_empty() && scheme.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.')) => scheme,
        _ => "",
    }
}

pub fn is_web(url: &str) -> bool { matches!(scheme_of(url), "http" | "https") }

/// Lower-case host of a web address (`None` for built-in pages, files and nonsense).
pub fn host_of(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") { return None; }
    parsed.host_str().map(str::to_ascii_lowercase)
}

/// Name of the built-in page a message or address belongs to: `patina://settings/x` -> `settings`.
/// This is the authority check for privileged messages, so it accepts only the exact scheme.
pub fn internal_page(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("patina://")?;
    let name = rest.split(['/', '?', '#']).next().unwrap_or("");
    (!name.is_empty() && name.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')).then_some(name)
}

pub fn respond_html(responder: RequestAsyncResponder, status: u16, html: String) {
    let response = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::REFERRER_POLICY, "no-referrer")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(header::X_FRAME_OPTIONS, "DENY")
        .header(header::CONTENT_SECURITY_POLICY, "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src https: http: data: blob:; font-src data:; frame-ancestors 'none'; base-uri 'none'; form-action 'none'")
        .body(html.into_bytes());
    if let Ok(response) = response { responder.respond(response); }
}

fn user_agent(settings: &Settings) -> Option<String> {
    if let Some(custom) = settings.custom_user_agent.as_ref().filter(|c| !c.trim().is_empty() && !c.contains(['\r', '\n'])) { return Some(custom.clone()); }
    #[cfg(target_os = "macos")]
    {
        // Without a Version/Safari suffix many sites treat a WKWebView as an unknown browser.
        // Follow the installed Safari so the claim matches the engine that is really running.
        let version = crate::macos::safari_version().unwrap_or_else(|| "18.6".into());
        settings.desktop_mode.then(|| format!("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/{version} Safari/605.1.15"))
    }
    #[cfg(target_os = "linux")]
    { settings.desktop_mode.then(|| "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.6 Safari/605.1.15".to_string()) }
    // WebView2 already identifies as current desktop Edge.
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    { None }
}

pub fn download_dir(settings: &Settings) -> Option<PathBuf> {
    settings.download_dir.as_ref().map(PathBuf::from).filter(|p| p.is_absolute() && p.is_dir())
        .or_else(dirs::download_dir)
        .or_else(|| crate::patina_config_dir().map(|p| p.join("Downloads")))
}

/// A file name that is safe to create, preferring the server's suggestion over the address.
pub fn safe_file_name(suggested: &str, url: &str) -> String {
    let from_url = || {
        let last = url::Url::parse(url).ok().and_then(|u| u.path_segments().and_then(|mut s| s.next_back().map(str::to_string))).unwrap_or_default();
        url::form_urlencoded::parse(format!("n={}", last.replace('+', "%2B").replace('&', "%26")).as_bytes()).next().map(|(_, v)| v.into_owned()).unwrap_or_default()
    };
    let clean = |raw: &str| {
        let last = raw.rsplit(['/', '\\']).next().unwrap_or("");
        let kept: String = last.chars()
            // Bidirectional overrides can make "exe.gpj" look like a picture.
            .filter(|c| !c.is_control() && !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
            .collect();
        let kept = kept.trim_matches([' ', '.']).to_string();
        let (stem, extension) = split_file_name(&kept);
        // Stay under the 255-byte file name limit without cutting the extension off.
        let mut stem = stem.to_string();
        while stem.len() + extension.len().min(40) > 200 { stem.pop(); }
        if extension.len() > 40 { stem } else { format!("{stem}{extension}") }
    };
    let name = clean(suggested);
    let name = if name.is_empty() || name.eq_ignore_ascii_case("unknown") { clean(&from_url()) } else { name };
    if name.is_empty() { "download".into() } else { name }
}

pub fn split_file_name(name: &str) -> (&str, &str) {
    for double in [".tar.gz", ".tar.xz", ".tar.bz2", ".tar.zst"] {
        if name.len() > double.len() && name.is_char_boundary(name.len() - double.len()) && name[name.len() - double.len()..].eq_ignore_ascii_case(double) {
            return name.split_at(name.len() - double.len());
        }
    }
    match name.rsplit_once('.') { Some((stem, _)) if !stem.is_empty() => name.split_at(stem.len()), _ => (name, "") }
}

pub fn unused_path(folder: &Path, name: &str) -> PathBuf {
    let (stem, extension) = split_file_name(name);
    let mut path = folder.join(name);
    let mut n = 1;
    while path.exists() { path = folder.join(format!("{stem} ({n}){extension}")); n += 1; }
    path
}

/// JSON that cannot end the inline script it is placed in.
pub fn script_json<T: serde::Serialize + ?Sized>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "null".into())
        .replace('&', "\\u0026").replace('<', "\\u003c").replace('>', "\\u003e")
        .replace('\u{2028}', "\\u2028").replace('\u{2029}', "\\u2029")
}

/// The ad blocker's page script (plus, outside macOS, its network layer with the host list).
/// `live`: for a page that is already open, just on or off. Pages can observe such a script
/// running, so it must not contain the list of paused sites.
pub fn adblock_script(settings: &Settings, live: Option<bool>) -> String {
    let allow: &[String] = if live.is_some() { &[] } else { &settings.adblock_allowlist };
    let options = script_json(&serde_json::json!({
        "cosmetic": settings.adblock_cosmetic, "youtube": settings.adblock_youtube, "strict": settings.adblock_strict,
        "allow": allow,
    }));
    let on = if live.unwrap_or(settings.adblock_enabled) { "true" } else { "false" };
    let mut script = include_str!("adblock.js").replace("__BLOCK_ENABLED__", on).replace("__BLOCK_OPTIONS__", &options);
    #[cfg(not(target_os = "macos"))]
    if settings.adblock_enabled {
        script.push('\n');
        script.push_str(&include_str!("adblock_network.js").replace("__BLOCK_ENABLED__", on).replace("__BLOCK_OPTIONS__", &options).replace("__UBLOCK_HOST_RULES__", &script_json(&crate::blocker::page_host_rules())));
    }
    script.push('\n');
    script
}

/// Blocks page APIs the engine does not route through the permission handler. Only sites with a
/// "Block" rule are listed, so nothing is injected for most people.
fn permission_script(rules: &BTreeMap<String, SitePerms>) -> Option<String> {
    let blocked: BTreeMap<&str, [bool; 2]> = rules.iter()
        .map(|(host, p)| (host.as_str(), [p.location == Permission::Block, p.notifications == Permission::Block]))
        .filter(|(_, b)| b[0] || b[1]).collect();
    if blocked.is_empty() { return None; }
    Some(format!(r#"(()=>{{const p={}[location.hostname.toLowerCase()];if(!p)return;
if(p[0]&&navigator.geolocation)for(const m of ['getCurrentPosition','watchPosition'])try{{navigator.geolocation[m]=(ok,fail)=>{{if(typeof fail==='function')queueMicrotask(()=>fail({{code:1,message:'User denied Geolocation',PERMISSION_DENIED:1,POSITION_UNAVAILABLE:2,TIMEOUT:3}}));return 0}}}}catch(_){{}}
if(p[1]&&window.Notification)try{{Notification.requestPermission=cb=>{{if(typeof cb==='function')cb('denied');return Promise.resolve('denied')}}}}catch(_){{}}
}})();"#, script_json(&blocked)))
}

fn crosshair_script(kind: &str) -> String {
    let shape = match kind {
        "dot" => "width:8px;height:8px;border-radius:50%;background:#e9f16b;",
        "ring" => "width:22px;height:22px;border:2px solid #e9f16b;border-radius:50%;",
        _ => "width:22px;height:22px;background:linear-gradient(#e9f16b,#e9f16b) center/2px 100% no-repeat,linear-gradient(#e9f16b,#e9f16b) center/100% 2px no-repeat;",
    };
    format!("addEventListener('DOMContentLoaded',()=>{{const s=document.createElement('style');s.textContent='html,body,body *{{cursor:none!important}}';const c=document.createElement('div');c.style.cssText='position:fixed;z-index:2147483647;pointer-events:none;left:0;top:0;{shape}filter:drop-shadow(0 0 2px #000);transform:translate(-100px,-100px)';document.documentElement.append(s,c);addEventListener('mousemove',e=>{{c.style.transform=`translate(calc(${{e.clientX}}px - 50%),calc(${{e.clientY}}px - 50%))`}},{{passive:true,capture:true}})}},{{once:true}});")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_exact_builtin_addresses_have_authority() {
        assert_eq!(internal_page("patina://settings"), Some("settings"));
        assert_eq!(internal_page("patina://settings/toolbar"), Some("settings"));
        assert_eq!(internal_page("patina://clear-data?x"), Some("clear-data"));
        for bad in ["https://patina//settings", "https://evil.test/patina://settings", "about:blank", "about:srcdoc", "PATINA://settings", "patina://", "patina://user@settings", "patina://settings:80", " patina://settings", "blob:patina://settings", "data:text/html,patina://settings"] {
            assert_eq!(internal_page(bad), None, "{bad}");
        }
    }

    #[test]
    fn download_names_use_the_server_suggestion_and_stay_safe() {
        assert_eq!(safe_file_name("Report final.pdf", "https://e.test/download?id=3"), "Report final.pdf");
        assert_eq!(safe_file_name("", "https://e.test/files/report%20final.pdf?token=x"), "report final.pdf");
        assert_eq!(safe_file_name("", "https://e.test/files/%2e%2e%2fsecret"), "secret");
        assert_eq!(safe_file_name("../../etc/passwd", "https://e.test/"), "passwd");
        assert_eq!(safe_file_name("Übersicht 日本.pdf", ""), "Übersicht 日本.pdf");
        assert_eq!(safe_file_name("photo\u{202e}gpj.exe", ""), "photogpj.exe");
        assert_eq!(safe_file_name("..", "https://e.test/"), "download");
        assert_eq!(safe_file_name("C++ notes.txt", ""), "C++ notes.txt");
        let long = safe_file_name(&format!("{}.pdf", "é".repeat(400)), "");
        assert!(long.len() <= 204 && long.ends_with(".pdf"));
    }

    #[test]
    fn duplicate_suffix_goes_before_the_extension() {
        assert_eq!(split_file_name("archive.tar.gz"), ("archive", ".tar.gz"));
        assert_eq!(split_file_name("a.b.txt"), ("a.b", ".txt"));
        assert_eq!(split_file_name("download"), ("download", ""));
        assert_eq!(split_file_name(".env"), (".env", ""));
    }

    #[test]
    fn permissions_follow_the_top_level_site_only() {
        let rules: SiteRules = Default::default();
        rules.write().unwrap().insert("meet.test".into(), SitePerms { camera: Permission::Allow, microphone: Permission::Block, ..Default::default() });
        assert!(matches!(decide_permission(&rules, "meet.test", &PermissionKind::Camera), PermissionResponse::Allow));
        assert!(matches!(decide_permission(&rules, "meet.test", &PermissionKind::Microphone), PermissionResponse::Deny));
        assert!(matches!(decide_permission(&rules, "evil.test", &PermissionKind::Camera), PermissionResponse::Default));
    }

    #[test]
    fn script_json_cannot_close_a_script() {
        assert!(!script_json("</script><b>&\u{2028}").contains(['<', '>', '&', '\u{2028}']));
    }

    #[test]
    fn schemes() {
        assert_eq!(scheme_of("mailto:a@b.c"), "mailto");
        assert_eq!(scheme_of("no scheme: here"), "");
        assert!(host_of("patina://settings").is_none() && host_of("https://EXAMPLE.com/x").as_deref() == Some("example.com"));
    }
}
