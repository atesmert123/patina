//! Bundled app icon styles.
use winit::window::Icon;

pub const STYLES: &[&str] = &[
    "patina_bare",
    "patina_circle_blurple",
    "patina_circle_fuchsia",
    "patina_circle_green",
    "patina_circle_yellow",
    "patina_discord",
    "patina_discord_dark",
    "patina_ink",
    "patina_night",
    "patina_rust",
    "patina_rust_dark",
    "patina_rust_patina",
    "patina_solid",
    "patina_sticker",
    "patina_verdigris",
];

fn rgba(style: &str) -> &'static [u8] {
    match style {
        "patina_circle_blurple" => include_bytes!("../assets/patina_styles/patina_circle_blurple.rgba"),
        "patina_circle_fuchsia" => include_bytes!("../assets/patina_styles/patina_circle_fuchsia.rgba"),
        "patina_circle_green" => include_bytes!("../assets/patina_styles/patina_circle_green.rgba"),
        "patina_circle_yellow" => include_bytes!("../assets/patina_styles/patina_circle_yellow.rgba"),
        "patina_discord" => include_bytes!("../assets/patina_styles/patina_discord.rgba"),
        "patina_discord_dark" => include_bytes!("../assets/patina_styles/patina_discord_dark.rgba"),
        "patina_ink" => include_bytes!("../assets/patina_styles/patina_ink.rgba"),
        "patina_night" => include_bytes!("../assets/patina_styles/patina_night.rgba"),
        "patina_rust" => include_bytes!("../assets/patina_styles/patina_rust.rgba"),
        "patina_rust_dark" => include_bytes!("../assets/patina_styles/patina_rust_dark.rgba"),
        "patina_rust_patina" => include_bytes!("../assets/patina_styles/patina_rust_patina.rgba"),
        "patina_solid" => include_bytes!("../assets/patina_styles/patina_solid.rgba"),
        "patina_sticker" => include_bytes!("../assets/patina_styles/patina_sticker.rgba"),
        "patina_verdigris" => include_bytes!("../assets/patina_styles/patina_verdigris.rgba"),
        _ => include_bytes!("../assets/patina_styles/patina_bare.rgba"),
    }
}

#[cfg(target_os = "macos")]
pub fn icns(style: &str) -> &'static [u8] {
    match style {
        "patina_circle_blurple" => include_bytes!("../assets/patina_styles/patina_circle_blurple.icns"),
        "patina_circle_fuchsia" => include_bytes!("../assets/patina_styles/patina_circle_fuchsia.icns"),
        "patina_circle_green" => include_bytes!("../assets/patina_styles/patina_circle_green.icns"),
        "patina_circle_yellow" => include_bytes!("../assets/patina_styles/patina_circle_yellow.icns"),
        "patina_discord" => include_bytes!("../assets/patina_styles/patina_discord.icns"),
        "patina_discord_dark" => include_bytes!("../assets/patina_styles/patina_discord_dark.icns"),
        "patina_ink" => include_bytes!("../assets/patina_styles/patina_ink.icns"),
        "patina_night" => include_bytes!("../assets/patina_styles/patina_night.icns"),
        "patina_rust" => include_bytes!("../assets/patina_styles/patina_rust.icns"),
        "patina_rust_dark" => include_bytes!("../assets/patina_styles/patina_rust_dark.icns"),
        "patina_rust_patina" => include_bytes!("../assets/patina_styles/patina_rust_patina.icns"),
        "patina_solid" => include_bytes!("../assets/patina_styles/patina_solid.icns"),
        "patina_sticker" => include_bytes!("../assets/patina_styles/patina_sticker.icns"),
        "patina_verdigris" => include_bytes!("../assets/patina_styles/patina_verdigris.icns"),
        _ => include_bytes!("../assets/patina_styles/patina_bare.icns"),
    }
}

fn preview_png(style: &str) -> &'static [u8] {
    match style {
        "patina_circle_blurple" => include_bytes!("../assets/patina_styles/patina_circle_blurple_64.png"),
        "patina_circle_fuchsia" => include_bytes!("../assets/patina_styles/patina_circle_fuchsia_64.png"),
        "patina_circle_green" => include_bytes!("../assets/patina_styles/patina_circle_green_64.png"),
        "patina_circle_yellow" => include_bytes!("../assets/patina_styles/patina_circle_yellow_64.png"),
        "patina_discord" => include_bytes!("../assets/patina_styles/patina_discord_64.png"),
        "patina_discord_dark" => include_bytes!("../assets/patina_styles/patina_discord_dark_64.png"),
        "patina_ink" => include_bytes!("../assets/patina_styles/patina_ink_64.png"),
        "patina_night" => include_bytes!("../assets/patina_styles/patina_night_64.png"),
        "patina_rust" => include_bytes!("../assets/patina_styles/patina_rust_64.png"),
        "patina_rust_dark" => include_bytes!("../assets/patina_styles/patina_rust_dark_64.png"),
        "patina_rust_patina" => include_bytes!("../assets/patina_styles/patina_rust_patina_64.png"),
        "patina_solid" => include_bytes!("../assets/patina_styles/patina_solid_64.png"),
        "patina_sticker" => include_bytes!("../assets/patina_styles/patina_sticker_64.png"),
        "patina_verdigris" => include_bytes!("../assets/patina_styles/patina_verdigris_64.png"),
        _ => include_bytes!("../assets/patina_styles/patina_bare_64.png"),
    }
}

pub fn window_icon(style: &str) -> Icon {
    Icon::from_rgba(rgba(style).to_vec(), 64, 64).expect("bundled icons are 64x64 RGBA")
}

/// `data:` address of a style's preview picture.
pub fn preview_url(style: &str) -> String {
    format!("data:image/png;base64,{}", base64(preview_png(style)))
}

fn label(style: &str) -> String {
    style.trim_start_matches("patina_").replace('_', " ")
}

/// The previews never change, and encoding them is wasteful to repeat for every new tab.
pub fn options_json() -> &'static str {
    static JSON: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    JSON.get_or_init(|| {
        let list: Vec<_> = STYLES.iter().map(|id| serde_json::json!({ "id": id, "name": label(id), "url": preview_url(id) })).collect();
        crate::view::script_json(&list)
    })
}

/// Buttons for the icon picker in Settings.
pub fn picker_html(selected: &str) -> String {
    STYLES
        .iter()
        .map(|id| {
            let class = if *id == selected { "icon-choice selected" } else { "icon-choice" };
            let name = label(id);
            format!(
                r#"<button type="button" class="{class}" data-icon="{id}" title="{name}" aria-label="Use {name} icon" onclick="selectIcon('{id}')" style="background-image:url({})"></button>"#,
                preview_url(id)
            )
        })
        .collect()
}

pub fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16) | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8) | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            out.push(if i <= chunk.len() { TABLE[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn base64_matches_the_standard() {
        for (input, expected) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foobar", "Zm9vYmFy")] {
            assert_eq!(base64(input.as_bytes()), expected);
        }
    }
    #[test]
    fn every_style_has_a_window_icon() {
        for style in STYLES { window_icon(style); }
    }
}
