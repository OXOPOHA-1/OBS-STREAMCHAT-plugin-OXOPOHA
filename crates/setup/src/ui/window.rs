//! Puts [`App`] on the screen: one window without a frame of its own, drawn by the processor.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, GetDC, ReleaseDC, SetDIBitsToDevice,
};
use windows::core::BOOL;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::platform::windows::{CornerPreference, IconExtWindows, WindowAttributesExtWindows};
use winit::window::{Icon, Window, WindowId};

use super::app::{App, Effect, Page, SIZE, Wake};
use super::draw;
use super::raster::Canvas;
use crate::computer::Computer;
use crate::payload::Payload;
use crate::text::Lang;

enum Event {
    /// A thread has something new.
    Wake,
    Accessibility(accesskit_winit::Event),
}

impl From<accesskit_winit::Event> for Event {
    fn from(event: accesskit_winit::Event) -> Self {
        Event::Accessibility(event)
    }
}

/// Shows the window until it is closed. An error means that it could not be shown at all.
pub fn show(
    computer: Arc<Computer>,
    payload: Option<Arc<Payload>>,
    lang: Lang,
    remove: bool,
    folders: Vec<PathBuf>,
) -> Result<(), String> {
    let events = EventLoop::<Event>::with_user_event().build().map_err(|error| error.to_string())?;
    let proxy = events.create_proxy();
    let context = egui::Context::default();
    if !draw::fonts(&context) {
        return Err("Windows has none of its fonts".into());
    }
    draw::style(&context);
    let waker = proxy.clone();
    let wake: Wake = Arc::new(move || {
        let _ = waker.send_event(Event::Wake);
    });
    let app = App::new(computer, payload, lang, remove, folders, wake);
    let mut view = View { app, context, proxy, shown: None, canvas: Canvas::new(), next: None, failed: None };
    events.run_app(&mut view).map_err(|error| error.to_string())?;
    view.failed.map_or(Ok(()), Err)
}

struct View {
    app: App,
    context: egui::Context,
    proxy: EventLoopProxy<Event>,
    shown: Option<Shown>,
    canvas: Canvas,
    /// When the next picture is due although nothing happens (a moving bar).
    next: Option<Instant>,
    failed: Option<String>,
}

struct Shown {
    window: Window,
    input: egui_winit::State,
    handle: HWND,
    title: Lang,
}

impl View {
    fn open(&mut self, events: &ActiveEventLoop) -> Result<(), String> {
        // A test runs the program with a window that Windows draws but shows to nobody.
        let unseen = cfg!(debug_assertions) && std::env::var_os("STREAM_CHAT_SETUP_UNSEEN").is_some();
        let icon = Icon::from_resource(1, None).ok();
        let attributes = Window::default_attributes()
            .with_title(self.app.lang.text().title)
            .with_inner_size(LogicalSize::new(SIZE[0], SIZE[1]))
            .with_resizable(false)
            .with_decorations(false)
            .with_visible(false)
            .with_active(!unseen)
            .with_skip_taskbar(unseen)
            .with_window_icon(icon.clone())
            .with_taskbar_icon(icon)
            .with_undecorated_shadow(true)
            .with_corner_preference(CornerPreference::Round)
            // Folders are not dropped here, and the thread that shows the folder dialog needs COM.
            .with_drag_and_drop(false);
        let window = events.create_window(attributes).map_err(|error| error.to_string())?;
        let RawWindowHandle::Win32(raw) = window.window_handle().map_err(|error| error.to_string())?.as_raw() else {
            return Err("not a window of Windows".into());
        };
        // In the middle of the screen, a little above it.
        if let Some(monitor) = window.current_monitor() {
            let (screen, corner, size) = (monitor.size(), monitor.position(), window.outer_size());
            let left = corner.x + (screen.width as i32 - size.width as i32) / 2;
            let top = corner.y + (screen.height as i32 - size.height as i32) * 2 / 5;
            window.set_outer_position(PhysicalPosition::new(left.max(corner.x), top.max(corner.y)));
        }
        if unseen {
            let yes = BOOL::from(true);
            let cloaked = unsafe {
                DwmSetWindowAttribute(HWND(raw.hwnd.get() as *mut _), DWMWA_CLOAK, (&raw const yes).cast(), 4)
            };
            cloaked.map_err(|error| error.to_string())?;
        }
        let scale = Some(window.scale_factor() as f32);
        let mut input = egui_winit::State::new(self.context.clone(), egui::ViewportId::ROOT, events, scale, None, None);
        input.init_accesskit(events, &window, self.proxy.clone());
        self.app.window = raw.hwnd.get();
        self.shown = Some(Shown { window, input, handle: HWND(raw.hwnd.get() as *mut _), title: self.app.lang });
        self.app.look();
        self.draw(events);
        if let Some(shown) = &self.shown {
            shown.window.set_visible(true);
            if !unseen {
                shown.window.focus_window();
            }
        }
        Ok(())
    }

    fn draw(&mut self, events: &ActiveEventLoop) {
        let Some(shown) = &mut self.shown else { return };
        let input = shown.input.take_egui_input(&shown.window);
        let output = self.context.run_ui(input, |ui| self.app.ui(ui));
        shown.input.handle_platform_output(&shown.window, output.platform_output);
        let size = shown.window.inner_size();
        let shapes = self.context.tessellate(output.shapes, output.pixels_per_point);
        self.canvas.paint(
            [size.width as usize, size.height as usize],
            output.pixels_per_point,
            &shapes,
            output.textures_delta,
        );
        copy(&self.canvas, shown.handle);
        let wait = output.viewport_output.get(&egui::ViewportId::ROOT).map(|viewport| viewport.repaint_delay);
        // A delay without end does not fit into an instant: nothing is due then.
        self.next = wait.and_then(|wait| Instant::now().checked_add(wait));
        if shown.title != self.app.lang {
            shown.title = self.app.lang;
            shown.window.set_title(self.app.lang.text().title);
        }
        for effect in std::mem::take(&mut self.app.effects) {
            match effect {
                Effect::Close => events.exit(),
                Effect::Minimise => shown.window.set_minimized(true),
                Effect::Drag => {
                    let _ = shown.window.drag_window();
                }
            }
        }
    }

    fn redraw(&self) {
        if let Some(shown) = &self.shown {
            shown.window.request_redraw();
        }
    }
}

impl ApplicationHandler<Event> for View {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.shown.is_none()
            && let Err(error) = self.open(events)
        {
            self.failed = Some(error);
            events.exit();
        }
    }

    fn new_events(&mut self, _: &ActiveEventLoop, cause: StartCause) {
        if matches!(cause, StartCause::ResumeTimeReached { .. }) {
            self.next = None;
            self.redraw();
        }
    }

    fn user_event(&mut self, _: &ActiveEventLoop, event: Event) {
        if let (Event::Accessibility(event), Some(shown)) = (event, &mut self.shown) {
            use accesskit_winit::WindowEvent;
            match event.window_event {
                WindowEvent::InitialTreeRequested => self.context.enable_accesskit(),
                WindowEvent::ActionRequested(request) => shown.input.on_accesskit_action_request(request),
                WindowEvent::AccessibilityDeactivated => self.context.disable_accesskit(),
            }
        }
        self.redraw();
    }

    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(shown) = &mut self.shown else { return };
        let response = shown.input.on_window_event(&shown.window, &event);
        match event {
            WindowEvent::RedrawRequested => return self.draw(events),
            // Not in the middle of the work: it is a matter of seconds.
            WindowEvent::CloseRequested if !self.app.working() => return events.exit(),
            // The person may have closed OBS, or installed it.
            WindowEvent::Focused(true) if self.app.page != Page::Looking => self.app.look(),
            _ => {}
        }
        if response.repaint {
            self.redraw();
        }
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        events.set_control_flow(self.next.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }
}

fn copy(canvas: &Canvas, window: HWND) {
    let (width, height) = (canvas.width as u32, canvas.height as u32);
    let about = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            // Negative: the first row is the top one.
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        let screen = GetDC(Some(window));
        let pixels = canvas.pixels.as_ptr() as *const _;
        SetDIBitsToDevice(screen, 0, 0, width, height, 0, 0, 0, height, pixels, &about, DIB_RGB_COLORS);
        ReleaseDC(Some(window), screen);
    }
}
