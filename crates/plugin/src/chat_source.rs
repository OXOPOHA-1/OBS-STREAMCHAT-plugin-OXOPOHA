//! The "Stream Chat" source: what viewers see.
//!
//! The plugin draws the chat itself. Every source has a [`Show`], which makes pictures of the chat
//! on a thread of its own; the thread OBS draws on only takes the finished ones and puts them into
//! the scene ([`picture`]). Styles with CSS of their own are the exception: only a browser
//! understands those, and as long as a source has such a style, a private browser shows it
//! ([`page`]).
//!
//! Once per frame OBS calls `video_tick`: what the show has made for this frame is drawn, and the
//! show is asked for the picture of the next one. After that `video_render` only shows the picture,
//! several times (in the canvas, in previews and projectors) or not at all.
//!
//! Threads: `create` runs on the creating thread (usually UI), `update` and `video_tick` on the
//! graphics thread, `video_render` on any thread that has the graphics context, the "remove" signal
//! on the UI thread and `destroy` on libobs' destroy thread, possibly after `obs_module_unload`.
//! The browser is opened and closed on the thread of the show. Two rules keep them from waiting
//! for each other:
//! * Whoever needs the graphics context and a lock of this module takes the graphics context first.
//! * Dropping a [`Show`] waits for its thread, dropping a [`Painter`] for the graphics context, so
//!   neither is done while a lock of this module is held.
//!
//! The engine starts on a thread of its own, and OBS may load a scene collection before it is
//! ready. A source created that early has its size but shows nothing. When the engine is ready its
//! thread starts the shows of all such sources ([`engine_decided`]).

mod first_time;
mod glass;
mod pace;
mod page;
mod picture;
mod plain;

use std::ffi::{CStr, c_char, c_void};
use std::ops::Deref;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use streamchat_core::t;
use streamchat_draw::{Frame, Load};
use streamchat_show::{Screen, Setup, Show, World};

pub use self::first_time::prepare_graphics;
use self::glass::Glass;
use self::pace::{Pace, Reading};
use self::page::Browser;
use self::picture::{Change, Picture, Way};
use crate::logging::guard;
use crate::obs::{Data, Graphics, Measured, Source, SourcePtr, SourceRef, cstring, intern};
use crate::paint::Painter;
use crate::view::{
    BrowserSettings, DEFAULT_HEIGHT, DEFAULT_WIDTH, KEY_HEIGHT, KEY_PARTS, KEY_RESIZE, KEY_STYLE, KEY_WIDTH, KEY_ZOOM,
    SOURCE_ID, clamp_size, view_settings,
};
use crate::{source_props, state, sys, ui};

/// The type id handed to libobs. It must live as long as the process: libobs keeps this very
/// pointer as the type's "unversioned id" (it copies only the versioned one), and that is what
/// `obs_source_get_unversioned_id` returns for every chat source. A temporary string here once
/// left a dangling pointer, so chat sources stopped being recognised as ours (no resizing
/// instead of scaling, a wrong count) as soon as that memory was reused.
const TYPE_ID: &CStr = c"stream_chat";

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The private data of one chat source.
pub struct ChatSource {
    me: SourcePtr,
    /// The source's uuid: the engine's name for this view.
    view: String,
    /// The configured size, which is also the one reported to OBS.
    width: AtomicU32,
    height: AtomicU32,
    /// Whether dragging the frame resizes the chat instead of scaling it (see `resize`).
    resize: AtomicBool,
    /// Held while the settings are read and passed on, so that the newest arrive last.
    taking_in: Mutex<()>,
    native: Mutex<Native>,
    browser: Browser,
    /// OBS has asked for the picture since the last frame.
    asked_for: AtomicBool,
}

/// The chat as the plugin draws it itself.
struct Native {
    show: Option<Show>,
    /// No two shows have the same one; 0: there is none.
    number: u32,
    /// The source is deleted, or OBS is closing: no show begins any more.
    over: bool,
    /// The browser shows the chat, and the show has nothing to do.
    resting: bool,
    /// The style is one for the browser, and there is none.
    page_missing: bool,
    size: [u32; 2],
    picture: Picture,
    pace: Pace,
    glass: Glass,
}

/// Passes the pictures of a show on, and has its source look after the browser.
struct Watched {
    screen: Box<dyn Screen>,
    /// The show.
    number: u32,
}

impl Screen for Watched {
    fn show(&mut self, frame: &mut Frame) -> bool {
        self.screen.show(frame)
    }

    fn load(&mut self, loads: &mut Vec<Load>) -> bool {
        self.screen.load(loads)
    }

    fn restart(&mut self) {
        self.screen.restart();
    }

    fn page(&mut self, needed: bool) {
        let number = self.number;
        // The source may be on its way out, waiting for this very thread to end: then it is not
        // among them any more.
        let tell = move || everyone().iter().for_each(|chat| chat.set_page(number, needed));
        // There, obs-browser may only be started from the UI thread.
        if cfg!(target_os = "macos") { ui::post(tell) } else { tell() }
    }
}

impl Native {
    fn new() -> Native {
        Native {
            show: None,
            number: 0,
            over: false,
            resting: false,
            page_missing: false,
            size: [0; 2],
            picture: Picture::new(),
            pace: Pace::default(),
            glass: Glass::default(),
        }
    }

    /// Starts the show, if there is none.
    fn open(&mut self, world: &Arc<World>, view: &str) {
        static NUMBERS: AtomicU32 = AtomicU32::new(1);
        if self.show.is_some() || self.over {
            return;
        }
        self.number = NUMBERS.fetch_add(1, Ordering::Relaxed);
        let setup =
            Setup { view: Some(view.to_string()), size: self.size, glass: self.glass.is_on(), ..Setup::default() };
        self.show = Some(Show::open(world, setup, self.watched(self.picture.screen())));
    }

    fn watched(&self, screen: Box<dyn Screen>) -> Box<dyn Screen> {
        Box::new(Watched { screen, number: self.number })
    }

    /// Gets ready for another show. What was there is to be dropped without the lock.
    #[must_use]
    fn begin_anew(&mut self) -> (Option<Show>, Option<Way>) {
        (self.number, self.resting, self.page_missing) = (0, false, false);
        (self.show.take(), self.picture.begin_anew())
    }

    fn set_size(&mut self, size: [u32; 2]) {
        if std::mem::replace(&mut self.size, size) != size
            && let Some(show) = &self.show
        {
            show.set_size(size);
        }
    }

    /// While the browser shows the chat, the show has nothing to do.
    fn rest(&mut self, rest: bool) {
        if rest {
            self.picture.hide();
        } else if self.resting
            && let Some(show) = &self.show
        {
            show.lost();
        }
        self.resting = rest;
    }

    fn tell(&self, change: Option<Change>) {
        match (change, &self.show) {
            (Some(Change::Lost), Some(show)) if !self.resting => show.lost(),
            (Some(Change::Screen(screen)), Some(show)) => show.set_screen(self.watched(screen)),
            _ => {}
        }
    }

    /// Draws what the show has made. With the graphics context.
    fn catch_up(&mut self) {
        let change = self.picture.catch_up();
        self.tell(change);
    }

    /// Asks for the picture of the next frame, if somebody is looking.
    fn look_ahead(&mut self, world: &World, watched: bool) {
        let Some(show) = self.show.as_ref().filter(|_| !self.resting) else { return };
        if let Some(glass) = self.glass.decide() {
            show.set_glass(glass);
        }
        if watched {
            // SAFETY: these only ask.
            let (frame, interval, system) =
                unsafe { (sys::obs_get_video_frame_time(), sys::obs_get_frame_interval_ns(), sys::os_gettime_ns()) };
            show.want(Some(self.pace.next(Reading { frame, interval, system, now: world.now() })));
        }
    }

    /// Puts the picture into the scene. In `video_render`.
    fn render(&mut self) {
        if self.resting {
            return;
        }
        let change = self.picture.look_for_loss();
        self.tell(change);
        let glass = self.picture.show().unwrap_or_else(|| Painter::glass_here(self.size));
        self.glass.hear(glass);
    }
}

impl ChatSource {
    fn new(me: SourcePtr) -> ChatSource {
        ChatSource {
            view: me.uuid(),
            me,
            width: AtomicU32::new(0),
            height: AtomicU32::new(0),
            resize: AtomicBool::new(true),
            taking_in: Mutex::new(()),
            native: Mutex::new(Native::new()),
            browser: Browser::new(me),
            asked_for: AtomicBool::new(false),
        }
    }

    fn native(&self) -> MutexGuard<'_, Native> {
        lock(&self.native)
    }

    /// Reads the settings and starts the show, if there is an engine. When the source is created
    /// and when the engine is ready: from any thread, possibly from two at once.
    fn start(&self) {
        // Asked for first: whatever begins finds its settings in the engine.
        let world = state::world();
        if let Some(settings) = self.me.settings() {
            self.take_in(&settings);
        }
        if let Some(world) = world {
            self.native().open(world, &self.view);
        }
    }

    /// Takes in the settings of the source and passes them on to the engine, if it runs.
    fn take_in(&self, settings: &Data) {
        let _one_at_a_time = lock(&self.taking_in);
        self.set_size(settings.int(KEY_WIDTH), settings.int(KEY_HEIGHT));
        self.resize.store(settings.bool(KEY_RESIZE), Ordering::Relaxed);
        if let Some(backend) = state::backend() {
            let (style, parts) = (settings.string(KEY_STYLE), settings.string(KEY_PARTS));
            backend.set_view(&self.view, view_settings(&style, settings.int(KEY_ZOOM), &parts));
        }
    }

    fn set_size(&self, width: i64, height: i64) {
        let size = [width, height].map(|side| u32::try_from(clamp_size(side)).unwrap_or(0));
        self.width.store(size[0], Ordering::Relaxed);
        self.height.store(size[1], Ordering::Relaxed);
        self.native().set_size(size);
    }

    /// What the browser is told, if there is one.
    fn page_settings(&self) -> BrowserSettings {
        let (width, height) = self.size();
        BrowserSettings::new(state::port(), &self.view, i64::from(width), i64::from(height))
    }

    fn update(&self, settings: &Data) {
        self.take_in(settings);
        self.browser.update(self.page_settings());
    }

    /// The style of this source is one that only a browser can show, or it no longer is, says the
    /// show with this number. On the thread of the show (see [`Watched`]).
    fn set_page(&self, number: u32, needed: bool) {
        if self.native().number != number {
            return;
        }
        let there = needed && state::browser_available() && self.browser.open(|| self.page_settings());
        if !needed {
            self.browser.close();
        }
        if there {
            look_after_pages();
        }
        let missing = needed && !there;
        let mut native = self.native();
        native.rest(there);
        if std::mem::replace(&mut native.page_missing, missing) != missing {
            drop(native);
            // They say so.
            self.me.refresh_properties();
        }
    }

    /// Starts the chat from the beginning, as if the source had just been made.
    pub fn begin_anew(&self) {
        // The thread of the show ends first: it may be busy with the browser right now.
        let show = self.native().show.take();
        drop(show);
        self.browser.close();
        let old = self.native().begin_anew();
        drop(old);
        self.start();
    }

    /// Ends everything that runs for this source. The last picture stays.
    fn end(&self) {
        let show = {
            let mut native = self.native();
            native.over = true;
            native.show.take()
        };
        drop(show);
        self.browser.close_for_good();
    }

    /// The engine's name for this view, which is the source's uuid.
    pub fn view(&self) -> &str {
        &self.view
    }

    /// The configured size. The picture has it one frame later than OBS learns it; until then it is
    /// shown as it is, so that nothing in it is stretched while the frame is being dragged.
    pub fn size(&self) -> (u32, u32) {
        (self.width.load(Ordering::Relaxed), self.height.load(Ordering::Relaxed))
    }

    /// Whether dragging this source's frame should resize it rather than scale it.
    pub fn resizes(&self) -> bool {
        self.resize.load(Ordering::Relaxed)
    }

    /// Gives the source a new width and height, as if typed in Properties. The size OBS sees
    /// changes at once; the settings follow on the next frame.
    pub fn resize_now(&self, width: i64, height: i64) {
        self.set_size(width, height);
        if let Some(settings) = Data::new() {
            settings.set_int(KEY_WIDTH, clamp_size(width));
            settings.set_int(KEY_HEIGHT, clamp_size(height));
            self.me.update(&settings);
        }
    }

    /// The style id stored in this source's settings.
    pub fn stored_style(&self) -> String {
        self.me.settings().map(|s| s.string(KEY_STYLE)).unwrap_or_default()
    }

    /// Whether the style has CSS of its own that cannot be shown, because this OBS has no browser.
    pub fn misses_browser(&self) -> bool {
        self.native().page_missing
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

    fn tick(&self) {
        let (new, behind) = {
            let native = self.native();
            (native.picture.is_new(), native.picture.is_behind())
        };
        if behind && (!new || is_first_in_this_frame()) {
            // In this order: OBS may ask for the picture on another thread right now, and has the
            // graphics context then.
            let _graphics = Graphics::enter();
            let _measured = Measured::start(c"Stream Chat: draw");
            self.native().catch_up();
        }
        // Shown for the first time it has not been asked for yet, but it will be.
        let watched = self.asked_for.swap(false, Ordering::Relaxed) || self.me.showing();
        if let Some(world) = state::world() {
            self.native().look_ahead(world, watched);
        }
    }

    fn render(&self) {
        let _measured = Measured::start(c"Stream Chat: show");
        self.asked_for.store(true, Ordering::Relaxed);
        if !self.browser.render() {
            self.native().render();
        }
    }
}

/// What a painter needs takes some milliseconds to make, and OBS has less than 17 for all it does in a
/// frame. When a scene collection is loaded, only one of the new sources gets it in each frame.
fn is_first_in_this_frame() -> bool {
    static LAST: AtomicU64 = AtomicU64::new(0);
    // SAFETY: only asks.
    let frame = unsafe { sys::obs_get_video_frame_time() };
    LAST.swap(frame, Ordering::Relaxed) != frame
}

/// Every live chat source, private ones included. An entry is made by `create` before it looks for
/// the engine and removed by `destroy` before the data is freed, so a source either finds the engine
/// itself or is found here ([`engine_decided`]).
static LIVE: Mutex<Vec<Live>> = Mutex::new(Vec::new());

struct Live {
    source: SourcePtr,
    /// Good as long as the entry is in the list.
    chat: *const ChatSource,
}

// SAFETY: the pointer is only followed while the list is locked or a reference to `source` keeps the
// data alive.
unsafe impl Send for Live {}

/// A chat source that is not destroyed as long as this exists.
struct Held {
    _source: SourceRef,
    chat: *const ChatSource,
}

impl Deref for Held {
    type Target = ChatSource;

    fn deref(&self) -> &ChatSource {
        // SAFETY: with a reference to the source, its data stays.
        unsafe { &*self.chat }
    }
}

/// All chat sources but those that are being destroyed.
fn everyone() -> Vec<Held> {
    // References first, work after: nothing is done to a source while the list is locked.
    lock(&LIVE).iter().filter_map(|l| Some(Held { _source: l.source.upgrade()?, chat: l.chat })).collect()
}

/// How often the browsers are looked at while a page is missing.
const LOOK_AGAIN: std::time::Duration = std::time::Duration::from_secs(2);

/// Has a thread look after the browsers until the page of each is there.
fn look_after_pages() {
    static BUSY: AtomicBool = AtomicBool::new(false);
    /// Another page is waited for.
    static MORE: AtomicBool = AtomicBool::new(false);
    MORE.store(true, Ordering::SeqCst);
    if cfg!(target_os = "macos") || BUSY.swap(true, Ordering::SeqCst) {
        return; // there, browsers are only made on the UI thread
    }
    let look = || {
        while MORE.swap(false, Ordering::SeqCst) {
            std::thread::sleep(LOOK_AGAIN);
            for chat in everyone() {
                if state::startup().closing() {
                    return;
                }
                let here = || state::backend().and_then(|engine| engine.view_page(&chat.view)).unwrap_or(true);
                if chat.browser.look_after(here, || chat.page_settings()) == page::Look::Waiting {
                    MORE.store(true, Ordering::SeqCst);
                }
            }
        }
    };
    let done = || {
        BUSY.store(false, Ordering::SeqCst);
        // Asked for just now, when this thread had already looked for the last time.
        if MORE.load(Ordering::SeqCst) && !state::startup().closing() {
            look_after_pages();
        }
    };
    let started = std::thread::Builder::new().name("stream-chat-pages".into()).spawn(move || {
        guard!((), look());
        done();
    });
    if let Err(e) = started {
        BUSY.store(false, Ordering::SeqCst);
        log::warn!(target: "plugin", "nobody looks after the browsers of the chat: {e}");
    }
}

/// The engine runs, or it never will: starts the shows of the chat sources created before that, and
/// has open Properties windows say how it is now.
pub fn engine_decided() {
    for chat in everyone() {
        if state::startup().closing() {
            return;
        }
        chat.start();
        chat.me.refresh_properties();
    }
}

/// OBS is closing: ends what still runs. The shows listen to the engine, so this comes before it is
/// stopped.
pub fn end_all() {
    everyone().iter().for_each(|chat| chat.end());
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
            this.end();
        }
    })
}

unsafe extern "C" fn create(_settings: *mut sys::obs_data_t, source: *mut sys::obs_source_t) -> *mut c_void {
    guard!(std::ptr::null_mut(), {
        // SAFETY: libobs keeps `source` alive until after `destroy` frees this data.
        let Some(me) = (unsafe { SourcePtr::new(source) }) else { return std::ptr::null_mut() };
        let chat = Box::into_raw(Box::new(ChatSource::new(me)));
        let data = chat.cast::<c_void>();
        let signal = cstring("remove");
        // SAFETY: the handler outlives the source's data; disconnected in `destroy`.
        unsafe {
            let handler = sys::obs_source_get_signal_handler(me.raw());
            if !handler.is_null() {
                sys::signal_handler_connect(handler, signal.as_ptr(), on_remove, data);
            }
        }
        lock(&LIVE).push(Live { source: me, chat });
        // SAFETY: the box made above; libobs frees it through `destroy`, not before this returns.
        unsafe { &*chat }.start();
        data
    })
}

unsafe extern "C" fn destroy(data: *mut c_void) {
    guard!((), {
        if data.is_null() {
            return;
        }
        lock(&LIVE).retain(|live| !std::ptr::eq(live.chat.cast(), data));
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
        this.end();
        if let Some(backend) = state::backend() {
            // Undoing a deletion makes a new source with the same uuid, and maybe this one is late.
            let live = lock(&LIVE);
            // SAFETY: the list is locked.
            if !live.iter().any(|l| unsafe { &*l.chat }.view == this.view) {
                backend.drop_view(&this.view);
            }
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

unsafe extern "C" fn video_tick(data: *mut c_void, _seconds: f32) {
    guard!((), {
        // SAFETY: our data.
        if let Some(this) = unsafe { this(data) } {
            this.tick();
        }
    })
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
            this.browser.enum_children(callback, param);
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
        video_tick: Some(video_tick),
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
