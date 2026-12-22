//! Native macOS layer: everything WKWebView and AppKit offer that wry does not
//! expose. Main thread only.
//!
//! wry installs its own navigation/UI/download delegates. We wrap each one in a
//! proxy that implements the extra callbacks and forwards everything else, so
//! wry keeps working unchanged.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::ffi::{c_char, c_int, c_void, CString};
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::ptr::{null_mut, NonNull};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use block2::{Block, RcBlock};
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{
    define_class, msg_send, sel, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, Message,
};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSApplication, NSApplicationWillFinishLaunchingNotification,
    NSBitmapImageFileType, NSBitmapImageRep, NSColor, NSControlStateValueOff,
    NSControlStateValueOn, NSDeviceRGBColorSpace, NSEvent, NSEventModifierFlags, NSGraphicsContext,
    NSImage, NSMenu, NSMenuItem, NSModalResponse, NSPDFImageRep, NSPasteboard,
    NSPasteboardTypeString, NSRectFill, NSSecureTextField, NSTextField, NSView, NSWindow,
    NSWorkspace,
};
use objc2_foundation::{
    ns_string, NSAppleEventDescriptor, NSAppleEventManager, NSArray, NSBundle, NSComparisonResult,
    NSData, NSDictionary, NSError, NSKeyValueObservingOptions, NSNotification,
    NSNotificationCenter, NSObjectNSKeyValueObserverRegistration, NSOperationQueue, NSPoint,
    NSProgress, NSRect, NSSize, NSString, NSThread, NSURLAuthenticationChallenge,
    NSURLAuthenticationMethodHTTPBasic, NSURLAuthenticationMethodHTTPDigest,
    NSURLAuthenticationMethodNTLM, NSURLCredential, NSURLCredentialPersistence, NSURLErrorDomain,
    NSURLResponse, NSURLSessionAuthChallengeDisposition, NSURL,
};
use objc2_web_kit::{
    WKContentRuleList, WKContentRuleListStore, WKDownload, WKDownloadDelegate, WKFrameInfo,
    WKNavigation, WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate,
    WKNavigationResponse, WKNavigationType, WKUIDelegate, WKWebView, WKWebViewConfiguration,
    WKWindowFeatures,
};
use wry::WebViewExtMacOS;

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

/// Per-tab callbacks. They run on the main thread, straight from WebKit, so they
/// should only post an event and return.
pub struct Hooks {
    /// The document URL changed (also for pushState / replaceState).
    pub on_url: Box<dyn Fn(String)>,
    /// (can go back, can go forward)
    pub on_nav: Box<dyn Fn(bool, bool)>,
    /// 0..1. Always ends with 1.0, even when a load is stopped or fails.
    pub on_progress: Box<dyn Fn(f64)>,
    pub on_audio: Box<dyn Fn(bool)>,
    pub on_fail: Box<dyn Fn(LoadError)>,
    /// The web content process died; the view is blank until reloaded.
    pub on_crash: Box<dyn Fn()>,
    /// Keeps working after the tab is closed, until its downloads end.
    pub on_download: Box<dyn Fn(DownloadEvent)>,
    /// (url, open in background)
    pub on_open_tab: Box<dyn Fn(String, bool)>,
    /// The page called window.close().
    pub on_close: Box<dyn Fn()>,
}

#[derive(Clone, Debug)]
pub struct LoadError {
    pub url: String,
    pub code: i64,
    pub domain: String,
    pub message: String,
    pub is_cert: bool,
    /// True when part of the page was already shown (the connection dropped
    /// midway); callers normally keep the page instead of replacing it.
    pub committed: bool,
}

impl LoadError {
    /// Not a failure: the load was stopped, replaced by another one, or became a download.
    pub fn cancelled(&self) -> bool {
        match self.domain.as_str() {
            "NSURLErrorDomain" => self.code == -999,
            "WebKitErrorDomain" => self.code == 102 || self.code == 204,
            _ => false,
        }
    }
}

#[derive(Clone, Debug)]
pub enum DownloadEvent {
    /// Sent right before wry's download-started handler runs for the same URL.
    Started { id: u64, url: String },
    Finished { id: u64, success: bool },
    /// `total` is 0 when the server did not say. At most ten per second.
    Progress {
        id: u64,
        received: u64,
        total: u64,
    },
}

pub enum MenuItem {
    Action {
        id: String,
        label: String,
        checked: bool,
        enabled: bool,
    },
    Submenu(String, Vec<MenuItem>),
    Separator,
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn mtm() -> MainThreadMarker {
    MainThreadMarker::new().expect("macos.rs must be used on the main thread")
}

fn ns(text: &str) -> Retained<NSString> {
    NSString::from_str(text)
}

/// The WKWebView behind a wry view.
fn web(view: &wry::WebView) -> Retained<WKWebView> {
    Retained::into_super(view.webview())
}

fn url_string(url: Option<Retained<NSURL>>) -> Option<String> {
    url.and_then(|url| url.absoluteString())
        .map(|s| s.to_string())
}

fn responds(object: &AnyObject, selector: Sel) -> bool {
    unsafe { msg_send![object, respondsToSelector: selector] }
}

/// Text from a page, shortened so that it cannot fill the screen.
fn clip(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

/// A main-thread value carried through a worker thread without being used there.
struct MainOnly<T>(T);
unsafe impl<T> Send for MainOnly<T> {}
impl<T> MainOnly<T> {
    fn get(self) -> T {
        self.0
    }
}

fn run_on_main(work: impl FnOnce() + Send + 'static) {
    let work = Cell::new(Some(work));
    let block = RcBlock::new(move || {
        if let Some(work) = work.take() {
            work();
        }
    });
    unsafe { NSOperationQueue::mainQueue().addOperationWithBlock(&block) };
}

/// A WebKit completion handler. WebKit raises an exception when one is dropped
/// uncalled or called twice, so this calls it exactly once whatever happens.
struct Reply<T> {
    send: Option<Box<dyn FnOnce(T)>>,
    fallback: fn() -> T,
}

impl<T> Reply<T> {
    fn new(fallback: fn() -> T, send: impl FnOnce(T) + 'static) -> Self {
        Self {
            send: Some(Box::new(send)),
            fallback,
        }
    }

    fn send(mut self, value: T) {
        if let Some(send) = self.send.take() {
            send(value);
        }
    }
}

impl<T> Drop for Reply<T> {
    fn drop(&mut self) {
        if let Some(send) = self.send.take() {
            send((self.fallback)());
        }
    }
}

// ---------------------------------------------------------------------------
// Page dialogs (sheets on the tab's window)
// ---------------------------------------------------------------------------

type Finish = Rc<RefCell<Option<Box<dyn FnOnce(NSModalResponse)>>>>;

struct Sheet {
    id: u64,
    alert: Retained<NSAlert>,
    window: Retained<NSWindow>,
    finish: Finish,
}

const CANCELLED: NSModalResponse = 0;
const SPAM_WINDOW: Duration = Duration::from_secs(10);

#[derive(Default)]
struct Dialogs {
    sheets: RefCell<Vec<Sheet>>,
    next_id: Cell<u64>,
    last_shown: Cell<Option<Instant>>,
    suppressed: Cell<bool>,
    host: RefCell<String>,
}

impl Dialogs {
    /// Show `alert` as a sheet. `finish` always runs exactly once, also when the
    /// tab closes first or the view has no window to show the sheet on.
    fn show(
        self: &Rc<Self>,
        view: &WKWebView,
        alert: Retained<NSAlert>,
        finish: impl FnOnce(NSModalResponse) + 'static,
    ) {
        let Some(window) = view.window() else {
            finish(CANCELLED);
            return;
        };
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        let finish: Finish = Rc::new(RefCell::new(Some(Box::new(finish))));
        self.sheets.borrow_mut().push(Sheet {
            id,
            alert: alert.clone(),
            window: window.clone(),
            finish: finish.clone(),
        });
        let dialogs: Weak<Self> = Rc::downgrade(self);
        let block = RcBlock::new(move |response: NSModalResponse| {
            let sheet = dialogs.upgrade().and_then(|dialogs| {
                let mut sheets = dialogs.sheets.borrow_mut();
                let index = sheets.iter().position(|sheet| sheet.id == id)?;
                Some(sheets.remove(index))
            });
            let run = finish.borrow_mut().take();
            if let Some(run) = run {
                run(response);
            }
            drop(sheet);
        });
        alert.beginSheetModalForWindow_completionHandler(&window, Some(&block));
    }

    fn close_all(&self) {
        let sheets = std::mem::take(&mut *self.sheets.borrow_mut());
        for sheet in sheets {
            let run = sheet.finish.borrow_mut().take();
            if let Some(run) = run {
                run(CANCELLED);
            }
            sheet
                .window
                .endSheet_returnCode(&sheet.alert.window(), CANCELLED);
        }
    }

    /// A page on another host starts with a clean slate.
    fn navigated(&self, host: String) {
        if *self.host.borrow() != host {
            *self.host.borrow_mut() = host;
            self.suppressed.set(false);
            self.last_shown.set(None);
        }
    }

    /// Alert for a page's own dialog, or None once the user silenced the page.
    fn page_alert(
        &self,
        view: &WKWebView,
        frame: &WKFrameInfo,
        message: &str,
        buttons: &[&str],
    ) -> Option<Retained<NSAlert>> {
        if self.suppressed.get() {
            return None;
        }
        let repeated = self
            .last_shown
            .get()
            .is_some_and(|last| last.elapsed() < SPAM_WINDOW);
        let origin = unsafe { frame.securityOrigin() };
        let (scheme, host, port) = unsafe {
            (
                origin.protocol().to_string(),
                origin.host().to_string(),
                origin.port(),
            )
        };
        let who = if scheme == "patina" {
            "Patina".to_owned()
        } else if host.is_empty() {
            "This page".to_owned()
        } else if port > 0 {
            format!("{host}:{port}")
        } else {
            host
        };
        let place = if !unsafe { frame.isMainFrame() } {
            format!("An embedded page at {who} says")
        } else if view.isHiddenOrHasHiddenAncestor() {
            format!("{who} (in a background tab) says")
        } else {
            format!("{who} says")
        };
        let alert = new_alert(&place, &clip(message, 2000), buttons);
        if repeated {
            alert.setShowsSuppressionButton(true);
            if let Some(button) = alert.suppressionButton() {
                button.setTitle(ns_string!("Don’t let this page show more dialogs"));
            }
        }
        Some(alert)
    }

    /// Record how a page dialog ended.
    fn page_alert_done(&self, alert: &NSAlert) {
        self.last_shown.set(Some(Instant::now()));
        let silence = alert.showsSuppressionButton()
            && alert
                .suppressionButton()
                .is_some_and(|b| b.state() == NSControlStateValueOn);
        if silence {
            self.suppressed.set(true);
        }
    }
}

fn new_alert(title: &str, message: &str, buttons: &[&str]) -> Retained<NSAlert> {
    let alert = NSAlert::new(mtm());
    alert.setMessageText(&ns(title));
    alert.setInformativeText(&ns(message));
    for (index, label) in buttons.iter().enumerate() {
        let button = alert.addButtonWithTitle(&ns(label));
        if index == 1 {
            button.setKeyEquivalent(ns_string!("\u{1b}"));
        }
    }
    alert
}

fn text_field_for(alert: &NSAlert, default: &str) -> Retained<NSTextField> {
    let field = NSTextField::textFieldWithString(&ns(default), mtm());
    field.setFrame(NSRect::new(
        NSPoint::new(0.0, 0.0),
        NSSize::new(280.0, 24.0),
    ));
    alert.setAccessoryView(Some(&field));
    alert.layout();
    alert.window().setInitialFirstResponder(Some(&field));
    field
}

/// User name and password form for HTTP authentication.
fn login_fields(alert: &NSAlert, user: &str) -> (Retained<NSTextField>, Retained<NSTextField>) {
    let mtm = mtm();
    let name = NSTextField::textFieldWithString(&ns(user), mtm);
    name.setPlaceholderString(Some(ns_string!("User name")));
    name.setFrame(NSRect::new(
        NSPoint::new(0.0, 32.0),
        NSSize::new(280.0, 24.0),
    ));
    let password: Retained<NSTextField> = Retained::into_super(NSSecureTextField::new(mtm));
    password.setPlaceholderString(Some(ns_string!("Password")));
    password.setFrame(NSRect::new(
        NSPoint::new(0.0, 0.0),
        NSSize::new(280.0, 24.0),
    ));
    let form = NSView::initWithFrame(
        NSView::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(280.0, 56.0)),
    );
    form.addSubview(&name);
    form.addSubview(&password);
    unsafe {
        name.setNextKeyView(Some(&password));
        password.setNextKeyView(Some(&name));
    }
    alert.setAccessoryView(Some(&form));
    alert.layout();
    let first = if user.is_empty() { &name } else { &password };
    alert.window().setInitialFirstResponder(Some(first));
    (name, password)
}

// ---------------------------------------------------------------------------
// Per-view state shared by the proxies
// ---------------------------------------------------------------------------

struct Shared {
    /// Emptied when the tab goes away, which turns every callback into a no-op.
    hooks: RefCell<Option<Rc<Hooks>>>,
    dialogs: Rc<Dialogs>,
    /// The page on screen is one of Patina's own.
    shows_builtin: Cell<bool>,
}

impl Shared {
    fn hooks(&self) -> Option<Rc<Hooks>> {
        self.hooks.borrow().clone()
    }
}

struct ProxyIvars {
    /// wry's delegate.
    inner: Retained<AnyObject>,
    shared: Rc<Shared>,
}

// ---------------------------------------------------------------------------
// Navigation delegate proxy
// ---------------------------------------------------------------------------

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "PatinaNavigationProxy"]
    #[ivars = ProxyIvars]
    struct NavigationProxy;

    impl NavigationProxy {
        #[unsafe(method(respondsToSelector:))]
        fn responds_to_selector(&self, selector: Sel) -> bool {
            let own: bool = unsafe { msg_send![super(self), respondsToSelector: selector] };
            own || responds(&self.ivars().inner, selector)
        }

        #[unsafe(method(forwardingTargetForSelector:))]
        fn forwarding_target(&self, _selector: Sel) -> *mut AnyObject {
            Retained::as_ptr(&self.ivars().inner).cast_mut()
        }

        // WebKit SPI: "Download Linked File" / "Download Image" in the page's
        // context menu do nothing unless this exists.
        #[unsafe(method(_webView:contextMenuDidCreateDownload:))]
        fn context_menu_download(&self, view: &WKWebView, download: &WKDownload) {
            // wry only hands out its download delegate through this method and
            // ignores the action, but the argument must not be nil. A bare
            // WKNavigationAction must never be deallocated, hence one for good.
            thread_local! {
                static ACTION: std::mem::ManuallyDrop<Retained<WKNavigationAction>> =
                    std::mem::ManuallyDrop::new(unsafe { WKNavigationAction::new(mtm()) });
            }
            ACTION.with(|action| {
                let action: &WKNavigationAction = action;
                self.became_download(view, action, download);
            });
        }
    }

    unsafe impl NSObjectProtocol for NavigationProxy {}

    unsafe impl WKNavigationDelegate for NavigationProxy {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide_policy(
            &self,
            view: &WKWebView,
            action: &WKNavigationAction,
            handler: &Block<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            let from_builtin = self.ivars().shared.shows_builtin.get();
            if intrudes_on_builtin(view, action, from_builtin) {
                handler.call((WKNavigationActionPolicy::Cancel,));
                return;
            }
            if let Some((url, background)) = wants_new_tab(view, action, from_builtin) {
                handler.call((WKNavigationActionPolicy::Cancel,));
                if let Some(hooks) = self.ivars().shared.hooks() {
                    (hooks.on_open_tab)(url, background);
                }
                return;
            }
            let inner = &*self.ivars().inner;
            unsafe {
                msg_send![
                    inner,
                    webView: view,
                    decidePolicyForNavigationAction: action,
                    decisionHandler: handler,
                ]
            }
        }

        #[unsafe(method(webView:didCommitNavigation:))]
        fn did_commit(&self, view: &WKWebView, navigation: Option<&WKNavigation>) {
            let url = unsafe { view.URL() };
            self.ivars().shared.shows_builtin.set(is_builtin(url.as_deref()));
            let host = url.and_then(|url| url.host());
            self.ivars()
                .shared
                .dialogs
                .navigated(host.map(|host| host.to_string()).unwrap_or_default());
            let inner = &*self.ivars().inner;
            unsafe { msg_send![inner, webView: view, didCommitNavigation: navigation] }
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn did_fail_provisional(
            &self,
            view: &WKWebView,
            _navigation: Option<&WKNavigation>,
            error: &NSError,
        ) {
            self.failed(view, error, false);
        }

        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn did_fail(
            &self,
            view: &WKWebView,
            _navigation: Option<&WKNavigation>,
            error: &NSError,
        ) {
            self.failed(view, error, true);
        }

        #[unsafe(method(webView:navigationAction:didBecomeDownload:))]
        fn action_did_become_download(
            &self,
            view: &WKWebView,
            action: &WKNavigationAction,
            download: &WKDownload,
        ) {
            self.became_download(view, action, download);
        }

        #[unsafe(method(webView:navigationResponse:didBecomeDownload:))]
        fn response_did_become_download(
            &self,
            view: &WKWebView,
            response: &WKNavigationResponse,
            download: &WKDownload,
        ) {
            let inner = &*self.ivars().inner;
            let _: () = unsafe {
                msg_send![
                    inner,
                    webView: view,
                    navigationResponse: response,
                    didBecomeDownload: download,
                ]
            };
            track_download(download, &self.ivars().shared);
        }

        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn process_terminated(&self, view: &WKWebView) {
            let shared = self.ivars().shared.clone();
            // The page that asked is gone; nobody is waiting for these answers.
            shared.dialogs.close_all();
            let inner = &*self.ivars().inner;
            let _: () = unsafe { msg_send![inner, webViewWebContentProcessDidTerminate: view] };
            if let Some(hooks) = shared.hooks() {
                (hooks.on_crash)();
            }
        }

        #[unsafe(method(webView:didReceiveAuthenticationChallenge:completionHandler:))]
        fn authentication_challenge(
            &self,
            view: &WKWebView,
            challenge: &NSURLAuthenticationChallenge,
            handler: &Block<dyn Fn(NSURLSessionAuthChallengeDisposition, *mut NSURLCredential)>,
        ) {
            let space = challenge.protectionSpace();
            let method = space.authenticationMethod();
            let asks_password = unsafe {
                [
                    NSURLAuthenticationMethodHTTPBasic,
                    NSURLAuthenticationMethodHTTPDigest,
                    NSURLAuthenticationMethodNTLM,
                ]
            }
            .iter()
            .any(|known| method.isEqualToString(known));
            // Everything else, certificates in particular, gets the system's
            // verdict. There is deliberately no way to accept a bad certificate.
            if !asks_password {
                handler.call((
                    NSURLSessionAuthChallengeDisposition::PerformDefaultHandling,
                    null_mut(),
                ));
                return;
            }

            let handler = handler.copy();
            let reply = Reply::<Option<Retained<NSURLCredential>>>::new(
                || None,
                move |credential| match credential {
                    Some(credential) => handler.call((
                        NSURLSessionAuthChallengeDisposition::UseCredential,
                        Retained::as_ptr(&credential).cast_mut(),
                    )),
                    // Shows the server's own "401" page.
                    None => handler.call((
                        NSURLSessionAuthChallengeDisposition::RejectProtectionSpace,
                        null_mut(),
                    )),
                },
            );

            let host = space.host().to_string();
            let who = if space.isProxy() {
                format!("the proxy {host}:{}", space.port())
            } else {
                format!("{host}:{}", space.port())
            };
            let mut message = String::new();
            if challenge.previousFailureCount() > 0 {
                message.push_str("That user name or password was not accepted.\n");
            }
            if let Some(realm) = space.realm().filter(|realm| realm.length() > 0) {
                message.push_str(&format!("The site says: “{}”\n", clip(&realm.to_string(), 200)));
            }
            if !space.receivesCredentialSecurely() {
                message.push_str("Your password will be sent without encryption.");
            }
            let user = challenge
                .proposedCredential()
                .and_then(|credential| credential.user())
                .map(|user| user.to_string())
                .unwrap_or_default();
            let alert =
                new_alert(&format!("Sign in to {who}"), message.trim_end(), &["Sign In", "Cancel"]);
            let (name, password) = login_fields(&alert, &user);
            self.ivars().shared.dialogs.show(view, alert, move |response| {
                let credential = (response == NSAlertFirstButtonReturn).then(|| {
                    NSURLCredential::credentialWithUser_password_persistence(
                        &name.stringValue(),
                        &password.stringValue(),
                        NSURLCredentialPersistence::ForSession,
                    )
                });
                reply.send(credential);
            });
        }
    }
);

impl NavigationProxy {
    fn became_download(
        &self,
        view: &WKWebView,
        action: &WKNavigationAction,
        download: &WKDownload,
    ) {
        let inner = &*self.ivars().inner;
        let _: () = unsafe {
            msg_send![inner, webView: view, navigationAction: action, didBecomeDownload: download]
        };
        track_download(download, &self.ivars().shared);
    }

    fn failed(&self, view: &WKWebView, error: &NSError, committed: bool) {
        let code = error.code() as i64;
        let domain = error.domain().to_string();
        let info = error.userInfo();
        let failing = info
            .objectForKey(ns_string!("NSErrorFailingURLStringKey"))
            .and_then(|value| value.downcast::<NSString>().ok())
            .map(|url| url.to_string());
        let url = failing
            .or_else(|| url_string(unsafe { view.URL() }))
            .unwrap_or_default();
        let is_url_error = unsafe { error.domain().isEqualToString(NSURLErrorDomain) };
        if let Some(hooks) = self.ivars().shared.hooks() {
            (hooks.on_fail)(LoadError {
                url,
                code,
                domain,
                message: error.localizedDescription().to_string(),
                // Expired, untrusted, unknown root, not yet valid.
                is_cert: is_url_error && (-1204..=-1201).contains(&code),
                committed,
            });
        }
    }
}

fn is_builtin(url: Option<&NSURL>) -> bool {
    url.and_then(|url| url.scheme())
        .is_some_and(|scheme| scheme.to_string().eq_ignore_ascii_case("patina"))
}

/// Whether a website tries to go to a `patina:` page. Only Patina itself, its
/// own pages, and Back/Forward/Reload may do that. (WebKit already keeps web
/// pages away from `file:`.)
///
/// WebKit's `sourceFrame` is stale after a load the app started, and
/// `_isUserInitiated` is false for a meta refresh, so neither can decide this.
/// What does differ: for a load the app started, the view's URL is already the
/// target here, while for one the page started it is still the page.
fn intrudes_on_builtin(view: &WKWebView, action: &WKNavigationAction, from_builtin: bool) -> bool {
    let target = unsafe { action.request() }.URL();
    if !is_builtin(target.as_deref()) {
        return false;
    }
    // A server redirect also updates the view's URL first, so it goes first.
    if responds(action, sel!(_isRedirect)) {
        let redirect: bool = unsafe { msg_send![action, _isRedirect] };
        if redirect {
            return true;
        }
    }
    let kind = unsafe { action.navigationType() };
    if from_builtin || kind == WKNavigationType::BackForward || kind == WKNavigationType::Reload {
        return false;
    }
    let main_frame = unsafe { action.targetFrame() }.is_some_and(|f| unsafe { f.isMainFrame() });
    let by_app = main_frame && url_string(target) == url_string(unsafe { view.URL() });
    !by_app
}

/// Cmd-click and middle-click on a link: the URL to open and whether the new
/// tab stays in the background (Shift brings it to the front).
fn wants_new_tab(
    view: &WKWebView,
    action: &WKNavigationAction,
    from_builtin: bool,
) -> Option<(String, bool)> {
    let (kind, flags, button) = unsafe {
        (
            action.navigationType(),
            action.modifierFlags(),
            action.buttonNumber(),
        )
    };
    if kind != WKNavigationType::LinkActivated {
        return None;
    }
    let middle = button == MIDDLE_BUTTON;
    if !middle && !flags.contains(NSEventModifierFlags::Command) {
        return None;
    }
    // A script can fake a Cmd-click; only a real one may open tabs.
    if responds(action, sel!(_isUserInitiated)) {
        let by_user: bool = unsafe { msg_send![action, _isUserInitiated] };
        if !by_user {
            return None;
        }
    }
    let url = unsafe { action.request() }.URL()?;
    let scheme = url.scheme()?.to_string().to_ascii_lowercase();
    let allowed = match scheme.as_str() {
        "http" | "https" => true,
        // Local and built-in pages may only be opened from their own kind.
        "patina" => from_builtin,
        "file" => unsafe { view.URL() }
            .and_then(|current| current.scheme())
            .is_some_and(|current| current.to_string().eq_ignore_ascii_case(&scheme)),
        _ => false,
    };
    if !allowed {
        return None;
    }
    let background = !flags.contains(NSEventModifierFlags::Shift);
    Some((url.absoluteString()?.to_string(), background))
}

/// WebKit numbers buttons as bits: 1 left, 2 right, 4 middle.
const MIDDLE_BUTTON: isize = 4;

// ---------------------------------------------------------------------------
// UI delegate proxy
// ---------------------------------------------------------------------------

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "PatinaUIProxy"]
    #[ivars = ProxyIvars]
    struct UiProxy;

    impl UiProxy {
        #[unsafe(method(respondsToSelector:))]
        fn responds_to_selector(&self, selector: Sel) -> bool {
            let own: bool = unsafe { msg_send![super(self), respondsToSelector: selector] };
            own || responds(&self.ivars().inner, selector)
        }

        #[unsafe(method(forwardingTargetForSelector:))]
        fn forwarding_target(&self, _selector: Sel) -> *mut AnyObject {
            Retained::as_ptr(&self.ivars().inner).cast_mut()
        }

        // WebKit SPI; without it WebKit leaves the page without asking.
        #[unsafe(method(_webView:runBeforeUnloadConfirmPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn before_unload(
            &self,
            view: &WKWebView,
            _message: &NSString,
            _frame: &WKFrameInfo,
            handler: &Block<dyn Fn(Bool)>,
        ) {
            let handler = handler.copy();
            let reply = Reply::new(|| true, move |leave: bool| handler.call((Bool::new(leave),)));
            let dialogs = &self.ivars().shared.dialogs;
            if dialogs.suppressed.get() {
                return reply.send(true);
            }
            let alert = new_alert(
                "Leave this page?",
                "Changes you made may not be saved.",
                &["Leave", "Stay"],
            );
            dialogs.show(view, alert, move |response| {
                reply.send(response == NSAlertFirstButtonReturn);
            });
        }
    }

    unsafe impl NSObjectProtocol for UiProxy {}

    unsafe impl WKUIDelegate for UiProxy {
        #[unsafe(method(webViewDidClose:))]
        fn did_close(&self, _view: &WKWebView) {
            if let Some(hooks) = self.ivars().shared.hooks() {
                (hooks.on_close)();
            }
        }

        // wry unwraps the window, its screen and the URL here; when one is
        // missing that would abort the whole browser. Everything else is wry's.
        #[unsafe(method_id(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
        fn create_web_view(
            &self,
            view: &WKWebView,
            configuration: &WKWebViewConfiguration,
            action: &WKNavigationAction,
            features: &WKWindowFeatures,
        ) -> Option<Retained<WKWebView>> {
            self.create(view, configuration, action, features)
        }

        #[unsafe(method(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn alert(
            &self,
            view: &WKWebView,
            message: &NSString,
            frame: &WKFrameInfo,
            handler: &Block<dyn Fn()>,
        ) {
            let handler = handler.copy();
            let reply = Reply::new(|| (), move |()| handler.call(()));
            let dialogs = self.ivars().shared.dialogs.clone();
            let Some(alert) = dialogs.page_alert(view, frame, &message.to_string(), &["OK"]) else {
                return reply.send(());
            };
            let shown = alert.clone();
            dialogs.clone().show(view, alert, move |_| {
                dialogs.page_alert_done(&shown);
                reply.send(());
            });
        }

        #[unsafe(method(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn confirm(
            &self,
            view: &WKWebView,
            message: &NSString,
            frame: &WKFrameInfo,
            handler: &Block<dyn Fn(Bool)>,
        ) {
            let handler = handler.copy();
            let reply = Reply::new(|| false, move |ok: bool| handler.call((Bool::new(ok),)));
            let dialogs = self.ivars().shared.dialogs.clone();
            let buttons = ["OK", "Cancel"];
            let Some(alert) = dialogs.page_alert(view, frame, &message.to_string(), &buttons) else {
                return reply.send(false);
            };
            let shown = alert.clone();
            dialogs.clone().show(view, alert, move |response| {
                dialogs.page_alert_done(&shown);
                reply.send(response == NSAlertFirstButtonReturn);
            });
        }

        #[unsafe(method(webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:))]
        fn prompt(
            &self,
            view: &WKWebView,
            message: &NSString,
            default: Option<&NSString>,
            frame: &WKFrameInfo,
            handler: &Block<dyn Fn(*mut NSString)>,
        ) {
            let handler = handler.copy();
            let reply = Reply::<Option<Retained<NSString>>>::new(
                || None,
                move |text| {
                    let text = text.as_ref().map_or(null_mut(), |t| Retained::as_ptr(t).cast_mut());
                    handler.call((text,));
                },
            );
            let dialogs = self.ivars().shared.dialogs.clone();
            let buttons = ["OK", "Cancel"];
            let Some(alert) = dialogs.page_alert(view, frame, &message.to_string(), &buttons) else {
                return reply.send(None);
            };
            let default = default.map(|text| text.to_string()).unwrap_or_default();
            let field = text_field_for(&alert, &clip(&default, 10_000));
            let shown = alert.clone();
            dialogs.clone().show(view, alert, move |response| {
                dialogs.page_alert_done(&shown);
                reply.send((response == NSAlertFirstButtonReturn).then(|| field.stringValue()));
            });
        }
    }
);

impl UiProxy {
    fn create(
        &self,
        view: &WKWebView,
        configuration: &WKWebViewConfiguration,
        action: &WKNavigationAction,
        features: &WKWindowFeatures,
    ) -> Option<Retained<WKWebView>> {
        let target = unsafe { action.request() }.URL();
        if is_builtin(target.as_deref()) && !self.ivars().shared.shows_builtin.get() {
            return None;
        }
        let url = url_string(target)?;
        if view.window().and_then(|window| window.screen()).is_none() {
            if let Some(hooks) = self.ivars().shared.hooks() {
                if url.starts_with("http:") || url.starts_with("https:") {
                    (hooks.on_open_tab)(url, false);
                }
            }
            return None;
        }
        let inner = &*self.ivars().inner;
        unsafe {
            msg_send![
                inner,
                webView: view,
                createWebViewWithConfiguration: configuration,
                forNavigationAction: action,
                windowFeatures: features,
            ]
        }
    }
}

// ---------------------------------------------------------------------------
// Key-value observation of the web view
// ---------------------------------------------------------------------------

const OBSERVED: [&str; 6] = [
    "URL",
    "estimatedProgress",
    "loading",
    "canGoBack",
    "canGoForward",
    "_isPlayingAudio",
];

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "PatinaViewObserver"]
    #[ivars = Rc<Shared>]
    struct ViewObserver;

    impl ViewObserver {
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn observe(
            &self,
            key: Option<&NSString>,
            object: Option<&AnyObject>,
            _change: Option<&AnyObject>,
            _context: *mut c_void,
        ) {
            let view = object.and_then(|object| object.downcast_ref::<WKWebView>());
            let (Some(key), Some(view), Some(hooks)) = (key, view, self.ivars().hooks()) else {
                return;
            };
            unsafe {
                match key.to_string().as_str() {
                    "URL" => {
                        if let Some(url) = url_string(view.URL()) {
                            (hooks.on_url)(url);
                        }
                    }
                    "estimatedProgress" => (hooks.on_progress)(view.estimatedProgress()),
                    "loading" => {
                        if !view.isLoading() {
                            (hooks.on_progress)(1.0);
                        }
                    }
                    "canGoBack" | "canGoForward" => {
                        (hooks.on_nav)(view.canGoBack(), view.canGoForward());
                    }
                    "_isPlayingAudio" => {
                        let playing: bool = msg_send![view, _isPlayingAudio];
                        (hooks.on_audio)(playing);
                    }
                    _ => {}
                }
            }
        }
    }

    unsafe impl NSObjectProtocol for ViewObserver {}
);

// ---------------------------------------------------------------------------
// attach
// ---------------------------------------------------------------------------

/// Everything `attach` installed on a view. Keep it exactly as long as the tab:
/// it also keeps the WKWebView itself alive.
pub struct Attached {
    view: Retained<WKWebView>,
    shared: Rc<Shared>,
    navigation: Option<Retained<NavigationProxy>>,
    ui: Option<Retained<UiProxy>>,
    observer: Retained<ViewObserver>,
    observed: Vec<&'static str>,
}

/// Works at any time after the view was built, also before its first load.
pub fn attach(view: &wry::WebView, hooks: Hooks) -> Attached {
    let mtm = mtm();
    let view = web(view);
    let shared = Rc::new(Shared {
        hooks: RefCell::new(Some(Rc::new(hooks))),
        dialogs: Rc::default(),
        shows_builtin: Cell::new(
            !unsafe { view.isLoading() } && is_builtin(unsafe { view.URL() }.as_deref()),
        ),
    });

    // WebKit asks respondsToSelector: once, when a delegate is set.
    let navigation = unsafe { view.navigationDelegate() }.map(|inner| {
        let ivars = ProxyIvars {
            inner: inner.into(),
            shared: shared.clone(),
        };
        let proxy = NavigationProxy::alloc(mtm).set_ivars(ivars);
        let proxy: Retained<NavigationProxy> = unsafe { msg_send![super(proxy), init] };
        unsafe { view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*proxy))) };
        proxy
    });
    let ui = unsafe { view.UIDelegate() }.map(|inner| {
        let ivars = ProxyIvars {
            inner: inner.into(),
            shared: shared.clone(),
        };
        let proxy = UiProxy::alloc(mtm).set_ivars(ivars);
        let proxy: Retained<UiProxy> = unsafe { msg_send![super(proxy), init] };
        unsafe { view.setUIDelegate(Some(ProtocolObject::from_ref(&*proxy))) };
        proxy
    });

    let observer = ViewObserver::alloc(mtm).set_ivars(shared.clone());
    let observer: Retained<ViewObserver> = unsafe { msg_send![super(observer), init] };
    let observed = OBSERVED
        .into_iter()
        .filter(|key| {
            if key.starts_with('_') && !responds(&view, sel!(_isPlayingAudio)) {
                return false;
            }
            objc2::exception::catch(AssertUnwindSafe(|| unsafe {
                view.addObserver_forKeyPath_options_context(
                    &observer,
                    &ns(key),
                    NSKeyValueObservingOptions::New,
                    null_mut(),
                );
            }))
            .is_ok()
        })
        .collect();

    Attached {
        view,
        shared,
        navigation,
        ui,
        observer,
        observed,
    }
}

impl Drop for Attached {
    fn drop(&mut self) {
        // First, so nothing below can call back into a tab that is going away.
        let hooks = self.shared.hooks.borrow_mut().take();
        for key in &self.observed {
            let _ = objc2::exception::catch(AssertUnwindSafe(|| unsafe {
                self.view
                    .removeObserver_forKeyPath(&self.observer, &ns(key));
            }));
        }
        self.shared.dialogs.close_all();
        // Hand the view back to wry's own delegates.
        unsafe {
            if let Some(proxy) = &self.navigation {
                let inner = Retained::as_ptr(&proxy.ivars().inner);
                let _: () = msg_send![&*self.view, setNavigationDelegate: inner];
            }
            if let Some(proxy) = &self.ui {
                let inner = Retained::as_ptr(&proxy.ivars().inner);
                let _: () = msg_send![&*self.view, setUIDelegate: inner];
            }
        }
        drop(hooks);
    }
}

// ---------------------------------------------------------------------------
// Downloads
// ---------------------------------------------------------------------------

struct DownloadIvars {
    id: u64,
    /// wry's download delegate. Held here because WKDownload does not retain it,
    /// and a download must outlive the tab that started it.
    inner: Retained<AnyObject>,
    hooks: Rc<Hooks>,
}

struct ActiveDownload {
    download: Retained<WKDownload>,
    proxy: Retained<DownloadProxy>,
    progress: Retained<NSProgress>,
    observer: Retained<ProgressObserver>,
}

thread_local! {
    static DOWNLOADS: RefCell<HashMap<u64, ActiveDownload>> = RefCell::default();
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "PatinaDownloadProxy"]
    #[ivars = DownloadIvars]
    struct DownloadProxy;

    impl DownloadProxy {
        #[unsafe(method(respondsToSelector:))]
        fn responds_to_selector(&self, selector: Sel) -> bool {
            let own: bool = unsafe { msg_send![super(self), respondsToSelector: selector] };
            own || responds(&self.ivars().inner, selector)
        }

        #[unsafe(method(forwardingTargetForSelector:))]
        fn forwarding_target(&self, _selector: Sel) -> *mut AnyObject {
            Retained::as_ptr(&self.ivars().inner).cast_mut()
        }
    }

    unsafe impl NSObjectProtocol for DownloadProxy {}

    unsafe impl WKDownloadDelegate for DownloadProxy {
        #[unsafe(method(download:decideDestinationUsingResponse:suggestedFilename:completionHandler:))]
        fn decide_destination(
            &self,
            download: &WKDownload,
            response: &NSURLResponse,
            name: &NSString,
            handler: &Block<dyn Fn(*const NSURL)>,
        ) {
            let inner = &*self.ivars().inner;
            unsafe {
                msg_send![
                    inner,
                    download: download,
                    decideDestinationUsingResponse: response,
                    suggestedFilename: name,
                    completionHandler: handler,
                ]
            }
        }

        #[unsafe(method(downloadDidFinish:))]
        fn did_finish(&self, download: &WKDownload) {
            emit_progress(self.ivars().id);
            end_download(self.ivars().id);
            (self.ivars().hooks.on_download)(DownloadEvent::Finished {
                id: self.ivars().id,
                success: true,
            });
            let inner = &*self.ivars().inner;
            unsafe { msg_send![inner, downloadDidFinish: download] }
        }

        #[unsafe(method(download:didFailWithError:resumeData:))]
        fn did_fail(&self, download: &WKDownload, error: &NSError, _resume: Option<&NSData>) {
            self.fail(download, error);
        }
    }
);

impl DownloadProxy {
    /// Reports failure to wry once, whoever notices it first.
    fn fail(&self, download: &WKDownload, error: &NSError) {
        if !end_download(self.ivars().id) {
            return;
        }
        (self.ivars().hooks.on_download)(DownloadEvent::Finished {
            id: self.ivars().id,
            success: false,
        });
        let inner = &*self.ivars().inner;
        let empty = NSData::new();
        unsafe {
            msg_send![inner, download: download, didFailWithError: error, resumeData: &*empty]
        }
    }
}

struct ProgressIvars {
    id: u64,
    last_ms: AtomicU64,
}

// NSProgress may notify from any thread, so this class is not main-thread-only.
define_class!(
    #[unsafe(super(NSObject))]
    #[name = "PatinaProgressObserver"]
    #[ivars = ProgressIvars]
    struct ProgressObserver;

    impl ProgressObserver {
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn observe(
            &self,
            _key: Option<&NSString>,
            _object: Option<&AnyObject>,
            _change: Option<&AnyObject>,
            _context: *mut c_void,
        ) {
            let now = now().as_millis() as u64;
            let last = self.ivars().last_ms.load(Ordering::Relaxed);
            if now.saturating_sub(last) < 100 {
                return;
            }
            self.ivars().last_ms.store(now, Ordering::Relaxed);
            let id = self.ivars().id;
            if NSThread::isMainThread_class() {
                emit_progress(id);
            } else {
                run_on_main(move || emit_progress(id));
            }
        }
    }

    unsafe impl NSObjectProtocol for ProgressObserver {}
);

fn now() -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

fn track_download(download: &WKDownload, shared: &Rc<Shared>) {
    static NEXT_ID: AtomicU64 = AtomicU64::new(1);
    let (inner, request, hooks) = unsafe {
        (
            download.delegate(),
            download.originalRequest(),
            shared.hooks(),
        )
    };
    let (Some(inner), Some(hooks)) = (inner, hooks) else {
        return;
    };
    let Some(url) = request.and_then(|request| url_string(request.URL())) else {
        // wry unwraps this URL later; without one, drop the download instead.
        unsafe {
            download.setDelegate(None);
            download.cancel(None);
        }
        return;
    };
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let ivars = DownloadIvars {
        id,
        inner: inner.into(),
        hooks: hooks.clone(),
    };
    let proxy = DownloadProxy::alloc(mtm()).set_ivars(ivars);
    let proxy: Retained<DownloadProxy> = unsafe { msg_send![super(proxy), init] };
    let observer = ProgressObserver::alloc().set_ivars(ProgressIvars {
        id,
        last_ms: AtomicU64::new(0),
    });
    let observer: Retained<ProgressObserver> = unsafe { msg_send![super(observer), init] };
    let progress: Retained<NSProgress> = unsafe { msg_send![download, progress] };
    unsafe {
        download.setDelegate(Some(ProtocolObject::from_ref(&*proxy)));
        progress.addObserver_forKeyPath_options_context(
            &observer,
            ns_string!("completedUnitCount"),
            NSKeyValueObservingOptions::New,
            null_mut(),
        );
    }
    let entry = ActiveDownload {
        download: download.retain(),
        proxy,
        progress,
        observer,
    };
    DOWNLOADS.with(|all| all.borrow_mut().insert(id, entry));
    (hooks.on_download)(DownloadEvent::Started { id, url });
}

fn emit_progress(id: u64) {
    let found = DOWNLOADS.with(|all| {
        all.borrow()
            .get(&id)
            .map(|entry| (entry.proxy.clone(), entry.progress.clone()))
    });
    let Some((proxy, progress)) = found else {
        return;
    };
    let ivars = proxy.ivars();
    (ivars.hooks.on_download)(DownloadEvent::Progress {
        id,
        received: progress.completedUnitCount().max(0) as u64,
        total: progress.totalUnitCount().max(0) as u64,
    });
}

/// Forget a download. False when it had already ended.
fn end_download(id: u64) -> bool {
    let Some(entry) = DOWNLOADS.with(|all| all.borrow_mut().remove(&id)) else {
        return false;
    };
    unsafe {
        entry
            .progress
            .removeObserver_forKeyPath(&entry.observer, ns_string!("completedUnitCount"));
    }
    true
}

/// Stop a download. wry's download-completed handler then runs with `false`.
pub fn cancel_download(id: u64) {
    let found = DOWNLOADS.with(|all| {
        all.borrow()
            .get(&id)
            .map(|entry| (entry.download.clone(), entry.proxy.clone()))
    });
    let Some((download, proxy)) = found else {
        return;
    };
    let target = download.clone();
    let done = RcBlock::new(move |_resume: *mut NSData| {
        let error = unsafe { NSError::errorWithDomain_code_userInfo(NSURLErrorDomain, -999, None) };
        proxy.fail(&target, &error);
    });
    unsafe { download.cancel(Some(&done)) };
}

// ---------------------------------------------------------------------------
// View controls
// ---------------------------------------------------------------------------

/// Back/forward list and scroll position, for restoring the tab later.
pub fn session_state(view: &wry::WebView) -> Option<Vec<u8>> {
    let state = unsafe { web(view).interactionState() }?;
    let data = state.downcast::<NSData>().ok()?;
    Some(data.to_vec())
}

/// Restores and loads what `session_state` saved. False when the data is not
/// usable; the caller should then load the URL itself.
pub fn restore_state(view: &wry::WebView, state: &[u8]) -> bool {
    if state.is_empty() {
        return false;
    }
    let view = web(view);
    let data = NSData::with_bytes(state);
    let current = || unsafe { view.backForwardList().currentItem() };
    let before = current();
    let set = objc2::exception::catch(AssertUnwindSafe(|| unsafe {
        view.setInteractionState(Some(&data));
    }));
    // WebKit ignores data it cannot read and keeps the old list.
    let after = current();
    set.is_ok() && after.is_some() && after != before
}

pub fn set_muted(view: &wry::WebView, muted: bool) {
    const AUDIO: usize = 1;
    let view = web(view);
    if !responds(&view, sel!(_setPageMuted:)) {
        return;
    }
    // The same value also holds camera/microphone/screen mute; leave those.
    let old: usize = if responds(&view, sel!(_mediaMutedState)) {
        unsafe { msg_send![&*view, _mediaMutedState] }
    } else {
        0
    };
    let new = if muted { old | AUDIO } else { old & !AUDIO };
    unsafe { msg_send![&*view, _setPageMuted: new] }
}

pub fn stop(view: &wry::WebView) {
    unsafe { web(view).stopLoading() };
}

/// Bring a child view in front of its siblings without detaching it, so focus
/// and in-progress input survive.
pub fn raise(view: &wry::WebView) {
    unsafe extern "C-unwind" fn target_last(
        a: NonNull<NSView>,
        b: NonNull<NSView>,
        context: *mut c_void,
    ) -> NSComparisonResult {
        let order = unsafe { &*context.cast::<Vec<*const NSView>>() };
        let place = |view: NonNull<NSView>| {
            order
                .iter()
                .position(|known| std::ptr::eq(*known, view.as_ptr()))
        };
        place(a).cmp(&place(b)).into()
    }

    let view = web(view);
    let Some(parent) = (unsafe { view.superview() }) else {
        return;
    };
    let target: *const NSView = {
        let view: &NSView = &view;
        view
    };
    let mut order: Vec<*const NSView> = parent
        .subviews()
        .iter()
        .map(|child| Retained::as_ptr(&child))
        .collect();
    if order.last() == Some(&target) {
        return;
    }
    order.retain(|child| *child != target);
    order.push(target);
    unsafe {
        parent.sortSubviewsUsingFunction_context(target_last, (&raw mut order).cast());
    }
}

// ---------------------------------------------------------------------------
// Snapshot and PDF
// ---------------------------------------------------------------------------

type Done = Box<dyn Fn(bool)>;

/// Largest picture `snapshot` makes; longer pages are scaled down to fit.
const MAX_PIXELS: f64 = 64_000_000.0;

#[derive(Clone, Copy)]
enum Output {
    /// Write the data as it is.
    Raw,
    /// The data is an image; write it as PNG.
    Image,
    /// The data is a PDF; draw its page at this scale and write a PNG.
    Page { scale: f64 },
}

/// Save the page as PNG: the visible part, or all of it.
pub fn snapshot(view: &wry::WebView, path: PathBuf, full_page: bool, done: Done) {
    let view = web(view);
    if full_page {
        // takeSnapshot leaves everything outside the viewport blank, so go
        // through the PDF export, which always covers the whole document.
        let scale = view
            .window()
            .map_or(1.0, |window| window.backingScaleFactor());
        page_pdf(&view, Output::Page { scale }, path, done);
        return;
    }
    let state = Cell::new(Some((path, done)));
    let block = RcBlock::new(move |image: *mut NSImage, _error: *mut NSError| {
        let Some((path, done)) = state.take() else {
            return;
        };
        match unsafe { image.as_ref() }.and_then(|image| image.TIFFRepresentation()) {
            Some(tiff) => write_file(tiff, Output::Image, path, done),
            None => done(false),
        }
    });
    unsafe { view.takeSnapshotWithConfiguration_completionHandler(None, &block) };
}

/// Save the whole page as a PDF.
pub fn export_pdf(view: &wry::WebView, path: PathBuf, done: Done) {
    page_pdf(&web(view), Output::Raw, path, done);
}

fn page_pdf(view: &WKWebView, output: Output, path: PathBuf, done: Done) {
    let state = Cell::new(Some((path, done)));
    let block = RcBlock::new(move |data: *mut NSData, _error: *mut NSError| {
        let Some((path, done)) = state.take() else {
            return;
        };
        match unsafe { Retained::retain(data) } {
            Some(data) => write_file(data, output, path, done),
            None => done(false),
        }
    });
    unsafe { view.createPDFWithConfiguration_completionHandler(None, &block) };
}

/// Encode and write off the main thread, then report on the main thread.
fn write_file(data: Retained<NSData>, output: Output, path: PathBuf, done: Done) {
    let data = MainOnly(data); // Immutable NSData may be read from any thread.
    let done = MainOnly(done);
    std::thread::spawn(move || {
        let data = data.get();
        let ok = autoreleasepool(|_| {
            let data = match output {
                Output::Raw => data,
                Output::Image => png(&*NSBitmapImageRep::imageRepWithData(&data)?)?,
                Output::Page { scale } => png(&*draw_pdf(&data, scale)?)?,
            };
            std::fs::write(&path, data.to_vec()).ok()
        })
        .is_some();
        run_on_main(move || (done.get())(ok));
    });
}

fn png(image: &NSBitmapImageRep) -> Option<Retained<NSData>> {
    let options = NSDictionary::new();
    unsafe { image.representationUsingType_properties(NSBitmapImageFileType::PNG, &options) }
}

/// Draw the first page of a PDF into a bitmap. Safe on any thread: the graphics
/// context is this thread's own.
fn draw_pdf(pdf: &NSData, scale: f64) -> Option<Retained<NSBitmapImageRep>> {
    let page = NSPDFImageRep::imageRepWithData(pdf)?;
    let size = page.bounds().size;
    if size.width < 1.0 || size.height < 1.0 {
        return None;
    }
    let scale = scale.min((MAX_PIXELS / (size.width * size.height)).sqrt());
    let (width, height) = ((size.width * scale).round(), (size.height * scale).round());
    let bitmap = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            null_mut(),
            (width as isize).max(1),
            (height as isize).max(1),
            8,
            4,
            true,
            false,
            NSDeviceRGBColorSpace,
            0,
            0,
        )
    }?;
    let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&bitmap)?;
    NSGraphicsContext::saveGraphicsState_class();
    NSGraphicsContext::setCurrentContext(Some(&context));
    let whole = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(width, height));
    NSColor::whiteColor().setFill();
    NSRectFill(whole);
    let drawn = page.drawInRect(whole);
    context.flushGraphics();
    NSGraphicsContext::restoreGraphicsState_class();
    drawn.then_some(bitmap)
}

// ---------------------------------------------------------------------------
// Content blocking
// ---------------------------------------------------------------------------

thread_local! {
    static RULE_LISTS: RefCell<HashMap<String, Retained<WKContentRuleList>>> = RefCell::default();
    static COMPILING: RefCell<HashMap<String, Vec<Done>>> = RefCell::default();
}

/// Make the rule list `id` ready for `set_blocker`. A list compiled in an
/// earlier run is found on disk; `json` only runs (on a worker thread) when it
/// is not. Name lists `family@version`: once a new version is compiled, older
/// ones of the same family are deleted from disk.
pub fn compile_blocker(
    id: &str,
    json: impl FnOnce() -> String + Send + 'static,
    done: Box<dyn Fn(bool)>,
) {
    if RULE_LISTS.with(|lists| lists.borrow().contains_key(id)) {
        done(true);
        return;
    }
    let first = COMPILING.with(|all| {
        let mut all = all.borrow_mut();
        let waiting = all.entry(id.to_owned()).or_default();
        waiting.push(done);
        waiting.len() == 1
    });
    if !first {
        return;
    }
    let Some(store) = (unsafe { WKContentRuleListStore::defaultStore(mtm()) }) else {
        blocker_finished(id, null_mut());
        return;
    };
    let name = id.to_owned();
    let json = Cell::new(Some(json));
    let found = RcBlock::new(move |list: *mut WKContentRuleList, _error: *mut NSError| {
        if !list.is_null() {
            blocker_finished(&name, list);
            return;
        }
        let Some(json) = json.take() else {
            return;
        };
        let name = name.clone();
        std::thread::spawn(move || {
            let source = MainOnly(ns(&json()));
            run_on_main(move || compile_rules(name, source.get()));
        });
    });
    unsafe {
        store.lookUpContentRuleListForIdentifier_completionHandler(Some(&ns(id)), Some(&found));
    }
}

fn compile_rules(id: String, source: Retained<NSString>) {
    let Some(store) = (unsafe { WKContentRuleListStore::defaultStore(mtm()) }) else {
        blocker_finished(&id, null_mut());
        return;
    };
    let name = ns(&id);
    let compiled = RcBlock::new(move |list: *mut WKContentRuleList, error: *mut NSError| {
        if let Some(error) = unsafe { error.as_ref() } {
            eprintln!(
                "Patina: content rules {id}: {}",
                error.localizedDescription()
            );
        }
        if !list.is_null() {
            remove_old_versions(&id);
        }
        blocker_finished(&id, list);
    });
    unsafe {
        store.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(
            Some(&name),
            Some(&source),
            Some(&compiled),
        );
    }
}

fn blocker_finished(id: &str, list: *mut WKContentRuleList) {
    let list = unsafe { Retained::retain(list) };
    let ok = list.is_some();
    if let Some(list) = list {
        RULE_LISTS.with(|lists| lists.borrow_mut().insert(id.to_owned(), list));
    }
    let waiting = COMPILING
        .with(|all| all.borrow_mut().remove(id))
        .unwrap_or_default();
    for done in waiting {
        done(ok);
    }
}

fn remove_old_versions(id: &str) {
    let Some((family, _)) = id.split_once('@') else {
        return;
    };
    let Some(store) = (unsafe { WKContentRuleListStore::defaultStore(mtm()) }) else {
        return;
    };
    let prefix = format!("{family}@");
    let keep = id.to_owned();
    let target = store.clone();
    let listed = RcBlock::new(move |names: *mut NSArray<NSString>| {
        let Some(names) = (unsafe { names.as_ref() }) else {
            return;
        };
        for name in names {
            let text = name.to_string();
            if text != keep && text.starts_with(&prefix) {
                let ignore = RcBlock::new(|_error: *mut NSError| {});
                unsafe {
                    target.removeContentRuleListForIdentifier_completionHandler(
                        Some(&name),
                        Some(&ignore),
                    );
                }
            }
        }
    });
    unsafe { store.getAvailableContentRuleListIdentifiers(Some(&listed)) };
}

/// Replace the view's rule lists. Lists that are not ready yet are skipped, so
/// call this again from `compile_blocker`'s callback. Affects later loads.
pub fn set_blocker(view: &wry::WebView, ids: &[&str]) {
    let controller = view.manager();
    unsafe { controller.removeAllContentRuleLists() };
    RULE_LISTS.with(|lists| {
        let lists = lists.borrow();
        for list in ids.iter().filter_map(|id| lists.get(*id)) {
            unsafe { controller.addContentRuleList(list) };
        }
    });
}

// ---------------------------------------------------------------------------
// Menu bar
// ---------------------------------------------------------------------------

/// (menu, action id, label, default keys, extra hidden keys). An empty id is a
/// separator.
type Command = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
);

const COMMANDS: &[Command] = &[
    ("File", "new_tab", "New Tab", "Mod+T", &[]),
    ("File", "private", "New Private Tab", "Mod+Shift+N", &[]),
    ("File", "reopen", "Reopen Closed Tab", "Mod+Shift+T", &[]),
    ("File", "focus_address", "Open Location…", "Mod+L", &[]),
    ("File", "", "", "", &[]),
    ("File", "close_tab", "Close Tab", "Mod+W", &[]),
    ("File", "", "", "", &[]),
    ("File", "save_pdf", "Export as PDF…", "", &[]),
    ("File", "screenshot", "Save Screenshot", "Mod+Shift+S", &[]),
    (
        "File",
        "screenshot_full",
        "Save Full-Page Screenshot",
        "Mod+Alt+Shift+S",
        &[],
    ),
    ("File", "print", "Print…", "Mod+P", &[]),
    ("Find", "find", "Find in Page…", "Mod+F", &[]),
    ("Find", "find_next", "Find Next", "Mod+G", &[]),
    ("Find", "find_prev", "Find Previous", "Mod+Shift+G", &[]),
    ("View", "palette", "Command Palette…", "Mod+Shift+P", &[]),
    ("View", "", "", "", &[]),
    ("View", "stop", "Stop", "Mod+.", &[]),
    ("View", "reload", "Reload", "Mod+R", &["F5"]),
    (
        "View",
        "hard_reload",
        "Reload Without Cache",
        "Mod+Alt+R",
        &[],
    ),
    ("View", "", "", "", &[]),
    ("View", "zoom_reset", "Actual Size", "Mod+0", &[]),
    ("View", "zoom_in", "Zoom In", "Mod+=", &["Mod++"]),
    ("View", "zoom_out", "Zoom Out", "Mod+-", &[]),
    (
        "View",
        "fullscreen",
        "Full Screen",
        "Mod+Shift+F",
        &["Ctrl+Mod+F"],
    ),
    ("View", "", "", "", &[]),
    ("View", "reader", "Reader Mode", "Mod+Shift+R", &[]),
    ("View", "translate", "Translate Page", "", &[]),
    ("View", "split", "Split View", "", &[]),
    ("View", "mini_player", "Mini Player", "", &[]),
    ("View", "", "", "", &[]),
    ("View", "inspect", "Developer Tools", "F12", &["Mod+Alt+I"]),
    ("History", "back", "Back", "Mod+[", &[]),
    ("History", "forward", "Forward", "Mod+]", &[]),
    ("History", "home", "Home", "Mod+Shift+H", &[]),
    ("History", "", "", "", &[]),
    ("History", "history", "Show History", "Mod+Y", &[]),
    ("History", "downloads", "Show Downloads", "Mod+Alt+L", &[]),
    (
        "History",
        "clear_data",
        "Clear Browsing Data…",
        "Mod+Shift+Backspace",
        &[],
    ),
    ("Bookmarks", "bookmark", "Bookmark This Page", "Mod+D", &[]),
    ("Bookmarks", "bookmarks", "Show Bookmarks", "Mod+Alt+B", &[]),
    ("Bookmarks", "", "", "", &[]),
    (
        "Bookmarks",
        "copy_url",
        "Copy Page Address",
        "Mod+Shift+C",
        &[],
    ),
    ("Tab", "next_tab", "Next Tab", "Mod+Tab", &["Mod+Shift+]"]),
    (
        "Tab",
        "prev_tab",
        "Previous Tab",
        "Mod+Shift+Tab",
        &["Mod+Shift+["],
    ),
    ("Tab", "cycle_tab", "Cycle Tabs", "Mod+E", &[]),
    ("Tab", "tab_search", "Find a Tab…", "Mod+K", &[]),
    ("Tab", "", "", "", &[]),
    ("Tab", "duplicate", "Duplicate Tab", "Mod+Shift+D", &[]),
    ("Tab", "pin_tab", "Pin or Unpin Tab", "", &[]),
    ("Tab", "mute_tab", "Mute or Unmute Tab", "Mod+Shift+M", &[]),
    ("Tab", "sleep_tab", "Put Tab to Sleep", "", &[]),
    ("Tab", "group_tab", "Add Tab to Group…", "", &[]),
    ("Tab", "", "", "", &[]),
    ("Tab", "new_space", "New Space…", "", &[]),
    ("Tab", "next_space", "Next Space", "", &[]),
    ("Tab", "", "", "", &[]),
    ("Tab", "tab_1", "Tab 1", "Mod+1", &[]),
    ("Tab", "tab_2", "Tab 2", "Mod+2", &[]),
    ("Tab", "tab_3", "Tab 3", "Mod+3", &[]),
    ("Tab", "tab_4", "Tab 4", "Mod+4", &[]),
    ("Tab", "tab_5", "Tab 5", "Mod+5", &[]),
    ("Tab", "tab_6", "Tab 6", "Mod+6", &[]),
    ("Tab", "tab_7", "Tab 7", "Mod+7", &[]),
    ("Tab", "tab_8", "Tab 8", "Mod+8", &[]),
    ("Tab", "tab_9", "Last Tab", "Mod+9", &[]),
    ("Window", "new_window_focus", "Show Patina", "", &[]),
    ("Window", "profiles", "Profiles…", "", &[]),
    ("Window", "guest", "New Guest Window", "", &[]),
];

/// Settings lives in the application menu, away from the table above.
const SETTINGS_KEYS: &str = "Mod+,";

/// Keys that always belong to the system or the Edit menu.
const RESERVED: &[&str] = &[
    "Mod+C",
    "Mod+V",
    "Mod+X",
    "Mod+A",
    "Mod+Z",
    "Mod+Shift+Z",
    "Mod+Alt+Shift+V",
    "Mod+Q",
    "Mod+H",
    "Mod+Alt+H",
    "Mod+M",
];

struct KeyItem {
    item: Retained<NSMenuItem>,
    action: &'static str,
    default: &'static str,
    /// A hidden duplicate that only carries a second key combination.
    extra: bool,
}

struct MenuBar {
    /// NSMenuItem does not retain its target.
    _target: Retained<MenuTarget>,
    keys: Vec<KeyItem>,
}

thread_local! {
    static MENU_BAR: RefCell<Option<MenuBar>> = const { RefCell::new(None) };
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "PatinaMenuTarget"]
    #[ivars = Box<dyn Fn(&str)>]
    struct MenuTarget;

    impl MenuTarget {
        #[unsafe(method(patinaMenuAction:))]
        fn chosen(&self, item: &NSMenuItem) {
            let id = item.representedObject().and_then(|id| id.downcast::<NSString>().ok());
            if let Some(id) = id {
                (self.ivars())(&id.to_string());
            }
        }

        /// No browser shortcuts while a dialog is waiting for an answer.
        #[unsafe(method(validateMenuItem:))]
        fn validate(&self, _item: &NSMenuItem) -> bool {
            let app = NSApplication::sharedApplication(self.mtm());
            app.modalWindow().is_none() && !app.keyWindow().is_some_and(|window| window.isSheet())
        }
    }

    unsafe impl NSObjectProtocol for MenuTarget {}
);

impl MenuTarget {
    fn new(on_action: Box<dyn Fn(&str)>) -> Retained<Self> {
        let target = Self::alloc(mtm()).set_ivars(on_action);
        unsafe { msg_send![super(target), init] }
    }
}

fn menu_item(title: &str, action: Option<Sel>) -> Retained<NSMenuItem> {
    let item = NSMenuItem::new(mtm());
    item.setTitle(&ns(title));
    unsafe { item.setAction(action) };
    item
}

fn action_item(target: &MenuTarget, id: &str, title: &str) -> Retained<NSMenuItem> {
    let item = menu_item(title, Some(sel!(patinaMenuAction:)));
    unsafe {
        item.setTarget(Some(target));
        item.setRepresentedObject(Some(&ns(id)));
    }
    item
}

/// An item handled by AppKit or the focused view, with fixed keys.
fn system_item(title: &str, action: Sel, keys: &str) -> Retained<NSMenuItem> {
    let item = menu_item(title, Some(action));
    set_keys(&item, keys);
    item
}

fn add_submenu(parent: &NSMenu, title: &str) -> Retained<NSMenu> {
    let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm()), &ns(title));
    let holder = menu_item(title, None);
    holder.setSubmenu(Some(&menu));
    parent.addItem(&holder);
    menu
}

/// Build the menu bar. Call from winit's `resumed` or later: winit installs its
/// own default menu while launching and would replace an earlier one.
pub fn install_menu(on_action: Box<dyn Fn(&str)>) {
    let mtm = mtm();
    let app = NSApplication::sharedApplication(mtm);
    let target = MenuTarget::new(on_action);
    let mut keys = Vec::new();
    let bar = NSMenu::new(mtm);

    let app_menu = add_submenu(&bar, "Patina");
    app_menu.addItem(&action_item(&target, "about", "About Patina"));
    app_menu.addItem(&NSMenuItem::separatorItem(mtm));
    let settings = action_item(&target, "settings", "Settings…");
    app_menu.addItem(&settings);
    keys.push(KeyItem {
        item: settings,
        action: "settings",
        default: SETTINGS_KEYS,
        extra: false,
    });
    app_menu.addItem(&NSMenuItem::separatorItem(mtm));
    let services = add_submenu(&app_menu, "Services");
    app.setServicesMenu(Some(&services));
    app_menu.addItem(&NSMenuItem::separatorItem(mtm));
    app_menu.addItem(&system_item("Hide Patina", sel!(hide:), "Mod+H"));
    app_menu.addItem(&system_item(
        "Hide Others",
        sel!(hideOtherApplications:),
        "Mod+Alt+H",
    ));
    app_menu.addItem(&system_item("Show All", sel!(unhideAllApplications:), ""));
    app_menu.addItem(&NSMenuItem::separatorItem(mtm));
    app_menu.addItem(&system_item("Quit Patina", sel!(terminate:), "Mod+Q"));

    let file = add_submenu(&bar, "File");
    let edit = add_submenu(&bar, "Edit");
    for (title, action, combo) in [
        ("Undo", sel!(undo:), "Mod+Z"),
        ("Redo", sel!(redo:), "Mod+Shift+Z"),
        ("", sel!(undo:), ""),
        ("Cut", sel!(cut:), "Mod+X"),
        ("Copy", sel!(copy:), "Mod+C"),
        ("Paste", sel!(paste:), "Mod+V"),
        (
            "Paste and Match Style",
            sel!(pasteAsPlainText:),
            "Mod+Alt+Shift+V",
        ),
        ("Delete", sel!(delete:), ""),
        ("Select All", sel!(selectAll:), "Mod+A"),
        ("", sel!(undo:), ""),
    ] {
        if title.is_empty() {
            edit.addItem(&NSMenuItem::separatorItem(mtm));
        } else {
            edit.addItem(&system_item(title, action, combo));
        }
    }
    let find = add_submenu(&edit, "Find");
    let view = add_submenu(&bar, "View");
    let history = add_submenu(&bar, "History");
    let bookmarks = add_submenu(&bar, "Bookmarks");
    let tab = add_submenu(&bar, "Tab");
    let window = add_submenu(&bar, "Window");
    window.addItem(&system_item("Minimize", sel!(performMiniaturize:), "Mod+M"));
    window.addItem(&system_item("Zoom", sel!(performZoom:), ""));
    window.addItem(&NSMenuItem::separatorItem(mtm));

    for (place, id, label, default, extras) in COMMANDS {
        let menu = match *place {
            "File" => &file,
            "Find" => &find,
            "View" => &view,
            "History" => &history,
            "Bookmarks" => &bookmarks,
            "Tab" => &tab,
            _ => &window,
        };
        if id.is_empty() {
            menu.addItem(&NSMenuItem::separatorItem(mtm));
            continue;
        }
        let item = action_item(&target, id, label);
        menu.addItem(&item);
        keys.push(KeyItem {
            item,
            action: id,
            default,
            extra: false,
        });
        for extra in *extras {
            let item = action_item(&target, id, label);
            item.setHidden(true);
            item.setAllowsKeyEquivalentWhenHidden(true);
            menu.addItem(&item);
            keys.push(KeyItem {
                item,
                action: id,
                default: extra,
                extra: true,
            });
        }
    }
    window.addItem(&system_item(
        "Bring All to Front",
        sel!(arrangeInFront:),
        "",
    ));

    app.setMainMenu(Some(&bar));
    app.setWindowsMenu(Some(&window));
    MENU_BAR.with(|slot| {
        *slot.borrow_mut() = Some(MenuBar {
            _target: target,
            keys,
        })
    });
    set_menu_keys(&BTreeMap::new(), true);
}

/// Apply the user's shortcuts (action id to keymap.js combo; "" for none).
/// Actions missing from the map keep their default. A shortcut the user chose
/// wins over another action's default. With `enabled` false only the Edit menu
/// and the system items keep their keys.
pub fn set_menu_keys(map: &BTreeMap<String, String>, enabled: bool) {
    MENU_BAR.with(|slot| {
        let slot = slot.borrow();
        let Some(bar) = &*slot else {
            return;
        };
        let assigned = resolve_keys(
            &bar.keys
                .iter()
                .map(|k| (k.action, k.default, k.extra))
                .collect::<Vec<_>>(),
            map,
            enabled,
        );
        // Clear first: AppKit must never see two items with the same keys.
        for key in &bar.keys {
            set_keys(&key.item, "");
        }
        for (key, combo) in bar.keys.iter().zip(&assigned) {
            set_keys(&key.item, combo);
        }
    });
}

/// The combo for each (action, default, extra) row, without duplicates.
fn resolve_keys(
    rows: &[(&'static str, &'static str, bool)],
    map: &BTreeMap<String, String>,
    enabled: bool,
) -> Vec<String> {
    let mut result = vec![String::new(); rows.len()];
    if !enabled {
        return result;
    }
    let mut taken: Vec<(String, usize)> = RESERVED
        .iter()
        .filter_map(|combo| parse_keys(combo))
        .collect();
    let custom = |action: &str, default: &str| {
        map.get(action)
            .filter(|combo| combo.as_str() != default)
            .cloned()
    };
    // User choices first, then defaults, then the hidden alternates.
    for pass in 0..3 {
        for (index, (action, default, extra)) in rows.iter().enumerate() {
            let own = if *extra {
                None
            } else {
                custom(action, default)
            };
            let combo = match (pass, extra, own) {
                (0, false, Some(combo)) => combo,
                (1, false, None) | (2, true, _) => (*default).to_owned(),
                _ => continue,
            };
            if let Some(keys) = parse_keys(&combo) {
                if !taken.contains(&keys) {
                    taken.push(keys);
                    result[index] = combo;
                }
            }
        }
    }
    result
}

fn set_keys(item: &NSMenuItem, combo: &str) {
    let (key, mask) = parse_keys(combo).unwrap_or_default();
    item.setKeyEquivalent(&ns(&key));
    item.setKeyEquivalentModifierMask(NSEventModifierFlags(mask));
}

/// "Mod+Shift+T" as an AppKit key equivalent and modifier mask.
fn parse_keys(combo: &str) -> Option<(String, usize)> {
    let mut mask = NSEventModifierFlags::empty();
    let mut rest = combo;
    let key = loop {
        match rest.split_once('+') {
            // A lone "+" after the last separator is the plus key itself.
            Some((modifier, tail)) if !modifier.is_empty() => {
                mask |= match modifier {
                    "Mod" => NSEventModifierFlags::Command,
                    "Alt" => NSEventModifierFlags::Option,
                    "Shift" => NSEventModifierFlags::Shift,
                    "Ctrl" => NSEventModifierFlags::Control,
                    _ => return None,
                };
                rest = tail;
            }
            _ => break rest,
        }
    };
    let function_key = key
        .strip_prefix('F')
        .and_then(|number| number.parse::<u32>().ok())
        .filter(|number| (1..=35).contains(number));
    let text = match key {
        "" => return None,
        "Tab" => "\t".to_owned(),
        "Space" => " ".to_owned(),
        "Enter" => "\r".to_owned(),
        "Escape" => "\u{1b}".to_owned(),
        "Backspace" => "\u{8}".to_owned(),
        "ArrowUp" => "\u{F700}".to_owned(),
        "ArrowDown" => "\u{F701}".to_owned(),
        "ArrowLeft" => "\u{F702}".to_owned(),
        "ArrowRight" => "\u{F703}".to_owned(),
        "Delete" => "\u{F728}".to_owned(),
        "Home" => "\u{F729}".to_owned(),
        "End" => "\u{F72B}".to_owned(),
        "PageUp" => "\u{F72C}".to_owned(),
        "PageDown" => "\u{F72D}".to_owned(),
        _ => match function_key {
            Some(number) => char::from_u32(0xF703 + number)?.to_string(),
            None if key.chars().count() == 1 => key.to_lowercase(),
            None => return None,
        },
    };
    // Cmd+Tab belongs to the app switcher; browsers use Ctrl+Tab.
    if key == "Tab" && mask.contains(NSEventModifierFlags::Command) {
        mask = (mask - NSEventModifierFlags::Command) | NSEventModifierFlags::Control;
    }
    // A bare letter would swallow ordinary typing.
    let real_modifiers = NSEventModifierFlags::Command
        | NSEventModifierFlags::Option
        | NSEventModifierFlags::Control;
    if function_key.is_none() && !mask.intersects(real_modifiers) {
        return None;
    }
    Some((text, mask.0))
}

// ---------------------------------------------------------------------------
// Context menus and app-level dialogs
// ---------------------------------------------------------------------------

fn fill_menu(menu: &NSMenu, target: &MenuTarget, items: &[MenuItem]) {
    menu.setAutoenablesItems(false);
    for entry in items {
        match entry {
            MenuItem::Separator => menu.addItem(&NSMenuItem::separatorItem(mtm())),
            MenuItem::Submenu(title, children) => {
                fill_menu(&add_submenu(menu, title), target, children);
            }
            MenuItem::Action {
                id,
                label,
                checked,
                enabled,
            } => {
                let item = action_item(target, id, label);
                item.setEnabled(*enabled);
                item.setState(if *checked {
                    NSControlStateValueOn
                } else {
                    NSControlStateValueOff
                });
                menu.addItem(&item);
            }
        }
    }
}

/// Show a context menu at the mouse and wait for the choice.
pub fn popup_menu(items: &[MenuItem]) -> Option<String> {
    let chosen: Rc<RefCell<Option<String>>> = Rc::default();
    let slot = chosen.clone();
    let target = MenuTarget::new(Box::new(move |id| *slot.borrow_mut() = Some(id.to_owned())));
    let menu = NSMenu::new(mtm());
    fill_menu(&menu, &target, items);
    let picked =
        menu.popUpMenuPositioningItem_atLocation_inView(None, NSEvent::mouseLocation(), None);
    let id = chosen.borrow_mut().take();
    // AppKit normally runs the action before returning; if not, ask the menu.
    id.or_else(|| if picked { highlighted_id(&menu) } else { None })
}

fn highlighted_id(menu: &NSMenu) -> Option<String> {
    let item = menu.highlightedItem()?;
    if let Some(submenu) = item.submenu() {
        return highlighted_id(&submenu);
    }
    let id = item.representedObject()?.downcast::<NSString>().ok()?;
    Some(id.to_string())
}

/// Ask for one line of text. None when cancelled.
pub fn prompt_text(title: &str, message: &str, default: &str) -> Option<String> {
    let alert = new_alert(title, message, &["OK", "Cancel"]);
    let field = text_field_for(&alert, default);
    (alert.runModal() == NSAlertFirstButtonReturn).then(|| field.stringValue().to_string())
}

pub fn confirm(title: &str, message: &str, ok_label: &str) -> bool {
    new_alert(title, message, &[ok_label, "Cancel"]).runModal() == NSAlertFirstButtonReturn
}

// ---------------------------------------------------------------------------
// System integration
// ---------------------------------------------------------------------------

/// Installed Safari version, for an honest user agent.
pub fn safari_version() -> Option<String> {
    let bundle = NSBundle::bundleWithPath(ns_string!("/Applications/Safari.app"))?;
    let version = bundle.objectForInfoDictionaryKey(ns_string!("CFBundleShortVersionString"))?;
    Some(version.downcast::<NSString>().ok()?.to_string())
}

pub fn copy_text(text: &str) {
    copy_to(&NSPasteboard::generalPasteboard(), text);
}

fn copy_to(board: &NSPasteboard, text: &str) {
    board.clearContents();
    board.setString_forType(&ns(text), unsafe { NSPasteboardTypeString });
}

/// Hand a link such as mailto: to its app. Refuses local files, which would
/// otherwise be launched. False when nothing could open it.
pub fn open_external(url: &str) -> bool {
    let Some(url) = NSURL::URLWithString(&ns(url)) else {
        return false;
    };
    let Some(scheme) = url.scheme() else {
        return false;
    };
    if scheme.to_string().eq_ignore_ascii_case("file") {
        return false;
    }
    NSWorkspace::sharedWorkspace().openURL(&url)
}

/// Mark a finished download as coming from the internet, so Gatekeeper checks
/// it before it can run. Keeps a mark the system already set.
pub fn quarantine(path: &Path) {
    use std::os::unix::ffi::OsStrExt;
    unsafe extern "C" {
        fn setxattr(
            path: *const c_char,
            name: *const c_char,
            value: *const c_void,
            size: usize,
            position: u32,
            options: c_int,
        ) -> c_int;
    }
    const XATTR_CREATE: c_int = 2;
    let Ok(path) = CString::new(path.as_os_str().as_bytes()) else {
        return;
    };
    // 0081: downloaded by a web browser, not yet approved by the user.
    let value = format!("0081;{:08x};Patina;", now().as_secs());
    unsafe {
        setxattr(
            path.as_ptr(),
            c"com.apple.quarantine".as_ptr(),
            value.as_ptr().cast(),
            value.len(),
            0,
            XATTR_CREATE,
        );
    }
}

const fn four_cc(code: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*code)
}

type OpenUrls = Box<dyn Fn(Vec<String>)>;

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "PatinaOpenUrls"]
    #[ivars = OpenUrls]
    struct OpenUrlsHandler;

    impl OpenUrlsHandler {
        /// AppKit installs its own open-file handler while launching; take it
        /// back before the first event is delivered.
        #[unsafe(method(patinaWillFinishLaunching:))]
        fn will_finish_launching(&self, _notification: &NSNotification) {
            self.register();
        }

        #[unsafe(method(patinaOpen:withReply:))]
        fn open(&self, event: &NSAppleEventDescriptor, _reply: &NSAppleEventDescriptor) {
            let direct: Option<Retained<NSAppleEventDescriptor>> =
                unsafe { msg_send![event, paramDescriptorForKeyword: four_cc(b"----")] };
            let Some(direct) = direct else {
                return;
            };
            let class: u32 = unsafe { msg_send![event, eventClass] };
            let urls: Vec<String> = if class == four_cc(b"GURL") {
                direct.stringValue().map(|url| url.to_string()).into_iter().collect()
            } else {
                // Documents: a list of files, or a single one.
                let count = direct.numberOfItems();
                let files: Vec<_> = if count > 0 {
                    (1..=count).filter_map(|index| direct.descriptorAtIndex(index)).collect()
                } else {
                    vec![direct]
                };
                files.iter().filter_map(|file| url_string(file.fileURLValue())).collect()
            };
            if !urls.is_empty() {
                (self.ivars())(urls);
            }
        }
    }

    unsafe impl NSObjectProtocol for OpenUrlsHandler {}
);

impl OpenUrlsHandler {
    fn register(&self) {
        let manager = NSAppleEventManager::sharedAppleEventManager();
        for (class, event) in [(b"GURL", b"GURL"), (b"aevt", b"odoc")] {
            let _: () = unsafe {
                msg_send![
                    &*manager,
                    setEventHandler: self,
                    andSelector: sel!(patinaOpen:withReply:),
                    forEventClass: four_cc(class),
                    andEventID: four_cc(event),
                ]
            };
        }
    }
}

/// Receive links and files that other apps ask Patina to open. Call it once
/// before the event loop runs; registering any later loses the link or file that
/// launched Patina. Another call replaces the callback.
pub fn on_open_urls(callback: Box<dyn Fn(Vec<String>)>) {
    thread_local! {
        static HANDLER: RefCell<Option<Retained<OpenUrlsHandler>>> = const { RefCell::new(None) };
    }
    let handler = OpenUrlsHandler::alloc(mtm()).set_ivars(callback);
    let handler: Retained<OpenUrlsHandler> = unsafe { msg_send![super(handler), init] };
    handler.register();
    unsafe {
        NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
            &handler,
            sel!(patinaWillFinishLaunching:),
            Some(NSApplicationWillFinishLaunchingNotification),
            None,
        );
    }
    // The manager does not retain its handlers; let the old one go only now.
    let old = HANDLER.with(|slot| slot.borrow_mut().replace(handler));
    if let Some(old) = old {
        unsafe { NSNotificationCenter::defaultCenter().removeObserver(&old) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CMD: usize = NSEventModifierFlags::Command.0;
    const SHIFT: usize = NSEventModifierFlags::Shift.0;
    const CTRL: usize = NSEventModifierFlags::Control.0;

    fn rows() -> Vec<(&'static str, &'static str, bool)> {
        let mut rows = vec![("settings", SETTINGS_KEYS, false)];
        for (_, id, _, default, extras) in COMMANDS.iter().filter(|c| !c.1.is_empty()) {
            rows.push((id, default, false));
            rows.extend(extras.iter().map(|extra| (*id, *extra, true)));
        }
        rows
    }

    #[test]
    fn parses_combos() {
        assert_eq!(parse_keys("Mod+Shift+T"), Some(("t".into(), CMD | SHIFT)));
        assert_eq!(parse_keys("Mod+Tab"), Some(("\t".into(), CTRL)));
        assert_eq!(parse_keys("Mod++"), Some(("+".into(), CMD)));
        assert_eq!(parse_keys("F12"), Some(("\u{F70F}".into(), 0)));
        assert_eq!(parse_keys("A"), None);
        assert_eq!(parse_keys("Shift+A"), None);
        assert_eq!(parse_keys(""), None);
    }

    #[test]
    fn defaults_are_valid_and_unique() {
        let rows = rows();
        let keys = resolve_keys(&rows, &BTreeMap::new(), true);
        for (row, combo) in rows.iter().zip(&keys) {
            assert_eq!(row.1, combo, "{} lost its default", row.0);
        }
    }

    #[test]
    fn user_choice_beats_a_default_but_not_copy() {
        let rows = rows();
        let map = BTreeMap::from([
            ("reader".to_owned(), "Mod+D".to_owned()),
            ("home".to_owned(), "Mod+C".to_owned()),
        ]);
        let keys = resolve_keys(&rows, &map, true);
        let of = |id: &str| keys[rows.iter().position(|row| row.0 == id).unwrap()].as_str();
        assert_eq!(of("reader"), "Mod+D");
        assert_eq!(of("bookmark"), "");
        assert_eq!(of("home"), "");
        assert!(resolve_keys(&rows, &map, false)
            .iter()
            .all(String::is_empty));
    }
}
