//! The seam between the chat engine and the program hosting it (OBS Studio, or the standalone
//! binary). The engine never calls OBS directly and the plugin never reaches into the engine's
//! internals: both sides talk through these two traits.

use serde::Serialize;
use serde_json::Value;

/// Where the engine is running.
#[derive(Clone, Debug, Serialize)]
pub struct HostInfo {
    /// `obs` or `standalone`.
    pub kind: &'static str,
    /// Host version, e.g. `33.0.3` for OBS. Empty when unknown.
    pub version: String,
    /// Host UI locale such as `ru-RU`.
    pub locale: String,
    /// Whether the host UI uses a dark theme.
    pub dark: bool,
    /// The host can add a chat source to the current scene.
    pub can_add_source: bool,
    /// The host has a dock for the streamer's chat.
    pub has_dock: bool,
}

/// The size of a new chat source, in pixels of a 1920×1080 canvas (the host scales it to the
/// canvas in use).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChatSize {
    pub width: u32,
    pub height: u32,
}

impl Default for ChatSize {
    fn default() -> Self {
        ChatSize { width: 450, height: 700 }
    }
}

impl ChatSize {
    /// A size within sensible limits (100..=8192 on each side).
    pub fn new(width: u32, height: u32) -> ChatSize {
        ChatSize { width: width.clamp(100, 8192), height: height.clamp(100, 8192) }
    }
}

/// One chat source in the host, as the settings pages list it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ChatSourceInfo {
    /// A stable id that survives renaming (in OBS, the source's uuid).
    pub id: String,
    /// The name the streamer gave the source.
    pub name: String,
    /// The scenes it is placed in, by name (empty when it is in none).
    pub scenes: Vec<String>,
    /// Those of them where it stands more than once: copies that are the same source, with one name and one style.
    pub doubled: Vec<String>,
    /// The source's own size in pixels.
    pub width: u32,
    pub height: u32,
    /// Its own style id, or empty when it follows the style the plugin uses.
    pub style: String,
    /// Its text size in percent of the style's ([`TEXT_ZOOM_DEFAULT`] = as the style says).
    pub zoom: u32,
    /// What it shows: one of [`PARTS`] (the chat and the cards, the chat only, the cards only).
    pub parts: String,
    /// Whether it is selected in the scene the streamer is editing.
    pub selected: bool,
}

/// A change to one chat source; `None` leaves that setting as it is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChatSourceUpdate {
    /// A style id, or empty to follow the style the plugin uses.
    pub style: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// Text size in percent, see [`ChatSourceInfo::zoom`].
    pub zoom: Option<u32>,
    /// What it shows, see [`ChatSourceInfo::parts`].
    pub parts: Option<String>,
}

/// What a chat source shows: `all` the chat with its cards ("show on screen", the "×N" combo),
/// `chat` the messages only, `cards` the cards only (a source of its own placed anywhere).
pub const PARTS: [&str; 3] = ["all", "chat", "cards"];

/// A stored or requested `parts` value; anything unknown is `all`.
pub fn clean_parts(s: &str) -> &'static str {
    PARTS.iter().copied().find(|p| *p == s.trim()).unwrap_or(PARTS[0])
}

/// The text size of one chat source, in percent of the size its style sets.
pub const TEXT_ZOOM_MIN: u32 = 50;
pub const TEXT_ZOOM_MAX: u32 = 300;
pub const TEXT_ZOOM_DEFAULT: u32 = 100;

/// A stored or requested text size, within the limits; 0 and missing values mean the default.
pub fn clamp_zoom(n: i64) -> u32 {
    if n <= 0 {
        return TEXT_ZOOM_DEFAULT;
    }
    u32::try_from(n).unwrap_or(TEXT_ZOOM_MAX).clamp(TEXT_ZOOM_MIN, TEXT_ZOOM_MAX)
}

/// What the engine may ask its host to do. Every call may come from any thread.
pub trait Host: Send + Sync + 'static {
    fn info(&self) -> HostInfo;
    /// Adds a chat source to the current scene, sized and placed by `layout`. `Err` carries a
    /// translated explanation.
    fn add_chat_source(&self, size: ChatSize) -> Result<(), String>;
    /// How many chat sources exist in the host right now. Cheap, callable from any thread.
    fn chat_source_count(&self) -> u32;
    /// Every chat source in the host. `Err` carries a translated explanation (the host is busy
    /// or closing); a host without sources answers an empty list.
    fn chat_sources(&self) -> Result<Vec<ChatSourceInfo>, String> {
        Ok(Vec::new())
    }
    /// Changes one chat source (`id` from [`ChatSourceInfo::id`]) through the host's normal
    /// settings path, so the change is saved with the host's own data.
    fn update_chat_source(&self, id: &str, update: ChatSourceUpdate) -> Result<(), String> {
        let _ = (id, update);
        Err(String::new())
    }
    /// Gives one chat source this size, as far as the canvas allows, and keeps all of it on the
    /// canvas wherever it is placed. `None` takes the last such change of this source back.
    fn fit_chat_source(&self, id: &str, size: Option<ChatSize>) -> Result<(), String> {
        let _ = (id, size);
        Err(String::new())
    }
    /// Turns copies of one chat source into sources of their own, with a name and a style of their own: with an
    /// empty `scene` every one but the first wherever it stands several times in a scene, else those in that scene.
    fn split_chat_source(&self, id: &str, scene: &str) -> Result<(), String> {
        let _ = (id, scene);
        Err(String::new())
    }
    /// Shows and raises the dock; `false` if that is not possible here.
    fn show_dock(&self) -> bool;
    /// Opens a web address in the system browser, or a folder in the file manager.
    fn open_external(&self, target: &str) -> bool;
    /// Whether a stream is live right now.
    fn streaming(&self) -> bool;
}

/// What the host tells the engine.
#[derive(Clone, Debug, PartialEq)]
pub enum HostEvent {
    StreamingStarted,
    StreamingStopped,
    /// The host UI theme changed.
    Theme {
        dark: bool,
    },
    /// The host is closing: finish quickly.
    Exit,
}

/// The engine as seen by its host.
pub trait Backend: Send + Sync + 'static {
    /// The loopback port pages are served on.
    fn port(&self) -> u16;
    /// The styles a chat source can choose from, as `(id, display name)`, built-in ones first.
    fn styles(&self) -> Vec<(String, String)>;
    /// Registers or updates one chat source. `view` is a stable id of that source and `settings`
    /// its own settings as JSON; today that is `{"style": "<style id>"}`.
    fn set_view(&self, view: &str, settings: Value);
    fn drop_view(&self, view: &str);
    /// The host's chat sources may have changed (added, removed, renamed, resized, placed in
    /// or taken out of a scene, selected): the engine re-reads them through
    /// [`Host::chat_sources`] soon. Any thread; returns at once.
    fn chat_sources_changed(&self) {}
    fn event(&self, event: HostEvent);
    /// Runs a named action: `clear`, `feature-clear`, `feature-next`, `test` (bound to host
    /// hotkeys) or `open-styles` (show the style editor in the dock).
    fn action(&self, name: &str);
    /// How many dock pages are connected to the engine right now; `None` if this engine cannot
    /// tell. The host uses it to notice a dock whose page never loaded.
    fn dock_pages(&self) -> Option<u32> {
        None
    }
    /// Whether a browser page that shows this view is connected; `None` if this engine cannot tell.
    fn view_page(&self, view: &str) -> Option<bool> {
        let _ = view;
        None
    }
    /// Stops everything and waits (briefly) until it has stopped.
    fn shutdown(&self);
}

/// A host for tests and for the standalone binary: nothing to add sources to, no dock.
pub struct NoHost;

impl Host for NoHost {
    fn info(&self) -> HostInfo {
        HostInfo {
            kind: "standalone",
            version: String::new(),
            locale: String::new(),
            dark: true,
            can_add_source: false,
            has_dock: false,
        }
    }
    fn add_chat_source(&self, _: ChatSize) -> Result<(), String> {
        Err(String::new())
    }
    fn chat_source_count(&self) -> u32 {
        0
    }
    fn show_dock(&self) -> bool {
        false
    }
    fn open_external(&self, _: &str) -> bool {
        false
    }
    fn streaming(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_sizes_are_kept_in_range() {
        assert_eq!(ChatSize::new(5, 99_999), ChatSize { width: 100, height: 8192 });
        assert_eq!(ChatSize::default(), ChatSize { width: 450, height: 700 });
    }
}
