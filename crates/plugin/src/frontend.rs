//! OBS Studio frontend events and hotkeys, forwarded to the engine.
//!
//! Frontend events arrive on the UI thread. The frontend API stops working right after
//! `OBS_FRONTEND_EVENT_EXIT` (before `obs_module_unload`), so everything frontend-related is
//! cleaned up there.
//!
//! Hotkeys are "frontend" hotkeys (Settings → Hotkeys). OBS does not store their bindings for
//! plugins: they are saved into and loaded from the scene collection through a save callback.

use std::ffi::{c_int, c_void};
use std::sync::Mutex;

use streamchat_core::{HostEvent, t};

use crate::logging::guard;
use crate::obs::{Data, DataArray, cstring};
use crate::view::{HOTKEYS, HotkeySpec};
use crate::{dock, host, resize, sources, state, sys, ui};

/// Registered hotkeys: libobs id and what it does.
static HOTKEY_IDS: Mutex<Vec<(usize, &'static HotkeySpec)>> = Mutex::new(Vec::new());

fn hotkey_ids() -> std::sync::MutexGuard<'static, Vec<(usize, &'static HotkeySpec)>> {
    HOTKEY_IDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Tells the engine. While it is starting nothing is told: it begins by reading the state of
/// things itself.
fn send(event: HostEvent) {
    if let Some(backend) = state::backend() {
        backend.event(event);
    }
}

unsafe extern "C" fn on_hotkey(data: *mut c_void, _id: usize, _hotkey: *mut sys::obs_hotkey_t, pressed: bool) {
    guard!((), {
        // Each key fires on press and on release; act once.
        if !pressed {
            return;
        }
        // SAFETY: registered below with a pointer into the static `HOTKEYS` table.
        let Some(spec) = (unsafe { data.cast::<HotkeySpec>().as_ref() }) else { return };
        if let Some(backend) = state::backend() {
            backend.action(spec.action);
        }
    })
}

/// Registers the hotkeys. During `obs_module_load`.
pub fn register_hotkeys() {
    let mut ids = hotkey_ids();
    for spec in &HOTKEYS {
        let (name, label) = (cstring(spec.name), cstring(&t!(spec.label)));
        let data = std::ptr::from_ref(spec).cast_mut().cast::<c_void>();
        // SAFETY: libobs copies both strings; `data` points into a static table.
        let id = unsafe { sys::obs_hotkey_register_frontend(name.as_ptr(), label.as_ptr(), on_hotkey, data) };
        if id == sys::OBS_INVALID_HOTKEY_ID {
            log::warn!(target: "plugin", "could not register hotkey {}", spec.name);
        } else {
            ids.push((id, spec));
        }
    }
}

/// Unregisters the hotkeys. During `obs_module_unload`.
pub fn unregister_hotkeys() {
    for (id, _) in hotkey_ids().drain(..) {
        // SAFETY: an id returned by obs_hotkey_register_frontend, unregistered once.
        unsafe { sys::obs_hotkey_unregister(id) };
    }
}

unsafe extern "C" fn on_save(save_data: *mut sys::obs_data_t, saving: bool, _private: *mut c_void) {
    guard!((), {
        // SAFETY: the frontend lends the scene collection's data for the call.
        let Some(data) = (unsafe { Data::from_borrowed(save_data) }) else { return };
        for (id, spec) in hotkey_ids().iter() {
            if saving {
                // SAFETY: a registered id; the result carries one reference.
                if let Some(bindings) = unsafe { DataArray::from_raw(sys::obs_hotkey_save(*id)) } {
                    data.set_array(spec.name, &bindings);
                }
            } else if let Some(bindings) = data.array(spec.name) {
                // SAFETY: a registered id and a live array.
                unsafe { sys::obs_hotkey_load(*id, bindings.as_ptr()) };
            }
        }
    })
}

unsafe extern "C" fn on_event(event: c_int, _private: *mut c_void) {
    guard!((), {
        match event {
            sys::OBS_FRONTEND_EVENT_STREAMING_STARTED => send(HostEvent::StreamingStarted),
            sys::OBS_FRONTEND_EVENT_STREAMING_STOPPED => send(HostEvent::StreamingStopped),
            sys::OBS_FRONTEND_EVENT_FINISHED_LOADING => {
                // Also tells the engine what else OBS has by now: the dock.
                let dark = host::refresh_theme();
                send(HostEvent::Theme { dark });
                dock::theme_changed();
                resize::connect_existing_scenes();
                resize::set_loading(false);
                dock::show_first_time();
                sources::changed();
            }
            sys::OBS_FRONTEND_EVENT_SCENE_COLLECTION_CHANGING | sys::OBS_FRONTEND_EVENT_SCENE_COLLECTION_CLEANUP => {
                resize::set_loading(true);
            }
            sys::OBS_FRONTEND_EVENT_SCENE_COLLECTION_CHANGED => {
                resize::connect_existing_scenes();
                resize::set_loading(false);
                sources::changed();
            }
            // Which scene is being edited decides which chat counts as selected.
            sys::OBS_FRONTEND_EVENT_SCENE_CHANGED
            | sys::OBS_FRONTEND_EVENT_PREVIEW_SCENE_CHANGED
            | sys::OBS_FRONTEND_EVENT_STUDIO_MODE_ENABLED
            | sys::OBS_FRONTEND_EVENT_STUDIO_MODE_DISABLED => sources::changed(),
            sys::OBS_FRONTEND_EVENT_THEME_CHANGED => {
                let dark = host::refresh_theme();
                send(HostEvent::Theme { dark });
                dock::theme_changed();
            }
            sys::OBS_FRONTEND_EVENT_EXIT => on_exit(),
            // Other events, including ones newer OBS versions add, are of no interest.
            _ => {}
        }
    })
}

/// The last moment the frontend and the browser engine are usable.
fn on_exit() {
    state::startup().close();
    send(HostEvent::Exit);
    resize::stop();
    sources::stop();
    dock::destroy();
    // SAFETY: UI thread, frontend alive; removing our own callback from inside it is safe
    // (the frontend walks its callback list backwards).
    unsafe {
        sys::obs_frontend_remove_event_callback(on_event, std::ptr::null_mut());
        sys::obs_frontend_remove_save_callback(on_save, std::ptr::null_mut());
    }
    ui::set_frontend_alive(false);
    log::info!(target: "plugin", "OBS is closing: frontend parts released");
}

/// Connects to the frontend. During `obs_module_load`, on the UI thread.
pub fn connect() {
    ui::set_frontend_alive(true);
    // SAFETY: UI thread; the frontend API is available from module load until EXIT.
    unsafe {
        sys::obs_frontend_add_event_callback(on_event, std::ptr::null_mut());
        sys::obs_frontend_add_save_callback(on_save, std::ptr::null_mut());
    }
}
