//! A handful of Qt functions, looked up by their exported (mangled) names at run time.
//!
//! The dock is a Qt widget that OBS creates for us; showing it, knowing when it is shown and
//! putting something into it needs Qt. Linking Qt would tie the build to one Qt version and a
//! 260 MB SDK, so instead the few non-virtual functions needed are found in the Qt libraries OBS
//! has already loaded. They are resolved all-or-nothing: if one is missing, the dock still works
//! but has its browser all the time, cannot be shown from code, and the Tools menu falls back to
//! the system browser.
//!
//! On x86-64 and ARM64 a non-virtual member function is called like a C function whose first
//! argument is `this`, which is what the pointer types below express.
//!
//! Everything here is for the UI thread only.

use std::ffi::{c_int, c_void};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::platform::{self, Library};

/// A `QObject*` of any kind.
type Object = *mut c_void;

/// A `QString` this module made; see [`qstring`]. Three words since Qt 6.0.
#[repr(C, align(8))]
struct QString([usize; 3]);

/// What Qt calls when a connected signal is emitted (`QtPrivate::QSlotObjectBase`, unchanged in
/// all of Qt 6: a reference count and one function that is told what to do).
#[repr(C)]
pub struct Slot {
    refs: AtomicI32,
    run: SlotFn,
}

type SlotFn =
    unsafe extern "C" fn(what: c_int, this: *mut Slot, receiver: Object, args: *mut *mut c_void, equal: *mut bool);

/// The value of `what` for a call; the others are about freeing and comparing slots.
const SLOT_CALL: c_int = 1;

impl Slot {
    /// For a `static`: Qt frees a slot when its last reference goes, so this one keeps its own.
    pub const fn new(run: SlotFn) -> Slot {
        Slot { refs: AtomicI32::new(1), run }
    }
}

/// Whether a [`Slot`] is told that its signal was emitted, and not something about itself.
pub fn is_call(what: c_int) -> bool {
    what == SLOT_CALL
}

/// Declares [`Functions`]: for every entry the library it is in, its type, and its mangled name
/// for MSVC (checked against the Qt 6 libraries shipped with OBS 33.0.3) and for the Itanium C++
/// ABI of Linux and macOS (not yet verified against a real build of Qt there).
macro_rules! functions {
    ($($field:ident: $type:ty = $library:ident, $msvc:literal, $itanium:literal;)*) => {
        struct Functions {
            $($field: $type,)*
        }

        impl Functions {
            fn find() -> Option<Functions> {
                Some(Functions {
                    $($field: {
                        let name = if cfg!(windows) { $msvc } else { $itanium };
                        let found = platform::find_symbol(Library::$library, name);
                        if found.is_null() {
                            log::warn!(target: "plugin", "Qt function {} not found", name.to_string_lossy());
                            return None;
                        }
                        // SAFETY: the address is cast to the prototype of the function its name encodes.
                        unsafe { std::mem::transmute::<*mut c_void, $type>(found) }
                    },)*
                })
            }

            #[cfg(test)]
            const NAMES: &[(Library, &std::ffi::CStr, &std::ffi::CStr)] = &[$((Library::$library, $msvc, $itanium),)*];
        }
    };
}

functions! {
    malloc: unsafe extern "C" fn(usize) -> Object = Runtime, c"malloc", c"malloc";

    // QObject and QCoreApplication
    delete_later: unsafe extern "C" fn(Object) = QtCore,
        c"?deleteLater@QObject@@QEAAXXZ", c"_ZN7QObject11deleteLaterEv";
    send_posted_events: unsafe extern "C" fn(Object, c_int) = QtCore,
        c"?sendPostedEvents@QCoreApplication@@SAXPEAVQObject@@H@Z",
        c"_ZN16QCoreApplication16sendPostedEventsEP7QObjecti";
    process_events: unsafe extern "C" fn(flags: c_int, max_ms: c_int) = QtCore,
        c"?processEvents@QCoreApplication@@SAXV?$QFlags@W4ProcessEventsFlag@QEventLoop@@@@H@Z",
        c"_ZN16QCoreApplication13processEventsE6QFlagsIN10QEventLoop17ProcessEventsFlagEEi";
    connect: unsafe extern "C" fn(Object, *const Signal, Object, *const c_void, *mut Slot, c_int, *const c_int, *const c_void) -> Connection = QtCore,
        c"?connectImpl@QObject@@CA?AVConnection@QMetaObject@@PEBV1@PEAPEAX01PEAVQSlotObjectBase@QtPrivate@@W4ConnectionType@Qt@@PEBHPEBU3@@Z",
        c"_ZN7QObject11connectImplEPKS_PPvS1_S3_PN9QtPrivate15QSlotObjectBaseEN2Qt14ConnectionTypeEPKiPK11QMetaObject";
    new_string: unsafe extern "C" fn(*mut QString, *const u16, isize) = QtCore,
        c"??0QString@@QEAA@PEBVQChar@@_J@Z", c"_ZN7QStringC1EPK5QCharx";

    // QWidget
    parent_widget: unsafe extern "C" fn(Object) -> Object = QtWidgets,
        c"?parentWidget@QWidget@@QEBAPEAV1@XZ", c"_ZNK7QWidget12parentWidgetEv";
    set_parent: unsafe extern "C" fn(Object, Object) = QtWidgets,
        c"?setParent@QWidget@@QEAAXPEAV1@@Z", c"_ZN7QWidget9setParentEPS_";
    show: unsafe extern "C" fn(Object) = QtWidgets,
        c"?show@QWidget@@QEAAXXZ", c"_ZN7QWidget4showEv";
    hide: unsafe extern "C" fn(Object) = QtWidgets,
        c"?hide@QWidget@@QEAAXXZ", c"_ZN7QWidget4hideEv";
    raise: unsafe extern "C" fn(Object) = QtWidgets,
        c"?raise@QWidget@@QEAAXXZ", c"_ZN7QWidget5raiseEv";
    lower: unsafe extern "C" fn(Object) = QtWidgets,
        c"?lower@QWidget@@QEAAXXZ", c"_ZN7QWidget5lowerEv";
    window: unsafe extern "C" fn(Object) -> Object = QtWidgets,
        c"?window@QWidget@@QEBAPEAV1@XZ", c"_ZNK7QWidget6windowEv";
    activate_window: unsafe extern "C" fn(Object) = QtWidgets,
        c"?activateWindow@QWidget@@QEAAXXZ", c"_ZN7QWidget14activateWindowEv";
    is_visible_to: unsafe extern "C" fn(Object, Object) -> bool = QtWidgets,
        c"?isVisibleTo@QWidget@@QEBA_NPEBV1@@Z", c"_ZNK7QWidget11isVisibleToEPKS_";
    geometry: unsafe extern "C" fn(Object) -> *const [c_int; 4] = QtWidgets,
        c"?geometry@QWidget@@QEBAAEBVQRect@@XZ", c"_ZNK7QWidget8geometryEv";
    set_minimum_size: unsafe extern "C" fn(Object, c_int, c_int) = QtWidgets,
        c"?setMinimumSize@QWidget@@QEAAXHH@Z", c"_ZN7QWidget14setMinimumSizeEii";
    set_attribute: unsafe extern "C" fn(Object, c_int, bool) = QtWidgets,
        c"?setAttribute@QWidget@@QEAAXW4WidgetAttribute@Qt@@_N@Z", c"_ZN7QWidget12setAttributeEN2Qt15WidgetAttributeEb";
    set_style_sheet: unsafe extern "C" fn(Object, *const QString) = QtWidgets,
        c"?setStyleSheet@QWidget@@QEAAXAEBVQString@@@Z", c"_ZN7QWidget13setStyleSheetERK7QString";
    layout: unsafe extern "C" fn(Object) -> Object = QtWidgets,
        c"?layout@QWidget@@QEBAPEAVQLayout@@XZ", c"_ZNK7QWidget6layoutEv";
    win_id: unsafe extern "C" fn(Object) -> usize = QtWidgets,
        c"?winId@QWidget@@QEBA_KXZ", c"_ZNK7QWidget5winIdEv";

    // QDockWidget. The signal is never called, its address is its name for `connect`.
    set_floating: unsafe extern "C" fn(Object, bool) = QtWidgets,
        c"?setFloating@QDockWidget@@QEAAX_N@Z", c"_ZN11QDockWidget11setFloatingEb";
    visibility_changed: *const c_void = QtWidgets,
        c"?visibilityChanged@QDockWidget@@QEAAX_N@Z", c"_ZN11QDockWidget17visibilityChangedEb";
    dock_meta_object: *const c_void = QtWidgets,
        c"?staticMetaObject@QDockWidget@@2UQMetaObject@@B", c"_ZN11QDockWidget16staticMetaObjectE";

    // QStackedWidget and QLabel
    init_stack: unsafe extern "C" fn(Object, Object) = QtWidgets,
        c"??0QStackedWidget@@QEAA@PEAVQWidget@@@Z", c"_ZN14QStackedWidgetC1EP7QWidget";
    add_to_stack: unsafe extern "C" fn(Object, Object) -> c_int = QtWidgets,
        c"?addWidget@QStackedWidget@@QEAAHPEAVQWidget@@@Z", c"_ZN14QStackedWidget9addWidgetEP7QWidget";
    set_stacking_mode: unsafe extern "C" fn(Object, c_int) = QtWidgets,
        c"?setStackingMode@QStackedLayout@@QEAAXW4StackingMode@1@@Z",
        c"_ZN14QStackedLayout15setStackingModeENS_12StackingModeE";
    init_label: unsafe extern "C" fn(Object, Object, c_int) = QtWidgets,
        c"??0QLabel@@QEAA@PEAVQWidget@@V?$QFlags@W4WindowType@Qt@@@@@Z",
        c"_ZN6QLabelC1EP7QWidget6QFlagsIN2Qt10WindowTypeEE";
    set_label_text: unsafe extern "C" fn(Object, *const QString) = QtWidgets,
        c"?setText@QLabel@@QEAAXAEBVQString@@@Z", c"_ZN6QLabel7setTextERK7QString";
    set_word_wrap: unsafe extern "C" fn(Object, bool) = QtWidgets,
        c"?setWordWrap@QLabel@@QEAAX_N@Z", c"_ZN6QLabel11setWordWrapEb";
    set_alignment: unsafe extern "C" fn(Object, c_int) = QtWidgets,
        c"?setAlignment@QLabel@@QEAAXV?$QFlags@W4AlignmentFlag@Qt@@@@@Z",
        c"_ZN6QLabel12setAlignmentE6QFlagsIN2Qt13AlignmentFlagEE";
}

/// A pointer to a signal, as `connect` takes it: the address, and on the Itanium ABI an offset.
#[repr(C)]
struct Signal(*const c_void, usize);

/// The result of `connect`, which is not used. It is one pointer, but not a trivial C++ type, so
/// it is returned through a pointer to its place. A C structure of this size is returned that
/// way by every calling convention, and one word of it is filled in.
#[repr(C)]
struct Connection([usize; 3]);

/// The resolved functions. Call them on the UI thread only, with live widgets.
pub struct Qt(Functions);

// SAFETY: the pointers in it are addresses of functions and constants, which never change.
unsafe impl Send for Qt {}
// SAFETY: as above.
unsafe impl Sync for Qt {}

/// The helpers, or `None` if this Qt does not export all of them. Resolved once.
pub fn get() -> Option<&'static Qt> {
    static QT: OnceLock<Option<Qt>> = OnceLock::new();
    QT.get_or_init(|| Functions::find().map(Qt)).as_ref()
}

/// What is inside our dock: a stack of the browser, when there is one, under a cover.
#[derive(Clone, Copy, Debug)]
pub struct Panel {
    /// A `QStackedWidget*` that keeps everything in it as large as itself.
    pub stack: Object,
    /// A `QLabel*`.
    pub cover: Object,
}

/// Room for a widget object of Qt. Each of those made here is 48 bytes, a size every program
/// compiled against Qt 6 relies on.
const WIDGET_SIZE: usize = 256;

impl Qt {
    /// Memory for a widget that Qt will delete, so it has to come from the C runtime Qt uses.
    fn room(&self) -> Object {
        // SAFETY: plain allocation, cleared when there is one.
        unsafe {
            let room = (self.0.malloc)(WIDGET_SIZE);
            if !room.is_null() {
                room.cast::<u8>().write_bytes(0, WIDGET_SIZE);
            }
            room
        }
    }

    /// The panel with nothing but its cover. It has no parent yet; whoever becomes the parent of
    /// the stack deletes both.
    pub fn new_panel(&self) -> Option<Panel> {
        const STACK_ALL: c_int = 1;
        const ALIGN_CENTER: c_int = 0x84;
        const WA_NATIVE_WINDOW: c_int = 100;
        const WA_DONT_CREATE_NATIVE_ANCESTORS: c_int = 101;
        let qt = &self.0;
        // SAFETY: UI thread; the constructors run once on fresh memory, the rest on the results.
        unsafe {
            let (stack, cover) = (self.room(), self.room());
            if stack.is_null() || cover.is_null() {
                return None;
            }
            (qt.init_stack)(stack, std::ptr::null_mut());
            // Everything in the stack is shown, the last raised on top. A hidden browser widget
            // would not start its browser.
            (qt.set_stacking_mode)((qt.layout)(stack), STACK_ALL);
            (qt.init_label)(cover, std::ptr::null_mut(), 0);
            // The browser is a native window, and only another one can lie on top of it.
            (qt.set_attribute)(cover, WA_DONT_CREATE_NATIVE_ANCESTORS, true);
            (qt.set_attribute)(cover, WA_NATIVE_WINDOW, true);
            (qt.set_word_wrap)(cover, true);
            (qt.set_alignment)(cover, ALIGN_CENTER);
            (qt.add_to_stack)(stack, cover);
            Some(Panel { stack, cover })
        }
    }

    /// Puts `browser` into the panel, below the cover, and shows it, which starts its browser.
    ///
    /// # Safety
    /// UI thread; the panel is alive, `browser` is a live `QWidget*` without a parent.
    pub unsafe fn add_browser(&self, panel: Panel, browser: Object) {
        // SAFETY: caller's contract.
        unsafe {
            (self.0.add_to_stack)(panel.stack, browser);
            (self.0.show)(browser);
            (self.0.raise)(panel.cover);
        }
    }

    /// Lays the cover over everything else in the panel, or takes it away.
    ///
    /// # Safety
    /// UI thread; the panel is alive.
    pub unsafe fn cover(&self, panel: Panel, covered: bool) {
        // SAFETY: caller's contract.
        unsafe {
            if covered {
                (self.0.show)(panel.cover);
                (self.0.raise)(panel.cover);
            } else {
                (self.0.hide)(panel.cover);
            }
        }
    }

    /// Writes `text` on the cover, in the look of `style` (a Qt style sheet).
    ///
    /// # Safety
    /// UI thread; the panel is alive.
    pub unsafe fn write_cover(&self, panel: Panel, text: &str, style: &str) {
        let (text, style) = (self.qstring(text), self.qstring(style));
        // SAFETY: caller's contract; Qt copies both strings.
        unsafe {
            (self.0.set_style_sheet)(panel.cover, style);
            (self.0.set_label_text)(panel.cover, text);
        }
    }

    /// The text as a `QString`, kept for good: its destructor is not exported everywhere, and
    /// there are only a few different ones.
    fn qstring(&self, text: &str) -> &'static QString {
        static MADE: Mutex<Vec<(String, &'static QString)>> = Mutex::new(Vec::new());
        let mut made = MADE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some((_, string)) = made.iter().find(|(t, _)| t == text) {
            return string;
        }
        let units: Vec<u16> = text.encode_utf16().collect();
        let string = Box::leak(Box::new(QString([0; 3])));
        // SAFETY: the constructor copies `units` into the string it makes in this memory.
        unsafe { (self.0.new_string)(string, units.as_ptr(), units.len() as isize) };
        made.push((text.to_string(), string));
        string
    }

    /// Calls `slot` when `dock` comes into view or goes out of it: shown or hidden, a tab that
    /// comes to the front or goes behind another. Not when OBS does it from its Docks menu.
    ///
    /// # Safety
    /// UI thread; `dock` is a live `QDockWidget*`.
    pub unsafe fn on_visibility_changed(&self, dock: Object, slot: &'static Slot) {
        const DIRECT_CONNECTION: c_int = 1;
        let signal = Signal(self.0.visibility_changed, 0);
        slot.refs.fetch_add(1, Ordering::Relaxed);
        // SAFETY: caller's contract. Qt only reads `signal`, during the call, and changes nothing
        // in the slot but its count of references, which never falls to zero.
        unsafe {
            (self.0.connect)(
                dock,
                &signal,
                dock,
                std::ptr::null(),
                std::ptr::from_ref(slot).cast_mut(),
                DIRECT_CONNECTION,
                std::ptr::null(),
                self.0.dock_meta_object,
            );
        }
    }

    /// `QWidget::parentWidget()`; null when `widget` has no parent.
    ///
    /// # Safety
    /// UI thread; `widget` is a live `QWidget*`.
    pub unsafe fn parent_widget(&self, widget: Object) -> Object {
        // SAFETY: caller's contract.
        unsafe { (self.0.parent_widget)(widget) }
    }

    /// Takes `widget` out of its parent, so that it is not deleted together with it.
    ///
    /// # Safety
    /// UI thread; `widget` is a live `QWidget*`.
    pub unsafe fn orphan(&self, widget: Object) {
        // SAFETY: caller's contract.
        unsafe { (self.0.set_parent)(widget, std::ptr::null_mut()) }
    }

    /// Whether `widget` itself was hidden, as opposed to being inside something that is hidden.
    ///
    /// # Safety
    /// UI thread; `widget` is a live `QWidget*`.
    pub unsafe fn is_hidden(&self, widget: Object) -> bool {
        // SAFETY: caller's contract.
        unsafe { !(self.0.is_visible_to)(widget, (self.0.parent_widget)(widget)) }
    }

    /// Whether `dock` is shown and not behind another tab. (Its window may still be minimised.)
    ///
    /// # Safety
    /// UI thread; `dock` is a live `QDockWidget*`.
    pub unsafe fn is_in_view(&self, dock: Object) -> bool {
        // SAFETY: caller's contract. Without an ancestor this is `isVisible()`; the rectangle is
        // a member of the widget: left, top, right, bottom.
        unsafe {
            if !(self.0.is_visible_to)(dock, std::ptr::null_mut()) {
                return false;
            }
            // Qt moves a dock behind another tab out of its window, to the left and up. One that
            // floats has the coordinates of the screen, which may well be negative.
            let [_, _, right, bottom] = *(self.0.geometry)(dock);
            (self.0.window)(dock) == dock || (right >= 0 && bottom >= 0)
        }
    }

    /// The window `widget` is in, which can be `widget` itself.
    ///
    /// # Safety
    /// UI thread; `widget` is a live `QWidget*`.
    pub unsafe fn window(&self, widget: Object) -> Object {
        // SAFETY: caller's contract.
        unsafe { (self.0.window)(widget) }
    }

    /// Docks (`false`) or floats (`true`) a dock widget.
    ///
    /// # Safety
    /// UI thread; `dock` is a live `QDockWidget*`.
    pub unsafe fn set_floating(&self, dock: Object, floating: bool) {
        // SAFETY: caller's contract.
        unsafe { (self.0.set_floating)(dock, floating) }
    }

    /// Shows, raises and activates a dock.
    ///
    /// Raising is what brings its tab to the front, but Qt does nothing if the dock is already the
    /// topmost child of the main window. It is when it was closed as a tab and nothing has been
    /// clicked since. So a dock inside a window goes to the bottom first.
    ///
    /// # Safety
    /// UI thread; `widget` is a live `QWidget*`.
    pub unsafe fn bring_to_front(&self, widget: Object) {
        // SAFETY: caller's contract.
        unsafe {
            (self.0.show)(widget);
            if (self.0.window)(widget) != widget {
                (self.0.lower)(widget);
            }
            (self.0.raise)(widget);
            (self.0.activate_window)(widget);
        }
    }

    /// # Safety
    /// UI thread; `widget` is a live `QWidget*`.
    pub unsafe fn hide(&self, widget: Object) {
        // SAFETY: caller's contract.
        unsafe { (self.0.hide)(widget) }
    }

    /// # Safety
    /// UI thread; `widget` is a live `QWidget*`.
    pub unsafe fn set_minimum_size(&self, widget: Object, width: i32, height: i32) {
        // SAFETY: caller's contract.
        unsafe { (self.0.set_minimum_size)(widget, width, height) }
    }

    /// The widget's native window handle.
    ///
    /// # Safety
    /// UI thread; `widget` is a live `QWidget*` that already has a native window (asking makes Qt
    /// create one otherwise).
    pub unsafe fn win_id(&self, widget: Object) -> usize {
        // SAFETY: caller's contract.
        unsafe { (self.0.win_id)(widget) }
    }

    /// Deletes `widget` now, not when control is back in the event loop. What its destructor
    /// waits for may let other events in.
    ///
    /// # Safety
    /// UI thread; `widget` is a live `QWidget*` that nobody uses any more and that is not at
    /// work further up in this call.
    pub unsafe fn delete(&self, widget: Object) {
        const DEFERRED_DELETE: c_int = 52;
        // SAFETY: caller's contract. Qt runs a deferred deletion that was asked for at this level
        // of its event loop when it is told to by name.
        unsafe {
            (self.0.delete_later)(widget);
            (self.0.send_posted_events)(widget, DEFERRED_DELETE);
        }
    }

    /// Lets waiting events in for at most `max_ms`, without those of mouse and keyboard.
    pub fn process_events(&self, max_ms: i32) {
        const EXCLUDE_USER_INPUT: c_int = 1;
        // SAFETY: UI thread.
        unsafe { (self.0.process_events)(EXCLUDE_USER_INPUT, max_ms) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both spellings of a name must mean the same function: a slip in one of them would only be
    /// noticed on a system that is rarely tested.
    #[test]
    fn the_names_agree() {
        assert!(Functions::NAMES.len() > 20);
        for (library, msvc, itanium) in Functions::NAMES {
            if *library == Library::Runtime {
                assert_eq!(msvc, itanium);
                continue;
            }
            let (msvc, itanium) = (msvc.to_str().unwrap(), itanium.to_str().unwrap());
            // "?name@Class@@…", with "?0" for a constructor.
            let mut parts = msvc[1..].split('@');
            let (name, class) = (parts.next().unwrap(), parts.next().unwrap());
            // "_ZN[K]<length><Class><length><name>…", with "C1" for a constructor.
            let (class, method) = match name.strip_prefix("?0") {
                Some(class) => (class, "C1".to_string()),
                None => (class, format!("{}{name}", name.len())),
            };
            let constant = if msvc.contains("@@QEBA") { "K" } else { "" };
            let start = format!("_ZN{constant}{}{class}{method}E", class.len());
            assert!(itanium.starts_with(&start), "{itanium} does not start with {start}");
        }
    }
}
