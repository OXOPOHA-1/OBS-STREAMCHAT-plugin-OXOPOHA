//! OBS Studio as the engine's host ([`streamchat_core::Host`]).
//!
//! The engine calls these from its own threads. Anything touching the frontend or Qt is posted
//! to the UI thread; libobs calls that are thread-safe run directly. Nothing here waits on the
//! graphics or destroy threads.

use std::sync::atomic::{AtomicBool, Ordering};

use streamchat_core::{ChatSize, ChatSourceInfo, ChatSourceUpdate, Host, HostInfo, t};

use crate::obs::{self, Data, Source, SourceRef};
use crate::ui::{self, CallError};
use crate::view::{self, KEY_HEIGHT, KEY_WIDTH, SOURCE_ID};
use crate::{chat_source, dock, platform, sources, state, sys};

/// The frontend's theme, cached on the UI thread (at start and on every theme change) so any
/// thread can read it.
static DARK_THEME: AtomicBool = AtomicBool::new(true);

/// Reads the theme from the frontend and caches it. UI thread. Returns the new value.
pub fn refresh_theme() -> bool {
    let dark = match sys::late::get().is_theme_dark {
        // SAFETY: frontend call on the UI thread; the prototype matches obs-frontend-api.h.
        Some(is_dark) => unsafe { is_dark() },
        None => true,
    };
    DARK_THEME.store(dark, Ordering::Release);
    dark
}

pub struct ObsHost;

fn call_error(e: CallError) -> String {
    match e {
        CallError::Closing => t!("Plugin.Error.Closing"),
        CallError::Timeout | CallError::WrongThread => t!("Plugin.Error.Timeout"),
    }
}

/// The "chat on top of the screen" program (`crates/overlay`).
const OVERLAY_PROGRAM: &str = if cfg!(windows) { "stream-chat-overlay.exe" } else { "stream-chat-overlay" };

/// Adds a chat source of `size` to the current scene, at its right edge. UI thread. The style
/// is left at its default: follow the style the plugin uses.
fn add_chat_source_now(size: ChatSize) -> Result<(), String> {
    let scene = obs::current_scene().ok_or_else(|| t!("Plugin.Error.NoScene"))?;
    let (canvas_width, canvas_height) = obs::canvas_size().unwrap_or((1920, 1080));
    let place = view::placement(size, canvas_width, canvas_height);
    let name = view::unique_name(&t!("Plugin.Source.Name"), |name| SourceRef::by_name(name).is_some());
    let settings = Data::new().ok_or_else(|| t!("Plugin.Error.CreateFailed"))?;
    settings.set_int(KEY_WIDTH, place.width);
    settings.set_int(KEY_HEIGHT, place.height);
    let source = SourceRef::create(SOURCE_ID, &name, &settings).ok_or_else(|| t!("Plugin.Error.CreateFailed"))?;
    if !obs::add_to_scene(&scene, &source, place.x, place.y) {
        return Err(t!("Plugin.Error.CreateFailed"));
    }
    log::info!(
        target: "plugin",
        "added chat source \"{}\" to scene \"{}\" ({}x{})",
        source.name(),
        scene.name(),
        place.width,
        place.height
    );
    Ok(())
}

impl Host for ObsHost {
    fn info(&self) -> HostInfo {
        // SAFETY: both return libobs-owned strings that live for the session; copied at once.
        let (version, locale) =
            unsafe { (obs::to_string(sys::obs_get_version_string()), obs::to_string(sys::obs_get_locale())) };
        HostInfo {
            kind: "obs",
            version,
            locale,
            dark: DARK_THEME.load(Ordering::Acquire),
            can_add_source: ui::frontend_alive() && state::browser_available(),
            has_dock: dock::exists(),
        }
    }

    fn add_chat_source(&self, size: ChatSize) -> Result<(), String> {
        if !state::browser_available() {
            return Err(t!("Plugin.Error.NoBrowser"));
        }
        ui::call(move || add_chat_source_now(size)).map_err(call_error)?
    }

    fn chat_source_count(&self) -> u32 {
        chat_source::count()
    }

    fn chat_sources(&self) -> Result<Vec<ChatSourceInfo>, String> {
        ui::call(sources::list).map_err(call_error)
    }

    fn update_chat_source(&self, id: &str, update: ChatSourceUpdate) -> Result<(), String> {
        let id = id.to_string();
        ui::call(move || sources::update(&id, &update)).map_err(call_error)?
    }

    fn show_dock(&self) -> bool {
        dock::show()
    }

    fn overlay_program(&self) -> Option<std::path::PathBuf> {
        // Installed next to the plugin's own file, like obs-browser's helper program.
        let program = platform::module_dir()?.join(OVERLAY_PROGRAM);
        program.is_file().then_some(program)
    }

    fn open_external(&self, target: &str) -> bool {
        if view::external_target(target).is_none() {
            log::warn!(target: "plugin", "refused to open an unsupported target");
            return false;
        }
        let target = target.to_string();
        // On the UI thread, where the shell's COM requirements are met.
        ui::call(move || platform::open_external(&target)).unwrap_or(false)
    }

    fn streaming(&self) -> bool {
        // An atomic read in the frontend, safe from any thread while the frontend exists.
        // SAFETY: no preconditions.
        ui::frontend_alive() && unsafe { sys::obs_frontend_streaming_active() }
    }
}
