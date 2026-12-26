//! Sources, scenes and the canvas.

use std::ptr::NonNull;

use super::data::Data;
use super::text::{cstring, to_string};
use crate::sys;

/// Read access shared by owned and borrowed source handles.
pub trait Source {
    /// The live source. Implementations guarantee it stays valid while `self` exists.
    fn raw(&self) -> *mut sys::obs_source_t;

    fn name(&self) -> String {
        // SAFETY: live source; the name is copied immediately.
        unsafe { to_string(sys::obs_source_get_name(self.raw())) }
    }

    fn uuid(&self) -> String {
        // SAFETY: live source; the uuid is copied immediately.
        unsafe { to_string(sys::obs_source_get_uuid(self.raw())) }
    }

    fn settings(&self) -> Option<Data> {
        // SAFETY: live source; the result carries one reference.
        unsafe { Data::from_raw(sys::obs_source_get_settings(self.raw())) }
    }

    /// Whether it is on some screen: in a scene that is shown, in a preview or a window.
    fn showing(&self) -> bool {
        // SAFETY: live source.
        unsafe { sys::obs_source_showing(self.raw()) }
    }

    /// Merges `settings` into the source's settings. For video sources libobs applies them on
    /// the next frame of the graphics thread.
    fn update(&self, settings: &Data) {
        // SAFETY: live source and settings.
        unsafe { sys::obs_source_update(self.raw(), settings.as_ptr()) };
    }

    /// Has an open Properties window of this source build its fields again.
    fn refresh_properties(&self) {
        // SAFETY: live source; the signal's receiver in the frontend passes it on to the UI thread.
        unsafe { sys::obs_source_update_properties(self.raw()) };
    }
}

/// One strong reference to a source.
pub struct SourceRef(NonNull<sys::obs_source_t>);

// SAFETY: libobs sources are reference counted atomically and their API is thread-safe.
unsafe impl Send for SourceRef {}
unsafe impl Sync for SourceRef {}

impl SourceRef {
    /// Takes over a reference the caller owns.
    ///
    /// # Safety
    /// `ptr` is null or a valid `obs_source_t*` carrying a reference that is now ours.
    pub unsafe fn from_raw(ptr: *mut sys::obs_source_t) -> Option<SourceRef> {
        NonNull::new(ptr).map(SourceRef)
    }

    /// A new user-visible source (it still has to be added to a scene).
    pub fn create(id: &str, name: &str, settings: &Data) -> Option<SourceRef> {
        let (id, name) = (cstring(id), cstring(name));
        // SAFETY: valid strings and settings; the result carries one reference.
        unsafe {
            SourceRef::from_raw(sys::obs_source_create(
                id.as_ptr(),
                name.as_ptr(),
                settings.as_ptr(),
                std::ptr::null_mut(),
            ))
        }
    }

    /// A private source: never saved, never listed, owned by whoever created it.
    pub fn create_private(id: &str, name: &str, settings: &Data) -> Option<SourceRef> {
        let (id, name) = (cstring(id), cstring(name));
        // SAFETY: valid strings and settings; the result carries one reference.
        unsafe { SourceRef::from_raw(sys::obs_source_create_private(id.as_ptr(), name.as_ptr(), settings.as_ptr())) }
    }

    /// A source of its own that is like this one, filters included.
    pub fn duplicate(&self, name: &str) -> Option<SourceRef> {
        let name = cstring(name);
        // SAFETY: we hold a reference and the string is valid; the result carries one reference.
        unsafe { SourceRef::from_raw(sys::obs_source_duplicate(self.raw(), name.as_ptr(), false)) }
    }

    pub fn by_name(name: &str) -> Option<SourceRef> {
        let name = cstring(name);
        // SAFETY: valid string; the result carries one reference.
        unsafe { SourceRef::from_raw(sys::obs_get_source_by_name(name.as_ptr())) }
    }

    pub fn by_uuid(uuid: &str) -> Option<SourceRef> {
        let uuid = cstring(uuid);
        // SAFETY: valid string; the result carries one reference.
        unsafe { SourceRef::from_raw(sys::obs_get_source_by_uuid(uuid.as_ptr())) }
    }
}

impl Source for SourceRef {
    fn raw(&self) -> *mut sys::obs_source_t {
        self.0.as_ptr()
    }
}

impl Clone for SourceRef {
    fn clone(&self) -> SourceRef {
        // SAFETY: we hold a reference, so the source is alive and `get_ref` cannot fail.
        unsafe { sys::obs_source_get_ref(self.raw()) };
        SourceRef(self.0)
    }
}

impl Drop for SourceRef {
    fn drop(&mut self) {
        // SAFETY: we own exactly one reference.
        unsafe { sys::obs_source_release(self.raw()) };
    }
}

/// A source this plugin does not hold a reference to: the chat source itself, which libobs
/// keeps alive for as long as its private data (and so this handle) exists.
#[derive(Clone, Copy)]
pub struct SourcePtr(NonNull<sys::obs_source_t>);

// SAFETY: see `SourceRef`; lifetime is guaranteed by the creator of the handle.
unsafe impl Send for SourcePtr {}
unsafe impl Sync for SourcePtr {}

impl SourcePtr {
    /// # Safety
    /// `ptr` must stay valid for as long as the handle (and every copy of it) is used.
    pub unsafe fn new(ptr: *mut sys::obs_source_t) -> Option<SourcePtr> {
        NonNull::new(ptr).map(SourcePtr)
    }
}

impl SourcePtr {
    /// A reference of its own, or `None` if the source is being destroyed already.
    pub fn upgrade(self) -> Option<SourceRef> {
        // SAFETY: the pointer is valid (contract of `new`); the result carries one reference.
        unsafe { SourceRef::from_raw(sys::obs_source_get_ref(self.raw())) }
    }
}

impl Source for SourcePtr {
    fn raw(&self) -> *mut sys::obs_source_t {
        self.0.as_ptr()
    }
}

/// Adds `source` to the scene `scene` with its top-left corner at `(x, y)`. False if `scene` is
/// not a scene or libobs refused.
pub fn add_to_scene(scene: &SourceRef, source: &SourceRef, x: f32, y: f32) -> bool {
    // SAFETY: both are live; `obs_scene_from_source` and `obs_scene_add` do not change the
    // caller's references (the scene keeps its own reference to `source`).
    unsafe {
        let scene = sys::obs_scene_from_source(scene.raw());
        if scene.is_null() {
            return false;
        }
        let item = sys::obs_scene_add(scene, source.raw());
        if item.is_null() {
            return false;
        }
        sys::obs_sceneitem_set_pos(item, &sys::vec2 { x, y });
        true
    }
}

/// The base (canvas) size of the main video output.
pub fn canvas_size() -> Option<(u32, u32)> {
    let mut info = sys::obs_video_info::default();
    // SAFETY: `info` is a correctly laid out out-parameter.
    let ok = unsafe { sys::obs_get_video_info(&mut info) };
    (ok && info.base_width > 0 && info.base_height > 0).then_some((info.base_width, info.base_height))
}
