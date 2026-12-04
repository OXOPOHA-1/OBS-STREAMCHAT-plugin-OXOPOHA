//! The functions OBS looks up in a module library, in the order OBS calls them:
//! `obs_module_set_pointer`, `obs_module_ver`, `obs_module_set_locale`, `obs_module_load`,
//! `obs_module_post_load`, and at shutdown `obs_module_free_locale`, `obs_module_unload`.

use std::ffi::c_char;
use std::sync::Arc;

use streamchat_core::t;

use crate::host::ObsHost;
use crate::logging::{self, guard};
use crate::obs::{intern, to_string};
use crate::{backend, chat_source, dock, frontend, locale, platform, resize, sources, state, sys};

/// The libobs version this module declares: 30.0.0. OBS 32 and later refuse modules that
/// declare a newer libobs than their own, so this is the oldest version supported, not the one
/// the bindings were taken from.
const DECLARED_LIBOBS_VERSION: u32 = 30 << 24;

#[unsafe(no_mangle)]
pub extern "C" fn obs_module_set_pointer(module: *mut sys::obs_module_t) {
    guard!((), state::set_module(module))
}

#[unsafe(no_mangle)]
pub extern "C" fn obs_module_ver() -> u32 {
    guard!(DECLARED_LIBOBS_VERSION, DECLARED_LIBOBS_VERSION)
}

#[unsafe(no_mangle)]
pub extern "C" fn obs_module_name() -> *const c_char {
    guard!(c"Stream Chat".as_ptr(), intern(t!("Plugin.Name")).as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn obs_module_description() -> *const c_char {
    guard!(c"".as_ptr(), intern(t!("Plugin.Description")).as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn obs_module_author() -> *const c_char {
    guard!(c"".as_ptr(), intern(t!("Plugin.Author")).as_ptr())
}

/// Called with the OBS interface language (`ru-RU`, `en-US`…), before `obs_module_load`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn obs_module_set_locale(locale: *const c_char) {
    guard!((), {
        logging::init();
        locale::register_locales();
        // SAFETY: OBS passes a NUL-terminated locale name (or null).
        locale::follow_obs_locale(&unsafe { to_string(locale) });
    })
}

/// The translations are compiled in; there is nothing to free.
#[unsafe(no_mangle)]
pub extern "C" fn obs_module_free_locale() {
    guard!((), ())
}

#[unsafe(no_mangle)]
pub extern "C" fn obs_module_load() -> bool {
    guard!(false, {
        logging::init();
        locale::register_locales();
        if !platform::pin_module() {
            log::warn!(target: "plugin", "could not pin the plugin in memory");
        }
        chat_source::register();
        resize::start();
        sources::start();
        frontend::connect();
        frontend::register_hotkeys();
        start_engine();
        // SAFETY: a libobs-owned string, copied at once.
        let obs_version = unsafe { to_string(sys::obs_get_version_string()) };
        log::info!(target: "plugin", "loaded: plugin {}, OBS {obs_version}", env!("CARGO_PKG_VERSION"));
        true
    })
}

fn start_engine() {
    let Some(data_dir) = state::data_dir() else {
        log::error!(target: "plugin", "no data folder: the chat engine is not started");
        return;
    };
    match backend::start(Arc::new(ObsHost), data_dir.to_path_buf()) {
        Some(engine) => state::set_backend(engine),
        None => log::error!(target: "plugin", "the chat engine did not start"),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn obs_module_post_load() {
    guard!((), {
        dock::create();
        dock::add_tools_menu_item();
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn obs_module_unload() {
    guard!((), {
        frontend::unregister_hotkeys();
        if let Some(engine) = state::backend() {
            engine.shutdown();
        }
        log::info!(target: "plugin", "unloaded");
    })
}
