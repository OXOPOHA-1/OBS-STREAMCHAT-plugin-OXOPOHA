//! The streamer's dock: the engine's dock page inside an OBS dock, through obs-browser's panel
//! interface (`QCef`).
//!
//! OBS gets a dock with a plain panel in it (see [`qt::Panel`]). The browser goes into the panel
//! when the dock is on screen for the first time, and is closed again when the dock has been
//! closed for a while: a browser costs memory and processor time whether anybody looks at it or
//! not. Until its page is there, a cover in the page's colours lies over it. What happens when is
//! decided in [`crate::dock_watch`]; this module looks and acts.
//!
//! Whether the dock can be seen is read from the dock itself ([`read_dock`]), twice a second and
//! whenever Qt reports a change. Qt's signal alone is not enough: OBS blocks the signals of a dock
//! while it opens or closes it from its Docks menu, so nothing is reported then.
//!
//! Lifecycle, all on the UI thread:
//! * `obs_module_post_load`: [`create`] hands the panel to OBS with a fixed id, before OBS
//!   restores the saved window layout, so the dock reappears where it was left.
//! * `OBS_FRONTEND_EVENT_FINISHED_LOADING`: [`show_first_time`] docks and shows it once, on the
//!   first run only (OBS adds new docks hidden).
//! * `OBS_FRONTEND_EVENT_EXIT`: [`destroy`] removes the dock (which deletes what is in it while
//!   the browser engine is still running) and deletes the `QCef` object.
//!
//! Without obs-browser panels (Wayland, a build without obs-browser) there is no dock, and the
//! Tools menu item opens the page in the system browser instead.

use std::ffi::{c_int, c_void};
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use streamchat_core::t;

use crate::dock_watch::{Browser, DockWatch, Engine, MAX_REMAKES, NO_PAGE_LIMIT, Repaint, Seen, Step, TICK, Text};
use crate::logging::guard;
use crate::obs::cstring;
use crate::platform::Embedded;
use crate::startup::Stage;
use crate::view::{DOCK_ID, cover_style, dock_url};
use crate::{host, platform, qt, state, sys, ui};

/// The smallest size the dock's page is given, so it never opens as a thin strip.
const MIN_WIDTH: i32 = 360;
const MIN_HEIGHT: i32 = 320;
/// Marker file in the data folder: the dock has been shown once.
const SHOWN_MARKER: &str = "dock-shown";
/// How long [`create_plain`] waits for the engine's address. It is known once the settings are
/// read, normally a tenth of a second after the start.
const ADDRESS_LIMIT: Duration = Duration::from_secs(5);
/// How long closing OBS waits for a browser that is still being made. A moment is enough, except on
/// a very busy computer. A browser that nobody closes keeps obs-browser, and so OBS, from ending.
const MAKING_LIMIT: Duration = Duration::from_secs(20);
/// How often the watcher looks up while the UI thread is at one of its steps.
const BUSY_PAUSE: Duration = Duration::from_secs(1);
/// Test switch: the first browser of the dock opens this address instead of the dock page, so
/// that a dock whose page never loads can be checked (`STREAM_CHAT_TEST_DOCK_URL=http://127.0.0.1:9/`).
const TEST_URL_VAR: &str = "STREAM_CHAT_TEST_DOCK_URL";

/// The browser in the panel.
#[derive(Clone, Copy)]
struct Placed {
    /// obs-browser's `QCefWidget*`.
    widget: *mut c_void,
    made: Instant,
    /// The browser has been there, so it is not being made any more.
    seen: bool,
}

#[derive(Clone, Copy)]
struct Dock {
    /// obs-browser's `QCef*`, ours to delete.
    qcef: *mut c_void,
    /// The `QDockWidget*` OBS made, and what we put into it. `None` if this Qt is unknown: then
    /// the browser itself is in the dock and stays there.
    panel: Option<(*mut c_void, qt::Panel)>,
    browser: Option<Placed>,
    /// What the cover says.
    text: Text,
}

// SAFETY: the pointers are only dereferenced (through Qt and the shim) on the UI thread.
unsafe impl Send for Dock {}

static DOCK: Mutex<Option<Dock>> = Mutex::new(None);
static HAS_DOCK: AtomicBool = AtomicBool::new(false);
/// The native window of the browser's widget (0: not known yet).
static WIDGET_WINDOW: AtomicUsize = AtomicUsize::new(0);
/// OBS's browser engine runs.
static CAN_BROWSE: AtomicBool = AtomicBool::new(false);
/// obs-browser refused to make a browser.
static REFUSED: AtomicBool = AtomicBool::new(false);
/// There is no browser to show: refused, or its engine has not started for a long time.
static NO_BROWSER: AtomicBool = AtomicBool::new(false);
/// The browser widget that is being deleted right now.
static CLOSING: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
/// A step of the watcher waits for the UI thread or is being carried out.
static BUSY: AtomicBool = AtomicBool::new(false);
/// A [`read_dock`] waits for the UI thread.
static READING: AtomicBool = AtomicBool::new(false);

/// Never held across a call into Qt or OBS: either may call back into this module.
fn dock() -> MutexGuard<'static, Option<Dock>> {
    DOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// What the UI thread tells the watcher.
struct News {
    /// The dock can be seen, as [`read_dock`] last found it.
    visible: bool,
    /// The user has closed it.
    closed: bool,
    /// Something may have changed: the dock has to be read again.
    ask: bool,
    /// Since when the dock is visible.
    since: Option<Instant>,
    /// Something is new since the watcher last looked.
    fresh: bool,
}

static NEWS: Mutex<News> = Mutex::new(News { visible: false, closed: false, ask: true, since: None, fresh: false });
static WAKE: Condvar = Condvar::new();

fn news() -> MutexGuard<'static, News> {
    NEWS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn tell(change: impl FnOnce(&mut News)) {
    let mut news = news();
    change(&mut news);
    news.fresh = true;
    drop(news);
    WAKE.notify_all();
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

/// Hands `widget` to OBS as our dock. OBS owns it on success.
fn add_dock(widget: *mut c_void) -> bool {
    let (id, title) = (cstring(DOCK_ID), cstring(&t!("Plugin.Dock.Title")));
    // SAFETY: frontend call on the UI thread; `widget` is a live widget without a parent.
    let added = unsafe { sys::obs_frontend_add_dock_by_id(id.as_ptr(), title.as_ptr(), widget) };
    if !added {
        log::warn!(target: "plugin", "OBS refused the dock id {DOCK_ID}: no dock");
    }
    added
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
    let dock_now = match qt::get().and_then(|qt| Some((qt, qt.new_panel()?))) {
        Some((qt, panel)) => create_panel(qt, panel),
        None => create_plain(qcef),
    };
    let Some(panel) = dock_now else {
        // SAFETY: ours, not used anywhere else.
        unsafe { sys::sc_qcef_delete(qcef) };
        return;
    };
    *dock() = Some(Dock { qcef, panel, browser: None, text: Text::Nothing });
    HAS_DOCK.store(true, Ordering::Release);
    if let (Some((holder, _)), Some(qt)) = (panel, qt::get()) {
        theme_changed();
        // SAFETY: UI thread; OBS keeps the dock until `destroy`.
        unsafe { qt.on_visibility_changed(holder, &VISIBILITY) };
        watch();
    }
    log::info!(target: "plugin", "dock created (browser panel interface {version})");
}

type InDock = Option<(*mut c_void, qt::Panel)>;

fn create_panel(qt: &qt::Qt, panel: qt::Panel) -> Option<InDock> {
    // SAFETY: UI thread; the panel is new. On success it belongs to the QDockWidget OBS made.
    unsafe {
        qt.set_minimum_size(panel.stack, MIN_WIDTH, MIN_HEIGHT);
        if !add_dock(panel.stack) {
            qt.delete(panel.stack);
            return None;
        }
        Some(Some((qt.parent_widget(panel.stack), panel)))
    }
}

/// The dock on a Qt that lacks something of what the panel needs: the browser itself is in the
/// dock and nothing can be changed later, so its address has to be known now.
fn create_plain(qcef: *mut c_void) -> Option<InDock> {
    let port = state::startup().wait_port(ADDRESS_LIMIT).port();
    if port == 0 {
        log::warn!(target: "plugin", "the chat engine has no address: no dock");
        return None;
    }
    let url = cstring(&dock_url(port));
    // SAFETY: live QCef on the UI thread; the shim catches C++ exceptions.
    let widget = unsafe { sys::sc_qcef_create_widget(qcef, url.as_ptr()) };
    if widget.is_null() {
        log::warn!(target: "plugin", "obs-browser could not create the dock browser");
        return None;
    }
    // A refused widget has no parent and stays hidden; Qt frees it with the application.
    add_dock(widget).then_some(None)
}

/// Called by Qt, on the UI thread, when the dock comes into view or goes out of it.
static VISIBILITY: qt::Slot = qt::Slot::new(on_visibility);

/// Only a hint. Qt and OBS show and hide a dock several times while they lay it out, and this is
/// in the middle of it: the watcher has the dock read when they are done.
unsafe extern "C" fn on_visibility(
    what: c_int,
    _this: *mut qt::Slot,
    _receiver: *mut c_void,
    _args: *mut *mut c_void,
    _equal: *mut bool,
) {
    guard!((), {
        if qt::is_call(what) && exists() {
            tell(|news| news.ask = true);
        }
    })
}

/// Finds out whether the dock can be seen. UI thread.
fn read_dock() {
    let holder = dock().as_ref().and_then(|dock| dock.panel).map(|(holder, _)| holder);
    let (Some(holder), Some(qt)) = (holder, qt::get()) else { return };
    // SAFETY: UI thread; OBS keeps the dock until `destroy`. Only a dock that is shown is asked for
    // its native window, which exists then.
    let (visible, closed) = unsafe {
        let minimised = |holder| platform::window_shown(qt.win_id(qt.window(holder))) == Some(false);
        (qt.is_in_view(holder) && !minimised(holder), qt.is_hidden(holder))
    };
    if (visible, closed) == {
        let news = news();
        (news.visible, news.closed)
    } {
        return;
    }
    let state = match (visible, closed) {
        (true, _) => "is open",
        (_, true) => "is closed",
        _ => "cannot be seen now",
    };
    log::info!(target: "plugin", "the dock {state}");
    tell(|news| {
        if visible != news.visible {
            news.since = visible.then(Instant::now);
        }
        news.visible = visible;
        news.closed = closed;
    });
}

fn show_now(dock_it: bool) -> bool {
    let holder = dock().as_ref().and_then(|dock| dock.panel).map(|(holder, _)| holder);
    let (Some(holder), Some(qt)) = (holder, qt::get()) else { return false };
    // SAFETY: live dock widget, UI thread.
    unsafe {
        if dock_it {
            qt.set_floating(holder, false);
        }
        qt.bring_to_front(holder);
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

/// Starts the thread that looks at the dock and does what [`DockWatch`] and [`Repaint`] say. It
/// ends with the dock.
fn watch() {
    /// Starts after an internal error, which is in the log.
    const STARTS: u32 = 5;
    let started = std::thread::Builder::new().name("stream-chat-dock".into()).spawn(|| {
        for _ in 0..STARTS {
            guard!((), watch_dock());
            if !exists() {
                break;
            }
            std::thread::sleep(BUSY_PAUSE);
        }
    });
    if let Err(e) = started {
        log::error!(target: "plugin", "the dock stays empty, its thread did not start: {e}");
    }
}

fn watch_dock() {
    let (mut watch, mut repaint) = (DockWatch::default(), Repaint::default());
    let mut read: Option<Instant> = None;
    while exists() {
        let now = Instant::now();
        let due = news().ask || read.is_none_or(|read| now.duration_since(read) >= TICK);
        if due && !READING.swap(true, Ordering::AcqRel) {
            read = Some(now);
            news().ask = false;
            let done = Done(&READING);
            ui::post(move || {
                let _done = done;
                read_dock();
            });
        }
        let seen = look();
        let step = if BUSY.load(Ordering::Acquire) { None } else { watch.step(now, &seen) };
        let made = matches!(seen.browser, Browser::Made { .. });
        if step == Some(Step::Uncover) {
            repaint = Repaint::default();
        } else if repaint.step(now, seen.on_screen && made) {
            platform::refit_browser(WIDGET_WINDOW.load(Ordering::Acquire));
        }
        if let Some(step) = step {
            BUSY.store(true, Ordering::Release);
            let done = Done(&BUSY);
            ui::post(move || {
                let _done = done;
                read_dock();
                carry_out(step);
            });
        }
        // The end of a step wakes this thread.
        wait(if BUSY.load(Ordering::Acquire) { BUSY_PAUSE } else { watch.pause(&seen) });
    }
}

/// Clears its mark at the end of a task, however that ended, even if it was never carried out, and
/// has the watcher look at what became of it.
struct Done(&'static AtomicBool);

impl Drop for Done {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
        // A regular read that found nothing new is no reason to wake up.
        if std::ptr::eq(self.0, &BUSY) || news().ask {
            tell(|_| ());
        }
    }
}

/// Sleeps until there is news, at most for `limit`.
fn wait(limit: Duration) {
    let waited = WAKE.wait_timeout_while(news(), limit, |news| !news.fresh);
    waited.unwrap_or_else(|poisoned| poisoned.into_inner()).0.fresh = false;
}

/// Looks at the dock, on the watcher's thread. What only the UI thread can tell is asked for and
/// known at the next look.
fn look() -> Seen {
    let (visible, closed) = {
        let news = news();
        (news.visible, news.closed)
    };
    let placed = dock().as_ref().and_then(|dock| dock.browser).map(|placed| placed.made);
    let made = placed.is_some();
    let window = WIDGET_WINDOW.load(Ordering::Acquire);
    let shown = platform::window_shown(window);
    if made && platform::SEES_WINDOWS && shown.is_none() {
        // Not known yet, or Qt made a new window for the widget.
        ui::post(find_window);
    }
    let browser = match platform::embedded_browser(window) {
        // The widget's present window has yet to be found.
        Embedded::Unknown if platform::SEES_WINDOWS => Embedded::Busy,
        browser => browser,
    };
    if made && browser == Embedded::There {
        // Another one may have taken its place since.
        if let Some(now) = dock().as_mut().and_then(|dock| dock.browser.as_mut()).filter(|now| Some(now.made) == placed)
        {
            now.seen = true;
        }
    }
    let can_browse = CAN_BROWSE.load(Ordering::Acquire);
    if visible && !made && !can_browse {
        ui::post(ask_whether_it_can_browse);
    }
    Seen {
        visible,
        closed,
        on_screen: visible && shown.unwrap_or(!platform::SEES_WINDOWS),
        engine: match state::startup().stage() {
            Stage::Starting => Engine::Starting,
            Stage::Listening(_) | Stage::Running(_) => Engine::Serving,
            Stage::Failed => Engine::Failed,
        },
        can_browse,
        browser: if made { Browser::Made(browser) } else { Browser::None },
        pages: state::backend().and_then(|engine| engine.dock_pages()),
    }
}

/// UI thread.
fn find_window() {
    let browser = dock().as_ref().and_then(|dock| dock.browser);
    let (Some(browser), Some(qt)) = (browser, qt::get()) else { return };
    // SAFETY: UI thread; the widget is in the dock until it is closed on this same thread.
    WIDGET_WINDOW.store(unsafe { qt.win_id(browser.widget) }, Ordering::Release);
}

/// UI thread.
fn ask_whether_it_can_browse() {
    let Some(qcef) = dock().as_ref().map(|dock| dock.qcef) else { return };
    // SAFETY: live QCef on the UI thread.
    if !REFUSED.load(Ordering::Acquire) && unsafe { sys::sc_qcef_started(qcef) } {
        CAN_BROWSE.store(true, Ordering::Release);
        NO_BROWSER.store(false, Ordering::Release);
        tell(|_| ());
    }
}

/// UI thread. A step that no longer fits, because the dock was opened or closed meanwhile, is
/// left out: the watcher looks again.
fn carry_out(step: Step) {
    let Some((now, (_, panel), qt)) = dock().and_then(|dock| Some((dock, dock.panel?, qt::get()?))) else { return };
    match step {
        // The dock may be gone again. If it is not, the watcher asks once more.
        Step::StartBrowsing if !news().visible => {}
        // SAFETY: live QCef on the UI thread.
        Step::StartBrowsing => unsafe { sys::sc_qcef_start(now.qcef) },
        Step::Make => make_browser(qt, panel),
        Step::Uncover => {
            write_cover(Text::Nothing);
            // SAFETY: UI thread; the panel lives until `destroy`.
            unsafe { qt.cover(panel, false) };
            let since = news().since;
            if let Some(since) = since {
                log::info!(target: "plugin", "the dock shows its browser after {} ms", since.elapsed().as_millis());
            }
        }
        Step::Remake => {
            log::warn!(
                target: "plugin",
                "the dock has shown no page for at least {} s: making its browser again (at most {MAX_REMAKES} times)",
                NO_PAGE_LIMIT.as_secs()
            );
            if close_browser(qt, panel) {
                make_browser(qt, panel);
            }
        }
        Step::Close => {
            let failed = state::startup().stage() == Stage::Failed;
            let closed = news().closed;
            let gone = browser_is_gone(qt);
            if (failed || closed || gone) && close_browser(qt, panel) {
                let why = match (gone, failed) {
                    (true, _) => "the window it was in has been closed",
                    (_, true) => "the chat engine did not start",
                    _ => "the dock is closed",
                };
                log::info!(target: "plugin", "the dock's browser is closed: {why}");
            }
        }
        // It has started after all, since the watcher looked.
        Step::Say(Text::NoBrowser) if CAN_BROWSE.load(Ordering::Acquire) => {}
        Step::Say(text) => {
            if text == Text::NoBrowser {
                log::warn!(target: "plugin", "OBS's browser engine does not start: the dock stays without its page");
                NO_BROWSER.store(true, Ordering::Release);
            }
            write_cover(text);
        }
    }
}

/// Puts a browser with the dock page into the panel, below the cover. UI thread.
fn make_browser(qt: &qt::Qt, panel: qt::Panel) {
    let port = state::port();
    let Some((qcef, None)) = dock().as_ref().map(|dock| (dock.qcef, dock.browser)) else { return };
    if port == 0 || !news().visible {
        return;
    }
    let url = test_url().unwrap_or_else(|| dock_url(port));
    // SAFETY: live QCef on the UI thread; the shim catches C++ exceptions.
    let widget = unsafe { sys::sc_qcef_create_widget(qcef, cstring(&url).as_ptr()) };
    if widget.is_null() {
        log::warn!(target: "plugin", "obs-browser could not create the dock browser");
        REFUSED.store(true, Ordering::Release);
        NO_BROWSER.store(true, Ordering::Release);
        CAN_BROWSE.store(false, Ordering::Release);
        return;
    }
    if let Some(dock) = dock().as_mut() {
        dock.browser = Some(Placed { widget, made: Instant::now(), seen: false });
    }
    // SAFETY: UI thread; the widget is new and without a parent, the panel lives until `destroy`.
    unsafe { qt.add_browser(panel, widget) };
    find_window();
    log::info!(target: "plugin", "the dock's browser is opened");
}

/// The address of [`TEST_URL_VAR`], once.
fn test_url() -> Option<String> {
    static USED: AtomicBool = AtomicBool::new(false);
    let url = std::env::var(TEST_URL_VAR).ok().filter(|url| url.starts_with("http://127.0.0.1:"))?;
    if USED.swap(true, Ordering::Relaxed) {
        return None;
    }
    log::warn!(target: "plugin", "{TEST_URL_VAR}: the dock first opens {url}");
    Some(url)
}

/// Whether the browser was there and is not any more. UI thread.
fn browser_is_gone(qt: &qt::Qt) -> bool {
    let Some(browser) = dock().as_ref().and_then(|dock| dock.browser) else { return false };
    // SAFETY: UI thread; the widget is in the dock until it is closed on this same thread.
    browser.seen && platform::embedded_browser(unsafe { qt.win_id(browser.widget) }) == Embedded::Missing
}

/// Whether the browser is no longer being made, so that its widget may be deleted. UI thread.
fn is_made(qt: &qt::Qt, browser: Placed) -> bool {
    // Where it cannot be seen, only time tells. The engine it runs in was started before it was
    // asked for, so it takes a fraction of a second.
    const SURELY_THERE: Duration = Duration::from_secs(3);
    if browser.seen {
        return true;
    }
    // SAFETY: UI thread; a live widget with a window of its own.
    match platform::embedded_browser(unsafe { qt.win_id(browser.widget) }) {
        Embedded::There => true,
        Embedded::Missing | Embedded::Busy => false,
        Embedded::Unknown => browser.made.elapsed() >= SURELY_THERE,
    }
}

/// Covers the panel and closes the browser in it. UI thread; `false` if it is not there (yet).
///
/// obs-browser closes the browser in the destructor of its widget and lets other events in while
/// it waits, for a second at most. So anything can happen before this returns, even [`destroy`].
fn close_browser(qt: &qt::Qt, panel: qt::Panel) -> bool {
    let Some(browser) = dock().as_ref().and_then(|dock| dock.browser) else { return false };
    if !is_made(qt, browser) {
        return false;
    }
    write_cover(Text::Nothing);
    if let Some(dock) = dock().as_mut() {
        dock.browser = None;
    }
    WIDGET_WINDOW.store(0, Ordering::Release);
    CLOSING.store(browser.widget, Ordering::Release);
    // SAFETY: UI thread; the panel is alive, and nobody else knows the widget any more.
    unsafe {
        qt.cover(panel, true);
        qt.delete(browser.widget);
    }
    CLOSING.store(std::ptr::null_mut(), Ordering::Release);
    exists()
}

/// Writes `text` on the cover, in the colours of OBS's theme. UI thread.
fn write_cover(text: Text) {
    let panel = dock().as_mut().and_then(|dock| {
        dock.text = text;
        dock.panel
    });
    let (Some((_, panel)), Some(qt)) = (panel, qt::get()) else { return };
    let words = match text {
        Text::Nothing => String::new(),
        Text::Starting => t!("Plugin.Prop.Starting"),
        Text::NoEngine => t!("Plugin.Prop.NoEngine"),
        Text::NoBrowser => t!("Plugin.Dock.NoBrowser"),
    };
    // SAFETY: UI thread; the panel lives until `destroy`.
    unsafe { qt.write_cover(panel, &words, cover_style(host::dark_theme())) };
}

/// Gives the cover the colours of OBS's theme. UI thread. The page is told by the engine.
pub fn theme_changed() {
    let text = dock().as_ref().map(|dock| dock.text);
    if let Some(text) = text {
        write_cover(text);
    }
}

/// Hides the OBS main window before the dock is removed at exit.
///
/// Removing a browser dock takes OBS's embedded browser a while (seconds, here up to twenty), and
/// it waits in an event loop of its own. OBS announces its exit with the main window still shown
/// and its scenes already freed, so in that time a click, a move or a resize of the window reached
/// OBS code that used freed objects: OBS crashed while closing (seen twice on 2026-12-04, crash
/// address in qt6core under obs64's own handler). Qt hides the window by itself as soon as the
/// close event returns; this only does it before the slow part instead of after.
fn hide_main_window(qt: &qt::Qt) {
    // SAFETY: UI thread, frontend alive (this runs from the EXIT event); the main window outlives it.
    unsafe {
        let window = sys::obs_frontend_get_main_window();
        if !window.is_null() {
            qt.hide(window);
        }
    }
}

/// Removes the dock and frees the browser panel interface. At `OBS_FRONTEND_EVENT_EXIT`, while
/// the frontend and the browser engine are still alive.
pub fn destroy() {
    HAS_DOCK.store(false, Ordering::Release);
    tell(|_| ());
    WIDGET_WINDOW.store(0, Ordering::Release);
    let Some(dock) = dock().take() else { return };
    if let Some(qt) = qt::get() {
        let closing = CLOSING.load(Ordering::Acquire);
        if dock.browser.is_some() || !closing.is_null() {
            hide_main_window(qt);
        }
        if !closing.is_null() {
            // OBS closes while `close_browser` waits, further up in this very call. The widget
            // must not be deleted a second time together with the dock.
            // SAFETY: UI thread; its destructor has not got past the browser yet.
            unsafe { qt.orphan(closing) };
        }
        if let Some(browser) = dock.browser {
            let limit = Instant::now() + MAKING_LIMIT;
            while !is_made(qt, browser) && Instant::now() < limit {
                // Its window becomes a child of ours, for which this thread has to answer messages.
                qt.process_events(20);
                std::thread::sleep(Duration::from_millis(5));
            }
            if !is_made(qt, browser) {
                // A task that knows the widget may still run: better left alone than deleted.
                log::warn!(target: "plugin", "the dock's browser is still being made; OBS closes without it");
                // SAFETY: UI thread; the widget is alive.
                unsafe { qt.orphan(browser.widget) };
            }
        }
    }
    let id = cstring(DOCK_ID);
    // SAFETY: UI thread, frontend still alive; removing the dock deletes what is in it. The QCef
    // object is ours and no longer used.
    unsafe {
        sys::obs_frontend_remove_dock(id.as_ptr());
        sys::sc_qcef_delete(dock.qcef);
    }
    log::info!(target: "plugin", "dock removed");
}

unsafe extern "C" fn on_tools_menu(_private: *mut c_void) {
    guard!((), {
        if !ui::frontend_alive() || (show_now(false) && !NO_BROWSER.load(Ordering::Acquire)) {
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
