//! Process-wide state of the plugin. Everything here lives until the process exits: libobs may
//! destroy chat sources after `obs_module_unload`, and they still reach the engine through it.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use streamchat_core::Backend;
use streamchat_show::World;

use crate::backend::Engine;
use crate::obs::{cstring, take_bstr};
use crate::startup::Startup;
use crate::sys;
use crate::view::{BROWSER_SOURCE_ID, absolute};

static MODULE: AtomicPtr<sys::obs_module_t> = AtomicPtr::new(std::ptr::null_mut());
static ENGINE: Startup<Engine> = Startup::new();
static DATA_DIR: OnceLock<PathBuf> = OnceLock::new();

pub fn set_module(module: *mut sys::obs_module_t) {
    MODULE.store(module, Ordering::Release);
}

/// How far the engine's start has come.
pub fn startup() -> &'static Startup<Engine> {
    &ENGINE
}

/// The running engine; `None` while it is starting and when it did not start. Never waits.
pub fn backend() -> Option<&'static Arc<dyn Backend>> {
    ENGINE.engine().map(|engine| &engine.backend)
}

/// What the chats that the plugin draws itself have in common; there as long as [`backend`] is.
pub fn world() -> Option<&'static Arc<World>> {
    ENGINE.engine().map(|engine| &engine.world)
}

/// The loopback port of the engine's pages; 0 when nothing is served. Known a little before
/// [`backend`]: a page opened in between loads as soon as the engine is ready.
pub fn port() -> u16 {
    ENGINE.stage().port()
}

/// Waits until the engine's start is over, whichever way it ended. At unload only.
pub fn wait_for_start_to_end(limit: Duration) -> bool {
    ENGINE.wait_settled(limit)
}

/// The plugin's folder for settings and data:
/// `…/obs-studio/plugin_config/<module name>/`, created on first use.
///
/// The first call must come from `obs_module_load`: a portable OBS answers with a path relative
/// to its program folder (`../../config/…`), which is the working directory at that time. It is
/// made absolute at once, because the system's file manager opens nothing else.
pub fn data_dir() -> Option<&'static Path> {
    if let Some(dir) = DATA_DIR.get() {
        return Some(dir);
    }
    let module = MODULE.load(Ordering::Acquire);
    if module.is_null() {
        return None;
    }
    let empty = cstring("");
    // SAFETY: `module` is our live module; the result is a `bmalloc`'d string we own.
    let dir = unsafe { take_bstr(sys::obs_module_get_config_path(module, empty.as_ptr())) }?;
    let dir = absolute(&dir);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        log::error!(target: "plugin", "cannot create the data folder {}: {e}", dir.display());
        return None;
    }
    Some(DATA_DIR.get_or_init(|| dir))
}

static BROWSER: AtomicBool = AtomicBool::new(false);

/// Looks whether obs-browser's source type is registered. UI thread, while modules load: libobs
/// reads its list of types without a lock, so no other thread may ask during that time.
pub fn look_for_browser() -> bool {
    let id = cstring(BROWSER_SOURCE_ID);
    // SAFETY: valid string; the result is a borrowed display name or null.
    let available = unsafe { !sys::obs_source_get_display_name(id.as_ptr()).is_null() };
    BROWSER.store(available, Ordering::Release);
    available
}

/// Whether obs-browser's source type is registered, as [`look_for_browser`] last saw it.
pub fn browser_available() -> bool {
    BROWSER.load(Ordering::Acquire)
}
