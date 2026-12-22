//! Fitting extensions made for Chrome and Firefox to WebKit: a small script with stand-ins for
//! missing parts of the API runs before their own scripts. Only the installed copy is changed.
use serde_json::{json, Value};
use std::{fs, path::Path};

const FILE: &str = "patina-compat.js";
const SCRIPT: &str = include_str!("compat.js");
/// Longer pages are left alone.
const MAX_PAGE: u64 = 4_000_000;

/// Safe to run again: an extension that has been fitted only gets the newest script.
pub fn fit(root: &Path) -> Result<(), String> {
    let file = root.join(FILE);
    if fs::read_to_string(&file).is_ok_and(|now| now == SCRIPT) { return Ok(()); }
    let fitted = file.is_file();
    if !fitted {
        let path = root.join("manifest.json");
        if let Some(mut manifest) = crate::extensions::read_json(&path) {
            if fit_background(root, &mut manifest)? { fs::write(&path, serde_json::to_vec_pretty(&manifest).unwrap_or_default()).map_err(|e| e.to_string())?; }
        }
        fit_pages(root, 0);
    }
    // Last, so that a run that was cut short is done again.
    fs::write(file, SCRIPT).map_err(|e| e.to_string())
}

/// True if the manifest has changed.
fn fit_background(root: &Path, manifest: &mut Value) -> Result<bool, String> {
    let Some(background) = manifest.get_mut("background").and_then(Value::as_object_mut) else { return Ok(false); };
    let mut changed = false;
    if let Some(scripts) = background.get_mut("scripts").and_then(Value::as_array_mut) {
        if !scripts.iter().any(|s| s == FILE) { scripts.insert(0, json!(FILE)); changed = true; }
    }
    let module = background.get("type").and_then(Value::as_str) == Some("module");
    if let Some(worker) = background.get("service_worker").and_then(Value::as_str).map(|w| w.trim_start_matches("./").trim_start_matches('/').to_string()) {
        // Beside the original, so that its relative addresses still lead to the same files.
        let (folder, name) = worker.rsplit_once('/').map_or(("", worker.as_str()), |(folder, name)| (folder, name));
        let plain = |text: &str| !text.split('/').any(|part| part == "..") && !text.contains(['\\', '\0']);
        if !name.starts_with("patina-worker") && plain(&worker) && root.join(&worker).is_file() {
            let (compat, name) = (json!(format!("/{FILE}")), json!(format!("./{name}")));
            let code = if module { format!("import {compat};\nimport {name};\n") } else { format!("importScripts({compat});\nimportScripts({name});\n") };
            let new = if folder.is_empty() { "patina-worker.js".to_string() } else { format!("{folder}/patina-worker.js") };
            fs::write(root.join(&new), code).map_err(|e| e.to_string())?;
            background.insert("service_worker".into(), json!(new));
            changed = true;
        }
    }
    Ok(changed)
}

fn fit_pages(dir: &Path, depth: usize) {
    if depth > 12 { return; }
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let (path, Ok(kind)) = (entry.path(), entry.file_type()) else { continue; };
        if kind.is_dir() { fit_pages(&path, depth + 1); continue; }
        let page = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"));
        if !kind.is_file() || !page || entry.metadata().map_or(true, |m| m.len() > MAX_PAGE) { continue; }
        if let Some(text) = fs::read_to_string(&path).ok().and_then(|text| with_script(&text)) { let _ = fs::write(&path, text); }
    }
}

/// The page with the script first in its head.
fn with_script(page: &str) -> Option<String> {
    if page.contains(FILE) { return None; }
    let lower = page.to_ascii_lowercase();
    let after = |tag: &str| {
        let start = lower.match_indices(tag).map(|(at, _)| at).find(|at| matches!(lower.as_bytes().get(at + tag.len()), Some(b'>' | b' ' | b'\n' | b'\r' | b'\t')))?;
        Some(start + lower[start..].find('>')? + 1)
    };
    let at = after("<head").or_else(|| after("<html")).or_else(|| after("<!doctype")).unwrap_or(0);
    Some(format!("{}<script src=\"/{FILE}\"></script>{}", &page[..at], &page[at..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_comes_first() {
        let tag = "<script src=\"/patina-compat.js\"></script>";
        assert_eq!(with_script("<!DOCTYPE html><html><HEAD lang=a><title>x</title>").unwrap(), format!("<!DOCTYPE html><html><HEAD lang=a>{tag}<title>x</title>"));
        assert_eq!(with_script("<!doctype html><header>x</header>").unwrap(), format!("<!doctype html>{tag}<header>x</header>"));
        assert_eq!(with_script("é<script>").unwrap(), format!("{tag}é<script>"));
        assert!(with_script(&format!("<head>{tag}")).is_none());
    }

    #[test]
    fn extensions_are_fitted_once() {
        let root = std::env::temp_dir().join(format!("patina-compat-{}", crate::profiles::new_id()));
        fs::create_dir_all(root.join("js")).unwrap();
        fs::write(root.join("js/back.js"), "1").unwrap();
        fs::write(root.join("p.html"), "<head></head>").unwrap();
        fs::write(root.join("manifest.json"), r#"{"background":{"service_worker":"/js/back.js","scripts":["js/back.js"]}}"#).unwrap();
        fit(&root).unwrap();
        fs::write(root.join(FILE), "older").unwrap();
        fit(&root).unwrap();
        let manifest: Value = serde_json::from_slice(&fs::read(root.join("manifest.json")).unwrap()).unwrap();
        assert_eq!(manifest["background"], json!({ "service_worker": "js/patina-worker.js", "scripts": [FILE, "js/back.js"] }));
        assert_eq!(fs::read_to_string(root.join("js/patina-worker.js")).unwrap(), "importScripts(\"/patina-compat.js\");\nimportScripts(\"./back.js\");\n");
        assert_eq!(fs::read_to_string(root.join("p.html")).unwrap().matches(FILE).count(), 1);
        assert_eq!(fs::read_to_string(root.join(FILE)).unwrap(), SCRIPT);
        // Never outside the extension's folder.
        let mut outside = json!({ "background": { "service_worker": "../x.js" } });
        assert!(!fit_background(&root, &mut outside).unwrap());
        fs::remove_dir_all(root).unwrap();
    }
}
