//! Parts of the plugin in OBS's own measurements.

use std::ffi::CStr;

use crate::sys;

/// Measures until it is dropped. When OBS closes, its log says how often everything with this name was
/// done and how long it took, next to its own work in the same thread.
///
/// Not to be moved to another thread: OBS keeps a list for each.
pub struct Measured(&'static CStr, std::marker::PhantomData<*mut ()>);

impl Measured {
    pub fn start(name: &'static CStr) -> Measured {
        // SAFETY: OBS keeps the pointer, and the text is there for as long as the plugin is, which is
        // never unloaded (see `platform::pin_module`).
        unsafe { sys::profile_start(name.as_ptr()) };
        Measured(name, std::marker::PhantomData)
    }
}

impl Drop for Measured {
    fn drop(&mut self) {
        // SAFETY: the very pointer it was started with, in the same thread, and values are dropped in
        // the opposite order.
        unsafe { sys::profile_end(self.0.as_ptr()) };
    }
}
