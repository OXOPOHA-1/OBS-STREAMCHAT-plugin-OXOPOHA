//! The thread the window belongs to: gives Windows what is new on the pictures, and decides where
//! the window stands and what the mouse does.

use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use streamchat_core::hub::ClientKind;
use streamchat_core::model::Message;
use streamchat_core::{TEXT_ZOOM_MAX, TEXT_ZOOM_MIN};
use streamchat_draw::soft::Soft;
use streamchat_draw::{Frame, Load};
use streamchat_show::{Screen, Setup, Show, World};

use crate::canvas::{Canvas, put};
use crate::pace::pause;
use crate::panel::{Look, Panel, Spot, Tools};
use crate::parts::{Last, limited};
use crate::place::{Edge, Keeper, Monitor, PLAIN, Place, Rect, fit, held, pulled, read, screen_at, settled};
use crate::sys::{self, Event, Pointer, Window};
use crate::{Options, Order, Told};

/// How long closing the window may take before nobody waits for it any more.
const CLOSING: Duration = Duration::from_secs(3);

// What the window has itself reminded of, and after how many milliseconds.
/// The first picture of a chat is wanted once the messages of the last minutes are in it.
const LOOK: (usize, u32) = (1, 120);
/// Some programs put themselves in front of all others a moment after they were started.
const AGAIN: (usize, u32) = (2, 1000);
/// Whoever does not touch the window for so long has forgotten that it catches the mouse.
const FORGOTTEN: (usize, u32) = (3, 180_000);
/// With nothing in the chat the window is not seen at all. For so long it shows where it is.
const OUTLINE: (usize, u32) = (4, 3000);
/// Another style or size, chosen in the settings, shows on sample messages if there are no others.
const TRIED: (usize, u32) = (5, 5000);

/// One step of the wheel, as Windows counts, and how much larger it makes the text, in percent.
const NOTCH: i32 = 120;
const STEP: i32 = 5;

const ENTER: u16 = 13;
const ESCAPE: u16 = 27;

/// What the threads have in common.
#[derive(Default)]
struct Shared {
    /// For [`sys::knock`]; 0: there is no window.
    window: AtomicIsize,
    orders: Mutex<Vec<Order>>,
    canvas: Mutex<Canvas>,
    /// The window knows already that there is a new picture.
    knocked: AtomicBool,
    arranged: AtomicBool,
}

impl Shared {
    fn knock(&self) -> bool {
        sys::knock(self.window.load(Ordering::Acquire))
    }
}

/// What the window finds around it.
struct Around {
    /// Called on the thread of the window before anything else.
    enter: Box<dyn FnOnce() + Send>,
    screens: Box<dyn Fn() -> Vec<Monitor> + Send>,
}

pub struct Handle {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
    /// Hears when the thread has ended.
    ended: Mutex<Receiver<()>>,
}

impl Handle {
    pub fn open(world: &Arc<World>, options: Options) -> io::Result<Handle> {
        let around = Around { enter: Box::new(sys::see_real_pixels), screens: Box::new(sys::screens) };
        Handle::start(world, options, around)
    }

    fn start(world: &Arc<World>, options: Options, around: Around) -> io::Result<Handle> {
        let shared = Arc::new(Shared::default());
        let (ready, opened) = channel();
        let (alive, ended) = channel();
        let (theirs, world) = (shared.clone(), world.clone());
        let thread = std::thread::Builder::new().name("stream-chat-desk".into()).spawn(move || {
            let _alive: Sender<()> = alive;
            run(&theirs, world, options, around, &ready);
        })?;
        match opened.recv() {
            Ok(Ok(())) => Ok(Handle { shared, thread: Some(thread), ended: Mutex::new(ended) }),
            Ok(Err(why)) => Err(why),
            Err(_) => Err(io::Error::other("the thread of the window has failed")),
        }
    }

    pub fn is_open(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }

    pub fn is_arranged(&self) -> bool {
        self.is_open() && self.shared.arranged.load(Ordering::Acquire)
    }

    pub fn order(&self, order: Order) {
        if let Order::Arrange(on) = order {
            // Whoever asks right afterwards hears what will be.
            self.shared.arranged.store(on, Ordering::Release);
        }
        self.shared.orders.lock().push(order);
        self.shared.knock();
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.order(Order::Close);
        let Some(thread) = self.thread.take().filter(|t| t.thread().id() != std::thread::current().id()) else {
            return;
        };
        // It takes a moment. But OBS may be closing, and must be able to whatever happens.
        if self.ended.lock().recv_timeout(CLOSING) == Err(RecvTimeoutError::Timeout) {
            log::error!(target: "desk", "the window does not close");
            return;
        }
        let _ = thread.join();
    }
}

fn run(shared: &Arc<Shared>, world: Arc<World>, options: Options, around: Around, ready: &Sender<io::Result<()>>) {
    (around.enter)();
    let told: Rc<dyn Fn(Told)> = Rc::from(options.told as Box<dyn Fn(Told)>);
    let desk = Setting {
        shared: shared.clone(),
        world,
        told: told.clone(),
        samples: options.samples,
        file: options.place,
        look_around: around.screens,
        view: options.view,
        zoom: options.zoom.clamp(TEXT_ZOOM_MIN, TEXT_ZOOM_MAX),
    };
    let work = AssertUnwindSafe(|| {
        let mut desk = match Desk::new(desk, options.hidden) {
            Ok(desk) => desk,
            Err(why) => {
                let _ = ready.send(Err(why));
                return true;
            }
        };
        let _ = ready.send(Ok(()));
        desk.run()
    });
    let asked = catch_unwind(work).unwrap_or_else(|_| {
        log::error!(target: "desk", "the window has failed and is closed");
        false
    });
    shared.window.store(0, Ordering::Release);
    shared.arranged.store(false, Ordering::Release);
    if !asked {
        let _ = catch_unwind(AssertUnwindSafe(|| told(Told::Closed)));
    }
}

/// Paints the pictures of a show, on its thread.
struct Painter {
    soft: Soft,
    last: Last,
    shared: Arc<Shared>,
    /// When the last pause was over.
    begun: Instant,
}

impl Painter {
    fn new(shared: Arc<Shared>) -> Painter {
        Painter { soft: Soft::new(), last: Last::default(), shared, begun: Instant::now() }
    }

    /// False if it looks like the picture before.
    fn paint(&mut self, frame: &mut Frame) -> bool {
        let new = match self.last.compare(frame) {
            None => {
                let picture = self.soft.draw(frame);
                self.shared.canvas.lock().take(picture)
            }
            Some(parts) if parts.is_empty() => {
                self.soft.load(&frame.loads);
                false
            }
            Some(parts) => {
                let some = limited(frame, &parts);
                let all = std::mem::replace(&mut frame.batches, some);
                let picture = self.soft.draw(frame);
                self.shared.canvas.lock().take_parts(picture, &parts);
                frame.batches = all;
                true
            }
        };
        self.last.keep(frame);
        frame.loads.clear();
        new
    }
}

impl Screen for Painter {
    fn show(&mut self, frame: &mut Frame) -> bool {
        let begun = Instant::now();
        let new = self.paint(frame);
        let work = begun.elapsed();
        if new && !self.shared.knocked.swap(true, Ordering::AcqRel) && !self.shared.knock() {
            self.shared.knocked.store(false, Ordering::Release);
        }
        std::thread::sleep(pause(sys::beat(), self.begun.elapsed(), work));
        self.begun = Instant::now();
        true
    }

    fn load(&mut self, loads: &mut Vec<Load>) -> bool {
        self.soft.load(loads);
        self.last.touch(loads);
        loads.clear();
        true
    }

    fn restart(&mut self) {
        (self.soft, self.last) = (Soft::new(), Last::default());
    }
}

/// What does not depend on the window.
struct Setting {
    shared: Arc<Shared>,
    world: Arc<World>,
    told: Rc<dyn Fn(Told)>,
    samples: Box<dyn Fn() -> Vec<Message> + Send>,
    file: PathBuf,
    look_around: Box<dyn Fn() -> Vec<Monitor> + Send>,
    view: Option<String>,
    zoom: u32,
}

struct Desk {
    set: Setting,
    window: Window,
    show: Option<Show>,
    panel: Panel,
    keeper: Keeper,
    screens: Vec<Monitor>,
    /// Where its owner has put it; on the screens there are now it may stand elsewhere.
    wanted: Option<Place>,
    /// Where it is to be. If it is to have another size, it waits for a picture that large.
    goal: Place,
    /// Where it is.
    place: Place,
    /// Which edges were pulled last: the others stand still.
    pulled: Edge,
    visible: bool,
    /// There is nothing to be seen in the chat.
    blank: bool,
    /// Its owner is to see where it is, even so.
    outlined: bool,
    /// Sample messages show for a moment what was chosen in the settings.
    tried: bool,
    /// All of it has to be given to Windows again.
    stale: bool,
    /// Windows did not take the last picture.
    failed: bool,
    arranging: Option<Arranging>,
}

/// While the window can be dragged and resized.
#[derive(Default)]
struct Arranging {
    /// What the pointer is on.
    hot: Option<Spot>,
    held: Option<Held>,
    /// Windows will say when the pointer leaves.
    watched: bool,
    /// What the wheel was turned beyond the last whole step.
    wheel: i32,
    /// The window that had the keyboard before.
    before: Option<isize>,
}

/// What the pressed mouse button holds.
#[derive(Clone, Copy, Debug)]
enum Held {
    Button(Spot),
    /// The window, at this part of it (0 to 1, across and down).
    Body {
        part: [f32; 2],
        pointer: [i32; 2],
        from: Place,
    },
    Edge {
        edge: Edge,
        begun: [i32; 2],
        from: Place,
    },
}

fn size(place: &Place) -> [u32; 2] {
    [place.rect.w, place.rect.h].map(|v| v.max(0) as u32)
}

impl Desk {
    fn new(set: Setting, hidden: bool) -> io::Result<Desk> {
        let screens = (set.look_around)();
        let wanted = read(&set.file, &screens);
        // Without any screen, as while they sleep, any place is right for now.
        let nowhere = Place { rect: Rect { x: 0, y: 0, w: 420, h: 620 }, dpi: PLAIN };
        let place = fit(wanted, &screens).or(wanted).unwrap_or(nowhere);
        let window = Window::new(place.rect)?;
        window.hide_from_recordings(hidden);
        set.shared.window.store(window.name(), Ordering::Release);
        let keeper = Keeper::new(set.file.clone());
        let mut desk = Desk {
            set,
            window,
            show: None,
            panel: Panel::default(),
            keeper,
            screens,
            wanted,
            goal: place,
            place,
            pulled: Edge { x: 1, y: 1 },
            visible: false,
            blank: true,
            outlined: false,
            tried: false,
            stale: false,
            failed: false,
            arranging: None,
        };
        desk.open_show();
        desk.outline();
        Ok(desk)
    }

    /// Until somebody asks to close the window, or, false, until it closes by itself.
    fn run(&mut self) -> bool {
        while let Some(event) = self.window.next() {
            match event {
                Event::Knock => {
                    self.set.shared.knocked.store(false, Ordering::Release);
                    if !self.obey() {
                        return true;
                    }
                }
                Event::Close => return false,
                event => self.hear(event),
            }
            if !self.window.is_busy() {
                self.paint();
            }
        }
        false
    }

    /// False: the window is to close.
    fn obey(&mut self) -> bool {
        let orders = std::mem::take(&mut *self.set.shared.orders.lock());
        for order in orders {
            match order {
                Order::Close => return false,
                Order::Arrange(on) => self.arrange(on),
                Order::Zoom(zoom) if zoom != self.set.zoom => {
                    self.set_zoom(zoom);
                    self.try_out();
                }
                Order::View(view) if view != self.set.view => {
                    self.set.view = view;
                    self.open_show();
                    self.try_out();
                }
                Order::Zoom(_) | Order::View(_) => {}
                Order::Hidden(hidden) => {
                    self.window.hide_from_recordings(hidden);
                }
            }
        }
        true
    }

    /// The last picture of the chat before stays until there is one of the new one.
    fn open_show(&mut self) {
        self.show = None;
        let setup = Setup {
            view: self.set.view.clone(),
            kind: ClientKind::Overlay,
            size: size(&self.goal),
            scale: self.goal.dpi as f32 / PLAIN as f32,
            zoom: Some(self.set.zoom as f32 / 100.0),
            ..Setup::default()
        };
        let painter = Painter::new(self.set.shared.clone());
        self.show = Some(Show::open(&self.set.world, setup, Box::new(painter)));
        if self.arranging.is_some() || self.tried {
            self.fill((self.set.samples)());
        }
        self.window.remind(LOOK.0, LOOK.1);
    }

    /// What is in the chat as long as nobody has written anything.
    fn fill(&self, samples: Vec<Message>) {
        if let Some(show) = &self.show {
            show.tell(move |stage, now| stage.set_samples(samples, now));
        }
    }

    /// Whoever chooses something in the settings sees what it does, also before the first message.
    fn try_out(&mut self) {
        if self.arranging.is_some() {
            return;
        }
        // Somebody who pulls a slider comes by many times.
        if !std::mem::replace(&mut self.tried, true) {
            self.fill((self.set.samples)());
        }
        self.window.remind(TRIED.0, TRIED.1);
    }

    fn set_zoom(&mut self, zoom: u32) {
        self.set.zoom = zoom.clamp(TEXT_ZOOM_MIN, TEXT_ZOOM_MAX);
        if let Some(show) = &self.show {
            show.set_zoom(Some(self.set.zoom as f32 / 100.0));
        }
    }

    /// Somebody has changed it here.
    fn change_zoom(&mut self, zoom: i32) {
        let before = self.set.zoom;
        self.set_zoom(zoom.max(0) as u32);
        if self.set.zoom != before {
            (self.set.told)(Told::Zoom(self.set.zoom));
        }
    }

    fn hear(&mut self, event: Event) {
        match event {
            Event::Moved(at) => self.point(at),
            Event::Down(at) => self.take(at),
            Event::Up(at) => self.let_go(at),
            Event::Lost => self.drop_it(),
            Event::Left => {
                if let Some(a) = &mut self.arranging {
                    a.watched = false;
                    if a.held.is_none() {
                        a.hot = None;
                    }
                }
            }
            Event::Wheel(by) => self.turn(by),
            Event::Key(ENTER) => self.finish(),
            Event::Key(ESCAPE) => {
                if !self.put_back() {
                    self.finish();
                }
            }
            Event::Key(_) => {}
            Event::Screens => self.look_around(),
            Event::Awake => {
                self.look_around();
                self.window.raise();
            }
            Event::Front if self.visible => {
                self.window.raise();
                self.window.remind(AGAIN.0, AGAIN.1);
            }
            Event::Front => {}
            Event::Timer(number) => {
                self.window.forget(number);
                match number {
                    n if n == LOOK.0 => {
                        if let Some(show) = &self.show {
                            show.want(None);
                        }
                    }
                    n if n == AGAIN.0 => self.window.raise(),
                    n if n == FORGOTTEN.0 => self.finish(),
                    n if n == OUTLINE.0 => self.outlined = false,
                    n if n == TRIED.0 && std::mem::take(&mut self.tried) => self.fill(Vec::new()),
                    _ => {}
                }
            }
            Event::Knock | Event::Close => {}
        }
    }

    // ---- where it stands

    /// There may be other screens now.
    fn look_around(&mut self) {
        let screens = (self.set.look_around)();
        if screens != self.screens {
            self.screens = screens;
            // What the mouse held may be on a screen that is gone.
            if self.arranging.as_mut().is_some_and(|a| a.held.take().is_some()) {
                self.window.release();
            }
            if let Some(place) = fit(self.wanted, &self.screens) {
                self.go(place);
            }
            self.window.raise();
        }
        self.stale = true;
    }

    /// At once if the window keeps its size, otherwise as soon as there is a picture that large.
    fn go(&mut self, goal: Place) {
        let before = std::mem::replace(&mut self.goal, goal);
        if let Some(show) = &self.show {
            if goal.dpi != before.dpi {
                show.set_scale(goal.dpi as f32 / PLAIN as f32);
            }
            if size(&goal) != size(&before) {
                show.set_size(size(&goal));
            }
        }
        // With the size it still has it goes along with the pointer.
        let ready = size(&goal) == size(&self.place);
        let next = if ready { goal } else { Place { dpi: self.place.dpi, ..self.stand(size(&self.place)) } };
        if next.rect != self.place.rect {
            self.window.move_to([next.rect.x, next.rect.y]);
        }
        self.stale |= next.dpi != self.place.dpi;
        self.place = next;
    }

    /// Where a window of this size stands on its way to the goal.
    fn stand(&self, size: [u32; 2]) -> Place {
        let [w, h] = size.map(|v| v as i32);
        let goal = self.goal.rect;
        let rect = match self.arranging.as_ref().and_then(|a| a.held) {
            Some(Held::Body { part, pointer, .. }) => held(part, pointer, [w, h]),
            _ => {
                let x = if self.pulled.x < 0 { goal.right() - w } else { goal.x };
                let y = if self.pulled.y < 0 { goal.bottom() - h } else { goal.y };
                Rect { x, y, w, h }
            }
        };
        Place { rect, dpi: self.goal.dpi }
    }

    /// Its owner has put it here.
    fn remember(&mut self) {
        self.go(settled(self.goal, &self.screens));
        if self.wanted == Some(self.goal) {
            return;
        }
        self.wanted = Some(self.goal);
        self.keeper.keep(self.goal);
    }

    /// Shows for a moment where the window is, if there is nothing else to be seen of it.
    fn outline(&mut self) {
        self.outlined = true;
        self.window.remind(OUTLINE.0, OUTLINE.1);
    }

    // ---- the mouse

    fn arrange(&mut self, on: bool) {
        self.set.shared.arranged.store(on, Ordering::Release);
        if on == self.arranging.is_some() {
            return;
        }
        self.stale = true;
        if on {
            self.window.take_pointer();
            let before = self.window.take_keyboard();
            self.arranging = Some(Arranging { before, ..Arranging::default() });
            self.tried = false;
            self.fill((self.set.samples)());
            self.window.raise();
            self.window.remind(FORGOTTEN.0, FORGOTTEN.1);
        } else {
            self.drop_it();
            if self.wanted.is_none() {
                // Right where it was at first.
                self.remember();
            }
            let before = self.arranging.take().and_then(|a| a.before);
            self.window.forget(FORGOTTEN.0);
            self.window.let_pointer_through();
            self.window.give_keyboard_back(before);
            self.fill(Vec::new());
            self.outline();
        }
    }

    /// Somebody has said here that the window stands right.
    fn finish(&mut self) {
        if self.arranging.is_some() {
            self.arrange(false);
            (self.set.told)(Told::Arranged);
        }
    }

    /// What is at this place of the desktop.
    fn spot(&self, at: [i32; 2]) -> Option<Spot> {
        let Rect { x, y, w, h } = self.place.rect;
        let at = [at[0] - x, at[1] - y];
        let inside = at[0] >= 0 && at[1] >= 0 && at[0] < w && at[1] < h;
        (inside && self.arranging.is_some()).then(|| self.panel.spot(at))
    }

    /// The pointer is here now.
    fn point(&mut self, at: [i32; 2]) {
        let spot = self.spot(at);
        let Some(a) = &mut self.arranging else { return };
        self.window.remind(FORGOTTEN.0, FORGOTTEN.1);
        match &mut a.held {
            Some(Held::Body { part, pointer, from }) => {
                *pointer = at;
                // As large as before on the screen the pointer is on, whatever its resolution.
                let dpi = screen_at(at, &self.screens).map_or(self.goal.dpi, |s| s.dpi);
                let k = f64::from(dpi) / f64::from(from.dpi.max(1));
                let size = [from.rect.w, from.rect.h].map(|v| (f64::from(v) * k).round() as i32);
                let goal = Place { rect: held(*part, at, size), dpi };
                self.go(goal);
            }
            Some(Held::Edge { edge, begun, from }) => {
                let by = [at[0].saturating_sub(begun[0]), at[1].saturating_sub(begun[1])];
                let goal = Place { rect: pulled(from.rect, *edge, by, from.dpi), dpi: from.dpi };
                self.go(goal);
            }
            Some(Held::Button(button)) => a.hot = spot.filter(|s| s == button),
            None => {
                a.hot = spot;
                if !std::mem::replace(&mut a.watched, true) {
                    self.window.watch_pointer();
                }
                sys::set_pointer(match spot {
                    Some(Spot::Edge(edge)) => Pointer::Pull(edge),
                    Some(spot @ (Spot::Done | Spot::Smaller | Spot::Larger)) if Panel::works(spot, self.set.zoom) => {
                        Pointer::Hand
                    }
                    _ => Pointer::Move,
                });
            }
        }
    }

    /// The mouse button was pressed.
    fn take(&mut self, at: [i32; 2]) {
        self.point(at);
        let Some(spot) = self.spot(at) else { return };
        let (rect, from) = (self.place.rect, self.goal);
        let Some(a) = &mut self.arranging else { return };
        a.held = Some(match spot {
            Spot::Edge(edge) => {
                self.pulled = edge;
                Held::Edge { edge, begun: at, from }
            }
            Spot::Body => {
                let part = |at: i32, from: i32, long: i32| (at - from) as f32 / long.max(1) as f32;
                let part = [part(at[0], rect.x, rect.w), part(at[1], rect.y, rect.h)];
                Held::Body { part, pointer: at, from }
            }
            button => Held::Button(button),
        });
        self.window.capture();
    }

    /// The mouse button was let go.
    fn let_go(&mut self, at: [i32; 2]) {
        self.point(at);
        let pressed = self.arranging.as_ref().and_then(|a| a.held);
        self.drop_it();
        self.point(at);
        if let Some(Held::Button(button)) = pressed
            && self.spot(at) == Some(button)
        {
            // From ten to ten.
            let zoom = self.set.zoom as i32;
            match button {
                Spot::Done => self.finish(),
                Spot::Smaller => self.change_zoom((zoom - 1) / 10 * 10),
                Spot::Larger => self.change_zoom(zoom / 10 * 10 + 10),
                Spot::Edge(_) | Spot::Body => {}
            }
        }
    }

    /// Whatever the mouse held stays where it is.
    fn drop_it(&mut self) {
        let held = self.arranging.as_mut().and_then(|a| a.held.take());
        if held.is_some() {
            self.window.release();
        }
        if matches!(held, Some(Held::Body { .. } | Held::Edge { .. })) {
            self.remember();
        }
    }

    /// The window goes back to where it was before it was dragged. False: it is not being dragged.
    fn put_back(&mut self) -> bool {
        let held = self.arranging.as_mut().and_then(|a| a.held.take());
        let Some(held) = held else { return false };
        self.window.release();
        if let Held::Body { from, .. } | Held::Edge { from, .. } = held {
            self.go(from);
        }
        true
    }

    fn turn(&mut self, by: i32) {
        let Some(a) = &mut self.arranging else { return };
        a.wheel += by;
        let steps = a.wheel / NOTCH;
        a.wheel -= steps * NOTCH;
        self.window.remind(FORGOTTEN.0, FORGOTTEN.1);
        if steps != 0 {
            self.change_zoom(self.set.zoom as i32 + steps * STEP);
        }
    }

    // ---- what is seen

    /// Gives Windows what is new.
    fn paint(&mut self) {
        let (painted, news, blank) = {
            let mut canvas = self.set.shared.canvas.lock();
            let news = canvas.take_news();
            (canvas.picture().size, news, news.map(|area| canvas.is_blank(area)))
        };
        self.blank = blank.unwrap_or(self.blank);
        let any = painted != [0, 0];
        let tools = self.arranging.as_ref().map(|a| {
            let pressed = matches!(a.held, Some(Held::Button(_)));
            Tools { zoom: self.set.zoom, hot: a.hot, pressed }
        });
        let framed = tools.is_some() || self.outlined && self.blank && any;
        if self.blank && !framed {
            // Any window above a game makes work for Windows, also one with nothing in it.
            self.panel.clear();
            if std::mem::take(&mut self.visible) {
                self.window.hide();
            }
            return;
        }
        let now = if any { painted } else { size(&self.goal) };
        if now != size(&self.place) {
            self.place = self.stand(now);
            self.stale = true;
        }
        self.stale |= if framed {
            self.panel.paint(Look { size: now, dpi: self.place.dpi, tools }, self.set.world.fonts())
        } else {
            self.panel.clear()
        };
        let whole = [0, 0, now[0], now[1]];
        let part = if self.stale || !self.visible { Some(whole) } else { news };
        let Some(part) = part else { return };
        self.stale = true;
        let filled = self.window.sheet(now).map(|sheet| {
            let canvas = self.set.shared.canvas.lock();
            // If a picture of another size has come meanwhile, the window hears of it in a moment.
            let same = canvas.picture().size == painted;
            if same {
                put(&[self.panel.behind(), canvas.picture(), self.panel.front()], now, part, sheet);
            }
            same
        });
        let at = [self.place.rect.x, self.place.rect.y];
        let given = match filled {
            Ok(false) => return,
            Ok(true) => self.window.put(at, Some(part).filter(|p| *p != whole)),
            Err(why) => Err(why),
        };
        if let Err(why) = given {
            if !std::mem::replace(&mut self.failed, true) {
                log::warn!(target: "desk", "the window cannot be painted: {why}");
            }
            return;
        }
        (self.stale, self.failed) = (false, false);
        if !self.visible {
            self.visible = true;
            self.window.show();
        }
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        // Gone at once, then its chat, then the window itself.
        self.set.shared.window.store(0, Ordering::Release);
        self.window.hide();
        self.show = None;
    }
}

#[cfg(test)]
mod tests;
