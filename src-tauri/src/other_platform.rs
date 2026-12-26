//! Platforms Samlu doesn't ship on. Linux builds exist so the portable code
//! can be built and tested anywhere; every native behaviour here reports
//! itself unavailable instead.

use tauri::WebviewWindow;

#[derive(Clone, Debug)]
pub struct FrontmostApplication {
    pub pid: i32,
    pub bundle_id: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MicrophoneAccess {
    NotDetermined,
    Restricted,
    Denied,
    Authorized,
}

impl MicrophoneAccess {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotDetermined => "not_determined",
            Self::Restricted => "restricted",
            Self::Denied => "denied",
            Self::Authorized => "authorized",
        }
    }
}

pub fn microphone_access() -> MicrophoneAccess {
    MicrophoneAccess::Authorized
}

pub fn request_microphone_access() {}

pub fn request_accessibility_access() -> bool {
    false
}

pub fn frontmost_application() -> Option<FrontmostApplication> {
    None
}

pub fn activate_application(_pid: i32, _bundle_id: Option<&str>) -> bool {
    false
}

/// Plays `path` at `volume` (0-100).
pub fn play_sound(path: &std::path::Path, volume: u8) {
    let _ = (path, volume);
}

/// Folder holding the system alert sounds, if this platform has one.
pub fn system_sound_dir() -> Option<std::path::PathBuf> {
    None
}

/// Brings the app with `bundle_id` to the front.
pub fn activate_bundle(bundle_id: &str) -> bool {
    let _ = bundle_id;
    false
}

/// Shows how many agents wait: tray title on macOS, tooltip on Windows.
pub fn set_tray_count(app: &tauri::AppHandle, count: usize) {
    let _ = (app, count);
}

pub fn post_paste_shortcut() -> bool {
    false
}

pub fn is_developer_id_signed() -> bool {
    true
}

pub fn create_overlay<T>(build: impl FnOnce() -> T) -> T {
    build()
}

pub fn configure_overlay(_window: &WebviewWindow) {}

pub fn raise_overlay(_window: &WebviewWindow) {}

/// No key-window hand-off to wait for off macOS.
pub fn wait_for_no_key_window(_timeout_ms: i32) -> bool {
    true
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScreenFrame {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

pub fn active_screen_frame() -> Option<ScreenFrame> {
    None
}

pub fn set_overlay_frame(
    _window: &WebviewWindow,
    _x: f64,
    _y: f64,
    _width: f64,
    _height: f64,
    _present: bool,
) -> bool {
    false
}

pub fn center_overlay_at_top(_window: &WebviewWindow) {}

pub fn present_focusable_overlay_at_cursor(
    _window: &WebviewWindow,
    _width: f64,
    _height: f64,
    _top_fraction: f64,
) -> bool {
    false
}

pub fn focus_overlay(window: &WebviewWindow) {
    let _ = window.show();
    let _ = window.set_focus();
}

pub fn make_overlay_key(window: &WebviewWindow) {
    let _ = window.set_focus();
}

pub fn active_display_has_notch() -> bool {
    false
}

pub fn resize_overlay_keeping_top(_window: &WebviewWindow, _height: f64) {}

pub fn set_ignores_mouse_events(window: &WebviewWindow, ignores: bool) {
    let _ = window.set_ignore_cursor_events(ignores);
}

pub fn order_front_without_activating(window: &WebviewWindow) {
    let _ = window.show();
}

pub fn set_background_mode(_background_mode: bool) {}

pub fn present_application_window(window: &WebviewWindow) -> bool {
    let _ = window.show();
    let _ = window.set_focus();
    true
}

/// The notch surface follows a Mac's camera housing; there is none here.
pub const HAS_NOTCH_SURFACE: bool = false;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NotchPlace {
    pub width: f64,
    pub height: f64,
    pub attached: bool,
}

pub fn notch_watch(_window: &WebviewWindow, _callback: extern "C" fn(i32)) {}

pub fn notch_set_enabled(_enabled: bool) {}

pub fn notch_set_locked(_locked: bool) {}

pub fn notch_pointed() -> (f64, f64) {
    (-1.0, -1.0)
}

pub fn notch_set_body(_width: f64, _height: f64) {}

pub fn notch_present(
    _window: &WebviewWindow,
    _mode: crate::notch::Mode,
    _width: f64,
    _height: f64,
) -> Option<NotchPlace> {
    None
}

pub fn notch_hide(_window: &WebviewWindow) {}

pub fn notch_drag_out(_window: &WebviewWindow, _paths: &[std::path::PathBuf]) -> bool {
    false
}

/// Only macOS says how often its clipboard changed; elsewhere the history
/// compares the text itself.
pub fn clipboard_look() -> Option<(i64, bool)> {
    None
}

pub fn clipboard_files() -> Vec<std::path::PathBuf> {
    Vec::new()
}

pub fn clipboard_write_files(_paths: &[std::path::PathBuf]) -> bool {
    false
}
