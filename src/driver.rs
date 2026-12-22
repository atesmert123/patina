//! Remote control for automated tests. Exists only in debug builds, and only listens when
//! PATINA_DRIVER=1 is set. Commands arrive on stdin, one per line; answers go to stdout as
//! `#<n> <json>` where n is the number given in the command.
//!
//!   <n> state                     tabs and everything around them
//!   <n> eval <view> <script>      run a script: a tab id, `active`, `chrome`, `overlay` or `menu`
//!   <n> ipc <view> <message>      pretend one of our own views sent a message
//!   <n> action <id>               run a browser command
//!   <n> size <width> <height>     resize the window
use crate::{
    browser::{Browser, CHROME, MENU, OVERLAY, POPUP_CHROME},
    native,
    view::UserEvent,
};
use std::io::{BufRead, Write};
use winit::{dpi::LogicalSize, event_loop::EventLoopProxy};

pub fn start(proxy: EventLoopProxy<UserEvent>) {
    if std::env::var("PATINA_DRIVER").as_deref() != Ok("1") { return; }
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if proxy.send_event(UserEvent::Driver(line)).is_err() { break; }
        }
    });
}

pub fn answer(n: &str, value: impl std::fmt::Display) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "#{n} {value}");
    let _ = out.flush();
}

impl Browser {
    pub fn drive(&mut self, line: &str) {
        let mut parts = line.splitn(3, ' ');
        let (n, command, rest) = (parts.next().unwrap_or("0"), parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        let (target, text) = rest.split_once(' ').unwrap_or((rest, ""));
        match command {
            "state" => {
                let tabs: Vec<_> = self.all_tabs().map(|t| serde_json::json!({
                    "id": t.id, "url": t.url, "title": t.title, "live": t.view.is_some(), "loading": t.loading, "private": t.incognito, "space": t.space, "group": t.group, "pinned": t.pinned,
                    "back": t.can_back, "forward": t.can_forward, "blocked": t.blocked, "zoom": t.zoom, "error": t.error.as_ref().map(|e| (e.code, e.message.clone())), "audible": t.audible, "muted": t.muted, "favicon": t.favicon,
                })).collect();
                let mut running: Vec<&u64> = self.live_downloads.keys().collect();
                running.sort();
                answer(n, serde_json::json!({ "tabs": tabs, "active": self.active, "space": self.space, "groups": self.groups, "split": self.split, "popouts": self.popouts.len(), "closed": self.closed.len(),
                    "overlay": format!("{:?}", self.overlay.mode), "items": self.overlay.items, "selected": self.overlay.selected, "menu": self.menu_open, "blockers": self.blockers, "history": self.settings.history.len(),
                    "downloads": self.settings.downloads, "live_downloads": running, "bookmarks": self.settings.bookmarks, "size": [self.size.width, self.size.height] }));
            }
            #[cfg(target_os = "macos")]
            "window" => answer(n, serde_json::json!(self.window.as_ref().map_or(0, |w| crate::native::window_number(w)))),
            // A newer version, as if it was found in the store.
            "ext-update" => { match crate::extensions::prepare_path(std::path::Path::new(rest)) { Ok(package) => self.update_extension(package), Err(error) => eprintln!("{error}") } answer(n, "true"); }
            #[cfg(target_os = "macos")]
            "ext-key" => { crate::webext::press_for_test(rest); answer(n, "true"); }
            "ext-command" => { self.extension_command(target, text); answer(n, "true"); }
            // Install an extension from a folder or link without asking.
            "install" => { let result = if rest.starts_with("https:") { crate::extensions::prepare_link(rest) } else { crate::extensions::prepare_path(std::path::Path::new(rest)) }.and_then(|package| self.finish_extension(package)); answer(n, serde_json::json!(result)); }
            #[cfg(target_os = "macos")]
            "extensions" => {
                let list: Vec<_> = crate::extensions::installed().into_iter().map(|e| serde_json::json!({ "id": e.id, "name": e.name, "enabled": e.enabled, "ready": self.ready_extensions.contains(&e.id), "problem": crate::webext::problems().get(&e.id), "errors": crate::webext::errors(&e.id), "button": crate::webext::button(&e.id).map(|b| (b.0, b.2, b.3, b.1.len())), "options": crate::webext::options_page(&e.id) })).collect();
                answer(n, serde_json::json!(list));
            }
            #[cfg(target_os = "macos")]
            "popup-eval" => {
                let Some(view) = crate::webext::popup(target) else { return answer(n, "\"no popup\""); };
                let number = n.to_string();
                let done = block2::RcBlock::new(move |value: *mut objc2::runtime::AnyObject, _: *mut objc2_foundation::NSError| {
                    let text = unsafe { value.as_ref() }.and_then(|v| v.downcast_ref::<objc2_foundation::NSString>()).map(|s| s.to_string());
                    answer(&number, serde_json::json!(text));
                });
                unsafe { view.evaluateJavaScript_completionHandler(&objc2_foundation::NSString::from_str(text), Some(&done)); }
            }
            "eval" => {
                let view = match target {
                    "chrome" => self.chrome.as_ref(),
                    "overlay" => self.overlay.view.as_ref(),
                    "menu" => self.menu.as_ref(),
                    "active" => self.tab(self.active).and_then(|t| t.view.as_ref()),
                    id => id.parse::<u64>().ok().and_then(|id| match id.checked_sub(POPUP_CHROME) {
                        Some(tab) if tab > 0 && id < OVERLAY => self.popouts.iter().find(|p| p.tab.id == tab).map(|p| &p.chrome),
                        _ => self.tab(id).and_then(|t| t.view.as_ref()),
                    }),
                };
                let Some(view) = view else { return answer(n, "\"no such view\""); };
                let number = n.to_string();
// Not through `eval`, which the built-in pages' own policy forbids.
                let _ = view.evaluate_script_with_callback(text, move |result| answer(&number, if result.is_empty() { "null".into() } else { result }));
            }
            "ipc" => {
                let id = match target { "chrome" => CHROME, "overlay" => OVERLAY, "menu" => MENU, "active" => self.active, id => id.parse().unwrap_or(CHROME) };
                let origin = self.tab(id).map(|t| t.url.clone()).unwrap_or_default();
                self.handle_ipc(id, &origin, text);
                answer(n, "true");
            }
            "action" => { let _ = self.proxy.send_event(UserEvent::Action(rest.into())); answer(n, "true"); }
            "size" => {
                if let (Some(window), Ok(w), Ok(h)) = (&self.window, target.parse::<f64>(), text.parse::<f64>()) { let _ = window.request_inner_size(LogicalSize::new(w, h)); }
                answer(n, "true");
            }
            "shot" => {
                let number = n.to_string();
                let view = match target { "chrome" => self.chrome.as_ref(), "overlay" => self.overlay.view.as_ref(), "menu" => self.menu.as_ref(), _ => self.tab(self.active).and_then(|t| t.view.as_ref()) };
                if let Some(view) = view { native::snapshot(view, text.into(), false, Box::new(move |ok| answer(&number, ok))); } else { answer(n, "false"); }
            }
            _ => answer(n, "\"unknown command\""),
        }
        self.mark();
    }
}
