//! Messages from web views. Who sent a message decides what it may do:
//! the toolbar, menu and overlay are ours; a built-in page is recognised by the address of the
//! frame that sent the message; everything else is a website and may only report harmless facts.
use crate::{
    browser::{decode, encode, valid_color, Browser, OverlayMode, ACTIONS, CHROME, DIVIDER, MENU, OVERLAY, POPUP_CHROME},
    layout, native,
    native::MenuItem,
    omnibox, profiles,
    settings::{self, Permission, Settings, SitePerms},
    view::{self, host_of, internal_page, is_web, script_json, UserEvent, NEWTAB},
};
use serde_json::Value;
use std::path::PathBuf;

impl Browser {
    pub fn handle_ipc(&mut self, view_id: u64, origin: &str, message: &str) {
        #[cfg(debug_assertions)]
        if std::env::var_os("PATINA_DRIVER_LOG").is_some() { eprintln!("ipc {view_id} <{origin}> {}", message.chars().take(160).collect::<String>()); }
        match view_id {
            CHROME => self.toolbar_message(message),
            MENU => self.menu_message(message),
            OVERLAY => self.overlay_message(message),
            DIVIDER => self.divider_message(message),
            id if id > POPUP_CHROME => self.popout_message(id - POPUP_CHROME, message),
            id => match internal_page(origin) {
                Some(page) => { let page = page.to_string(); self.builtin_message(id, &page, message); }
                None => self.website_message(id, message),
            },
        }
    }

    // ----- websites -----------------------------------------------------------------------

    fn website_message(&mut self, id: u64, message: &str) {
        let (name, value) = message.split_once('|').unwrap_or((message, ""));
        match name {
            "pane" => self.pane_clicked(id),
            "favicon" => self.favicon_message(id, value),
            "find-result" => {
                let mut parts = value.splitn(2, '|').map(|v| v.parse::<u32>().unwrap_or(0));
                let (index, total) = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
                if let Some(popout) = self.popouts.iter().find(|p| p.tab.id == id) { let _ = popout.chrome.evaluate_script(&format!("findResult({index},{total})")); }
                else if id == self.active { if let Some(chrome) = &self.chrome { let _ = chrome.evaluate_script(&format!("patina.findResult({index},{total})")); } }
            }
            "adblock-check" => {
                if !self.settings.adblock_enabled { return; }
                let strict = self.settings.adblock_strict;
                let count = value.split(',').take(200).filter(|h| h.len() <= 253).filter(|h| crate::blocker::is_blocked_host(h) || strict && crate::blocker::is_tracker_host(h)).count() as u32;
                if count > 0 { if let Some(tab) = self.tab_mut(id) { tab.blocked = tab.blocked.saturating_add(count); } self.mark(); }
            }
            "reader-prefs" => {
                // Websites can send this too, so keep only plain, known values, and nothing from private tabs.
                if value.len() > 1000 || self.tab(id).is_none_or(|t| t.incognito) { return; }
                let prefs = serde_json::from_str::<Value>(value).unwrap_or_default();
                let word = |k: &str| prefs.get(k).and_then(Value::as_str).filter(|v| ["sepia", "light", "dark", "black", "serif", "sans", "narrow", "medium", "wide"].contains(v));
                if let (Some(theme), Some(font), Some(width), Some(size)) = (word("theme"), word("font"), word("width"), prefs.get("size").and_then(Value::as_f64)) {
                    self.set_extra("reader", serde_json::json!({ "theme": theme, "font": font, "width": width, "size": size.clamp(14.0, 30.0) }));
                }
            }
            // Outside macOS there is no menu bar, so pages forward shortcuts. Only from the visible page.
            "shortcut" if cfg!(not(target_os = "macos")) && id == self.target() => self.shortcut(value),
            _ => {}
        }
    }

    fn pane_clicked(&mut self, id: u64) {
        self.toolbar_busy = false;
        self.reveal_toolbar(false);
        self.hide_menu();
        self.hide_overlay();
        if self.split.is_some_and(|(a, b)| id == a || id == b) && self.active != id { self.active = id; self.mark(); }
    }

    fn favicon_message(&mut self, id: u64, value: &str) {
        let href = decode(value);
        let valid = if href.starts_with("data:image/") { href.len() < 100_000 } else { href.len() < 2048 && is_web(&href) };
        if let Some(tab) = self.tab_mut(id).filter(|t| valid && t.favicon != href) { tab.favicon = href; self.mark(); }
    }

    // ----- toolbar ------------------------------------------------------------------------

    fn toolbar_message(&mut self, message: &str) {
        let (name, value) = message.split_once('|').unwrap_or((message, ""));
        let id: u64 = value.split('|').next().and_then(|v| v.parse().ok()).unwrap_or(0);
        if self.menu_open && !matches!(name, "menu" | "site-info" | "profile" | "drag-window" | "omni-rect") { self.dismiss_menu(); }
        match name {
            "omni-rect" | "find" => self.toolbar_busy = true,
            "suggest-close" | "find-close" | "navigate" => self.toolbar_busy = false,
            _ => {}
        }
        match name {
            "drag-window" => { if let Some(window) = &self.window { let _ = window.drag_window(); } }
            "zoom-window" => { if let Some(window) = &self.window { window.set_maximized(!window.is_maximized()); } }
            "new" => self.new_tab(),
            "menu" | "site-info" => self.toggle_menu(),
            "back" => self.action("back"),
            "forward" => self.action("forward"),
            "reload" => self.action("reload"),
            "hard-reload" => self.action("hard_reload"),
            "stop" => self.action("stop"),
            "mini-player" => self.action("mini_player"),
            "zoom-in" => self.change_zoom(1),
            "zoom-out" => self.change_zoom(-1),
            "zoom-reset" => self.change_zoom(0),
            "bookmark" => self.bookmark(),
            "extension" => self.extension_clicked(value),
            "extension-store" => self.extension_command("webext-store", ""),
            "extension-menu" => self.extension_context(value),
            "adblock-toggle" => { self.settings.adblock_enabled = !self.settings.adblock_enabled; self.settings.save(); self.refresh_blocking(); self.sync_settings(); }
            "adblock-site-toggle" => self.toggle_site_blocking(),
            "split-toggle" => self.toggle_split(None),
            "settings" => self.action("settings"),
            "downloads" => self.action("downloads"),
            "reopen-closed" => self.reopen_closed(None),
            "new-private" => self.action("private"),
            "tab-search" => self.show_palette(OverlayMode::Palette),
            "switch" => self.activate(id),
            "close" => self.close_tab(id),
            "move" => { let before = value.split_once('|').and_then(|(_, b)| b.parse().ok()).unwrap_or(0); self.move_tab(id, before); }
            "group-drop" => { let group = value.split_once('|').and_then(|(_, g)| g.parse().ok()); self.set_group(id, group.filter(|g| *g != 0)); }
            "group-toggle" => self.toggle_group(id),
            "mute" => self.toggle_mute(id),
            "pin" => { let pinned = self.tab(id).is_some_and(|t| t.pinned); self.set_pinned(id, !pinned); }
            "tab-duplicate" => self.duplicate(id),
            "tab-close-others" => self.tab_command("close_others", id),
            "tab-close-right" => self.tab_command("close_right", id),
            "popout" => self.request_popout(id),
            "tab-context" => self.tab_context(id),
            "group-context" => self.group_context(id),
            "space-context" => self.space_context(),
            "profile" => { self.dismiss_menu(); self.profile_context(); }
            "space-next" => self.action("next_space"),
            "navigate" => {
                self.hide_overlay();
                let (text, tab) = match value.split_once('|') { Some((text, "tab")) => (text, true), Some((text, _)) => (text, false), None => (value, false) };
                self.navigate(self.active, &decode(text), tab);
            }
            "omni-rect" => { let v: Vec<f64> = value.split('|').filter_map(|v| v.parse().ok()).filter(|v: &f64| v.is_finite()).collect(); if let [x, y, w, h] = v[..] { self.overlay.anchor = (x, y, w, h); } }
            "suggest" => self.suggest(&decode(value)),
            "suggest-move" => self.move_suggestion(if value.starts_with('-') { -1 } else { 1 }),
            "suggest-pick" => {
                let (tab, text) = value.split_once('|').unwrap_or((value, ""));
                // The list may have closed while Enter was on its way: use the text itself.
                if self.overlay.mode == OverlayMode::Suggest && !self.overlay.items.is_empty() { let index = self.overlay.selected; self.pick(index, tab == "1"); }
                else { self.navigate(self.active, &decode(text), tab == "1"); }
            }
            "suggest-close" => if self.overlay.mode == OverlayMode::Suggest { self.hide_overlay(); },
            "find" => { let (text, dir) = value.rsplit_once('|').unwrap_or((value, "1")); self.find(&decode(text), if dir == "-1" { -1 } else { 1 }); }
            "find-close" => { self.find("", 1); self.focus_page(); }
            "open" => { let url = decode(value); if is_web(&url) { self.navigate(self.active, &url, false); } }
            "shortcut" => self.shortcut(value),
            "action" => self.action(value),
            _ => {}
        }
        self.mark();
    }

    pub fn find(&mut self, query: &str, direction: i32) { self.find_in(self.target(), query, direction); }

    fn find_in(&mut self, id: u64, query: &str, direction: i32) {
        if !query.is_empty() { self.last_find = query.to_string(); }
        let script = format!("({})({},{direction})", include_str!("find.js").trim().trim_end_matches(';'), script_json(query));
        if let Some(tab) = self.tab(id) { tab.eval(&script); }
    }

    /// Remove the highlights of a page that is no longer being searched.
    pub fn clear_find(&mut self, id: u64) {
        if self.last_find.is_empty() { return; }
        let last = std::mem::take(&mut self.last_find);
        self.find_in(id, "", 1);
        self.last_find = last;
    }

    fn overlay_message(&mut self, message: &str) {
        let Some(rest) = message.strip_prefix("ov|") else { return; };
        let (name, value) = rest.split_once('|').unwrap_or((rest, ""));
        match name {
            "height" => { if let Ok(height) = value.parse::<f64>() { if height.is_finite() && (height - self.overlay.height).abs() > 0.5 { self.overlay.height = height; self.place_views(); } } }
            "query" => self.overlay_query(&decode(value)),
            "pick" => { let mut parts = value.split('|'); let index = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0); self.pick(index, parts.next() == Some("1")); }
            "close" => self.hide_overlay(),
            _ => {}
        }
    }

    fn divider_message(&mut self, message: &str) {
        match message {
            "split-drag-start" => self.split_dragging = self.split.is_some(),
            "split-drag-end" => self.split_dragging = false,
            _ if self.split_dragging => {
                let Some(delta) = message.strip_prefix("split-drag|").and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite()) else { return; };
                let width = layout::parts(&self.layout().page(self.size)).2;
                if width > 0.0 { self.split_ratio = layout::clamp_split(self.split_ratio + delta / width, width); self.place_views(); }
            }
            _ => {}
        }
    }

    fn popout_message(&mut self, id: u64, message: &str) {
        let Some(popout) = self.popouts.iter().find(|p| p.tab.id == id) else { return; };
        match message {
            "drag-window" => { let _ = popout.window.drag_window(); }
            "back" => { if let Some(view) = &popout.tab.view { let _ = view.go_back(); } }
            "forward" => { if let Some(view) = &popout.tab.view { let _ = view.go_forward(); } }
            "reload" => self.reload(id, false),
            "popin" => self.popin(id),
            "focus-page" => { if let Some(view) = &popout.tab.view { let _ = view.focus(); } }
            _ => {
                if let Some(rest) = message.strip_prefix("find|") {
                    let (text, dir) = rest.rsplit_once('|').unwrap_or((rest, "1"));
                    self.find_in(id, &decode(text), if dir == "-1" { -1 } else { 1 });
                } else if let Some(text) = message.strip_prefix("navigate|") {
                    // Built-in pages belong in the main window.
                    if text.trim().to_ascii_lowercase().starts_with("patina:") { self.open_internal(text); self.focus_main(); } else { self.navigate(id, text, false); }
                }
            }
        }
    }

    // ----- commands -----------------------------------------------------------------------

    /// Run a browser command. Used by the menu bar, menus, palette and shortcuts alike.
    pub fn action(&mut self, id: &str) {
        let target = self.target();
        match id {
            "new_tab" => { self.focus_main(); self.new_tab(); }
            "private" | "new_private" => { self.focus_main(); self.open_tab(NEWTAB, true); }
            "close_tab" => self.close_tab(target),
            "reopen" => self.reopen_closed(None),
            "duplicate" => self.duplicate(target),
            "next_tab" | "cycle_tab" => self.step_tab(1),
            "prev_tab" => self.step_tab(-1),
            "palette" | "tab_search" => self.show_palette(OverlayMode::Palette),
            "focus_address" => { self.hide_overlay(); self.focus_address(); }
            "reload" => self.reload(target, false),
            "hard_reload" => self.reload(target, true),
            "stop" => { if let Some(tab) = self.tab_mut(target) { if let Some(view) = &tab.view { native::stop(view); } tab.loading = false; tab.requested = None; } }
            "back" => { if let Some(view) = self.tab(target).and_then(|t| t.view.as_ref()) { let _ = view.go_back(); } }
            "forward" => { if let Some(view) = self.tab(target).and_then(|t| t.view.as_ref()) { let _ = view.go_forward(); } }
            "home" => { let home = self.settings.homepage.clone(); self.navigate(target, &home, false); }
            "find" => if let Some(popout) = self.popouts.iter().find(|p| p.tab.id == target) {
                let _ = popout.chrome.focus();
                let _ = popout.chrome.evaluate_script("beginFind()");
            } else {
                self.hide_overlay();
                self.toolbar_busy = true;
                self.reveal_toolbar(true);
                if let Some(chrome) = &self.chrome { let _ = chrome.focus(); let _ = chrome.evaluate_script("patina.beginFind()"); }
            },
            "find_next" => { let query = self.last_find.clone(); self.find(&query, 1); }
            "find_prev" => { let query = self.last_find.clone(); self.find(&query, -1); }
            "reader" => {
                let prefs = self.settings.home.extra.get("reader").cloned().unwrap_or_else(|| serde_json::json!({}));
                if let Some(tab) = self.tab(target).filter(|t| is_web(&t.url)) { tab.eval(&include_str!("reader.js").replace("__READER_PREFS__", &script_json(&prefs))); }
            }
            "print" => { if let Some(view) = self.tab(target).and_then(|t| t.view.as_ref()) { let _ = view.print(); } }
            "zoom_in" => self.change_zoom(1),
            "zoom_out" => self.change_zoom(-1),
            "zoom_reset" => self.change_zoom(0),
            "fullscreen" => self.toggle_fullscreen(),
            "bookmark" => self.bookmark(),
            "history" | "settings" | "downloads" | "bookmarks" | "shortcuts" | "about" | "extensions" => { self.focus_main(); self.open_internal(&format!("patina://{id}")); }
            "clear_data" => { self.focus_main(); self.open_internal("patina://clear-data"); }
            "inspect" => { if let Some(view) = self.tab(target).and_then(|t| t.view.as_ref()) { view.open_devtools(); } }
            "new_window_focus" => self.focus_main(),
            "pin_tab" => { let pinned = self.tab(target).is_some_and(|t| t.pinned); self.set_pinned(target, !pinned); }
            "mute_tab" => self.toggle_mute(target),
            "sleep_tab" | "sleep_others" => {
                for tab in self.tabs.iter().filter(|t| t.view.is_some() && !t.audible) { self.check_idle(tab.id); }
                self.toast("Other tabs go to sleep. Those with unsaved text or sound stay awake.");
            }
            "group_tab" => self.new_group(target),
            "popout_tab" => if self.popouts.iter().any(|p| p.tab.id == target) { self.popin(target) } else { self.request_popout(target) },
            "new_space" => { if let Some(name) = native::prompt_text("New space", "Name this space. Its tabs are kept apart from the others.", "") { let id = self.add_space(&name, "", false); self.switch_space(id); } }
            "next_space" => {
                let spaces: Vec<u64> = self.settings.spaces.iter().map(|s| s.id).collect();
                let at = spaces.iter().position(|s| *s == self.space).unwrap_or(0);
                if spaces.len() > 1 { self.switch_space(spaces[(at + 1) % spaces.len()]); } else { self.space_context(); }
            }
            "profiles" => self.profile_event("show"),
            "guest" => self.profile_event("guest"),
            "screenshot" => self.capture(false),
            "screenshot_full" => self.capture(true),
            "save_pdf" => {
                let Some(path) = self.save_path("pdf") else { return; };
                let proxy = self.proxy.clone();
                if let Some(view) = self.tab(target).and_then(|t| t.view.as_ref()) { let saved = path.clone(); native::export_pdf(view, path, Box::new(move |ok| { let _ = proxy.send_event(UserEvent::Saved { what: "PDF", path: saved.clone(), ok }); })); }
            }
            "translate" => {
                // Uses Google Translate's free page proxy: the page address is sent to Google.
                let Some(url) = self.tab(target).map(|t| t.url.clone()).filter(|u| is_web(u)) else { return; };
                let language = std::env::var("LANG").ok().and_then(|l| l.split(['_', '.']).next().map(str::to_string)).filter(|l| l.len() == 2).unwrap_or_else(|| "en".into());
                self.navigate(target, &format!("https://translate.google.com/translate?sl=auto&tl={language}&u={}", encode(&url)), true);
            }
            "copy_url" => { if let Some(tab) = self.tab(target).filter(|t| !t.is_blank()) { native::copy_text(&tab.url); self.toast("Address copied"); } }
            "split" => self.toggle_split(None),
            "mini_player" => { if let Some(tab) = self.tab(target) { tab.eval(&format!("({})()", include_str!("pip.js").trim().trim_end_matches(';'))); } }
            "adblock_site" => self.toggle_site_blocking(),
            "restore_previous" => {
                let previous = std::mem::take(&mut self.settings.previous_session);
                if previous.tabs.is_empty() { return self.toast("There is no earlier session to restore"); }
                self.restore(&previous, false);
                self.settings.save();
                match self.in_space().last().map(|t| t.id) { Some(id) => self.activate(id), None => { self.open_tab(NEWTAB, false); } }
            }
            _ => {
                if let Some(n) = id.strip_prefix("tab_").and_then(|n| n.parse::<usize>().ok()) {
                    let ids: Vec<u64> = self.in_space().map(|t| t.id).collect();
                    let index = if n == 9 { ids.len().checked_sub(1) } else { n.checked_sub(1) };
                    if let Some(id) = index.and_then(|i| ids.get(i)) { self.activate(*id); }
                }
            }
        }
        self.mark();
    }

    /// Key names sent by the page script on platforms without a native menu bar.
    fn shortcut(&mut self, key: &str) {
        if ACTIONS.iter().any(|(id, _)| *id == key) { return self.action(key); }
        match key {
            "F11" => self.action("fullscreen"),
            digit if digit.len() == 1 && matches!(digit.as_bytes()[0], b'1'..=b'9') => self.action(&format!("tab_{digit}")),
            other => if let Some(id) = crate::action_for_key(other) { self.action(id) } else { self.action(other) },
        }
    }

    fn step_tab(&mut self, step: i64) {
        // Folded groups are skipped, as their tabs are not visible in the strip.
        let ids: Vec<u64> = self.in_space().filter(|t| t.id == self.active || t.group.is_none_or(|g| !self.groups.iter().any(|x| x.id == g && x.collapsed))).map(|t| t.id).collect();
        let Some(at) = ids.iter().position(|id| *id == self.active) else { return; };
        let next = ids[(at as i64 + step).rem_euclid(ids.len() as i64) as usize];
        if next != self.active { self.activate(next); }
    }

    pub fn toggle_mute(&mut self, id: u64) {
        let Some(tab) = self.tab_mut(id) else { return; };
        tab.muted = !tab.muted;
        if let Some(view) = &tab.view { native::set_muted(view, tab.muted); }
        self.mark();
    }

    fn request_popout(&self, id: u64) { let _ = self.proxy.send_event(UserEvent::Action(format!("popout:{id}"))); }

    fn save_path(&self, extension: &str) -> Option<PathBuf> {
        let tab = self.tab(self.target()).filter(|t| t.view.is_some())?;
        let folder = view::download_dir(&self.settings)?;
        std::fs::create_dir_all(&folder).ok()?;
        let label: String = tab.label().chars().map(|c| if matches!(c, '/' | '\\' | ':') { '-' } else { c }).take(80).collect();
        Some(view::unused_path(&folder, &view::safe_file_name(&format!("{}.{extension}", label.trim()), "")))
    }

    fn capture(&mut self, full: bool) {
        let Some(path) = self.save_path("png") else { return; };
        let (proxy, saved) = (self.proxy.clone(), path.clone());
        if let Some(view) = self.tab(self.target()).and_then(|t| t.view.as_ref()) { native::snapshot(view, path, full, Box::new(move |ok| { let _ = proxy.send_event(UserEvent::Saved { what: "Screenshot", path: saved.clone(), ok }); })); }
    }

    // ----- native context menus -----------------------------------------------------------

    fn tab_command(&mut self, command: &str, id: u64) {
        let Some(space) = self.tab(id).map(|t| t.space) else { return; };
        let index = self.tabs.iter().position(|t| t.id == id).unwrap_or(0);
        // Pinned tabs survive bulk closing.
        let ids: Vec<u64> = match command {
            "close_others" => self.tabs.iter().filter(|t| t.space == space && t.id != id && !t.pinned).map(|t| t.id).collect(),
            _ => self.tabs.iter().skip(index + 1).filter(|t| t.space == space && !t.pinned).map(|t| t.id).collect(),
        };
        if command == "close_others" { self.activate(id); }
        self.close_many(ids);
    }

    fn tab_context(&mut self, id: u64) {
        let Some(tab) = self.tabs.iter().find(|t| t.id == id) else { return; };
        let item = |id: &str, label: &str, enabled: bool| MenuItem::Action { id: id.into(), label: label.into(), checked: false, enabled };
        let mut groups = vec![item("group:new", "New group…", true)];
        let existing: Vec<_> = self.groups.iter().filter(|g| g.space == tab.space).collect();
        if !existing.is_empty() { groups.push(MenuItem::Separator); }
        for g in existing { groups.push(MenuItem::Action { id: format!("group:{}", g.id), label: if g.name.is_empty() { "Unnamed group".into() } else { g.name.clone() }, checked: tab.group == Some(g.id), enabled: true }); }
        if tab.group.is_some() { groups.push(MenuItem::Separator); groups.push(item("group:none", "Remove from group", true)); }
        let spaces: Vec<MenuItem> = self.settings.spaces.iter().map(|s| MenuItem::Action { id: format!("space:{}", s.id), label: s.name.clone(), checked: s.id == tab.space, enabled: true }).collect();
        let (saved, shown) = (!tab.is_blank(), id == self.active);
        let mut items = vec![
            item("new", "New tab to the right", true), MenuItem::Separator,
            item("reload", "Reload", true), item("duplicate", "Duplicate", true), item("copy", "Copy link", saved), MenuItem::Separator,
            item("pin", if tab.pinned { "Unpin" } else { "Pin" }, true), item("mute", if tab.muted { "Unmute" } else { "Mute" }, true),
            item("sleep", "Put to sleep", !shown && tab.view.is_some()),
            MenuItem::Submenu("Group".into(), groups),
        ];
        if spaces.len() > 1 && !tab.incognito { items.push(MenuItem::Submenu("Move to space".into(), spaces)); }
        items.extend([item("split", "Open in split view", !shown), item("popout", "Move to new window", true), MenuItem::Separator,
            item("close", "Close", true), item("close_others", "Close others", true), item("close_right", "Close tabs to the right", true), item("reopen", "Reopen closed tab", !self.closed.is_empty())]);
        let Some(choice) = native::popup_menu(&items) else { return; };
        match choice.as_str() {
            "new" => { let private = self.tab(id).is_some_and(|t| t.incognito); let new = self.add_tab(NEWTAB, private, Some(id)); self.activate(new); }
            "reload" => self.reload(id, false),
            "duplicate" => self.duplicate(id),
            "copy" => { if let Some(tab) = self.tab(id) { native::copy_text(&tab.url); self.toast("Address copied"); } }
            "pin" => { let pinned = self.tab(id).is_some_and(|t| t.pinned); self.set_pinned(id, !pinned); }
            "mute" => self.toggle_mute(id),
            "sleep" => self.check_idle(id),
            "split" => self.toggle_split(Some(id)),
            "popout" => self.request_popout(id),
            "close" => self.close_tab(id),
            "reopen" => self.reopen_closed(None),
            "group:new" => self.new_group(id),
            "group:none" => self.set_group(id, None),
            other => {
                if let Some(group) = other.strip_prefix("group:").and_then(|v| v.parse().ok()) { self.set_group(id, Some(group)); }
                else if let Some(space) = other.strip_prefix("space:").and_then(|v| v.parse().ok()) { self.move_to_space(id, space); }
                else { self.tab_command(other, id); }
            }
        }
    }

    fn move_to_space(&mut self, id: u64, space: u64) {
        let Some(from) = self.tab(id).map(|t| t.space).filter(|s| *s != space) else { return; };
        let jar = |b: &Browser, s: u64| b.space_info(s).and_then(|s| s.store.filter(|_| s.isolated));
        let different_cookies = jar(self, from) != jar(self, space);
        let was_active = self.active == id;
        if let Some(tab) = self.tab_mut(id) {
            tab.space = space;
            tab.group = None;
            // A view cannot change cookie jars; it is rebuilt in the new space when opened.
            if different_cookies { tab.drop_view(); tab.saved_state = None; }
        }
        self.space_active.retain(|_, tab| *tab != id);
        if self.split.is_some_and(|(a, b)| a == id || b == id) { self.split = None; }
        if was_active { self.space = 0; self.switch_space(from); }
        self.place_views();
        self.save_session();
        self.mark();
    }

    fn group_context(&mut self, gid: u64) {
        let Some(group) = self.groups.iter().find(|g| g.id == gid) else { return; };
        let item = |id: &str, label: &str| MenuItem::Action { id: id.into(), label: label.into(), checked: false, enabled: true };
        const COLORS: &[(&str, &str)] = &[("Blue", "#8ab4f8"), ("Pink", "#f0a9ba"), ("Yellow", "#f3d27a"), ("Green", "#a4cc91"), ("Purple", "#c7b6f2"), ("Orange", "#ed9b65"), ("Teal", "#77c6de"), ("Grey", "#b3bac6")];
        let colors = COLORS.iter().map(|(name, hex)| MenuItem::Action { id: (*hex).into(), label: (*name).into(), checked: group.color == *hex, enabled: true }).collect();
        let items = [item("toggle", if group.collapsed { "Expand" } else { "Collapse" }), item("rename", "Rename…"), MenuItem::Submenu("Color".into(), colors), MenuItem::Separator, item("ungroup", "Ungroup"), item("close", "Close group")];
        let Some(choice) = native::popup_menu(&items) else { return; };
        match choice.as_str() {
            "toggle" => self.toggle_group(gid),
            "rename" => {
                let name = self.groups.iter().find(|g| g.id == gid).map(|g| g.name.clone()).unwrap_or_default();
                if let Some(name) = native::prompt_text("Rename group", "", &name) { if let Some(g) = self.groups.iter_mut().find(|g| g.id == gid) { g.name = name.trim().chars().take(40).collect(); } }
            }
            "ungroup" => { let ids: Vec<u64> = self.tabs.iter().filter(|t| t.group == Some(gid)).map(|t| t.id).collect(); for id in ids { self.set_group(id, None); } }
            "close" => { let ids = self.tabs.iter().filter(|t| t.group == Some(gid)).map(|t| t.id).collect(); self.close_many(ids); }
            color if valid_color(color) => { if let Some(g) = self.groups.iter_mut().find(|g| g.id == gid) { g.color = color.into(); } }
            _ => {}
        }
        self.save_session();
        self.mark();
    }

    fn space_context(&mut self) {
        let item = |id: &str, label: &str, enabled: bool| MenuItem::Action { id: id.into(), label: label.into(), checked: false, enabled };
        let mut items: Vec<MenuItem> = self.settings.spaces.iter().map(|s| MenuItem::Action { id: s.id.to_string(), label: if s.isolated { format!("{} (separate sign-ins)", s.name) } else { s.name.clone() }, checked: s.id == self.space, enabled: true }).collect();
        items.extend([MenuItem::Separator, item("new", "New space…", true), item("new-isolated", "New space with separate sign-ins…", true), item("rename", "Rename this space…", true), item("remove", "Delete this space…", self.settings.spaces.len() > 1)]);
        let Some(choice) = native::popup_menu(&items) else { return; };
        match choice.as_str() {
            "new" => self.action("new_space"),
            "new-isolated" => { if let Some(name) = native::prompt_text("New space with separate sign-ins", "Cookies and site data stay inside this space, so you can use another account.", "") { let id = self.add_space(&name, "", true); self.switch_space(id); } }
            "rename" => { let id = self.space; let name = self.space_info(id).map(|s| s.name.clone()).unwrap_or_default(); if let Some(name) = native::prompt_text("Rename space", "", &name) { self.rename_space(id, &name); } }
            "remove" => {
                let id = self.space;
                let Some(space) = self.space_info(id) else { return; };
                let text = if space.isolated { "Its tabs will close and its cookies and site data will be deleted." } else { "Its tabs will close." };
                if native::confirm(&format!("Delete the space “{}”?", space.name), text, "Delete") { self.remove_space(id); }
            }
            other => if let Ok(id) = other.parse() { self.switch_space(id); },
        }
        self.sync_settings();
    }

    /// The menu of the profile button.
    fn profile_context(&mut self) {
        if cfg!(not(target_os = "macos")) { return self.profile_event("show"); }
        let item = |id: &str, label: &str| MenuItem::Action { id: id.into(), label: label.into(), checked: false, enabled: true };
        let mut items: Vec<MenuItem> = self.profiles.profiles.iter().map(|p| MenuItem::Action { id: format!("open:{}", p.id), label: p.name.clone(), checked: profiles::is_active(&p.id), enabled: true }).collect();
        items.push(MenuItem::Separator);
        if !profiles::is_guest() { items.push(item(&format!("edit:{}", profiles::active_id()), "Edit this profile…")); }
        items.extend([item("new", "Add profile…"), item("guest", "Open guest window"), item("show", "Manage profiles…")]);
        match native::popup_menu(&items) {
            Some(id) if id == format!("open:{}", profiles::active_id()) => {}
            Some(id) => self.profile_event(id),
            None => {}
        }
    }

    fn rename_space(&mut self, id: u64, name: &str) {
        let name: String = name.trim().chars().take(40).collect();
        if name.is_empty() { return; }
        if let Some(space) = self.settings.spaces.iter_mut().find(|s| s.id == id) { space.name = name; }
        self.settings.save();
        self.mark();
    }

    // ----- dropdown menu ------------------------------------------------------------------

    fn menu_message(&mut self, message: &str) {
        if let Some(rest) = message.strip_prefix("site-perm|") {
            let Some((kind, value)) = rest.split_once('|') else { return; };
            let Some(host) = self.tab(self.active).and_then(|t| host_of(&t.url)) else { return; };
            let mut perms = self.settings.site_permissions.get(&host).cloned().unwrap_or_default();
            let choice = parse_permission(Some(value));
            match kind { "camera" => perms.camera = choice, "microphone" => perms.microphone = choice, "location" => perms.location = choice, "notifications" => perms.notifications = choice, _ => return }
            self.set_permissions(host, perms);
            self.push_menu();
            return;
        }
        let Some(action) = message.strip_prefix("menu|") else { return; };
        // These keep the menu open.
        match action {
            "zoom_in" => return self.change_zoom(1),
            "zoom_out" => return self.change_zoom(-1),
            "zoom_reset" => return self.change_zoom(0),
            _ => {}
        }
        self.hide_menu();
        if let Some(page) = action.strip_prefix("page:") { self.open_internal(&format!("patina://{page}")); }
        else if let Some(url) = action.strip_prefix("open:").map(decode) { if is_web(&url) { self.open_tab(&url, false); } }
        else if let Some(what) = action.strip_prefix("profile:") { self.profile_event(what); }
        else if let Some(id) = action.strip_prefix("space:").and_then(|v| v.parse().ok()) { self.switch_space(id); }
        else {
            match action {
                "close" => {}
                "devtools" => self.action("inspect"),
                "zoom_full" => self.action("fullscreen"),
                other => self.action(other),
            }
        }
        self.mark();
    }

    fn set_permissions(&mut self, host: String, perms: SitePerms) {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        if [perms.camera, perms.microphone, perms.location].iter().all(|p| *p == Permission::Ask) && perms.notifications == SitePerms::default().notifications { self.settings.site_permissions.remove(&host); }
        else { self.settings.site_permissions.insert(host, perms); }
        self.settings.save();
        self.refresh_view_config();
        self.sync_settings();
    }

    // ----- built-in pages -----------------------------------------------------------------

    fn builtin_message(&mut self, id: u64, page: &str, message: &str) {
        let (name, value) = message.split_once('|').unwrap_or((message, ""));
        match name {
            "pane" => return self.pane_clicked(id),
            "find-result" => return self.website_message(id, message),
            "page" => { self.open_internal(&format!("patina://{value}")); return; }
            "shortcut" => return if cfg!(not(target_os = "macos")) { self.shortcut(value) },
            _ => {}
        }
        match page {
            "newtab" => self.newtab_message(id, name, value),
            "settings" => self.settings_message(id, name, value),
            "history" => match name {
                "open" => self.open_from_library(id, value),
                "history-del" => { let urls: Vec<String> = value.split(',').map(decode).collect(); self.settings.history.retain(|h| !urls.contains(&h.url)); self.settings.touch_history(); }
                "history-del-many" => {
                    if let Ok(list) = serde_json::from_str::<Vec<(String, u64)>>(value) { let gone: std::collections::HashSet<(String, u64)> = list.into_iter().collect(); self.settings.history.retain(|h| !gone.contains(&(h.url.clone(), h.ts))); self.settings.touch_history(); }
                }
                "history-clear" => self.clear_history(),
                _ => {}
            },
            "downloads" => self.downloads_message(id, name, value),
            "bookmarks" => self.bookmarks_message(id, name, value),
            "clear-data" if name == "cd-run" => self.clear_data(id, value),
            "error" if name == "error-retry" => { if let Some(url) = self.tab(id).filter(|t| t.error.is_some()).map(|t| t.url.clone()) { self.load(id, &url); } }
            _ => {}
        }
        self.mark();
    }

    fn open_from_library(&mut self, id: u64, value: &str) {
        let (url, tab) = match value.split_once('|') { Some((url, "tab")) => (decode(url), true), Some((url, _)) => (decode(url), false), None => (decode(value), false) };
        if is_web(&url) || url.starts_with("file://") { if tab { self.open_tab(&url, false); } else { self.load(id, &url); self.save_session(); } }
    }

    fn clear_history(&mut self) {
        self.settings.history.clear();
        self.settings.search_redirects.clear();
        self.settings.touch_history();
        self.closed.clear();
        // Written at once, so that no older copy on disk keeps what was just deleted.
        if self.settings.save_checked().is_err() { self.toast("The history could not be removed from disk"); }
        settings::purge_backups();
        self.refresh_home();
    }

    fn downloads_message(&mut self, id: u64, name: &str, value: &str) {
        let target = decode(value);
        let known = |b: &Browser| b.settings.downloads.iter().any(|d| d.path == target);
        match name {
            "dl-open" if known(self) => native::open_download(&target),
            "dl-reveal" if known(self) => native::reveal_download(&target),
            "dl-del" => self.settings.downloads.retain(|d| d.path != target || d.status == "Downloading"),
            "dl-trash" if known(self) => {
                let finished = self.settings.downloads.iter().any(|d| d.path == target && d.status != "Downloading");
                if finished && native::trash_file(&target) { self.settings.downloads.retain(|d| d.path != target); } else { self.toast("The file could not be deleted"); }
            }
            "dl-cancel" => {
                if let Ok(live) = value.parse::<u64>() {
                    if let Some(item) = self.settings.downloads.iter_mut().find(|d| d.live == Some(live)) {
                        item.status = "Cancelled".into();
                        native::cancel_download(live);
                    }
                }
            }
            "dl-retry" => { if is_web(&target) && self.settings.downloads.iter().any(|d| d.url == target) { self.settings.downloads.retain(|d| d.url != target || !matches!(d.status.as_str(), "Failed" | "Interrupted" | "Cancelled")); if let Some(view) = self.tab(id).and_then(|t| t.view.as_ref()) { let _ = view.load_url(&target); } } }
            "dl-clear" => self.settings.downloads.retain(|d| d.status == "Downloading"),
            "dl-clear-done" => self.settings.downloads.retain(|d| d.status != "Complete"),
            _ => return,
        }
        self.settings.save();
        self.push_downloads();
    }

    fn bookmarks_message(&mut self, id: u64, name: &str, value: &str) {
        let field = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).unwrap_or("").trim().to_string();
        match name {
            "open" => return self.open_from_library(id, value),
            "bm-del" => { let url = decode(value); self.settings.bookmarks.retain(|b| b.url != url); }
            "bm-edit" => {
                let Ok(edit) = serde_json::from_str::<Value>(value) else { return; };
                let (old, title, url, folder) = (field(&edit, "old_url"), field(&edit, "title"), field(&edit, "url"), field(&edit, "folder"));
                if !(is_web(&url) || url.starts_with("file://")) { return self.toast("Enter a web address starting with https://"); }
                if let Some(b) = self.settings.bookmarks.iter_mut().find(|b| b.url == old) { b.title = title.chars().take(300).collect(); b.url = url; b.folder = folder.chars().take(80).collect(); }
            }
            "bm-import" => {
                let Ok(list) = serde_json::from_str::<Vec<Value>>(value) else { return; };
                let mut known: std::collections::HashSet<String> = self.settings.bookmarks.iter().map(|b| b.url.clone()).collect();
                let before = self.settings.bookmarks.len();
                for item in list.iter().take(20_000) {
                    let url = field(item, "url");
                    if url.len() <= 4096 && is_web(&url) && known.insert(url.clone()) {
                        self.settings.bookmarks.push(settings::Bookmark { title: field(item, "title").chars().take(300).collect(), url, folder: field(item, "folder").chars().take(80).collect() });
                    }
                }
                let added = self.settings.bookmarks.len() - before;
                self.toast(&format!("{added} bookmark{} imported", if added == 1 { "" } else { "s" }));
            }
            "save-file" => { if let Some((name, text)) = value.split_once('|') { self.save_text(&decode(name), &decode(text)); } return; }
            _ => return,
        }
        self.settings.save();
        self.refresh_home();
        let list = script_json(&self.settings.bookmarks);
        self.eval_page("bookmarks", &format!("window.bookmarksUpdate&&bookmarksUpdate({list})"));
        self.sync_settings();
    }

    fn save_text(&mut self, name: &str, text: &str) {
        let Some(folder) = view::download_dir(&self.settings) else { return; };
        let path = view::unused_path(&folder, &view::safe_file_name(name, ""));
        let ok = std::fs::create_dir_all(&folder).and_then(|_| std::fs::write(&path, text)).is_ok();
        let _ = self.proxy.send_event(UserEvent::Saved { what: "File", path, ok });
    }

    fn clear_data(&mut self, id: u64, raw: &str) {
        let choice: Value = serde_json::from_str(raw).unwrap_or_default();
        let on = |key: &str| choice.get(key).and_then(Value::as_bool).unwrap_or(false);
        let mut done: Vec<&str> = Vec::new();
        if on("history") { self.clear_history(); done.push("history"); }
        if on("downloads") { self.settings.downloads.retain(|d| d.status == "Downloading"); done.push("download list"); }
        if on("bookmarks") { self.settings.bookmarks.clear(); self.refresh_home(); done.push("bookmarks"); }
        if on("site") { done.push("cookies and site data"); }
        self.settings.save();
        self.sync_settings();
        let text = if done.is_empty() { "Nothing selected.".to_string() } else { format!("Deleted: {}.", done.join(", ")) };
        let (proxy, message) = (self.proxy.clone(), text.clone());
        let finish = move || { let _ = proxy.send_event(UserEvent::SiteDataCleared { tab_id: id, text: message.clone() }); };
        if !on("site") { return finish(); }
        // Private tabs have a jar of their own, reachable only through an open one.
        if let Some(view) = self.all_tabs().filter(|t| t.incognito).find_map(|t| t.view.as_ref()) { let _ = view.clear_all_browsing_data(); }
        let stores: Vec<[u8; 16]> = self.settings.spaces.iter().filter(|s| s.isolated).filter_map(|s| s.store).collect();
        if !native::clear_site_data(&stores, finish.clone()) {
            if let Some(view) = self.all_tabs().filter(|t| !t.incognito).find_map(|t| t.view.as_ref()) { let _ = view.clear_all_browsing_data(); }
            finish();
        }
    }

    fn set_extra(&mut self, key: &str, value: Value) {
        if !self.settings.home.extra.is_object() { self.settings.home.extra = serde_json::json!({}); }
        if let Some(extra) = self.settings.home.extra.as_object_mut() { extra.insert(key.into(), value); }
        self.settings.save();
    }

    // ----- new tab page -------------------------------------------------------------------

    fn newtab_message(&mut self, id: u64, name: &str, value: &str) {
        match name {
            "go" | "search-overlay" => { let text = decode(value); self.navigate(id, &text, false); }
            "open" => self.open_from_library(id, value),
            "engine" => self.set_engine(value),
            "focus-address" => self.focus_address(),
            "top-site-del" => { let host = decode(value); self.settings.history.retain(|h| host_of(&h.url).as_deref() != Some(host.as_str())); self.settings.touch_history(); self.refresh_home(); }
            "home-settings" => self.save_home(id, value),
            "theme-use" => self.use_theme(value),
            _ => {}
        }
    }

    fn set_engine(&mut self, engine: &str) {
        let Some(template) = crate::search_engine_template(engine).map(str::to_string).or_else(|| self.settings.search_engines.iter().find(|e| e.keyword == engine).map(|e| e.template.clone())) else { return; };
        self.settings.search_engine = engine.into();
        self.settings.search_template = template;
        self.settings.save();
        self.refresh_home();
        self.sync_settings();
    }

    /// Merge changed appearance fields and accept them only if the whole result is valid.
    fn merge_home(&mut self, source: Option<&Value>, extra: impl FnOnce(&mut serde_json::Map<String, Value>)) -> bool {
        let mut merged = serde_json::to_value(&self.settings.home).unwrap_or_default();
        if let (Some(into), Some(from)) = (merged.as_object_mut(), source.and_then(Value::as_object)) { for (key, value) in from { if key != "extra" { into.insert(key.clone(), value.clone()); } } }
        let Ok(mut home) = serde_json::from_value::<settings::HomeSettings>(merged) else { return false; };
        if home.crosshair.is_empty() { home.crosshair = "off".into(); }
        if !home.extra.is_object() { home.extra = serde_json::json!({}); }
        if let Some(map) = home.extra.as_object_mut() { extra(map); }
        let small = serde_json::to_vec(&home.extra).is_ok_and(|v| v.len() <= 100_000);
        if !small || !crate::valid_home(&home) { return false; }
        self.settings.home = home;
        true
    }

    fn save_home(&mut self, id: u64, raw: &str) {
        let Ok(payload) = serde_json::from_str::<Value>(raw) else { return; };
        let icon = self.settings.home.app_icon.clone();
        let extra = payload.get("extra").and_then(Value::as_object).cloned();
        let saved = self.merge_home(Some(payload.get("home").unwrap_or(&payload)), |map| if let Some(extra) = extra {
            // Reader preferences are owned by the reader; an open New Tab may hold old ones.
            for (key, value) in extra { if key != "reader" { map.insert(key, value); } }
        });
        if !saved {
            if let Some(tab) = self.tab(id) { tab.eval("window.__patinaNotify&&window.__patinaNotify('A New Tab setting could not be saved. Reopen Customize and try again.')"); }
            return;
        }
        if let Some(engine) = payload.get("search_engine").and_then(Value::as_str) { if engine != self.settings.search_engine { if let Some(template) = crate::search_engine_template(engine) { self.settings.search_engine = engine.into(); self.settings.search_template = template.into(); } } }
        if let Some(list) = payload.get("bookmarks").and_then(Value::as_array) {
            // The page edits titles and order but does not know about folders: keep them.
            let folders: std::collections::HashMap<String, String> = self.settings.bookmarks.iter().map(|b| (b.url.clone(), b.folder.clone())).collect();
            self.settings.bookmarks = list.iter().filter_map(|item| {
                let (title, url) = (item.get("title")?.as_str()?.trim(), item.get("url")?.as_str()?);
                if title.len() > 1000 || !(is_web(url) || url.starts_with("file://")) { return None; }
                Some(settings::Bookmark { title: title.into(), url: url.into(), folder: folders.get(url).cloned().unwrap_or_default() })
            }).collect();
        }
        self.settings.theme = crate::theme_from(&self.settings.home.theme);
        self.settings.save();
        if icon != self.settings.home.app_icon { self.apply_icon(); }
        self.refresh_appearance();
    }

    fn apply_icon(&self) {
        if let Some(window) = &self.window { window.set_window_icon(Some(crate::icons::window_icon(&self.settings.home.app_icon))); }
        native::set_app_icon(&self.settings.home.app_icon);
    }

    // ----- settings page ------------------------------------------------------------------

    /// Shown in Settings, or in the toolbar when another page is in front.
    pub fn feedback(&self, ok: bool, text: &str) {
        if self.tab(self.active).is_none_or(|t| !t.url.starts_with("patina://")) { self.toast(text); }
        self.eval_page("settings", &format!("window.setSettingsSaveResult&&setSettingsSaveResult({ok},{})", script_json(text)));
    }

    fn settings_message(&mut self, id: u64, name: &str, value: &str) {
        match name {
            "open" => self.open_from_library(id, value),
            "settings" => self.apply_settings(value),
            "home-patch" => {
                let Ok(payload) = serde_json::from_str::<Value>(value) else { return; };
                let chrome = payload.get("chrome").filter(|c| c.is_object()).cloned();
                if self.merge_home(payload.get("home"), |map| if let Some(chrome) = chrome { map.insert("chrome".into(), chrome); }) { self.settings.save(); self.refresh_appearance(); } else { self.feedback(false, "That value isn't allowed."); }
            }
            // While a shortcut is being recorded, the menu bar must not act on it first.
            "kb-recording" => if value == "1" { native::set_menu_keys(&self.settings.keybinds, false); } else { self.push_keymap(); },
            "keybinds" => self.save_keybinds(value),
            "pref" => { if let Some((key, value)) = value.split_once('|') { self.set_pref(key, value); } }
            "engine" => self.set_engine(value),
            "engine-add" => {
                let Ok(v) = serde_json::from_str::<Value>(value) else { return; };
                let get = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("");
                match settings::SearchEngine::new(get("name"), get("keyword"), get("template")) {
                    Ok(engine) => { self.settings.search_engines.retain(|e| e.keyword != engine.keyword); self.settings.search_engines.push(engine); self.settings.save(); self.sync_settings(); self.feedback(true, "Search engine added."); }
                    Err(error) => self.feedback(false, &error),
                }
            }
            "engine-remove" => { let keyword = decode(value); self.settings.search_engines.retain(|e| e.keyword != keyword); if self.settings.search_engine == keyword { self.set_engine("duckduckgo"); } self.settings.save(); self.sync_settings(); }
            "never-sleep" => { if let Ok(list) = serde_json::from_str::<Vec<String>>(value) { self.settings.never_sleep = crate::normalize_site_list(&list); self.settings.save(); } }
            "space-add" => { let Ok(v) = serde_json::from_str::<Value>(value) else { return; }; self.add_space(v.get("name").and_then(Value::as_str).unwrap_or(""), v.get("color").and_then(Value::as_str).unwrap_or(""), v.get("isolated").and_then(Value::as_bool).unwrap_or(false)); self.sync_settings(); }
            "space-remove" => { if let Ok(space) = value.parse() { self.remove_space(space); self.sync_settings(); } }
            "space-rename" => { if let Some((space, name)) = value.split_once('|') { if let Ok(space) = space.parse() { self.rename_space(space, &decode(name)); self.sync_settings(); } } }
            "zoom-remove" => { self.settings.site_zoom.remove(&decode(value)); self.settings.save(); self.refresh_zoom(); self.sync_settings(); }
            "download-dir" => {
                self.settings.download_dir = if value == "pick" { match native::pick_folder() { Some(path) => Some(path), None => return } } else { None };
                self.settings.save(); self.refresh_view_config(); self.sync_settings();
            }
            "profile" => self.profile_event(value),
            "restore-previous" => self.action("restore_previous"),
            "app-icon" => { if crate::icons::STYLES.contains(&value) { self.settings.home.app_icon = value.into(); self.settings.save(); self.apply_icon(); self.eval_page("settings", &format!("window.selectIconVisual&&selectIconVisual('{value}')")); self.refresh_home(); } }
            "permission-save" => {
                let Ok(v) = serde_json::from_str::<Value>(value) else { return; };
                let host = v.get("host").and_then(Value::as_str).unwrap_or("").trim().to_string();
                let Some(host) = crate::normalize_site_list(std::slice::from_ref(&host)).pop() else { return self.feedback(false, "Enter a website host such as example.com."); };
                let get = |k: &str| parse_permission(v.get(k).and_then(Value::as_str));
                self.set_permissions(host, SitePerms { camera: get("camera"), microphone: get("microphone"), location: get("location"), notifications: get("notifications") });
                self.feedback(true, "Site rule saved.");
            }
            "permission-remove" => { self.settings.site_permissions.remove(&decode(value)); self.settings.save(); self.refresh_view_config(); self.sync_settings(); }
            "library" => match value {
                "clear-history" => { self.clear_history(); self.sync_settings(); }
                "clear-downloads" => { self.settings.downloads.retain(|d| d.status == "Downloading"); self.settings.save(); self.push_downloads(); }
                "clear-completed-downloads" => { self.settings.downloads.retain(|d| d.status != "Complete"); self.settings.save(); self.push_downloads(); }
                other => if let Some(index) = other.strip_prefix("remove-bookmark|").and_then(|v| v.parse::<usize>().ok()).filter(|i| *i < self.settings.bookmarks.len()) { self.settings.bookmarks.remove(index); self.settings.save(); self.refresh_home(); self.sync_settings(); }
            },
            "download-open" | "download-reveal" | "download-remove" | "download-delete" | "download-retry" => {
                let Some(item) = value.parse::<usize>().ok().and_then(|i| self.settings.downloads.get(i)).cloned() else { return; };
                match name {
                    "download-open" => native::open_download(&item.path),
                    "download-reveal" => native::reveal_download(&item.path),
                    "download-remove" => self.downloads_message(id, "dl-del", &encode(&item.path)),
                    "download-delete" => self.downloads_message(id, "dl-trash", &encode(&item.path)),
                    _ => self.downloads_message(id, "dl-retry", &encode(&item.url)),
                }
            }
            "backup-export" => {
                let text = self.settings.export_backup();
                self.save_text(&format!("patina-backup-{}.json", settings::now_secs()), &text);
                self.feedback(true, "Backup saved to your downloads folder.");
            }
            "backup-import" => self.import_backup(value),
            "filters-save" => {
                let text: String = serde_json::from_str(value).unwrap_or_default();
                if text.len() > 500_000 { return self.feedback(false, "These are too many filters."); }
                self.settings.adblock_custom = text;
                self.settings.save();
                let bad: Vec<String> = self.load_own_filters(false).iter().take(8).map(usize::to_string).collect();
                self.refresh_blocking();
                if bad.is_empty() { self.feedback(true, "Filters saved. They apply when a page loads again."); }
                else { self.feedback(false, &format!("Saved, but Patina cannot use line {}.", bad.join(", "))); }
            }
            name if name.starts_with("theme-") => self.theme_command(name, value),
            name if name.starts_with("webext-") => self.extension_command(name, value),
            "extension-add" | "extension-toggle" | "extension-remove" => self.extension_message(name, value),
            _ => {}
        }
    }

    fn set_pref(&mut self, key: &str, value: &str) {
        let on = matches!(value, "1" | "true");
        match key {
            "search_opens_new_tab" => self.settings.search_opens_new_tab = on,
            "search_suggestions" => self.settings.search_suggestions = on,
            "record_history" => self.settings.record_history = on,
            "https_first" => self.settings.https_first = on,
            "tab_sleep" => self.settings.tab_sleep = on,
            "sleep_minutes" => { if let Ok(minutes) = value.parse::<u64>() { self.settings.perf.suspend_after_secs = minutes.clamp(1, 24 * 60) * 60; } }
            "suggestion_count" => { if let Ok(n) = value.parse::<u8>() { self.settings.suggestion_count = n.clamp(3, 12); } }
            "bookmarks_bar" => { self.settings.bookmarks_bar = on; self.relayout(); }
            "startup" => self.settings.startup = startup_from(value),
            "new_tab_opens_search" => self.settings.new_tab_opens_search = on,
            "extension_updates" => self.settings.extension_updates = on,
            _ => return,
        }
        self.settings.save();
    }

    fn apply_settings(&mut self, raw: &str) {
        let Ok(form) = serde_json::from_str::<Value>(raw) else { return self.feedback(false, "Settings could not be read. Please check the values and try again."); };
        let text = |k: &str| form.get(k).and_then(Value::as_str).map(str::trim);
        let flag = |k: &str| form.get(k).and_then(Value::as_bool);
        if let Some(home) = text("homepage") {
            // Accept "example.com" as well as a full address.
            let home = match omnibox::classify(home) { omnibox::Resolved::Url(url) if is_web(&url) => url, _ => return self.feedback(false, "Enter a web address for the homepage, such as https://example.com.") };
            self.settings.homepage = home;
        }
        if let Some(template) = text("search_template").filter(|t| *t != self.settings.search_template) {
            if !settings::valid_search_template(template) { return self.feedback(false, "The search address must start with http(s) and contain {} where the search goes."); }
            self.settings.search_template = template.into();
            let known = ["duckduckgo", "google", "bing", "yahoo", "brave", "ecosia"].iter().find(|e| crate::search_engine_template(e) == Some(template));
            self.settings.search_engine = match known {
                Some(engine) => engine.to_string(),
                None => self.settings.search_engines.iter().find(|e| e.template == template).map_or("custom".into(), |e| e.keyword.clone()),
            };
        }
        let s = &mut self.settings;
        if let Some(theme) = text("theme").filter(|t| crate::is_builtin_theme(t) || s.custom_themes.iter().any(|own| own.id == **t)) { s.theme = crate::theme_from(theme); s.home.theme = theme.into(); }
        if let Some(startup) = text("startup") { s.startup = startup_from(startup); }
        if let Some(v) = flag("desktop_mode") { s.desktop_mode = v; }
        if let Some(v) = flag("minimal_chrome") { s.minimal_chrome = v; }
        if let Some(v) = flag("new_tab_opens_search") { s.new_tab_opens_search = v; }
        if let Some(v) = form.get("zoom").and_then(Value::as_f64) { s.zoom = v.clamp(0.5, 2.5); }
        if let Some(v) = text("discord_app_id") { s.discord_app_id = v.chars().filter(char::is_ascii_digit).take(32).collect(); }
        if let Some(v) = flag("rich_presence_enabled") { s.rich_presence_enabled = v; }
        let before = (s.adblock_enabled, s.adblock_cosmetic, s.adblock_youtube, s.adblock_strict, s.adblock_allowlist.clone());
        if let Some(v) = flag("adblock_enabled") { s.adblock_enabled = v; }
        if let Some(v) = flag("adblock_cosmetic") { s.adblock_cosmetic = v; }
        if let Some(v) = flag("adblock_youtube") { s.adblock_youtube = v; }
        if let Some(v) = flag("adblock_strict") { s.adblock_strict = v; }
        if let Some(list) = form.get("adblock_allowlist").and_then(Value::as_array) { s.adblock_allowlist = crate::normalize_site_list(&list.iter().filter_map(|v| v.as_str().map(str::to_string)).collect::<Vec<_>>()); }
        let after = (s.adblock_enabled, s.adblock_cosmetic, s.adblock_youtube, s.adblock_strict, s.adblock_allowlist.clone());
        if let Err(error) = self.settings.save_checked() { return self.feedback(false, &format!("Settings could not be saved: {error}")); }
        if before != after { self.refresh_blocking(); }
        self.update_presence();
        self.refresh_zoom();
        self.refresh_appearance();
        self.feedback(true, "Saved.");
    }

    fn save_keybinds(&mut self, raw: &str) {
        let Ok(value) = serde_json::from_str::<Value>(raw) else { return self.feedback(false, "Could not read the shortcuts."); };
        self.settings.keybinds = value.get("map").and_then(Value::as_object).into_iter().flatten().take(100).filter_map(|(action, combo)| {
            let combo = combo.as_str()?;
            let action_ok = !action.is_empty() && action.len() <= 40 && action.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
            (action_ok && combo.len() <= 40 && combo.chars().all(|c| !c.is_control() && !matches!(c, '<' | '>'))).then(|| (action.clone(), combo.to_string()))
        }).collect();
        self.settings.keybinds_enabled = value.get("enabled").and_then(Value::as_bool).unwrap_or(true);
        self.settings.save();
        self.push_keymap();
    }

    fn import_backup(&mut self, raw: &str) {
        let Some(text) = serde_json::from_str::<String>(raw).ok().filter(|t| t.len() <= 60_000_000) else { return self.feedback(false, "Could not read this backup file."); };
        match Settings::import_backup(&text) {
            Ok(mut imported) => {
                imported.session = std::mem::take(&mut self.settings.session);
                imported.previous_session = std::mem::take(&mut self.settings.previous_session);
                // Open tabs belong to spaces: keep any the backup does not know.
                for space in &self.settings.spaces { if !imported.spaces.iter().any(|s| s.id == space.id) { imported.spaces.push(space.clone()); } }
                self.settings = imported;
                self.settings.clean_exit = false;
                self.settings.touch_history();
                if let Err(error) = self.settings.save_checked() { return self.feedback(false, &format!("Could not save the imported settings: {error}")); }
                self.apply_icon();
                self.update_presence();
                self.refresh_blocking();
                self.refresh_zoom();
                self.refresh_appearance();
                self.push_keymap();
                self.sync_settings();
                self.feedback(true, "Backup imported.");
            }
            Err(error) => self.feedback(false, &error),
        }
    }

    fn extension_message(&mut self, name: &str, value: &str) {
        let Some(folder) = crate::patina_config_dir().map(|p| p.join("extensions")) else { return; };
        let valid = |name: &str| !name.is_empty() && name.len() <= 80 && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
        let result = match name {
            "extension-add" => {
                let Ok(v) = serde_json::from_str::<Value>(value) else { return; };
                // "My script (1).js" is a fine file to pick: turn it into a safe name.
                let file: String = v.get("name").and_then(Value::as_str).unwrap_or("").trim().trim_end_matches(".js").chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '_' | '-') { c } else { '-' }).take(80).collect();
                let code = v.get("code").and_then(Value::as_str).unwrap_or("");
                if !valid(&file) || code.trim().is_empty() { return self.feedback(false, "Choose a non-empty JavaScript file."); }
                std::fs::create_dir_all(&folder).and_then(|_| std::fs::write(folder.join(format!("{file}.js")), code)).map(|_| {
                    let script = crate::extensions::UserScript::parse(code.to_string());
                    for tab in self.all_tabs().filter(|t| is_web(&t.url) && script.runs_on(&t.url)) { tab.eval(&script.wrapped()); }
                    "Script added. It is running in open pages."
                })
            }
            _ if !valid(value) => return,
            "extension-toggle" => { let (js, off) = (folder.join(format!("{value}.js")), folder.join(format!("{value}.disabled"))); if js.exists() { std::fs::rename(js, off) } else { std::fs::rename(off, js) }.map(|_| "Saved. Reload open pages to apply it.") }
            _ => { let _ = std::fs::remove_file(folder.join(format!("{value}.disabled"))); match std::fs::remove_file(folder.join(format!("{value}.js"))) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e), _ => Ok("Script removed. Reload open pages to apply it.") } }
        };
        self.user_scripts = crate::extensions::user_scripts();
        self.refresh_view_config();
        self.sync_settings();
        match result { Ok(text) => self.feedback(true, text), Err(error) => self.feedback(false, &format!("That did not work: {error}")) }
    }
}

fn parse_permission(value: Option<&str>) -> Permission { match value { Some("allow") => Permission::Allow, Some("block") => Permission::Block, _ => Permission::Ask } }
fn startup_from(value: &str) -> settings::Startup { match value { "homepage" => settings::Startup::Homepage, "restore" => settings::Startup::RestoreSession, _ => settings::Startup::NewTab } }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::permission_key;
    #[test]
    fn permissions_parse_and_print() { for p in [Permission::Ask, Permission::Allow, Permission::Block] { assert_eq!(parse_permission(Some(permission_key(p))), p); } assert_eq!(parse_permission(None), Permission::Ask); }
}
