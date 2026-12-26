//! One place where a chat is seen, and the thread behind it.

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde_json::Value;
use streamchat_core::hub::{self, ClientInfo, ClientKind, Hub};
use streamchat_draw::{Frame, Load};
use streamchat_stage::chat::Now;
use streamchat_stage::design::{Design, Node, old};
use streamchat_stage::{Parts, Stage};
use tokio::task::AbortHandle;

use crate::bring::Bringer;
use crate::inbox::{Inbox, Mail, NAP, Order, Wanted};
use crate::world::World;

/// Whoever draws the pictures of a show. All of this happens on the thread of the show.
pub trait Screen: Send {
    /// A new picture, with all changes of the textures since the last call. Its buffers may be
    /// swapped for others. Returns whether the next one may follow as soon as there is one;
    /// otherwise it waits for [`Show::want`].
    ///
    /// A few come without anybody wanting them, one in a second at most: whoever looks again sees
    /// the last of them first, and it should not be far from the truth.
    fn show(&mut self, frame: &mut Frame) -> bool;

    /// Changes of the textures that come without a picture. False: more than can be kept until
    /// somebody looks again; everything has to be sent once more.
    fn load(&mut self, loads: &mut Vec<Load>) -> bool;

    /// All textures are gone, and their names will be used again.
    fn restart(&mut self);

    /// The style of the view is one that only the page in a browser can show, or no longer is.
    fn page(&mut self, _needed: bool) {}
}

/// How a chat is seen in one place.
#[derive(Clone, Debug)]
pub struct Setup {
    /// Whose settings it follows: those of a source (its id), of a style (`style:<id>`), or, if
    /// nothing is said, those of the style in use.
    pub view: Option<String>,
    pub kind: ClientKind,
    /// The page a preview belongs to.
    pub pid: Option<String>,
    /// Whether the messages of the last minutes are there from the beginning.
    pub history: bool,
    pub size: [u32; 2],
    /// Pixels for every pixel of the design.
    pub scale: f32,
    /// The size of the text, if it is not the one in the settings of the view. 1: as in the design.
    pub zoom: Option<f32>,
    /// Which parts of the chat, if not those in the settings of the view.
    pub parts: Option<Parts>,
    /// Whether the screen knows what is behind the chat and can draw frosted glass.
    pub glass: bool,
}

impl Default for Setup {
    fn default() -> Setup {
        Setup {
            view: None,
            kind: ClientKind::Overlay,
            pid: None,
            history: true,
            size: [400, 600],
            scale: 1.0,
            zoom: None,
            parts: None,
            glass: false,
        }
    }
}

/// A running chat. Dropping it ends its thread, and waits for that: it takes a moment at most.
pub struct Show {
    inbox: Arc<Inbox>,
    thread: Option<JoinHandle<()>>,
}

impl Show {
    pub fn open(world: &Arc<World>, setup: Setup, screen: Box<dyn Screen>) -> Show {
        let inbox = Arc::new(Inbox::default());
        let (theirs, world) = (inbox.clone(), world.clone());
        let run = move || {
            let inbox = theirs.clone();
            // Finding the fonts of the computer happens in here too.
            match catch_unwind(AssertUnwindSafe(|| Worker::new(world, theirs, setup, screen))) {
                Ok(worker) => worker.run(),
                Err(_) => inbox.close(),
            }
        };
        let thread = std::thread::Builder::new().name("stream-chat-show".into()).spawn(run);
        if let Err(why) = &thread {
            log::error!(target: "show", "a chat cannot be shown: {why}");
            inbox.close();
        }
        Show { inbox, thread: thread.ok() }
    }

    /// Whoever takes the pictures is ready for the next one. `at`: the moment it will be seen, by
    /// the clock of the [`World`]; it is only made if something is new then. Without a moment it
    /// comes as soon as there is something new.
    ///
    /// Where nobody has wanted a picture for a second nobody is looking: the chat goes on, but
    /// nothing in it moves, and it is hardly ever drawn.
    pub fn want(&self, at: Option<Now>) {
        self.inbox.want(at.map_or(Wanted::Soon, Wanted::At));
    }

    pub fn set_size(&self, size: [u32; 2]) {
        self.inbox.order(Order::Size(size));
    }

    pub fn set_scale(&self, scale: f32) {
        self.inbox.order(Order::Scale(scale));
    }

    /// See [`Setup::zoom`].
    pub fn set_zoom(&self, zoom: Option<f32>) {
        self.inbox.order(Order::Zoom(zoom));
    }

    pub fn set_glass(&self, glass: bool) {
        self.inbox.order(Order::Glass(glass));
    }

    /// Shows this design in place of the one the view has, or that one again.
    pub fn set_draft(&self, draft: Option<Arc<Design>>) {
        self.inbox.order(Order::Draft(draft));
    }

    /// From now on somebody else draws the pictures.
    pub fn set_screen(&self, screen: Box<dyn Screen>) {
        self.inbox.order(Order::Screen(screen));
    }

    /// The textures are gone (see [`Mailbox::lost`](crate::Mailbox::lost)): everything is sent
    /// once more.
    pub fn lost(&self) {
        self.inbox.order(Order::Lost);
    }

    /// Has something done to the stage, on the thread of the show.
    pub fn tell(&self, deed: impl FnOnce(&mut Stage, Now) + Send + 'static) {
        self.inbox.order(Order::Do(Box::new(deed)));
    }
}

impl Drop for Show {
    fn drop(&mut self) {
        self.inbox.stop();
        if let Some(thread) = self.thread.take()
            && thread.thread().id() != std::thread::current().id()
        {
            let _ = thread.join();
        }
    }
}

/// How a show is doing.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub view: Option<String>,
    pub kind: ClientKind,
    pub size: [u32; 2],
    /// Pictures made so far, and how long that took, in milliseconds: on average and at most.
    pub pictures: u64,
    pub average: f32,
    pub longest: f32,
    /// How often it had to begin anew after a mistake in the program.
    pub accidents: u32,
}

/// Which view it follows, as whom, and its size.
type Who = (Option<String>, ClientKind, [u32; 2]);

#[derive(Default)]
pub(crate) struct Stats {
    who: Mutex<Option<Who>>,
    pictures: AtomicU64,
    /// In microseconds.
    spent: AtomicU64,
    longest: AtomicU64,
    accidents: AtomicU32,
}

impl Stats {
    fn made(&self, took: Duration) {
        let took = took.as_micros() as u64;
        self.pictures.fetch_add(1, Ordering::Relaxed);
        self.spent.fetch_add(took, Ordering::Relaxed);
        self.longest.fetch_max(took, Ordering::Relaxed);
    }

    pub fn report(&self) -> Report {
        let (view, kind, size) = self.who.lock().clone().unwrap_or((None, ClientKind::Overlay, [0, 0]));
        let pictures = self.pictures.load(Ordering::Relaxed);
        Report {
            view,
            kind,
            size,
            pictures,
            average: self.spent.load(Ordering::Relaxed) as f32 / pictures.max(1) as f32 / 1000.0,
            longest: self.longest.load(Ordering::Relaxed) as f32 / 1000.0,
            accidents: self.accidents.load(Ordering::Relaxed),
        }
    }
}

/// How far time may go back, in milliseconds. Whoever says when wants a picture a little ahead of time.
const SET_BACK: Now = 1500.0;

/// While nobody looks, what has happened in the chat is on the picture after a [`NAP`], and what
/// changes by itself (a message has been there long enough) after this long.
const RARELY: Duration = Duration::from_secs(5);
/// So many accidents within [`LATELY`], and the show does not begin anew.
const ACCIDENTS: usize = 5;
const LATELY: Duration = Duration::from_secs(300);
/// The local time may change its distance from UTC. That is looked up this often, in milliseconds.
const ZONE: Now = 60_000.0;

/// What the stage has no use for does not wake anybody.
const EVENTS: [&str; 12] = [
    "init",
    "msg",
    "del",
    "clear",
    "clear-all",
    "hide",
    "feature",
    "filters",
    "me",
    "settings",
    "status",
    "status-drop",
];

/// Passes on what happens in the chat. When the hub has cut it off, or too much waits to be read,
/// it begins anew, as a page would.
async fn listen(hub: Arc<Hub>, info: ClientInfo, inbox: Weak<Inbox>) {
    loop {
        let mut events = hub.subscribe(info.clone());
        while let Some(event) = events.recv().await {
            if !EVENTS.contains(&event.event()) {
                continue;
            }
            let Some(inbox) = inbox.upgrade() else { return };
            if !inbox.event(event) {
                break;
            }
        }
        drop(events);
        if inbox.strong_count() == 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

struct Worker {
    world: Arc<World>,
    inbox: Arc<Inbox>,
    setup: Setup,
    draft: Option<Arc<Design>>,
    screen: Box<dyn Screen>,
    stats: Arc<Stats>,
    listener: AbortHandle,
    act: Act,
    frame: Frame,
}

/// What begins anew after an accident.
struct Act {
    stage: Stage,
    bringer: Bringer,
    /// From the settings of the view.
    design: Arc<Design>,
    zoom: f32,
    parts: Parts,
    page: bool,

    wanted: Option<Wanted>,
    /// Something has happened since the last picture was made.
    news: bool,
    /// The moment of the last picture.
    last: Now,
    made: Instant,
    zoned: Now,
}

impl Act {
    fn new(world: &Arc<World>, inbox: &Arc<Inbox>, round: u32) -> Act {
        Act {
            stage: Stage::new(world.fonts().clone()),
            bringer: Bringer::new(world, inbox, round),
            design: Arc::new(Design::default()),
            zoom: 1.0,
            parts: Parts::All,
            page: false,
            wanted: None,
            news: true,
            last: 0.0,
            made: Instant::now(),
            zoned: Now::NEG_INFINITY,
        }
    }
}

impl Worker {
    fn new(world: Arc<World>, inbox: Arc<Inbox>, setup: Setup, screen: Box<dyn Screen>) -> Worker {
        let stats = Arc::new(Stats::default());
        world.enter(&stats);
        let act = Act::new(&world, &inbox, 0);
        let listener = Worker::listen(&world, &setup, &inbox);
        let mut this =
            Worker { world, inbox, setup, draft: None, screen, stats, listener, act, frame: Frame::default() };
        this.set_up();
        this
    }

    fn listen(world: &World, setup: &Setup, inbox: &Arc<Inbox>) -> AbortHandle {
        let info = ClientInfo {
            kind: setup.kind,
            pid: setup.pid.clone(),
            view: setup.view.clone(),
            history: setup.history,
            user_agent: format!("Stream Chat/{}", env!("CARGO_PKG_VERSION")),
        };
        world.rt.spawn(listen(world.hub.clone(), info, Arc::downgrade(inbox))).abort_handle()
    }

    fn run(mut self) {
        let mut accidents = VecDeque::new();
        loop {
            let mail = self.inbox.wait(self.until());
            if mail.stop {
                return;
            }
            let turn = catch_unwind(AssertUnwindSafe(|| self.turn(mail)));
            if turn.is_ok() {
                continue;
            }
            let now = Instant::now();
            accidents.retain(|at| now - *at < LATELY);
            accidents.push_back(now);
            self.stats.accidents.fetch_add(1, Ordering::Relaxed);
            let name = self.setup.view.clone().unwrap_or_default();
            if accidents.len() >= ACCIDENTS || catch_unwind(AssertUnwindSafe(|| self.begin_anew())).is_err() {
                log::error!(target: "show", "the chat {name} has stopped: it failed again and again");
                return self.inbox.close();
            }
            log::error!(target: "show", "the chat {name} failed and begins anew");
        }
    }

    fn begin_anew(&mut self) {
        self.listener.abort();
        let round = self.act.bringer.round() + 1;
        self.act = Act::new(&self.world, &self.inbox, round);
        self.inbox.clear();
        self.frame = Frame::default();
        self.screen.restart();
        self.set_up();
        self.listener = Worker::listen(&self.world, &self.setup, &self.inbox);
        // Whoever was waiting for a picture still is.
        self.act.wanted = Some(Wanted::Soon);
    }

    /// Everything the stage has to know from the beginning.
    fn set_up(&mut self) {
        let now = self.world.now();
        self.act.stage.set_size(self.setup.size);
        self.act.stage.set_glass(self.setup.glass);
        self.fit();
        if let Some(draft) = &self.draft {
            self.act.stage.set_design(draft.clone(), now);
        }
        self.introduce();
    }

    fn introduce(&self) {
        *self.stats.who.lock() = Some((self.setup.view.clone(), self.setup.kind, self.act.stage.size()));
    }

    fn fit(&mut self) {
        let zoom = self.setup.zoom.unwrap_or(self.act.zoom) * self.setup.scale;
        self.act.stage.set_zoom(zoom);
        self.act.stage.set_parts(self.setup.parts.unwrap_or(self.act.parts));
    }

    /// How long there is nothing to do if nobody says anything.
    fn until(&self) -> Option<Instant> {
        let act = &self.act;
        let ahead = |next: Now| Duration::from_secs_f64(((next - self.world.now()) / 1000.0).clamp(0.0, 3600.0));
        if act.wanted == Some(Wanted::Soon) {
            return Some(Instant::now() + ahead(act.stage.next_change(self.world.now())?));
        }
        // Whoever says when comes again and wakes it up. If not, nobody is looking.
        if act.news {
            return Some(self.quiet_since() + NAP);
        }
        let next = act.stage.next_change(act.last)?;
        Some((self.quiet_since() + RARELY).max(Instant::now() + ahead(next)))
    }

    /// Nobody has wanted a picture since then, and none was made.
    fn quiet_since(&self) -> Instant {
        self.inbox.idle().map_or(self.act.made, |since| since.max(self.act.made))
    }

    fn is_watched(&self) -> bool {
        match self.act.wanted {
            Some(Wanted::Soon) => true,
            Some(Wanted::At(_)) => self.inbox.idle().is_none_or(|since| since.elapsed() <= NAP),
            None => false,
        }
    }

    fn turn(&mut self, mut mail: Mail) {
        let now = self.world.now();
        // The computer's clock was set back. Everything here has its time from before, so it would stand still until
        // that comes again.
        if self.act.last - now > SET_BACK {
            log::info!(target: "show", "the clock of the computer was set back: the chat begins anew");
            self.begin_anew();
            // The hub tells all of it once more.
            mail.events.clear();
        }
        self.act.news |= !(mail.orders.is_empty() && mail.events.is_empty() && mail.pictures.is_empty());
        for order in mail.orders {
            self.obey(order, now);
        }
        for event in &mail.events {
            self.event(event, now);
        }
        let round = self.act.bringer.round();
        for (_, id, film) in mail.pictures.into_iter().filter(|p| p.0 == round) {
            match film {
                Some(film) => self.act.stage.picture(id, film.size, &film.frames, &film.ends),
                None => self.act.stage.no_picture(id),
            }
        }
        self.act.wanted = mail.wanted.or(self.act.wanted);
        if mail.slept {
            self.act.stage.wake(now);
            self.act.news = true;
        }
        self.show();
        self.inbox.set_next(if self.act.news { Some(0.0) } else { self.act.stage.next_change(self.act.last) });
    }

    fn obey(&mut self, order: Order, now: Now) {
        let stage = &mut self.act.stage;
        match order {
            Order::Size(size) => {
                self.setup.size = size;
                stage.set_size(size);
                self.introduce();
            }
            Order::Scale(scale) => {
                self.setup.scale = scale;
                self.fit();
            }
            Order::Zoom(zoom) => {
                self.setup.zoom = zoom;
                self.fit();
            }
            Order::Glass(glass) => {
                self.setup.glass = glass;
                stage.set_glass(glass);
            }
            Order::Draft(draft) => {
                stage.set_design(draft.as_ref().unwrap_or(&self.act.design).clone(), now);
                self.draft = draft;
            }
            Order::Screen(screen) => {
                self.screen = screen;
                self.screen.page(self.act.page);
                self.lost(now);
            }
            Order::Lost => self.lost(now),
            Order::Do(deed) => deed(stage, now),
        }
    }

    fn lost(&mut self, now: Now) {
        self.screen.restart();
        self.act.stage.lost(now);
        self.act.news = true;
    }

    fn event(&mut self, event: &hub::Frame, now: Now) {
        let Ok(data) = serde_json::from_str::<Value>(event.json()) else { return };
        if matches!(event.event(), "init" | "settings") && data["settings"].is_object() {
            self.settings(&data["settings"], now);
        }
        self.act.stage.event(event.event(), &data, now);
    }

    /// The style of the view, and what its owner has changed for this place alone.
    fn settings(&mut self, settings: &Value, now: Now) {
        let own = &settings["design"];
        let page = !own.is_object() && old::needs_a_page(settings);
        if page != self.act.page {
            self.act.page = page;
            self.screen.page(page);
        }
        let design = if own.is_object() { Design::read(own) } else { Design::read(&old::from_look(settings)) };
        self.act.design = Arc::new(design);
        if self.draft.is_none() {
            self.act.stage.set_design(self.act.design.clone(), now);
        }
        let zoom = settings["zoom"].as_f64().filter(|z| *z > 0.0).unwrap_or(100.0);
        self.act.zoom = zoom.clamp(50.0, 300.0) as f32 / 100.0;
        self.act.parts = match settings["parts"].as_str() {
            Some("chat") => Parts::Chat,
            Some("cards") => Parts::Cards,
            _ => Parts::All,
        };
        self.fit();
    }

    /// Makes a picture if somebody wants one and there is something new to see.
    fn show(&mut self) {
        let (watched, quiet) = (self.is_watched(), self.quiet_since().elapsed());
        let act = &mut self.act;
        let at = match act.wanted {
            Some(Wanted::At(at)) if watched => at,
            _ => self.world.now(),
        };
        // Time never goes back.
        let at = at.max(act.last);
        if !act.news && act.stage.next_change(at).is_none_or(|next| next > at) {
            return;
        }
        if !watched {
            if quiet < if act.news { NAP } else { RARELY } {
                return;
            }
            act.stage.wake(at);
        }
        if at - act.zoned > ZONE {
            act.zoned = at;
            act.stage.set_zone((self.world.zone)(), at);
        }
        let begin = Instant::now();
        let new = act.stage.frame(at, &mut self.frame);
        (act.news, act.last, act.made) = (false, at, begin);
        for id in act.stage.take_unwanted() {
            act.bringer.stop(id);
        }
        for want in act.stage.take_wants() {
            let id = want.id;
            if let Some(film) = act.bringer.bring(want) {
                act.stage.picture(id, film.size, &film.frames, &film.ends);
                act.news = true;
            }
        }
        if new {
            self.stats.made(begin.elapsed());
            if self.screen.show(&mut self.frame) {
                act.wanted = Some(Wanted::Soon);
            } else if watched {
                act.wanted = None;
                self.inbox.satisfied();
            }
        } else if !self.screen.load(&mut self.frame.loads) {
            self.lost(at);
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.listener.abort();
        self.inbox.close();
    }
}

#[cfg(test)]
mod tests;
