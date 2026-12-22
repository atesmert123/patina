//! Extensions: the list of installed ones, getting packages, and user scripts.
//!
//! Browser extensions (the format of Chrome, Firefox and Safari) are unpacked into
//! `extensions/<id>/` of the profile and run by WebKit itself, see `webext.rs`. User scripts are
//! single `.js` files beside them.
use crate::view::script_json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{fs, io::Read, path::{Path, PathBuf}, process::Command};

const FILE: &str = "extensions.json";
/// Larger packages are refused.
const MAX_PACKAGE: u64 = 100_000_000;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Extension {
    /// Folder name, and the host of the extension's own pages.
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub enabled: bool,
    /// Its button is not shown in the toolbar.
    pub hidden: bool,
    /// Where it came from, for updates. Empty for files.
    pub source: String,
    /// File name of the package it was made from. The stores put the version in it.
    pub package: String,
    /// There is a newer version that wants more than was agreed to.
    pub waiting: bool,
    /// What the person agreed to, at the start and later.
    pub permissions: Vec<String>,
    pub hosts: Vec<String>,
}

/// Unpacked and checked, but not installed yet.
#[derive(Debug)]
pub struct Package { pub folder: PathBuf, pub extension: Extension }

/// What the engine and the installer tell the browser.
#[derive(Debug)]
pub enum Event {
    Prepared(Result<Package, String>),
    /// An extension runs, or why it does not.
    Loaded { id: String, error: Option<String> },
    /// The extensions of the last session run (or took too long): open the tabs.
    Started,
    Open { url: Option<String>, active: bool, reply: u64 },
    Options(String),
    Tab { id: u64, what: &'static str, value: String },
    /// An extension wants more than it was given.
    Ask { id: String, what: Vec<String>, reply: u64 },
    /// A button changed.
    Changed,
    /// Its keyboard shortcut was pressed.
    Press(String),
    /// Time to see whether there are newer versions.
    CheckUpdates,
    Updated(Package),
}

pub fn folder() -> Option<PathBuf> { crate::patina_config_dir().map(|dir| dir.join("extensions")) }

pub fn installed() -> Vec<Extension> {
    let Some(text) = folder().and_then(|dir| fs::read(dir.join(FILE)).ok()) else { return Vec::new(); };
    let list: Vec<Extension> = serde_json::from_slice(&text).unwrap_or_default();
    list.into_iter().filter(|e| valid_id(&e.id)).collect()
}

/// Change the list and save it.
pub fn update(change: impl FnOnce(&mut Vec<Extension>)) -> Result<(), String> {
    let dir = folder().ok_or("There is no folder for extensions.")?;
    let mut list = installed();
    change(&mut list);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    crate::settings::write_private(&dir.join(FILE), &serde_json::to_vec_pretty(&list).unwrap_or_default()).map_err(|e| e.to_string())
}

pub fn valid_id(id: &str) -> bool { (8..=40).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()) }

// ----- getting packages -------------------------------------------------------------------

/// The address of the package behind a page of the Chrome or Firefox store, and the id to use.
pub fn package_address(link: &str) -> Result<(String, Option<String>), String> {
    let link = link.trim();
    let is_chrome_id = |part: &str| part.len() == 32 && part.bytes().all(|b| (b'a'..=b'p').contains(&b));
    let url = if is_chrome_id(link) { url::Url::parse(&format!("https://chromewebstore.google.com/detail/{link}")) } else { url::Url::parse(link) };
    let url = url.map_err(|_| "Paste the address of an extension’s page.".to_string())?;
    if url.scheme() != "https" { return Err("Only https addresses can be used.".into()); }
    let parts: Vec<&str> = url.path_segments().map(Iterator::collect).unwrap_or_default();
    match url.host_str().unwrap_or("") {
        "chromewebstore.google.com" | "chrome.google.com" => {
            let id = parts.iter().find(|part| is_chrome_id(part)).ok_or("This is not the page of an extension.")?;
            Ok((format!("https://clients2.google.com/service/update2/crx?response=redirect&prodversion=140.0.0.0&acceptformat=crx2,crx3&x=id%3D{id}%26uc"), Some(id.to_string())))
        }
        "addons.mozilla.org" => {
            let at = parts.iter().position(|part| *part == "addon").ok_or("This is not the page of an extension.")?;
            let name = parts.get(at + 1).filter(|name| !name.is_empty()).ok_or("This is not the page of an extension.")?;
            Ok((format!("https://addons.mozilla.org/firefox/downloads/latest/{name}/latest.xpi"), None))
        }
        _ if [".zip", ".crx", ".xpi"].iter().any(|end| url.path().to_ascii_lowercase().ends_with(end)) => Ok((url.to_string(), None)),
        _ => Err("Use a page of the Chrome Web Store or Firefox Add-ons, or a .zip, .crx or .xpi address.".into()),
    }
}

/// Download, unpack and check. Takes a while: not for the main thread.
pub fn prepare_link(link: &str) -> Result<Package, String> {
    let (address, id) = package_address(link)?;
    let staging = Staging::new()?;
    let file = staging.0.join("package");
    let done = Command::new("curl").args(["-fsSL", "--proto", "=https", "--proto-redir", "=https", "--max-time", "120", "--max-filesize", &MAX_PACKAGE.to_string(), "-w", "%{url_effective}", "-o"]).arg(&file).arg("--").arg(&address).stderr(std::process::Stdio::null()).output();
    let Some(done) = done.ok().filter(|d| d.status.success() && file.is_file()) else { return Err("The extension could not be downloaded.".into()); };
    let mut package = prepare(staging, &file, id, link.trim())?;
    package.extension.package = file_name(&String::from_utf8_lossy(&done.stdout));
    Ok(package)
}

fn file_name(address: &str) -> String { url::Url::parse(address.trim()).ok().and_then(|url| url.path_segments()?.next_back().map(str::to_string)).unwrap_or_default().chars().take(200).collect() }

/// Ask the store for the name of its newest package, without downloading it.
fn newest_package(source: &str) -> Option<String> {
    let (address, _) = package_address(source).ok()?;
    let done = Command::new("curl").args(["-fsSIL", "--proto", "=https", "--proto-redir", "=https", "--max-time", "30", "-o", "/dev/null", "-w", "%{url_effective}", "--"]).arg(&address).stderr(std::process::Stdio::null()).output().ok()?;
    Some(file_name(&String::from_utf8_lossy(&done.stdout))).filter(|name| done.status.success() && !name.is_empty())
}

/// Newer versions of what came from a store. Takes a while: not for the main thread.
pub fn find_updates(list: Vec<Extension>, mut found: impl FnMut(Package)) {
    for extension in list {
        if extension.source.is_empty() || newest_package(&extension.source).is_none_or(|name| name == extension.package) { continue; }
        if let Ok(package) = prepare_link(&extension.source) { if package.extension.id == extension.id { found(package); } else { discard(&package); } }
    }
}

/// True once a day.
pub fn updates_are_due() -> bool {
    let Some(file) = folder().map(|dir| dir.join(".checked")) else { return false; };
    let recent = fs::metadata(&file).and_then(|m| m.modified()).ok().and_then(|at| at.elapsed().ok()).is_some_and(|age| age.as_secs() < 24 * 3600);
    !recent && fs::write(file, "").is_ok()
}

pub fn prepare_path(path: &Path) -> Result<Package, String> { prepare(Staging::new()?, path, None, "") }

/// A folder that disappears again unless the package is installed.
struct Staging(PathBuf);
impl Staging {
    fn new() -> Result<Self, String> {
        let dir = folder().ok_or("There is no folder for extensions.")?.join(format!(".new-{}", crate::profiles::new_id()));
        fs::create_dir_all(&dir).map_err(|e| format!("The extension could not be saved: {e}"))?;
        Ok(Self(dir))
    }
}
impl Drop for Staging { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }

fn prepare(staging: Staging, from: &Path, id: Option<String>, source: &str) -> Result<Package, String> {
    let content = staging.0.join("content");
    if from.is_dir() {
        copy_folder(from, &content, &mut 0).map_err(|e| format!("The folder could not be read: {e}"))?;
    } else {
        if fs::metadata(from).map_or(0, |m| m.len()) > MAX_PACKAGE { return Err("This extension is too large.".into()); }
        let mut bytes = Vec::new();
        fs::File::open(from).and_then(|mut file| file.read_to_end(&mut bytes)).map_err(|e| format!("The file could not be read: {e}"))?;
        let zip = zip_part(&bytes).ok_or("This file is not an extension.")?;
        let archive = staging.0.join("package.zip");
        fs::write(&archive, zip).map_err(|e| e.to_string())?;
        // Refuses paths that lead outside the folder. Exit code 1 means warnings only.
        let done = Command::new("unzip").args(["-q", "-o"]).arg(&archive).arg("-d").arg(&content).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
        if !done.is_ok_and(|s| matches!(s.code(), Some(0 | 1))) { return Err("This file is damaged or not an extension.".into()); }
        drop_links(&content).map_err(|e| e.to_string())?;
    }
    // Archives often hold one folder with everything in it.
    let mut root = content.clone();
    if !root.join("manifest.json").is_file() {
        let folders: Vec<PathBuf> = fs::read_dir(&content).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.join("manifest.json").is_file()).collect();
        let [only] = folders.as_slice() else { return Err("This is not an extension: it has no manifest.json.".into()); };
        root = only.clone();
    }
    let extension = Extension { source: source.into(), ..describe(&root, id)? };
    // Out of the staging folder, which is deleted now.
    let ready = staging.0.with_extension("ready");
    fs::rename(&root, &ready).map_err(|e| e.to_string())?;
    Ok(Package { folder: ready, extension })
}

/// Chrome's packages are ZIP files behind a signature.
fn zip_part(bytes: &[u8]) -> Option<&[u8]> {
    let number = |at: usize| bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let start = match (bytes.get(..4)?, number(4)) {
        (b"Cr24", Some(3)) => number(8)?.checked_add(12)?,
        (b"Cr24", Some(2)) => number(8)?.checked_add(number(12)?)?.checked_add(16)?,
        _ => 0,
    };
    bytes.get(start..).filter(|rest| rest.starts_with(b"PK"))
}

/// A link could make the extension read files outside its folder.
fn drop_links(dir: &Path) -> std::io::Result<()> {
    for entry in fs::read_dir(dir)?.flatten() {
        let kind = entry.file_type()?;
        if kind.is_symlink() { fs::remove_file(entry.path())?; } else if kind.is_dir() { drop_links(&entry.path())?; }
    }
    Ok(())
}

pub fn copy_folder(from: &Path, to: &Path, size: &mut u64) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)?.flatten() {
        let (kind, target) = (entry.file_type()?, to.join(entry.file_name()));
        if entry.file_name() == ".git" || entry.file_name() == "node_modules" { continue; }
        if kind.is_dir() { copy_folder(&entry.path(), &target, size)?; }
        else if kind.is_file() {
            *size += fs::copy(entry.path(), target)?;
            if *size > MAX_PACKAGE * 3 { return Err(std::io::Error::other("it is too large")); }
        }
    }
    Ok(())
}

/// Chrome allows comments in manifests; JSON does not.
pub fn read_json(path: &Path) -> Option<Value> {
    let text = fs::read_to_string(path).ok()?;
    let text = text.trim_start_matches('\u{feff}');
    serde_json::from_str(text).ok().or_else(|| serde_json::from_str(&text.lines().filter(|line| !line.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n")).ok())
}

fn describe(root: &Path, id: Option<String>) -> Result<Extension, String> {
    let manifest = read_json(&root.join("manifest.json")).ok_or("The manifest.json of this extension cannot be read.")?;
    let text = |key: &str| localized(root, &manifest, manifest.get(key).and_then(Value::as_str).unwrap_or(""));
    let name: String = text("name").chars().filter(|c| !c.is_control()).take(80).collect();
    if name.trim().is_empty() || !matches!(manifest.get("manifest_version").and_then(Value::as_u64), Some(2 | 3)) { return Err("This is not a browser extension that Patina can run.".into()); }
    let strings = |key: &str| -> Vec<String> { manifest.get(key).and_then(Value::as_array).into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect() };
    let (mut hosts, permissions): (Vec<String>, Vec<String>) = strings("permissions").into_iter().partition(|p| p.contains("://") || p == "<all_urls>");
    hosts.extend(strings("host_permissions"));
    for script in manifest.get("content_scripts").and_then(Value::as_array).into_iter().flatten() {
        hosts.extend(script.get("matches").and_then(Value::as_array).into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)));
    }
    hosts.sort();
    hosts.dedup();
    let own = ["browser_specific_settings", "applications"].iter().find_map(|key| manifest.get(key)?.get("gecko")?.get("id")?.as_str()).unwrap_or(&name);
    Ok(Extension {
        id: id.unwrap_or_else(|| stable_id(own)), name, version: text("version").chars().take(40).collect(), description: text("description").chars().take(300).collect(),
        enabled: true, permissions, hosts, ..Default::default()
    })
}

/// The same extension gets the same id each time, so installing it again updates it.
fn stable_id(name: &str) -> String {
    let hash = |seed: u64| name.bytes().fold(seed, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    format!("{:016x}{:016x}", hash(0xcbf2_9ce4_8422_2325), hash(0x8422_2325_cbf2_9ce4))
}

/// `__MSG_name__` stands for a text in the extension's own translations.
fn localized(root: &Path, manifest: &Value, text: &str) -> String {
    let Some(key) = text.strip_prefix("__MSG_").and_then(|rest| rest.strip_suffix("__")) else { return text.to_string(); };
    let language = manifest.get("default_locale").and_then(Value::as_str).filter(|l| l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')).unwrap_or("en");
    let messages = read_json(&root.join("_locales").join(language).join("messages.json"));
    messages.as_ref().and_then(Value::as_object).and_then(|all| all.iter().find(|(name, _)| name.eq_ignore_ascii_case(key))).and_then(|(_, v)| v.get("message")?.as_str()).unwrap_or(key).to_string()
}

/// Move a package to its place and put it on the list. Replaces an older version.
pub fn install(package: Package) -> Result<Extension, String> {
    let mut new = package.extension;
    let target = folder().filter(|_| valid_id(&new.id)).ok_or("This extension cannot be installed.")?.join(&new.id);
    let _ = fs::remove_dir_all(&target);
    fs::rename(&package.folder, &target).map_err(|e| format!("The extension could not be saved: {e}"))?;
    update(|list| match list.iter_mut().find(|e| e.id == new.id) {
        Some(old) => { new.hidden = old.hidden; new.enabled = old.enabled; *old = new.clone(); }
        None => list.push(new.clone()),
    })?;
    Ok(new)
}

pub fn discard(package: &Package) { let _ = fs::remove_dir_all(&package.folder); }

pub fn remove(id: &str) -> Result<(), String> {
    if !valid_id(id) { return Ok(()); }
    if let Some(dir) = folder() { let _ = fs::remove_dir_all(dir.join(id)); }
    update(|list| list.retain(|e| e.id != id))
}

/// Delete what the extensions of a profile saved. WebKit keeps that outside the profile's folder.
pub fn forget_data(store: Option<[u8; 16]>) {
    let Some(webkit) = dirs::home_dir().map(|home| home.join("Library/WebKit")).filter(|_| cfg!(target_os = "macos")) else { return; };
    let hex: Option<String> = store.map(|id| id.iter().map(|b| format!("{b:02x}")).collect());
    for app in ["patina", "com.patina.browser"] {
        for entry in fs::read_dir(webkit.join(app).join("WebExtensions")).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().replace('-', "").to_ascii_lowercase();
            if name == hex.as_deref().unwrap_or("default") { let _ = fs::remove_dir_all(entry.path()); }
        }
    }
}

/// Left behind when Patina was closed during an installation.
pub fn sweep() {
    for entry in folder().and_then(|dir| fs::read_dir(dir).ok()).into_iter().flatten().flatten() {
        if entry.file_name().to_string_lossy().starts_with(".new-") { let _ = fs::remove_dir_all(entry.path()); }
    }
}

/// What an extension may do, in plain words, for the question before installing it.
pub fn explain(permissions: &[String], hosts: &[String]) -> String {
    let mut lines = Vec::new();
    let everywhere = hosts.iter().any(|h| h == "<all_urls>" || h.starts_with("*://*/") || h.starts_with("https://*/") || h.starts_with("http://*/"));
    if everywhere { lines.push("• Read and change everything on all websites".to_string()); }
    else if !hosts.is_empty() {
        let mut names: Vec<&str> = hosts.iter().map(|h| h.split("://").last().unwrap_or(h).split('/').next().unwrap_or(h).trim_start_matches("*.")).collect();
        names.sort_unstable();
        names.dedup();
        let more = names.len().saturating_sub(6);
        lines.push(format!("• Read and change {}{}", names[..names.len().min(6)].join(", "), if more > 0 { format!(" and {more} more") } else { String::new() }));
    }
    for (name, text) in [("tabs", "See the addresses of your tabs"), ("cookies", "Read and change cookies"), ("webNavigation", "See which pages you open"), ("webRequest", "See what websites load"),
        ("declarativeNetRequest", "Block content on pages"), ("clipboardWrite", "Change what you copy"), ("nativeMessaging", "Talk to other apps"), ("scripting", "Run scripts on the sites above")] {
        if permissions.iter().any(|p| p == name) { lines.push(format!("• {text}")); }
    }
    if lines.is_empty() { "It asks for no special permissions.".into() } else { format!("It may:\n{}", lines.join("\n")) }
}

// ----- user scripts -----------------------------------------------------------------------

/// A `.js` file with the usual `==UserScript==` header, or without one: then it runs everywhere.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct UserScript { pub code: String, pub name: String, matches: Vec<String>, includes: Vec<String>, excludes: Vec<String>, pub at_start: bool, helpers: bool }

pub fn user_scripts() -> Vec<UserScript> {
    let Some(entries) = folder().and_then(|dir| fs::read_dir(dir).ok()) else { return Vec::new(); };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "js")).collect();
    paths.sort();
    paths.into_iter().filter_map(|p| fs::read_to_string(p).ok()).map(UserScript::parse).collect()
}

impl UserScript {
    pub fn parse(code: String) -> Self {
        let mut script = Self::default();
        let header = code.split_once("==UserScript==").and_then(|(_, rest)| rest.split_once("==/UserScript==")).map_or("", |(header, _)| header);
        for line in header.lines() {
            let Some((key, value)) = line.trim().trim_start_matches('/').trim().strip_prefix('@').map(|line| line.split_once(char::is_whitespace).unwrap_or((line, ""))) else { continue; };
            let value = value.trim().to_string();
            match key {
                "name" => script.name = value,
                "match" => script.matches.push(value),
                "include" => script.includes.push(value),
                "exclude" | "exclude-match" => script.excludes.push(value),
                "run-at" => script.at_start = value == "document-start",
                "grant" => script.helpers |= value != "none",
                _ => {}
            }
        }
        script.code = code;
        script
    }

    pub fn runs_on(&self, url: &str) -> bool {
        let everywhere = self.matches.is_empty() && self.includes.is_empty();
        (everywhere || self.matches.iter().any(|p| matches_pattern(p, url)) || self.includes.iter().any(|p| glob(p, url))) && !self.excludes.iter().any(|p| glob(p, url) || matches_pattern(p, url))
    }

    /// The code in a function of its own, with the helpers many scripts expect.
    pub fn wrapped(&self) -> String {
        if !self.helpers && self.name.is_empty() { return self.code.clone(); }
        const HELPERS: &str = "const unsafeWindow=window,GM_info={script:{name:NAME},scriptHandler:'Patina'},K='patina:'+NAME+':',\
GM_addStyle=c=>{const s=document.createElement('style');s.textContent=c;(document.head||document.documentElement).append(s);return s},\
GM_getValue=(k,d)=>{try{const v=localStorage.getItem(K+k);return v===null?d:JSON.parse(v)}catch(_){return d}},\
GM_setValue=(k,v)=>{try{localStorage.setItem(K+k,JSON.stringify(v))}catch(_){}},GM_deleteValue=k=>{try{localStorage.removeItem(K+k)}catch(_){}},\
GM_listValues=()=>{try{return Object.keys(localStorage).filter(k=>k.startsWith(K)).map(k=>k.slice(K.length))}catch(_){return[]}},\
GM_openInTab=u=>window.open(u,'_blank'),GM_registerMenuCommand=()=>{},GM_log=console.log,\
GM={info:GM_info,addStyle:async c=>GM_addStyle(c),getValue:async(k,d)=>GM_getValue(k,d),setValue:async(k,v)=>GM_setValue(k,v),deleteValue:async k=>GM_deleteValue(k),listValues:async()=>GM_listValues(),openInTab:async u=>GM_openInTab(u)};";
        format!("(()=>{{{}\n{}\n}})();", HELPERS.replace("NAME", &script_json(&self.name)), self.code)
    }
}

/// Scripts that have to run before the page does. They are added to every page, so each checks
/// the address itself.
pub fn start_script(scripts: &[UserScript]) -> Option<String> {
    let list: Vec<String> = scripts.iter().filter(|s| s.at_start).map(|s| {
        let regex = |patterns: &[String], translate: fn(&str) -> Option<String>| patterns.iter().filter_map(|p| translate(p)).collect::<Vec<_>>();
        let mut on = regex(&s.matches, pattern_regex);
        on.extend(regex(&s.includes, |p| Some(glob_regex(p))));
        let off = regex(&s.excludes, |p| Some(pattern_regex(p).unwrap_or_else(|| glob_regex(p))));
        format!("if(M({},{},{}))try{{{}\n}}catch(e){{console.error(e)}}", script_json(&on), script_json(&off), s.matches.is_empty() && s.includes.is_empty(), s.wrapped())
    }).collect();
    (!list.is_empty()).then(|| format!("(()=>{{if(!/^https?:$/.test(location.protocol))return;const T=l=>l.some(r=>new RegExp(r).test(location.href)),M=(on,off,all)=>(all||T(on))&&!T(off);{}}})();", list.join("\n")))
}

/// `*://*.example.com/path*`
fn matches_pattern(pattern: &str, url: &str) -> bool {
    if pattern == "<all_urls>" || pattern == "*" { return crate::view::is_web(url); }
    let (Some((scheme, rest)), Some((real_scheme, real_rest))) = (pattern.split_once("://"), url.split_once("://")) else { return false; };
    let ((host, path), (real_host, real_path)) = (rest.split_once('/').unwrap_or((rest, "")), real_rest.split_once('/').unwrap_or((real_rest, "")));
    let real_host = real_host.rsplit('@').next().unwrap_or("");
    let real_name = real_host.split(':').next().unwrap_or("");
    (scheme == real_scheme || scheme == "*" && matches!(real_scheme, "http" | "https"))
        && match host.strip_prefix("*.") { Some(parent) => real_name == parent || real_name.ends_with(&format!(".{parent}")), None => host == "*" || host == real_name || host == real_host }
        && glob(path, real_path.split('#').next().unwrap_or(""))
}

fn glob(pattern: &str, text: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or("");
    let Some(mut rest) = text.strip_prefix(first) else { return false; };
    let mut parts: Vec<&str> = parts.collect();
    let Some(last) = parts.pop() else { return rest.is_empty(); };
    for part in parts { match rest.find(part) { Some(at) => rest = &rest[at + part.len()..], None => return false } }
    rest.ends_with(last)
}

fn glob_regex(pattern: &str) -> String {
    let mut out = String::from("^");
    for c in pattern.chars() { match c { '*' => out.push_str(".*"), c if c.is_ascii_punctuation() => { out.push('\\'); out.push(c); } c => out.push(c) } }
    out.push('$');
    out
}

fn pattern_regex(pattern: &str) -> Option<String> {
    if pattern == "<all_urls>" || pattern == "*" { return Some("^https?:".into()); }
    let (scheme, rest) = pattern.split_once("://")?;
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let inner = |text: &str| { let regex = glob_regex(text); regex[1..regex.len() - 1].to_string() };
    let host = match host.strip_prefix("*.") { Some(parent) => format!("([^/]+\\.)?{}", inner(parent)), None if host == "*" => "[^/]+".into(), None => inner(host) };
    Some(format!("^{}:\\/\\/{host}(:\\d+)?\\/{}(#.*)?$", if scheme == "*" { "https?".into() } else { inner(scheme) }, inner(path)))
}

/// For Settings and the Extensions page. `problems` comes from the engine.
pub fn page_data(problems: &std::collections::HashMap<String, String>, icon: impl Fn(&str) -> Option<String>) -> Value {
    installed().into_iter().map(|e| json!({
        "id": e.id, "name": e.name, "version": e.version, "description": e.description, "enabled": e.enabled, "hidden": e.hidden, "store": !e.source.is_empty(), "waiting": e.waiting,
        "problem": problems.get(&e.id), "icon": icon(&e.id),
    })).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_links_lead_to_packages() {
        let id = "cjpalhdlnbpafiamejdnhcphjbkeiagm";
        for link in [id.to_string(), format!("https://chromewebstore.google.com/detail/some-name/{id}?hl=en"), format!("https://chrome.google.com/webstore/detail/{id}")] {
            let (address, found) = package_address(&link).unwrap();
            assert!(address.starts_with("https://clients2.google.com/") && address.contains(id) && found.as_deref() == Some(id));
        }
        assert_eq!(package_address("https://addons.mozilla.org/en-US/firefox/addon/darkreader/").unwrap().0, "https://addons.mozilla.org/firefox/downloads/latest/darkreader/latest.xpi");
        assert!(package_address("https://x.example/a.zip").is_ok());
        for bad in ["", "cats", "http://x.example/a.zip", "https://x.example/", "https://chromewebstore.google.com/category", "https://addons.mozilla.org/firefox/addon/", "file:///a.zip"] { assert!(package_address(bad).is_err(), "{bad}"); }
    }

    #[test]
    fn chrome_packages_are_unwrapped() {
        assert_eq!(zip_part(b"PK\x03\x04rest"), Some(&b"PK\x03\x04rest"[..]));
        assert_eq!(zip_part(b"Cr24\x03\0\0\0\x02\0\0\0xxPK\x03\x04"), Some(&b"PK\x03\x04"[..]));
        assert_eq!(zip_part(b"Cr24\x02\0\0\0\x01\0\0\0\x02\0\0\0xyyPK"), Some(&b"PK"[..]));
        for bad in [&b""[..], b"PK"[..1].as_ref(), b"Cr24", b"Cr24\x03\0\0\0\xff\xff\xff\xff", b"<html>"] { assert_eq!(zip_part(bad), None); }
    }

    #[test]
    fn folders_are_checked_and_installed() {
        let _alone = crate::settings::SHARED_FOLDER.lock().unwrap_or_else(|error| error.into_inner());
        let from = std::env::temp_dir().join(format!("patina-ext-{}", crate::profiles::new_id()));
        fs::create_dir_all(from.join("_locales/en")).unwrap();
        assert!(prepare_path(&from).unwrap_err().contains("manifest.json"));
        fs::write(from.join("_locales/en/messages.json"), r#"{"appname":{"message":"Nice"}}"#).unwrap();
        fs::write(from.join("manifest.json"), "// hello\n{\"manifest_version\":3,\"name\":\"__MSG_appName__\",\"version\":\"1.2\",\"default_locale\":\"en\",\"permissions\":[\"tabs\",\"https://a.com/*\"],\"content_scripts\":[{\"matches\":[\"*://*.b.org/*\"]}]}").unwrap();
        let package = prepare_path(&from).unwrap();
        assert_eq!((package.extension.name.as_str(), package.extension.version.as_str()), ("Nice", "1.2"));
        assert_eq!((package.extension.permissions.clone(), package.extension.hosts.clone()), (vec!["tabs".to_string()], vec!["*://*.b.org/*".to_string(), "https://a.com/*".to_string()]));
        let done = install(package).unwrap();
        assert!(valid_id(&done.id) && folder().unwrap().join(&done.id).join("manifest.json").is_file());
        update(|list| list[0].hidden = true).unwrap();
        install(prepare_path(&from).unwrap()).unwrap();
        assert!(installed().len() == 1 && installed()[0].hidden, "an update keeps choices");
        remove(&done.id).unwrap();
        assert!(installed().is_empty() && !folder().unwrap().join(&done.id).exists());
        assert!(fs::read_dir(folder().unwrap()).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().starts_with(".new-")), "leftovers");
        let _ = fs::remove_dir_all(from);
        let _ = fs::remove_dir_all(crate::patina_config_dir().unwrap());
    }

    #[test]
    fn permissions_are_explained() {
        assert!(explain(&["tabs".into()], &["<all_urls>".into()]).contains("all websites"));
        assert!(explain(&[], &["*://*.b.org/*".into(), "https://b.org/x".into()]).ends_with("Read and change b.org"));
        assert!(explain(&["storage".into()], &[]).contains("no special"));
    }

    #[test]
    fn user_scripts_run_where_they_say() {
        let plain = UserScript::parse("alert(1)".into());
        assert!(plain.runs_on("https://any.example/") && plain.wrapped() == "alert(1)");
        let script = UserScript::parse("// ==UserScript==\n// @name  My \"x\"\n// @match *://*.example.com/docs/*\n// @include https://other.org/*/end\n// @exclude *secret*\n// @run-at document-start\n// @grant GM_addStyle\n// ==/UserScript==\ncode()".into());
        assert_eq!((script.name.as_str(), script.at_start), ("My \"x\"", true));
        for good in ["https://example.com/docs/", "http://a.example.com:8080/docs/x?y#z", "https://other.org/a/b/end"] { assert!(script.runs_on(good), "{good}"); }
        for bad in ["https://example.com/", "https://notexample.com/docs/", "https://example.com/docs/secret", "https://evil.com/?https://example.com/docs/", "ftp://example.com/docs/", "https://other.org/end"] { assert!(!script.runs_on(bad), "{bad}"); }
        assert!(script.wrapped().contains("GM_addStyle") && start_script(&[script.clone()]).is_some() && start_script(&[plain]).is_none());
        assert_eq!(pattern_regex("*://*.example.com/a*").unwrap(), r"^https?:\/\/([^/]+\.)?example\.com(:\d+)?\/a.*(#.*)?$");
        assert!(glob("a*b*c", "a--b--c") && !glob("a*b", "acd") && glob("*", "") && !glob("abc", "abcd") && !glob("a*a", "a"));
    }
}
