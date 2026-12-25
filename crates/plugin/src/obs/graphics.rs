//! The graphics context, outside of the callbacks that have it already.

use std::marker::PhantomData;

use crate::sys;

/// Keeps the graphics context for this thread. All others wait for it meanwhile, OBS's own drawing
/// included, so it is to be given back soon. A thread may take it several times.
///
/// Whoever also needs a lock that is taken while OBS draws takes that one after the context.
pub struct Graphics(PhantomData<*mut ()>);

impl Graphics {
    pub fn enter() -> Graphics {
        // SAFETY: no preconditions; given back on the same thread by `drop`.
        unsafe { sys::obs_enter_graphics() };
        Graphics(PhantomData)
    }
}

impl Drop for Graphics {
    fn drop(&mut self) {
        // SAFETY: this thread has it, from `enter`.
        unsafe { sys::obs_leave_graphics() };
    }
}
