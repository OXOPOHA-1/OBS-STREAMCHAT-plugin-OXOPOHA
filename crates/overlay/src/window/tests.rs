//! With real windows, but on a desktop of their own: they appear on nobody's screen and take
//! nobody's keyboard. A desktop belongs to a whole process, so every test starts itself once more.

use std::ffi::OsString;
use std::os::windows::ffi::OsStrExt;
use std::pin::Pin;
use std::ptr::{null, null_mut};
use std::sync::OnceLock;

use serde_json::{Value, json};
use streamchat_core::clock::SystemClock;
use streamchat_core::hub::Hub;
use streamchat_show::{Fetched, Gallery, Wish};
use tokio::runtime::Runtime;
use windows_sys::Win32::Foundation::{CloseHandle, HWND, POINT, RECT, WAIT_OBJECT_0};
use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
use windows_sys::Win32::System::StationsAndDesktops::{CloseDesktop, CreateDesktopW};
use windows_sys::Win32::System::Threading::{
    CREATE_UNICODE_ENVIRONMENT, CreateProcessW, GetExitCodeProcess, PROCESS_INFORMATION, STARTUPINFOW,
    TerminateProcess, WaitForSingleObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::*;

/// Set in the second process: where it writes why it has failed.
const KEY: &str = "STREAM_CHAT_DESK_UNSEEN";
const LONG: Duration = Duration::from_secs(20);

fn unseen(name: &str, test: fn()) {
    if let Some(file) = std::env::var_os(KEY) {
        std::panic::set_hook(Box::new(move |why| _ = std::fs::write(&file, why.to_string())));
        return test();
    }
    let zero = |s: OsString| s.encode_wide().chain([0]).collect::<Vec<u16>>();
    let desktop = zero(format!("stream-chat-{name}-{}", std::process::id()).into());
    let told = std::env::temp_dir().join(format!("stream-chat-desk-{name}-{}.txt", std::process::id()));
    let module = module_path!().split_once("::").unwrap().1;
    let mut line: OsString = "\"".into();
    line.push(std::env::current_exe().unwrap());
    line.push(format!("\" --exact {module}::{name} --include-ignored --test-threads=1"));
    let mut line = zero(line);
    let mut environment: Vec<u16> = Vec::new();
    let own = [(OsString::from(KEY), told.clone().into_os_string())];
    for (key, value) in std::env::vars_os().filter(|v| v.0 != KEY).chain(own) {
        environment.extend(key.encode_wide().chain("=".encode_utf16()).chain(value.encode_wide()).chain([0]));
    }
    environment.push(0);
    let mut code = 1;
    // SAFETY: every text ends with a zero, every structure is complete and lives long enough.
    unsafe {
        const EVERYTHING: u32 = 0x1000_0000;
        let private = CreateDesktopW(desktop.as_ptr(), null(), null(), 0, EVERYTHING, null());
        assert!(!private.is_null(), "{}", io::Error::last_os_error());
        let start = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            lpDesktop: desktop.as_ptr().cast_mut(),
            ..Default::default()
        };
        let mut process = PROCESS_INFORMATION::default();
        let flags = CREATE_UNICODE_ENVIRONMENT | 0x0800_0000;
        let begun = CreateProcessW(
            null(),
            line.as_mut_ptr(),
            null(),
            null(),
            0,
            flags,
            environment.as_ptr().cast(),
            null(),
            &start,
            &mut process,
        );
        assert!(begun != 0, "{}", io::Error::last_os_error());
        if WaitForSingleObject(process.hProcess, 60_000) != WAIT_OBJECT_0 {
            TerminateProcess(process.hProcess, 2);
        }
        GetExitCodeProcess(process.hProcess, &mut code);
        CloseHandle(process.hThread);
        CloseHandle(process.hProcess);
        CloseDesktop(private);
    }
    let why = std::fs::read_to_string(&told).unwrap_or_default();
    let _ = std::fs::remove_file(&told);
    assert!(code == 0, "{code}: {why}");
}

struct Nothing;

impl Gallery for Nothing {
    fn fetch(&self, _: Wish) -> Pin<Box<dyn Future<Output = Fetched> + Send + '_>> {
        Box::pin(async { Fetched::Never })
    }
}

/// Whatever is asked for is a picture that is another one every 40 milliseconds.
struct Moving;

impl Gallery for Moving {
    fn fetch(&self, _: Wish) -> Pin<Box<dyn Future<Output = Fetched> + Send + '_>> {
        let palette = [200, 40, 40, 40, 200, 40, 40, 40, 200, 230, 230, 60];
        let mut bytes = Vec::new();
        let mut file = gif::Encoder::new(&mut bytes, 16, 16, &palette).unwrap();
        for n in 0..4 {
            let buffer = vec![n; 256].into();
            file.write_frame(&gif::Frame { width: 16, height: 16, delay: 4, buffer, ..Default::default() }).unwrap();
        }
        drop(file);
        Box::pin(async { Fetched::Ready { bytes: bytes.into(), poor: false } })
    }
}

fn rt() -> &'static Runtime {
    static RT: OnceLock<Runtime> = OnceLock::new();
    RT.get_or_init(|| tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_time().build().unwrap())
}

fn message(id: &str, text: &str) -> Message {
    serde_json::from_value(json!({
        "id": id, "platform": "twitch", "channel": "c", "ts": 0,
        "user": { "id": id, "name": "Kaktoos_", "color": "#ff7a45", "badges": [] },
        "parts": [{ "t": "text", "v": text }]
    }))
    .unwrap()
}

/// An open window and everything around it.
struct Bench {
    hub: Arc<Hub>,
    world: Arc<World>,
    screens: Arc<Mutex<Vec<Monitor>>>,
    tell: Sender<Told>,
    told: Receiver<Told>,
    dir: PathBuf,
    handle: Option<Handle>,
}

fn screen(x: i32, y: i32, w: i32, h: i32, dpi: u32) -> Monitor {
    let area = Rect { x, y, w, h };
    Monitor { area, work: area, dpi, main: x == 0 && y == 0 }
}

const fn rect(x: i32, y: i32, w: i32, h: i32) -> Rect {
    Rect { x, y, w, h }
}

impl Bench {
    /// `place`: what the file says.
    fn new(screens: &[Monitor], place: Option<Value>) -> Bench {
        crate::register_locales();
        let hub = Hub::new(rt().handle().clone(), Arc::new(SystemClock));
        // Nothing moves by itself.
        let still = json!({ "design": { "motion": { "arrive": { "ms": 0 }, "leave": { "ms": 0 }, "shift": 0 } } });
        hub.set_view("still", still);
        let world = World::new(hub.clone(), rt().handle().clone(), Arc::new(Nothing), || 0, Vec::new);
        let dir = std::env::temp_dir().join(format!("stream-chat-desk-окно-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        if let Some(place) = place {
            std::fs::write(dir.join("place.json"), place.to_string()).unwrap();
        }
        let (tell, told) = channel();
        let screens = Arc::new(Mutex::new(screens.to_vec()));
        let mut bench = Bench { hub, world, screens, tell, told, dir, handle: None };
        bench.open();
        bench
    }

    fn open(&mut self) {
        let (tell, screens) = (self.tell.clone(), self.screens.clone());
        let options = Options {
            place: self.dir.join("place.json"),
            view: Some("still".into()),
            zoom: 100,
            hidden: true,
            samples: Box::new(|| vec![message("sample", "this is only here while the window is arranged")]),
            told: Box::new(move |what| _ = tell.send(what)),
        };
        let around =
            Around { enter: Box::new(sys::see_real_pixels), screens: Box::new(move || screens.lock().clone()) };
        self.handle = Some(Handle::start(&self.world, options, around).unwrap());
    }

    fn handle(&self) -> &Handle {
        self.handle.as_ref().unwrap()
    }

    fn window(&self) -> HWND {
        self.handle().shared.window.load(Ordering::Acquire) as HWND
    }

    fn rect(&self) -> Rect {
        let mut r = RECT::default();
        unsafe { GetWindowRect(self.window(), &mut r) };
        rect(r.left, r.top, r.right - r.left, r.bottom - r.top)
    }

    fn style(&self) -> u32 {
        unsafe { GetWindowLongPtrW(self.window(), GWL_EXSTYLE) as u32 }
    }

    fn is_visible(&self) -> bool {
        unsafe { IsWindowVisible(self.window()) != 0 }
    }

    fn picture(&self) -> [u32; 2] {
        self.handle().shared.canvas.lock().picture().size
    }

    /// How many pixels of the chat are not empty.
    fn painted(&self) -> usize {
        self.handle().shared.canvas.lock().picture().pixels.chunks(4).filter(|p| p[3] != 0).count()
    }

    #[track_caller]
    fn until(&self, what: &str, good: impl Fn(&Bench) -> bool) {
        let end = Instant::now() + LONG;
        while !good(self) {
            assert!(Instant::now() < end, "{what}: {:?}, visible: {}", self.rect(), self.is_visible());
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[track_caller]
    fn stands(&self, at: Rect) {
        self.until(&format!("{at:?}"), |b| b.rect() == at && b.picture() == [at.w as u32, at.h as u32]);
    }

    fn post(&self, message: u32, a: usize, b: isize) {
        assert!(unsafe { PostMessageW(self.window(), message, a, b) } != 0);
    }

    /// What the mouse does at a place of the desktop.
    fn mouse(&self, message: u32, at: [i32; 2]) {
        let mut at = POINT { x: at[0], y: at[1] };
        unsafe { ScreenToClient(self.window(), &mut at) };
        self.post(message, 0, (u32::from(at.x as u16) | u32::from(at.y as u16) << 16) as isize);
        // Its place is told from the corner of the window, which moves along.
        self.settle();
    }

    /// Until the window has done everything it was told.
    fn settle(&self) {
        let mut answer = 0;
        for _ in 0..2 {
            let done = unsafe { SendMessageTimeoutW(self.window(), WM_NULL, 0, 0, SMTO_NORMAL, 5000, &mut answer) };
            assert!(done != 0, "the window does not answer");
        }
        std::thread::sleep(Duration::from_millis(20));
    }

    /// What the file says; it is written a moment after the window was let go.
    fn saved(&self) -> Option<Value> {
        serde_json::from_slice(&std::fs::read(self.dir.join("place.json")).ok()?).ok()
    }

    #[track_caller]
    fn keeps(&self, place: Value) {
        self.until(&format!("{place} in the file"), |b| b.saved().as_ref() == Some(&place));
    }

    /// Where a button is on the desktop.
    fn button(&self, spot: Spot, dpi: u32) -> [i32; 2] {
        let Rect { x, y, w, h } = self.rect();
        let mut panel = Panel::default();
        let fonts = std::sync::Mutex::new(streamchat_text::Fonts::new());
        let tools = Some(Tools { zoom: 100, ..Tools::default() });
        panel.paint(Look { size: [w as u32, h as u32], dpi, tools }, &fonts);
        let all = (0..h).step_by(6).flat_map(|down| (0..w).step_by(6).map(move |across| [across, down]));
        let at = all.into_iter().find(|at| panel.spot(*at) == spot).unwrap();
        [x + at[0], y + at[1]]
    }

    #[track_caller]
    fn arrange(&self) {
        self.handle().order(Order::Arrange(true));
        assert!(self.handle().is_arranged());
        self.until("arranging", |b| b.style() & (WS_EX_TRANSPARENT | WS_EX_NOACTIVATE) == 0 && b.is_visible());
        self.settle();
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        self.handle = None;
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

const ONE: Monitor = Monitor { area: rect(0, 0, 1920, 1080), work: rect(0, 0, 1920, 1080), dpi: 96, main: true };

#[test]
fn it_shows_the_chat_and_is_in_nobodys_way() {
    unseen("it_shows_the_chat_and_is_in_nobodys_way", || {
        let mut b = Bench::new(&[ONE], None);
        b.stands(rect(1460, 153, 420, 620));
        // Nobody has written anything: only for a moment one sees where it is.
        b.until("where it is", Bench::is_visible);
        assert_eq!(b.painted(), 0);
        b.until("nothing to be seen", |b| !b.is_visible());
        let calm = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        assert_eq!(b.style() & calm, calm, "{:x}", b.style());
        let mut affinity = 0;
        assert!(unsafe { GetWindowDisplayAffinity(b.window(), &mut affinity) } != 0);
        assert_eq!(affinity == WDA_EXCLUDEFROMCAPTURE, sys::can_hide());
        b.handle().order(Order::Hidden(false));
        b.settle();
        assert!(unsafe { GetWindowDisplayAffinity(b.window(), &mut affinity) } != 0);
        assert_eq!(affinity, WDA_NONE);

        b.hub.push(message("1", "hello there"));
        b.until("a message", |b| b.painted() > 200 && b.is_visible());
        // It is not to be arranged now.
        b.mouse(WM_LBUTTONDOWN, [1600, 400]);
        b.mouse(WM_MOUSEMOVE, [1500, 300]);
        b.mouse(WM_LBUTTONUP, [1500, 300]);
        b.post(WM_MOUSEWHEEL, 120 << 16, 0);
        b.settle();
        assert_eq!(b.rect(), rect(1460, 153, 420, 620));
        assert!(b.told.try_recv().is_err());
        assert!(!b.dir.join("place.json").exists(), "nobody has put it anywhere");
        // The last message is gone, and so is the window.
        b.hub.clear_all();
        b.until("nothing to be seen", |b| !b.is_visible());
        b.hub.push(message("2", "back again"));
        b.until("the next message", |b| b.painted() > 200 && b.is_visible());
        // Opened again it has what was said before from the first moment.
        b.handle = None;
        b.open();
        assert!(!b.is_visible());
        b.until("the window", Bench::is_visible);
        assert!(b.painted() > 200);
    });
}

#[test]
fn it_is_dragged_resized_and_let_go() {
    unseen("it_is_dragged_resized_and_let_go", || {
        let b = Bench::new(&[ONE], Some(json!({ "x": 100, "y": 200, "w": 420, "h": 620 })));
        b.stands(rect(100, 200, 420, 620));
        b.arrange();
        b.until("the messages to look at", |b| b.painted() > 200);
        // By the bar.
        b.mouse(WM_LBUTTONDOWN, [130, 230]);
        b.mouse(WM_MOUSEMOVE, [180, 260]);
        assert_eq!(b.rect(), rect(150, 230, 420, 620));
        b.mouse(WM_MOUSEMOVE, [-20, 260]);
        b.mouse(WM_LBUTTONUP, [-20, 270]);
        assert_eq!(b.rect(), rect(-50, 240, 420, 620));
        b.keeps(json!({ "x": -50, "y": 240, "w": 420, "h": 620, "dpi": 96 }));
        // By the upper left corner: the lower right one stands still.
        b.mouse(WM_LBUTTONDOWN, [-49, 241]);
        b.mouse(WM_MOUSEMOVE, [31, 141]);
        b.stands(rect(30, 140, 340, 720));
        b.mouse(WM_LBUTTONUP, [11, 121]);
        b.stands(rect(10, 120, 360, 740));
        b.keeps(json!({ "x": 10, "y": 120, "w": 360, "h": 740, "dpi": 96 }));
        // Escape puts it back while it is held, and ends arranging otherwise.
        b.mouse(WM_LBUTTONDOWN, [200, 500]);
        b.mouse(WM_MOUSEMOVE, [900, 500]);
        assert_eq!(b.rect().x, 710);
        b.post(WM_KEYDOWN, usize::from(ESCAPE), 0);
        b.stands(rect(10, 120, 360, 740));
        assert!(b.handle().is_arranged());
        b.post(WM_KEYDOWN, usize::from(ESCAPE), 0);
        assert_eq!(b.told.recv_timeout(LONG), Ok(Told::Arranged));
        assert!(!b.handle().is_arranged());
        assert_eq!(b.style() & WS_EX_TRANSPARENT, WS_EX_TRANSPARENT);
        b.until("no messages of our own", |b| b.painted() == 0 && !b.is_visible());
        assert_eq!(b.saved().unwrap()["x"], 10);
    });
}

#[test]
fn the_buttons_and_the_wheel_do_what_they_say() {
    unseen("the_buttons_and_the_wheel_do_what_they_say", || {
        let b = Bench::new(&[ONE], Some(json!({ "x": 100, "y": 200, "w": 420, "h": 620 })));
        b.stands(rect(100, 200, 420, 620));
        b.arrange();
        let wheel = |by: i16| b.post(WM_MOUSEWHEEL, usize::from(by as u16) << 16, 0);
        wheel(120);
        assert_eq!(b.told.recv_timeout(LONG), Ok(Told::Zoom(105)));
        // A touchpad turns it in small steps.
        for _ in 0..4 {
            wheel(-60);
        }
        assert_eq!(b.told.recv_timeout(LONG), Ok(Told::Zoom(100)));
        assert_eq!(b.told.recv_timeout(LONG), Ok(Told::Zoom(95)));
        let click = |at| {
            b.mouse(WM_LBUTTONDOWN, at);
            b.mouse(WM_LBUTTONUP, at);
        };
        let (smaller, larger) = (b.button(Spot::Smaller, 96), b.button(Spot::Larger, 96));
        click(larger);
        assert_eq!(b.told.recv_timeout(LONG), Ok(Told::Zoom(100)));
        click(larger);
        assert_eq!(b.told.recv_timeout(LONG), Ok(Told::Zoom(110)));
        click(smaller);
        assert_eq!(b.told.recv_timeout(LONG), Ok(Told::Zoom(100)));
        // Not smaller than the smallest.
        b.handle().order(Order::Zoom(50));
        click(smaller);
        wheel(-120);
        // Let go somewhere else, a button does nothing.
        b.mouse(WM_LBUTTONDOWN, larger);
        b.mouse(WM_LBUTTONUP, [310, 500]);
        b.settle();
        assert!(b.told.try_recv().is_err());
        assert_eq!(b.rect(), rect(100, 200, 420, 620));
        click(b.button(Spot::Done, 96));
        assert_eq!(b.told.recv_timeout(LONG), Ok(Told::Arranged));
        assert!(!b.handle().is_arranged());
    });
}

#[test]
fn it_closes_at_once_even_while_it_is_dragged() {
    unseen("it_closes_at_once_even_while_it_is_dragged", || {
        let mut b = Bench::new(&[ONE], Some(json!({ "x": 100, "y": 200, "w": 420, "h": 620 })));
        b.stands(rect(100, 200, 420, 620));
        b.arrange();
        for n in 0..50 {
            b.hub.push(message(&n.to_string(), "so much is written here that something always moves"));
        }
        b.mouse(WM_LBUTTONDOWN, [519, 819]);
        b.mouse(WM_MOUSEMOVE, [700, 900]);
        let (window, begun) = (b.window() as isize, Instant::now());
        b.handle = None;
        // On a busy computer the messages take a while; but nobody has given up waiting.
        assert!(begun.elapsed() < CLOSING, "{:?}", begun.elapsed());
        assert_eq!(unsafe { IsWindow(window as HWND) }, 0);
        assert!(b.told.try_recv().is_err(), "it was asked to");
    });
}

#[test]
fn whoever_is_content_with_its_place_is_not_asked_again() {
    unseen("whoever_is_content_with_its_place_is_not_asked_again", || {
        let b = Bench::new(&[ONE], None);
        b.arrange();
        b.post(WM_KEYDOWN, usize::from(ENTER), 0);
        assert_eq!(b.told.recv_timeout(LONG), Ok(Told::Arranged));
        b.keeps(json!({ "x": 1460, "y": 153, "w": 420, "h": 620, "dpi": 96 }));
        // While that screen is gone, the window stands elsewhere, but its place is kept.
        *b.screens.lock() = vec![screen(-1280, 0, 1280, 720, 96)];
        b.post(WM_DISPLAYCHANGE, 0, 0);
        b.until("on the other screen", |b| b.rect().right() <= 0);
        b.arrange();
        b.handle().order(Order::Arrange(false));
        b.until("arranged", |b| b.style() & WS_EX_TRANSPARENT != 0);
        b.until("nothing to be seen", |b| !b.is_visible());
        assert_eq!(b.saved().unwrap()["x"], 1460);
    });
}

#[test]
fn it_says_so_when_it_closes_by_itself() {
    unseen("it_says_so_when_it_closes_by_itself", || {
        let b = Bench::new(&[ONE], None);
        b.post(WM_CLOSE, 0, 0);
        assert_eq!(b.told.recv_timeout(LONG), Ok(Told::Closed));
        b.until("closed", |b| !b.handle().is_open());
        assert!(!b.handle().is_arranged());
        // Whatever is asked of it now has no effect.
        b.handle().order(Order::Arrange(true));
        assert!(!b.handle().is_arranged());
    });
}

#[test]
fn it_follows_the_screens() {
    unseen("it_follows_the_screens", || {
        let left = screen(-2560, -200, 2560, 1440, 144);
        let place = json!({ "x": -900, "y": -100, "w": 630, "h": 930, "dpi": 144 });
        let b = Bench::new(&[ONE, left], Some(place.clone()));
        b.hub.push(message("1", "hello there"));
        b.stands(rect(-900, -100, 630, 930));
        b.until("a message", Bench::is_visible);
        let change = |screens: &[Monitor]| {
            *b.screens.lock() = screens.to_vec();
            b.post(WM_DISPLAYCHANGE, 0, 0);
        };
        // Unplugged: on the screen that is left, as large as things are there.
        change(&[ONE]);
        b.stands(rect(0, 0, 420, 620));
        // A game has made it smaller.
        change(&[screen(0, 0, 1280, 720, 96)]);
        b.until("inside", |b| b.rect().x >= 0 && b.rect().bottom() <= 720 && b.rect().right() <= 1280);
        // Asleep.
        change(&[]);
        b.settle();
        // And back where it was.
        change(&[ONE, left]);
        b.stands(rect(-900, -100, 630, 930));
        assert_eq!(b.saved(), Some(place), "its owner has not touched it");
        // Nobody else moves it.
        unsafe { SetWindowPos(b.window(), null_mut(), 5, 5, 500, 500, SWP_NOZORDER | SWP_NOACTIVATE) };
        b.settle();
        assert_eq!(b.rect(), rect(-900, -100, 630, 930));
    });
}

#[test]
fn it_stays_as_large_as_it_looks_on_a_screen_of_another_resolution() {
    unseen("it_stays_as_large_as_it_looks_on_a_screen_of_another_resolution", || {
        let right = screen(1920, 0, 2880, 1620, 144);
        let b = Bench::new(&[ONE, right], Some(json!({ "x": 1400, "y": 100, "w": 420, "h": 620, "dpi": 96 })));
        b.stands(rect(1400, 100, 420, 620));
        b.arrange();
        // Held in the middle.
        b.mouse(WM_LBUTTONDOWN, [1610, 410]);
        b.mouse(WM_MOUSEMOVE, [1900, 410]);
        assert_eq!(b.rect(), rect(1690, 100, 420, 620));
        b.mouse(WM_MOUSEMOVE, [2400, 510]);
        b.stands(rect(2085, 45, 630, 930));
        b.mouse(WM_LBUTTONUP, [2400, 510]);
        b.keeps(json!({ "x": 2085, "y": 45, "w": 630, "h": 930, "dpi": 144 }));
        // And back.
        b.mouse(WM_LBUTTONDOWN, [2400, 510]);
        b.mouse(WM_MOUSEMOVE, [1610, 410]);
        b.stands(rect(1400, 100, 420, 620));
        b.mouse(WM_LBUTTONUP, [1610, 410]);
        b.until("the first screen in the file", |b| b.saved().is_some_and(|s| s["dpi"] == 96));
    });
}

#[test]
fn another_style_takes_the_place_of_the_one_before() {
    unseen("another_style_takes_the_place_of_the_one_before", || {
        let b = Bench::new(&[ONE], None);
        b.hub.push(message("1", "hello there"));
        b.until("a message", |b| b.painted() > 200);
        let before = b.painted();
        let letters = json!({ "face": { "size": 8 } });
        let small = json!({ "card": { "text": letters, "name": letters }, "motion": { "arrive": { "ms": 0 } } });
        b.hub.set_view("small", json!({ "design": small }));
        b.handle().order(Order::View(Some("small".into())));
        b.until("another picture", |b| b.painted() != before && b.painted() > 50);
        let small = b.painted();
        b.handle().order(Order::Zoom(300));
        b.until("larger letters", |b| b.painted() > small * 3 / 2 && b.is_visible());
    });
}

#[test]
fn what_is_chosen_shows_before_the_first_message() {
    unseen("what_is_chosen_shows_before_the_first_message", || {
        let b = Bench::new(&[ONE], None);
        b.until("the outline", Bench::is_visible);
        assert_eq!(b.painted(), 0, "nobody has written anything");
        for zoom in [110, 130, 150] {
            b.handle().order(Order::Zoom(zoom));
        }
        b.until("a sample", |b| b.painted() > 200);
        let large = b.painted();
        // Another style has it too.
        let letters = json!({ "face": { "size": 8 } });
        let small = json!({ "card": { "text": letters, "name": letters }, "motion": { "arrive": { "ms": 0 } } });
        b.hub.set_view("small", json!({ "design": small }));
        b.handle().order(Order::View(Some("small".into())));
        b.until("small letters", |b| (50..large * 2 / 3).contains(&b.painted()));
        // The same again is no choice, and it does not stay for ever.
        b.handle().order(Order::Zoom(150));
        b.until("nothing any more", |b| !b.is_visible() && b.painted() == 0);
        b.handle().order(Order::Zoom(150));
        b.settle();
        assert!(!b.is_visible());
        // What somebody has written is there before the samples and after them.
        b.hub.push(message("1", "hello there"));
        b.until("a message", |b| b.painted() > 50 && b.is_visible());
    });
}

#[test]
fn whoever_begins_to_arrange_it_keeps_the_samples() {
    unseen("whoever_begins_to_arrange_it_keeps_the_samples", || {
        let b = Bench::new(&[ONE], None);
        b.handle().order(Order::Zoom(150));
        b.until("a sample", |b| b.painted() > 200);
        b.arrange();
        std::thread::sleep(Duration::from_millis(u64::from(TRIED.1) + 700));
        assert!(b.painted() > 200);
        b.handle().order(Order::Arrange(false));
        b.until("nothing any more", |b| b.painted() == 0);
    });
}

#[derive(Clone, Copy, Debug, Default)]
struct Seen {
    pictures: u32,
    /// Of these only parts were painted.
    in_parts: u32,
    /// How far a pixel was from the right one.
    far: u8,
}

/// Paints every picture twice: as the window does it, and from nothing.
struct Twice {
    painter: Painter,
    whole: Soft,
    seen: Arc<Mutex<Seen>>,
}

impl Screen for Twice {
    fn show(&mut self, frame: &mut Frame) -> bool {
        let whole = self.whole.draw(frame).clone();
        let in_parts = self.painter.last.compare(frame).is_some();
        self.painter.paint(frame);
        let canvas = self.painter.shared.canvas.lock();
        assert_eq!(canvas.picture().size, whole.size);
        let far = canvas.picture().pixels.iter().zip(&whole.pixels).map(|(a, b)| a.abs_diff(*b)).max();
        let mut seen = self.seen.lock();
        let Seen { pictures, in_parts: parts, far: before } = *seen;
        *seen = Seen {
            pictures: pictures + 1,
            in_parts: parts + u32::from(in_parts),
            far: before.max(far.unwrap_or_default()),
        };
        std::thread::sleep(Duration::from_millis(10));
        true
    }

    fn load(&mut self, loads: &mut Vec<Load>) -> bool {
        self.whole.load(loads);
        self.painter.load(loads)
    }

    fn restart(&mut self) {
        self.whole = Soft::new();
        self.painter.restart();
    }
}

#[test]
fn painted_in_parts_it_looks_the_same() {
    let hub = Hub::new(rt().handle().clone(), Arc::new(SystemClock));
    let quick = json!({ "ms": 150 });
    hub.set_view("moves", json!({ "design": { "motion": { "arrive": quick, "leave": quick, "shift": 150 } } }));
    let world = World::new(hub.clone(), rt().handle().clone(), Arc::new(Moving), || 0, Vec::new);
    let seen = Arc::new(Mutex::new(Seen::default()));
    let twice = Twice { painter: Painter::new(Arc::default()), whole: Soft::new(), seen: seen.clone() };
    let setup = Setup { view: Some("moves".into()), size: [360, 420], ..Setup::default() };
    let show = Show::open(&world, setup, Box::new(twice));
    show.want(None);
    for n in 0..6 {
        let mut message = message(&n.to_string(), "with one that moves");
        if n % 2 == 1 {
            message.parts.push(streamchat_core::model::Part::emote("e", format!("https://example.org/{n}.gif")));
        }
        hub.push(message);
        std::thread::sleep(Duration::from_millis(150));
    }
    let end = Instant::now() + LONG;
    while seen.lock().in_parts < 30 && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(show);
    let seen = *seen.lock();
    assert!(seen.in_parts >= 30 && seen.pictures > seen.in_parts, "{seen:?}");
    assert!(seen.far <= 1, "{seen:?}");
}

#[test]
#[ignore = "writes pictures to look at into the folder OUT"]
fn pictures_with_a_chat() {
    unseen("pictures_with_a_chat", || {
        use streamchat_core::i18n;
        i18n::set_lang(i18n::Lang::Ru);
        for (dpi, style) in [(96, "plates"), (144, "plates"), (144, "bare")] {
            let b = Bench::new(&[screen(0, 0, 1920, 1080, dpi)], None);
            b.hub.set_view("still", json!({ "design": streamchat_stage::presets::find(style).unwrap().design() }));
            for (n, (name, color, text)) in [
                ("Kaktoos_", "#ff7a45", "привет чат! успел к боссу?"),
                ("Va0ne", "#a970ff", "он уже второй раз падает на второй фазе, держись левее"),
                ("Ярослав", "#53d18b", "W всё ещё заедает :)"),
                ("Ice_Finger", "#4aa8ff", "зато музыка огонь"),
            ]
            .into_iter()
            .enumerate()
            {
                let mut message = message(&n.to_string(), text);
                (message.user.name, message.user.color) = (name.into(), color.into());
                b.hub.push(message);
            }
            b.until("the messages", |b| b.painted() > 2000 && b.is_visible());
            std::thread::sleep(Duration::from_secs(2));
            b.arrange();
            let chat = b.handle().shared.canvas.lock().picture().clone();
            let mut panel = Panel::default();
            let tools = Some(Tools { zoom: 100, ..Tools::default() });
            let fonts = std::sync::Mutex::new(streamchat_text::Fonts::new());
            panel.paint(Look { size: chat.size, dpi, tools }, &fonts);
            let [w, h] = chat.size;
            for (what, pictures) in [("", vec![&chat]), ("-arranged", vec![panel.behind(), &chat, panel.front()])] {
                let mut pixels = vec![0; w as usize * h as usize * 4];
                put(&pictures, chat.size, [0, 0, w, h], &mut pixels);
                crate::testing::save(&format!("window-{style}-{}{what}", dpi * 100 / 96), chat.size, &pixels);
            }
        }
    });
}
