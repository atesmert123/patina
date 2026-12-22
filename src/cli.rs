//! The `patina` command line.
use crate::{instance, patina_config_dir, profiles, settings};
use std::{
    error::Error,
    io::{self, Write},
    time::{Duration, Instant},
};
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::{Window, WindowId},
};
use wry::{WebView, WebViewBuilder};

/// Which profile the command line asks for.
#[derive(Debug, PartialEq)]
pub enum Choice { Any, Ask, Guest, Profile(String) }

/// Take the profile options out of the arguments.
pub fn choose(args: Vec<String>) -> Result<(Choice, Vec<String>), Box<dyn Error>> {
    let (mut choice, mut rest, mut args) = (Choice::Any, Vec::new(), args.into_iter());
    while let Some(arg) = args.next() {
        let name = match arg.as_str() {
            "--guest" => { choice = Choice::Guest; continue; }
            "--profiles" => { choice = Choice::Ask; continue; }
            "--profile" => args.next().ok_or("Use: patina --profile <name>")?,
            other => match other.strip_prefix("--profile=") { Some(name) => name.to_string(), None => { rest.push(arg); continue; } },
        };
        let registry = profiles::Registry::load();
        let Some(profile) = registry.find(&name) else {
            let names: Vec<&str> = registry.profiles.iter().map(|p| p.name.as_str()).collect();
            return Err(format!("There is no profile called “{name}”. Profiles: {}", names.join(", ")).into());
        };
        choice = Choice::Profile(profile.id.clone());
    }
    Ok((choice, rest))
}

/// A command-line argument that is a web address or an existing file.
pub fn address(arg: &str) -> Option<String> {
    if let Some(url) = instance::open_url(arg) { return Some(url); }
    // Only things that look like paths, so a file called "reset" cannot hide the command.
    let path = std::path::Path::new(arg);
    if !(arg.contains(std::path::MAIN_SEPARATOR) || arg.contains('.')) || !path.is_file() { return None; }
    url::Url::from_file_path(path.canonicalize().ok()?).ok().map(Into::into)
}

fn help() {
    println!("Patina browser commands:");
    println!("  patina                   Start Patina, or bring it to the front");
    println!("  patina <address|file>    Open a web address or file");
    println!("  patina --profile <name>  Use this profile (also before an address or command)");
    println!("  patina --profiles        Choose a profile");
    println!("  patina --guest           Browse without leaving anything behind");
    println!("  patina version | ver     Show the version");
    println!("  patina reset             Reset a profile's settings and website data");
    println!("  patina reset cookies     Clear cookies and website data");
    println!("  patina reset settings    Reset saved settings");
    println!("  patina quit              Close Patina, or only the given profile");
    println!("  patina help              Show this help");
    println!();
    println!("Install the command with: cargo install --path .");
}

fn confirm(action: &str) -> Result<bool, Box<dyn Error>> {
    print!("This will {action}. Continue? [y/N] ");
    io::stdout().flush()?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    Ok(matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes"))
}

/// Ask the Patina running in a folder to close, and wait until it has. False if none was running.
fn quit_in(dir: &std::path::Path) -> Result<bool, Box<dyn Error>> {
    if instance::send_to(dir, "quit").is_none() { return Ok(false); }
    for _ in 0..50 {
        if instance::send_to(dir, "ping").is_none() { return Ok(true); }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("Patina did not close in time; close it and retry.".into())
}

/// The same for the active profile.
fn quit_running() -> Result<bool, Box<dyn Error>> {
    #[cfg(unix)]
    let running = || instance::send("ping").is_some();
    #[cfg(not(unix))]
    let running = || patina_config_dir().is_some_and(|dir| dir.join("running.pid").exists());
    if !running() { return Ok(false); }
    #[cfg(unix)]
    instance::send("quit");
    #[cfg(not(unix))]
    if let Some(dir) = patina_config_dir() { std::fs::write(dir.join("quit.request"), "quit")?; }
    for _ in 0..50 {
        if !running() { return Ok(true); }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("Patina did not close in time; close it and retry.".into())
}

pub fn run(args: &[String], choice: Choice) -> Result<(), Box<dyn Error>> {
    match args.first().map_or("help", String::as_str) {
        "help" | "--help" | "-h" => help(),
        "version" | "ver" | "--version" | "-V" => println!("Patina {}", env!("CARGO_PKG_VERSION")),
        "quit" => {
            let registry = profiles::Registry::load();
            let targets: Vec<String> = match &choice { Choice::Profile(id) => vec![id.clone()], _ => registry.running().iter().map(|p| p.id.clone()).collect() };
            let mut closed = false;
            for id in targets { if let Some(dir) = registry.get(&id).and_then(|p| p.dir()) { closed |= quit_in(&dir)?; } }
            if !cfg!(unix) && !closed { closed = quit_running()?; }
            // The profile window waits on its own, before a profile is chosen.
            if choice == Choice::Any && !closed { if let Some(dir) = crate::app::picker_dir() { closed = quit_in(&dir)?; } }
            if !closed { return Err("Patina does not appear to be running.".into()); }
            println!("Patina closed.");
        }
        "reset" => {
            // One profile at a time: resetting must never delete somebody else's data.
            profiles::activate(match &choice { Choice::Profile(id) => id, _ => profiles::MAIN });
            println!("Profile: {}", profiles::current(&profiles::Registry::load()).name);
            reset(args.get(1).map_or("all", String::as_str))?;
        }
        other => { help(); return Err(format!("Unknown command: {other}").into()); }
    }
    Ok(())
}

fn reset(target: &str) -> Result<(), Box<dyn Error>> {
    let (action, settings, data) = match target {
        "all" => ("reset Patina settings, extensions, cookies, and website data", true, true),
        "cookies" => ("clear cookies and website data", false, true),
        "settings" => ("reset Patina settings, bookmarks and history", true, false),
        _ => return Err("Use: patina reset [cookies|settings]".into()),
    };
    if !confirm(action)? { println!("Reset cancelled."); return Ok(()); }
    // A running Patina would write its settings back when it closes.
    quit_running()?;
    if data { clear_web_data()?; }
    if settings {
        let Some(dir) = patina_config_dir() else { return Ok(()); };
        if data {
            crate::extensions::forget_data(profiles::active_store());
            // The first profile's folder also holds the others and the list of them.
            for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                if entry.file_name().to_string_lossy().starts_with("profiles") || entry.file_name() == "picker" { continue; }
                if entry.path().is_dir() && !entry.path().is_symlink() { std::fs::remove_dir_all(entry.path())?; } else { std::fs::remove_file(entry.path())?; }
            }
            if !profiles::is_active(profiles::MAIN) { println!("Patina reset complete."); return Ok(()); }
            for dir in [dirs::data_local_dir().map(|p| p.join("patina")), dirs::cache_dir().map(|p| p.join("patina"))].into_iter().flatten() {
                // On macOS the first is the config folder itself, where the other profiles are.
                if Some(&dir) == settings::base_dir().as_ref() { continue; }
                if dir.exists() { std::fs::remove_dir_all(dir)?; }
            }
        } else if let Ok(entries) = std::fs::read_dir(&dir) {
            // Settings, their backups, history and wallpaper; extensions stay.
            for path in entries.flatten().map(|e| e.path()).filter(|p| p.is_file()) {
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                if ["settings.json", "history.json", "wallpaper.dat"].iter().any(|start| name.starts_with(start)) { std::fs::remove_file(path)?; }
            }
        }
    }
    println!("Patina reset complete.");
    Ok(())
}

/// WebKit only clears its data through a live view, so make an invisible one.
struct ClearData { stores: Vec<Option<[u8; 16]>>, window: Option<Window>, views: Vec<WebView>, error: Option<String>, finish_at: Option<Instant> }

impl ClearData {
    fn start(&mut self, event_loop: &ActiveEventLoop) -> Result<(), Box<dyn Error>> {
        let window = event_loop.create_window(Window::default_attributes().with_visible(false).with_inner_size(LogicalSize::new(1.0, 1.0)))?;
        for store in std::iter::once(profiles::active_store()).chain(self.stores.iter().copied()) {
            let builder = WebViewBuilder::new().with_url("about:blank");
            #[cfg(target_os = "macos")]
            let builder = match store { Some(id) => { use wry::WebViewBuilderExtDarwin; builder.with_data_store_identifier(id) } None => builder };
            #[cfg(not(target_os = "macos"))]
            let _ = store;
            let view = builder.build_as_child(&window)?;
            view.clear_all_browsing_data()?;
            self.views.push(view);
        }
        self.window = Some(window);
        Ok(())
    }
}

impl ApplicationHandler<()> for ClearData {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if let Err(error) = self.start(event_loop) { self.error = Some(error.to_string()); event_loop.exit(); return; }
        // The system gives no signal when clearing is done.
        let at = Instant::now() + Duration::from_secs(5);
        self.finish_at = Some(at);
        event_loop.set_control_flow(ControlFlow::WaitUntil(at));
    }
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.finish_at.is_some_and(|at| Instant::now() >= at) { event_loop.exit(); }
    }
    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
}

fn clear_web_data() -> Result<(), Box<dyn Error>> {
    let stores = settings::Settings::load().spaces.iter().filter(|s| s.isolated).map(|s| s.store).filter(Option::is_some).collect();
    let mut app = ClearData { stores, window: None, views: Vec::new(), error: None, finish_at: None };
    EventLoop::<()>::new()?.run_app(&mut app)?;
    app.error.map_or(Ok(()), |error| Err(error.into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn commands_are_not_mistaken_for_addresses() {
        for word in ["help", "reset", "quit", "version", "javascript:alert(1)", "missing.html"] { assert_eq!(address(word), None, "{word}"); }
        assert_eq!(address("https://example.com").as_deref(), Some("https://example.com/"));
    }
}
