//! Runs browser extensions with WebKit's own engine (macOS 15.4 and newer).
//!
//! WebKit asks about windows and tabs whenever an extension does, also while the browser is
//! busy. So the browser leaves a description of its tabs here (`sync`), questions are answered
//! from that, and what an extension wants to change becomes an event. Private tabs are never
//! part of it.
use crate::{extensions::{self, Event, Extension}, profiles, view::UserEvent};
use block2::{DynBlock, RcBlock};
use objc2::{define_class, msg_send, rc::Retained, runtime::{AnyClass, NSObject, NSObjectProtocol, ProtocolObject}, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::{NSApplication, NSEvent, NSEventMask, NSBitmapImageFileType, NSBitmapImageRep, NSImage, NSView};
use objc2_foundation::{NSArray, NSDate, NSDictionary, NSError, NSPoint, NSRect, NSRectEdge, NSSet, NSSize, NSString, NSURL, NSUUID};
use objc2_web_kit::*;
use std::{cell::{Cell, RefCell}, collections::HashMap, ptr::{null_mut, NonNull}};
use winit::event_loop::EventLoopProxy;

type Tab = ProtocolObject<dyn WKWebExtensionTab>;
type Window = ProtocolObject<dyn WKWebExtensionWindow>;
type Done = DynBlock<dyn Fn(*mut NSError)>;

/// What extensions may know about a tab.
#[derive(Clone)]
pub struct TabInfo { pub id: u64, pub title: String, pub url: String, pub pinned: bool, pub muted: bool, pub audible: bool, pub loading: bool, pub view: Option<Retained<WKWebView>> }

struct Engine {
    controller: Retained<WKWebExtensionController>,
    window: Retained<ExtensionWindow>,
    _delegate: Retained<Delegate>,
    contexts: HashMap<String, Retained<WKWebExtensionContext>>,
}

/// An extension waiting for an answer.
enum Reply {
    Tab(RcBlock<dyn Fn(*mut Tab, *mut NSError)>),
    Window(RcBlock<dyn Fn(*mut Window, *mut NSError)>),
    Permissions(Retained<NSSet<WKWebExtensionPermission>>, RcBlock<dyn Fn(NonNull<NSSet<WKWebExtensionPermission>>, *mut NSDate)>),
    Addresses(Retained<NSSet<NSURL>>, RcBlock<dyn Fn(NonNull<NSSet<NSURL>>, *mut NSDate)>),
    Patterns(Retained<NSSet<WKWebExtensionMatchPattern>>, RcBlock<dyn Fn(NonNull<NSSet<WKWebExtensionMatchPattern>>, *mut NSDate)>),
}

thread_local! {
    static ENGINE: RefCell<Option<Engine>> = const { RefCell::new(None) };
    static PROXY: RefCell<Option<EventLoopProxy<UserEvent>>> = const { RefCell::new(None) };
    static TABS: RefCell<Vec<TabInfo>> = const { RefCell::new(Vec::new()) };
    static OBJECTS: RefCell<HashMap<u64, Retained<ExtensionTab>>> = RefCell::default();
    static ACTIVE: Cell<u64> = const { Cell::new(0) };
    static REPLIES: RefCell<HashMap<u64, Reply>> = RefCell::default();
    static NEXT: Cell<u64> = const { Cell::new(1) };
    /// Where the button is whose pop-up is about to open.
    static ANCHOR: RefCell<Option<(Retained<NSView>, NSRect)>> = const { RefCell::new(None) };
    static PROBLEMS: RefCell<HashMap<String, String>> = RefCell::default();
    static ICONS: RefCell<HashMap<String, String>> = RefCell::default();
}

fn send(event: Event) { PROXY.with(|p| if let Some(proxy) = &*p.borrow() { let _ = proxy.send_event(UserEvent::Extension(event)); }); }
fn tell_tab(id: u64, what: &'static str, value: String, done: &Done) { send(Event::Tab { id, what, value }); done.call((null_mut(),)); }
fn info(id: u64) -> Option<TabInfo> { TABS.with(|tabs| tabs.borrow().iter().find(|t| t.id == id).cloned()) }
fn object(id: u64) -> Option<Retained<Tab>> { OBJECTS.with(|all| all.borrow().get(&id).map(|tab| ProtocolObject::from_retained(tab.clone()))) }
fn window() -> Option<Retained<Window>> { ENGINE.with(|e| e.borrow().as_ref().map(|e| ProtocolObject::from_retained(e.window.clone()))) }
fn controller() -> Option<Retained<WKWebExtensionController>> { ENGINE.with(|e| e.borrow().as_ref().map(|e| e.controller.clone())) }
fn context(id: &str) -> Option<Retained<WKWebExtensionContext>> { ENGINE.with(|e| e.borrow().as_ref()?.contexts.get(id).cloned()) }
fn text(url: Option<Retained<NSURL>>) -> Option<String> { url?.absoluteString().map(|s| s.to_string()) }
fn wait_for(reply: Reply) -> u64 { let id = NEXT.with(|n| n.replace(n.get() + 1)); REPLIES.with(|all| all.borrow_mut().insert(id, reply)); id }

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "PatinaExtensionTab"]
    #[ivars = u64]
    struct ExtensionTab;

    unsafe impl NSObjectProtocol for ExtensionTab {}

    unsafe impl WKWebExtensionTab for ExtensionTab {
        #[unsafe(method_id(windowForWebExtensionContext:))]
        fn window(&self, _: &WKWebExtensionContext) -> Option<Retained<Window>> { window() }
        #[unsafe(method(indexInWindowForWebExtensionContext:))]
        fn index(&self, _: &WKWebExtensionContext) -> usize { TABS.with(|tabs| tabs.borrow().iter().position(|t| t.id == *self.ivars()).unwrap_or(isize::MAX as usize)) }
        #[unsafe(method_id(webViewForWebExtensionContext:))]
        fn view(&self, _: &WKWebExtensionContext) -> Option<Retained<WKWebView>> { info(*self.ivars()).and_then(|t| t.view) }
        #[unsafe(method_id(titleForWebExtensionContext:))]
        fn title(&self, _: &WKWebExtensionContext) -> Option<Retained<NSString>> { info(*self.ivars()).map(|t| NSString::from_str(&t.title)) }
        #[unsafe(method_id(urlForWebExtensionContext:))]
        fn url(&self, _: &WKWebExtensionContext) -> Option<Retained<NSURL>> { info(*self.ivars()).and_then(|t| NSURL::URLWithString(&NSString::from_str(&t.url))) }
        #[unsafe(method(isPinnedForWebExtensionContext:))]
        fn is_pinned(&self, _: &WKWebExtensionContext) -> bool { info(*self.ivars()).is_some_and(|t| t.pinned) }
        #[unsafe(method(isMutedForWebExtensionContext:))]
        fn is_muted(&self, _: &WKWebExtensionContext) -> bool { info(*self.ivars()).is_some_and(|t| t.muted) }
        #[unsafe(method(isPlayingAudioForWebExtensionContext:))]
        fn is_audible(&self, _: &WKWebExtensionContext) -> bool { info(*self.ivars()).is_some_and(|t| t.audible) }
        #[unsafe(method(isLoadingCompleteForWebExtensionContext:))]
        fn is_complete(&self, _: &WKWebExtensionContext) -> bool { info(*self.ivars()).is_none_or(|t| !t.loading) }
        #[unsafe(method(isSelectedForWebExtensionContext:))]
        fn is_selected(&self, _: &WKWebExtensionContext) -> bool { ACTIVE.get() == *self.ivars() }
        #[unsafe(method(shouldGrantPermissionsOnUserGestureForWebExtensionContext:))]
        fn grants_on_click(&self, _: &WKWebExtensionContext) -> bool { true }
        #[unsafe(method(setPinned:forWebExtensionContext:completionHandler:))]
        fn set_pinned(&self, on: bool, _: &WKWebExtensionContext, done: &Done) { tell_tab(*self.ivars(), "pin", on.to_string(), done); }
        #[unsafe(method(setMuted:forWebExtensionContext:completionHandler:))]
        fn set_muted(&self, on: bool, _: &WKWebExtensionContext, done: &Done) { tell_tab(*self.ivars(), "mute", on.to_string(), done); }
        #[unsafe(method(loadURL:forWebExtensionContext:completionHandler:))]
        fn load(&self, url: &NSURL, _: &WKWebExtensionContext, done: &Done) { tell_tab(*self.ivars(), "load", text(Some(url.retain())).unwrap_or_default(), done); }
        #[unsafe(method(reloadFromOrigin:forWebExtensionContext:completionHandler:))]
        fn reload(&self, origin: bool, _: &WKWebExtensionContext, done: &Done) { tell_tab(*self.ivars(), "reload", origin.to_string(), done); }
        #[unsafe(method(goBackForWebExtensionContext:completionHandler:))]
        fn back(&self, _: &WKWebExtensionContext, done: &Done) { tell_tab(*self.ivars(), "back", String::new(), done); }
        #[unsafe(method(goForwardForWebExtensionContext:completionHandler:))]
        fn forward(&self, _: &WKWebExtensionContext, done: &Done) { tell_tab(*self.ivars(), "forward", String::new(), done); }
        #[unsafe(method(activateForWebExtensionContext:completionHandler:))]
        fn activate(&self, _: &WKWebExtensionContext, done: &Done) { tell_tab(*self.ivars(), "activate", String::new(), done); }
        #[unsafe(method(closeForWebExtensionContext:completionHandler:))]
        fn close(&self, _: &WKWebExtensionContext, done: &Done) { tell_tab(*self.ivars(), "close", String::new(), done); }
    }
);

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "PatinaExtensionWindow"]
    struct ExtensionWindow;

    unsafe impl NSObjectProtocol for ExtensionWindow {}

    unsafe impl WKWebExtensionWindow for ExtensionWindow {
        #[unsafe(method_id(tabsForWebExtensionContext:))]
        fn tabs(&self, _: &WKWebExtensionContext) -> Retained<NSArray<Tab>> {
            let ids: Vec<u64> = TABS.with(|tabs| tabs.borrow().iter().map(|t| t.id).collect());
            NSArray::from_retained_slice(&ids.into_iter().filter_map(object).collect::<Vec<_>>())
        }
        #[unsafe(method_id(activeTabForWebExtensionContext:))]
        fn active_tab(&self, _: &WKWebExtensionContext) -> Option<Retained<Tab>> { object(ACTIVE.get()) }
        #[unsafe(method(windowTypeForWebExtensionContext:))]
        fn kind(&self, _: &WKWebExtensionContext) -> WKWebExtensionWindowType { WKWebExtensionWindowType::Normal }
        #[unsafe(method(windowStateForWebExtensionContext:))]
        fn state(&self, _: &WKWebExtensionContext) -> WKWebExtensionWindowState { WKWebExtensionWindowState::Normal }
        #[unsafe(method(isPrivateForWebExtensionContext:))]
        fn is_private(&self, _: &WKWebExtensionContext) -> bool { false }
        #[unsafe(method(focusForWebExtensionContext:completionHandler:))]
        fn focus(&self, _: &WKWebExtensionContext, done: &Done) { tell_tab(0, "focus", String::new(), done); }
    }
);

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "PatinaExtensionDelegate"]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl WKWebExtensionControllerDelegate for Delegate {
        #[unsafe(method_id(webExtensionController:openWindowsForExtensionContext:))]
        fn windows(&self, _: &WKWebExtensionController, _: &WKWebExtensionContext) -> Retained<NSArray<Window>> { NSArray::from_retained_slice(&window().into_iter().collect::<Vec<_>>()) }
        #[unsafe(method_id(webExtensionController:focusedWindowForExtensionContext:))]
        fn focused(&self, _: &WKWebExtensionController, _: &WKWebExtensionContext) -> Option<Retained<Window>> { window() }

        #[unsafe(method(webExtensionController:openNewTabUsingConfiguration:forExtensionContext:completionHandler:))]
        fn open_tab(&self, _: &WKWebExtensionController, wanted: &WKWebExtensionTabConfiguration, _: &WKWebExtensionContext, done: &DynBlock<dyn Fn(*mut Tab, *mut NSError)>) {
            let (url, active) = unsafe { (text(wanted.url()), wanted.shouldBeActive()) };
            send(Event::Open { url, active, reply: wait_for(Reply::Tab(done.copy())) });
        }
        // There is one window, so its pages open as tabs.
        #[unsafe(method(webExtensionController:openNewWindowUsingConfiguration:forExtensionContext:completionHandler:))]
        fn open_window(&self, _: &WKWebExtensionController, wanted: &WKWebExtensionWindowConfiguration, _: &WKWebExtensionContext, done: &DynBlock<dyn Fn(*mut Window, *mut NSError)>) {
            let urls: Vec<String> = unsafe { wanted.tabURLs() }.iter().filter_map(|url| text(Some(url))).collect();
            send(Event::Open { url: urls.into_iter().next(), active: true, reply: wait_for(Reply::Window(done.copy())) });
        }
        #[unsafe(method(webExtensionController:openOptionsPageForExtensionContext:completionHandler:))]
        fn open_options(&self, _: &WKWebExtensionController, context: &WKWebExtensionContext, done: &Done) {
            send(Event::Options(unsafe { context.uniqueIdentifier() }.to_string()));
            done.call((null_mut(),));
        }

        #[unsafe(method(webExtensionController:promptForPermissions:inTab:forExtensionContext:completionHandler:))]
        fn ask_permissions(&self, _: &WKWebExtensionController, wanted: &NSSet<WKWebExtensionPermission>, _: Option<&Tab>, context: &WKWebExtensionContext, done: &DynBlock<dyn Fn(NonNull<NSSet<WKWebExtensionPermission>>, *mut NSDate)>) {
            let what = wanted.iter().map(|p| p.to_string()).collect();
            ask(context, what, Reply::Permissions(wanted.retain(), done.copy()));
        }
        #[unsafe(method(webExtensionController:promptForPermissionToAccessURLs:inTab:forExtensionContext:completionHandler:))]
        fn ask_addresses(&self, _: &WKWebExtensionController, wanted: &NSSet<NSURL>, _: Option<&Tab>, context: &WKWebExtensionContext, done: &DynBlock<dyn Fn(NonNull<NSSet<NSURL>>, *mut NSDate)>) {
            let what = wanted.iter().filter_map(|url| text(Some(url))).collect();
            ask(context, what, Reply::Addresses(wanted.retain(), done.copy()));
        }
        #[unsafe(method(webExtensionController:promptForPermissionMatchPatterns:inTab:forExtensionContext:completionHandler:))]
        fn ask_patterns(&self, _: &WKWebExtensionController, wanted: &NSSet<WKWebExtensionMatchPattern>, _: Option<&Tab>, context: &WKWebExtensionContext, done: &DynBlock<dyn Fn(NonNull<NSSet<WKWebExtensionMatchPattern>>, *mut NSDate)>) {
            let what = wanted.iter().map(|p| unsafe { p.string() }.to_string()).collect();
            ask(context, what, Reply::Patterns(wanted.retain(), done.copy()));
        }

        #[unsafe(method(webExtensionController:didUpdateAction:forExtensionContext:))]
        fn action_changed(&self, _: &WKWebExtensionController, _: &WKWebExtensionAction, _: &WKWebExtensionContext) { send(Event::Changed); }

        #[unsafe(method(webExtensionController:presentPopupForAction:forExtensionContext:completionHandler:))]
        fn show_popup(&self, _: &WKWebExtensionController, action: &WKWebExtensionAction, _: &WKWebExtensionContext, done: &Done) {
            let anchor = ANCHOR.with(|a| a.borrow().clone());
            if let (Some((view, rect)), Some(popover)) = (anchor, unsafe { action.popupPopover() }) {
                // The toolbar is a web view, and those count from the top.
                popover.showRelativeToRect_ofView_preferredEdge(rect, &view, if view.isFlipped() { NSRectEdge::MaxY } else { NSRectEdge::MinY });
            }
            done.call((null_mut(),));
        }
    }
);

fn ask(context: &WKWebExtensionContext, what: Vec<String>, reply: Reply) {
    send(Event::Ask { id: unsafe { context.uniqueIdentifier() }.to_string(), what, reply: wait_for(reply) });
}

pub fn available() -> bool { AnyClass::get(c"WKWebExtensionController").is_some() }

/// Prepare the engine. It costs nothing until an extension is loaded, but views have to know it
/// from the start.
pub fn start(proxy: &EventLoopProxy<UserEvent>) {
    let Some(mtm) = MainThreadMarker::new().filter(|_| available() && ENGINE.with(|e| e.borrow().is_none())) else { return; };
    PROXY.with(|p| *p.borrow_mut() = Some(proxy.clone()));
    unsafe {
        let configuration = match profiles::active_store() {
            _ if profiles::is_guest() => WKWebExtensionControllerConfiguration::nonPersistentConfiguration(mtm),
            Some(id) => WKWebExtensionControllerConfiguration::configurationWithIdentifier(&NSUUID::from_bytes(id), mtm),
            None => WKWebExtensionControllerConfiguration::defaultConfiguration(mtm),
        };
        // Extensions look at this to find out which browser they are in.
        configuration.webViewConfiguration().setApplicationNameForUserAgent(Some(&NSString::from_str(&format!("Version/{} Safari/605.1.15", crate::macos::safari_version().unwrap_or_else(|| "18.6".into())))));
        configuration.setDefaultWebsiteDataStore(Some(&crate::view::normal_jar(mtm)));
        let controller = WKWebExtensionController::initWithConfiguration(WKWebExtensionController::alloc(mtm), &configuration);
        let delegate: Retained<Delegate> = msg_send![super(Delegate::alloc(mtm).set_ivars(())), init];
        let window: Retained<ExtensionWindow> = msg_send![super(ExtensionWindow::alloc(mtm).set_ivars(())), init];
        controller.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        ENGINE.with(|e| *e.borrow_mut() = Some(Engine { controller, window, _delegate: delegate, contexts: HashMap::new() }));
        // Lives as long as the app.
        let keys = RcBlock::new(|event: NonNull<NSEvent>| -> *mut NSEvent { if key(event.as_ref()) { null_mut() } else { event.as_ptr() } });
        if let Some(monitor) = NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &keys) { std::mem::forget(monitor); }
    }
}

/// Keyboard shortcuts of extensions. True if one was meant. Patina's own come first.
fn key(event: &NSEvent) -> bool {
    let Some(mtm) = MainThreadMarker::new().filter(|_| info(ACTIVE.get()).is_some()) else { return false; };
    let contexts: Vec<_> = ENGINE.with(|e| e.borrow().as_ref().map(|e| e.contexts.iter().map(|(id, c)| (id.clone(), c.clone())).collect()).unwrap_or_default());
    for (id, context) in contexts {
        let Some(command) = (unsafe { context.commandForEvent(event) }) else { continue; };
        if NSApplication::sharedApplication(mtm).mainMenu().is_some_and(|menu| menu.performKeyEquivalent(event)) { return true; }
        // Opens the pop-up, which has to know where the button is.
        if unsafe { command.identifier() }.to_string().starts_with("_execute_") { send(Event::Press(id)); return true; }
        return unsafe { context.performCommandForEvent(event) };
    }
    false
}

/// Option-Shift and a letter.
#[cfg(debug_assertions)]
pub fn press_for_test(letter: &str) {
    use objc2_app_kit::{NSEventModifierFlags, NSEventType};
    let text = NSString::from_str(letter);
    let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        NSEventType::KeyDown, NSPoint::new(0.0, 0.0), NSEventModifierFlags::Option | NSEventModifierFlags::Shift, 0.0, 0, None, &text, &text, false, 16);
    if let Some(event) = event { key(&event); }
}

/// Let extensions work in views made from this configuration.
pub fn configure(configuration: &WKWebViewConfiguration) {
    if let Some(controller) = controller() { unsafe { configuration.setWebExtensionController(Some(&controller)); } }
}

pub fn is_extension_page(url: &str) -> bool { url.starts_with("webkit-extension://") }

/// Pages of an extension only open in views made for it.
pub fn page_configuration(url: &str) -> Option<Retained<WKWebViewConfiguration>> {
    let id = url.strip_prefix("webkit-extension://")?.split(['/', '?', '#']).next()?;
    let configuration = unsafe { context(id)?.webViewConfiguration() }?;
    // Shared by all pages of the extension; messages have to be told apart by view.
    unsafe { configuration.setUserContentController(&WKUserContentController::new(MainThreadMarker::new()?)); }
    Some(configuration)
}

/// Start an installed extension. The result arrives as `Event::Loaded`.
pub fn load(extension: &Extension) {
    let (Some(mtm), Some(folder)) = (MainThreadMarker::new(), extensions::folder()) else { return; };
    let id = extension.id.clone();
    if !available() { return; }
    unload(&id);
    if let Err(error) = crate::compat::fit(&folder.join(&id)) { eprintln!("Patina could not fit an extension: {error}"); }
    let extension = extension.clone();
    let url = NSURL::fileURLWithPath_isDirectory(&NSString::from_str(&folder.join(&id).to_string_lossy()), true);
    let ready = RcBlock::new(move |found: *mut WKWebExtension, error: *mut NSError| {
        // SAFETY: WebKit passes a valid object or nil, on the main thread.
        let result = match unsafe { found.as_ref() } {
            Some(found) => run(&extension, found, mtm),
            None => Err(unsafe { error.as_ref() }.map_or_else(|| "It could not be read.".to_string(), |e| e.localizedDescription().to_string())),
        };
        let error = result.err();
        PROBLEMS.with(|all| match &error { Some(error) => { all.borrow_mut().insert(id.clone(), error.clone()); } None => { all.borrow_mut().remove(&id); } });
        // A page that talks to the extension before its background script runs gets no answer.
        let loaded = context(&id).filter(|c| error.is_none() && unsafe { c.webExtension().hasBackgroundContent() });
        let name = id.clone();
        match loaded {
            Some(context) => {
                // Shown until WebKit says that the script runs. Some never get there.
                PROBLEMS.with(|all| all.borrow_mut().insert(name.clone(), "Its background script has not started, so it may not work.".into()));
                let ready = RcBlock::new(move |error: *mut NSError| {
                    // SAFETY: a valid object or nil, on the main thread.
                    let error = unsafe { error.as_ref() }.map(|e| e.localizedDescription().to_string());
                    PROBLEMS.with(|all| match &error { Some(error) => { all.borrow_mut().insert(name.clone(), format!("Its background script did not start: {error}")); } None => { all.borrow_mut().remove(&name); } });
                    send(Event::Loaded { id: name.clone(), error });
                });
                unsafe { context.loadBackgroundContentWithCompletionHandler(&ready); }
            }
            None => send(Event::Loaded { id: name, error }),
        }
    });
    unsafe { WKWebExtension::extensionWithResourceBaseURL_completionHandler(&url, &ready, mtm); }
}

fn run(extension: &Extension, found: &WKWebExtension, mtm: MainThreadMarker) -> Result<(), String> {
    let controller = controller().ok_or("Extensions are not available.")?;
    unsafe {
        let context = WKWebExtensionContext::contextForExtension(found);
        context.setUniqueIdentifier(&NSString::from_str(&extension.id));
        // Fixed, so that what the extension saves is found again.
        if let Some(base) = NSURL::URLWithString(&NSString::from_str(&format!("webkit-extension://{}/", extension.id))) { context.setBaseURL(&base); }
        context.setInspectable(true);
        for permission in &extension.permissions { context.setPermissionStatus_forPermission(WKWebExtensionContextPermissionStatus::GrantedExplicitly, &NSString::from_str(permission)); }
        for host in &extension.hosts {
            if let Some(pattern) = WKWebExtensionMatchPattern::matchPatternWithString(&NSString::from_str(host), mtm) { context.setPermissionStatus_forMatchPattern(WKWebExtensionContextPermissionStatus::GrantedExplicitly, &pattern); }
        }
        if let Some(icon) = found.iconForSize(NSSize::new(64.0, 64.0)).and_then(|image| data_url(&image, 64.0)) { ICONS.with(|all| all.borrow_mut().insert(extension.id.clone(), icon)); }
        controller.loadExtensionContext_error(&context).map_err(|e| e.localizedDescription().to_string())?;
        ENGINE.with(|e| if let Some(engine) = &mut *e.borrow_mut() { engine.contexts.insert(extension.id.clone(), context); });
    }
    Ok(())
}

pub fn unload(id: &str) {
    let context = ENGINE.with(|e| e.borrow_mut().as_mut().and_then(|e| e.contexts.remove(id)));
    if let (Some(context), Some(controller)) = (context, controller()) { let _ = unsafe { controller.unloadExtensionContext_error(&context) }; }
}

/// Stop an extension for good and delete what it saved.
pub fn forget(id: &str) {
    PROBLEMS.with(|all| all.borrow_mut().remove(id));
    ICONS.with(|all| all.borrow_mut().remove(id));
    let (Some(context), Some(controller), Some(mtm)) = (context(id), controller(), MainThreadMarker::new()) else { return; };
    let (target, name) = (controller.clone(), id.to_string());
    let found = RcBlock::new(move |record: *mut WKWebExtensionDataRecord| {
        // SAFETY: a valid object or nil, on the main thread.
        if let Some(record) = unsafe { Retained::retain(record) } {
            unsafe { target.removeDataOfTypes_fromDataRecords_completionHandler(&WKWebExtensionController::allExtensionDataTypes(mtm), &NSArray::from_retained_slice(&[record]), &RcBlock::new(|| {})); }
        }
        unload(&name);
    });
    unsafe { controller.fetchDataRecordOfTypes_forExtensionContext_completionHandler(&WKWebExtensionController::allExtensionDataTypes(mtm), &context, &found); }
}

/// Is any extension running? If not, nobody needs to know about tabs.
pub fn is_active() -> bool { ENGINE.with(|e| e.borrow().as_ref().is_some_and(|e| !e.contexts.is_empty())) }

/// Tell extensions what changed since the last call.
pub fn sync(tabs: Vec<TabInfo>, active: u64) {
    let (Some(controller), Some(mtm)) = (controller(), MainThreadMarker::new()) else { return; };
    let old = TABS.with(|t| t.replace(tabs.clone()));
    let previous = ACTIVE.replace(active);
    unsafe {
        for gone in old.iter().filter(|o| !tabs.iter().any(|t| t.id == o.id)) {
            if let Some(tab) = object(gone.id) { controller.didCloseTab_windowIsClosing(&tab, false); }
            OBJECTS.with(|all| all.borrow_mut().remove(&gone.id));
        }
        for tab in &tabs {
            let Some(before) = old.iter().find(|o| o.id == tab.id) else {
                let made: Retained<ExtensionTab> = msg_send![super(ExtensionTab::alloc(mtm).set_ivars(tab.id)), init];
                OBJECTS.with(|all| all.borrow_mut().insert(tab.id, made));
                if let Some(tab) = object(tab.id) { controller.didOpenTab(&tab); }
                continue;
            };
            let mut changed = WKWebExtensionTabChangedProperties::empty();
            for (differs, what) in [
                (before.title != tab.title, WKWebExtensionTabChangedProperties::Title), (before.url != tab.url, WKWebExtensionTabChangedProperties::URL),
                (before.loading != tab.loading, WKWebExtensionTabChangedProperties::Loading), (before.pinned != tab.pinned, WKWebExtensionTabChangedProperties::Pinned),
                (before.muted != tab.muted, WKWebExtensionTabChangedProperties::Muted), (before.audible != tab.audible, WKWebExtensionTabChangedProperties::PlayingAudio),
            ] { if differs { changed |= what; } }
            if !changed.is_empty() { if let Some(tab) = object(tab.id) { controller.didChangeTabProperties_forTab(changed, &tab); } }
        }
        if previous != active { if let Some(tab) = object(active) { controller.didActivateTab_previousActiveTab(&tab, object(previous).as_deref()); } }
    }
}

/// The tab an extension asked for is open.
pub fn opened(reply: u64, tab: u64) {
    match REPLIES.with(|all| all.borrow_mut().remove(&reply)) {
        Some(Reply::Tab(done)) => done.call((object(tab).map_or(null_mut(), |t| Retained::as_ptr(&t).cast_mut()), null_mut())),
        Some(Reply::Window(done)) => done.call((window().map_or(null_mut(), |w| Retained::as_ptr(&w).cast_mut()), null_mut())),
        _ => {}
    }
}

/// Answer `Event::Ask`.
pub fn answer(reply: u64, allow: bool) {
    fn give<T: Message>(wanted: Retained<NSSet<T>>, allow: bool, done: &DynBlock<dyn Fn(NonNull<NSSet<T>>, *mut NSDate)>) {
        let set = if allow { wanted } else { NSSet::new() };
        done.call((NonNull::from(&*set), null_mut()));
    }
    match REPLIES.with(|all| all.borrow_mut().remove(&reply)) {
        Some(Reply::Permissions(wanted, done)) => give(wanted, allow, &done),
        Some(Reply::Addresses(wanted, done)) => give(wanted, allow, &done),
        Some(Reply::Patterns(wanted, done)) => give(wanted, allow, &done),
        _ => {}
    }
}

/// The button of an extension was clicked. `view` and `rect` say where a pop-up belongs.
pub fn click(id: &str, view: &wry::WebView, (x, y, width, height): (f64, f64, f64, f64)) {
    use wry::WebViewExtMacOS;
    let Some(context) = context(id) else { return; };
    let view: Retained<NSView> = Retained::into_super(Retained::into_super(view.webview()));
    let y = if view.isFlipped() { y } else { view.bounds().size.height - y - height };
    ANCHOR.with(|a| *a.borrow_mut() = Some((view, NSRect::new(NSPoint::new(x, y), NSSize::new(width, height)))));
    let tab = object(ACTIVE.get());
    unsafe {
        if let Some(tab) = &tab { context.userGesturePerformedInTab(tab); }
        context.performActionForTab(tab.as_deref());
    }
}

pub fn options_page(id: &str) -> Option<String> { text(unsafe { context(id)?.optionsPageURL() }) }

/// (label, icon, badge, enabled) of an extension's button for the active tab.
pub fn button(id: &str) -> Option<(String, String, String, bool)> {
    let context = context(id)?;
    let action = unsafe { context.actionForTab(object(ACTIVE.get()).as_deref()) }?;
    let icon = unsafe { action.iconForSize(NSSize::new(32.0, 32.0)) }.and_then(|image| data_url(&image, 32.0));
    unsafe { Some((action.label().to_string(), icon.or_else(|| self::icon(id)).unwrap_or_default(), action.badgeText().to_string(), action.isEnabled())) }
}

pub fn icon(id: &str) -> Option<String> { ICONS.with(|all| all.borrow().get(id).cloned()) }
pub fn problems() -> HashMap<String, String> { PROBLEMS.with(|all| all.borrow().clone()) }

/// What the extension wanted but WebKit could not do, for the test channel.
#[cfg(debug_assertions)]
pub fn errors(id: &str) -> Vec<String> { context(id).map(|c| unsafe { c.errors() }.iter().map(|e| e.localizedDescription().to_string()).collect()).unwrap_or_default() }
/// The pop-up that is open now, for the test channel.
#[cfg(debug_assertions)]
pub fn popup(id: &str) -> Option<Retained<WKWebView>> { unsafe { context(id)?.actionForTab(object(ACTIVE.get()).as_deref())?.popupWebView() } }

fn data_url(image: &NSImage, size: f64) -> Option<String> {
    image.setSize(NSSize::new(size, size));
    let bitmap = NSBitmapImageRep::initWithData(NSBitmapImageRep::alloc(), &*image.TIFFRepresentation()?)?;
    let png = unsafe { bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) }?;
    let bytes = png.to_vec();
    (bytes.len() < 300_000).then(|| format!("data:image/png;base64,{}", crate::icons::base64(&bytes)))
}
