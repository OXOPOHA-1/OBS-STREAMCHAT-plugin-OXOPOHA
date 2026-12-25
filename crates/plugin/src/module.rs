//! The functions OBS looks up in a module library, in the order OBS calls them:
//! `obs_module_set_pointer`, `obs_module_ver`, `obs_module_set_locale`, `obs_module_load`,
//! `obs_module_post_load`, and at shutdown `obs_module_free_locale`, `obs_module_unload`.

use std::cell::Cell;
use std::ffi::c_char;
use std::sync::Arc;
use std::time::{Duration, Instant};

use streamchat_core::{HostEvent, t};

use crate::host::{self, ObsHost};
use crate::logging::{self, guard};
use crate::obs::{intern, to_string};
use crate::{backend, chat_source, dock, frontend, locale, paint, platform, resize, sources, state, sys};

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
        host::remember_obs();
        // Before the engine's thread runs, which asks for the answer (see `look_for_browser`).
        state::look_for_browser();
        chat_source::register();
        resize::start();
        sources::start();
        frontend::connect();
        frontend::register_hotkeys();
        start_engine();
        log::info!(target: "plugin", "loaded: plugin {}, OBS {}", env!("CARGO_PKG_VERSION"), host::obs_version());
        true
    })
}

/// How long unloading waits for an engine that is still starting. Starting takes a fraction of a
/// second; stopping what was just started may take a few.
const START_LIMIT: Duration = Duration::from_secs(6);

/// Starts the engine on a thread of its own: reading the settings, opening the port and building
/// the network clients take 0.1 to 0.3 seconds, more on a cold disk, and OBS would stand still for
/// that long. What needs the engine is filled in when it is ready (see `startup`).
fn start_engine() {
    let startup = state::startup();
    let Some(data_dir) = state::data_dir() else {
        log::error!(target: "plugin", "no data folder: the chat engine is not started");
        startup.failed();
        return;
    };
    startup.begin();
    let thread = std::thread::Builder::new().name("stream-chat-start".into()).spawn(move || {
        guard!((), run_engine(data_dir));
        startup.settled();
    });
    if let Err(e) = thread {
        log::error!(target: "plugin", "the chat engine is not started: no thread: {e}");
        startup.settled();
    }
}

/// The engine's own thread: starts it, then has the chat sources created meanwhile begin.
fn run_engine(data_dir: &std::path::Path) {
    let startup = state::startup();
    let started = Instant::now();
    let address_after = Cell::new(Duration::ZERO);
    let on_port = |port| {
        startup.listening(port);
        address_after.set(started.elapsed());
    };
    let engine = guard!(None, backend::start(Arc::new(ObsHost), data_dir.to_path_buf(), on_port));
    match engine {
        Some(engine) => {
            let port = engine.backend.port();
            if let Err(engine) = startup.running(engine, port) {
                log::info!(target: "plugin", "OBS closed while the chat engine was starting");
                engine.backend.shutdown();
                return;
            }
            log::info!(
                target: "plugin",
                "the chat engine is ready after {} ms, its address after {} ms (plugin {}, OBS {})",
                started.elapsed().as_millis(),
                address_after.get().as_millis(),
                env!("CARGO_PKG_VERSION"),
                host::obs_version()
            );
        }
        None => {
            log::error!(target: "plugin", "the chat engine did not start");
            startup.failed();
        }
    }
    chat_source::engine_decided();
    if let Some(engine) = state::backend() {
        // The theme may have become known, and the dock may have been made, during the start.
        engine.event(HostEvent::Theme { dark: host::dark_theme() });
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn obs_module_post_load() {
    guard!((), {
        if !state::look_for_browser() {
            log::warn!(target: "plugin", "the browser_source type is missing: styles are shown without their own CSS");
        }
        chat_source::prepare_graphics();
        host::refresh_theme();
        dock::create();
        dock::add_tools_menu_item();
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn obs_module_unload() {
    guard!((), {
        frontend::unregister_hotkeys();
        // An engine that is still starting asks OBS things, and OBS is about to be gone.
        state::startup().close();
        if !state::wait_for_start_to_end(START_LIMIT) {
            log::warn!(target: "plugin", "the chat engine is still starting; OBS closes without waiting for it");
        }
        chat_source::end_all();
        paint::end();
        if let Some(engine) = state::backend() {
            engine.shutdown();
        }
        log::info!(target: "plugin", "unloaded");
    })
}
