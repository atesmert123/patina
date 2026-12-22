//! Platform features behind one interface. macOS gets the real thing from `macos.rs`;
//! elsewhere each call degrades to something harmless.
use crate::view::UserEvent;
use winit::{event_loop::EventLoopProxy, window::Window};
use wry::WebView;

#[cfg(target_os = "macos")]
pub use mac::*;
#[cfg(not(target_os = "macos"))]
pub use other::*;

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use crate::macos;
    pub use crate::macos::{quarantine, confirm, copy_text, export_pdf, open_external, popup_menu, prompt_text, raise, restore_state, session_state, set_blocker, set_menu_keys, set_muted, snapshot, stop, Attached, MenuItem};
    use wry::WebViewExtMacOS;

    pub fn attach_tab(view: &WebView, tab_id: u64, proxy: &EventLoopProxy<UserEvent>) -> Option<Attached> {
        let send = |make: Box<dyn Fn() -> UserEvent>| { let proxy = proxy.clone(); move || { let _ = proxy.send_event(make()); } };
        let (url, nav, progress, audio, fail, download, open) = (proxy.clone(), proxy.clone(), proxy.clone(), proxy.clone(), proxy.clone(), proxy.clone(), proxy.clone());
        Some(macos::attach(view, macos::Hooks {
            on_url: Box::new(move |value| { let _ = url.send_event(UserEvent::UrlChanged { tab_id, url: value }); }),
            on_nav: Box::new(move |back, forward| { let _ = nav.send_event(UserEvent::NavState { tab_id, back, forward }); }),
            on_progress: Box::new(move |value| { let _ = progress.send_event(UserEvent::Progress { tab_id, value }); }),
            on_audio: Box::new(move |playing| { let _ = audio.send_event(UserEvent::Audio { tab_id, playing }); }),
            on_fail: Box::new(move |e| {
                if e.cancelled() { let _ = fail.send_event(UserEvent::LoadStopped { tab_id }); return; }
                let _ = fail.send_event(UserEvent::LoadFailed { tab_id, url: e.url, domain: e.domain, code: e.code, message: e.message, certificate: e.is_cert, committed: e.committed }); }),
            on_crash: Box::new(send(Box::new(move || UserEvent::Crashed { tab_id }))),
            on_close: Box::new(send(Box::new(move || UserEvent::CloseRequested { tab_id }))),
            on_download: Box::new(move |event| {
                let _ = download.send_event(match event {
                    macos::DownloadEvent::Started { id, url } => UserEvent::DownloadId { id, url },
                    macos::DownloadEvent::Progress { id, received, total } => UserEvent::DownloadProgress { id, received, total },
                    macos::DownloadEvent::Finished { id, success } => UserEvent::DownloadFinished { id, success },
                });
            }),
            on_open_tab: Box::new(move |url, background| { let _ = open.send_event(UserEvent::OpenTab { from: tab_id, url, background }); }),
        }))
    }

    pub fn set_app_icon(style: &str) { 
        use objc2::{AnyThread, MainThreadMarker};
        let Some(main) = MainThreadMarker::new() else { return; };
        let data = objc2_foundation::NSData::with_bytes(crate::icons::icns(style));
        let image = objc2_app_kit::NSImage::initWithData(objc2_app_kit::NSImage::alloc(), &data);
        // SAFETY: called on the main thread with a valid image or nil.
        unsafe { objc2_app_kit::NSApplication::sharedApplication(main).setApplicationIconImage(image.as_deref()) };
    }
    pub fn cancel_download(id: u64) -> bool { macos::cancel_download(id); true }

    /// Receive links and files opened with Patina. Has to happen before the event loop runs, or
    /// the link that started Patina is lost.
    pub fn before_run(proxy: &EventLoopProxy<UserEvent>) {
        let urls = proxy.clone();
        macos::on_open_urls(Box::new(move |list| { let _ = urls.send_event(UserEvent::OpenUrls(list)); }));
    }

    pub fn on_resumed(proxy: &EventLoopProxy<UserEvent>) {
        use std::sync::Once;
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            let menu = proxy.clone();
            macos::install_menu(Box::new(move |id| { let _ = menu.send_event(UserEvent::Action(id.to_string())); }));
        });
    }

    fn ns_window(window: &Window) -> Option<objc2::rc::Retained<objc2_app_kit::NSWindow>> {
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let RawWindowHandle::AppKit(handle) = window.window_handle().ok()?.as_raw() else { return None; };
        // SAFETY: winit's handle is a live NSView for as long as `window` is borrowed.
        unsafe { &*handle.ns_view.as_ptr().cast::<objc2_app_kit::NSView>() }.window()
    }

    /// For pictures of the window, in the test channel.
    #[cfg(debug_assertions)]
    pub fn window_number(window: &Window) -> isize { ns_window(window).map_or(0, |w| w.windowNumber()) }

    /// `color` is #rrggbb.
    pub fn set_window_color(window: &Window, color: &str) {
        let (Some(window), Ok(rgb)) = (ns_window(window), u32::from_str_radix(color.trim_start_matches('#'), 16)) else { return; };
        let part = |shift: u32| f64::from((rgb >> shift) & 255) / 255.0;
        window.setBackgroundColor(Some(&objc2_app_kit::NSColor::colorWithSRGBRed_green_blue_alpha(part(16), part(8), part(0), 1.0)));
    }

    /// Cut the corners off a page and draw a fine line around it. Radius 0 undoes both.
    pub fn round_corners(view: &WebView, radius: f64, dark: bool) {
        let view = view.webview();
        view.setWantsLayer(true);
        let Some(layer) = view.layer() else { return; };
        layer.setCornerRadius(radius);
        layer.setMasksToBounds(radius > 0.0);
        layer.setBorderWidth(if radius > 0.0 { 1.0 } else { 0.0 });
        let (white, alpha) = if dark { (1.0, 0.13) } else { (0.0, 0.14) };
        layer.setBorderColor(Some(&objc2_core_graphics::CGColor::new_generic_gray(white, alpha)));
        // SAFETY: a constant that is always there.
        layer.setCornerCurve(unsafe { objc2_quartz_core::kCACornerCurveContinuous });
    }

    pub fn reparent(view: &WebView, window: &Window) -> bool {
        let Some(ns_window) = ns_window(window) else { return false; };
        view.reparent(objc2::rc::Retained::as_ptr(&ns_window).cast_mut()).is_ok()
    }

    /// Compiling the block lists once needs a lot of memory; hand what is left over back to the system.
    pub fn release_memory() {
        unsafe extern "C" { fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize; }
        // SAFETY: a null zone and goal 0 mean "every zone, as much as possible".
        unsafe { malloc_zone_pressure_relief(std::ptr::null_mut(), 0); }
    }

    pub fn reload_from_origin(view: &WebView) { unsafe { let _ = view.webview().reloadFromOrigin(); } }

    /// Replace the scripts a view runs at the start of each page: (script, main frame only).
    pub fn set_scripts(view: &WebView, scripts: &[(String, bool)]) {
        use objc2::{MainThreadMarker, MainThreadOnly};
        use objc2_web_kit::{WKUserScript, WKUserScriptInjectionTime};
        // The first is wry's own bridge for `window.ipc`, which it only installs when it makes a view.
        const BRIDGE: &str = "Object.defineProperty(window, 'ipc', { value: Object.freeze({ postMessage: function(s) { window.webkit.messageHandlers.ipc.postMessage(s) } }) });";
        let Some(main) = MainThreadMarker::new() else { return; };
        let controller = view.manager();
        // SAFETY: main thread only, on a live view.
        unsafe {
            controller.removeAllUserScripts();
            for (source, main_only) in std::iter::once((BRIDGE, true)).chain(scripts.iter().map(|(s, m)| (s.as_str(), *m))) {
                let script = WKUserScript::initWithSource_injectionTime_forMainFrameOnly(WKUserScript::alloc(main), &objc2_foundation::NSString::from_str(source), WKUserScriptInjectionTime::AtDocumentStart, main_only);
                controller.addUserScript(&script);
            }
        }
    }

    pub fn set_user_agent(view: &WebView, agent: Option<&str>) {
        // SAFETY: main thread only, on a live view.
        unsafe { view.webview().setCustomUserAgent(agent.map(objc2_foundation::NSString::from_str).as_deref()) };
    }

    pub fn trash_file(path: &str) -> bool {
        let url = objc2_foundation::NSURL::fileURLWithPath(&objc2_foundation::NSString::from_str(path));
        objc2_foundation::NSFileManager::defaultManager().trashItemAtURL_resultingItemURL_error(&url, None).is_ok()
    }

    pub fn pick_folder() -> Option<String> {
        let panel = objc2_app_kit::NSOpenPanel::openPanel(objc2::MainThreadMarker::new()?);
        panel.setCanChooseDirectories(true);
        panel.setCanChooseFiles(false);
        panel.setCanCreateDirectories(true);
        if panel.runModal() != objc2_app_kit::NSModalResponseOK { return None; }
        panel.URL()?.path().map(|p| p.to_string())
    }

    /// Let someone choose the file or folder of an extension.
    pub fn pick_extension() -> Option<std::path::PathBuf> {
        let panel = objc2_app_kit::NSOpenPanel::openPanel(objc2::MainThreadMarker::new()?);
        panel.setCanChooseDirectories(true);
        panel.setCanChooseFiles(true);
        panel.setMessage(Some(&objc2_foundation::NSString::from_str("Choose a .zip, .crx or .xpi file, or a folder with a manifest.json.")));
        if panel.runModal() != objc2_app_kit::NSModalResponseOK { return None; }
        panel.URL()?.path().map(|p| p.to_string().into())
    }

    pub fn remove_store(store: [u8; 16], proxy: &EventLoopProxy<UserEvent>) {
        use wry::WebViewExtDarwin;
        let proxy = proxy.clone();
        // "Still in use" is not an error to report: it is tried again at the next start.
        WebView::remove_data_store(&store, move |result| if result.is_ok() { let _ = proxy.send_event(UserEvent::StoreRemoved { store }); });
    }

    pub fn is_loading(view: &WebView) -> bool { unsafe { view.webview().isLoading() } }

    /// Clear cookies and site data of the profile and of `stores`, whether or not a tab uses them.
    pub fn clear_site_data(stores: &[[u8; 16]], done: impl Fn() + 'static) -> bool {
        use objc2_web_kit::WKWebsiteDataStore;
        let Some(main) = objc2::MainThreadMarker::new() else { return false; };
        // SAFETY: main thread only; the blocks own what they use.
        unsafe {
            let jars: Vec<_> = std::iter::once(crate::view::normal_jar(main))
                .chain(stores.iter().map(|id| WKWebsiteDataStore::dataStoreForIdentifier(&objc2_foundation::NSUUID::from_bytes(*id), main))).collect();
            let left = std::rc::Rc::new(std::cell::Cell::new(jars.len()));
            let done = std::rc::Rc::new(done);
            for jar in jars {
                let (left, done) = (left.clone(), done.clone());
                let finished = block2::RcBlock::new(move || { left.set(left.get() - 1); if left.get() == 0 { done(); } });
                jar.removeDataOfTypes_modifiedSince_completionHandler(&WKWebsiteDataStore::allWebsiteDataTypes(main), &objc2_foundation::NSDate::distantPast(), &finished);
            }
        }
        true
    }
}

#[cfg(not(target_os = "macos"))]
#[allow(dead_code)]
mod other {
    use super::*;
    use std::{collections::BTreeMap, path::PathBuf};

    pub struct Attached;
    pub enum MenuItem { Action { id: String, label: String, checked: bool, enabled: bool }, Submenu(String, Vec<MenuItem>), Separator }
    pub fn attach_tab(_: &WebView, _: u64, _: &EventLoopProxy<UserEvent>) -> Option<Attached> { None }
    pub fn before_run(_: &EventLoopProxy<UserEvent>) {}
    pub fn on_resumed(_: &EventLoopProxy<UserEvent>) {}
    pub fn set_window_color(_: &Window, _: &str) {}
    pub fn round_corners(_: &WebView, _: f64, _: bool) {}
    pub fn release_memory() {}
    pub fn quarantine(_: &std::path::Path) {}
    pub fn set_app_icon(_: &str) {}
    pub fn session_state(_: &WebView) -> Option<Vec<u8>> { None }
    pub fn restore_state(_: &WebView, _: &[u8]) -> bool { false }
    pub fn set_muted(view: &WebView, muted: bool) { let _ = view.evaluate_script(&format!("document.querySelectorAll('video,audio').forEach(m=>m.muted={muted})")); }
    pub fn stop(view: &WebView) { let _ = view.evaluate_script("window.stop()"); }
    /// Child views stack in creation order here, and the overlays are created last.
    pub fn raise(_: &WebView) {}
    pub fn set_blocker(_: &WebView, _: &[&str]) {}
    pub fn set_menu_keys(_: &BTreeMap<String, String>, _: bool) {}
    pub fn popup_menu(_: &[MenuItem]) -> Option<String> { None }
    /// There is no native text prompt here, so the suggested name is used.
    pub fn prompt_text(_: &str, _: &str, default: &str) -> Option<String> { Some(default.to_string()) }
    pub fn confirm(_: &str, _: &str, _: &str) -> bool { false }
    pub fn snapshot(_: &WebView, _: PathBuf, _: bool, done: Box<dyn Fn(bool)>) { done(false); }
    pub fn export_pdf(view: &WebView, _: PathBuf, _: Box<dyn Fn(bool)>) { let _ = view.print(); }
    pub fn cancel_download(_: u64) -> bool { false }
    pub fn copy_text(_: &str) {}
    pub fn reparent(_: &WebView, _: &Window) -> bool { false }
    pub fn reload_from_origin(view: &WebView) { let _ = view.reload(); }
    pub fn set_scripts(_: &WebView, _: &[(String, bool)]) {}
    pub fn set_user_agent(_: &WebView, _: Option<&str>) {}
    pub fn remove_store(_: [u8; 16], _: &EventLoopProxy<UserEvent>) {}
    pub fn is_loading(_: &WebView) -> bool { false }
    pub fn clear_site_data(_: &[[u8; 16]], _: impl Fn() + 'static) -> bool { false }
    /// There is no portable trash; the file is deleted.
    pub fn trash_file(path: &str) -> bool { std::fs::remove_file(path).is_ok() }
    pub fn pick_folder() -> Option<String> { None }
    pub fn pick_extension() -> Option<PathBuf> { None }
    pub fn open_external(url: &str) {
        #[cfg(target_os = "windows")]
        { let _ = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).spawn(); }
        #[cfg(not(target_os = "windows"))]
        { let _ = crate::profiles::command("xdg-open").arg(url).spawn(); }
    }
}

/// Show a downloaded file in the file manager.
pub fn reveal_download(path: &str) {
    let file = std::path::Path::new(path);
    if !file.exists() { return; }
    #[cfg(target_os = "macos")]
    { let _ = std::process::Command::new("open").arg("-R").arg(file).spawn(); }
    #[cfg(target_os = "windows")]
    { let _ = std::process::Command::new("explorer").arg(format!("/select,{}", file.display())).spawn(); }
    #[cfg(all(unix, not(target_os = "macos")))]
    { if let Some(parent) = file.parent() { let _ = crate::profiles::command("xdg-open").arg(parent).spawn(); } }
}

pub fn open_download(path: &str) {
    let file = std::path::Path::new(path);
    if !file.exists() { return; }
    #[cfg(target_os = "macos")]
    { let _ = std::process::Command::new("open").arg(file).spawn(); }
    // Not through `cmd /C start`, which would interpret characters in the file name.
    #[cfg(target_os = "windows")]
    { let _ = std::process::Command::new("explorer").arg(file).spawn(); }
    #[cfg(all(unix, not(target_os = "macos")))]
    { let _ = crate::profiles::command("xdg-open").arg(file).spawn(); }
}
