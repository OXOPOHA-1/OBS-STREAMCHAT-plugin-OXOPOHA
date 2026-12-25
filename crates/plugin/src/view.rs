//! Decisions that need no OBS: page addresses, the settings of the embedded browser, how a
//! source's settings map to the engine's view settings, naming and placing new sources, turning
//! a scaled scene item into a resized one, and which external targets may be opened. Kept apart
//! so it can be unit-tested.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use streamchat_core::ChatSize;

use crate::sys;

/// The registered id of the chat source type. Never change it: scene files refer to it.
pub const SOURCE_ID: &str = "stream_chat";
/// The id of obs-browser's source type, which shows styles with CSS of their own.
pub const BROWSER_SOURCE_ID: &str = "browser_source";
/// The dock's object name. Never change it: OBS restores the dock's place by this name.
pub const DOCK_ID: &str = "stream_chat_dock";

/// Settings keys of the chat source.
pub const KEY_STYLE: &str = "style";
pub const KEY_WIDTH: &str = "width";
pub const KEY_HEIGHT: &str = "height";
/// The text size in percent of what the style sets (100 = as the style says).
pub const KEY_ZOOM: &str = "text_zoom";
/// What the source shows: `all`, `chat` or `cards` (see `streamchat_core::PARTS`).
pub const KEY_PARTS: &str = "show_parts";
/// Whether dragging the source's frame in OBS resizes the chat instead of scaling it.
pub const KEY_RESIZE: &str = "resize_not_scale";

pub const DEFAULT_WIDTH: i64 = 500;
pub const DEFAULT_HEIGHT: i64 = 800;
/// Limits of the width and height fields, in pixels.
pub const MIN_SIZE: i64 = 100;
pub const MAX_SIZE: i64 = 8192;

/// `browser_source`'s `webpage_control_level`: 1 = read OBS status only.
const CONTROL_LEVEL_READ_OBS: i64 = 1;

/// The address of a page served by the engine on the loopback interface. Port 0 means the
/// engine is not serving, and the browser shows an empty page.
pub fn page_url(port: u16, path: &str, query: &[(&str, &str)]) -> String {
    if port == 0 {
        return "about:blank".to_string();
    }
    let mut url = format!("http://127.0.0.1:{port}/{}", path.trim_start_matches('/'));
    for (i, (key, value)) in query.iter().enumerate() {
        url.push(if i == 0 { '?' } else { '&' });
        url.push_str(&encode_component(key));
        url.push('=');
        url.push_str(&encode_component(value));
    }
    url
}

/// The page that shows one chat source in a browser. `page=1`: made of HTML, so that the CSS of the
/// style applies, and not of pictures the engine draws.
pub fn overlay_url(port: u16, view: &str) -> String {
    page_url(port, "overlay", &[("view", view), ("page", "1")])
}

/// The streamer's dock page.
pub fn dock_url(port: u16) -> String {
    page_url(port, "dock", &[])
}

/// The look of the cover that lies over the dock while there is no page to see, as a Qt style
/// sheet. The colours are those the page itself begins with (`--bg` and `--text` in `ui.css`), so
/// that nothing flashes when the page takes over.
pub fn cover_style(dark: bool) -> &'static str {
    if dark {
        "background-color:#0c0c0d;color:#eeeef0;border:none;padding:24px;font-size:14px"
    } else {
        "background-color:#f3f3f4;color:#19191b;border:none;padding:24px;font-size:14px"
    }
}

/// Percent-encodes everything except RFC 3986 unreserved characters.
fn encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// A width or height from settings, forced into the allowed range.
pub fn clamp_size(value: i64) -> i64 {
    value.clamp(MIN_SIZE, MAX_SIZE)
}

/// What the private browser inside a chat source is told. Compared with the last applied value,
/// so the browser is only touched when something really changed (any change except the size
/// reloads the page).
#[derive(Clone, Debug, PartialEq)]
pub struct BrowserSettings {
    pub url: String,
    pub width: i64,
    pub height: i64,
}

impl BrowserSettings {
    pub fn new(port: u16, view: &str, width: i64, height: i64) -> BrowserSettings {
        BrowserSettings { url: overlay_url(port, view), width: clamp_size(width), height: clamp_size(height) }
    }

    /// The `browser_source` settings as JSON. The fixed values keep the page (and its live
    /// connection) running while hidden, keep its sound out of OBS, follow the canvas frame
    /// rate and let the page read OBS status but control nothing.
    pub fn to_json(&self) -> Value {
        json!({
            "url": self.url,
            "width": self.width,
            "height": self.height,
            "shutdown": false,
            "restart_when_active": false,
            "reroute_audio": false,
            "fps_custom": false,
            "webpage_control_level": CONTROL_LEVEL_READ_OBS,
        })
    }
}

/// The style id stored in a source's settings. Empty means "follow the style the plugin uses",
/// which is the default for new sources and is resolved by the engine.
pub fn style_id(stored: &str) -> &str {
    stored.trim()
}

/// The view settings the engine receives for a source (`Backend::set_view`).
pub fn view_settings(stored_style: &str, zoom: i64, parts: &str) -> Value {
    json!({
        "style": style_id(stored_style),
        "zoom": streamchat_core::clamp_zoom(zoom),
        "parts": streamchat_core::clean_parts(parts),
    })
}

/// The entries of the style list as `(label, value)`: first "follow the plugin" (`follow`, value
/// empty), then every style. A style that is selected but no longer exists (a deleted saved
/// style) stays in the list, labelled by `missing`, so opening the properties does not silently
/// switch the source to another style.
pub fn style_items(
    styles: &[(String, String)],
    current: &str,
    follow: &str,
    missing: impl Fn(&str) -> String,
) -> Vec<(String, String)> {
    let mut items = vec![(follow.to_string(), String::new())];
    items.extend(styles.iter().map(|(id, name)| (name.clone(), id.clone())));
    let current = style_id(current);
    if !current.is_empty() && !styles.iter().any(|(id, _)| id == current) {
        items.push((missing(current), current.to_string()));
    }
    items
}

/// `base`, or `base 2`, `base 3`… : the first name for which `exists` is false.
pub fn unique_name(base: &str, exists: impl Fn(&str) -> bool) -> String {
    if !exists(base) {
        return base.to_string();
    }
    (2u32..).map(|n| format!("{base} {n}")).find(|name| !exists(name)).unwrap_or_else(|| base.to_string())
}

/// The smallest size a new chat source gets, whatever the canvas.
const PLACED_MIN_WIDTH: i64 = 300;
const PLACED_MIN_HEIGHT: i64 = 200;
/// The gap between a placed source and the canvas edge, as a share of the canvas side.
const PLACED_MARGIN: f64 = 0.02;

/// Where a new chat source goes and how big it is, in canvas pixels (top-left corner).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub width: i64,
    pub height: i64,
    pub x: f32,
    pub y: f32,
}

/// The size and place of a new chat source. `size` is given for a 1920×1080 canvas and scaled to
/// the canvas in use (by its height, so a portrait canvas gets a column of the same proportion);
/// the source goes to the right edge, vertically centred, and never outgrows the canvas.
pub fn placement(size: ChatSize, canvas_width: u32, canvas_height: u32) -> Placement {
    let (cw, ch) = (f64::from(canvas_width), f64::from(canvas_height));
    let factor = if ch > 0.0 { ch / 1080.0 } else { 1.0 };
    let side = |px: u32, limit: f64, min: i64| {
        ((f64::from(px) * factor).round() as i64).min(limit as i64).max(min).min(MAX_SIZE)
    };
    let width = side(size.width, cw, PLACED_MIN_WIDTH);
    let height = side(size.height, ch, PLACED_MIN_HEIGHT);
    let margin = (PLACED_MARGIN * cw).round();
    let x = (cw - width as f64 - margin).max(0.0);
    let y = ((ch - height as f64) / 2.0).round().max(0.0);
    Placement { width, height, x: x as f32, y: y as f32 }
}

/// The size of a chat that should be this large: that, or in the same proportions as much of it as
/// the canvas has room for.
pub fn fitted(size: ChatSize, canvas_width: u32, canvas_height: u32) -> (i64, i64) {
    let (width, height) = (f64::from(size.width), f64::from(size.height));
    let room = (f64::from(canvas_width) / width).min(f64::from(canvas_height) / height).min(1.0);
    let side = |px: f64| clamp_size((px * room).round() as i64);
    (side(width), side(height))
}

/// Where a scene item of this size has to stand for all of it to be on the canvas; as near as
/// possible to where it is. `at` is the place of the side or corner that `align` names
/// (`OBS_ALIGN_*`), and so is the answer.
pub fn inside(at: (f32, f32), size: (f32, f32), align: u32, canvas: (f32, f32)) -> (f32, f32) {
    let along = |at: f32, size: f32, canvas: f32, first: u32, last: u32| {
        let before = match align {
            a if a & first != 0 => 0.0,
            a if a & last != 0 => size,
            _ => size / 2.0,
        };
        (at - before).min(canvas - size).max(0.0) + before
    };
    (
        along(at.0, size.0, canvas.0, sys::OBS_ALIGN_LEFT, sys::OBS_ALIGN_RIGHT),
        along(at.1, size.1, canvas.1, sys::OBS_ALIGN_TOP, sys::OBS_ALIGN_BOTTOM),
    )
}

/// What a scaled scene item of a chat source becomes: the source's new size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Resized {
    pub width: i64,
    pub height: i64,
}

/// Turns a scene item's scale into a size, so the frame keeps the size the person dragged it to
/// while the text keeps its own. `width` × `height` is the source's size; `crop_x` and `crop_y`
/// are the item's crop (left + right, top + bottom), which OBS does not scale: the visible part
/// is `(width - crop_x) × scale_x`. `None` when there is nothing to do (the scale is already 1,
/// or flipped 1) or nothing sensible to do (a zero or non-finite scale, an empty source).
pub fn resized(width: u32, height: u32, crop_x: i64, crop_y: i64, scale_x: f32, scale_y: f32) -> Option<Resized> {
    const UNIT: f32 = 1e-4;
    let finite = scale_x.is_finite() && scale_y.is_finite();
    if !finite || scale_x == 0.0 || scale_y == 0.0 || width == 0 || height == 0 {
        return None;
    }
    if (scale_x.abs() - 1.0).abs() < UNIT && (scale_y.abs() - 1.0).abs() < UNIT {
        return None;
    }
    let side = |size: u32, crop: i64, scale: f32| {
        let crop = crop.clamp(0, i64::from(size));
        let visible = (i64::from(size) - crop) as f64 * f64::from(scale.abs());
        clamp_size(visible.round() as i64 + crop)
    };
    Some(Resized { width: side(width, crop_x, scale_x), height: side(height, crop_y, scale_y) })
}

/// Whether two scales are the same size, whatever their flips.
pub fn same_scale(a: (f32, f32), b: (f32, f32)) -> bool {
    const TOLERANCE: f32 = 1e-3;
    let same = |a: f32, b: f32| (a.abs() - b.abs()).abs() < TOLERANCE;
    same(a.0, b.0) && same(a.1, b.1)
}

/// The scale of an item once its size is in its source: 1, still flipped where it was flipped.
pub fn unit_scale(scale: (f32, f32)) -> (f32, f32) {
    let unit = |n: f32| if n < 0.0 { -1.0 } else { 1.0 };
    (unit(scale.0), unit(scale.1))
}

/// A folder as an absolute path without `..`, whatever the working directory becomes later.
pub fn absolute(dir: &str) -> PathBuf {
    std::path::absolute(dir).unwrap_or_else(|_| PathBuf::from(dir))
}

/// What the engine may ask to open outside OBS.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum External {
    /// An `http` or `https` address.
    Web,
    /// An absolute path to a folder.
    Folder,
}

/// Classifies a target, rejecting anything else (other URL schemes, relative paths, programs,
/// text with control characters), so a page can never make the host run something.
pub fn external_target(target: &str) -> Option<External> {
    if target.is_empty() || target.chars().any(char::is_control) {
        return None;
    }
    let lower = target.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return (!target.contains(char::is_whitespace)).then_some(External::Web);
    }
    let path = Path::new(target);
    (path.is_absolute() && path.is_dir()).then_some(External::Folder)
}

/// A frontend hotkey and the engine action it triggers.
#[derive(Debug)]
pub struct HotkeySpec {
    /// Registered name; also the key its bindings are saved under. Never change it.
    pub name: &'static str,
    /// Translation key of the name shown in Settings → Hotkeys.
    pub label: &'static str,
    /// `Backend::action` name.
    pub action: &'static str,
}

pub static HOTKEYS: [HotkeySpec; 4] = [
    HotkeySpec { name: "stream_chat.clear", label: "Plugin.Hotkey.Clear", action: "clear" },
    HotkeySpec { name: "stream_chat.feature_clear", label: "Plugin.Hotkey.FeatureClear", action: "feature-clear" },
    HotkeySpec { name: "stream_chat.feature_next", label: "Plugin.Hotkey.FeatureNext", action: "feature-next" },
    HotkeySpec { name: "stream_chat.test", label: "Plugin.Hotkey.Test", action: "test" },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_urls() {
        assert_eq!(dock_url(4780), "http://127.0.0.1:4780/dock");
        assert_eq!(
            overlay_url(4780, "1c3f9a2e-7b1d-4f0e-9a51-0d6f2c7e8b11"),
            "http://127.0.0.1:4780/overlay?view=1c3f9a2e-7b1d-4f0e-9a51-0d6f2c7e8b11&page=1"
        );
        assert_eq!(overlay_url(1, "a b&c=d/é"), "http://127.0.0.1:1/overlay?view=a%20b%26c%3Dd%2F%C3%A9&page=1");
        assert_eq!(overlay_url(0, "x"), "about:blank");
        assert_eq!(page_url(80, "/a", &[("k", "1"), ("j", "2")]), "http://127.0.0.1:80/a?k=1&j=2");
    }

    #[test]
    fn browser_settings_json_has_the_fixed_values() {
        let s = BrowserSettings::new(4780, "v1", 500, 800);
        assert_eq!(
            s.to_json(),
            json!({
                "url": "http://127.0.0.1:4780/overlay?view=v1&page=1",
                "width": 500,
                "height": 800,
                "shutdown": false,
                "restart_when_active": false,
                "reroute_audio": false,
                "fps_custom": false,
                "webpage_control_level": 1,
            })
        );
    }

    #[test]
    fn browser_settings_clamp_and_compare() {
        let a = BrowserSettings::new(1, "v", 0, 100_000);
        assert_eq!((a.width, a.height), (MIN_SIZE, MAX_SIZE));
        assert_eq!(a, BrowserSettings::new(1, "v", -5, 9000));
        assert_ne!(a, BrowserSettings::new(2, "v", 0, 100_000));
        assert_ne!(a, BrowserSettings::new(1, "v", 640, 100_000));
    }

    #[test]
    fn new_sources_are_sized_for_the_canvas() {
        let p = placement(ChatSize::new(450, 700), 1920, 1080);
        assert_eq!((p.width, p.height), (450, 700));
        assert_eq!((p.x, p.y), (1920.0 - 450.0 - 38.0, 190.0));
        let p = placement(ChatSize::new(450, 700), 1280, 720);
        assert_eq!((p.width, p.height), (300, 467));
        let p = placement(ChatSize::new(2000, 2000), 1920, 1080);
        assert_eq!((p.width, p.height, p.x, p.y), (1920, 1080, 0.0, 0.0));
    }

    #[test]
    fn a_fitted_chat_keeps_its_proportions_on_a_small_canvas() {
        assert_eq!(fitted(ChatSize::new(1280, 460), 1920, 1080), (1280, 460));
        assert_eq!(fitted(ChatSize::new(1280, 460), 640, 360), (640, 230));
        assert_eq!(fitted(ChatSize::new(520, 1400), 1920, 1080), (401, 1080));
    }

    #[test]
    fn an_item_stays_on_the_canvas() {
        let canvas = (1920.0, 1080.0);
        let corner = sys::OBS_ALIGN_LEFT | sys::OBS_ALIGN_TOP;
        // A column on the right becomes wide: it grows to the left.
        assert_eq!(inside((1450.0, 190.0), (1280.0, 460.0), corner, canvas), (640.0, 190.0));
        assert_eq!(inside((100.0, 50.0), (1280.0, 460.0), corner, canvas), (100.0, 50.0), "it was fine there");
        assert_eq!(inside((-300.0, 900.0), (500.0, 400.0), corner, canvas), (0.0, 680.0));
        assert_eq!(inside((1900.0, 540.0), (400.0, 300.0), sys::OBS_ALIGN_RIGHT, canvas), (1900.0, 540.0));
        assert_eq!(inside((100.0, 1080.0), (400.0, 300.0), sys::OBS_ALIGN_BOTTOM, canvas), (200.0, 1080.0));
        assert_eq!(inside((50.0, 50.0), (2400.0, 1080.0), corner, canvas), (0.0, 0.0), "too large: from the corner");
    }

    #[test]
    fn style_setting_maps_to_view_settings() {
        assert_eq!(view_settings("neon", 100, "all"), json!({ "style": "neon", "zoom": 100, "parts": "all" }));
        assert_eq!(view_settings("", 150, "cards"), json!({ "style": "", "zoom": 150, "parts": "cards" }));
        assert_eq!(view_settings("  ", 0, ""), json!({ "style": "", "zoom": 100, "parts": "all" }));
        assert_eq!(view_settings("x", 9999, "nope"), json!({ "style": "x", "zoom": 300, "parts": "all" }));
        assert_eq!(style_id(" u_abc "), "u_abc");
        assert_eq!(style_id(""), "");
    }

    #[test]
    fn style_list_keeps_a_missing_selection() {
        let styles = vec![("classic".to_string(), "Classic".to_string()), ("neon".to_string(), "Neon".to_string())];
        let missing = |id: &str| format!("{id} (deleted)");
        let items = style_items(&styles, "neon", "Plugin", missing);
        assert_eq!(
            items,
            vec![
                ("Plugin".into(), String::new()),
                ("Classic".into(), "classic".into()),
                ("Neon".into(), "neon".into())
            ]
        );
        let items = style_items(&styles, "u_gone", "Plugin", missing);
        assert_eq!(items.len(), 4);
        assert_eq!(items.last(), Some(&("u_gone (deleted)".to_string(), "u_gone".to_string())));
        // "Follow the plugin" is never a missing style.
        assert_eq!(style_items(&styles, "", "Plugin", missing).len(), 3);
        assert_eq!(style_items(&styles, " ", "Plugin", missing).len(), 3);
    }

    #[test]
    fn unique_names() {
        let taken = ["Stream Chat", "Stream Chat 2", "Stream Chat 4"];
        let exists = |n: &str| taken.contains(&n);
        assert_eq!(unique_name("Stream Chat", exists), "Stream Chat 3");
        assert_eq!(unique_name("Чат", exists), "Чат");
    }

    #[test]
    fn scale_becomes_size() {
        let r = |width, height| Some(Resized { width, height });
        assert_eq!(resized(500, 800, 0, 0, 1.5, 0.5), r(750, 400));
        assert_eq!(resized(499, 799, 0, 0, 1.333, 1.333), r(665, 1065));
        // A flip is no size.
        assert_eq!(resized(500, 800, 0, 0, -2.0, 1.0), r(1000, 800));
        assert_eq!(resized(500, 800, 0, 0, 1.0, -0.5), r(500, 400));
        // Crop is not scaled by OBS, so it is kept as it is.
        assert_eq!(resized(500, 800, 100, 0, 2.0, 1.0), r(900, 800));
        // Clamped to the limits of the width and height fields.
        assert_eq!(resized(500, 800, 0, 0, 0.01, 100.0), r(MIN_SIZE, MAX_SIZE));
        // Nothing to do.
        assert_eq!(resized(500, 800, 0, 0, 1.0, 1.0), None);
        assert_eq!(resized(500, 800, 0, 0, -1.0, 1.00001), None);
        assert_eq!(resized(500, 800, 0, 0, 0.0, 1.5), None);
        assert_eq!(resized(500, 800, 0, 0, f32::NAN, 1.5), None);
        assert_eq!(resized(0, 800, 0, 0, 2.0, 2.0), None);
    }

    #[test]
    fn a_canvas_change_scales_every_item_alike() {
        // 1080 to 1440 lines: the same factor in every scene, flipped items included.
        assert!(same_scale((1.333_333, 1.333_333), (-1.333_3, 1.333_4)));
        assert!(!same_scale((1.333, 1.333), (1.333, 1.0)));
        assert!(!same_scale((1.5, 1.5), (1.0, 1.0)));
        assert_eq!(unit_scale((-1.333, 0.5)), (-1.0, 1.0));
        assert_eq!(unit_scale((2.0, -2.0)), (1.0, -1.0));
    }

    /// The cover and the page it hides must look the same.
    #[test]
    fn the_cover_has_the_colours_of_the_page() {
        let css = include_str!("../../../web/css/ui.css");
        let colours = |name: &str| -> Vec<&str> {
            css.lines()
                .filter_map(|line| line.trim().strip_prefix(name)?.strip_prefix(':')?.trim().split(';').next())
                .collect()
        };
        for (n, dark) in [true, false].into_iter().enumerate() {
            let style = cover_style(dark);
            let start = format!("background-color:{};color:{};", colours("--bg")[n], colours("--text")[n]);
            assert!(style.starts_with(&start), "{style} should start with {start}");
        }
    }

    #[test]
    fn a_portable_data_folder_can_be_opened() {
        // What a portable OBS answers, here with a folder that exists from the crate's directory.
        assert_eq!(external_target("../plugin/src"), None);
        let dir = absolute("../plugin/src/");
        assert!(dir.is_absolute() && dir.join("lib.rs").is_file(), "{}", dir.display());
        assert_eq!(external_target(dir.to_str().unwrap()), Some(External::Folder));
        if cfg!(windows) {
            assert!(!dir.to_str().unwrap().contains(".."), "{}", dir.display());
            assert!(!dir.to_str().unwrap().contains('/'), "{}", dir.display());
        }
    }

    #[test]
    fn external_targets() {
        assert_eq!(external_target("https://www.youtube.com/@x"), Some(External::Web));
        assert_eq!(external_target("HTTP://127.0.0.1:4780/dock"), Some(External::Web));
        assert_eq!(external_target("http://a b"), None);
        assert_eq!(external_target("file:///C:/Windows/notepad.exe"), None);
        assert_eq!(external_target("javascript:alert(1)"), None);
        assert_eq!(external_target("calc.exe"), None);
        assert_eq!(external_target("https://x\n"), None);
        assert_eq!(external_target(""), None);
        let dir = std::env::current_dir().unwrap();
        assert_eq!(external_target(dir.to_str().unwrap()), Some(External::Folder));
        let file = dir.join("Cargo.toml");
        assert_eq!(external_target(file.to_str().unwrap()), None);
    }

    #[test]
    fn hotkey_names_are_unique() {
        let mut names: Vec<_> = HOTKEYS.iter().map(|h| h.name).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), HOTKEYS.len());
    }
}
