//! Stand-in for `webext.rs` where WebKit's extension engine does not exist.
use crate::{extensions::Extension, view::UserEvent};
use std::collections::HashMap;
use winit::event_loop::EventLoopProxy;

pub fn available() -> bool { false }
pub fn start(_: &EventLoopProxy<UserEvent>) {}
pub fn is_extension_page(_: &str) -> bool { false }
pub fn load(_: &Extension) {}
pub fn unload(_: &str) {}
pub fn forget(_: &str) {}
pub fn is_active() -> bool { false }
pub fn opened(_: u64, _: u64) {}
pub fn answer(_: u64, _: bool) {}
pub fn click(_: &str, _: &wry::WebView, _: (f64, f64, f64, f64)) {}
pub fn options_page(_: &str) -> Option<String> { None }
pub fn button(_: &str) -> Option<(String, String, String, bool)> { None }
pub fn icon(_: &str) -> Option<String> { None }
pub fn problems() -> HashMap<String, String> { HashMap::new() }
