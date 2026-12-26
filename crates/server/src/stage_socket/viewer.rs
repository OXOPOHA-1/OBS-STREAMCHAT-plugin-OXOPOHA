//! One chat in a page: the show that draws it, and what the page has changed for itself.
//!
//! A show follows the settings of a view. So every page gets a view of its own: the settings of the one it
//! asked for, with its changes on top, published anew whenever either of them changes. Whatever happens to
//! the show, it finds everything there again.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::{Map, Value, json};
use streamchat_core::clock::SystemClock;
use streamchat_core::hub::{ClientInfo, ClientKind, Frame, Hub, Subscription};
use streamchat_core::i18n;
use streamchat_core::model::{Message, Platform, State, Status};
use streamchat_show::{Setup, Show, World};
use streamchat_stage::chat::Now;
use streamchat_stage::design::Design;
use streamchat_stage::{Hit, Owner, Part, Stage, Watch};
use tokio::runtime::Handle;
use tokio::sync::{OwnedSemaphorePermit, oneshot};
use tokio::time::{Instant, sleep_until};

use super::Guest;
use super::ask::{self, Open, Pace};
use super::behind::Behind;
use super::easel::{Brush, Easel, News};
use super::own::{self, Own};
use super::passing::{passes_by, pause};
use crate::app::Shared;
use crate::gallery::ChatPictures;
use crate::samples::{self, Crowd};

/// Samples that are said one after another come this quickly.
const GAP: Duration = Duration::from_millis(90);
/// So many of them wait at most: whoever clicks faster than that has seen enough.
const WAITING: usize = 60;

/// A chat in which nobody writes, for previews that show only samples.
struct Quiet {
    hub: Arc<Hub>,
    world: Arc<World>,
}

/// The one place where nobody writes, for as long as somebody needs it.
#[derive(Default)]
pub struct Silence(Mutex<Weak<Quiet>>);

impl Quiet {
    /// The platforms that have channels are the same as in the real chat: one status for each of them.
    fn connect(&self, real: &Hub) {
        let all = real.statuses();
        for platform in [Platform::Youtube, Platform::Twitch, Platform::Kick] {
            let name = platform.as_str();
            let channel = |s: &Status| s.platform == name && !s.key.starts_with("app:") && !s.key.starts_with("bad:");
            match (all.iter().any(channel), self.hub.status(name).is_some()) {
                (true, false) => self.hub.set_status(name, Status::new(name, "", State::Ok, "")),
                (false, true) => self.hub.drop_status(name),
                _ => {}
            }
        }
    }
}

impl Silence {
    fn enter(&self, shared: &Shared) -> Arc<Quiet> {
        let mut known = self.0.lock();
        let quiet = known.upgrade().unwrap_or_else(|| {
            let hub = Hub::new(Handle::current(), Arc::new(SystemClock));
            let pictures = ChatPictures::new(&shared.engine.pics, &shared.engine.avatars, &shared.paths.images);
            let world =
                World::new(hub.clone(), Handle::current(), Arc::new(pictures), crate::when::zone, crate::assets::fonts);
            let quiet = Arc::new(Quiet { hub, world });
            *known = Arc::downgrade(&quiet);
            quiet
        });
        quiet.connect(&shared.hub);
        quiet
    }
}

/// The view made for one page. It is gone when the page is.
struct View {
    hub: Arc<Hub>,
    name: String,
}

impl View {
    fn new(hub: Arc<Hub>) -> View {
        static NUMBER: AtomicU64 = AtomicU64::new(1);
        View { hub, name: format!("page:{}", NUMBER.fetch_add(1, Ordering::Relaxed)) }
    }

    fn set(&self, settings: Value) {
        self.hub.set_view(&self.name, settings);
    }
}

impl Drop for View {
    fn drop(&mut self) {
        self.hub.drop_view(&self.name);
    }
}

pub struct Viewer {
    show: Show,
    /// The view this show follows.
    view: View,
    easel: Arc<Easel>,
    seat: OwnedSemaphorePermit,

    /// The program, as whom the page listens to its chat, and what it hears.
    shared: Arc<Shared>,
    info: ClientInfo,
    events: Subscription,
    /// Where the show listens, if not there as well.
    quiet: Option<Arc<Quiet>>,
    world: Arc<World>,

    /// The settings of the view that the page has asked for.
    settings: Value,
    own: Own,
    /// What the two come to: how the chat is drawn, and how large its text is.
    design: Arc<Design>,
    zoom: f32,
    /// Its style has CSS: only the page of the first versions can show it.
    page: bool,
    size: [u32; 2],
    scale: f32,
    behind: Behind,

    /// Which samples stand there while there is nothing else.
    samples: Option<String>,
    /// Samples that are about to be said, and when the last one was.
    lines: VecDeque<(&'static str, Value)>,
    last: Option<Instant>,
    said: u32,
    /// Where messages fly past, the samples come one after another: which was the last one, and how many there
    /// were so far.
    passed: Option<Message>,
    turn: usize,
    /// Whether samples keep coming whatever stands there, how quickly, and who says them.
    stream: Pace,
    crowd: Crowd,
    /// The chat stands still, since then.
    held: Option<Instant>,
    /// When the last message came, by the clock of the chat, and for how long messages stay: 0 is for ever.
    newest: Option<Now>,
    life: Now,
    /// Somebody has written, and it was no sample.
    written: bool,

    marking: bool,
    follow: Option<(Option<Owner>, Part)>,
}

impl Viewer {
    pub fn open(
        guest: &Guest,
        seat: OwnedSemaphorePermit,
        open: Open,
        size: ([u32; 2], f32),
        behind: Behind,
    ) -> Viewer {
        let shared = &guest.shared;
        let live = open.live.unwrap_or(true);
        let info = ClientInfo {
            kind: if open.kind.as_deref() == Some("overlay") { ClientKind::Overlay } else { ClientKind::Preview },
            pid: open.pid,
            view: open.view,
            history: live,
            user_agent: guest.user_agent.clone(),
        };
        let (events, init) = listen(&shared.hub, &info);
        let quiet = (!live).then(|| guest.stages.silence.enter(shared));
        let (hub, world) = quiet.as_ref().map_or((&shared.hub, &shared.world), |quiet| (&quiet.hub, &quiet.world));

        // The view has to be there before the show looks for it.
        let own = Own { zoom: open.zoom, parts: open.parts, ..Own::default() };
        let view = View::new(hub.clone());
        view.set(own.over(&init["settings"], || None));
        let easel = Easel::new(behind.clone(), size.1);
        let setup = Setup {
            view: Some(view.name.clone()),
            // The page itself is counted already.
            kind: ClientKind::Legacy,
            pid: None,
            history: live,
            size: size.0,
            scale: size.1,
            zoom: None,
            parts: None,
            glass: behind != Behind::Clear,
        };
        let mut viewer = Viewer {
            show: Show::open(world, setup, Box::new(Brush(easel.clone()))),
            view,
            easel,
            seat,
            shared: shared.clone(),
            info,
            events,
            world: world.clone(),
            quiet,
            settings: Value::Null,
            own,
            design: Arc::default(),
            zoom: 1.0,
            page: false,
            size: size.0,
            scale: size.1,
            behind,
            samples: (open.samples || !live).then(|| "chat".to_string()),
            lines: VecDeque::new(),
            last: None,
            said: 0,
            passed: None,
            turn: 0,
            stream: Pace::Off,
            crowd: Crowd::default(),
            held: None,
            newest: None,
            life: 0.0,
            written: false,
            marking: false,
            follow: None,
        };
        viewer.prepare(init);
        viewer
    }

    /// Ends the show and gives back the seat when its thread has ended.
    pub async fn close(self) -> OwnedSemaphorePermit {
        let Viewer { show, view, seat, .. } = self;
        let end = move || {
            drop(show);
            drop(view);
        };
        let _ = tokio::task::spawn_blocking(end).await;
        seat
    }

    /// The settings have changed, or what the page has changed in them. The show would hear of it from the
    /// hub, but how the chat looks is told to it at once: the next picture has to be right already.
    fn publish(&mut self) {
        let settings = self.changed();
        let (design, zoom, parts) = own::drawn(&settings);
        let (passed, passes) = (passes_by(&self.design), passes_by(&design));
        if passed && !passes && !self.written {
            // Those that have flown past would stand among the others now.
            let design = design.clone();
            self.wipe(|stage, now| stage.set_design(design, now));
        }
        self.life = if passes { 0.0 } else { Now::from(design.flow.life) * 1000.0 };
        (self.design, self.zoom) = (design.clone(), zoom);
        self.show.set_draft(Some(design));
        self.show.set_zoom(Some(zoom));
        self.show.tell(move |stage, _| stage.set_parts(parts));
        let page = own::needs_a_page(&settings);
        if page != self.page {
            self.page = page;
            self.easel.tell(|news| news.page = Some(page));
        }
        self.view.set(settings);
    }

    /// The settings with what the page has changed in them.
    fn changed(&self) -> Value {
        let view = self.info.view.as_deref();
        self.own.over(&self.settings, || self.shared.config.read(|config| own::old_look(config, view)))
    }

    fn change(&mut self, change: impl FnOnce(&mut Own)) {
        let before = self.own.clone();
        change(&mut self.own);
        if self.own != before {
            self.publish();
        }
    }

    /// Tells the show everything it has to know, at the beginning and when it has begun anew.
    fn prepare(&mut self, mut init: Value) {
        self.settings = init["settings"].take();
        self.publish();
        self.show.set_size(self.size);
        self.show.set_scale(self.scale);
        self.put_behind(self.behind.clone());

        init["settings"] = self.changed();
        if let Some(quiet) = &self.quiet {
            quiet.connect(&self.shared.hub);
            // The show hears of the platforms from the place it is in.
            (init["history"], init["featured"], init["statuses"]) = (json!([]), Value::Null, Value::Null);
        }
        self.newest = init["history"].as_array().and_then(|all| all.last()).and_then(|m| m["ts"].as_f64());
        self.written = self.newest.is_some();
        let (easel, samples, marking) = (self.easel.clone(), self.samples(), self.marking);
        let (watch, held) = (self.watch(), self.held.is_some());
        self.show.tell(move |stage, now| {
            stage.event("init", &init, now);
            stage.set_samples(samples, now);
            stage.set_marking(marking);
            stage.set_watch(watch);
            stage.set_hold(held, now);
            easel.complete();
        });
    }

    /// The show has forgotten everything, or the hub has cut this page off.
    fn begin_anew(&mut self) {
        let (events, init) = listen(&self.shared.hub, &self.info);
        self.events = events;
        self.prepare(init);
    }

    // ---- what happens in the chat

    /// Looks after the chat until there is something to tell the page. Nothing is lost when nobody waits for
    /// the end of it.
    pub async fn news(&mut self) -> News {
        loop {
            let due = self.due();
            tokio::select! {
                news = self.easel.news() => {
                    if news.anew {
                        self.begin_anew();
                    }
                    return news;
                }
                event = self.events.recv() => match event {
                    Some(event) => self.heard(&event),
                    None => self.begin_anew(),
                },
                () = sleep_until(due.unwrap_or_else(Instant::now)), if due.is_some() => self.say_next(),
            }
        }
    }

    /// The show hears most of what happens by itself.
    fn heard(&mut self, event: &Frame) {
        let data = || serde_json::from_str::<Value>(event.json()).unwrap_or_default();
        match event.event() {
            "settings" => {
                self.settings = data()["settings"].take();
                self.publish();
            }
            "msg" if self.quiet.is_none() => (self.newest, self.written) = (Some(self.world.now()), true),
            "clear-all" if self.quiet.is_none() => (self.newest, self.written) = (None, false),
            "status" | "status-drop" => {
                if let Some(quiet) = &self.quiet {
                    quiet.connect(&self.shared.hub);
                }
            }
            // Rules for words and repeats are the same for samples.
            "filters" | "me" if self.quiet.is_some() => {
                let (name, data) = (event.event().to_string(), data());
                self.show.tell(move |stage, now| stage.event(&name, &data, now));
            }
            // The samples speak the language of the settings.
            "app" if data()["lang"].is_string() => self.show_samples(),
            _ => {}
        }
    }

    // ---- what the page says

    pub fn ready(&self) {
        self.easel.ready();
        // Being told something is what makes the show look whether there is anything to paint.
        self.show.tell(|_, _| {});
        self.show.want(None);
    }

    pub fn set_size(&mut self, (size, scale): ([u32; 2], f32)) {
        (self.size, self.scale) = (size, scale);
        self.show.set_size(size);
        self.show.set_scale(scale);
        self.put_behind(self.behind.clone());
    }

    pub fn set_zoom(&mut self, zoom: Option<f64>) {
        self.change(|own| own.zoom = zoom);
    }

    pub fn set_parts(&mut self, parts: Option<String>) {
        self.change(|own| own.parts = parts);
    }

    pub fn set_options(&mut self, options: Map<String, Value>) {
        self.change(|own| own.options = options);
    }

    /// Anything but an object: the design of the view again.
    pub fn set_design(&mut self, design: Value) {
        self.change(|own| own.design = Some(design).filter(Value::is_object));
    }

    pub fn put_behind(&mut self, behind: Behind) {
        self.show.set_glass(behind != Behind::Clear);
        self.behind = behind.clone();
        let (easel, scale) = (self.easel.clone(), self.scale);
        self.show.tell(move |_, _| easel.set_behind(behind, scale));
    }

    pub fn replay(&self) {
        self.show.tell(|stage, now| stage.replay(now));
    }

    pub fn farewell(&self) {
        self.show.tell(|stage, now| stage.farewell(now));
    }

    // ---- samples

    fn samples(&self) -> Vec<Message> {
        self.samples.as_ref().map_or_else(Vec::new, |set| samples::messages(set, i18n::lang()))
    }

    fn show_samples(&self) {
        let samples = self.samples();
        self.show.tell(move |stage, now| stage.set_samples(samples, now));
    }

    pub fn set_samples(&mut self, set: Option<String>) {
        self.samples = Some(set.unwrap_or_else(|| "chat".into()));
        if self.quiet.is_some() {
            // Those that were said would hide them.
            let samples = self.samples();
            self.wipe(|stage, now| stage.set_samples(samples, now));
        } else {
            self.show_samples();
        }
    }

    /// Empties the chat, so that the samples stand again where nobody writes. It has to be in one step with what
    /// they depend on: a picture in between would show them as they were to be before, and those that count as
    /// past in it never come back.
    fn wipe(&mut self, change: impl FnOnce(&mut Stage, Now) + Send + 'static) {
        self.lines.clear();
        self.newest = None;
        let held = self.held.is_some();
        self.show.tell(move |stage, now| {
            // A chat that stands still would let nobody go.
            stage.set_hold(false, now);
            change(stage, now);
            stage.event("clear-all", &Value::Null, now);
            stage.set_hold(held, now);
        });
    }

    pub fn say(&mut self, what: &str) {
        self.said += 1;
        let mut lines = samples::one(what, i18n::lang(), self.said);
        for (_, data) in lines.iter_mut().filter(|(name, _)| *name == "filters") {
            // Only what the sample needs is changed, the streamer's own rules go on.
            let mut all = (*self.shared.hub.filters()).clone();
            merge(&mut all, data["filters"].take());
            data["filters"] = all;
        }
        self.lines.extend(lines);
        self.lines.truncate(WAITING);
    }

    fn is_preview(&self) -> bool {
        self.info.kind == ClientKind::Preview
    }

    /// The first one comes at once, and none after it was said that there should be no more.
    pub fn set_stream(&mut self, rate: Pace) {
        if self.is_preview() && rate != self.stream {
            (self.stream, self.last) = (rate, None);
        }
    }

    pub fn set_hold(&mut self, on: bool) {
        if !self.is_preview() || on == self.held.is_some() {
            return;
        }
        if on {
            self.held = Some(Instant::now());
        } else if let Some(since) = self.held.take() {
            // In the chat no time has passed.
            let long = since.elapsed();
            let now = self.world.now();
            self.last = self.last.map(|at| at + long);
            self.newest = self.newest.map(|at| (at + long.as_secs_f64() * 1000.0).min(now));
        }
        self.show.tell(move |stage, now| stage.set_hold(on, now));
    }

    /// When the next sample is to be said, if there is one.
    fn due(&self) -> Option<Instant> {
        if self.held.is_some() {
            return None;
        }
        let wait = if !self.lines.is_empty() {
            GAP
        } else if let Pace::On(rate) = self.stream {
            self.crowd.pause(rate)
        } else if passes_by(&self.design) && self.samples.is_some() && !self.written {
            let wide = self.size[0] as f32 / (self.scale * self.zoom);
            self.passed.as_ref().map_or(GAP, |last| pause(&self.design, last, wide))
        } else {
            return None;
        };
        Some(self.last.map_or_else(Instant::now, |last| last + wait))
    }

    /// All samples in turn, again and again.
    fn next_passing(&mut self) -> Option<(&'static str, Value)> {
        let mut all = self.samples();
        if all.is_empty() {
            self.samples = None;
            return None;
        }
        let mut next = all.swap_remove(self.turn % all.len());
        self.turn += 1;
        // The chat takes no id twice.
        next.id = format!("{}~{}", next.id, self.turn);
        let line = ("msg", json!(next));
        self.passed = Some(next);
        Some(line)
    }

    fn say_next(&mut self) {
        let next = self.lines.pop_front().or_else(|| match self.stream {
            Pace::On(rate) => self.crowd.next(rate, i18n::lang()),
            Pace::Off => self.next_passing(),
        });
        let Some((name, data)) = next else {
            self.last = Some(Instant::now());
            return;
        };
        let mut standing = Vec::new();
        if name == "msg" {
            self.last = Some(Instant::now());
            let now = self.world.now();
            // Samples only stand there while nobody says anything. For the new one to come after them they
            // have to be said as well.
            if self.newest.is_none_or(|at| self.life > 0.0 && now > at + self.life) {
                standing = self.samples();
                standing.iter_mut().for_each(|m| m.id = format!("{}/{}", m.id, self.said));
            }
            self.newest = Some(now);
        }
        self.show.tell(move |stage, now| {
            if !standing.is_empty() {
                standing.iter().for_each(|m| stage.event("msg", &json!(m), now));
                // They were there before: nobody sees them come.
                stage.wake(now);
            }
            stage.event(name, &data, now);
        });
    }

    // ---- what is where

    pub fn set_marking(&mut self, on: bool) {
        self.marking = on;
        self.show.tell(move |stage, _| stage.set_marking(on));
    }

    pub fn set_follow(&mut self, owner: Option<&str>, part: Option<&str>) {
        self.follow = part.and_then(ask::part).map(|part| (owner.and_then(ask::owner), part));
        let (watch, easel) = (self.watch(), self.easel.clone());
        self.show.tell(move |stage, _| {
            easel.set_place(None);
            stage.set_watch(watch);
        });
    }

    /// What the stage has to look after for the page. It says where it is before the picture is painted, so
    /// that the two always belong together.
    fn watch(&self) -> Option<Watch> {
        let (owner, part) = self.follow?;
        let easel = self.easel.clone();
        let tell = move |hit: Option<Hit>| easel.set_place(Some(hit.and_then(place).unwrap_or(Value::Null)));
        Some(Watch { owner, part, tell: Box::new(tell) })
    }

    /// Asks the stage where something is. It answers when it is done with what it is doing.
    async fn place(&self, question: impl FnOnce(&Stage) -> Option<Hit> + Send + 'static) -> Value {
        let (say, answer) = oneshot::channel();
        self.show.tell(move |stage, _| {
            let _ = say.send(question(stage));
        });
        // A show that has ended says nothing.
        answer.await.ok().flatten().and_then(place).unwrap_or(Value::Null)
    }

    pub async fn hit(&self, [x, y]: [f32; 2]) -> Value {
        let inside = |at: f32, size: u32| (0.0..size as f32).contains(&at);
        if !(inside(x, self.size[0]) && inside(y, self.size[1])) {
            return Value::Null;
        }
        self.place(move |stage| stage.hit(x, y)).await
    }

    pub async fn find(&self, owner: Option<&str>, part: &str, alone: Option<bool>) -> Value {
        let (owner, Some(part)) = (owner.and_then(ask::owner), ask::part(part)) else { return Value::Null };
        self.place(move |stage| stage.find(owner, part, alone)).await
    }
}

/// The first thing the hub tells a page is everything there is to know.
fn listen(hub: &Hub, info: &ClientInfo) -> (Subscription, Value) {
    let mut events = hub.subscribe(info.clone());
    let init = events.try_recv().and_then(|event| serde_json::from_str(event.json()).ok());
    (events, init.unwrap_or_else(|| json!({})))
}

/// A place as the page is told of it, in pixels of the picture.
fn place(hit: Hit) -> Option<Value> {
    let (owner, part) = (ask::owner_name(hit.owner)?, ask::part_name(hit.part));
    let mut place = json!({ "owner": owner, "part": part, "around": hit.around, "special": hit.special });
    if hit.alone {
        place["alone"] = json!(true);
    }
    Some(place)
}

/// Puts one JSON value over another: objects key by key, everything else as a whole.
fn merge(base: &mut Value, over: Value) {
    match (base, over) {
        (Value::Object(base), Value::Object(over)) => {
            for (key, value) in over {
                merge(base.entry(key).or_insert(Value::Null), value);
            }
        }
        (base, over) => *base = over,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stage_socket::tests::{Bench, LONG, quick, runtime};
    use tokio::time::timeout;

    #[test]
    fn values_are_merged_key_by_key() {
        let mut all = json!({ "antispam": { "combo": "row", "window": 5 }, "rules": [1, 2] });
        merge(&mut all, json!({ "antispam": { "combo": "count" }, "rules": [3] }));
        assert_eq!(all, json!({ "antispam": { "combo": "count", "window": 5 }, "rules": [3] }));
        merge(&mut all, Value::Null);
        assert_eq!(all, Value::Null);
    }

    /// A chat with a simple design, as if a page had asked for it.
    async fn chat(guest: &Guest, open: Value) -> Viewer {
        let seat = guest.stages.seats.clone().try_acquire_owned().unwrap();
        let open: Open = serde_json::from_value(open).unwrap();
        let mut chat = Viewer::open(guest, seat, open, ([500, 900], 0.5), Behind::Colour([0; 3]));
        chat.set_design(quick());
        chat
    }

    /// Goes on for this long.
    async fn go_on(chat: &mut Viewer, time: Duration) {
        let _ = timeout(time, async {
            loop {
                chat.ready();
                chat.news().await;
            }
        })
        .await;
    }

    /// How many messages are to be seen.
    async fn count(chat: &Viewer) -> usize {
        let (say, answer) = oneshot::channel();
        chat.show.tell(move |stage, _| {
            let _ = say.send(stage.count());
        });
        answer.await.unwrap()
    }

    async fn until(chat: &mut Viewer, wanted: usize) {
        let end = Instant::now() + LONG;
        loop {
            go_on(chat, Duration::from_millis(20)).await;
            let now = count(chat).await;
            if now == wanted {
                return;
            }
            assert!(Instant::now() < end, "{now} messages instead of {wanted}");
        }
    }

    fn standing(set: &str) -> usize {
        samples::messages(set, i18n::lang()).len()
    }

    /// Goes on until so many samples have flown past, and some of them were to be seen on the way.
    async fn until_passed(chat: &mut Viewer, wanted: usize) {
        let (end, mut most) = (Instant::now() + LONG, 0);
        while chat.turn < wanted || most == 0 {
            go_on(chat, Duration::from_millis(20)).await;
            most = most.max(count(chat).await);
            assert!(Instant::now() < end, "{} samples have come, {most} of them were seen", chat.turn);
        }
    }

    #[test]
    fn samples_come_again_and_again_where_messages_fly_past() {
        let bench = Bench::new("passing");
        let guest = bench.guest();
        runtime().block_on(async {
            let mut chat = chat(&guest, json!({ "live": false })).await;
            let all = standing("chat");
            for kind in ["lanes", "run"] {
                until(&mut chat, all).await;
                let mut design = quick();
                design["flow"] = json!({ "kind": kind, "speed": 2000 });
                chat.set_design(design);
                // More than there are: they begin anew. Another set in between changes nothing about that.
                let turn = chat.turn;
                until_passed(&mut chat, turn + all + 3).await;
                chat.set_samples(Some("events".into()));
                chat.set_samples(None);
                let turn = chat.turn;
                until_passed(&mut chat, turn + 3).await;
                // Where they stand again there are only those that belong there.
                chat.set_design(quick());
            }
            until(&mut chat, all).await;
            let turn = chat.turn;
            go_on(&mut chat, Duration::from_millis(500)).await;
            assert_eq!((chat.turn, count(&chat).await), (turn, all));
            drop(chat.close().await);
        });
    }

    #[test]
    fn samples_stand_again_even_if_all_of_them_had_flown_past() {
        let bench = Bench::new("flown");
        let guest = bench.guest();
        runtime().block_on(async {
            let mut chat = chat(&guest, json!({ "live": false })).await;
            let mut design = quick();
            design["flow"] = json!({ "kind": "run", "from": "right", "speed": 2000 });
            for _ in 0..5 {
                chat.set_design(design.clone());
                let turn = chat.turn;
                until_passed(&mut chat, turn + 2).await;
                // Nothing new comes for a while: the show sleeps in front of an empty picture.
                let set = chat.samples.take();
                until(&mut chat, 0).await;
                go_on(&mut chat, Duration::from_millis(100)).await;
                chat.samples = set;
                chat.set_design(quick());
                until(&mut chat, standing("chat")).await;
            }
            drop(chat.close().await);
        });
    }

    #[test]
    fn no_sample_flies_past_when_somebody_writes_or_none_are_wanted() {
        let bench = Bench::new("written");
        let guest = bench.guest();
        runtime().block_on(async {
            let mut design = quick();
            design["flow"] = json!({ "kind": "lanes", "speed": 2000 });
            let mut chat = chat(&guest, json!({ "live": true, "samples": true })).await;
            chat.set_design(design.clone());
            until_passed(&mut chat, 2).await;
            bench.write("real", "is anybody here?");
            let end = Instant::now() + LONG;
            while !chat.written {
                go_on(&mut chat, Duration::from_millis(20)).await;
                assert!(Instant::now() < end);
            }
            let turn = chat.turn;
            go_on(&mut chat, Duration::from_millis(900)).await;
            assert_eq!(chat.turn, turn);
            drop(chat.close().await);

            for open in [json!({ "live": true }), json!({ "live": false })] {
                let quiet = open["live"] == false;
                let mut chat = self::chat(&guest, open).await;
                if quiet {
                    chat.set_samples(Some("none".into()));
                }
                chat.set_design(design.clone());
                go_on(&mut chat, Duration::from_millis(900)).await;
                assert_eq!((chat.turn, count(&chat).await), (0, 0));
                drop(chat.close().await);
            }
        });
    }

    #[test]
    fn samples_stay_when_more_of_them_are_said() {
        let bench = Bench::new("say");
        let guest = bench.guest();
        runtime().block_on(async {
            let mut chat = chat(&guest, json!({ "live": false })).await;
            let all = standing("chat");
            assert!(all > 1);
            until(&mut chat, all).await;
            // Nothing of the real chat gets in here.
            bench.write("real", "is anybody here?");
            chat.say("message");
            until(&mut chat, all + 1).await;
            chat.say("donation");
            until(&mut chat, all + 2).await;
            // Another set begins with an empty chat.
            chat.set_samples(Some("events".into()));
            until(&mut chat, standing("events")).await;
            chat.say("message");
            until(&mut chat, standing("events") + 1).await;
            chat.set_samples(Some("none".into()));
            until(&mut chat, 0).await;
            chat.say("message");
            until(&mut chat, 1).await;
            drop(chat.close().await);
        });
    }

    #[test]
    fn a_storm_comes_one_after_another_and_never_piles_up() {
        let bench = Bench::new("storm");
        let guest = bench.guest();
        runtime().block_on(async {
            let mut chat = chat(&guest, json!({ "live": false })).await;
            chat.set_samples(Some("none".into()));
            for _ in 0..50 {
                chat.say("storm");
            }
            assert_eq!(chat.lines.len(), WAITING);
            let begin = Instant::now();
            until(&mut chat, 5).await;
            let took = begin.elapsed();
            assert!(took >= GAP * 4 && took < GAP * 30, "{took:?}");
            // A set of its own ends it.
            chat.set_samples(Some("events".into()));
            assert!(chat.lines.is_empty());
            until(&mut chat, standing("events")).await;
            drop(chat.close().await);
        });
    }

    #[test]
    fn samples_make_room_for_the_real_chat() {
        let bench = Bench::new("room");
        let guest = bench.guest();
        runtime().block_on(async {
            let mut chat = chat(&guest, json!({ "samples": true })).await;
            until(&mut chat, standing("chat")).await;
            bench.write("real", "is anybody here?");
            until(&mut chat, 1).await;
            // What is said now joins the others.
            chat.say("message");
            until(&mut chat, 2).await;
            drop(chat.close().await);
        });
    }

    #[test]
    fn after_an_accident_everything_is_as_it_was() {
        let bench = Bench::new("accident");
        bench.write("before", "I was here before it happened");
        let guest = bench.guest();
        runtime().block_on(async {
            let mut chat = chat(&guest, json!({})).await;
            chat.set_size(([300, 200], 0.5));
            chat.set_marking(true);
            until(&mut chat, 1).await;

            // The page has just asked for a picture when it happens.
            chat.show.tell(|_, _| panic!("this is part of a test"));
            chat.ready();
            let end = Instant::now() + LONG;
            while !timeout(LONG, chat.news()).await.unwrap().anew {
                assert!(Instant::now() < end);
            }
            bench.write("after", "and I came later");
            let picture = loop {
                if let Some(picture) = timeout(LONG, chat.news()).await.unwrap().picture {
                    break picture;
                }
            };
            // The same size, and not the whole picture: nobody in front of the page has noticed anything.
            assert_eq!((picture[1], &picture[4..8]), (0, [44, 1, 200, 0].as_slice()));
            until(&mut chat, 2).await;
            assert_eq!(chat.find(None, "name", None).await["part"], "name", "places are still written down");
            drop(chat.close().await);
        });
    }

    #[test]
    fn a_page_that_was_cut_off_by_the_hub_begins_anew() {
        let bench = Bench::new("cut");
        let guest = bench.guest();
        runtime().block_on(async {
            let mut chat = chat(&guest, json!({})).await;
            for n in 0..6000 {
                bench.write(&format!("m{n}"), &format!("nobody reads number {n}"));
            }
            // The hub has given it up by now. It still hears what comes next.
            bench.write("last", "but this");
            go_on(&mut chat, Duration::from_millis(300)).await;
            bench.shared().hub.set_settings(json!({ "p": "twitch", "new": 1 }), None);
            go_on(&mut chat, Duration::from_millis(100)).await;
            assert_eq!(chat.settings["new"], 1);
            let now = count(&chat).await;
            assert!(now > 5, "{now}");
            drop(chat.close().await);
        });
    }
}
