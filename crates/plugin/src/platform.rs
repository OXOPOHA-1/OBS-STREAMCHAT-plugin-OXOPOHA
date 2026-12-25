//! The few operating-system services the plugin needs: finding symbols in libraries OBS has
//! already loaded, keeping the plugin mapped until the process ends, opening a web address or
//! folder with the system's default program, and telling whether a mouse button is held.

use std::ffi::{CStr, c_void};

/// A library that is already loaded into the OBS process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Library {
    /// libobs.
    Obs,
    /// The OBS Studio frontend API.
    Frontend,
    /// Qt's widget library, as shipped with OBS Studio.
    QtWidgets,
    /// Qt's core library.
    QtCore,
    /// The C runtime OBS and Qt use. (On Windows this plugin has one of its own.)
    Runtime,
}

#[cfg(windows)]
mod imp {
    use std::ffi::{CStr, c_char, c_int, c_void};
    use std::ptr;

    use super::{Embedded, Library};

    type Hmodule = *mut c_void;

    const GET_MODULE_HANDLE_EX_FLAG_PIN: u32 = 0x1;
    const GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS: u32 = 0x4;
    const SW_SHOWNORMAL: c_int = 1;

    #[link(name = "kernel32", kind = "raw-dylib")]
    unsafe extern "system" {
        fn GetModuleHandleW(name: *const u16) -> Hmodule;
        fn GetModuleHandleExW(flags: u32, name: *const u16, module: *mut Hmodule) -> c_int;
        fn GetProcAddress(module: Hmodule, name: *const c_char) -> *mut c_void;
    }

    #[link(name = "user32", kind = "raw-dylib")]
    unsafe extern "system" {
        fn GetAsyncKeyState(key: c_int) -> i16;
        fn IsWindow(hwnd: *mut c_void) -> c_int;
        fn IsWindowVisible(hwnd: *mut c_void) -> c_int;
        fn IsIconic(hwnd: *mut c_void) -> c_int;
        fn IsHungAppWindow(hwnd: *mut c_void) -> c_int;
        fn GetAncestor(hwnd: *mut c_void, flags: u32) -> *mut c_void;
        fn GetParent(hwnd: *mut c_void) -> *mut c_void;
        fn GetClientRect(hwnd: *mut c_void, rect: *mut [i32; 4]) -> c_int;
        fn GetClassNameW(hwnd: *mut c_void, name: *mut u16, max: c_int) -> c_int;
        fn EnumChildWindows(
            parent: *mut c_void,
            callback: unsafe extern "system" fn(*mut c_void, isize) -> c_int,
            param: isize,
        ) -> c_int;
        fn SetWindowPos(
            hwnd: *mut c_void,
            after: *mut c_void,
            x: c_int,
            y: c_int,
            cx: c_int,
            cy: c_int,
            flags: u32,
        ) -> c_int;
    }

    #[link(name = "shell32", kind = "raw-dylib")]
    unsafe extern "system" {
        fn ShellExecuteW(
            hwnd: *mut c_void,
            operation: *const u16,
            file: *const u16,
            parameters: *const u16,
            directory: *const u16,
            show: c_int,
        ) -> *mut c_void;
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn find_symbol(library: Library, name: &CStr) -> *mut c_void {
        let file = match library {
            Library::Obs => "obs.dll",
            Library::Frontend => "obs-frontend-api.dll",
            Library::QtWidgets => "Qt6Widgets.dll",
            Library::QtCore => "Qt6Core.dll",
            Library::Runtime => "ucrtbase.dll",
        };
        let file = wide(file);
        // SAFETY: both strings are NUL-terminated; GetModuleHandleW does not change ref counts.
        unsafe {
            let module = GetModuleHandleW(file.as_ptr());
            if module.is_null() { ptr::null_mut() } else { GetProcAddress(module, name.as_ptr()) }
        }
    }

    pub fn pin_module() -> bool {
        let mut module: Hmodule = ptr::null_mut();
        let address = pin_module as *const () as *const u16;
        // SAFETY: with FROM_ADDRESS, `name` is an address inside this DLL; `module` is a valid out
        // pointer. PIN keeps the DLL mapped until the process exits.
        unsafe {
            GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
                address,
                &mut module,
            ) != 0
        }
    }

    pub fn open_external(target: &str) -> bool {
        let (operation, file) = (wide("open"), wide(target));
        // SAFETY: all strings are NUL-terminated UTF-16; null is allowed for the others.
        let result = unsafe {
            ShellExecuteW(ptr::null_mut(), operation.as_ptr(), file.as_ptr(), ptr::null(), ptr::null(), SW_SHOWNORMAL)
        };
        // ShellExecuteW reports success with a value greater than 32.
        result as usize > 32
    }

    /// Whether the window with this handle is on screen now: it exists, it and its parents are
    /// shown, and neither its top-level window nor that window's owner is minimised. (A floating
    /// dock is a window of its own, owned by the main window and hidden while that is minimised.)
    pub fn window_shown(hwnd: usize) -> Option<bool> {
        const GA_ROOT: u32 = 2;
        const GA_ROOTOWNER: u32 = 3;
        let hwnd = hwnd as *mut c_void;
        // SAFETY: plain queries by handle; a handle that is no longer a window is answered `None`.
        unsafe {
            if hwnd.is_null() || IsWindow(hwnd) == 0 {
                return None;
            }
            let minimised = |flag| {
                let top = GetAncestor(hwnd, flag);
                !top.is_null() && IsIconic(top) != 0
            };
            Some(IsWindowVisible(hwnd) != 0 && !minimised(GA_ROOT) && !minimised(GA_ROOTOWNER))
        }
    }

    /// The embedded browser's window inside the widget with this handle, or null.
    fn browser_window(widget: usize) -> *mut c_void {
        unsafe extern "system" fn find(hwnd: *mut c_void, out: isize) -> c_int {
            let mut name = [0u16; 32];
            // SAFETY: the buffer and its length go together; `out` is the address of a `usize`
            // that outlives the enumeration.
            unsafe {
                let len = GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as c_int) as usize;
                if String::from_utf16_lossy(&name[..len.min(name.len())]) == "CefBrowserWindow" {
                    *(out as *mut usize) = hwnd as usize;
                    return 0; // found: stop
                }
            }
            1
        }
        let mut browser = 0usize;
        // SAFETY: the handle is checked by the system; `browser` outlives the enumeration.
        unsafe {
            let widget = widget as *mut c_void;
            if !widget.is_null() && IsWindow(widget) != 0 {
                EnumChildWindows(widget, find, &mut browser as *mut usize as isize);
            }
        }
        browser as *mut c_void
    }

    pub fn embedded_browser(widget: usize) -> Embedded {
        // SAFETY: plain questions about window handles, which the system checks.
        unsafe {
            if IsWindow(widget as *mut c_void) == 0 {
                return Embedded::Unknown;
            }
            let browser = browser_window(widget);
            if browser.is_null() {
                Embedded::Missing
            } else if IsHungAppWindow(browser) != 0 {
                Embedded::Busy
            } else {
                Embedded::There
            }
        }
    }

    /// Makes the embedded browser inside the widget with this handle draw again: its window is
    /// set one pixel shorter and back to the size of its parent, which is what a resize of the
    /// dock does. Returns whether a browser window was found.
    pub fn refit_browser(widget: usize) -> bool {
        const SWP_NOZORDER: u32 = 0x0004;
        const SWP_NOACTIVATE: u32 = 0x0010;
        const SWP_ASYNCWINDOWPOS: u32 = 0x4000;
        let browser = browser_window(widget);
        if browser.is_null() {
            return false;
        }
        let mut rect = [0i32; 4];
        // SAFETY: handles are checked by the system; a window that went away makes the calls fail
        // and nothing happens. ASYNC: the windows belong to other threads, which must not be waited for.
        unsafe {
            let parent = GetParent(browser);
            if parent.is_null() || GetClientRect(parent, &mut rect) == 0 || rect[2] < 2 || rect[3] < 2 {
                return false;
            }
            let flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
            SetWindowPos(browser, ptr::null_mut(), 0, 0, rect[2], rect[3] - 1, flags);
            SetWindowPos(browser, ptr::null_mut(), 0, 0, rect[2], rect[3], flags);
        }
        true
    }

    pub fn mouse_button_down() -> bool {
        // Physical buttons: with swapped buttons the primary one is VK_RBUTTON, so check both.
        const VK_LBUTTON: c_int = 0x01;
        const VK_RBUTTON: c_int = 0x02;
        // SAFETY: no preconditions; the high bit of the result means "down now".
        unsafe { GetAsyncKeyState(VK_LBUTTON) < 0 || GetAsyncKeyState(VK_RBUTTON) < 0 }
    }
}

#[cfg(not(windows))]
mod imp {
    use std::ffi::{CStr, c_char, c_void};

    use super::{Embedded, Library};

    #[cfg_attr(target_os = "linux", link(name = "dl"))]
    unsafe extern "C" {
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }

    /// `RTLD_DEFAULT`: search every library loaded into the process.
    #[cfg(target_os = "macos")]
    const RTLD_DEFAULT: *mut c_void = -2isize as *mut c_void;
    #[cfg(not(target_os = "macos"))]
    const RTLD_DEFAULT: *mut c_void = std::ptr::null_mut();

    pub fn find_symbol(_library: Library, name: &CStr) -> *mut c_void {
        // SAFETY: `name` is NUL-terminated; RTLD_DEFAULT is a valid pseudo-handle.
        unsafe { dlsym(RTLD_DEFAULT, name.as_ptr()) }
    }

    /// Shared objects are not unloaded by OBS (it never calls `dlclose` on modules).
    pub fn pin_module() -> bool {
        true
    }

    pub fn open_external(target: &str) -> bool {
        let program = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
        match std::process::Command::new(program).arg(target).spawn() {
            Ok(mut child) => {
                // Reap the helper when it exits, so it never lingers as a zombie.
                std::thread::spawn(move || child.wait());
                true
            }
            Err(e) => {
                log::warn!(target: "plugin", "{program} failed: {e}");
                false
            }
        }
    }

    /// Not known here without a windowing library; callers then rely on timing alone.
    pub fn mouse_button_down() -> bool {
        false
    }

    pub fn window_shown(_hwnd: usize) -> Option<bool> {
        None
    }

    pub fn embedded_browser(_widget: usize) -> Embedded {
        Embedded::Unknown
    }

    pub fn refit_browser(_widget: usize) -> bool {
        false
    }
}

/// The address of `name` in an already loaded `library`, or null. On Linux and macOS every
/// loaded library is searched.
pub fn find_symbol(library: Library, name: &CStr) -> *mut c_void {
    imp::find_symbol(library, name)
}

/// Keeps this plugin mapped in memory until the process exits, so a late callback or a thread
/// that outlives `obs_module_unload` can never run code from an unloaded library.
pub fn pin_module() -> bool {
    imp::pin_module()
}

/// The embedded browser of a widget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Embedded {
    /// The widget has no window (any more), or this system cannot be asked.
    Unknown,
    /// There is no browser in the widget.
    Missing,
    /// There is one, but its thread does not answer now.
    Busy,
    There,
}

/// Whether [`window_shown`] and [`embedded_browser`] can tell anything on this system. Elsewhere it
/// takes a windowing library to look at windows.
pub const SEES_WINDOWS: bool = cfg!(windows);

/// Whether the window with this native handle is on screen now; `None` if it is not a window, or
/// not known here.
pub fn window_shown(hwnd: usize) -> Option<bool> {
    imp::window_shown(hwnd)
}

/// What there is of the embedded browser inside the widget with this native handle.
pub fn embedded_browser(widget: usize) -> Embedded {
    imp::embedded_browser(widget)
}

/// Makes the embedded browser inside the widget with this native handle draw again.
pub fn refit_browser(widget: usize) -> bool {
    imp::refit_browser(widget)
}

/// Opens a web address in the default browser or a folder in the file manager. The caller
/// checks the target first (see [`crate::view::external_target`]).
pub fn open_external(target: &str) -> bool {
    imp::open_external(target)
}

/// Whether a mouse button is held down right now, anywhere (Windows only; false elsewhere).
pub fn mouse_button_down() -> bool {
    imp::mouse_button_down()
}

/// Whether OBS runs as a Wayland client, where obs-browser offers no docks.
pub fn is_wayland() -> bool {
    const OBS_NIX_PLATFORM_WAYLAND: i32 = 2;
    match crate::sys::late::get().nix_platform {
        // SAFETY: the prototype matches `obs_get_nix_platform` in libobs/obs-nix-platform.h.
        Some(get) => unsafe { get() == OBS_NIX_PLATFORM_WAYLAND },
        None => false,
    }
}
