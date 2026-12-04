//! Process-wide state of the plugin. Everything here lives until the process exits: libobs may
//! destroy chat sources after `obs_module_unload`, and they still reach the engine through it.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::{Arc, OnceLock};

use streamchat_core::Backend;

use crate::obs::{cstring, take_bstr};
use crate::sys;
use crate::view::BROWSER_SOURCE_ID;

static MODULE: AtomicPtr<sys::obs_module_t> = AtomicPtr::new(std::ptr::null_mut());
static BACKEND: OnceLock<Arc<dyn Backend>> = OnceLock::new();
static DATA_DIR: OnceLock<PathBuf> = OnceLock::new();

pub fn set_module(module: *mut sys::obs_module_t) {
    MODULE.store(module, Ordering::Release);
}

/// The running engine, if it started.
pub fn backend() -> Option<&'static Arc<dyn Backend>> {
    BACKEND.get()
}

pub fn set_backend(backend: Arc<dyn Backend>) {
    if BACKEND.set(backend).is_err() {
        log::warn!(target: "plugin", "the engine was started twice; keeping the first one");
    }
}

/// The loopback port of the engine's pages; 0 when nothing is served.
pub fn port() -> u16 {
    backend().map_or(0, |b| b.port())
}

/// The plugin's folder for settings and data:
/// `…/obs-studio/plugin_config/<module name>/`, created on first use.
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
    let dir = PathBuf::from(dir);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        log::error!(target: "plugin", "cannot create the data folder {}: {e}", dir.display());
        return None;
    }
    Some(DATA_DIR.get_or_init(|| dir))
}

/// Whether obs-browser's source type is registered. Checked once, after the core modules
/// (obs-browser among them) have loaded.
pub fn browser_available() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        let id = cstring(BROWSER_SOURCE_ID);
        // SAFETY: valid string; the result is a borrowed display name or null.
        let available = unsafe { !sys::obs_source_get_display_name(id.as_ptr()).is_null() };
        if !available {
            log::warn!(target: "plugin", "the browser_source type is missing: chat sources will stay empty");
        }
        available
    })
}
