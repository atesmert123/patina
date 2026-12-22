//! The browser's side of extensions: installing, their toolbar buttons, and what they ask for.
use crate::{
    browser::Browser,
    extensions::{self, Event, Extension, Package},
    native::{self, MenuItem},
    view::{is_web, UserEvent, NEWTAB},
    webext,
};
use serde_json::{json, Value};
use std::time::Duration;

/// For the Settings page.
pub fn page_data() -> Value { json!({ "available": webext::available(), "list": extensions::page_data(&webext::problems(), webext::icon) }) }

fn asks_nothing_new(old: &Extension, new: &Extension) -> bool { new.permissions.iter().all(|p| old.permissions.contains(p)) && new.hosts.iter().all(|h| old.hosts.contains(h)) }

impl Browser {
    /// Start the extensions, then open the tabs: their scripts have to be there first. Returns
    /// false if there is nothing to wait for.
    pub fn start_extensions(&mut self) -> bool {
        webext::start(&self.proxy);
        extensions::sweep();
        let list: Vec<Extension> = extensions::installed().into_iter().filter(|e| e.enabled).collect();
        if list.is_empty() || !webext::available() { return false; }
        self.starting = list.iter().map(|e| e.id.clone()).collect();
        for extension in &list { webext::load(extension); }
        self.look_for_updates();
        // One that hangs must not keep the tabs away.
        self.check_extensions_soon();
        true
    }

    /// Not during the start. A computer that sleeps for days is why this asks every half hour.
    fn look_for_updates(&self) {
        if crate::profiles::is_guest() { return; }
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(60));
            while proxy.send_event(UserEvent::Extension(Event::CheckUpdates)).is_ok() { std::thread::sleep(Duration::from_secs(1800)); }
        });
    }

    fn check_extensions_soon(&self) {
        let proxy = self.proxy.clone();
        std::thread::spawn(move || { std::thread::sleep(Duration::from_secs(2)); let _ = proxy.send_event(UserEvent::Extension(Event::Started)); });
    }

    pub fn sync_extensions(&self) {
        #[cfg(target_os = "macos")]
        {
            use wry::WebViewExtMacOS;
            if !webext::is_active() { return; }
            let tabs = self.all_tabs().filter(|t| !t.incognito).map(|t| webext::TabInfo {
                id: t.id, title: t.label(), url: if t.is_blank() { String::new() } else { t.url.clone() }, pinned: t.pinned, muted: t.muted, audible: t.audible, loading: t.loading,
                view: t.view.as_ref().map(|view| objc2::rc::Retained::into_super(view.webview())),
            }).collect();
            webext::sync(tabs, self.active);
        }
    }

    pub fn extension_event(&mut self, event: Event) {
        match event {
            Event::Prepared(Ok(package)) => self.confirm_extension(package),
            Event::Prepared(Err(error)) => self.feedback(false, &error),
            Event::Loaded { id, error } => {
                if let Some(error) = error { eprintln!("Patina could not start an extension: {error}"); }
                self.starting.remove(&id);
                #[cfg(debug_assertions)]
                self.ready_extensions.insert(id);
                if self.starting.is_empty() { self.tabs_may_open(); }
                self.extensions_changed();
            }
            // Settings shows which ones did not start.
            Event::Started => { self.tabs_may_open(); if !webext::problems().is_empty() { self.extensions_changed(); } }
            Event::Changed => { self.extension_buttons.take(); self.mark(); }
            Event::Press(id) => if let Some(chrome) = &self.chrome { let _ = chrome.evaluate_script(&format!("patina.pressExtension({})", crate::view::script_json(&id))); },
            Event::CheckUpdates => {
                if !self.settings.extension_updates { return; }
                let list: Vec<Extension> = extensions::installed().into_iter().filter(|e| e.enabled && !e.source.is_empty()).collect();
                if list.is_empty() || !extensions::updates_are_due() { return; }
                let proxy = self.proxy.clone();
                std::thread::spawn(move || extensions::find_updates(list, |package| { let _ = proxy.send_event(UserEvent::Extension(Event::Updated(package))); }));
            }
            Event::Updated(package) => self.update_extension(package),
            Event::Options(id) => self.open_extension_options(&id),
            Event::Open { url, active, reply } => {
                // Never files or Patina's own pages.
                let url = url.unwrap_or_else(|| NEWTAB.into());
                if url != NEWTAB && !is_web(&url) && !webext::is_extension_page(&url) { return webext::opened(reply, 0); }
                let id = self.add_tab(&url, false, None);
                if active { self.activate(id); } else { self.ensure_view(id); }
                self.sync_extensions();
                webext::opened(reply, id);
            }
            Event::Ask { id, what, reply } => {
                let name = extensions::installed().into_iter().find(|e| e.id == id).map(|e| e.name).unwrap_or_default();
                let (hosts, permissions): (Vec<String>, Vec<String>) = what.into_iter().partition(|w| w.contains("://") || w == "<all_urls>");
                let allow = native::confirm(&format!("“{name}” wants to do more"), &extensions::explain(&permissions, &hosts), "Allow");
                if allow {
                    // Single addresses count for this visit only.
                    let patterns = hosts.into_iter().filter(|h| h.contains('*') || h == "<all_urls>");
                    let _ = extensions::update(|list| if let Some(e) = list.iter_mut().find(|e| e.id == id) { e.permissions.extend(permissions); e.hosts.extend(patterns); });
                }
                webext::answer(reply, allow);
            }
            Event::Tab { id, what, value } => {
                if what == "focus" { return self.focus_main(); }
                if self.tab(id).is_none_or(|t| t.incognito) { return; }
                match what {
                    "pin" => self.set_pinned(id, value == "true"),
                    "mute" => if self.tab(id).is_some_and(|t| t.muted != (value == "true")) { self.toggle_mute(id); },
                    "load" => if is_web(&value) || webext::is_extension_page(&value) { self.load(id, &value); },
                    "reload" => self.reload(id, value == "true"),
                    "back" => if let Some(tab) = self.tab(id) { tab.eval("history.back()"); },
                    "forward" => if let Some(tab) = self.tab(id) { tab.eval("history.forward()"); },
                    "activate" => self.activate(id),
                    "close" => self.close_tab(id),
                    _ => {}
                }
            }
        }
    }

    fn tabs_may_open(&mut self) {
        if self.restored { return; }
        self.restored = true;
        self.restore_tabs();
        self.relayout();
    }

    fn extensions_changed(&mut self) {
        self.extension_buttons.take();
        self.sync_settings();
        self.mark();
    }

    // ----- installing ---------------------------------------------------------------------

    fn prepare_extension(&self, work: impl FnOnce() -> Result<Package, String> + Send + 'static) {
        let proxy = self.proxy.clone();
        std::thread::spawn(move || { let _ = proxy.send_event(UserEvent::Extension(Event::Prepared(work()))); });
    }

    /// A newer version that was found on its own: never asks, and never gets more than before.
    pub fn update_extension(&mut self, package: Package) {
        let new = &package.extension;
        let Some(old) = extensions::installed().into_iter().find(|e| e.id == new.id) else { return extensions::discard(&package); };
        if old.version == new.version || !asks_nothing_new(&old, new) {
            let waiting = old.version != new.version;
            let _ = extensions::update(|list| if let Some(e) = list.iter_mut().find(|e| e.id == new.id) { e.waiting = waiting; if !waiting { e.package.clone_from(&new.package); } });
            extensions::discard(&package);
            if waiting && !old.waiting { self.toast(&format!("A new version of {} asks for more permissions. See Settings, Extensions.", old.name)); }
            return self.extensions_changed();
        }
        if let Err(error) = self.finish_extension(package) { eprintln!("Patina could not update an extension: {error}"); }
    }

    fn confirm_extension(&mut self, package: Package) {
        let new = &package.extension;
        let known = extensions::installed().into_iter().find(|e| e.id == new.id);
        // An update that asks for nothing new needs no question.
        let same = known.as_ref().is_some_and(|old| asks_nothing_new(old, new));
        let (title, button) = if known.is_some() { (format!("Update “{}”?", new.name), "Update") } else { (format!("Add “{}” to Patina?", new.name), "Add") };
        if !same && !native::confirm(&title, &format!("{}\n\nOnly add extensions you trust.", extensions::explain(&new.permissions, &new.hosts)), button) {
            extensions::discard(&package);
            return self.feedback(false, "Nothing was added.");
        }
        match self.finish_extension(package) {
            Ok(name) => self.feedback(true, &format!("{name} was added. Reload open pages to use it there.")),
            Err(error) => self.feedback(false, &error),
        }
    }

    pub fn finish_extension(&mut self, package: Package) -> Result<String, String> {
        webext::unload(&package.extension.id);
        let extension = extensions::install(package)?;
        if extension.enabled { webext::load(&extension); self.check_extensions_soon(); }
        self.extensions_changed();
        Ok(extension.name)
    }

    // ----- Settings and the toolbar --------------------------------------------------------

    pub fn extension_command(&mut self, name: &str, value: &str) {
        let find = || extensions::installed().into_iter().find(|e| e.id == value);
        match name {
            "webext-store" => if let Some(url) = self.tab(self.active).filter(|t| !t.incognito).map(|t| t.url.clone()) { self.extension_command("webext-link", &url); },
            "webext-link" => {
                let link = value.to_string();
                if let Err(error) = extensions::package_address(&link) { return self.feedback(false, &error); }
                self.feedback(true, "Downloading…");
                self.prepare_extension(move || extensions::prepare_link(&link));
            }
            "webext-pick" => if let Some(path) = native::pick_extension() { self.prepare_extension(move || extensions::prepare_path(&path)); },
            "webext-update" => if let Some(source) = find().map(|e| e.source).filter(|s| !s.is_empty()) { self.feedback(true, "Downloading…"); self.prepare_extension(move || extensions::prepare_link(&source)); },
            "webext-options" => self.open_extension_options(value),
            "webext-toggle" => {
                let Some(mut extension) = find() else { return; };
                extension.enabled = !extension.enabled;
                let _ = extensions::update(|list| if let Some(e) = list.iter_mut().find(|e| e.id == value) { e.enabled = extension.enabled; });
                if extension.enabled { webext::load(&extension); self.check_extensions_soon(); } else { webext::unload(value); }
                self.extensions_changed();
            }
            "webext-pin" => { let _ = extensions::update(|list| if let Some(e) = list.iter_mut().find(|e| e.id == value) { e.hidden = !e.hidden; }); self.extensions_changed(); }
            "webext-remove" => {
                webext::forget(value);
                match extensions::remove(value) { Ok(()) => self.feedback(true, "Extension removed."), Err(error) => self.feedback(false, &error) }
                self.extensions_changed();
            }
            _ => {}
        }
    }

    fn open_extension_options(&mut self, id: &str) {
        match webext::options_page(id) { Some(url) => { self.open_tab(&url, false); } None => self.toast("This extension has no options.") }
    }

    /// `id|x|y|width|height` of the button.
    pub fn extension_clicked(&mut self, value: &str) {
        let mut parts = value.split('|');
        let id = parts.next().unwrap_or("");
        let mut number = || parts.next().and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
        let rect = (number(), number(), number(), number());
        self.sync_extensions();
        if let Some(chrome) = &self.chrome { webext::click(id, chrome, rect); }
    }

    pub fn extension_context(&mut self, id: &str) {
        let Some(extension) = extensions::installed().into_iter().find(|e| e.id == id) else { return; };
        let item = |id: &str, label: &str, enabled| MenuItem::Action { id: id.into(), label: label.into(), checked: false, enabled };
        let items = [item("", &extension.name, false), MenuItem::Separator, item("webext-options", "Options", webext::options_page(id).is_some()), item("webext-pin", "Hide from toolbar", true), item("webext-toggle", "Turn off", true), item("manage", "Manage extensions…", true)];
        match native::popup_menu(&items).as_deref() {
            Some("manage") => { self.open_internal("patina://settings/integrations"); }
            Some(command) => self.extension_command(command, id),
            None => {}
        }
    }

    /// The page of an extension in a store that can be added.
    pub fn store_page(&self) -> bool {
        let Some(tab) = self.tab(self.active).filter(|t| !t.incognito && webext::available()) else { return false; };
        if !["https://chromewebstore.google.com/", "https://addons.mozilla.org/"].iter().any(|store| tab.url.starts_with(store)) { return false; }
        let Ok(page) = extensions::package_address(&tab.url) else { return false; };
        !extensions::installed().iter().any(|e| page.1.as_ref() == Some(&e.id) || extensions::package_address(&e.source).is_ok_and(|known| known == page))
    }

    /// Buttons for the toolbar. Asking WebKit for them is slow, so they are kept until one of
    /// them, the tab or its address changes.
    pub fn extension_buttons(&self) -> Value {
        if !webext::is_active() { return json!([]); }
        let page = self.tab(self.active).map(|t| (t.id, t.url.clone())).unwrap_or_default();
        let mut kept = self.extension_buttons.borrow_mut();
        if let Some((for_page, buttons)) = &*kept { if *for_page == page { return buttons.clone(); } }
        let private = self.tab(self.active).is_some_and(|t| t.incognito);
        let buttons: Value = extensions::installed().into_iter().filter(|e| e.enabled && !e.hidden && !private).filter_map(|e| {
            let (label, icon, badge, enabled) = webext::button(&e.id)?;
            Some(json!({ "id": e.id, "label": if label.is_empty() { e.name } else { label }, "icon": icon, "badge": badge.chars().take(5).collect::<String>(), "enabled": enabled }))
        }).collect();
        *kept = Some((page, buttons.clone()));
        buttons
    }
}
