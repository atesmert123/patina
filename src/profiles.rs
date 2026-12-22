//! Profiles: separate settings, history, bookmarks, extensions and cookies, one process each.
//!
//! The first profile lives directly in the config folder, where Patina has always kept its data;
//! the others have a folder in `profiles/`. The list itself is `profiles.json`. Several running
//! copies share it, so every change re-reads it under a lock.
use crate::{
    instance,
    settings::{self, random_store_id, Settings},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::OnceLock,
    time::Duration,
};

/// Id of the profile in the config folder itself. It cannot be deleted.
pub const MAIN: &str = "default";
const FILE: &str = "profiles.json";
const GUEST_PREFIX: &str = "patina-guest-";
/// The page shrinks pictures to a fraction of this.
const IMAGE_LIMIT: usize = 400_000;
const NAME_LIMIT: usize = 40;
const COLORS: &[&str] = &["#71875d", "#4a7fc1", "#a05fb4", "#c96a4b", "#c9a13b", "#3f9a94", "#c25579", "#5c6672"];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    /// `default`, or 32 hex digits: the folder name and the id of the cookie jar in one.
    pub id: String,
    pub name: String,
    pub color: String,
    /// What the picture shows: `icon`, `text` or `image`.
    pub avatar: String,
    pub icon: String,
    pub text: String,
    /// `data:` address of a small picture.
    pub image: String,
    /// `circle`, `rounded` or `square`.
    pub shape: String,
    /// Colour the whole card in the profile window.
    pub tint: bool,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            id: String::new(), name: "Profile 1".into(), color: COLORS[0].into(), avatar: "icon".into(), icon: "user-round".into(),
            text: String::new(), image: String::new(), shape: "circle".into(), tint: false,
        }
    }
}

impl Profile {
    /// Everything here ends up in pages, so each value has to be fully valid.
    fn normalize(&mut self) {
        let clean = |text: &str, limit: usize| text.trim().chars().filter(|c| !c.is_control()).take(limit).collect::<String>().trim().to_string();
        self.name = clean(&self.name, NAME_LIMIT);
        if self.name.is_empty() { self.name = "Profile".into(); }
        // An emoji can be several characters long.
        self.text = clean(&self.text, 8);
        if !crate::browser::valid_color(&self.color) { self.color = COLORS[0].into(); }
        if !icon_names().contains(&self.icon.as_str()) { self.icon = "user-round".into(); }
        if !matches!(self.shape.as_str(), "circle" | "rounded" | "square") { self.shape = "circle".into(); }
        if !valid_image(&self.image) { self.image.clear(); }
        if !matches!(self.avatar.as_str(), "icon" | "text" | "image") || self.avatar == "image" && self.image.is_empty() { self.avatar = "icon".into(); }
    }

    pub fn dir(&self) -> Option<PathBuf> { dir_of(&self.id) }
}

/// Names from the icon table the pages draw with, so the two can never disagree.
fn icon_names() -> &'static Vec<&'static str> {
    static NAMES: OnceLock<Vec<&'static str>> = OnceLock::new();
    NAMES.get_or_init(|| {
        let script = include_str!("ui/lucide.js");
        let table = script.split("AVATAR_ICONS = {").nth(1).and_then(|rest| rest.split("};").next()).unwrap_or_default();
        table.lines().filter_map(|line| line.trim().strip_prefix('\'')?.split('\'').next()).collect()
    })
}

fn valid_image(image: &str) -> bool {
    let data = ["png", "jpeg", "webp"].iter().find_map(|kind| image.strip_prefix(&format!("data:image/{kind};base64,")));
    data.is_some_and(|data| !data.is_empty() && data.len() <= IMAGE_LIMIT && data.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=')))
}

/// The cookie jar of a profile. `None` for the first one, which uses the normal jar.
fn store_of(id: &str) -> Option<[u8; 16]> {
    if id.len() != 32 || !id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) { return None; }
    let mut store = [0; 16];
    for (i, byte) in store.iter_mut().enumerate() { *byte = u8::from_str_radix(&id[i * 2..i * 2 + 2], 16).ok()?; }
    Some(store)
}

pub fn new_id() -> String { random_store_id().iter().map(|byte| format!("{byte:02x}")).collect() }

/// Folder of a profile, or `None` if this is not a profile id.
fn dir_of(id: &str) -> Option<PathBuf> {
    let base = settings::base_dir()?;
    if id == MAIN { return Some(base); }
    store_of(id).map(|_| base.join("profiles").join(id))
}

// ----- the list -------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Registry {
    pub profiles: Vec<Profile>,
    pub show_on_startup: bool,
    /// Also with only one profile. Off until somebody asks for it.
    pub show_alone: bool,
    /// The profile used last.
    pub last: String,
    /// Cookie jars of deleted profiles that WebKit has not let go of yet.
    pub stores_to_remove: Vec<[u8; 16]>,
}

impl Default for Registry {
    fn default() -> Self { Self { profiles: Vec::new(), show_on_startup: true, show_alone: false, last: MAIN.into(), stores_to_remove: Vec::new() } }
}

impl Registry {
    pub fn load() -> Self { settings::base_dir().map(|base| Self::read(&base)).unwrap_or_default().consistent() }

    fn read(base: &Path) -> Self {
        let path = base.join(FILE);
        let text = match fs::read(&path) { Ok(text) => text, Err(_) => return Self::default() };
        match serde_json::from_slice(&text) {
            Ok(registry) => registry,
            Err(error) => {
                eprintln!("Patina could not read {FILE}: {error}");
                let _ = fs::rename(&path, base.join(format!("{FILE}.corrupt-{}", settings::now_secs())));
                // The profiles themselves are fine: list them again, only their looks are lost.
                let folders = fs::read_dir(base.join("profiles")).into_iter().flatten().flatten();
                let mut ids: Vec<String> = folders.filter_map(|entry| entry.file_name().into_string().ok()).filter(|id| store_of(id).is_some()).collect();
                ids.sort();
                let profiles = ids.into_iter().enumerate().map(|(i, id)| Profile { id, name: format!("Profile {}", i + 2), ..Default::default() }).collect();
                let registry = Self { profiles, ..Default::default() };
                let _ = registry.write(base);
                registry
            }
        }
    }

    fn consistent(mut self) -> Self {
        let mut seen = Vec::new();
        self.profiles.retain(|p| (p.id == MAIN || store_of(&p.id).is_some()) && !seen.contains(&p.id) && { seen.push(p.id.clone()); true });
        if self.get(MAIN).is_none() { self.profiles.insert(0, Profile { id: MAIN.into(), ..Default::default() }); }
        for profile in &mut self.profiles { profile.normalize(); }
        if self.get(&self.last).is_none() { self.last = MAIN.into(); }
        self
    }

    fn write(&self, base: &Path) -> io::Result<()> {
        settings::write_private(&base.join(FILE), &serde_json::to_vec(self)?).map_err(io::Error::other)
    }

    /// Change the list. Another running copy may have changed it meanwhile, so it is read again first.
    pub fn update(change: impl FnOnce(&mut Self)) -> io::Result<Self> {
        let base = settings::base_dir().ok_or_else(|| io::Error::other("the system config folder is unavailable"))?;
        fs::create_dir_all(&base)?;
        let lock = fs::OpenOptions::new().create(true).truncate(false).write(true).open(base.join("profiles.lock"))?;
        // Some network drives have no locks; saving matters more there than the rare clash.
        let _ = lock.lock();
        let mut registry = Self::read(&base).consistent();
        change(&mut registry);
        let registry = registry.consistent();
        registry.write(&base)?;
        Ok(registry)
    }

    pub fn get(&self, id: &str) -> Option<&Profile> { self.profiles.iter().find(|p| p.id == id) }

    /// By id or by name, for the command line.
    pub fn find(&self, name: &str) -> Option<&Profile> {
        self.get(name).or_else(|| self.profiles.iter().find(|p| p.name.eq_ignore_ascii_case(name.trim()) || p.name.to_lowercase() == name.trim().to_lowercase()))
    }

    /// Ask who is using Patina only when there is a choice.
    pub fn asks_at_startup(&self) -> bool { if self.profiles.len() > 1 { self.show_on_startup } else { self.show_alone } }
    /// Turning it off while there is one profile must not hide the choice once there are two.
    pub fn ask_at_startup(&mut self, on: bool) {
        if self.profiles.len() > 1 || on { self.show_on_startup = on; }
        if self.profiles.len() < 2 || !on { self.show_alone = on; }
    }

    /// Running profiles, the one used last first.
    pub fn running(&self) -> Vec<&Profile> {
        let mut list: Vec<&Profile> = self.profiles.iter().filter(|p| is_running(&p.id)).collect();
        list.sort_by_key(|p| p.id != self.last);
        list
    }

    /// Put `id` in front of `before` (or at the end).
    pub fn reorder(&mut self, id: &str, before: &str) {
        let Some(from) = self.profiles.iter().position(|p| p.id == id).filter(|_| id != before) else { return; };
        let profile = self.profiles.remove(from);
        let to = self.profiles.iter().position(|p| p.id == before).unwrap_or(self.profiles.len());
        self.profiles.insert(to, profile);
    }
}

pub fn is_running(id: &str) -> bool { dir_of(id).is_some_and(|dir| instance::send_to(&dir, "ping").is_some()) }

/// Create a profile, or change how one looks. New ones may start with a copy of another's settings.
pub fn save(form: &Value) -> Result<Registry, String> {
    let mut profile: Profile = serde_json::from_value(form.clone()).map_err(|_| "This profile could not be read.".to_string())?;
    if profile.name.trim().is_empty() { return Err("Give the profile a name.".into()); }
    profile.normalize();
    let new = profile.id.is_empty();
    if new {
        profile.id = new_id();
        let dir = profile.dir().ok_or("The config folder is unavailable.")?;
        let from = form.get("from").and_then(Value::as_str).and_then(dir_of);
        let theme = form.get("theme").and_then(Value::as_str).filter(|t| !t.is_empty());
        settings::seed(&dir, from.as_deref(), theme).map_err(|error| format!("The profile could not be created: {error}"))?;
    }
    let mut found = true;
    let result = Registry::update(|registry| match registry.profiles.iter_mut().find(|p| p.id == profile.id) {
        Some(old) => *old = profile.clone(),
        None if new => registry.profiles.push(profile.clone()),
        None => found = false,
    });
    if !found { return Err("This profile has been deleted.".into()); }
    result.map_err(|error| format!("The profile could not be saved: {error}"))
}

/// Delete a profile and everything in it. It is closed first if it is open, so this can take a
/// few seconds. Its cookie jars go to `stores_to_remove`: only WebKit can delete those.
pub fn delete(id: &str) -> Result<Registry, String> {
    let dir = dir_of(id).filter(|_| id != MAIN && !is_active(id)).ok_or("This profile can’t be deleted.")?;
    if instance::send_to(&dir, "quit").is_some() {
        let closed = (0..80).any(|_| { std::thread::sleep(Duration::from_millis(100)); instance::send_to(&dir, "ping").is_none() });
        if !closed { return Err("The profile is still open. Close its window and try again.".into()); }
    }
    let settings = Settings::peek(&dir);
    let mut stores = settings.stores_to_remove.clone();
    stores.extend(settings.spaces.iter().filter_map(|space| space.store));
    stores.extend(store_of(id));
    let registry = Registry::update(|registry| {
        registry.profiles.retain(|p| p.id != id);
        registry.stores_to_remove.extend(stores);
    }).map_err(|error| format!("The profile could not be deleted: {error}"))?;
    crate::extensions::forget_data(store_of(id));
    match fs::remove_dir_all(&dir) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(format!("Some files of this profile could not be deleted: {error}")),
        _ => Ok(registry),
    }
}

// ----- the profile of this process -------------------------------------------------------------

struct Active { id: String, dir: PathBuf, guest: bool }
static ACTIVE: OnceLock<Active> = OnceLock::new();

/// From here on this process is `id`. Has to happen before any settings are read.
pub fn activate(id: &str) -> bool {
    let Some(dir) = dir_of(id) else { return false; };
    let set = ACTIVE.set(Active { id: id.into(), dir, guest: false }).is_ok();
    separate_web_data();
    set
}

/// A guest leaves nothing behind: a temporary folder and a cookie jar in memory.
pub fn activate_guest() -> bool {
    let dir = std::env::temp_dir().join(format!("{GUEST_PREFIX}{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let set = ACTIVE.set(Active { id: String::new(), dir, guest: true }).is_ok();
    separate_web_data();
    set
}

/// On macOS each view is told which cookie jar to use. The other engines take one folder per
/// process, from the environment.
fn separate_web_data() {
    #[cfg(not(target_os = "macos"))]
    if let Some(active) = ACTIVE.get().filter(|a| a.id != MAIN) {
        let before = DATA_FOLDERS.iter().map(|(name, _)| std::env::var_os(name)).collect();
        let _ = ORIGINAL_FOLDERS.set(before);
        for (name, folder) in DATA_FOLDERS { std::env::set_var(name, active.dir.join(folder)); }
    }
}

#[cfg(windows)]
const DATA_FOLDERS: &[(&str, &str)] = &[("WEBVIEW2_USER_DATA_FOLDER", "web")];
#[cfg(all(unix, not(target_os = "macos")))]
const DATA_FOLDERS: &[(&str, &str)] = &[("XDG_DATA_HOME", "web"), ("XDG_CACHE_HOME", "cache")];
#[cfg(not(target_os = "macos"))]
static ORIGINAL_FOLDERS: OnceLock<Vec<Option<std::ffi::OsString>>> = OnceLock::new();

/// A command that does not inherit this profile's data folders: other programs, and other
/// profiles, have their own.
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    #[allow(unused_mut)]
    let mut command = std::process::Command::new(program);
    #[cfg(not(target_os = "macos"))]
    if let Some(original) = ORIGINAL_FOLDERS.get() {
        for ((name, _), value) in DATA_FOLDERS.iter().zip(original) {
            match value { Some(value) => command.env(name, value), None => command.env_remove(name) };
        }
    }
    command
}

/// Folder of the active profile. `None` before one is chosen.
pub fn active_dir() -> Option<PathBuf> { ACTIVE.get().map(|a| a.dir.clone()) }
/// Empty for guests and before a profile is chosen.
pub fn active_id() -> &'static str { ACTIVE.get().map_or("", |a| a.id.as_str()) }
pub fn is_active(id: &str) -> bool { !id.is_empty() && active_id() == id }
pub fn is_guest() -> bool { ACTIVE.get().is_some_and(|a| a.guest) }
/// Cookie jar of the active profile; `None` means the normal one.
pub fn active_store() -> Option<[u8; 16]> { store_of(active_id()) }

/// The active profile, as pages show it.
pub fn current(registry: &Registry) -> Profile {
    if is_guest() { return Profile { name: "Guest".into(), color: "#5c6672".into(), icon: "hat-glasses".into(), ..Default::default() }; }
    registry.get(active_id()).or_else(|| registry.get(MAIN)).cloned().unwrap_or_default()
}

/// Delete a guest's folder when it closes.
pub fn forget_guest() {
    if let Some(active) = ACTIVE.get().filter(|a| a.guest) { let _ = fs::remove_dir_all(&active.dir); }
}

/// Guests that crashed could not clean up. A folder is in use as long as its lock is held.
pub fn sweep_guests() {
    for entry in fs::read_dir(std::env::temp_dir()).into_iter().flatten().flatten() {
        if !entry.file_name().to_string_lossy().starts_with(GUEST_PREFIX) { continue; }
        let Ok(lock) = fs::OpenOptions::new().write(true).open(entry.path().join("patina.lock")) else { continue; };
        if lock.try_lock().is_ok() { let _ = fs::remove_dir_all(entry.path()); }
    }
}

/// Start another copy of Patina for a profile, or for a guest.
pub fn launch(arguments: &[&str]) -> io::Result<()> {
    use std::process::Stdio;
    let mut child = command(std::env::current_exe()?).args(arguments).stdin(Stdio::null()).stdout(Stdio::null()).spawn()?;
    // Collect its exit status, or it would stay in the process list after closing.
    std::thread::spawn(move || { let _ = child.wait(); });
    Ok(())
}

/// What the Settings page, the menu and the profile window show.
pub fn page_data(registry: &Registry) -> Value {
    serde_json::json!({
        "list": registry.profiles, "current": if is_guest() { "guest" } else { active_id() },
        "show": registry.asks_at_startup(), "main": MAIN,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(id: &str, name: &str) -> Profile { Profile { id: id.into(), name: name.into(), ..Default::default() } }

    #[test]
    fn ids_are_folders_and_cookie_jars() {
        let id = new_id();
        let bytes = store_of(&id).unwrap();
        assert_eq!(bytes.iter().map(|b| format!("{b:02x}")).collect::<String>(), id);
        assert!(dir_of(&id).unwrap().ends_with(format!("profiles/{id}")));
        assert_eq!(store_of(MAIN), None);
        for bad in ["", "..", "../../../../../../../../../../..", "ABCDEF00ABCDEF00ABCDEF00ABCDEF00", "é234567890123456789012345678901"] { assert_eq!(dir_of(bad), None, "{bad}"); }
    }

    #[test]
    fn the_first_profile_always_exists() {
        let mut registry = Registry::default().consistent();
        assert_eq!(registry.profiles.len(), 1);
        assert_eq!((registry.profiles[0].id.as_str(), registry.last.as_str()), (MAIN, MAIN));
        assert!(!registry.asks_at_startup(), "one profile: nothing to choose");
        registry.ask_at_startup(true);
        assert!(registry.asks_at_startup(), "unless somebody wants it");
        registry.ask_at_startup(false);
        assert!(!registry.asks_at_startup());
    }

    #[test]
    fn broken_entries_are_repaired() {
        let id = new_id();
        let mut odd = Profile { color: "red;}".into(), icon: "<svg>".into(), avatar: "image".into(), image: "data:image/svg+xml;base64,AAAA".into(), shape: "x".into(), name: " \n ".into(), ..profile(&id, "") };
        odd.normalize();
        assert_eq!(odd, Profile { name: "Profile".into(), ..profile(&id, "") });
        let registry = Registry { profiles: vec![profile("../x", "Bad"), profile(&id, "A"), profile(&id, "Twice")], last: "gone".into(), ..Default::default() }.consistent();
        assert_eq!(registry.profiles.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Profile 1", "A"]);
        assert_eq!(registry.last, MAIN);
        assert!(registry.asks_at_startup());
        assert!(icon_names().len() > 50 && icon_names().contains(&"user-round"));
        assert!(valid_image("data:image/png;base64,AAAA") && !valid_image("data:image/png;base64,\"><b>"));
    }

    #[test]
    fn order_and_lookup() {
        let (a, b) = (new_id(), new_id());
        let mut registry = Registry { profiles: vec![profile(&a, "Work"), profile(&b, "Émile")], ..Default::default() }.consistent();
        let names = |r: &Registry| r.profiles.iter().map(|p| p.name.clone()).collect::<Vec<_>>().join(" ");
        registry.reorder(&b, MAIN);
        assert_eq!(names(&registry), "Émile Profile 1 Work");
        registry.reorder(&b, "");
        assert_eq!(names(&registry), "Profile 1 Work Émile");
        registry.reorder(&a, &a);
        assert_eq!(names(&registry), "Profile 1 Work Émile");
        assert_eq!(registry.find("work").unwrap().id, a);
        assert_eq!(registry.find("émile").unwrap().id, b);
        assert!(registry.find("nobody").is_none());
    }

    #[test]
    fn a_profile_can_be_made_copied_and_deleted() {
        let _alone = settings::SHARED_FOLDER.lock().unwrap_or_else(|error| error.into_inner());
        let made = save(&serde_json::json!({ "id": "", "name": "First", "theme": "ocean" })).unwrap();
        let first = made.find("First").unwrap().clone();
        let settings = Settings::peek(&first.dir().unwrap());
        assert_eq!(settings.home.theme, "ocean");
        let copy = save(&serde_json::json!({ "id": "", "name": "Second", "from": first.id })).unwrap();
        let second = copy.find("Second").unwrap().clone();
        assert_eq!(Settings::peek(&second.dir().unwrap()).home.theme, "ocean");
        assert!(save(&serde_json::json!({ "id": first.id, "name": " " })).is_err());
        assert!(save(&serde_json::json!({ "id": new_id(), "name": "Ghost" })).is_err());
        assert!(delete(MAIN).is_err() && delete("../..").is_err());
        let left = delete(&second.id).unwrap();
        assert!(left.get(&second.id).is_none() && left.get(&first.id).is_some());
        assert!(left.stores_to_remove.contains(&store_of(&second.id).unwrap()));
        assert!(!second.dir().unwrap().exists() && first.dir().unwrap().exists());
        delete(&first.id).unwrap();
    }

    #[test]
    fn a_damaged_list_keeps_the_profiles() {
        let base = std::env::temp_dir().join(format!("patina-registry-{}", std::process::id()));
        let id = new_id();
        fs::create_dir_all(base.join("profiles").join(&id)).unwrap();
        fs::write(base.join(FILE), "{oops").unwrap();
        assert_eq!(Registry::read(&base).profiles[0].id, id);
        assert_eq!(Registry::read(&base).profiles[0].name, "Profile 2");
        let _ = fs::remove_dir_all(&base);
    }
}
