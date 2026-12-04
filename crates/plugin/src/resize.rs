//! "Resize instead of scaling": dragging the frame of a Stream Chat item in OBS changes the size
//! of the chat area while the text keeps its size, as if Width and Height were typed in
//! Properties.
//!
//! OBS answers a drag of the red handles by changing the scene item's scale, which would scale
//! the text with the frame. This module turns that scale back into the source's own size:
//!
//! * Every scene and group signals `item_transform` when one of its items is moved or scaled or
//!   its source changes size. The plugin connects to it on each scene or group as it is created
//!   (libobs' global `source_create` signal, which also covers scene collections loaded later)
//!   and, as a safety net, on every existing scene after loading and after a scene-collection
//!   switch. libobs ignores a second identical connection, and a scene's connections end with
//!   the scene, so nothing is tracked per scene. Everything is disconnected on exit.
//! * The signal arrives on the UI thread (a drag in the preview) or on the graphics thread (a
//!   size change, items inside groups), sometimes with the scene locked. The handler only notes
//!   which item changed (scene uuid and item id) and returns.
//! * A small thread waits until no change has come for [`QUIET`] and no mouse button is held, so
//!   a drag that pauses is never fought, then posts the conversion to the UI thread.
//! * The conversion sets the new size, then the scale back to 1 (keeping a flip). The position
//!   stays: the frame keeps its size, so the same anchor keeps it in place whatever the item's
//!   alignment and rotation. The transforms this causes have a scale of 1 and are ignored, so
//!   the plugin never reacts to its own changes.

use std::ffi::{CStr, c_void};
use std::mem;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::chat_source::ChatSource;
use crate::logging::guard;
use crate::obs::{Source, SourceRef, to_string};
use crate::view::{self, Resized};
use crate::{platform, sources, sys, ui};

/// How long the frame must stay still before it is converted.
const QUIET: Duration = Duration::from_millis(150);

const SOURCE_CREATE: &CStr = c"source_create";
const ITEM_TRANSFORM: &CStr = c"item_transform";

/// A scene item waiting to be converted. Items are named, not held: either may be gone by the
/// time the UI thread gets to it.
#[derive(Clone, Debug, PartialEq)]
struct Pending {
    scene: String,
    item: i64,
}

struct Queue {
    items: Vec<Pending>,
    /// When the items are due, unless something else changes first.
    due: Option<Instant>,
    worker: bool,
    stopped: bool,
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue { items: Vec::new(), due: None, worker: false, stopped: false });
static WAKE: Condvar = Condvar::new();

fn queue() -> MutexGuard<'static, Queue> {
    QUEUE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Notes a changed item and restarts the quiet period.
fn note(pending: Pending) {
    let mut queue = queue();
    if queue.stopped {
        return;
    }
    if !queue.items.contains(&pending) {
        queue.items.push(pending);
    }
    queue.due = Some(Instant::now() + QUIET);
    if !queue.worker {
        match std::thread::Builder::new().name("stream-chat-resize".into()).spawn(wait_for_quiet) {
            Ok(_) => queue.worker = true,
            Err(e) => {
                log::warn!(target: "plugin", "cannot start the resize thread: {e}");
                queue.items.clear();
                return;
            }
        }
    }
    WAKE.notify_one();
}

/// The debounce thread: hands the noted items to the UI thread once the frame stays still.
fn wait_for_quiet() {
    let mut queue = queue();
    loop {
        if queue.stopped {
            return;
        }
        let Some(due) = queue.due else {
            queue = WAKE.wait(queue).unwrap_or_else(|poisoned| poisoned.into_inner());
            continue;
        };
        let now = Instant::now();
        if now < due {
            queue = WAKE.wait_timeout(queue, due - now).map_or_else(|poisoned| poisoned.into_inner().0, |(q, _)| q);
        } else if platform::mouse_button_down() {
            // Still dragging, only paused: converting now would fight the mouse.
            queue.due = Some(now + QUIET);
        } else {
            queue.due = None;
            let items = mem::take(&mut queue.items);
            drop(queue);
            ui::post(move || convert_all(items));
            queue = self::queue();
        }
    }
}

/// What a scene item of a chat source should become, or `None` when it should stay as it is.
///
/// # Safety
/// `item` is a live scene item.
unsafe fn conversion<'a>(item: *mut sys::obs_sceneitem_t) -> Option<(&'a ChatSource, Resized)> {
    // SAFETY: live item (caller's contract); the item holds a reference to its source.
    let chat = unsafe { ChatSource::of_source(sys::obs_sceneitem_get_source(item)) }?;
    // An item with a bounding box is sized by OBS from that box: OBS recomputes the scale every
    // frame so the source fills it, and the drag changes the box, not the scale. A new source
    // size would simply be scaled back into the box, so such items (a deliberate choice made in
    // Edit Transform, "Stretch to screen" among them) are left alone.
    // SAFETY: live item.
    if !chat.resizes() || unsafe { sys::obs_sceneitem_get_bounds_type(item) } != sys::OBS_BOUNDS_NONE {
        return None;
    }
    let mut scale = sys::vec2::default();
    let mut crop = sys::obs_sceneitem_crop::default();
    // SAFETY: live item; both out-parameters are correctly laid out.
    unsafe {
        sys::obs_sceneitem_get_scale(item, &mut scale);
        sys::obs_sceneitem_get_crop(item, &mut crop);
    }
    let (width, height) = chat.size();
    let crop_x = i64::from(crop.left) + i64::from(crop.right);
    let crop_y = i64::from(crop.top) + i64::from(crop.bottom);
    view::resized(width, height, crop_x, crop_y, scale.x, scale.y).map(|resized| (chat, resized))
}

/// A pointer argument of a signal.
///
/// # Safety
/// `cd` is the calldata libobs passed to a signal handler.
unsafe fn arg<T>(cd: *mut sys::calldata_t, name: &CStr) -> *mut T {
    let mut ptr: *mut T = std::ptr::null_mut();
    // SAFETY: libobs copies exactly `size` bytes into `ptr` when the argument is a pointer.
    let found = unsafe { sys::calldata_get_data(cd, name.as_ptr(), (&raw mut ptr).cast(), size_of::<*mut T>()) };
    if found { ptr } else { std::ptr::null_mut() }
}

/// `item_transform` of a scene or group. Any thread, possibly with the scene locked: only reads
/// the item and notes it.
unsafe extern "C" fn on_item_transform(_data: *mut c_void, cd: *mut sys::calldata_t) {
    guard!((), {
        // SAFETY: libobs' calldata for `item_transform(ptr scene, ptr item)`.
        let (scene, item) =
            unsafe { (arg::<sys::obs_scene_t>(cd, c"scene"), arg::<sys::obs_sceneitem_t>(cd, c"item")) };
        if scene.is_null() || item.is_null() {
            return;
        }
        // SAFETY: both are alive for the duration of the signal.
        unsafe {
            if conversion(item).is_none() {
                return;
            }
            let scene = to_string(sys::obs_source_get_uuid(sys::obs_scene_get_source(scene)));
            note(Pending { scene, item: sys::obs_sceneitem_get_id(item) });
        }
    })
}

/// Converts the noted items that still need it. UI thread.
fn convert_all(items: Vec<Pending>) {
    for pending in items {
        convert(&pending);
    }
}

struct Found {
    id: i64,
    /// The item with that id, with a reference taken while the scene was locked.
    item: *mut sys::obs_sceneitem_t,
}

unsafe extern "C" fn find_item(
    _scene: *mut sys::obs_scene_t,
    item: *mut sys::obs_sceneitem_t,
    param: *mut c_void,
) -> bool {
    guard!(false, {
        // SAFETY: `param` is the `Found` on the caller's stack; libobs lends a live item and holds
        // the scene lock, so taking a reference here cannot race with its removal.
        unsafe {
            let found = &mut *param.cast::<Found>();
            if sys::obs_sceneitem_get_id(item) != found.id {
                return true;
            }
            sys::obs_sceneitem_addref(item);
            found.item = item;
            false
        }
    })
}

fn convert(pending: &Pending) {
    let Some(scene_source) = SourceRef::by_uuid(&pending.scene) else { return };
    // SAFETY: we hold a reference to the scene source; a scene or a group yields its scene.
    let item = unsafe {
        let mut scene = sys::obs_scene_from_source(scene_source.raw());
        if scene.is_null() {
            scene = sys::obs_group_from_source(scene_source.raw());
        }
        if scene.is_null() {
            return;
        }
        let mut found = Found { id: pending.item, item: std::ptr::null_mut() };
        sys::obs_scene_enum_items(scene, find_item, (&raw mut found).cast());
        if found.item.is_null() {
            return;
        }
        found.item
    };
    // SAFETY: we hold a reference to the item.
    if let Some((chat, resized)) = unsafe { conversion(item) } {
        chat.resize_now(resized.width, resized.height);
        let unit = |flip: bool| if flip { -1.0 } else { 1.0 };
        let scale = sys::vec2 { x: unit(resized.flip_x), y: unit(resized.flip_y) };
        // SAFETY: we hold a reference to the item. This emits `item_transform` again, with a
        // scale of 1, which `conversion` ignores.
        unsafe { sys::obs_sceneitem_set_scale(item, &scale) };
        log::info!(
            target: "plugin",
            "chat source in scene \"{}\" resized to {}x{} instead of scaled",
            scene_source.name(),
            resized.width,
            resized.height
        );
    }
    // SAFETY: releases the reference taken above.
    unsafe { sys::obs_sceneitem_release(item) };
}

/// Connects to (or disconnects from) one scene or group, for this module and for the chat
/// source list (`sources`); other sources are skipped.
///
/// # Safety
/// `source` is a live source.
unsafe fn wire_scene(source: *mut sys::obs_source_t, connect: bool) {
    // SAFETY: live source (caller's contract); scenes and groups declare `item_transform` in
    // their `create`, before anyone can see them. libobs ignores a duplicate connection.
    unsafe {
        if sys::obs_source_get_type(source) != sys::OBS_SOURCE_TYPE_SCENE {
            return;
        }
        let handler = sys::obs_source_get_signal_handler(source);
        if handler.is_null() {
            return;
        }
        if connect {
            sys::signal_handler_connect(handler, ITEM_TRANSFORM.as_ptr(), on_item_transform, std::ptr::null_mut());
        } else {
            sys::signal_handler_disconnect(handler, ITEM_TRANSFORM.as_ptr(), on_item_transform, std::ptr::null_mut());
        }
        // The list of chat sources shown in the settings follows items of this scene too.
        sources::wire_scene(handler, connect);
    }
}

/// libobs' global `source_create`: a new scene or group gets connected. Creating thread.
unsafe extern "C" fn on_source_create(_data: *mut c_void, cd: *mut sys::calldata_t) {
    guard!((), {
        // SAFETY: libobs' calldata for `source_create(ptr source)`; the source is alive.
        unsafe {
            let source = arg::<sys::obs_source_t>(cd, c"source");
            if !source.is_null() {
                wire_scene(source, true);
            }
        }
    })
}

fn wire_existing_scenes(connect: bool) {
    unsafe extern "C" fn visit(param: *mut c_void, source: *mut sys::obs_source_t) -> bool {
        guard!(true, {
            // SAFETY: libobs lends a live source; `param` is the flag below.
            unsafe { wire_scene(source, *param.cast::<bool>()) };
            true
        })
    }
    let mut connect = connect;
    // SAFETY: `visit` only (dis)connects signals; nothing is created or destroyed in the walk.
    unsafe { sys::obs_enum_scenes(visit, (&raw mut connect).cast()) };
}

/// Starts watching scenes. During `obs_module_load`.
pub fn start() {
    // SAFETY: the global handler lives as long as libobs; disconnected in `stop`.
    unsafe {
        let handler = sys::obs_get_signal_handler();
        if !handler.is_null() {
            sys::signal_handler_connect(handler, SOURCE_CREATE.as_ptr(), on_source_create, std::ptr::null_mut());
        }
    }
    wire_existing_scenes(true);
}

/// Connects scenes that already exist: after loading and after a scene-collection switch.
pub fn connect_existing_scenes() {
    wire_existing_scenes(true);
}

/// Stops watching and drops what was pending. On `OBS_FRONTEND_EVENT_EXIT`.
pub fn stop() {
    // SAFETY: same handler, callback and data as connected in `start`.
    unsafe {
        let handler = sys::obs_get_signal_handler();
        if !handler.is_null() {
            sys::signal_handler_disconnect(handler, SOURCE_CREATE.as_ptr(), on_source_create, std::ptr::null_mut());
        }
    }
    wire_existing_scenes(false);
    let mut queue = queue();
    queue.stopped = true;
    queue.items.clear();
    WAKE.notify_all();
}
