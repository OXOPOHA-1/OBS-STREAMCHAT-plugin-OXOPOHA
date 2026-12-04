//! Stream Chat on top of the screen.
//!
//! A streamer with one monitor cannot keep the dock next to the game. This small program shows
//! the plugin's own chat page (the one an OBS source shows, drawn by the same code and style) in
//! a window that is transparent, stays above other windows and lets every click through to what
//! is under it, so it is never in the way of the game.
//!
//! It has no chat of its own: the page comes from the plugin's engine inside OBS, and the plugin
//! starts and stops this program (Settings → Chat on stream → Chat on top of the screen).
//!
//! ```text
//! stream-chat-overlay --url http://127.0.0.1:<port>/overlay.html?desk=1
//!                     [--state <file>]   where the window's place and size are remembered
//!                     [--data <folder>]  the web view's own files (cache); default: next to --state
//!                     [--parent <pid>]   leave when that process ends (OBS)
//! ```
//!
//! The page talks to this program with short messages (`window.ipc.postMessage`):
//! `edit:1` / `edit:0` (arrange the window or let clicks through again), `drag`,
//! `resize:<n|s|e|w|ne|nw|se|sw>`, `close`.
//!
//! Exclusive full-screen games draw over every window, this one too; windowed and borderless
//! modes work.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};

use tao::dpi::{PhysicalPosition, PhysicalSize};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::{ResizeDirection, Window, WindowBuilder};
use wry::{WebContext, WebViewBuilder};

const MIN_WIDTH: u32 = 220;
const MIN_HEIGHT: u32 = 160;
const DEFAULT_WIDTH: u32 = 420;
const DEFAULT_HEIGHT: u32 = 620;

enum Signal {
    /// A message from the page.
    Page(String),
    /// The process that started this one has ended.
    ParentGone,
}

#[derive(Default)]
struct Args {
    url: String,
    state: Option<PathBuf>,
    data: Option<PathBuf>,
    parent: Option<u32>,
}

fn parse_args() -> Result<Args, String> {
    let mut out = Args::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--url" => out.url = value()?,
            "--state" => out.state = Some(PathBuf::from(value()?)),
            "--data" => out.data = Some(PathBuf::from(value()?)),
            "--parent" => out.parent = value()?.parse().ok(),
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    // Only the engine on this computer: this window must never become a browser for the web.
    let local = ["http://127.0.0.1:", "http://localhost:"].iter().any(|p| out.url.starts_with(p));
    if !local {
        return Err(
            "--url must be an address of the Stream Chat engine on this computer (http://127.0.0.1:<port>/…)".into()
        );
    }
    Ok(out)
}

/// The window's remembered place: `{ "x", "y", "w", "h" }` in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Place {
    x: i32,
    y: i32,
    w: u32,
    h: u32,
}

fn read_place(file: &Path) -> Option<Place> {
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()?;
    let n = |k: &str| v.get(k).and_then(serde_json::Value::as_i64);
    let (w, h) = (u32::try_from(n("w")?).ok()?, u32::try_from(n("h")?).ok()?);
    Some(Place {
        x: i32::try_from(n("x")?).ok()?,
        y: i32::try_from(n("y")?).ok()?,
        w: w.clamp(MIN_WIDTH, 8192),
        h: h.clamp(MIN_HEIGHT, 8192),
    })
}

fn write_place(file: &Path, p: Place) {
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let text = serde_json::json!({ "x": p.x, "y": p.y, "w": p.w, "h": p.h }).to_string();
    let _ = std::fs::write(file, text);
}

fn place_of(window: &Window) -> Option<Place> {
    let pos = window.outer_position().ok()?;
    let size = window.inner_size();
    Some(Place { x: pos.x, y: pos.y, w: size.width, h: size.height })
}

/// A remembered place is used only while it is still on some screen (a monitor may be gone).
fn on_a_screen(window: &Window, p: Place) -> bool {
    window.available_monitors().any(|m| {
        let (mp, ms) = (m.position(), m.size());
        let (right, bottom) = (mp.x + ms.width as i32, mp.y + ms.height as i32);
        // at least a corner of 80 px must be reachable
        p.x + 80 < right && p.x + p.w as i32 > mp.x + 80 && p.y + 40 < bottom && p.y + 40 > mp.y
    })
}

fn direction(name: &str) -> Option<ResizeDirection> {
    Some(match name {
        "n" => ResizeDirection::North,
        "s" => ResizeDirection::South,
        "e" => ResizeDirection::East,
        "w" => ResizeDirection::West,
        "ne" => ResizeDirection::NorthEast,
        "nw" => ResizeDirection::NorthWest,
        "se" => ResizeDirection::SouthEast,
        "sw" => ResizeDirection::SouthWest,
        _ => return None,
    })
}

#[cfg(windows)]
mod parent {
    use std::ffi::c_void;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn WaitForSingleObject(handle: *mut c_void, ms: u32) -> u32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const INFINITE: u32 = 0xFFFF_FFFF;

    /// Blocks until the process ends. Returns at once if it cannot be opened (already gone).
    pub fn wait_for_end(pid: u32) {
        // SAFETY: plain system calls; the handle is checked and closed here.
        unsafe {
            let handle = OpenProcess(SYNCHRONIZE, 0, pid);
            if handle.is_null() {
                return;
            }
            WaitForSingleObject(handle, INFINITE);
            CloseHandle(handle);
        }
    }
}

#[cfg(not(windows))]
mod parent {
    pub fn wait_for_end(_pid: u32) {
        // Not built for other systems yet: never leaves on its own.
        std::thread::park();
    }
}

fn main() {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("stream-chat-overlay: {e}");
            std::process::exit(2);
        }
    };
    if let Err(e) = run(args) {
        eprintln!("stream-chat-overlay: {e}");
        std::process::exit(1);
    }
}

fn run(args: Args) -> Result<(), Box<dyn std::error::Error>> {
    let event_loop = EventLoopBuilder::<Signal>::with_user_event().build();

    let mut builder = WindowBuilder::new()
        .with_title("Stream Chat")
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top(true)
        .with_focused(false)
        .with_visible(false)
        .with_min_inner_size(PhysicalSize::new(MIN_WIDTH, MIN_HEIGHT))
        .with_inner_size(PhysicalSize::new(DEFAULT_WIDTH, DEFAULT_HEIGHT));
    #[cfg(windows)]
    {
        use tao::platform::windows::WindowBuilderExtWindows;
        // No button on the taskbar (the plugin starts and stops it) and no shadow around a window
        // that is meant to be invisible.
        builder = builder.with_skip_taskbar(true).with_undecorated_shadow(false);
    }
    let window = builder.build(&event_loop)?;

    // Where it was last time; the first time, the right side of the main screen.
    let remembered = args.state.as_deref().and_then(read_place).filter(|p| on_a_screen(&window, *p));
    let place = remembered.or_else(|| {
        let m = window.primary_monitor().or_else(|| window.current_monitor())?;
        let (mp, ms) = (m.position(), m.size());
        let w = DEFAULT_WIDTH.min(ms.width);
        let h = DEFAULT_HEIGHT.min(ms.height);
        Some(Place { x: mp.x + ms.width as i32 - w as i32 - 40, y: mp.y + (ms.height as i32 - h as i32) / 3, w, h })
    });
    if let Some(p) = place {
        window.set_inner_size(PhysicalSize::new(p.w, p.h));
        window.set_outer_position(PhysicalPosition::new(p.x, p.y));
    }

    // The web view keeps its files (cache) in a folder of its own, never next to the program:
    // that place may be read-only (Program Files).
    let data =
        args.data.clone().or_else(|| args.state.as_ref().and_then(|s| s.parent().map(|d| d.join("overlay-web"))));
    let mut context = WebContext::new(data);
    let proxy = event_loop.create_proxy();
    let webview = WebViewBuilder::new_with_web_context(&mut context)
        .with_transparent(true)
        .with_background_color((0, 0, 0, 0))
        .with_url(&args.url)
        .with_devtools(false)
        .with_hotkeys_zoom(false)
        .with_ipc_handler(move |request| {
            let _ = proxy.send_event(Signal::Page(request.body().clone()));
        })
        .build(&window)?;

    // Clicks go through to what is under the window until the page asks to arrange it.
    let _ = window.set_ignore_cursor_events(true);
    window.set_visible(true);

    if let Some(pid) = args.parent {
        let proxy = event_loop.create_proxy();
        std::thread::spawn(move || {
            parent::wait_for_end(pid);
            let _ = proxy.send_event(Signal::ParentGone);
        });
    }

    let state = args.state.clone();
    let remember = move |window: &Window| {
        if let (Some(file), Some(p)) = (state.as_deref(), place_of(window)) {
            write_place(file, p);
        }
    };
    let mut editing = false;
    event_loop.run(move |event, _, control| {
        let _keep = &webview; // lives as long as the loop
        *control = ControlFlow::Wait;
        match event {
            Event::UserEvent(Signal::ParentGone) => {
                remember(&window);
                *control = ControlFlow::Exit;
            }
            Event::UserEvent(Signal::Page(message)) => match message.as_str() {
                "edit:1" => {
                    editing = true;
                    let _ = window.set_ignore_cursor_events(false);
                    window.set_focus();
                }
                "edit:0" => {
                    editing = false;
                    let _ = window.set_ignore_cursor_events(true);
                    remember(&window);
                }
                "drag" if editing => {
                    let _ = window.drag_window();
                }
                "close" => {
                    remember(&window);
                    *control = ControlFlow::Exit;
                }
                other => {
                    if let Some(dir) = other.strip_prefix("resize:").and_then(direction).filter(|_| editing) {
                        let _ = window.drag_resize_window(dir);
                    }
                }
            },
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                remember(&window);
                *control = ControlFlow::Exit;
            }
            _ => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_is_written_and_read_back() {
        let dir = std::env::temp_dir().join(format!("sc-overlay-test-{}", std::process::id()));
        let file = dir.join("overlay-window.json");
        let p = Place { x: -1200, y: 40, w: 500, h: 700 };
        write_place(&file, p);
        assert_eq!(read_place(&file), Some(p));
        // too small or nonsense values are brought into range or refused
        std::fs::write(&file, r#"{"x":1,"y":2,"w":10,"h":99999}"#).unwrap();
        assert_eq!(read_place(&file), Some(Place { x: 1, y: 2, w: MIN_WIDTH, h: 8192 }));
        std::fs::write(&file, r#"{"x":"a"}"#).unwrap();
        assert_eq!(read_place(&file), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resize_directions() {
        assert!(direction("se").is_some());
        assert!(direction("up").is_none());
    }
}
