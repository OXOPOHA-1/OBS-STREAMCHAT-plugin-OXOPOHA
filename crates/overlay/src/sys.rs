//! Everything that is said to Windows.
//!
//! What Windows says is only written down here, as [`Event`]s: many of its functions call the
//! window back before they return, and whoever called them would meet himself. The events are read
//! one after another by the loop of the thread the window belongs to ([`Window::next`]).

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::{null, null_mut};
use std::sync::OnceLock;

use windows_sys::Wdk::System::SystemServices::RtlGetVersion;
use windows_sys::Win32::Foundation::{HMODULE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{DWM_TIMING_INFO, DwmGetCompositionTimingInfo};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, ClientToScreen, CreateCompatibleDC,
    CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, EnumDisplayMonitors, GetMonitorInfoW, HBITMAP, HDC,
    HGDIOBJ, HMONITOR, MONITORINFO, SelectObject,
};
use windows_sys::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleHandleExW,
};
use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW;
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows_sys::Win32::UI::Controls::WM_MOUSELEAVE;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI, SetThreadDpiAwarenessContext,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::{BOOL, PCWSTR, w};

use crate::canvas::Area;
use crate::pace::Beat;
use crate::place::{Edge, Monitor, PLAIN, Rect};

/// What has happened to the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// Where the pointer is, in pixels of the desktop.
    Moved([i32; 2]),
    Down([i32; 2]),
    Up([i32; 2]),
    /// The pointer is not above the window any more.
    Left,
    /// Somebody else has taken the pointer away.
    Lost,
    /// 120 is one step of an ordinary wheel, upwards.
    Wheel(i32),
    /// A key, by its number in Windows.
    Key(u16),
    /// There are other screens, or they have another size or resolution.
    Screens,
    /// The computer has slept.
    Awake,
    /// Another window has come to the front.
    Front,
    Timer(usize),
    /// Somebody has [knocked](knock).
    Knock,
    Close,
}

/// Sent by [`knock`].
const KNOCK: u32 = WM_APP + 1;

/// The windows of all threads have the same procedure, but every thread has one of them at most.
#[derive(Default)]
struct Notes {
    window: Cell<HWND>,
    events: RefCell<VecDeque<Event>>,
    /// A message is being handled that the loop has fetched itself: it will look at the events
    /// right afterwards.
    awake: Cell<bool>,
    /// The window is being moved by ourselves.
    moving: Cell<bool>,
    /// What was in front before the window was clicked.
    before: Cell<HWND>,
}

thread_local! {
    static NOTES: Notes = Notes::default();
}

fn note(event: Event) {
    let _ = NOTES.try_with(|n| {
        n.events.borrow_mut().push_back(event);
        if !n.awake.get() {
            // SAFETY: posting to a window that is gone does nothing.
            unsafe { PostMessageW(n.window.get(), WM_NULL, 0, 0) };
        }
    });
}

/// Wakes the thread of a window from any other one; it gets an [`Event::Knock`].
pub fn knock(window: isize) -> bool {
    // SAFETY: posting to a window that is gone does nothing.
    window != 0 && unsafe { PostMessageW(window as HWND, KNOCK, 0, 0) } != 0
}

fn taskbar_created() -> u32 {
    static NUMBER: OnceLock<u32> = OnceLock::new();
    // SAFETY: the name is a constant, ending with a zero.
    *NUMBER.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) })
}

unsafe extern "system" fn procedure(window: HWND, message: u32, a: WPARAM, b: LPARAM) -> LRESULT {
    // Nothing may unwind into Windows.
    let answer = catch_unwind(AssertUnwindSafe(|| answer(window, message, a, b))).unwrap_or(None);
    // SAFETY: exactly what this procedure was called with.
    answer.unwrap_or_else(|| unsafe { DefWindowProcW(window, message, a, b) })
}

/// Nothing: whatever Windows does by itself.
fn answer(window: HWND, message: u32, a: WPARAM, b: LPARAM) -> Option<LRESULT> {
    let half = |v: isize, n: u32| i32::from((v >> (16 * n)) as i16);
    let place = || {
        let mut at = POINT { x: half(b, 0), y: half(b, 1) };
        // SAFETY: `at` can be written to.
        unsafe { ClientToScreen(window, &mut at) };
        [at.x, at.y]
    };
    match message {
        KNOCK => note(Event::Knock),
        WM_MOUSEMOVE => note(Event::Moved(place())),
        WM_LBUTTONDOWN => note(Event::Down(place())),
        WM_LBUTTONUP => note(Event::Up(place())),
        WM_MOUSELEAVE => note(Event::Left),
        WM_CAPTURECHANGED => note(Event::Lost),
        WM_MOUSEWHEEL => note(Event::Wheel(half(a as isize, 1))),
        WM_KEYDOWN => note(Event::Key(a as u16)),
        WM_TIMER => note(Event::Timer(a)),
        WM_CLOSE => note(Event::Close),
        // The window hears of a new resolution also when it is only dragged to another screen.
        WM_DISPLAYCHANGE | WM_DPICHANGED => note(Event::Screens),
        WM_POWERBROADCAST => {
            if a == PBT_APMRESUMEAUTOMATIC as usize {
                note(Event::Awake);
            }
            return Some(1);
        }
        // The pointer gets its form when the event about its place is read.
        WM_SETCURSOR => return Some(1),
        WM_MOUSEACTIVATE => {
            NOTES.with(|n| n.before.set(foreground()));
            return None;
        }
        WM_WINDOWPOSCHANGING => {
            if !NOTES.with(|n| n.moving.get()) {
                // Its place is our business alone: Windows moves windows when screens come and go,
                // and there are programs that like to arrange those of others.
                // SAFETY: with this message comes a WINDOWPOS that may be changed.
                unsafe { (*(b as *mut WINDOWPOS)).flags |= SWP_NOMOVE | SWP_NOSIZE };
            }
        }
        m if m == taskbar_created() => note(Event::Front),
        _ => return None,
    }
    Some(0)
}

unsafe extern "system" fn another_in_front(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    let _ = catch_unwind(|| note(Event::Front));
}

/// The module this code is in: the plugin, or the program itself.
fn module() -> HMODULE {
    let mut module = null_mut();
    let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    // SAFETY: with this flag the name is an address inside the module; `module` can be written to.
    unsafe { GetModuleHandleExW(flags, procedure as *const () as PCWSTR, &mut module) };
    module
}

/// The class is made once and stays: the plugin is never unloaded before OBS ends.
fn class() -> io::Result<PCWSTR> {
    static CLASS: OnceLock<u16> = OnceLock::new();
    let name = w!("StreamChatDesk");
    let class =
        WNDCLASSW { lpfnWndProc: Some(procedure), hInstance: module(), lpszClassName: name, ..Default::default() };
    // SAFETY: the structure is complete, the procedure lives as long as the module.
    if *CLASS.get_or_init(|| unsafe { RegisterClassW(&class) }) == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(name)
}

/// Always, whatever the program around it does: sharp, and with real pixels.
pub fn see_real_pixels() {
    // SAFETY: changes only how this thread sees the screens.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

const CALM: WINDOW_EX_STYLE = WS_EX_TRANSPARENT | WS_EX_NOACTIVATE;

/// The window. Belongs to the thread that made it.
pub struct Window {
    handle: HWND,
    hook: HWINEVENTHOOK,
    sheet: Option<Sheet>,
    /// Whether Windows was told a part of the window only and did not like it.
    whole: bool,
}

impl Window {
    /// It is not to be seen until [`Window::show`].
    pub fn new(at: Rect) -> io::Result<Window> {
        let style = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | CALM;
        let (class, title) = (class()?, w!("Stream Chat"));
        NOTES.with(|n| n.moving.set(true));
        // SAFETY: the class exists, the title is a constant, nothing else is needed.
        let handle = unsafe {
            CreateWindowExW(
                style,
                class,
                title,
                WS_POPUP,
                at.x,
                at.y,
                at.w,
                at.h,
                null_mut(),
                null_mut(),
                module(),
                null(),
            )
        };
        NOTES.with(|n| n.moving.set(false));
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        NOTES.with(|n| n.window.set(handle));
        let event = EVENT_SYSTEM_FOREGROUND;
        // SAFETY: the function is one of this module; it is called on this thread, by its loop.
        let hook =
            unsafe { SetWinEventHook(event, event, null_mut(), Some(another_in_front), 0, 0, WINEVENT_OUTOFCONTEXT) };
        Ok(Window { handle, hook, sheet: None, whole: false })
    }

    /// For [`knock`].
    pub fn name(&self) -> isize {
        self.handle as isize
    }

    /// The next event; waits until there is one. Nothing if the thread is asked to end.
    pub fn next(&mut self) -> Option<Event> {
        loop {
            if let Some(event) = NOTES.with(|n| n.events.borrow_mut().pop_front()) {
                return Some(event);
            }
            let mut message = MSG::default();
            // SAFETY: `message` can be written to, and is given back as it was filled.
            unsafe {
                if GetMessageW(&mut message, null_mut(), 0, 0) <= 0 {
                    return None;
                }
                NOTES.with(|n| n.awake.set(true));
                TranslateMessage(&message);
                DispatchMessageW(&message);
                NOTES.with(|n| n.awake.set(false));
            }
        }
    }

    /// Whether there are events that wait already.
    pub fn is_busy(&self) -> bool {
        NOTES.with(|n| !n.events.borrow().is_empty())
    }

    fn ourselves<T>(&self, deed: impl FnOnce() -> T) -> T {
        NOTES.with(|n| n.moving.set(true));
        let done = deed();
        NOTES.with(|n| n.moving.set(false));
        done
    }

    /// Paper as large as the window is to be: blue, green, red, alpha, premultiplied. What was
    /// written on it stays as long as the size does.
    pub fn sheet(&mut self, size: [u32; 2]) -> io::Result<&mut [u8]> {
        if self.sheet.as_ref().is_none_or(|s| s.size != size) {
            self.sheet = None;
            self.sheet = Some(Sheet::new(size)?);
        }
        Ok(self.sheet.as_mut().map(Sheet::pixels).unwrap_or_default())
    }

    /// Shows what is on the paper, at this place. `news`: the only part of it that is different.
    pub fn put(&mut self, [x, y]: [i32; 2], news: Option<Area>) -> io::Result<()> {
        let Some(sheet) = &self.sheet else { return Ok(()) };
        let size = SIZE { cx: sheet.size[0] as i32, cy: sheet.size[1] as i32 };
        let (to, from) = (POINT { x, y }, POINT { x: 0, y: 0 });
        let news = news.filter(|_| !self.whole);
        let dirty = news.map(|[l, t, r, b]| RECT { left: l as i32, top: t as i32, right: r as i32, bottom: b as i32 });
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let mut info = UPDATELAYEREDWINDOWINFO {
            cbSize: size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
            pptDst: &to,
            psize: &size,
            hdcSrc: sheet.dc,
            pptSrc: &from,
            pblend: &blend,
            dwFlags: ULW_ALPHA,
            prcDirty: dirty.as_ref().map_or(null(), |r| r),
            ..Default::default()
        };
        // SAFETY: everything the structure points to lives until the end of this function.
        let update = |info| self.ourselves(|| unsafe { UpdateLayeredWindowIndirect(self.handle, info) } != 0);
        if update(&info) {
            return Ok(());
        }
        let why = io::Error::last_os_error();
        info.prcDirty = null();
        if dirty.is_some() && update(&info) {
            log::warn!(target: "desk", "the window can only be painted as a whole: {why}");
            self.whole = true;
            return Ok(());
        }
        Err(why)
    }

    pub fn move_to(&self, [x, y]: [i32; 2]) {
        let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
        // SAFETY: the window is ours.
        self.ourselves(|| unsafe { SetWindowPos(self.handle, null_mut(), x, y, 0, 0, flags) });
    }

    pub fn show(&self) {
        // SAFETY: the window is ours.
        unsafe { ShowWindow(self.handle, SW_SHOWNOACTIVATE) };
        self.raise();
    }

    pub fn hide(&self) {
        // SAFETY: the window is ours.
        unsafe { ShowWindow(self.handle, SW_HIDE) };
    }

    /// Above all other windows, also above those that want the same.
    pub fn raise(&self) {
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
        // SAFETY: the window is ours.
        unsafe { SetWindowPos(self.handle, HWND_TOPMOST, 0, 0, 0, 0, flags) };
    }

    /// Leaves it out of every recording of the screen, or not. False: Windows cannot do that.
    pub fn hide_from_recordings(&self, hidden: bool) -> bool {
        let how = if hidden && can_hide() { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE };
        // SAFETY: the window is ours.
        let done = unsafe { SetWindowDisplayAffinity(self.handle, how) } != 0;
        if !done {
            log::warn!(target: "desk", "the window cannot be kept out of recordings: {}", io::Error::last_os_error());
        }
        done && (!hidden || how == WDA_EXCLUDEFROMCAPTURE)
    }

    /// From now on the window has the pointer when it is above it, and may be active.
    pub fn take_pointer(&self) {
        self.change_style(|style| style & !CALM);
    }

    /// From now on everything passes through the window.
    pub fn let_pointer_through(&self) {
        self.release();
        self.change_style(|style| style | CALM);
    }

    fn change_style(&self, change: impl FnOnce(u32) -> u32) {
        // SAFETY: the window is ours, and the value one for its style.
        unsafe {
            let style = GetWindowLongPtrW(self.handle, GWL_EXSTYLE) as u32;
            SetWindowLongPtrW(self.handle, GWL_EXSTYLE, change(style) as isize);
        }
    }

    /// Takes the keyboard, if the program around us has it now: the person has just clicked there.
    /// Returns the window that had it.
    pub fn take_keyboard(&self) -> Option<isize> {
        let before = foreground();
        // SAFETY: the window is ours.
        (is_ours(before) && before != self.handle && unsafe { SetForegroundWindow(self.handle) } != 0)
            .then_some(before as isize)
    }

    /// Gives the keyboard back to the window that had it, or to whichever is next.
    pub fn give_keyboard_back(&self, before: Option<isize>) {
        if foreground() != self.handle {
            return;
        }
        let clicked = NOTES.with(|n| n.before.replace(null_mut()));
        let before = [before.map_or(null_mut(), |b| b as HWND), clicked];
        // SAFETY: Windows checks the handles of windows that may be gone.
        let given = before.into_iter().any(|b| unsafe {
            !b.is_null() && b != self.handle && IsWindowVisible(b) != 0 && SetForegroundWindow(b) != 0
        });
        if !given {
            // Windows finds the next one itself when the one in front disappears.
            self.hide();
            self.show();
        }
    }

    /// The pointer belongs to the window until [`Window::release`], also outside of it.
    pub fn capture(&self) {
        // SAFETY: the window is ours.
        unsafe { SetCapture(self.handle) };
    }

    pub fn release(&self) {
        // SAFETY: does nothing if this thread does not have the pointer.
        unsafe { ReleaseCapture() };
    }

    /// Has Windows say when the pointer leaves the window.
    pub fn watch_pointer(&self) {
        let mut track = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: self.handle,
            dwHoverTime: 0,
        };
        // SAFETY: the structure is complete.
        unsafe { TrackMouseEvent(&mut track) };
    }

    /// Once, after this many milliseconds. A second one with the same number replaces the first.
    pub fn remind(&self, number: usize, after: u32) {
        // SAFETY: the window is ours.
        unsafe { SetTimer(self.handle, number, after, None) };
    }

    pub fn forget(&self, number: usize) {
        // SAFETY: the window is ours; a timer that does not exist is no harm.
        unsafe { KillTimer(self.handle, number) };
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: both were made by this thread and are used no more.
        unsafe {
            if !self.hook.is_null() {
                UnhookWinEvent(self.hook);
            }
            DestroyWindow(self.handle);
        }
        NOTES.with(|n| {
            n.window.set(null_mut());
            n.events.borrow_mut().clear();
        });
    }
}

/// What the window is painted on before Windows gets it.
struct Sheet {
    dc: HDC,
    bitmap: HBITMAP,
    was: HGDIOBJ,
    bits: *mut u8,
    size: [u32; 2],
}

impl Sheet {
    fn new(size: [u32; 2]) -> io::Result<Sheet> {
        let header = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size[0] as i32,
            // The first row is the uppermost.
            biHeight: -(size[1] as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        };
        let info = BITMAPINFO { bmiHeader: header, ..Default::default() };
        let mut bits = null_mut();
        // SAFETY: the description is complete; what is made here is freed in `drop`.
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if dc.is_null() || bitmap.is_null() || bits.is_null() {
                let why = io::Error::last_os_error();
                DeleteDC(dc);
                return Err(why);
            }
            Ok(Sheet { dc, bitmap, was: SelectObject(dc, bitmap), bits: bits.cast(), size })
        }
    }

    fn pixels(&mut self) -> &mut [u8] {
        // SAFETY: Windows has made room for exactly these pixels, and nobody else uses them now.
        unsafe { std::slice::from_raw_parts_mut(self.bits, self.size[0] as usize * self.size[1] as usize * 4) }
    }
}

impl Drop for Sheet {
    fn drop(&mut self) {
        // SAFETY: made in `new`, and used by nobody any more.
        unsafe {
            SelectObject(self.dc, self.was);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

fn foreground() -> HWND {
    // SAFETY: always allowed.
    unsafe { GetForegroundWindow() }
}

fn is_ours(window: HWND) -> bool {
    let mut process = 0;
    // SAFETY: `process` can be written to; Windows checks the handle.
    unsafe { GetWindowThreadProcessId(window, &mut process) != 0 && process == GetCurrentProcessId() }
}

/// The form of the pointer above this part of the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pointer {
    Move,
    Hand,
    Pull(Edge),
}

pub fn set_pointer(form: Pointer) {
    let name = match form {
        Pointer::Move => IDC_SIZEALL,
        Pointer::Hand => IDC_HAND,
        Pointer::Pull(Edge { x: 0, .. }) => IDC_SIZENS,
        Pointer::Pull(Edge { y: 0, .. }) => IDC_SIZEWE,
        Pointer::Pull(Edge { x, y }) if x == y => IDC_SIZENWSE,
        Pointer::Pull(_) => IDC_SIZENESW,
    };
    // SAFETY: these pointers belong to Windows and are never freed.
    unsafe { SetCursor(LoadCursorW(null_mut(), name)) };
}

/// All screens there are.
pub fn screens() -> Vec<Monitor> {
    unsafe extern "system" fn add(screen: HMONITOR, _: HDC, _: *mut RECT, all: LPARAM) -> BOOL {
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let (mut across, mut down) = (PLAIN, PLAIN);
        // SAFETY: `all` is the list below, which nobody else uses meanwhile; the rest can be
        // written to.
        unsafe {
            if GetMonitorInfoW(screen, &mut info) != 0 {
                GetDpiForMonitor(screen, MDT_EFFECTIVE_DPI, &mut across, &mut down);
                let rect = |r: RECT| Rect { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top };
                (*(all as *mut Vec<Monitor>)).push(Monitor {
                    area: rect(info.rcMonitor),
                    work: rect(info.rcWork),
                    dpi: across.max(PLAIN),
                    main: info.dwFlags & MONITORINFOF_PRIMARY != 0,
                });
            }
        }
        1
    }
    let mut all: Vec<Monitor> = Vec::new();
    // SAFETY: the list lives longer than the call.
    unsafe { EnumDisplayMonitors(null_mut(), null(), Some(add), &raw mut all as LPARAM) };
    all.retain(|m| m.area.w > 0 && m.area.h > 0);
    all
}

/// Whether windows can be left out of recordings of the screen. Older versions would show a black
/// box there.
pub fn can_hide() -> bool {
    static CAN: OnceLock<bool> = OnceLock::new();
    *CAN.get_or_init(|| {
        let size = size_of::<OSVERSIONINFOW>() as u32;
        let mut version = OSVERSIONINFOW { dwOSVersionInfoSize: size, ..Default::default() };
        // SAFETY: the structure says how large it is.
        unsafe { RtlGetVersion(&mut version) };
        (version.dwMajorVersion, version.dwBuildNumber) >= (10, 19041)
    })
}

/// When the screen was refreshed last, and how often that happens.
pub fn beat() -> Option<Beat> {
    let mut timing = DWM_TIMING_INFO { cbSize: size_of::<DWM_TIMING_INFO>() as u32, ..Default::default() };
    let (mut now, mut second) = (0, 0);
    // SAFETY: everything here can be written to, and the structure says how large it is.
    unsafe {
        if DwmGetCompositionTimingInfo(null_mut(), &mut timing) < 0 {
            return None;
        }
        QueryPerformanceFrequency(&mut second);
        QueryPerformanceCounter(&mut now);
    }
    if second <= 0 {
        return None;
    }
    let period = timing.qpcRefreshPeriod as f64 / second as f64;
    // The refresh it speaks of may be one that is still to come.
    let since = (now - timing.qpcVBlank as i64) as f64 / second as f64;
    let since = if since < 0.0 && since > -0.1 && period > 0.0 { since.rem_euclid(period) } else { since };
    Some(Beat { since, period })
}
