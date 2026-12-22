//! What runs in the event loop: the profile window, the browser, or both. The browser only
//! exists once a profile is chosen, because everything it does depends on the profile.
use crate::{
    browser::{self, Browser},
    instance, native, pages, profiles,
    profiles::Registry,
    settings::Settings,
    view::{script_json, UserEvent},
};
use std::{path::PathBuf, rc::Rc, time::Duration};
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy},
    window::{Window, WindowId},
};
use wry::WebView;

/// View id of the profile window.
pub const PICKER: u64 = u64::MAX - 4;

/// Who this process starts as.
pub enum Start { Ask, Profile(String), Guest }

// `view` is dropped before the window it is in.
struct Picker { view: WebView, window: Rc<Window>, size: LogicalSize<f64>, focused: bool, ready: bool, then: String }

pub struct App {
    proxy: EventLoopProxy<UserEvent>,
    browser: Option<Browser>,
    picker: Option<Picker>,
    /// Holds the place of "the profile window is open" for later starts, until a profile is chosen.
    waiting: Option<instance::Listening>,
    /// Addresses to open once there is a browser.
    urls: Vec<String>,
}

/// Commands of the `patina` command line and of later starts.
fn commands(proxy: &EventLoopProxy<UserEvent>) -> impl Fn(String) -> String + Send + 'static {
    let proxy = std::sync::Mutex::new(proxy.clone());
    move |command| {
        let event = match command.split_once(' ').unwrap_or((&command, "")) {
            ("open", url) => UserEvent::OpenUrls(vec![url.to_string()]),
            ("new-window-focus", _) => UserEvent::Focus,
            ("profiles", _) => UserEvent::Profile("show".into()),
            ("quit", _) => UserEvent::Quit,
            _ => return "error: unknown command".into(),
        };
        let sent = proxy.lock().is_ok_and(|proxy| proxy.send_event(event).is_ok());
        if sent { "ok".into() } else { "error: closing".into() }
    }
}

/// Folder that stands for the profile window itself, see `App::waiting`.
pub fn picker_dir() -> Option<PathBuf> { crate::settings::base_dir().map(|base| base.join("picker")) }

/// Bring a running profile forward and hand it `urls`. False if it is not running.
pub fn hand_over(id: &str, urls: &[String]) -> bool {
    let dir = profiles::Registry::load().get(id).and_then(profiles::Profile::dir);
    dir.is_some_and(|dir| hand_over_in(&dir, urls))
}
pub fn hand_over_in(dir: &std::path::Path, urls: &[String]) -> bool {
    if instance::send_to(dir, "ping").is_none() { return false; }
    if urls.is_empty() { instance::send_to(dir, "new-window-focus"); }
    for url in urls { instance::send_to(dir, &format!("open {url}")); }
    true
}

impl App {
    pub fn new(proxy: EventLoopProxy<UserEvent>, start: Start, urls: Vec<String>) -> Self {
        let mut app = Self { proxy, browser: None, picker: None, waiting: None, urls };
        match start {
            Start::Ask => app.waiting = picker_dir().and_then(|dir| instance::listen_in(&dir, commands(&app.proxy))),
            Start::Profile(id) => app.become_profile(Some(&id)),
            Start::Guest => app.become_profile(None),
        }
        app
    }

    /// Turn this process into the browser of a profile (`None`: a guest).
    fn become_profile(&mut self, id: Option<&str>) {
        match id {
            Some(id) => {
                if !profiles::activate(id) { profiles::activate(profiles::MAIN); }
                let _ = Registry::update(|registry| registry.last = id.into());
            }
            None => { profiles::activate_guest(); }
        }
        instance::listen(commands(&self.proxy));
        self.browser = Some(Browser::new(self.proxy.clone(), std::mem::take(&mut self.urls)));
        if let Some(waiting) = self.waiting.take() { waiting.stop(); }
    }

    // ----- the profile window -----------------------------------------------------------------

    /// `then` is a script for the page, such as opening the editor.
    fn show_picker(&mut self, event_loop: &ActiveEventLoop, then: &str) {
        if let Some(picker) = &mut self.picker {
            picker.window.set_minimized(false);
            picker.window.focus_window();
            if picker.ready { let _ = picker.view.evaluate_script(then); } else { picker.then = then.into(); }
            return;
        }
        match self.create_picker(event_loop, then) {
            Ok(picker) => self.picker = Some(picker),
            Err(error) => {
                eprintln!("Patina could not show the profiles: {error}");
                if self.browser.is_none() { self.pick(event_loop, &Registry::load().last); }
            }
        }
    }

    fn create_picker(&self, event_loop: &ActiveEventLoop, then: &str) -> Result<Picker, Box<dyn std::error::Error>> {
        let registry = Registry::load();
        // Before a profile is chosen, the window looks like the one used last.
        let last;
        let settings = match &self.browser {
            Some(browser) => &browser.settings,
            None => { last = registry.get(&registry.last).and_then(profiles::Profile::dir).map(|dir| Settings::peek(&dir)).unwrap_or_default(); &last }
        };
        let window = Rc::new(event_loop.create_window(browser::window_attributes("Patina profiles", &settings.home.app_icon, LogicalSize::new(1000.0, 740.0), LogicalSize::new(480.0, 420.0)))?);
        if self.browser.is_none() { native::set_app_icon(&settings.home.app_icon); }
        native::set_window_color(&window, &pages::palette(settings).bg);
        let size: LogicalSize<f64> = window.inner_size().to_logical(window.scale_factor());
        let html = pages::profiles_html(settings, &self.picker_data(&registry));
        let view = browser::local_view(&window, crate::layout::rect(0.0, 0.0, size.width, size.height), &html, PICKER, &self.proxy, Some(UserEvent::PickerReady))?;
        view.set_visible(true)?;
        view.focus()?;
        Ok(Picker { view, window, size, focused: true, ready: false, then: then.into() })
    }

    fn picker_data(&self, registry: &Registry) -> serde_json::Value {
        let mut data = profiles::page_data(registry);
        data["running"] = registry.running().iter().map(|p| p.id.clone()).collect::<Vec<_>>().into();
        data["starting"] = self.browser.is_none().into();
        data
    }

    fn picker_script(&self, script: &str) { if let Some(picker) = &self.picker { let _ = picker.view.evaluate_script(script); } }

    fn problem(&self, text: &str) {
        if self.picker.is_some() { self.picker_script(&format!("problem({})", script_json(text))); }
        else if let Some(browser) = &self.browser { browser.toast(text); }
    }

    /// The list changed: show it everywhere.
    fn refresh(&mut self, registry: Registry) {
        self.picker_script(&format!("show({})", script_json(&self.picker_data(&registry))));
        if let Some(browser) = &mut self.browser { browser.set_profiles(registry); }
    }

    fn close_picker(&mut self, event_loop: &ActiveEventLoop) {
        self.picker = None;
        match &self.browser { Some(browser) => browser.focus_main(), None => event_loop.exit() }
    }

    fn picker_message(&mut self, event_loop: &ActiveEventLoop, message: &str) {
        let (name, value) = message.split_once('|').unwrap_or((message, ""));
        match name {
            "drag" => { if let Some(picker) = &self.picker { let _ = picker.window.drag_window(); } }
            "close" => if self.browser.is_some() { self.close_picker(event_loop); },
            "pick" => self.pick(event_loop, value),
            "guest" => self.pick_guest(event_loop),
            "save" => match serde_json::from_str(value).map_err(|_| "This profile could not be read.".to_string()).and_then(|form| profiles::save(&form)) {
                Ok(registry) => { self.refresh(registry); self.picker_script("saved()"); }
                Err(error) => self.problem(&error),
            },
            "move" => { if let Some((id, before)) = value.split_once('|') { self.change(|registry| registry.reorder(id, before)); } }
            "startup" => self.change(|registry| registry.ask_at_startup(value == "1")),
            "delete" => {
                let (id, proxy) = (value.to_string(), self.proxy.clone());
                std::thread::spawn(move || {
                    let _ = proxy.send_event(UserEvent::Profile(match profiles::delete(&id) { Ok(_) => "deleted".into(), Err(error) => format!("problem:{error}") }));
                    // WebKit keeps a jar for a moment after the last window using it has closed.
                    for wait in [1, 4] { std::thread::sleep(Duration::from_secs(wait)); let _ = proxy.send_event(UserEvent::Profile("remove-stores".into())); }
                });
            }
            _ => {}
        }
    }

    fn change(&mut self, change: impl FnOnce(&mut Registry)) {
        match Registry::update(change) {
            Ok(registry) => self.refresh(registry),
            Err(error) => self.problem(&format!("That could not be saved: {error}")),
        }
    }

    fn pick(&mut self, event_loop: &ActiveEventLoop, id: &str) {
        if Registry::load().get(id).is_none() { return self.refresh(Registry::load()); }
        if profiles::is_active(id) { return self.close_picker(event_loop); }
        if hand_over(id, &self.urls) {
            self.urls.clear();
            self.picker = None;
            if self.browser.is_none() { event_loop.exit(); }
            return;
        }
        self.start(event_loop, Some(id));
    }

    fn pick_guest(&mut self, event_loop: &ActiveEventLoop) { self.start(event_loop, None); }

    fn start(&mut self, event_loop: &ActiveEventLoop, id: Option<&str>) {
        // This process can still become anybody, as long as no profile is loaded. Other engines
        // take the folder for their data from the environment, so they need a fresh process.
        if self.browser.is_none() && cfg!(target_os = "macos") {
            self.become_profile(id);
            if let Some(browser) = &mut self.browser { browser.resumed(event_loop); }
            self.picker = None;
            return;
        }
        let mut arguments = match id { Some(id) => vec!["--profile", id], None => vec!["--guest"] };
        let urls = std::mem::take(&mut self.urls);
        arguments.extend(urls.iter().map(String::as_str));
        match profiles::launch(&arguments) {
            Ok(()) => { self.picker = None; if self.browser.is_none() { event_loop.exit(); } }
            Err(error) => self.problem(&format!("The profile could not be opened: {error}")),
        }
    }

    fn profile_event(&mut self, event_loop: &ActiveEventLoop, what: &str) {
        match what.split_once(':').unwrap_or((what, "")) {
            ("show", _) => self.show_picker(event_loop, ""),
            ("new", _) => self.show_picker(event_loop, "edit('')"),
            ("edit", id) => self.show_picker(event_loop, &format!("edit({})", script_json(id))),
            ("open", id) => self.pick(event_loop, id),
            ("guest", _) => self.pick_guest(event_loop),
            ("startup", value) => self.change(|registry| registry.ask_at_startup(value == "1")),
            ("deleted", _) => { self.refresh(Registry::load()); self.picker_script("deleted()"); }
            ("problem", text) => { self.refresh(Registry::load()); self.problem(text); }
            ("remove-stores", _) => self.remove_stores(),
            _ => {}
        }
    }

    /// Delete the cookies and site data of deleted profiles.
    fn remove_stores(&self) { for store in Registry::load().stores_to_remove { native::remove_store(store, &self.proxy); } }

    #[cfg(debug_assertions)]
    fn drive(&mut self, line: &str) {
        let mut parts = line.splitn(4, ' ');
        let (n, command, target, text) = (parts.next().unwrap_or("0"), parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        if command == "quit" { let _ = self.proxy.send_event(UserEvent::Quit); return crate::driver::answer(n, "true"); }
        let for_picker = target == "picker" || command == "profiles";
        match (&mut self.browser, for_picker) {
            (Some(browser), false) => browser.drive(line),
            (None, false) => crate::driver::answer(n, serde_json::json!({ "tabs": [], "browser": false, "picker": self.picker.as_ref().is_some_and(|p| p.ready) })),
            (browser, true) => match (command, &self.picker) {
                ("profiles", picker) => crate::driver::answer(n, serde_json::json!({ "active": profiles::active_id(), "guest": profiles::is_guest(), "browser": browser.is_some(), "picker": picker.as_ref().is_some_and(|p| p.ready), "dir": crate::patina_config_dir() })),
                ("eval", Some(picker)) => { let number = n.to_string(); let _ = picker.view.evaluate_script_with_callback(text, move |result| crate::driver::answer(&number, if result.is_empty() { "null".into() } else { result })); }
                ("shot", Some(picker)) => { let number = n.to_string(); native::snapshot(&picker.view, text.into(), false, Box::new(move |ok| crate::driver::answer(&number, ok))); }
                ("ipc", Some(_)) => { let _ = self.proxy.send_event(UserEvent::Ipc { view_id: PICKER, origin: String::new(), message: text.into() }); crate::driver::answer(n, "true"); }
                _ => crate::driver::answer(n, "\"no such view\""),
            },
        }
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        native::on_resumed(&self.proxy);
        match &mut self.browser { Some(browser) => browser.resumed(event_loop), None => self.show_picker(event_loop, "") }
        self.remove_stores();
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Ipc { view_id: PICKER, message, .. } => return self.picker_message(event_loop, &message),
            UserEvent::PickerReady => {
                if let Some(picker) = &mut self.picker { picker.ready = true; let _ = picker.view.evaluate_script(&std::mem::take(&mut picker.then)); }
                return;
            }
            UserEvent::Profile(what) => return self.profile_event(event_loop, &what),
            #[cfg(debug_assertions)]
            UserEvent::Driver(line) => return self.drive(&line),
            UserEvent::StoreRemoved { store } if Registry::load().stores_to_remove.contains(&store) => {
                let _ = Registry::update(|registry| registry.stores_to_remove.retain(|s| *s != store));
                return;
            }
            // Cmd+W belongs to the window in front.
            UserEvent::Action(id) if id == "close_tab" && self.picker.as_ref().is_some_and(|p| p.focused) => return self.close_picker(event_loop),
            _ => {}
        }
        if let Some(browser) = &mut self.browser { return browser.user_event(event_loop, event); }
        match event {
            // Opened with the profile that is about to be chosen.
            UserEvent::OpenUrls(urls) => self.urls.extend(urls),
            UserEvent::Focus => self.show_picker(event_loop, ""),
            UserEvent::Quit => event_loop.exit(),
            _ => {}
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, window_id: WindowId, event: WindowEvent) {
        let Some(picker) = self.picker.as_mut().filter(|p| p.window.id() == window_id) else {
            if let Some(browser) = &mut self.browser { browser.window_event(event_loop, window_id, event); }
            return;
        };
        match event {
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                picker.size = picker.window.inner_size().to_logical(picker.window.scale_factor());
                let _ = picker.view.set_bounds(crate::layout::rect(0.0, 0.0, picker.size.width, picker.size.height));
            }
            WindowEvent::Focused(focused) => {
                picker.focused = focused;
                // Another window may have changed the list.
                if focused && picker.ready { let registry = Registry::load(); self.refresh(registry); }
            }
            WindowEvent::CloseRequested => self.close_picker(event_loop),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        match &mut self.browser { Some(browser) => browser.about_to_wait(event_loop), None => event_loop.set_control_flow(ControlFlow::Wait) }
    }

    fn exiting(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(browser) = &mut self.browser { browser.exiting(event_loop); }
        profiles::forget_guest();
    }
}
