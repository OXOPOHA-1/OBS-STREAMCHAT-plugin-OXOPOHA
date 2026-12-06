//! A handful of Qt widget functions, looked up by their exported (mangled) names at run time.
//!
//! The dock is a Qt widget that OBS creates for us; showing, raising or docking it needs Qt.
//! Linking Qt would tie the build to one Qt version and a 260 MB SDK, so instead the few
//! non-virtual functions needed are found in the Qt library OBS has already loaded. They are
//! resolved all-or-nothing: if one is missing, the dock still works but cannot be shown from
//! code, and the Tools menu falls back to the system browser.
//!
//! On x86-64 and ARM64 a non-virtual member function is called like a C function whose first
//! argument is `this`, which is what the pointer types below express.

use std::ffi::{CStr, c_int, c_void};
use std::sync::OnceLock;

use crate::platform::{self, Library};

type Getter = unsafe extern "C" fn(this: *mut c_void) -> *mut c_void;
type Action = unsafe extern "C" fn(this: *mut c_void);
type SetBool = unsafe extern "C" fn(this: *mut c_void, value: bool);
type SetSize = unsafe extern "C" fn(this: *mut c_void, width: c_int, height: c_int);

/// Mangled names: MSVC on Windows (checked against the Qt6Widgets.dll shipped with OBS 33.0.3).
#[cfg(windows)]
mod names {
    pub const PARENT_WIDGET: &std::ffi::CStr = c"?parentWidget@QWidget@@QEBAPEAV1@XZ";
    pub const SET_FLOATING: &std::ffi::CStr = c"?setFloating@QDockWidget@@QEAAX_N@Z";
    pub const SHOW: &std::ffi::CStr = c"?show@QWidget@@QEAAXXZ";
    pub const RAISE: &std::ffi::CStr = c"?raise@QWidget@@QEAAXXZ";
    pub const ACTIVATE_WINDOW: &std::ffi::CStr = c"?activateWindow@QWidget@@QEAAXXZ";
    pub const SET_MINIMUM_SIZE: &std::ffi::CStr = c"?setMinimumSize@QWidget@@QEAAXHH@Z";
}

/// Mangled names: Itanium C++ ABI on Linux and macOS. Not yet verified against a real Qt build;
/// if any is missing the helpers are simply unavailable.
#[cfg(not(windows))]
mod names {
    pub const PARENT_WIDGET: &std::ffi::CStr = c"_ZNK7QWidget12parentWidgetEv";
    pub const SET_FLOATING: &std::ffi::CStr = c"_ZN11QDockWidget11setFloatingEb";
    pub const SHOW: &std::ffi::CStr = c"_ZN7QWidget4showEv";
    pub const RAISE: &std::ffi::CStr = c"_ZN7QWidget5raiseEv";
    pub const ACTIVATE_WINDOW: &std::ffi::CStr = c"_ZN7QWidget14activateWindowEv";
    pub const SET_MINIMUM_SIZE: &std::ffi::CStr = c"_ZN7QWidget14setMinimumSizeEii";
}

/// The resolved functions. Call them on the UI thread only, with live widgets.
pub struct QtWidgets {
    parent_widget: Getter,
    set_floating: SetBool,
    show: Action,
    raise: Action,
    activate_window: Action,
    set_minimum_size: SetSize,
}

fn find(name: &CStr) -> Option<*mut c_void> {
    let ptr = platform::find_symbol(Library::QtWidgets, name);
    if ptr.is_null() {
        log::warn!(target: "plugin", "Qt function {} not found; the dock cannot be shown from code", name.to_string_lossy());
        None
    } else {
        Some(ptr)
    }
}

impl QtWidgets {
    fn resolve() -> Option<QtWidgets> {
        // SAFETY: each address is cast to the prototype of the Qt function its name encodes.
        unsafe {
            Some(QtWidgets {
                parent_widget: std::mem::transmute::<*mut c_void, Getter>(find(names::PARENT_WIDGET)?),
                set_floating: std::mem::transmute::<*mut c_void, SetBool>(find(names::SET_FLOATING)?),
                show: std::mem::transmute::<*mut c_void, Action>(find(names::SHOW)?),
                raise: std::mem::transmute::<*mut c_void, Action>(find(names::RAISE)?),
                activate_window: std::mem::transmute::<*mut c_void, Action>(find(names::ACTIVATE_WINDOW)?),
                set_minimum_size: std::mem::transmute::<*mut c_void, SetSize>(find(names::SET_MINIMUM_SIZE)?),
            })
        }
    }

    /// `QWidget::parentWidget()`; null when `widget` has no parent.
    ///
    /// # Safety
    /// UI thread; `widget` is a live `QWidget*`.
    pub unsafe fn parent_widget(&self, widget: *mut c_void) -> *mut c_void {
        // SAFETY: caller's contract.
        unsafe { (self.parent_widget)(widget) }
    }

    /// Docks (`false`) or floats (`true`) a dock widget.
    ///
    /// # Safety
    /// UI thread; `dock` is a live `QDockWidget*`.
    pub unsafe fn set_floating(&self, dock: *mut c_void, floating: bool) {
        // SAFETY: caller's contract.
        unsafe { (self.set_floating)(dock, floating) }
    }

    /// Shows, raises and activates a widget.
    ///
    /// # Safety
    /// UI thread; `widget` is a live `QWidget*`.
    pub unsafe fn bring_to_front(&self, widget: *mut c_void) {
        // SAFETY: caller's contract.
        unsafe {
            (self.show)(widget);
            (self.raise)(widget);
            (self.activate_window)(widget);
        }
    }

    /// `QWidget::show()` alone, without raising or activating.
    ///
    /// # Safety
    /// UI thread; `widget` is a live `QWidget*`.
    pub unsafe fn show_widget(&self, widget: *mut c_void) {
        // SAFETY: caller's contract.
        unsafe { (self.show)(widget) }
    }

    /// # Safety
    /// UI thread; `widget` is a live `QWidget*`.
    pub unsafe fn set_minimum_size(&self, widget: *mut c_void, width: i32, height: i32) {
        // SAFETY: caller's contract.
        unsafe { (self.set_minimum_size)(widget, width, height) }
    }
}

/// `QWidget::hide()`, kept apart from the helpers above: it is used at exit, and must work (or be
/// skipped) whether or not the others were found.
///
/// # Safety
/// UI thread; `widget` is a live `QWidget*`.
pub unsafe fn hide(widget: *mut c_void) -> bool {
    #[cfg(windows)]
    const HIDE: &CStr = c"?hide@QWidget@@QEAAXXZ";
    #[cfg(not(windows))]
    const HIDE: &CStr = c"_ZN7QWidget4hideEv";
    static FOUND: OnceLock<Option<Action>> = OnceLock::new();
    let found = FOUND.get_or_init(|| {
        let ptr = platform::find_symbol(Library::QtWidgets, HIDE);
        // SAFETY: the address is cast to the prototype of the Qt function its name encodes.
        (!ptr.is_null()).then(|| unsafe { std::mem::transmute::<*mut c_void, Action>(ptr) })
    });
    match found {
        Some(hide) => {
            // SAFETY: caller's contract.
            unsafe { hide(widget) };
            true
        }
        None => false,
    }
}

/// `QWidget::winId()`: the widget's native window handle (0 if this Qt does not export it).
/// Optional like [`hide`].
///
/// # Safety
/// UI thread; `widget` is a live `QWidget*` that already has a native window (asking makes Qt
/// create one otherwise).
pub unsafe fn win_id(widget: *mut c_void) -> usize {
    type WinId = unsafe extern "C" fn(this: *mut c_void) -> usize;
    #[cfg(windows)]
    const WIN_ID: &CStr = c"?winId@QWidget@@QEBA_KXZ";
    #[cfg(not(windows))]
    const WIN_ID: &CStr = c"_ZNK7QWidget5winIdEv";
    static FOUND: OnceLock<Option<WinId>> = OnceLock::new();
    let found = FOUND.get_or_init(|| {
        let ptr = platform::find_symbol(Library::QtWidgets, WIN_ID);
        // SAFETY: the address is cast to the prototype of the Qt function its name encodes.
        (!ptr.is_null()).then(|| unsafe { std::mem::transmute::<*mut c_void, WinId>(ptr) })
    });
    match found {
        // SAFETY: caller's contract.
        Some(win_id) => unsafe { win_id(widget) },
        None => 0,
    }
}

/// The helpers, or `None` if this Qt does not export all of them. Resolved once.
pub fn get() -> Option<&'static QtWidgets> {
    static QT: OnceLock<Option<QtWidgets>> = OnceLock::new();
    QT.get_or_init(QtWidgets::resolve).as_ref()
}

/// Puts `new` into the dock widget `dock` in place of `old`, and has Qt delete `old` (with the
/// browser in it) from the event loop. Optional like [`hide`]: `false`, and nothing changed, if
/// this Qt does not export the two functions.
///
/// # Safety
/// UI thread; `dock` is a live `QDockWidget*` whose widget is `old`; `new` is a live widget
/// without a parent.
pub unsafe fn swap_dock_widget(dock: *mut c_void, old: *mut c_void, new: *mut c_void) -> bool {
    type SetWidget = unsafe extern "C" fn(this: *mut c_void, widget: *mut c_void);
    #[cfg(windows)]
    const SET_WIDGET: &CStr = c"?setWidget@QDockWidget@@QEAAXPEAVQWidget@@@Z";
    #[cfg(not(windows))]
    const SET_WIDGET: &CStr = c"_ZN11QDockWidget9setWidgetEP7QWidget";
    #[cfg(windows)]
    const DELETE_LATER: &CStr = c"?deleteLater@QObject@@QEAAXXZ";
    #[cfg(not(windows))]
    const DELETE_LATER: &CStr = c"_ZN7QObject11deleteLaterEv";
    static FOUND: OnceLock<Option<(SetWidget, Action)>> = OnceLock::new();
    let found = FOUND.get_or_init(|| {
        let set = platform::find_symbol(Library::QtWidgets, SET_WIDGET);
        let delete = platform::find_symbol(Library::QtCore, DELETE_LATER);
        // SAFETY: each address is cast to the prototype of the Qt function its name encodes.
        (!set.is_null() && !delete.is_null()).then(|| unsafe {
            (std::mem::transmute::<*mut c_void, SetWidget>(set), std::mem::transmute::<*mut c_void, Action>(delete))
        })
    });
    let Some((set_widget, delete_later)) = found else { return false };
    // SAFETY: caller's contract. setWidget leaves the old widget alive as a child of the dock;
    // deleteLater frees it once control is back in the event loop, not inside this call.
    unsafe {
        set_widget(dock, new);
        delete_later(old);
    }
    true
}
