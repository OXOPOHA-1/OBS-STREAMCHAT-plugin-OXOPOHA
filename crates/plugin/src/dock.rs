//! The streamer's dock: the engine's dock page inside an OBS dock, through obs-browser's panel
//! interface (`QCef`).
//!
//! Lifecycle, all on the UI thread:
//! * `obs_module_post_load`: [`create`] makes the browser widget and hands it to OBS with a fixed
//!   id, before OBS restores the saved window layout, so the dock reappears where it was left.
//! * `OBS_FRONTEND_EVENT_FINISHED_LOADING`: [`show_first_time`] docks and shows it once, on the
//!   first run only (OBS adds new docks hidden).
//! * `OBS_FRONTEND_EVENT_EXIT`: [`destroy`] removes the dock (which deletes the widget while the
//!   browser engine is still running) and deletes the `QCef` object.
//!
//! Without obs-browser panels (Wayland, a build without obs-browser) there is no dock, and the
//! Tools menu item opens the page in the system browser instead.

use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use streamchat_core::t;

use crate::logging::guard;
use crate::obs::cstring;
use crate::view::{DOCK_ID, dock_url};
use crate::{platform, qt, state, sys, ui};

/// The smallest size the dock's page is given, so it never opens as a thin strip.
const MIN_WIDTH: i32 = 360;
const MIN_HEIGHT: i32 = 320;
/// Marker file in the data folder: the dock has been shown once.
const SHOWN_MARKER: &str = "dock-shown";
/// How long the dock may be on screen without its page connected to the engine before its
/// browser is made again (see [`watch_repaint`]). The page normally connects in 2 to 8 seconds.
const NO_PAGE_LIMIT: Duration = Duration::from_secs(20);
/// How many times per OBS session the browser is made again; after that it is left alone.
const MAX_REMAKES: u32 = 3;
/// Test switch: the first browser of the dock opens this address instead of the dock page, so
/// that a dock whose page never loads can be checked (`STREAM_CHAT_TEST_DOCK_URL=http://127.0.0.1:9/`).
const TEST_URL_VAR: &str = "STREAM_CHAT_TEST_DOCK_URL";

struct Dock {
    /// obs-browser's `QCef*`, ours to delete.
    qcef: *mut c_void,
    /// The `QCefWidget*` (a `QWidget`), owned by OBS once added as a dock.
    widget: *mut c_void,
}

// SAFETY: the pointers are only dereferenced (through Qt and the shim) on the UI thread.
unsafe impl Send for Dock {}

static DOCK: Mutex<Option<Dock>> = Mutex::new(None);
static HAS_DOCK: AtomicBool = AtomicBool::new(false);
/// The native window of our widget, for the repaint watcher (0: not known yet).
static WIDGET_WINDOW: AtomicUsize = AtomicUsize::new(0);

fn dock() -> std::sync::MutexGuard<'static, Option<Dock>> {
    DOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Whether a dock exists. Any thread.
pub fn exists() -> bool {
    HAS_DOCK.load(Ordering::Acquire)
}

/// obs-browser's `QCef* obs_browser_create_qcef(void)`, or `None` without panel support.
fn qcef_factory() -> Option<(unsafe extern "C" fn() -> *mut c_void, i32)> {
    if platform::is_wayland() {
        log::info!(target: "plugin", "Wayland: obs-browser offers no docks here");
        return None;
    }
    let name = cstring("obs-browser");
    // SAFETY: plain lookups; null results are handled.
    unsafe {
        let module = sys::obs_get_module(name.as_ptr());
        if module.is_null() {
            log::warn!(target: "plugin", "obs-browser is not loaded: no dock");
            return None;
        }
        let lib = sys::obs_get_module_lib(module);
        let create = sys::os_dlsym(lib, c"obs_browser_create_qcef".as_ptr());
        if create.is_null() {
            log::warn!(target: "plugin", "obs-browser has no panel support: no dock");
            return None;
        }
        let version = sys::os_dlsym(lib, c"obs_browser_qcef_version_export".as_ptr());
        let version = if version.is_null() {
            0
        } else {
            std::mem::transmute::<*mut c_void, unsafe extern "C" fn() -> i32>(version)()
        };
        Some((std::mem::transmute::<*mut c_void, unsafe extern "C" fn() -> *mut c_void>(create), version))
    }
}

/// Creates the dock. Call once, from `obs_module_post_load`.
pub fn create() {
    let Some((factory, version)) = qcef_factory() else { return };
    // SAFETY: obs-browser's factory; returns a new QCef or null.
    let qcef = unsafe { factory() };
    if qcef.is_null() {
        log::warn!(target: "plugin", "obs-browser returned no browser panel interface: no dock");
        return;
    }
    let url = std::env::var(TEST_URL_VAR).ok().filter(|u| u.starts_with("http://127.0.0.1:"));
    if let Some(test) = &url {
        log::warn!(target: "plugin", "{TEST_URL_VAR}: the dock first opens {test}");
    }
    let url = cstring(&url.unwrap_or_else(|| dock_url(state::port())));
    // SAFETY: live QCef on the UI thread; the shim catches C++ exceptions.
    let widget = unsafe { sys::sc_qcef_create_widget(qcef, url.as_ptr()) };
    if widget.is_null() {
        log::warn!(target: "plugin", "obs-browser could not create the dock browser");
        // SAFETY: ours, not used anywhere else.
        unsafe { sys::sc_qcef_delete(qcef) };
        return;
    }
    if let Some(qt) = qt::get() {
        // SAFETY: live widget, UI thread.
        unsafe { qt.set_minimum_size(widget, MIN_WIDTH, MIN_HEIGHT) };
    }
    let (id, title) = (cstring(DOCK_ID), cstring(&t!("Plugin.Dock.Title")));
    // SAFETY: frontend call on the UI thread; OBS takes ownership of the widget on success.
    let added = unsafe { sys::obs_frontend_add_dock_by_id(id.as_ptr(), title.as_ptr(), widget) };
    if !added {
        // The widget has no parent and stays hidden; Qt frees it with the application.
        log::warn!(target: "plugin", "OBS refused the dock id {DOCK_ID}: no dock");
        // SAFETY: the widget does not use the QCef object after creation.
        unsafe { sys::sc_qcef_delete(qcef) };
        return;
    }
    *dock() = Some(Dock { qcef, widget });
    HAS_DOCK.store(true, Ordering::Release);
    watch_repaint();
    log::info!(target: "plugin", "dock created (browser panel interface {version})");
}

/// The `QDockWidget` OBS wrapped around our widget. UI thread.
fn dock_widget() -> Option<(&'static qt::QtWidgets, *mut c_void)> {
    let qt = qt::get()?;
    let widget = dock().as_ref()?.widget;
    // SAFETY: the widget lives until `destroy`, which runs on this same thread.
    let parent = unsafe { qt.parent_widget(widget) };
    (!parent.is_null()).then_some((qt, parent))
}

fn show_now(dock_it: bool) -> bool {
    let Some((qt, dock)) = dock_widget() else { return false };
    // SAFETY: live dock widget, UI thread.
    unsafe {
        if dock_it {
            qt.set_floating(dock, false);
        }
        qt.bring_to_front(dock);
    }
    true
}

/// Shows and raises the dock. Any thread; returns whether there is a dock that can be shown.
pub fn show() -> bool {
    if !exists() || qt::get().is_none() {
        return false;
    }
    ui::post(|| {
        let shown = show_now(false);
        log::info!(target: "plugin", "dock show requested: {}", if shown { "done" } else { "no dock widget" });
    });
    true
}

/// Docks and shows the dock if it has never been shown before. At `FINISHED_LOADING`.
pub fn show_first_time() {
    if !exists() {
        return;
    }
    let Some(marker) = state::data_dir().map(|d| d.join(SHOWN_MARKER)) else { return };
    if marker.exists() {
        return;
    }
    if show_now(true) {
        log::info!(target: "plugin", "first run: dock shown");
        if let Err(e) = std::fs::write(&marker, b"1") {
            log::warn!(target: "plugin", "cannot write {}: {e}", marker.display());
        }
    }
}

/// Keeps the dock from staying blank, in two ways.
///
/// OBS's embedded browser sometimes shows nothing but white in a dock that has just come back on
/// screen: after OBS starts, or after its window was minimised and restored (seen with OBS 33.0.3
/// and a floating dock on 2026-12-04; the page itself was running and connected the whole time).
/// Any resize of the dock brings the picture back. So a small thread watches whether the dock is
/// on screen and, each time it appears, refits the browser's window to its place, which is what a
/// resize does. It asks the system twice a second; it ends with the dock.
///
/// Second, the dock's browser sometimes never opens its page at all (seen on 2026-12-06 in the
/// streamer's own OBS 33.0.3, on the first start of the plugin: the browser window was there, the
/// page was never requested, and the dock stayed white for eleven minutes, while the same setup
/// loaded it in 3 seconds on every later try). So while the dock is on screen the watcher also
/// asks the engine whether a dock page is connected; after [`NO_PAGE_LIMIT`] without one it makes
/// the browser again ([`remake_browser`]), at most [`MAX_REMAKES`] times per session.
fn watch_repaint() {
    const EVERY: Duration = Duration::from_millis(500);
    // The picture is sometimes lost a moment after the window appears: refit then, and again later.
    const KICKS: [u32; 3] = [1, 3, 8];
    let started = std::thread::Builder::new().name("stream-chat dock repaint".into()).spawn(|| {
        let mut shown = false;
        let mut since = u32::MAX;
        let limit = (NO_PAGE_LIMIT.as_millis() / EVERY.as_millis()) as u32;
        let mut without_page = 0u32;
        let mut remakes = 0u32;
        while HAS_DOCK.load(Ordering::Acquire) {
            std::thread::sleep(EVERY);
            let hwnd = WIDGET_WINDOW.load(Ordering::Acquire);
            let now = match platform::window_shown(hwnd) {
                Some(now) => now,
                // Not known yet, or Qt made a new window for the widget: ask on the UI thread.
                None => {
                    ui::post(|| {
                        if let Some(dock) = dock().as_ref() {
                            // SAFETY: UI thread; the widget lives until `destroy`, which also runs here.
                            WIDGET_WINDOW.store(unsafe { qt::win_id(dock.widget) }, Ordering::Release);
                        }
                    });
                    shown = false;
                    continue;
                }
            };
            if now && !shown {
                since = 0;
            }
            shown = now;
            if now && since != u32::MAX {
                since += 1;
                if KICKS.contains(&since) {
                    platform::refit_browser(hwnd);
                }
                if since > KICKS[KICKS.len() - 1] {
                    since = u32::MAX;
                }
            }
            // Only time on screen counts: a hidden dock may well have no page yet.
            match state::backend().and_then(|b| b.dock_pages()) {
                Some(0) if now => without_page += 1,
                Some(0) => {}
                _ => without_page = 0,
            }
            if without_page >= limit && remakes < MAX_REMAKES {
                without_page = 0;
                remakes += 1;
                log::warn!(target: "plugin", "the dock has shown no page for {} s: making its browser again ({remakes} of {MAX_REMAKES})", NO_PAGE_LIMIT.as_secs());
                ui::post(remake_browser);
            }
        }
    });
    if let Err(e) = started {
        log::warn!(target: "plugin", "the dock repaint watcher did not start: {e}");
    }
}

/// Replaces the dock's browser widget with a new one that opens the dock page. UI thread.
///
/// The old widget, with its browser, is deleted by Qt from the event loop (obs-browser closes the
/// browser in its destructor, as when a custom browser dock is removed).
fn remake_browser() {
    let Some(qt) = qt::get() else { return };
    let mut guard = dock();
    let Some(dock) = guard.as_mut() else { return };
    // SAFETY: UI thread; the widget lives until `destroy`, which also runs on this thread.
    let holder = unsafe { qt.parent_widget(dock.widget) };
    if holder.is_null() {
        return;
    }
    let url = cstring(&dock_url(state::port()));
    // SAFETY: live QCef on the UI thread; the shim catches C++ exceptions.
    let widget = unsafe { sys::sc_qcef_create_widget(dock.qcef, url.as_ptr()) };
    if widget.is_null() {
        log::warn!(target: "plugin", "obs-browser could not create a new dock browser");
        return;
    }
    // SAFETY: UI thread; `holder` is the QDockWidget OBS made around `dock.widget`, and `widget`
    // is new and has no parent yet.
    let swapped = unsafe {
        qt.set_minimum_size(widget, MIN_WIDTH, MIN_HEIGHT);
        qt::swap_dock_widget(holder, dock.widget, widget)
    };
    if !swapped {
        // This Qt cannot swap widgets: the new one is not used. Qt frees it with the application.
        log::warn!(target: "plugin", "the dock browser could not be replaced (Qt functions missing)");
        return;
    }
    // SAFETY: as above; a widget put into a visible dock must be shown by hand.
    unsafe { qt.show_widget(widget) };
    dock.widget = widget;
    WIDGET_WINDOW.store(0, Ordering::Release);
    log::info!(target: "plugin", "dock browser made again");
}

/// Hides the OBS main window before the dock is removed at exit.
///
/// Removing a browser dock takes OBS's embedded browser a while (seconds, here up to twenty), and
/// it waits in an event loop of its own. OBS announces its exit with the main window still shown
/// and its scenes already freed, so in that time a click, a move or a resize of the window reached
/// OBS code that used freed objects: OBS crashed while closing (seen twice on 2026-12-04, crash
/// address in qt6core under obs64's own handler). Qt hides the window by itself as soon as the
/// close event returns; this only does it before the slow part instead of after.
fn hide_main_window() {
    // SAFETY: UI thread, frontend alive (this runs from the EXIT event); the main window outlives it.
    let hidden = unsafe {
        let window = sys::obs_frontend_get_main_window();
        !window.is_null() && qt::hide(window)
    };
    if !hidden {
        log::debug!(target: "plugin", "the main window could not be hidden before the dock is removed");
    }
}

/// Removes the dock and frees the browser panel interface. At `OBS_FRONTEND_EVENT_EXIT`, while
/// the frontend and the browser engine are still alive.
pub fn destroy() {
    HAS_DOCK.store(false, Ordering::Release);
    WIDGET_WINDOW.store(0, Ordering::Release);
    let Some(dock) = dock().take() else { return };
    hide_main_window();
    let id = cstring(DOCK_ID);
    // SAFETY: UI thread, frontend still alive; removing the dock deletes our widget. The QCef
    // object is ours and no longer used.
    unsafe {
        sys::obs_frontend_remove_dock(id.as_ptr());
        sys::sc_qcef_delete(dock.qcef);
    }
    log::info!(target: "plugin", "dock removed");
}

unsafe extern "C" fn on_tools_menu(_private: *mut c_void) {
    guard!((), {
        if !ui::frontend_alive() || show_now(false) {
            return;
        }
        let port = state::port();
        if port == 0 {
            log::warn!(target: "plugin", "the chat engine serves no pages, so there is nothing to open");
            return;
        }
        if !platform::open_external(&dock_url(port)) {
            log::warn!(target: "plugin", "could not open the dock page in the system browser");
        }
    })
}

/// Adds "Stream Chat" to the Tools menu: shows the dock, or opens the dock page in the system
/// browser where there is no dock. UI thread, during module load.
pub fn add_tools_menu_item() {
    let name = cstring(&t!("Plugin.Menu.Open"));
    // SAFETY: frontend call on the UI thread; OBS copies the name.
    unsafe { sys::obs_frontend_add_tools_menu_item(name.as_ptr(), on_tools_menu, std::ptr::null_mut()) };
}
