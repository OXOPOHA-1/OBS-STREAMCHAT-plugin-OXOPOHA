//! Running code on the OBS Studio UI (Qt main) thread.
//!
//! The frontend API and Qt have no locking: they may only be touched from the UI thread. The
//! engine calls its host from its own threads, so those calls are posted with `obs_queue_task`.
//! Waiting for a result uses our own timeout instead of libobs' blocking wait, so a busy or
//! closing UI can never hang the caller forever, and nothing ever waits on the graphics or
//! destroy threads (the UI thread itself waits on graphics, which would deadlock).

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use crate::logging::guard;
use crate::sys;

/// How long a caller waits for the UI thread before giving up.
const WAIT: Duration = Duration::from_secs(5);

/// Whether the frontend accepts calls: from module load until `OBS_FRONTEND_EVENT_EXIT`.
static FRONTEND_ALIVE: AtomicBool = AtomicBool::new(false);

pub fn set_frontend_alive(alive: bool) {
    FRONTEND_ALIVE.store(alive, Ordering::Release);
}

pub fn frontend_alive() -> bool {
    FRONTEND_ALIVE.load(Ordering::Acquire)
}

/// Whether the caller runs on the UI thread.
pub fn on_ui_thread() -> bool {
    // SAFETY: no preconditions.
    unsafe { sys::obs_in_task_thread(sys::OBS_TASK_UI) }
}

/// Whether the caller runs on a thread that must never wait for the UI.
fn must_not_wait() -> bool {
    // SAFETY: no preconditions.
    unsafe { sys::obs_in_task_thread(sys::OBS_TASK_GRAPHICS) || sys::obs_in_task_thread(sys::OBS_TASK_DESTROY) }
}

type Task = Box<dyn FnOnce() + Send>;

unsafe extern "C" fn run_task(param: *mut c_void) {
    guard!((), {
        // SAFETY: `param` came from `Box::into_raw` in `post` and is consumed exactly once.
        let task = unsafe { Box::from_raw(param.cast::<Task>()) };
        if frontend_alive() {
            task();
        }
    })
}

/// Runs `f` on the UI thread: now if already there, otherwise soon. Dropped silently once the
/// frontend is closing.
pub fn post(f: impl FnOnce() + Send + 'static) {
    if !frontend_alive() {
        return;
    }
    if on_ui_thread() {
        f();
        return;
    }
    let task: Box<Task> = Box::new(Box::new(f));
    // SAFETY: `run_task` takes back ownership of the box. If OBS never runs the task (it is
    // closing) the box leaks, which is harmless.
    unsafe { sys::obs_queue_task(sys::OBS_TASK_UI, run_task, Box::into_raw(task).cast(), false) };
}

/// Why [`call`] has no result.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CallError {
    /// The frontend is closing or gone.
    Closing,
    /// The caller is the graphics or destroy thread, which must never wait for the UI.
    WrongThread,
    /// The UI did not run the call in time.
    Timeout,
}

/// Runs `f` on the UI thread and returns its result.
pub fn call<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, CallError> {
    if !frontend_alive() {
        return Err(CallError::Closing);
    }
    if on_ui_thread() {
        return Ok(f());
    }
    if must_not_wait() {
        log::warn!(target: "plugin", "a UI call from the graphics or destroy thread was skipped");
        return Err(CallError::WrongThread);
    }
    let (tx, rx) = mpsc::sync_channel(1);
    post(move || {
        // The receiver may have given up already; then the result is simply dropped.
        let _ = tx.send(f());
    });
    rx.recv_timeout(WAIT).map_err(|e| match e {
        mpsc::RecvTimeoutError::Timeout => CallError::Timeout,
        // The task was dropped without running: the frontend closed meanwhile.
        mpsc::RecvTimeoutError::Disconnected => CallError::Closing,
    })
}
