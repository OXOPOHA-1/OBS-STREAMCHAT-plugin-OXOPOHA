//! The "Stream Chat" source: what viewers see.
//!
//! It wraps a private `browser_source` (obs-browser) that shows the engine's overlay page for
//! this source, `http://127.0.0.1:<port>/overlay?view=<source uuid>`. The wrapper draws the
//! browser's frame as its own, reports it as its active child (so showing and hiding reach the
//! page) and keeps the browser's settings in step with its own.
//!
//! Threads: `create` runs on the creating thread (usually UI), `update` and `video_render` on
//! the graphics thread, the "remove" signal on the UI thread and `destroy` on libobs' destroy
//! thread, possibly after `obs_module_unload`. The child is therefore kept behind a mutex and
//! released exactly once, by whichever of "remove" or `destroy` comes first.

use std::ffi::{CStr, c_char, c_void};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard};

use streamchat_core::t;

use crate::logging::guard;
use crate::obs::{Data, Source, SourcePtr, SourceRef, cstring, intern};
use crate::view::{
    BROWSER_SOURCE_ID, BrowserSettings, DEFAULT_HEIGHT, DEFAULT_WIDTH, KEY_HEIGHT, KEY_PARTS, KEY_RESIZE, KEY_STYLE,
    KEY_WIDTH, KEY_ZOOM, SOURCE_ID, clamp_size, view_settings,
};
use crate::{source_props, state, sys};

/// The type id handed to libobs. It must live as long as the process: libobs keeps this very
/// pointer as the type's "unversioned id" (it copies only the versioned one), and that is what
/// `obs_source_get_unversioned_id` returns for every chat source. A temporary string here once
/// left a dangling pointer, so chat sources stopped being recognised as ours (no resizing
/// instead of scaling, a wrong count) as soon as that memory was reused.
const TYPE_ID: &CStr = c"stream_chat";

/// The name of the private browser. Private sources are never listed, so nobody sees it.
const CHILD_NAME: &str = "stream-chat-page";
/// obs-browser's "Refresh cache of current page" button.
const BROWSER_REFRESH_BUTTON: &str = "refreshnocache";

/// The private data of one chat source.
pub struct ChatSource {
    me: SourcePtr,
    /// The source's uuid: the engine's name for this view.
    view: String,
    child: Mutex<Option<Child>>,
    /// The configured size: the size the browser draws at, and the size reported to OBS.
    width: AtomicU32,
    height: AtomicU32,
    /// Whether dragging the frame resizes the chat instead of scaling it (see `resize`).
    resize: AtomicBool,
}

struct Child {
    source: SourceRef,
    applied: BrowserSettings,
}

impl ChatSource {
    fn new(settings: &Data, me: SourcePtr) -> ChatSource {
        let this = ChatSource {
            view: me.uuid(),
            me,
            child: Mutex::new(None),
            width: AtomicU32::new(0),
            height: AtomicU32::new(0),
            resize: AtomicBool::new(true),
        };
        let wanted = this.read_settings(settings);
        if state::browser_available() {
            *this.lock() = this.create_child(wanted);
        }
        this
    }

    fn lock(&self) -> MutexGuard<'_, Option<Child>> {
        self.child.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Takes in the source's settings: tells the engine and returns what the browser should show.
    fn read_settings(&self, settings: &Data) -> BrowserSettings {
        let style = settings.string(KEY_STYLE);
        if let Some(backend) = state::backend() {
            backend.set_view(&self.view, view_settings(&style, settings.int(KEY_ZOOM), &settings.string(KEY_PARTS)));
        }
        let wanted = BrowserSettings::new(state::port(), &self.view, settings.int(KEY_WIDTH), settings.int(KEY_HEIGHT));
        self.store_size(wanted.width, wanted.height);
        self.resize.store(settings.bool(KEY_RESIZE), Ordering::Relaxed);
        wanted
    }

    fn store_size(&self, width: i64, height: i64) {
        self.width.store(u32::try_from(clamp_size(width)).unwrap_or(0), Ordering::Relaxed);
        self.height.store(u32::try_from(clamp_size(height)).unwrap_or(0), Ordering::Relaxed);
    }

    fn create_child(&self, wanted: BrowserSettings) -> Option<Child> {
        let data = Data::from_json(&wanted.to_json().to_string())?;
        let Some(source) = SourceRef::create_private(BROWSER_SOURCE_ID, CHILD_NAME, &data) else {
            log::error!(target: "plugin", "could not create the browser for chat source {}", self.view);
            return None;
        };
        // SAFETY: both sources are alive; this replays our current show/active state onto it.
        if !unsafe { sys::obs_source_add_active_child(self.me.raw(), source.raw()) } {
            log::warn!(target: "plugin", "OBS refused the browser as a child of chat source {}", self.view);
        }
        Some(Child { source, applied: wanted })
    }

    fn update(&self, settings: &Data) {
        let wanted = self.read_settings(settings);
        let mut child = self.lock();
        let Some(child) = child.as_mut() else { return };
        if child.applied == wanted {
            return;
        }
        if let Some(data) = Data::from_json(&wanted.to_json().to_string()) {
            child.source.update(&data);
            child.applied = wanted;
        }
    }

    /// Detaches and releases the browser. Idempotent.
    fn drop_child(&self) {
        let child = self.lock().take();
        if let Some(child) = child {
            // SAFETY: both sources are alive; the child was added with add_active_child.
            unsafe { sys::obs_source_remove_active_child(self.me.raw(), child.source.raw()) };
            drop(child);
        }
    }

    /// The configured size. The browser takes a new size a few frames later than OBS learns
    /// it; reporting the configured one keeps the frame in OBS steady meanwhile (the page is
    /// drawn unscaled at its own size inside it).
    pub fn size(&self) -> (u32, u32) {
        (self.width.load(Ordering::Relaxed), self.height.load(Ordering::Relaxed))
    }

    /// Whether dragging this source's frame should resize it rather than scale it.
    pub fn resizes(&self) -> bool {
        self.resize.load(Ordering::Relaxed)
    }

    /// Gives the source a new width and height, as if typed in Properties. The size OBS sees
    /// changes at once; the settings (and so the browser) follow on the next frame.
    pub fn resize_now(&self, width: i64, height: i64) {
        self.store_size(width, height);
        if let Some(settings) = Data::new() {
            settings.set_int(KEY_WIDTH, clamp_size(width));
            settings.set_int(KEY_HEIGHT, clamp_size(height));
            self.me.update(&settings);
        }
    }

    /// The chat source behind an OBS source, if it is one of ours.
    ///
    /// # Safety
    /// `source` is null or a live source, and stays alive while the result is used.
    pub unsafe fn of_source<'a>(source: *mut sys::obs_source_t) -> Option<&'a ChatSource> {
        if source.is_null() {
            return None;
        }
        // SAFETY: live source (caller's contract); the id is a libobs-owned string.
        let id = unsafe { sys::obs_source_get_unversioned_id(source) };
        // SAFETY: a non-null id is NUL-terminated and lives as long as the source.
        if id.is_null() || unsafe { CStr::from_ptr(id) }.to_bytes() != SOURCE_ID.as_bytes() {
            return None;
        }
        // SAFETY: the private data of a source of our type is the `ChatSource` from `create`
        // (or null if that failed); it lives until `destroy`, after the last reference is gone.
        unsafe { this(sys::obs_obj_get_data(source.cast())) }
    }

    fn render(&self) {
        let child = self.lock();
        let Some(child) = child.as_ref() else { return };
        // The scene tells the wrapper whether its texture coordinates are pixel-centred; the
        // browser reads that flag from itself to skip an extra texture copy. libobs only offers
        // a setter in some builds, so this is best effort.
        if let Some(set_centered) = sys::late::get().set_texcoords_centered {
            // SAFETY: both sources are alive; the prototype matches libobs.
            unsafe { set_centered(child.source.raw(), sys::obs_source_get_texcoords_centered(self.me.raw())) };
        }
        // SAFETY: called from our own video_render, on the graphics thread, inside a render pass.
        unsafe { sys::obs_source_video_render(child.source.raw()) };
    }

    fn enum_children(&self, callback: sys::obs_source_enum_proc_t, param: *mut c_void) {
        let child = self.lock();
        if let (Some(callback), Some(child)) = (callback, child.as_ref()) {
            // SAFETY: libobs' own callback and parameter; both sources are alive, and the lock
            // keeps "remove" from releasing the child during the call.
            unsafe { callback(self.me.raw(), child.source.raw(), param) };
        }
    }

    /// Reloads the page, bypassing the browser cache.
    pub fn reload(&self) {
        let child = self.lock().as_ref().map(|c| c.source.clone());
        let Some(child) = child else { return };
        let clicked = child.properties().is_some_and(|props| {
            // SAFETY: `child` is the live owner of these properties.
            unsafe { props.click(BROWSER_REFRESH_BUTTON, child.raw()) }
        });
        if !clicked {
            log::warn!(target: "plugin", "the browser has no refresh button; nothing reloaded");
        }
    }

    /// The style id stored in this source's settings.
    pub fn stored_style(&self) -> String {
        self.me.settings().map(|s| s.string(KEY_STYLE)).unwrap_or_default()
    }

    pub fn has_browser(&self) -> bool {
        self.lock().is_some()
    }
}

/// Recovers our data from the pointer libobs passes back.
///
/// # Safety
/// `data` is null or the pointer returned by [`create`] and not yet destroyed.
unsafe fn this<'a>(data: *mut c_void) -> Option<&'a ChatSource> {
    // SAFETY: caller's contract.
    unsafe { data.cast::<ChatSource>().as_ref() }
}

unsafe extern "C" fn get_name(_type_data: *mut c_void) -> *const c_char {
    guard!(c"Stream Chat".as_ptr(), intern(t!("Plugin.Source.Name")).as_ptr())
}

unsafe extern "C" fn get_defaults(settings: *mut sys::obs_data_t) {
    guard!((), {
        // SAFETY: libobs lends a valid settings object for the call.
        let Some(settings) = (unsafe { Data::from_borrowed(settings) }) else { return };
        // Empty: follow the style the plugin uses, so editing styles changes this source too.
        settings.set_default_string(KEY_STYLE, "");
        settings.set_default_int(KEY_WIDTH, DEFAULT_WIDTH);
        settings.set_default_int(KEY_HEIGHT, DEFAULT_HEIGHT);
        settings.set_default_bool(KEY_RESIZE, true);
        settings.set_default_int(KEY_ZOOM, i64::from(streamchat_core::TEXT_ZOOM_DEFAULT));
        settings.set_default_string(KEY_PARTS, streamchat_core::PARTS[0]);
    })
}

unsafe extern "C" fn on_remove(data: *mut c_void, _cd: *mut sys::calldata_t) {
    guard!((), {
        // SAFETY: connected in `create` with our data and disconnected in `destroy`.
        if let Some(this) = unsafe { this(data) } {
            this.drop_child();
        }
    })
}

unsafe extern "C" fn create(settings: *mut sys::obs_data_t, source: *mut sys::obs_source_t) -> *mut c_void {
    guard!(std::ptr::null_mut(), {
        // SAFETY: libobs keeps `source` alive until after `destroy` frees this data; `settings`
        // is lent for the call.
        let (Some(me), Some(settings)) = (unsafe { SourcePtr::new(source) }, unsafe { Data::from_borrowed(settings) })
        else {
            return std::ptr::null_mut();
        };
        let data = Box::into_raw(Box::new(ChatSource::new(&settings, me))).cast::<c_void>();
        let signal = cstring("remove");
        // SAFETY: the handler outlives the source's data; disconnected in `destroy`.
        unsafe {
            let handler = sys::obs_source_get_signal_handler(me.raw());
            if !handler.is_null() {
                sys::signal_handler_connect(handler, signal.as_ptr(), on_remove, data);
            }
        }
        data
    })
}

unsafe extern "C" fn destroy(data: *mut c_void) {
    guard!((), {
        if data.is_null() {
            return;
        }
        // SAFETY: `data` came from `Box::into_raw` in `create`; libobs calls destroy once.
        let this = unsafe { Box::from_raw(data.cast::<ChatSource>()) };
        let signal = cstring("remove");
        // SAFETY: same handler, callback and data as connected in `create`.
        unsafe {
            let handler = sys::obs_source_get_signal_handler(this.me.raw());
            if !handler.is_null() {
                sys::signal_handler_disconnect(handler, signal.as_ptr(), on_remove, data);
            }
        }
        this.drop_child();
        if let Some(backend) = state::backend() {
            backend.drop_view(&this.view);
        }
    })
}

unsafe extern "C" fn update(data: *mut c_void, settings: *mut sys::obs_data_t) {
    guard!((), {
        // SAFETY: our data; settings lent for the call.
        if let (Some(this), Some(settings)) = (unsafe { this(data) }, unsafe { Data::from_borrowed(settings) }) {
            this.update(&settings);
        }
    })
}

unsafe extern "C" fn get_width(data: *mut c_void) -> u32 {
    // SAFETY: our data.
    guard!(0, unsafe { this(data) }.map_or(0, |this| this.size().0))
}

unsafe extern "C" fn get_height(data: *mut c_void) -> u32 {
    // SAFETY: our data.
    guard!(0, unsafe { this(data) }.map_or(0, |this| this.size().1))
}

unsafe extern "C" fn video_render(data: *mut c_void, _effect: *mut sys::gs_effect_t) {
    guard!((), {
        // SAFETY: our data.
        if let Some(this) = unsafe { this(data) } {
            this.render();
        }
    })
}

unsafe extern "C" fn enum_sources(data: *mut c_void, callback: sys::obs_source_enum_proc_t, param: *mut c_void) {
    guard!((), {
        // SAFETY: our data.
        if let Some(this) = unsafe { this(data) } {
            this.enum_children(callback, param);
        }
    })
}

unsafe extern "C" fn get_properties(data: *mut c_void) -> *mut sys::obs_properties_t {
    // SAFETY: our data, or null when OBS asks for the type's properties.
    guard!(std::ptr::null_mut(), source_props::build(unsafe { this(data) }))
}

/// Registers the source type. Must run inside `obs_module_load`.
pub fn register() {
    let info = sys::obs_source_info {
        id: TYPE_ID.as_ptr(),
        type_: sys::OBS_SOURCE_TYPE_INPUT,
        output_flags: sys::OBS_SOURCE_VIDEO
            | sys::OBS_SOURCE_CUSTOM_DRAW
            | sys::OBS_SOURCE_SRGB
            | sys::OBS_SOURCE_DO_NOT_DUPLICATE,
        get_name: Some(get_name),
        create: Some(create),
        destroy: Some(destroy),
        get_width: Some(get_width),
        get_height: Some(get_height),
        get_defaults: Some(get_defaults),
        get_properties: Some(get_properties),
        update: Some(update),
        activate: None,
        deactivate: None,
        show: None,
        hide: None,
        video_tick: None,
        video_render: Some(video_render),
        filter_video: None,
        filter_audio: None,
        enum_active_sources: Some(enum_sources),
        save: None,
        load: None,
        mouse_click: None,
        mouse_move: None,
        mouse_wheel: None,
        focus: None,
        key_click: None,
        filter_remove: None,
        type_data: std::ptr::null_mut(),
        free_type_data: None,
        audio_render: None,
        enum_all_sources: Some(enum_sources),
        transition_start: None,
        transition_stop: None,
        get_defaults2: None,
        get_properties2: None,
        audio_mix: None,
        icon_type: sys::OBS_ICON_TYPE_BROWSER,
        media_play_pause: None,
        media_restart: None,
        media_stop: None,
        media_next: None,
        media_previous: None,
        media_get_duration: None,
        media_get_time: None,
        media_set_time: None,
        media_get_state: None,
        version: 0,
        unversioned_id: std::ptr::null(),
        missing_files: None,
        video_get_color_space: None,
        filter_add: None,
    };
    // SAFETY: libobs copies the struct; the id is a static string (see `TYPE_ID`).
    unsafe { sys::obs_register_source_s(&info, size_of::<sys::obs_source_info>()) };
}

/// Counts the chat sources that exist right now (in any scene or none).
pub fn count() -> u32 {
    unsafe extern "C" fn visit(param: *mut c_void, source: *mut sys::obs_source_t) -> bool {
        guard!(false, {
            // SAFETY: libobs lends the source for the call; `param` is our counter below.
            let id = unsafe { crate::obs::to_string(sys::obs_source_get_unversioned_id(source)) };
            if id == SOURCE_ID {
                // SAFETY: `param` points to the `u32` on the caller's stack, alive during the walk.
                unsafe { *param.cast::<u32>() += 1 };
            }
            true
        })
    }
    let mut count: u32 = 0;
    // SAFETY: `visit` only reads the source and bumps the counter; nothing is created or
    // destroyed during the walk.
    unsafe { sys::obs_enum_sources(visit, (&raw mut count).cast()) };
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_registered_id_is_the_source_id() {
        assert_eq!(TYPE_ID.to_str(), Ok(SOURCE_ID));
    }
}
