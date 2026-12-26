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
use std::sync::{Mutex, PoisonError};

use streamchat_core::{ChatSize, ChatSourceInfo, ChatSourceUpdate, t};

use crate::chat_source::ChatSource;
use crate::logging::guard;
use crate::obs::{Data, Source, SourceRef, canvas_size, to_string};
use crate::view::{
    KEY_HEIGHT, KEY_PARTS, KEY_STYLE, KEY_WIDTH, KEY_ZOOM, clamp_size, fitted, inside, style_id, unique_name,
};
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
pub(crate) unsafe fn for_each_item(scene: *mut sys::obs_scene_t, f: &mut dyn FnMut(*mut sys::obs_sceneitem_t)) {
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
pub(crate) fn scenes() -> Vec<SourceRef> {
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
pub(crate) fn edited_scene() -> Option<SourceRef> {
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
    let mut doubled: HashMap<String, Vec<String>> = HashMap::new();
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
        let copies = own_items(&scene);
        for (i, (uuid, _)) in copies.iter().enumerate() {
            if copies[..i].iter().filter(|(other, _)| other == uuid).count() == 1 {
                doubled.entry(uuid.clone()).or_default().push(name.clone());
            }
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
                doubled: doubled.remove(&id).unwrap_or_default(),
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

/// A scene item with one reference.
struct Item(*mut sys::obs_sceneitem_t);

impl Drop for Item {
    fn drop(&mut self) {
        // SAFETY: we own exactly one reference.
        unsafe { sys::obs_sceneitem_release(self.0) };
    }
}

/// The chat sources that stand in this scene itself, not in a group: the uuid of each and its item, from the
/// lowest to the topmost.
fn own_items(scene: &SourceRef) -> Vec<(String, Item)> {
    let mut out = Vec::new();
    // SAFETY: we hold a reference to the scene; the visitor only takes references to live items.
    unsafe {
        let raw = sys::obs_scene_from_source(scene.raw());
        for_each_item(raw, &mut |item| {
            if sys::obs_sceneitem_get_scene(item) == raw
                && let Some(uuid) = chat_item_uuid(item)
            {
                sys::obs_sceneitem_addref(item);
                out.push((uuid, Item(item)));
            }
        });
    }
    out
}

/// Gives copies of a chat source a source of their own (see `Host::split_chat_source`). OBS pastes a copied source as
/// another view of the same one: whatever is changed, or renamed, changes in both. UI thread.
pub fn split(id: &str, only: &str) -> Result<(), String> {
    let source = SourceRef::by_uuid(id).ok_or_else(|| t!("Plugin.Error.SourceGone"))?;
    // SAFETY: we hold a reference to the source for the check.
    if unsafe { ChatSource::of_source(source.raw()) }.is_none() {
        return Err(t!("Plugin.Error.SourceGone"));
    }
    for scene in scenes() {
        if !only.is_empty() && scene.name() != only {
            continue;
        }
        let copies = own_items(&scene).into_iter().filter(|(uuid, _)| uuid == id);
        for (_, old) in copies.skip(usize::from(only.is_empty())) {
            let name = unique_name(&source.name(), |name| SourceRef::by_name(name).is_some());
            let own = source.duplicate(&name).ok_or_else(|| t!("Plugin.Error.CreateFailed"))?;
            // SAFETY: we hold references to the scene, the new source and the old item.
            if !unsafe { replace(&scene, &old, &own) } {
                return Err(t!("Plugin.Error.CreateFailed"));
            }
            log::info!(target: "plugin", "a copy of \"{}\" is now \"{}\"", source.name(), own.name());
        }
    }
    changed();
    Ok(())
}

/// Puts `own` into the scene exactly where the item `old` is, and takes that one out.
///
/// # Safety
/// `old` is an item of `scene` itself, not of a group in it. UI thread.
unsafe fn replace(scene: &SourceRef, old: &Item, own: &SourceRef) -> bool {
    let from = old.0;
    // SAFETY: everything is alive (caller's contract); the out-parameters are correctly laid out. No scene lock is
    // held: the walk below only counts.
    unsafe {
        let raw = sys::obs_scene_from_source(scene.raw());
        let (mut place, mut n) = (0, 0);
        for_each_item(raw, &mut |item| {
            if sys::obs_sceneitem_get_scene(item) == raw {
                if item == from {
                    place = n;
                }
                n += 1;
            }
        });
        let to = sys::obs_scene_add(raw, own.raw());
        if to.is_null() {
            return false;
        }
        let (mut at, mut scale, mut bounds) = (sys::vec2::default(), sys::vec2::default(), sys::vec2::default());
        let mut crop = sys::obs_sceneitem_crop::default();
        sys::obs_sceneitem_get_pos(from, &mut at);
        sys::obs_sceneitem_get_scale(from, &mut scale);
        sys::obs_sceneitem_get_bounds(from, &mut bounds);
        sys::obs_sceneitem_get_crop(from, &mut crop);
        sys::obs_sceneitem_set_alignment(to, sys::obs_sceneitem_get_alignment(from));
        sys::obs_sceneitem_set_rot(to, sys::obs_sceneitem_get_rot(from));
        sys::obs_sceneitem_set_bounds_type(to, sys::obs_sceneitem_get_bounds_type(from));
        sys::obs_sceneitem_set_bounds_alignment(to, sys::obs_sceneitem_get_bounds_alignment(from));
        sys::obs_sceneitem_set_bounds(to, &bounds);
        sys::obs_sceneitem_set_crop(to, &crop);
        sys::obs_sceneitem_set_scale(to, &scale);
        sys::obs_sceneitem_set_pos(to, &at);
        sys::obs_sceneitem_set_scale_filter(to, sys::obs_sceneitem_get_scale_filter(from));
        sys::obs_sceneitem_set_blending_mode(to, sys::obs_sceneitem_get_blending_mode(from));
        sys::obs_sceneitem_set_visible(to, sys::obs_sceneitem_visible(from));
        let (selected, locked) = (sys::obs_sceneitem_selected(from), sys::obs_sceneitem_locked(from));
        sys::obs_sceneitem_remove(from);
        sys::obs_sceneitem_set_order_position(to, place);
        sys::obs_sceneitem_select(to, selected);
        sys::obs_sceneitem_set_locked(to, locked);
        true
    }
}

/// What a chat source was like before [`fit`] changed it.
struct Unfitted {
    id: String,
    size: (u32, u32),
    /// The uuid of a scene, an item in it, and where that stood.
    places: Vec<(String, i64, sys::vec2)>,
}

/// The way back from the last [`fit`].
static UNFITTED: Mutex<Option<Unfitted>> = Mutex::new(None);

/// Gives one chat source this size, as far as the canvas allows, and moves it where a part of it
/// would be outside of the canvas. `None` takes that back. Other sources are not touched. UI thread.
pub fn fit(id: &str, size: Option<ChatSize>) -> Result<(), String> {
    let mut unfitted = UNFITTED.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(size) = size else {
        let Some(before) = unfitted.take_if(|before| before.id == id) else { return Ok(()) };
        resize(id, before.size)?;
        for_each_placed(id, &mut |scene, item| {
            // SAFETY: the item is alive during the call.
            unsafe {
                let item_id = sys::obs_sceneitem_get_id(item);
                if let Some((.., at)) = before.places.iter().find(|(s, i, _)| *s == scene && *i == item_id) {
                    sys::obs_sceneitem_set_pos(item, at);
                }
            }
        });
        return Ok(());
    };
    let was = list().into_iter().find(|s| s.id == id).ok_or_else(|| t!("Plugin.Error.SourceGone"))?;
    let canvas = canvas_size().ok_or_else(|| t!("Plugin.Error.Timeout"))?;
    let (width, height) = fitted(size, canvas.0, canvas.1);
    let side = |px: i64| u32::try_from(px).unwrap_or_default();
    resize(id, (side(width), side(height)))?;
    let mut places = Vec::new();
    for_each_placed(id, &mut |scene, item| {
        // SAFETY: the item is alive during the call.
        unsafe {
            let (at, to) = moved_inside(item, (width, height), canvas);
            sys::obs_sceneitem_set_pos(item, &to);
            places.push((scene.to_string(), sys::obs_sceneitem_get_id(item), at));
        }
    });
    *unfitted = Some(Unfitted { id: id.to_string(), size: (was.width, was.height), places });
    Ok(())
}

fn resize(id: &str, (width, height): (u32, u32)) -> Result<(), String> {
    update(id, &ChatSourceUpdate { width: Some(width), height: Some(height), ..ChatSourceUpdate::default() })
}

/// Calls `f` with the uuid of the scene for every item of this source that stands in a scene as it
/// is: not in a group, not turned or mirrored, and not in a box that OBS fits it into.
fn for_each_placed(id: &str, f: &mut dyn FnMut(&str, *mut sys::obs_sceneitem_t)) {
    for scene in scenes() {
        let uuid = scene.uuid();
        // SAFETY: we hold a reference to the scene; the items are alive during the walk, and moving
        // one adds or removes none.
        unsafe {
            let raw = sys::obs_scene_from_source(scene.raw());
            for_each_item(raw, &mut |item| {
                if sys::obs_sceneitem_get_scene(item) != raw || chat_item_uuid(item).as_deref() != Some(id) {
                    return;
                }
                let mut scale = sys::vec2::default();
                sys::obs_sceneitem_get_scale(item, &mut scale);
                let straight = sys::obs_sceneitem_get_rot(item) == 0.0 && scale.x > 0.0 && scale.y > 0.0;
                if straight && sys::obs_sceneitem_get_bounds_type(item) == sys::OBS_BOUNDS_NONE {
                    f(&uuid, item);
                }
            });
        }
    }
}

/// Where an item stands, and where all of it is on the canvas once its source has this size.
///
/// # Safety
/// `item` is a live scene item.
unsafe fn moved_inside(
    item: *mut sys::obs_sceneitem_t,
    (width, height): (i64, i64),
    canvas: (u32, u32),
) -> (sys::vec2, sys::vec2) {
    let (mut at, mut scale) = (sys::vec2::default(), sys::vec2::default());
    let mut crop = sys::obs_sceneitem_crop::default();
    // SAFETY: live item (caller's contract); the out-parameters are correctly laid out.
    let align = unsafe {
        sys::obs_sceneitem_get_pos(item, &mut at);
        sys::obs_sceneitem_get_scale(item, &mut scale);
        sys::obs_sceneitem_get_crop(item, &mut crop);
        sys::obs_sceneitem_get_alignment(item)
    };
    let seen = |size: i64, crop: i32, scale: f32| (size - i64::from(crop)).max(0) as f32 * scale;
    let size = (seen(width, crop.left + crop.right, scale.x), seen(height, crop.top + crop.bottom, scale.y));
    let (x, y) = inside((at.x, at.y), size, align, (canvas.0 as f32, canvas.1 as f32));
    (at, sys::vec2 { x, y })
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
