//! Themes people make themselves: a few colours and, if they like, a wallpaper.
//!
//! The colours are in the settings. A wallpaper can be megabytes, so each is a file in `themes/`
//! of the profile, and becomes the New Tab wallpaper when its theme is chosen.
use crate::{browser::Browser, pages, settings::{self, Settings}, view::script_json};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{fs, path::PathBuf};

const LIMIT: usize = 24;
/// The accent that means "use the accent of the theme".
const THEME_ACCENT: &str = "#b8d0aa";

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct CustomTheme { pub id: String, pub name: String, pub bg: String, pub fg: String, pub accent: String, pub wallpaper: bool }

pub fn valid_id(id: &str) -> bool { id.strip_prefix("custom-").is_some_and(|rest| rest.len() == 12 && rest.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())) }

impl CustomTheme {
    pub fn is_valid(&self) -> bool { valid_id(&self.id) && !self.name.trim().is_empty() && [&self.bg, &self.fg, &self.accent].iter().all(|c| pages::is_hex_color(c)) }
    fn file(&self) -> Option<PathBuf> { folder().filter(|_| valid_id(&self.id)).map(|dir| dir.join(&self.id)) }
    fn image(&self) -> Option<String> {
        if !self.wallpaper { return None; }
        fs::read_to_string(self.file()?).ok().filter(|image| image.starts_with("data:") && settings::valid_wallpaper(image))
    }
}

fn folder() -> Option<PathBuf> { crate::patina_config_dir().map(|dir| dir.join("themes")) }

/// Own themes with the colours made from them, for the pages that show a choice.
pub fn list(settings: &Settings) -> Value {
    settings.custom_themes.iter().map(|t| json!({ "id": t.id, "name": t.name, "bg": t.bg, "fg": t.fg, "accent": t.accent, "wallpaper": t.wallpaper, "palette": pages::custom_palette(t, None) })).collect()
}

/// Read what the editor or a file sent. `None` for the picture means "leave it as it is".
fn read(value: &Value) -> Result<(CustomTheme, Option<String>), String> {
    let text = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or("").trim().to_string();
    let name: String = text("name").chars().filter(|c| !c.is_control()).take(40).collect();
    let mut theme = CustomTheme { id: text("id"), name: if name.is_empty() { "My theme".into() } else { name }, bg: text("bg"), fg: text("fg"), accent: text("accent"), wallpaper: false };
    if !valid_id(&theme.id) { theme.id = format!("custom-{}", &crate::profiles::new_id()[..12]); }
    if !theme.is_valid() { return Err("This theme has no valid colors.".into()); }
    let image = value.get("image").and_then(Value::as_str).map(str::to_string);
    if image.as_ref().is_some_and(|i| !i.is_empty() && !(i.starts_with("data:image/") && settings::valid_wallpaper(i))) { return Err("This picture cannot be used.".into()); }
    Ok((theme, image))
}

impl Browser {
    pub fn theme_command(&mut self, name: &str, value: &str) {
        let result = match name {
            "theme-use" => { self.use_theme(value); Ok(None) }
            "theme-save" => self.save_theme(value, false),
            "theme-import" => self.save_theme(value, true),
            "theme-remove" => self.remove_theme(value).map(|()| Some("Theme deleted.".to_string())),
            "theme-export" => self.export_theme(value).map(Some),
            "theme-image" => {
                // Pictures are only sent to the editor when it needs one.
                let image = self.settings.custom_themes.iter().find(|t| t.id == value).and_then(CustomTheme::image).unwrap_or_default();
                self.eval_page("settings", &format!("window.themeImage&&themeImage({},{})", script_json(value), script_json(&image)));
                Ok(None)
            }
            _ => Ok(None),
        };
        match result { Ok(Some(text)) => self.feedback(true, &text), Ok(None) => {} Err(error) => self.feedback(false, &error) }
    }

    /// Switch to a theme of either kind.
    pub fn use_theme(&mut self, id: &str) {
        let custom = self.settings.custom_themes.iter().find(|t| t.id == id).cloned();
        if custom.is_none() && !crate::is_builtin_theme(id) { return; }
        let home = &self.settings.home;
        // A wallpaper that came with the last theme leaves with it; one chosen by hand stays.
        let borrowed = home.wallpaper == "custom" && self.settings.custom_themes.iter().filter(|t| t.id == home.theme).filter_map(CustomTheme::image).any(|image| image == home.custom_wallpaper_url);
        let image = custom.as_ref().and_then(CustomTheme::image);
        let home = &mut self.settings.home;
        home.theme = id.into();
        if custom.is_some() { home.toolbar_accent = THEME_ACCENT.into(); }
        if let Some(image) = image { home.wallpaper = "custom".into(); home.custom_wallpaper_url = image; }
        else if borrowed { home.wallpaper = "theme".into(); home.custom_wallpaper_url.clear(); }
        self.settings.theme = crate::theme_from(id);
        self.settings.save();
        self.eval_page("newtab", "window.__patinaThemeChanged&&window.__patinaThemeChanged()");
        self.refresh_appearance();
        self.sync_settings();
    }

    fn save_theme(&mut self, raw: &str, import: bool) -> Result<Option<String>, String> {
        let value: Value = serde_json::from_str(raw).map_err(|_| "This is not a theme file.".to_string())?;
        let (mut theme, image) = read(&value)?;
        let old = self.settings.custom_themes.iter().position(|t| t.id == theme.id && !import);
        if import { theme.id = format!("custom-{}", &crate::profiles::new_id()[..12]); }
        if old.is_none() && self.settings.custom_themes.len() >= LIMIT { return Err(format!("You can have {LIMIT} themes of your own. Delete one first.")); }
        theme.wallpaper = match (&image, old) { (Some(image), _) => !image.is_empty(), (None, Some(at)) => self.settings.custom_themes[at].wallpaper, (None, None) => false };
        // Before the picture changes, or it would look like one chosen by hand.
        if self.settings.home.theme == theme.id && image.is_some() { let fallback = if pages::is_dark(&theme.bg) { "dark" } else { "light" }; self.use_theme(fallback); }
        if let (Some(image), Some(file)) = (&image, theme.file()) {
            if image.is_empty() { let _ = fs::remove_file(&file); }
            else {
                fs::create_dir_all(file.parent().unwrap_or(&file)).map_err(|e| e.to_string()).and_then(|()| settings::write_private(&file, image.as_bytes())).map_err(|e| format!("The picture could not be saved: {e}"))?;
            }
        }
        let id = theme.id.clone();
        match old { Some(at) => self.settings.custom_themes[at] = theme, None => self.settings.custom_themes.push(theme) }
        self.use_theme(&id);
        Ok(Some(if import { "Theme added.".into() } else { "Theme saved.".into() }))
    }

    fn remove_theme(&mut self, id: &str) -> Result<(), String> {
        let Some(theme) = self.settings.custom_themes.iter().find(|t| t.id == id).cloned() else { return Ok(()); };
        if self.settings.home.theme == id { self.use_theme(if pages::is_dark(&theme.bg) { "dark" } else { "light" }); }
        self.settings.custom_themes.retain(|t| t.id != id);
        if let Some(file) = theme.file() { let _ = fs::remove_file(file); }
        self.settings.save();
        self.refresh_appearance();
        self.sync_settings();
        Ok(())
    }

    /// Everything about a theme in one file, to give to somebody else.
    fn export_theme(&self, id: &str) -> Result<String, String> {
        let theme = self.settings.custom_themes.iter().find(|t| t.id == id).ok_or("This theme no longer exists.")?;
        let data = json!({ "patina_theme": 1, "name": theme.name, "bg": theme.bg, "fg": theme.fg, "accent": theme.accent, "image": theme.image().unwrap_or_default() });
        let name: String = theme.name.chars().map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' { c } else { '-' }).collect();
        let dir = crate::view::download_dir(&self.settings).ok_or("There is no folder for downloads.")?;
        let path = (1..1000).map(|n| dir.join(if n == 1 { format!("{}.patina-theme.json", name.trim()) } else { format!("{} {n}.patina-theme.json", name.trim()) })).find(|p| !p.exists()).ok_or("There are too many copies of this theme.")?;
        fs::write(&path, serde_json::to_vec_pretty(&data).unwrap_or_default()).map_err(|e| format!("The theme could not be saved: {e}"))?;
        Ok(format!("Saved as {}.", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn themes_are_checked() {
        let good = json!({ "name": " Sea \n", "bg": "#102030", "fg": "#ffffff", "accent": "#77c6de", "image": "data:image/png;base64,QUJD" });
        let (theme, image) = read(&good).unwrap();
        assert!(theme.is_valid() && theme.name == "Sea" && image.is_some());
        for (key, bad) in [("bg", "red;}"), ("fg", ""), ("accent", "#12345é"), ("image", "https://tracker.example/x.png"), ("image", "data:text/html;base64,QUJD")] {
            let mut value = good.clone();
            value[key] = bad.into();
            assert!(read(&value).is_err(), "{key} {bad}");
        }
        for bad in ["", "custom-", "custom-../../../ab", "dark", "custom-ABCDEF012345", "custom-0123456789abc"] { assert!(!valid_id(bad), "{bad}"); }
        assert!(valid_id("custom-0123456789ab"));
    }
}
