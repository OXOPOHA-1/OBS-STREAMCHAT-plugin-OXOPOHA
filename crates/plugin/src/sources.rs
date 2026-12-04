//! The chat sources as the settings pages see them: every Stream Chat source with its scenes,
//! size, style and whether it is selected, changing one of them, and telling the engine when that
//! list may have changed.
//!
//! Listing and changing run on the UI thread (the engine posts them there through `ui::call`).
//! Scene lists are walked from references collected first, so no scene lock is ever taken while
//! libobs' source list is locked.
//!
//! The engine re-reads the list when told that it may have changed. That happens on:
//! * libobs' global `source_rename` and `source_remove` (a chat source or a scene renamed or
//!   deleted), connected in [`start`];
//! * a scene's `item_add`, `item_remove`, `item_select` and `item_deselect` for an item of a chat
//!   source, connected per scene by [`wire_scene`] (called by `resize`, which already tracks every
//!   scene and group);
//! * frontend events that change which scene is being edited (see `frontend`);
//! * a chat source being created, changed or destroyed (the engine learns that through
//!   `Backend::set_view` and `Backend::drop_view` by itself).

use std::collections::{HashMap, HashSet};
use std::ffi::{CStr, c_void};

use streamchat_core::{ChatSourceInfo, ChatSourceUpdate, t};

use crate::chat_source::ChatSource;
use crate::logging::guard;
use crate::obs::{Data, Source, SourceRef, to_string};
use crate::view::{KEY_HEIGHT, KEY_PARTS, KEY_STYLE, KEY_WIDTH, KEY_ZOOM, clamp_size, style_id};
use crate::{state, sys};

const SOURCE_RENAME: &CStr = c"source_rename";
const SOURCE_REMOVE: &CStr = c"source_remove";
/// Scene signals after which the list may differ. Each carries `(ptr scene, ptr item)`.
const SCENE_SIGNALS: [&CStr; 4] = [c"item_add", c"item_remove", c"item_select", c"item_deselect"];

/// Asks the engine to re-read the list. Any thread; returns at once.
pub fn changed() {
    if let Some(backend) = state::backend() {
        backend.chat_sources_changed();
    }
}

/// Calls `f` for every item of `scene`, items inside groups included.
///
/// # Safety
/// `scene` is a live scene or group; `f` must not add or remove items.
unsafe fn for_each_item(scene: *mut sys::obs_scene_t, f: &mut dyn FnMut(*mut sys::obs_sceneitem_t)) {
    type Visitor<'a> = &'a mut dyn FnMut(*mut sys::obs_sceneitem_t);
    unsafe extern "C" fn visit(
        _scene: *mut sys::obs_scene_t,
        item: *mut sys::obs_sceneitem_t,
        param: *mut c_void,
    ) -> bool {
        guard!(true, {
            // SAFETY: `param` is the visitor below, alive for the walk; libobs lends a live item
            // and holds the scene lock, so the item and its source stay valid during the call.
            unsafe {
                let f = &mut *param.cast::<Visitor<'_>>();
                f(item);
                let group = sys::obs_group_from_source(sys::obs_sceneitem_get_source(item));
                if !group.is_null() {
                    for_each_item(group, &mut **f);
                }
            }
            true
        })
    }
    let mut visitor: Visitor<'_> = f;
    // SAFETY: live scene (caller's contract); the visitor outlives the call.
    unsafe { sys::obs_scene_enum_items(scene, visit, (&raw mut visitor).cast()) };
}

/// The uuid of an item's source, if that source is a chat source.
///
/// # Safety
/// `item` is a live scene item.
unsafe fn chat_item_uuid(item: *mut sys::obs_sceneitem_t) -> Option<String> {
    // SAFETY: live item; the item holds a reference to its source.
    unsafe {
        let source = sys::obs_sceneitem_get_source(item);
        ChatSource::of_source(source)?;
        Some(to_string(sys::obs_source_get_uuid(source)))
    }
}

/// Every real scene (not groups), each with one reference.
fn scenes() -> Vec<SourceRef> {
    unsafe extern "C" fn visit(param: *mut c_void, source: *mut sys::obs_source_t) -> bool {
        guard!(true, {
            // SAFETY: libobs lends a live source; `param` is the vector below. A group is a scene
            // source too, but `obs_scene_from_source` only accepts real scenes.
            unsafe {
                if !sys::obs_scene_from_source(source).is_null()
                    && let Some(scene) = SourceRef::from_raw(sys::obs_source_get_ref(source))
                {
                    (*param.cast::<Vec<SourceRef>>()).push(scene);
                }
            }
            true
        })
    }
    let mut out: Vec<SourceRef> = Vec::new();
    // SAFETY: `visit` only takes references; nothing is created or destroyed in the walk.
    unsafe { sys::obs_enum_scenes(visit, (&raw mut out).cast()) };
    out
}

/// Every chat source, each with one reference, in libobs' order (oldest first).
fn chat_sources() -> Vec<SourceRef> {
    unsafe extern "C" fn visit(param: *mut c_void, source: *mut sys::obs_source_t) -> bool {
        guard!(true, {
            // SAFETY: libobs lends a live source; `param` is the vector below.
            unsafe {
                // A deleted source can live on for a moment (references still held): skip it.
                if ChatSource::of_source(source).is_some()
                    && !sys::obs_source_removed(source)
                    && let Some(chat) = SourceRef::from_raw(sys::obs_source_get_ref(source))
                {
                    (*param.cast::<Vec<SourceRef>>()).push(chat);
                }
            }
            true
        })
    }
    let mut out: Vec<SourceRef> = Vec::new();
    // SAFETY: `visit` only takes references; nothing is created or destroyed in the walk.
    unsafe { sys::obs_enum_sources(visit, (&raw mut out).cast()) };
    out
}

/// The scene the streamer is editing: the preview in studio mode, otherwise the current one.
/// UI thread.
fn edited_scene() -> Option<SourceRef> {
    // SAFETY: frontend calls on the UI thread; each result carries one reference.
    unsafe {
        if sys::obs_frontend_preview_program_mode_active()
            && let Some(scene) = SourceRef::from_raw(sys::obs_frontend_get_current_preview_scene())
        {
            return Some(scene);
        }
        SourceRef::from_raw(sys::obs_frontend_get_current_scene())
    }
}

/// Every chat source with its scenes, size, style and selection. UI thread.
pub fn list() -> Vec<ChatSourceInfo> {
    let mut placed: HashMap<String, Vec<String>> = HashMap::new();
    for scene in scenes() {
        let name = scene.name();
        // SAFETY: we hold a reference to the scene; the visitor only reads items.
        unsafe {
            for_each_item(sys::obs_scene_from_source(scene.raw()), &mut |item| {
                if let Some(uuid) = chat_item_uuid(item) {
                    let names = placed.entry(uuid).or_default();
                    if !names.contains(&name) {
                        names.push(name.clone());
                    }
                }
            });
        }
    }
    let mut selected: HashSet<String> = HashSet::new();
    if let Some(scene) = edited_scene() {
        // SAFETY: we hold a reference to the scene (null for a non-scene is checked); the
        // visitor only reads items.
        unsafe {
            let raw = sys::obs_scene_from_source(scene.raw());
            if !raw.is_null() {
                for_each_item(raw, &mut |item| {
                    if sys::obs_sceneitem_selected(item)
                        && let Some(uuid) = chat_item_uuid(item)
                    {
                        selected.insert(uuid);
                    }
                });
            }
        }
    }
    chat_sources()
        .into_iter()
        .map(|source| {
            let id = source.uuid();
            let settings = source.settings();
            let side = |key: &str| u32::try_from(clamp_size(settings.as_ref().map_or(0, |s| s.int(key)))).unwrap_or(0);
            ChatSourceInfo {
                name: source.name(),
                scenes: placed.remove(&id).unwrap_or_default(),
                width: side(KEY_WIDTH),
                height: side(KEY_HEIGHT),
                style: settings.as_ref().map(|s| style_id(&s.string(KEY_STYLE)).to_string()).unwrap_or_default(),
                zoom: streamchat_core::clamp_zoom(settings.as_ref().map_or(0, |s| s.int(KEY_ZOOM))),
                parts: streamchat_core::clean_parts(
                    &settings.as_ref().map(|s| s.string(KEY_PARTS)).unwrap_or_default(),
                )
                .to_string(),
                selected: selected.contains(&id),
                id,
            }
        })
        .collect()
}

/// Changes one chat source through `obs_source_update`, as if edited in its Properties: the
/// source applies it on its next frame and OBS saves it with the scene collection. UI thread.
pub fn update(id: &str, change: &ChatSourceUpdate) -> Result<(), String> {
    let source = SourceRef::by_uuid(id).ok_or_else(|| t!("Plugin.Error.SourceGone"))?;
    // SAFETY: we hold a reference to the source for the check.
    if unsafe { ChatSource::of_source(source.raw()) }.is_none() {
        return Err(t!("Plugin.Error.SourceGone"));
    }
    let settings = Data::new().ok_or_else(|| t!("Plugin.Error.Timeout"))?;
    if let Some(style) = &change.style {
        settings.set_string(KEY_STYLE, style_id(style));
    }
    if let Some(width) = change.width {
        settings.set_int(KEY_WIDTH, clamp_size(i64::from(width)));
    }
    if let Some(height) = change.height {
        settings.set_int(KEY_HEIGHT, clamp_size(i64::from(height)));
    }
    if let Some(parts) = &change.parts {
        settings.set_string(KEY_PARTS, streamchat_core::clean_parts(parts));
    }
    if let Some(zoom) = change.zoom {
        settings.set_int(KEY_ZOOM, i64::from(streamchat_core::clamp_zoom(i64::from(zoom))));
    }
    source.update(&settings);
    log::info!(target: "plugin", "chat source \"{}\" changed from the settings page", source.name());
    changed();
    Ok(())
}

/// A scene signal `(ptr scene, ptr item)`: an item was added, removed, selected or deselected.
/// Any thread, possibly with the scene locked: only looks at the item.
unsafe extern "C" fn on_scene_item(_data: *mut c_void, cd: *mut sys::calldata_t) {
    guard!((), {
        let mut item: *mut sys::obs_sceneitem_t = std::ptr::null_mut();
        // SAFETY: libobs' calldata; a pointer argument is copied into `item`.
        let found = unsafe {
            sys::calldata_get_data(cd, c"item".as_ptr(), (&raw mut item).cast(), size_of::<*mut sys::obs_sceneitem_t>())
        };
        // SAFETY: the item is alive for the duration of the signal.
        if found && !item.is_null() && unsafe { chat_item_uuid(item) }.is_some() {
            changed();
        }
    })
}

/// libobs' `source_rename` and `source_remove`: names and the list may have changed. Renames
/// and removals are rare, so every one counts (a renamed scene shows in the list too).
unsafe extern "C" fn on_global(_data: *mut c_void, _cd: *mut sys::calldata_t) {
    guard!((), changed())
}

/// Connects to (or disconnects from) the item signals of one scene or group.
///
/// # Safety
/// `handler` is the live signal handler of a scene or group.
pub unsafe fn wire_scene(handler: *mut sys::signal_handler_t, connect: bool) {
    for signal in SCENE_SIGNALS {
        // SAFETY: live handler (caller's contract); libobs ignores a duplicate connection.
        unsafe {
            if connect {
                sys::signal_handler_connect(handler, signal.as_ptr(), on_scene_item, std::ptr::null_mut());
            } else {
                sys::signal_handler_disconnect(handler, signal.as_ptr(), on_scene_item, std::ptr::null_mut());
            }
        }
    }
}

fn wire_global(connect: bool) {
    // SAFETY: the global handler lives as long as libobs.
    unsafe {
        let handler = sys::obs_get_signal_handler();
        if handler.is_null() {
            return;
        }
        for signal in [SOURCE_RENAME, SOURCE_REMOVE] {
            if connect {
                sys::signal_handler_connect(handler, signal.as_ptr(), on_global, std::ptr::null_mut());
            } else {
                sys::signal_handler_disconnect(handler, signal.as_ptr(), on_global, std::ptr::null_mut());
            }
        }
    }
}

/// Starts watching renames and removals. During `obs_module_load`.
pub fn start() {
    wire_global(true);
}

/// Stops watching. On `OBS_FRONTEND_EVENT_EXIT`.
pub fn stop() {
    wire_global(false);
}
