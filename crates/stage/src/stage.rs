//! The whole chat on stream: takes what happens in it, gives pictures.
//!
//! [`Stage`] is everything one source in a scene needs. It gets the events the engine sends to
//! the pages, a design, a size and pictures it asked for, and writes down a [`Frame`] whenever
//! something is to be seen that was not there a moment ago. It has no thread and no clock of its
//! own: whoever runs it says what time it is.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::Value;
use streamchat_core::model::{Message, Platform};
use streamchat_draw::{Frame, Window, chance};
use streamchat_text::Fonts;

use crate::air::Air;
use crate::atlas::Atlas;
use crate::card::{self, AT_ONCE, Built, Counter, Moment, Order, Part, Tools};
use crate::chat::{Chat, Combo, Gone, Line, Now, Options, Piece, color::Ground};
use crate::colors::{Inks, Ramps, Rgba};
use crate::design::{
    AirKind, Design, Ease, Fit as Wide, FlowKind, Idle, Layer, LayerKind, Motion, Move, Node, Place, Plan, Room,
    ShowKind,
};
use crate::effects::{Bursts, Show};
use crate::flow::{Arranger, Body, Space, far_edge, needs_narrow, own_side, passes_by, place, stands_right};
use crate::glyphs::Glyphs;
use crate::lens;
use crate::looks::{Look, Looks, Where};
use crate::motion::{Pose, Pull, Spring, ease};
use crate::pen::{Owner, Pen};
use crate::people::{self, People};
use crate::pictures::{Fit, PictureId, Pictures, Want};

/// Which parts of the chat this source shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Parts {
    #[default]
    All,
    /// Only the messages.
    Chat,
    /// Only the big cards: the message on screen and the combos.
    Cards,
    /// Only the message on screen.
    Spot,
}

impl Parts {
    /// Whether the messages are among them.
    fn chat(self) -> bool {
        matches!(self, Parts::All | Parts::Chat)
    }
}

/// What is under the pointer.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub owner: Owner,
    pub part: Part,
    /// All of it: left, top, right, bottom.
    pub around: [f32; 4],
    /// Names of the entries of [`Design::special`] this message looks like, the strongest last.
    pub special: Vec<String>,
    /// An emote of a message that has nothing but emotes: it has a size of its own.
    pub alone: bool,
}

/// A part that somebody wants to know the place of with every picture, see [`Stage::find`]. While the chat is
/// held, its message keeps that place.
pub struct Watch {
    pub owner: Option<Owner>,
    pub part: Part,
    /// Is called whenever something was painted, before anybody gets to see it.
    pub tell: Box<dyn FnMut(Option<Hit>) + Send>,
}

/// How many messages wait for their pictures at the same time.
const WAITING: u32 = 8;

/// Something that has been there for ever: it does not arrive.
const LONG_AGO: Now = 3_600_000.0;
/// After the last combo is gone the chat waits this long before it takes its room back: the next
/// one often comes right away. In milliseconds.
const ROOM_KEPT: Now = 1200.0;
/// The same when three combos have begun within [`BUSY`]: there will be a fourth one.
const ROOM_KEPT_BUSY: Now = 5000.0;
const BUSY: Now = 20_000.0;
/// Over this time new messages are counted to find out how quickly they come, in milliseconds.
const LATELY: Now = 3000.0;
/// For how long the chat stays empty after a [farewell](Stage::farewell).
const EMPTY: Now = 600.0;
/// The big cards never take more than this part of the source.
const MOST_ROOM: f32 = 0.6;
/// Messages that go by on their own, at the same time.
const FLYING: usize = 160;
/// How often pictures nobody needs are let go, in milliseconds.
const SWEEP: Now = 5000.0;

/// How long the number of a combo jumps when it grows, in milliseconds.
const HIT: Now = 420.0;
/// The least width of a message, unless the source is even narrower: a column with one word in every
/// line can be read by nobody. The picture of the writer at its side comes on top of that.
const NARROW: f32 = 180.0;
/// How long everything takes to begin to move again after the chat was held, in milliseconds.
const LIVELY: f32 = 500.0;
/// So much of what happens while the chat is held is remembered.
const MISSED: usize = 2000;
/// How often the names may move from one message to the next within one picture.
const ROUNDS: usize = 4;

pub const TIERS: [Rgba; 4] = [[255, 210, 63, 255], [255, 154, 31, 255], [255, 77, 77, 255], [211, 107, 255, 255]];

/// A message on stage: in the chat, on screen or as a combo.
struct Actor {
    key: u64,
    line: Arc<Line>,
    count: u32,
    version: u32,
    number: u32,
    /// The number of the writer.
    who: u32,
    look: Arc<Look>,
    card: Option<Built>,
    /// The card is out of date.
    stale: bool,
    old: bool,
    /// By the same person as the message above it, or below it.
    joined: bool,
    followed: bool,
    /// The chat has let it go, it goes on by itself.
    loose: bool,
    /// The chat has let it go, but it is still there because the chat was held.
    kept: bool,
    born: Option<Now>,
    /// When it was put in its place.
    shown: Now,
    /// How many times faster than the design says it arrives.
    haste: f32,
    leaving: Option<(Now, Gone)>,
    /// Since when it only shows how it would leave. It keeps its place and comes back.
    bows: Option<Now>,
    /// In which [arrangement](Stage::laid) there was no room for it any more.
    laid: u32,
    /// One at a time: it came right after another one, and the next one comes right after it.
    takes: bool,
    gives: bool,
    body: Body,
}

/// What is kept of a message the stage has let go.
#[derive(Clone, Copy)]
struct Done {
    /// In which [arrangement](Stage::laid): in another one there may be room for it.
    laid: u32,
    /// Whoever comes back has the number from before, and with it the same colours and the same place.
    number: u32,
}

impl Actor {
    fn new(key: u64, line: &Arc<Line>, look: Arc<Look>, number: u32, who: u32, old: bool) -> Actor {
        let mut body = Body::new(key, [0.0; 2], number, line.person, old);
        body.precious = line.event.is_some() || line.mention.is_some();
        body.who = who;
        Actor {
            key,
            line: line.clone(),
            count: 1,
            version: 0,
            number,
            who,
            look,
            card: None,
            stale: false,
            old,
            joined: false,
            followed: false,
            loose: false,
            kept: false,
            born: None,
            shown: 0.0,
            haste: 1.0,
            leaving: None,
            bows: None,
            laid: 0,
            takes: false,
            gives: false,
            body,
        }
    }

    fn update(&mut self, line: &Arc<Line>, look: Arc<Look>, count: u32, version: u32) {
        if version != self.version || !Arc::ptr_eq(&look, &self.look) {
            self.line = line.clone();
            (self.count, self.version, self.look, self.stale) = (count, version, look, true);
        }
    }

    fn begins(&mut self, now: Now) {
        self.born = Some(if self.old { now - LONG_AGO } else { now });
        self.shown = now;
    }

    /// How long it should be seen when only one message is there at a time, in seconds.
    fn time(&self) -> f32 {
        let Some(card) = &self.card else { return 0.0 };
        let letters = card.letter_count.all as f32;
        let read = if self.body.precious {
            (2.0 + letters / 14.0).clamp(3.0, 8.0)
        } else {
            (0.7 + letters / 24.0).clamp(0.9, 2.6)
        };
        // Nobody can read what is not there yet.
        read.max(card.length(&self.look.motion.arrive) / 1000.0 + 0.6)
    }

    fn leaves(&mut self, now: Now, why: Gone) {
        if self.leaving.is_none() {
            // One that was showing how it leaves does not come back for it.
            let since = self.bows.take().filter(|since| *since <= now).unwrap_or(now);
            self.leaving = Some((since, why));
            self.body.leaving = true;
        }
    }

    /// What it was in the middle of is over: it has arrived, or it is gone.
    fn come_to_rest(&mut self, now: Now) {
        self.bows = None;
        let long = self.card.as_ref().map_or(0.0, |c| c.length(&self.look.motion.arrive));
        if let Some(born) = self.born.as_mut().filter(|born| ((now - **born) as f32) * self.haste < long) {
            *born = now - LONG_AGO;
        }
    }

    fn moment(&self, now: Now, scale: f32, source: [f32; 2]) -> Moment {
        let leaving = self.leaving.map(|(since, why)| {
            let long = self.farewell();
            let faster = if why == Gone::Removed { (long / AT_ONCE).max(1.0) } else { 1.0 };
            ((now - since) as f32, faster)
        });
        let bow = self.bows.filter(|since| now >= *since).map(|since| (now - since) as f32);
        let away = bow.is_some_and(|ms| ms >= self.farewell());
        Moment {
            age: (now - self.born.unwrap_or(now)) as f32,
            haste: self.haste,
            leaving: leaving.or(bow.map(|ms| (ms, 1.0))),
            takes: self.takes,
            gives: self.gives,
            at: [self.body.x.at, self.body.y.at],
            turn: self.body.turn,
            alpha: if away { 0.0 } else { self.body.shown() },
            seed: self.number,
            scale,
            source,
            lively: 1.0,
            punch: Pose::REST,
            left: 1.0,
        }
    }

    /// How long it takes to leave, in milliseconds.
    fn farewell(&self) -> f32 {
        self.card.as_ref().map_or(0.0, |c| c.length(&self.look.motion.leave))
    }

    /// Whether nothing is left of it.
    fn has_left(&self, now: Now) -> bool {
        self.leaving.is_some_and(|_| match &self.card {
            Some(c) if self.born.is_some() => {
                let m = self.moment(now, 1.0, [1.0; 2]);
                m.leaving.is_some_and(|(ms, faster)| c.has_left(&self.look.motion, ms * faster))
            }
            _ => true,
        })
    }
}

/// The room next to the chat that the big cards take.
#[derive(Default)]
struct Strip {
    size: Spring,
    /// What it should be, and when it may get smaller, if it could.
    want: f32,
    until: Option<Now>,
}

impl Strip {
    /// `kept`: how long room that nobody needs stays free.
    fn go(&mut self, need: f32, kept: Now, now: Now, dt: f32, pull: Pull) -> bool {
        if need >= self.want || now >= *self.until.get_or_insert(now + kept) {
            (self.want, self.until) = (need, None);
        }
        self.size.go(self.want, dt, pull)
    }
}

/// The box behind the whole chat.
#[derive(Default)]
struct Panel {
    card: Option<Built>,
    /// Its upper left corner and its size.
    at: [f32; 2],
    size: [f32; 2],
    /// Where it begins and ends along the flow, and how much of it is to be seen: it comes with
    /// the first message and goes with the last one, unless it is meant to stay.
    ends: [Spring; 2],
    seen: Spring,
}

/// Something that is no message: it neither comes nor goes.
struct Still<'a> {
    at: [f32; 2],
    alpha: f32,
    idle: &'a [Idle],
    /// Decides what chance decides.
    seed: u32,
}

/// How long the box behind the chat takes to come and to go, in milliseconds.
const PANEL: f32 = 200.0;

/// How far something is from the edges of the source: across and down.
type Room2 = [f32; 2];

pub struct Stage {
    fonts: Arc<Mutex<Fonts>>,
    /// As it was given…
    given: Arc<Design>,
    /// …and with colours in the place of their names.
    design: Arc<Design>,
    looks: Looks,
    chat: Chat,
    size: [u32; 2],
    zoom: f32,
    parts: Parts,
    /// The platforms of the channels the engine knows, by their status.
    connected: HashMap<String, Platform>,
    /// They are all of the same one.
    sole: bool,

    atlas: Atlas,
    glyphs: Glyphs,
    pictures: Pictures,
    ramps: Ramps,

    people: People,
    messages: Vec<Actor>,
    /// Messages the chat still has and the stage has let go.
    done: HashMap<u64, Done>,
    arranger: Arranger,
    /// Counts the arrangements: every time the design, the zoom or the size of the source has changed where
    /// messages find room, it is another one.
    laid: u32,
    /// The design, the zoom or the size have changed, and the messages have not been arranged since.
    changed: bool,
    /// In the new arrangement there may be room for messages that had to go.
    reopened: bool,
    spots: Vec<Actor>,
    combos: Vec<(Actor, Combo)>,
    /// When the last few combos began.
    begun: VecDeque<Now>,
    /// When the messages of the last few seconds arrived.
    lately: VecDeque<Now>,
    top: Strip,
    bottom: Strip,
    bursts: Bursts,
    air: Option<Air>,
    show: Show,
    panel: Panel,
    /// Whether anybody is there, 0 to 1: some things come and go with the messages.
    company: Spring,
    /// How far the one message there is has gone out of the way of a big card on the same place.
    aside: Spring,
    layers: Vec<(usize, Built)>,
    layers_stale: bool,
    glass: bool,

    numbers: u32,
    seen: Option<u64>,
    last: Option<Now>,
    swept: Now,
    /// When the arrangement changes by itself.
    turn: Option<Now>,
    /// Everything has to be drawn anew, nothing glides to its place.
    jump: bool,
    redraw: bool,
    moving: bool,
    next_film: Option<Now>,
    marking: bool,
    tags: Vec<(Owner, Part)>,
    drawn: Vec<[[f32; 3]; 4]>,
    watch: Option<Watch>,

    /// Somebody changes the design: for the chat it is this moment until they are done.
    held: Option<Now>,
    /// How long the chat was held so far. In here it is that much earlier than outside.
    lag: Now,
    /// What has happened while it was held.
    missed: Vec<(String, Value)>,
    /// How much of what moves all the time is to be seen, 0 to 1.
    lively: Spring,
}

macro_rules! tools {
    ($stage:expr, $fonts:expr, $now:expr) => {
        &mut Tools {
            fonts: $fonts,
            // What bends the picture of the chat cannot bend what is behind it.
            glass: $stage.glass && lens::is_clear(&$stage.design.scene.lens),
            glyphs: &mut $stage.glyphs,
            atlas: &mut $stage.atlas,
            pictures: &mut $stage.pictures,
            ramps: &mut $stage.ramps,
            now: $now,
        }
    };
}

impl Stage {
    pub fn new(fonts: Arc<Mutex<Fonts>>) -> Stage {
        let design = Arc::new(Design::default());
        Stage {
            fonts,
            looks: Looks::new(design.clone()),
            given: design.clone(),
            design,
            chat: Chat::new(),
            size: [400, 600],
            zoom: 1.0,
            parts: Parts::All,
            connected: HashMap::new(),
            sole: false,
            atlas: Atlas::default(),
            glyphs: Glyphs::default(),
            pictures: Pictures::default(),
            ramps: Ramps::default(),
            people: People::default(),
            messages: Vec::new(),
            done: HashMap::new(),
            arranger: Arranger::default(),
            laid: 0,
            changed: false,
            reopened: false,
            spots: Vec::new(),
            combos: Vec::new(),
            begun: VecDeque::new(),
            lately: VecDeque::new(),
            top: Strip::default(),
            bottom: Strip::default(),
            bursts: Bursts::default(),
            air: None,
            show: Show::default(),
            panel: Panel::default(),
            company: Spring::default(),
            aside: Spring::default(),
            layers: Vec::new(),
            layers_stale: true,
            glass: false,
            numbers: 0,
            seen: None,
            last: None,
            swept: 0.0,
            turn: None,
            jump: true,
            redraw: true,
            moving: false,
            next_film: None,
            marking: false,
            tags: Vec::new(),
            drawn: Vec::new(),
            watch: None,
            held: None,
            lag: 0.0,
            missed: Vec::new(),
            lively: Spring::new(1.0),
        }
    }

    /// What time it is in the chat when it is `now` outside: what [`Stage::set_hold`] stops.
    fn time(&self, now: Now) -> Now {
        self.held.unwrap_or(now - self.lag)
    }

    // ---------------------------------------------------------------- settings

    pub fn set_design(&mut self, design: Arc<Design>, now: Now) {
        if design == self.given {
            return;
        }
        let now = self.time(now);
        self.people.set_looks(people::looks(&design.write()));
        let mut colored = design.colored();
        if design.flow.mirror {
            turn_round(&mut colored);
        }
        self.given = design;
        let design = Arc::new(colored);
        if design.flow.kind != self.design.flow.kind {
            self.laid += 1;
        }
        // The message on screen may have been switched on or off.
        self.seen = None;
        if design.scene.emotes.kind != self.design.scene.emotes.kind {
            self.show.clear();
        }
        self.looks = Looks::new(design.clone());
        self.design = design;
        let (flow, combo) = (&self.design.flow, &self.design.combo);
        // What goes by on its own is not pushed out by newer messages.
        let (most, life) = match flow.kind {
            _ if passes_by(flow) => (FLYING, 0.0),
            // Donations wait for their turn, and the time of a message begins when it is shown.
            FlowKind::Single => (FLYING, 0.0),
            FlowKind::Walk => (FLYING, flow.life),
            _ => (flow.max as usize, flow.life),
        };
        self.chat.set_limits(most, Now::from(life) * 1000.0, Now::from(combo.secs) * 1000.0, now);
        for a in &mut self.messages {
            a.look = self.looks.of(&a.line, Where::Chat);
            a.who = self.people.number(a.line.person);
            a.body.who = a.who;
        }
        for a in &mut self.spots {
            a.look = self.looks.of(&a.line, Where::Spot);
        }
        for (a, _) in &mut self.combos {
            a.look = self.looks.of(&a.line, Where::Combo);
        }
        self.changed = true;
        self.outdated();
    }

    pub fn set_options(&mut self, options: Options, now: Now) {
        self.chat.set_options(options, self.time(now));
    }

    /// How many minutes the local time is ahead of UTC.
    pub fn set_zone(&mut self, minutes: i32, now: Now) {
        self.chat.set_zone(minutes, self.time(now));
    }

    /// Messages for a preview, there for as long as there are no real ones.
    pub fn set_samples(&mut self, samples: Vec<Message>, now: Now) {
        self.chat.set_samples(samples, self.time(now));
    }

    pub fn set_parts(&mut self, parts: Parts) {
        if parts != self.parts {
            self.parts = parts;
            self.seen = None;
            (self.jump, self.redraw) = (true, true);
        }
    }

    pub fn size(&self) -> [u32; 2] {
        self.size
    }

    pub fn set_size(&mut self, size: [u32; 2]) {
        let size = size.map(|v| v.clamp(16, 8192));
        if size != self.size {
            self.size = size;
            (self.jump, self.changed) = (true, true);
            self.outdated();
        }
    }

    /// 1: lengths of the design are pixels.
    pub fn set_zoom(&mut self, zoom: f32) {
        let zoom = if zoom.is_finite() { zoom.clamp(0.1, 10.0) } else { 1.0 };
        if zoom != self.zoom {
            self.zoom = zoom;
            (self.jump, self.changed) = (true, true);
            self.outdated();
        }
    }

    /// Whether whoever draws the frames knows what is behind the chat and can put it out of focus
    /// ([`streamchat_draw::Glass`]). Boxes one can see through hide more of it otherwise.
    pub fn set_glass(&mut self, glass: bool) {
        if glass != self.glass {
            self.glass = glass;
            self.outdated();
        }
    }

    /// Every card has to be made again.
    fn outdated(&mut self) {
        let all = self.messages.iter_mut().chain(&mut self.spots).chain(self.combos.iter_mut().map(|c| &mut c.0));
        all.for_each(|a| a.stale = true);
        self.layers_stale = true;
        self.air = None;
        self.redraw = true;
    }

    // ---------------------------------------------------------------- what happens

    /// One of the engine's events.
    pub fn event(&mut self, name: &str, data: &Value, now: Now) {
        self.count_platforms(name, data);
        if matches!(name, "status" | "status-drop") {
            return;
        }
        // How the chat is to be shown is no news.
        if self.held.is_some() && !matches!(name, "settings" | "filters" | "me") {
            self.missed.push((name.to_string(), data.clone()));
            let too_many = self.missed.len().saturating_sub(MISSED);
            self.missed.drain(..too_many);
            return;
        }
        self.chat.event(name, data, self.time(now));
    }

    /// Keeps count of the platforms that channels are connected to. An address that is no channel does not
    /// count, nor does the program itself.
    fn count_platforms(&mut self, name: &str, data: &Value) {
        let one = |status: &Value| {
            let key = status["key"].as_str().filter(|key| !key.starts_with("app:") && !key.starts_with("bad:"))?;
            Some((key.to_string(), Platform::parse(status["platform"].as_str()?)?))
        };
        match name {
            "init" => match data["statuses"].as_array() {
                Some(all) => self.connected = all.iter().filter_map(one).collect(),
                None => return,
            },
            "status" => self.connected.extend(one(data)),
            "status-drop" => {
                self.connected.remove(data["key"].as_str().unwrap_or_default());
            }
            _ => return,
        }
        let mut all = self.connected.values();
        // Before the first channel is connected it is the same as with one.
        let sole = all.next().is_none_or(|first| all.all(|p| p == first));
        self.set_sole(sole);
    }

    /// Whether all messages come from one platform, so that its mark says nothing.
    pub fn set_sole(&mut self, sole: bool) {
        if sole != self.sole {
            self.sole = sole;
            self.outdated();
        }
    }

    /// Lets the chat stand still while somebody changes its design. Nothing comes, nothing goes and nothing
    /// moves; changes of the design show at once, and the message that somebody [watches](Watch) keeps its
    /// place, whatever they do to the others. When it is let go, life goes on where it had stopped, and what
    /// was written meanwhile stands there.
    pub fn set_hold(&mut self, on: bool, now: Now) {
        let time = self.time(now);
        match self.held {
            None if on => {
                self.follow(time);
                self.held = Some(time);
                let held = self.held_message();
                for a in self.messages.iter_mut().filter(|a| Some(a.key) == held && a.leaving.is_some()) {
                    (a.leaving, a.kept) = (None, true);
                    (a.body.leaving, a.body.dismissed) = (false, false);
                }
                let all = self.messages.iter_mut().chain(&mut self.spots);
                all.chain(self.combos.iter_mut().map(|c| &mut c.0)).for_each(|a| a.come_to_rest(time));
                self.lively.jump(0.0);
                self.bursts.clear();
            }
            Some(since) if !on => {
                (self.held, self.lag) = (None, now - since);
                let missed = std::mem::take(&mut self.missed);
                missed.iter().for_each(|(name, data)| self.chat.event(name, data, since));
                // Whoever was only kept for the time being goes now, and nobody throws the emotes of minutes.
                self.seen = None;
                self.chat.take_emotes();
                self.follow(since);
                let passes = passes_by(&self.design.flow);
                for a in self.messages.iter_mut().filter(|a| a.born.is_none()) {
                    (a.old, a.body.old) = (true, true);
                    if passes {
                        // They would have come and gone by now.
                        self.done.insert(a.key, Done { laid: self.laid, number: a.number });
                    }
                }
                self.messages.retain(|a| a.born.is_some() || !passes);
            }
            _ => return,
        }
        self.redraw = true;
    }

    /// Somebody looks at it again: whatever came in the meantime just stands there, and what was
    /// about to leave is gone.
    pub fn wake(&mut self, now: Now) {
        if self.held.is_some() {
            // There has been no meantime.
            self.redraw = true;
            return;
        }
        let now = self.time(now);
        self.chat.tick(now);
        self.follow(now);
        // The chat may still have those that made way for others. They do not come back.
        let done = |a: &Actor| (a.key, Done { laid: self.laid, number: a.number });
        self.done.extend(self.messages.iter().filter(|a| a.leaving.is_some()).map(done));
        self.messages.retain(|a| a.leaving.is_none());
        self.spots.retain(|a| a.leaving.is_none());
        self.combos.retain(|(a, _)| a.leaving.is_none());
        for a in self.messages.iter_mut().chain(&mut self.spots).chain(self.combos.iter_mut().map(|c| &mut c.0)) {
            (a.old, a.body.old) = (true, true);
            if a.born.is_some() {
                a.begins(now);
            }
        }
        self.last = None;
        self.bursts.clear();
        self.show.clear();
        (self.jump, self.redraw) = (true, true);
    }

    /// Lets all messages arrive once more, one after another: to see what a movement looks like.
    pub fn replay(&mut self, now: Now) {
        let now = self.time(now);
        let all = self.messages.iter_mut().chain(&mut self.spots).chain(self.combos.iter_mut().map(|c| &mut c.0));
        all.for_each(|a| a.bows = None);
        let standing = self.messages.iter_mut().filter(|a| a.leaving.is_none() && a.born.is_some());
        for (i, a) in standing.rev().take(12).enumerate() {
            a.old = false;
            a.born = Some(now + 60.0 + (11 - i.min(11)) as Now * 70.0);
        }
        for a in self.spots.iter_mut().chain(self.combos.iter_mut().map(|c| &mut c.0)) {
            if a.leaving.is_none() && a.born.is_some() {
                (a.old, a.born) = (false, Some(now + 60.0));
            }
        }
        self.redraw = true;
    }

    /// Lets all messages leave, the oldest first, and come back: to see what a movement looks like.
    /// Nobody loses the place, and the chat forgets nothing.
    pub fn farewell(&mut self, now: Now) {
        let now = self.time(now);
        let there = |a: &&mut Actor| a.leaving.is_none() && a.born.is_some();
        // Nobody waits for those who cannot be seen.
        let near: Vec<bool> = self.messages.iter().map(|a| self.near(a, 0.0)).collect();
        let mut seen = 0;
        for (a, near) in self.messages.iter_mut().zip(near).filter(|(a, _)| there(a)) {
            a.come_to_rest(now);
            a.bows = Some(now + 60.0 + Now::from(seen.min(12)) * 90.0);
            seen += u32::from(near);
        }
        for a in self.spots.iter_mut().chain(self.combos.iter_mut().map(|c| &mut c.0)).filter(there) {
            a.come_to_rest(now);
            a.bows = Some(now + 60.0);
        }
        self.redraw = true;
    }

    /// Those who have shown how they leave come back, all of them together.
    fn come_back(&mut self, now: Now) {
        let all = || self.messages.iter().chain(&self.spots).chain(self.combos.iter().map(|c| &c.0));
        let last = all()
            .filter_map(|a| Some(a.bows? + Now::from(a.farewell())))
            .fold(None, |m, t| Some(t.max(m.unwrap_or(t))));
        if last.is_none_or(|t| now < t + EMPTY) {
            return;
        }
        let all = self.messages.iter_mut().chain(&mut self.spots).chain(self.combos.iter_mut().map(|c| &mut c.0));
        for a in all.filter(|a| a.bows.is_some()) {
            (a.bows, a.old, a.haste, a.born) = (None, false, 1.0, Some(now));
        }
    }

    // ---------------------------------------------------------------- pictures

    /// Pictures somebody has to bring; each is asked for once, and again after [`Stage::lost`].
    pub fn take_wants(&mut self) -> Vec<Want> {
        self.pictures.take_wants()
    }

    /// Pictures that were asked for and are not needed any more, whether they have come or not.
    pub fn take_unwanted(&mut self) -> Vec<PictureId> {
        self.pictures.take_unwanted()
    }

    /// Frames of premultiplied RGBA and when each of them ends, in milliseconds. A better version
    /// of the picture may come later, also after it was said that there is none.
    pub fn picture(&mut self, id: PictureId, size: [u32; 2], frames: &[Vec<u8>], ends: &[u32]) {
        let other = self.pictures.here(id, size, frames, ends, &mut self.atlas);
        self.settled(id, other);
    }

    /// There is no such picture, or not now.
    pub fn no_picture(&mut self, id: PictureId) {
        self.pictures.failed(id);
        self.settled(id, false);
    }

    /// Whoever draws the frames has lost all textures. Everything is sent again, and every picture
    /// has to be brought again.
    pub fn lost(&mut self, now: Now) {
        let now = self.time(now);
        self.atlas.forget();
        self.glyphs.lost();
        self.ramps.lost(&mut self.atlas);
        self.bursts.forget();
        self.pictures.lost(now);
        self.outdated();
    }

    /// `other`: it has other proportions than before.
    fn settled(&mut self, id: PictureId, other: bool) {
        let concerned = |c: &Built| c.open.contains(&id) || (other && c.pictures.contains(&id));
        let all = self.messages.iter_mut().chain(&mut self.spots).chain(self.combos.iter_mut().map(|c| &mut c.0));
        for a in all {
            a.stale |= a.card.as_ref().is_some_and(concerned);
        }
        self.layers_stale |= self.layers.iter().map(|l| &l.1).chain(&self.panel.card).any(concerned);
        self.redraw = true;
    }

    // ---------------------------------------------------------------- a picture

    /// Writes down what is to be seen now. Returns false when that is the same as last time:
    /// then only [`Frame::loads`] counts.
    pub fn frame(&mut self, now: Now, out: &mut Frame) -> bool {
        let now = self.time(now);
        let dt = self.last.map_or(0.0, |last| ((now - last) / 1000.0).clamp(0.0, 0.1) as f32);
        self.last = Some(now);
        self.chat.tick(now);
        self.follow(now);
        self.make(now);
        let mut moving = self.arrange(now, dt);
        for _ in 0..ROUNDS {
            let reopened = std::mem::take(&mut self.reopened);
            if reopened {
                self.follow(now);
            }
            // When a message has no room any more, the next one by the same person takes over the name.
            if !self.join() && !reopened {
                break;
            }
            self.make(now);
            moving |= self.arrange(now, 0.0);
        }
        self.launch(now);
        self.come_back(now);
        moving |= self.moves(now);
        let film = self.next_film.is_some_and(|t| now >= t);
        out.loads.clear();
        let draw = moving || self.moving || self.redraw || film;
        if draw {
            // Whatever flies looks different in the next picture.
            let flying = self.paint(now, out);
            self.redraw = flying && self.held.is_none();
            self.tell_watcher();
        }
        self.moving = moving && self.held.is_none();
        self.jump = false;
        self.sweep(now);
        self.atlas.take_loads(&mut out.loads);
        draw
    }

    /// When there will be something new to see, unless an event comes before. Nothing: only then.
    pub fn next_change(&self, now: Now) -> Option<Now> {
        if self.moving || self.redraw {
            return Some(now);
        }
        if self.held.is_some() {
            return None;
        }
        let now = self.time(now);
        // Somebody waits for a picture and then for no longer.
        let patience = self.messages.iter().any(|a| a.card.is_none()).then_some(now + 30.0);
        let strips = [&self.top, &self.bottom].into_iter().filter_map(|s| s.until);
        [self.chat.next_change(), self.next_film, patience, self.turn]
            .into_iter()
            .flatten()
            .chain(strips)
            .reduce(Now::min)
            .map(|time| time + self.lag)
    }

    fn scale(&self) -> f32 {
        self.zoom
    }

    fn next_number(&mut self) -> u32 {
        self.numbers = self.numbers.wrapping_add(1);
        self.numbers
    }

    /// Lets emotes go their own way, if the design has one for them, as those of new messages do.
    pub fn throw<'a>(&mut self, emotes: impl Iterator<Item = &'a Arc<str>>, now: Now) {
        let mut emotes = emotes.peekable();
        if emotes.peek().is_none() || self.design.scene.emotes.kind == ShowKind::None {
            return;
        }
        let fonts = self.fonts.clone();
        let mut fonts = fonts.lock().unwrap_or_else(PoisonError::into_inner);
        let scale = self.scale();
        let t = tools!(self, &mut fonts, now);
        emotes.for_each(|url| self.show.add(url, &self.design.scene.emotes, scale, t));
        self.redraw = true;
    }

    /// Takes over what has changed in the chat.
    fn follow(&mut self, now: Now) {
        let gone: HashMap<u64, Gone> = self.chat.take_gone().into_iter().collect();
        let emotes = self.chat.take_emotes();
        self.throw(emotes.iter().map(|p| &p.url), now);
        if self.seen == Some(self.chat.changes()) && gone.is_empty() {
            return;
        }
        self.seen = Some(self.chat.changes());
        self.redraw = true;
        self.follow_messages(&gone, now);
        self.follow_spot(&gone, now);
        self.follow_combos(&gone, now);
    }

    fn follow_messages(&mut self, gone: &HashMap<u64, Gone>, now: Now) {
        let standing: Vec<_> = self.chat.standing().to_vec();
        let keys: HashSet<u64> = standing.iter().map(|s| s.key).collect();
        self.done.retain(|k, _| keys.contains(k));
        let mut old: Vec<Option<Actor>> = std::mem::take(&mut self.messages).into_iter().map(Some).collect();
        let places: HashMap<u64, usize> = old.iter().flatten().enumerate().map(|(i, a)| (a.key, i)).collect();
        let mut out = Vec::with_capacity(standing.len() + 4);
        let mut next = 0;
        for s in &standing {
            let look = self.looks.of(&s.line, Where::Chat);
            match places.get(&s.key) {
                Some(&i) => {
                    // What has left the chat keeps its place between the others.
                    for a in &mut old[next.min(i)..i] {
                        if a.as_ref().is_some_and(|a| !keys.contains(&a.key)) {
                            out.extend(a.take());
                        }
                    }
                    next = next.max(i + 1);
                    if let Some(mut a) = old[i].take() {
                        a.update(&s.line, look, s.count, s.version);
                        out.push(a);
                    }
                }
                None if self.done.get(&s.key).is_some_and(|done| done.laid == self.laid) => {}
                None => {
                    // Whoever saw it go does not want to see it arrive once more.
                    let done = self.done.remove(&s.key);
                    let old = s.old || done.is_some();
                    let number = done.map(|done| done.number).unwrap_or_else(|| self.next_number());
                    let who = self.people.number(s.line.person);
                    let mut a = Actor::new(s.key, &s.line, look, number, who, old);
                    (a.count, a.version, a.body.stays) = (s.count, s.version, s.sample);
                    out.push(a);
                }
            }
        }
        out.extend(old.into_iter().flatten());
        // Those on their way across the source go on, whether the chat remembers them or not.
        let free = passes_by(&self.design.flow);
        let held = self.held_message();
        for a in out.iter_mut().filter(|a| !keys.contains(&a.key) && a.leaving.is_none()) {
            let why = gone.get(&a.key).copied();
            // There may be no room for it in the new design, but somebody is at work on it.
            if held == Some(a.key) && why != Some(Gone::Removed) {
                a.kept = true;
                continue;
            }
            let why = why.or(a.kept.then_some(Gone::Pushed));
            // Unless a moderator takes them away.
            if a.loose && why != Some(Gone::Removed) {
                continue;
            }
            let why = why.unwrap_or(Gone::Removed);
            if free && why != Gone::Removed && a.body.placed {
                a.loose = true;
            } else {
                a.leaves(now, why);
            }
        }
        if out.len() > FLYING * 2 {
            out.drain(..out.len() - FLYING * 2);
        }
        self.messages = out;
        self.join();
    }

    /// Finds out who wrote several messages in a row. Returns whether a card has to be made anew.
    fn join(&mut self) -> bool {
        let wanted = self.design.card.join && self.design.flow.kind == FlowKind::Column;
        // The name stands on the upper one, whichever of them is the older.
        let down = self.design.flow.from != crate::design::Side::Top;
        let plain = |a: &Actor| a.count == 1 && a.line.event.is_none() && a.line.mention.is_none();
        let here: Vec<usize> = (0..self.messages.len()).filter(|i| self.messages[*i].leaving.is_none()).collect();
        let mut followed = vec![false; self.messages.len()];
        let mut changed = false;
        for (n, &i) in here.iter().enumerate() {
            let above = if down { n.checked_sub(1) } else { Some(n + 1) }.and_then(|k| here.get(k).copied());
            let above = above.filter(|k| {
                let (a, b) = (&self.messages[i], &self.messages[*k]);
                // The name has to be where it can be seen.
                let seen = b.body.inside || !b.body.placed || !a.body.placed;
                wanted && seen && plain(a) && plain(b) && a.line.person == b.line.person
            });
            if let Some(k) = above {
                followed[k] = true;
            }
            let (joined, a) = (above.is_some(), &mut self.messages[i]);
            if a.joined != joined {
                (a.joined, a.body.joined, a.stale) = (joined, joined, true);
                changed = true;
            }
        }
        // One that leaves keeps the form it had.
        for (a, followed) in self.messages.iter_mut().zip(followed).filter(|(a, _)| a.leaving.is_none()) {
            if a.followed != followed {
                (a.followed, a.stale) = (followed, true);
                changed = true;
            }
        }
        changed
    }

    fn follow_spot(&mut self, gone: &HashMap<u64, Gone>, now: Now) {
        let spot = self.chat.spot().filter(|_| self.design.spot.on).cloned();
        let key = spot.as_ref().map(|s| s.key);
        for a in self.spots.iter_mut().filter(|a| Some(a.key) != key) {
            a.leaves(now, gone.get(&a.key).copied().unwrap_or(Gone::Expired));
        }
        let Some(s) = spot else { return };
        let look = self.looks.of(&s.line, Where::Spot);
        match self.spots.iter_mut().find(|a| a.key == s.key) {
            Some(a) if !Arc::ptr_eq(&a.line, &s.line) => {
                (a.line, a.look, a.stale) = (s.line.clone(), look, true);
            }
            Some(_) => {}
            None => {
                let (number, who) = (self.next_number(), self.people.number(s.line.person));
                self.spots.push(Actor::new(s.key, &s.line, look, number, who, now - s.since > 2000.0));
            }
        }
    }

    fn follow_combos(&mut self, gone: &HashMap<u64, Gone>, now: Now) {
        let shown = if self.parts == Parts::Spot { &[] } else { self.chat.combos() };
        let combos: Vec<Combo> = shown.to_vec();
        for (a, _) in self.combos.iter_mut().filter(|(a, _)| combos.iter().all(|c| c.key != a.key)) {
            a.leaves(now, gone.get(&a.key).copied().unwrap_or(Gone::Expired));
        }
        for c in combos {
            let look = self.looks.of(&c.line, Where::Combo);
            match self.combos.iter_mut().find(|(a, _)| a.key == c.key) {
                Some((a, known)) => {
                    a.update(&c.line, look, 1, c.version);
                    *known = c;
                }
                None => {
                    let number = self.next_number();
                    let mut a = Actor::new(c.key, &c.line, look, number, number, now - c.hit > 2000.0);
                    a.version = c.version;
                    self.combos.push((a, c));
                    self.begun.push_back(now);
                }
            }
        }
    }

    /// Makes the cards that are missing or out of date.
    fn make(&mut self, now: Now) {
        if self.glyphs.too_many(&self.atlas) || self.ramps.full() {
            self.glyphs.forget(&mut self.atlas);
            self.ramps.forget();
            self.bursts.forget();
            self.air = None;
            self.layers_stale = true;
        }
        let epoch = self.glyphs.epoch;
        let needed = |a: &Actor| a.stale || a.card.as_ref().is_none_or(|c| c.epoch != epoch);
        let airless = self.air.is_none() && self.design.scene.air.kind != AirKind::None;
        let some = self.layers_stale
            || airless
            || self.messages.iter().any(needed)
            || self.spots.iter().any(needed)
            || self.combos.iter().any(|(a, _)| needed(a));
        if !some {
            return;
        }
        let fonts = self.fonts.clone();
        let mut fonts = fonts.lock().unwrap_or_else(PoisonError::into_inner);
        let scale = self.scale();
        let design = self.design.clone();
        if airless {
            self.air = Some(Air::new(&design.scene.air, scale, tools!(self, &mut fonts, now)));
        }
        let source = self.size.map(|v| v as f32);
        let inset = self.inset();
        let inner = source[0] - 2.0 * inset[0];
        // The big cards stand outside of a box that is only as long as the chat.
        let outer = self.outside();
        // One that takes no room from the chat may be as high as the source.
        let big = |room: Room| {
            if room == Room::Over { source[1] - 2.0 * outer[1] } else { source[1] * MOST_ROOM }
        };
        let beside = if outer[0] < inset[0] { outer[0] } else { source[0] };
        let open = !design.scene.panel.on;
        let panel = card::lights(&design.scene.panel);
        let free = if open { self.margin() } else { self.padding()[0] };
        let narrow = needs_narrow(&design.flow);
        // What flies by does not have to fit into the source.
        let width = if passes_by(&design.flow) && narrow && design.flow.width >= 100.0 {
            source[0].max(source[1]) * 8.0
        } else {
            let (plan, avatar) = (design.card.plan, &design.card.avatar);
            let least = NARROW + if plan == Plan::Side { avatar.size + avatar.gap } else { 0.0 };
            (inner * design.flow.width / 100.0).max((least * scale).min(inner)).max(40.0)
        };
        let mut most = [width, source[1] - 2.0 * inset[1]];
        if design.flow.kind == FlowKind::Orbit {
            // Those who come back on the other side of the picture need room, too.
            let gap = design.flow.gap.max(0.0) * scale;
            let half = [0, 1].map(|a| ((source[a] - 2.0 * inset[a] - gap) / 2.0).floor().max(40.0));
            most = [most[0].min(half[0]), most[1].min(half[1])];
        }
        let mut waiting = 0;
        let sole = self.sole;
        for a in &mut self.messages {
            if needed(a) && !(a.leaving.is_some() && a.card.is_none()) {
                a.body.align = own_side(&design.flow, a.look.card.stand);
                let order = Order {
                    line: &a.line,
                    card: &a.look.card,
                    count: a.count,
                    number: a.number,
                    who: a.who,
                    scale,
                    width: most[0],
                    high: most[1],
                    hug: narrow,
                    apart: a.look.apart,
                    patient: a.card.is_none(),
                    right: stands_right(&design.flow, a.body.align, a.number, a.who),
                    joined: a.joined,
                    followed: a.followed,
                    sole,
                    open,
                    panel,
                    free,
                    counter: None,
                };
                adopt(a, card::build(tools!(self, &mut fonts, now), &order));
                // Nothing overtakes a message that waits for its pictures, see `arrange`. But those behind it
                // ask for theirs, so that all of them wait at the same time.
                waiting += u32::from(a.card.is_none());
                if waiting >= WAITING {
                    break;
                }
            }
        }
        for a in self.spots.iter_mut().filter(|a| needed(a)) {
            let order = Order {
                line: &a.line,
                card: &a.look.card,
                count: 1,
                number: a.number,
                who: a.who,
                scale: scale * design.spot.size / 100.0,
                width: (source[0] - 2.0 * outer[0]).max(40.0),
                high: big(design.spot.room),
                hug: false,
                apart: a.look.apart,
                patient: a.card.is_none(),
                right: design.flow.mirror,
                joined: false,
                followed: false,
                sole,
                open: true,
                panel: None,
                free: free.min(beside),
                counter: None,
            };
            adopt(a, card::build(tools!(self, &mut fonts, now), &order));
        }
        for (a, c) in self.combos.iter_mut().filter(|(a, _)| needed(a)) {
            let tier = usize::from(c.tier.clamp(1, 4)) - 1;
            let order = Order {
                line: &a.line,
                card: &a.look.card,
                count: 1,
                number: a.number,
                who: a.who,
                scale: scale * design.combo.size / 100.0,
                width: (source[0] - 2.0 * outer[0]).max(40.0),
                high: big(design.combo.room),
                hug: false,
                apart: a.look.apart,
                patient: a.card.is_none(),
                right: design.flow.mirror,
                joined: false,
                followed: false,
                sole,
                open: true,
                panel: None,
                free: free.min(beside),
                counter: Some(Counter {
                    count: c.count,
                    face: &design.combo.count,
                    color: (design.combo.tiers && tier > 0).then(|| TIERS[tier]),
                    bar: design.combo.bar,
                }),
            };
            adopt(a, card::build(tools!(self, &mut fonts, now), &order));
        }
        if self.layers_stale {
            self.layers_stale = false;
            self.layers.clear();
            self.panel.card = None;
            let font = &design.card.text.face.font;
            for (i, l) in design.scene.layers.iter().enumerate().filter(|(_, l)| l.on) {
                let built = card::build_layer(tools!(self, &mut fonts, now), l, font, source, scale, i as u32 + 1);
                self.layers.push((i, built));
            }
        }
        self.redraw = true;
    }

    /// How far the box behind the chat stays away from the edges of the source: there has to be
    /// room for its shadow and its glow.
    fn margin(&self) -> f32 {
        let p = &self.design.scene.panel;
        let pad = self.design.flow.pad;
        if !p.on {
            return pad * self.scale();
        }
        let shadow =
            if p.shadow.alpha > 0.0 { p.shadow.blur * 1.2 + p.shadow.x.abs().max(p.shadow.y.abs()) } else { 0.0 };
        let glow = if p.glow.power > 0.0 { p.glow.size * 1.1 } else { 0.0 };
        pad.max(shadow).max(glow) * self.scale()
    }

    /// How far the messages stay away from the edges of the box behind them.
    fn padding(&self) -> Room2 {
        let p = &self.design.scene.panel;
        if p.on { [p.pad_x, p.pad_y].map(|v| (v + p.border) * self.scale()) } else { [0.0; 2] }
    }

    /// How far they stay away from the edges of the source.
    fn inset(&self) -> Room2 {
        self.padding().map(|v| v + self.margin())
    }

    /// The same for the big cards.
    fn outside(&self) -> Room2 {
        if self.hugs().is_some() { [self.margin(); 2] } else { self.inset() }
    }

    /// The distance between the chat and the big cards.
    fn between(&self) -> f32 {
        let least = if self.hugs().is_some() { 8.0 } else { 4.0 };
        self.design.flow.gap.max(least) * self.scale()
    }

    /// Whether the box behind the chat is only as long as the chat is right now, and along which
    /// axis. One with a picture is not: the picture would grow and shrink.
    fn hugs(&self) -> Option<usize> {
        let p = &self.design.scene.panel;
        if p.fit != Wide::Hug || !p.image.is_empty() {
            return None;
        }
        match self.design.flow.kind {
            FlowKind::Column => Some(1),
            FlowKind::Row => Some(0),
            _ => None,
        }
    }

    /// Whether there is a message, or a big card.
    fn somebody(&self) -> bool {
        let there = |a: &Actor| a.card.is_some() && a.leaving.is_none();
        self.parts.chat() && self.messages.iter().any(there)
            || self.parts != Parts::Chat && (self.spots.iter().any(there) || self.combos.iter().any(|(a, _)| there(a)))
    }

    /// Puts the box behind the chat around it. Returns whether it is still on its way.
    fn enclose(&mut self, now: Now, dt: f32, pull: Pull) -> bool {
        let design = self.design.clone();
        let frame = &design.scene.panel;
        if !frame.on || !self.parts.chat() || design.scene.emotes.alone {
            self.panel = Panel::default();
            return false;
        }
        let [w, h] = self.size.map(|v| v as f32);
        let (margin, padding) = (self.margin(), self.padding());
        let mut rect = [margin, margin, w - margin, h - margin];
        if self.hugs().is_some() {
            // The big cards stand outside of it.
            (rect[1], rect[3]) = (rect[1] + self.strip_at(true), rect[3] - self.strip_at(false));
        }
        let mut moving = false;
        let quick = quick(pull);
        match self.hugs() {
            Some(axis) => {
                let p = &mut self.panel;
                if let Some([from, to]) = self.arranger.extent {
                    let to = [(from - padding[axis]).max(rect[axis]), (to + padding[axis]).min(rect[axis + 2])];
                    if p.seen.at <= 0.01 {
                        p.ends = to.map(Spring::new);
                    }
                    moving |= p.ends[0].go(to[0], dt, pull);
                    moving |= p.ends[1].go(to[1], dt, pull);
                    moving |= p.seen.go(1.0, dt, quick);
                } else {
                    moving |= p.seen.go(0.0, dt, quick);
                }
                rect[axis] = p.ends[0].at.max(rect[axis]).round();
                rect[axis + 2] = p.ends[1].at.min(rect[axis + 2]).round();
            }
            None => {
                let to = if design.scene.keep || self.somebody() { 1.0 } else { 0.0 };
                moving |= self.panel.seen.go(to, dt, quick);
            }
        }
        let size = [rect[2] - rect[0], rect[3] - rect[1]].map(|v| v.max(1.0));
        if self.panel.card.is_none() || size != self.panel.size {
            let layer = Layer { kind: LayerKind::Frame, w: 100.0, h: 100.0, frame: frame.clone(), ..Layer::default() };
            let fonts = self.fonts.clone();
            let mut fonts = fonts.lock().unwrap_or_else(PoisonError::into_inner);
            let font = &design.card.text.face.font;
            let scale = self.scale();
            self.panel.card = Some(card::build_layer(tools!(self, &mut fonts, now), &layer, font, size, scale, 0));
            self.redraw = true;
        }
        (self.panel.at, self.panel.size) = ([rect[0], rect[1]], size);
        moving
    }

    /// Finds everyone's place. Returns whether something is still on its way there.
    fn arrange(&mut self, now: Now, dt: f32) -> bool {
        let design = self.design.clone();
        let (flow, scale) = (&design.flow, self.scale());
        let [w, h] = self.size.map(|v| v as f32);
        let pull = if self.jump || self.held.is_some() {
            Pull::AT_ONCE
        } else {
            Pull::new(design.motion.shift, design.motion.shift_ease)
        };
        let (inset, pad) = (self.inset(), self.outside());
        let gap = self.between();
        let still = self.held.is_some();
        let mut moving = self.lively.go(if still { 0.0 } else { 1.0 }, dt, Pull::new(LIVELY, Ease::Smooth));
        moving |= self.company.go(if self.somebody() { 1.0 } else { 0.0 }, dt, quick(pull));

        // The big cards first: they decide how much room is left.
        let cards = self.parts != Parts::Chat;
        for list in [true, false] {
            let gone = |a: &Actor| a.has_left(now) || still && a.leaving.is_some();
            if list { self.spots.retain(|a| !gone(a)) } else { self.combos.retain(|(a, _)| !gone(a)) }
        }
        let row = |at: Place| place(at)[1];
        let high = |a: &Actor| a.card.as_ref().filter(|_| a.leaving.is_none()).map_or(0.0, |c| c.size[1] + gap);
        let spot_high: f32 = self.spots.iter().map(high).fold(0.0, f32::max);
        let combos_high: f32 = self.combos.iter().map(|(a, _)| high(a)).sum();
        let mut need = [0.0f32; 2];
        let mut fixed = [0.0f32; 2];
        for (at, room, space, high) in [
            (design.spot.at, design.spot.room, design.spot.space, spot_high),
            (design.combo.at, design.combo.room, design.combo.space, combos_high),
        ] {
            let end = match row(at) {
                0.0 => 0,
                1.0 => 1,
                _ => continue,
            };
            match room {
                Room::Push => need[end] += high,
                Room::Reserve => fixed[end] += h * space / 100.0,
                Room::Over => {}
            }
        }
        if !cards {
            (need, fixed) = ([0.0; 2], [0.0; 2]);
        }
        let most = h * MOST_ROOM;
        while self.begun.front().is_some_and(|t| now - t > BUSY) {
            self.begun.pop_front();
        }
        let kept = if self.begun.len() >= 3 { ROOM_KEPT_BUSY } else { ROOM_KEPT };
        moving |= self.top.go(need[0].min(most), kept, now, dt, pull);
        moving |= self.bottom.go(need[1].min(most), kept, now, dt, pull);
        if self.jump {
            self.top.size.jump(self.top.want);
            self.bottom.size.jump(self.bottom.want);
        }

        // Side by side they stand on the same level, otherwise the message on screen is the outermost
        // at the top and next to the chat at the bottom.
        let across = |wide: f32, at: Place| {
            let x = pad[0] + ((w - 2.0 * pad[0] - wide) * place(at)[0]).max(0.0);
            [x, x + wide]
        };
        let wide = |a: &Actor| a.card.as_ref().filter(|_| a.leaving.is_none()).map(|c| c.size[0]);
        let widest = |list: &mut dyn Iterator<Item = &Actor>, at: Place| {
            list.filter_map(wide).reduce(f32::max).map(|v| across(v, at))
        };
        let spot = widest(&mut self.spots.iter(), design.spot.at);
        let combos = widest(&mut self.combos.iter().map(|c| &c.0), design.combo.at);
        let (spot_row, row) = (place(design.spot.at)[1], place(design.combo.at)[1]);
        let meet = spot_row == row && matches!((spot, combos), (Some(s), Some(c)) if s[0] < c[1] && c[0] < s[1]);
        for a in &mut self.spots {
            let Some(size) = a.card.as_ref().map(|c| c.size) else { continue };
            let y = match spot_row {
                0.0 => pad[1],
                1.0 => h - pad[1] - size[1] - if meet { combos_high } else { 0.0 },
                _ => (h - size[1]) / 2.0,
            };
            // Whatever pushes it, it stays in the picture.
            let y = y.min(h - pad[1] - size[1]).max(pad[1]);
            moving |= settle(a, [across(size[0], design.spot.at)[0], y], dt, pull, now);
        }
        let total: f32 = combos_high - if combos_high > 0.0 { gap } else { 0.0 };
        let mut y = match row {
            0.0 => pad[1] + if meet { spot_high } else { 0.0 },
            1.0 => h - pad[1] - total,
            // In the middle the message on screen has the place, and they stand below it.
            _ if meet => (h + spot_high) / 2.0,
            _ => (h - total) / 2.0,
        };
        for (a, _) in &mut self.combos {
            let Some(size) = a.card.as_ref().map(|c| c.size) else { continue };
            if a.leaving.is_some() {
                // It fades where it stood; the others close up over it.
                continue;
            }
            moving |= settle(a, [across(size[0], design.combo.at)[0], y], dt, pull, now);
            y += size[1] + gap;
        }

        // Then the messages.
        let [across, along] = inset;
        let area =
            [across, along + self.top.size.at + fixed[0], w - across, h - along - self.bottom.size.at - fixed[1]];
        // Where messages fade out little by little, all of them stay.
        let scene = &design.scene;
        let fades = [scene.fade_left, scene.fade_top, scene.fade_right, scene.fade_bottom];
        let whole = flow.whole && fades[far_edge(flow)] == 0.0;
        let covered = cards && design.spot.at == flow.at && self.spots.iter().any(|a| a.leaving.is_none());
        let hidden = covered && flow.kind == FlowKind::Single;
        moving |= self.aside.go(if hidden { 1.0 } else { 0.0 }, dt, quick(pull));
        let space = Space { area, scale, dt, pull, whole, paused: covered, still, held: self.held_message() };
        let given = self.retire(now);
        if !self.parts.chat() {
            self.turn = None;
            self.enclose(now, dt, pull);
            return moving;
        }
        let ready = self.messages.iter().position(|a| a.card.is_none()).unwrap_or(self.messages.len());
        let mut bodies: Vec<Body> = Vec::with_capacity(ready);
        let one = flow.kind == FlowKind::Single;
        // Nobody new comes in while the chat is held.
        let takes_part = |a: &Actor| !still || a.old || a.body.placed;
        for a in self.messages[..ready].iter_mut().filter(|a| takes_part(a)) {
            if let Some(c) = &a.card {
                a.body.size = c.size;
                a.body.age = ((now - a.shown) / 1000.0) as f32;
                if one && !a.body.placed {
                    a.body.need = a.time();
                }
                bodies.push(a.body.clone());
            }
        }
        let jump = self.jump
            && !still
            && !matches!(flow.kind, FlowKind::Fall | FlowKind::Free | FlowKind::Run | FlowKind::Lanes);
        if jump {
            bodies.iter_mut().filter(|b| !b.leaving).for_each(|b| b.placed = false);
            bodies.iter_mut().for_each(|b| b.old = true);
        }
        moving |= self.arranger.arrange(&mut bodies, flow, &space);
        if self.changed {
            if self.arranger.anew && !passes_by(flow) {
                self.laid += 1;
                self.reopen();
            }
            self.changed = self.messages.iter().any(|a| a.stale);
        }
        self.turn = self.arranger.until.map(|s| now + Now::from(s) * 1000.0);
        moving |= self.enclose(now, dt, pull);
        while self.lately.front().is_some_and(|t| now - t > LATELY) {
            self.lately.pop_front();
        }
        let queue = one && bodies.iter().any(|b| b.waiting);
        // Where messages push each other away, a slow arrival ends before too many others follow.
        let pushed = matches!(flow.kind, FlowKind::Column | FlowKind::Row);
        let mut arrived = Vec::new();
        for (a, mut b) in self.messages[..ready].iter_mut().filter(|a| takes_part(a)).zip(bodies) {
            // Somebody who walks about already does not come in again with the next message.
            a.old |= b.old && !jump;
            b.old = a.old;
            a.body = b;
            if a.body.placed && !a.body.waiting && a.born.is_none() {
                a.begins(now);
                a.takes = given;
                if !a.old {
                    arrived.push(a.key);
                    self.lately.push_back(now);
                    let long = a.card.as_ref().map_or(0.0, |c| c.length(&a.look.motion.arrive));
                    let each = LATELY as f32 / self.lately.len() as f32;
                    a.haste = if pushed { (long / (each * 1.5).max(120.0)).max(1.0) } else { 1.0 };
                }
            }
            if a.body.dismissed {
                a.gives |= queue && a.leaving.is_none();
                if a.leaving.is_none() {
                    a.laid = self.laid;
                }
                a.leaves(now, Gone::Pushed);
            }
        }
        if still {
            // Nobody waits for them to leave.
            self.retire(now);
        }
        self.burst(&arrived, now);
        moving || !arrived.is_empty()
    }

    /// Lets go of those that are gone. Returns whether one of them has given its place to the next one.
    fn retire(&mut self, now: Now) -> bool {
        let still = self.held.is_some();
        let (mut given, mut reopen) = (false, false);
        self.messages.retain(|a| {
            let left = a.body.out || a.leaving.is_some() && (still || a.has_left(now));
            if left {
                given |= a.gives;
                let laid = if a.leaving.is_some() { a.laid } else { self.laid };
                self.done.insert(a.key, Done { laid, number: a.number });
                // While it was leaving, the arrangement has become another one.
                reopen |= laid != self.laid;
            }
            !left
        });
        if reopen {
            self.reopen();
        }
        given
    }

    /// Lets messages that had to go look once more whether there is room for them.
    fn reopen(&mut self) {
        if self.done.values().any(|done| done.laid != self.laid) {
            (self.reopened, self.seen) = (true, None);
        }
    }

    /// The message that somebody is at work on while the chat is held.
    fn held_message(&self) -> Option<u64> {
        self.held?;
        match self.watch.as_ref()?.owner? {
            Owner::Message(key) => Some(key),
            _ => None,
        }
    }

    /// Lets the big cards arrive.
    fn launch(&mut self, now: Now) {
        let mut born = Vec::new();
        for a in self.spots.iter_mut().chain(self.combos.iter_mut().map(|c| &mut c.0)) {
            if a.card.is_some() && a.born.is_none() {
                a.begins(now);
                if !a.old {
                    born.push(a.key);
                }
            }
        }
        if self.parts != Parts::Chat {
            self.burst(&born, now);
        }
    }

    /// Whatever bursts out of messages that have just arrived.
    fn burst(&mut self, keys: &[u64], now: Now) {
        let scale = self.scale();
        let all = self.messages.iter().chain(&self.spots).chain(self.combos.iter().map(|c| &c.0));
        let jobs: Vec<_> = all
            .filter(|a| keys.contains(&a.key) && !a.look.bursts.is_empty())
            .filter_map(|a| {
                let [w, h] = a.card.as_ref()?.size;
                let [x, y] = [a.body.x.at, a.body.y.at];
                Some((a.look.clone(), a.line.clone(), [a.who, a.number], a.key, [x, y, x + w, y + h]))
            })
            .collect();
        if jobs.is_empty() {
            return;
        }
        let fonts = self.fonts.clone();
        let mut fonts = fonts.lock().unwrap_or_else(PoisonError::into_inner);
        for (look, line, [who, number], key, from) in jobs {
            for (i, b) in look.bursts.iter().enumerate() {
                let high = (b.size * scale * 1.6).round().clamp(4.0, 400.0) as u32;
                let films = line
                    .pieces
                    .iter()
                    .filter_map(|p| if let Piece::Picture(p) = p { Some(&p.url) } else { None })
                    .take(6)
                    .map(|url| self.pictures.need(url, Fit::Height(high), false, now))
                    .collect();
                let inks = Inks::of(&line, who, number, if look.light { Ground::Light } else { Ground::Dark });
                let seed = number.wrapping_mul(31).wrapping_add(i as u32);
                let t = tools!(self, &mut fonts, now);
                self.bursts.start(b, (key, from), &inks, films, seed, scale, t);
            }
        }
    }

    /// Whether this card is in the picture or not further `away` from it.
    fn near(&self, a: &Actor, away: f32) -> bool {
        let Some(c) = &a.card else { return false };
        let ([x, y], [w, h]) = ([a.body.x.at, a.body.y.at], self.size.map(|v| v as f32));
        x + c.size[0] > -away && y + c.size[1] > -away && x < w + away && y < h + away
    }

    /// Whether anything that can be seen changes by itself.
    fn moves(&self, now: Now) -> bool {
        let source = self.size.map(|v| v as f32);
        let act = |a: &Actor| {
            let Some(c) = a.card.as_ref().filter(|_| a.born.is_some()) else { return false };
            // Far outside nobody sees it move; a little outside its shadow or its way in may show.
            let away = 200.0 * self.scale() + c.size[0].max(c.size[1]);
            self.near(a, away) && (a.bows.is_some() || c.moves(&a.look.motion, &a.moment(now, 1.0, source)))
        };
        self.messages.iter().any(act)
            || self.spots.iter().any(act)
            || self.combos.iter().any(|(a, c)| act(a) || self.design.combo.bar || now - c.hit < HIT)
            || self.bursts.pictures().next().is_some()
            || lens::moves(&self.design.scene.lens)
            || (self.panel.seen.at > 0.0 && self.panel.card.as_ref().is_some_and(|c| c.runs))
            || self.layers.iter().any(|(i, c)| {
                self.layer(*i)
                    .is_some_and(|l| (c.runs || !l.idle.is_empty()) && (!l.with_chat || self.company.at > 0.0))
            })
    }

    fn layer(&self, i: usize) -> Option<&Layer> {
        self.design.scene.layers.get(i)
    }

    /// Returns whether something flies through it.
    fn paint(&mut self, now: Now, out: &mut Frame) -> bool {
        let design = self.design.clone();
        let scale = self.scale();
        let source = self.size.map(|v| v as f32);
        let scene = &design.scene;
        out.size = self.size;
        out.quads.clear();
        out.batches.clear();
        out.glass.clear();
        out.ramps = self.ramps.load(&mut self.atlas);
        // In a box that grows with the chat nothing has to give way before there is much of it.
        let full = if scene.panel.on { (self.panel.size[1] / source[1]).min(1.0) } else { 1.0 };
        let high = source[1] * full * full;
        out.fade = [
            scene.fade_top * high / 100.0,
            scene.fade_bottom * high / 100.0,
            scene.fade_left * source[0] / 100.0,
            scene.fade_right * source[0] / 100.0,
        ];
        out.window = self.window();
        out.lens = lens::glass(&scene.lens, self.size, scale, now);
        self.tags.clear();
        let mut bursts = std::mem::take(&mut self.bursts);
        let mut show = std::mem::take(&mut self.show);
        let mut tags = std::mem::take(&mut self.tags);
        let mut pen = Pen {
            frame: out,
            atlas: &self.atlas,
            pictures: &self.pictures,
            now,
            fade: false,
            clip: None,
            owner: Owner::Nobody,
            tags: self.marking.then_some(&mut tags),
        };

        let mut flying = bursts.go(now);
        self.paint_panel(now, &mut pen);
        self.paint_layers(false, now, &mut pen);
        flying |= self.paint_air(false, &mut pen);
        if self.parts.chat() && !scene.emotes.alone {
            let window = pen.frame.window;
            pen.clip = window.map(|w| w.at);
            pen.fade = pen.frame.fade != [0.0; 4] || window.is_some_and(|w| w.bend != [0.0; 4]);
            let there = |a: &&Actor| a.born.is_some_and(|b| b <= now) && a.body.shown() > 0.0;
            // Letters stay sharp and boxes that touch each other show no gap while they move.
            let whole = matches!(design.flow.kind, FlowKind::Column | FlowKind::Row);
            let here = 1.0 - self.aside.at.clamp(0.0, 1.0);
            let (behind, before): (Vec<_>, Vec<_>) = self.messages.iter().filter(there).partition(|a| a.body.behind);
            for a in behind.into_iter().chain(before).filter(|_| here > 0.0) {
                if let Some(c) = &a.card {
                    bursts.show_behind(a.key, &mut pen);
                    pen.owner = Owner::Message(a.key);
                    let mut m = Moment { lively: self.lively.at, ..a.moment(now, scale, source) };
                    m.alpha *= here;
                    if whole {
                        m.at = m.at.map(f32::round);
                    }
                    c.show(&a.look.motion, &m, &mut pen);
                }
            }
            (pen.clip, pen.fade) = (None, false);
        }
        flying |= show.show(&scene.emotes, scale, &mut pen);
        if self.parts != Parts::Chat {
            for a in &self.spots {
                if let Some(card) = a.card.as_ref().filter(|_| a.born.is_some()) {
                    bursts.show_behind(a.key, &mut pen);
                    pen.owner = Owner::Spot;
                    let scale = scale * design.spot.size / 100.0;
                    let mut m = Moment { lively: self.lively.at, ..a.moment(now, scale, source) };
                    m.at = m.at.map(f32::round);
                    card.show(&a.look.motion, &m, &mut pen);
                }
            }
            // A counter is small and soon gone: where it stands in the way it is not hidden.
            for (a, c) in &self.combos {
                if let Some(card) = a.card.as_ref().filter(|_| a.born.is_some()) {
                    bursts.show_behind(a.key, &mut pen);
                    pen.owner = Owner::Combo(a.key);
                    let own = scale * design.combo.size / 100.0;
                    let mut m = Moment { lively: self.lively.at, ..a.moment(now, own, source) };
                    m.at = m.at.map(f32::round);
                    let hit = ((now - c.hit) / HIT).max(0.0) as f32;
                    let jump = design.combo.jump / 100.0;
                    if hit < 1.0 && !a.old && jump > 0.0 {
                        let k = jump * (1.0 - ease(Ease::Back, hit));
                        let plane = streamchat_draw::Plane::scale(1.0 + k, 1.0 + k)
                            .then(&streamchat_draw::Plane::turn(-7.0 * k));
                        m.punch = Pose { plane, alpha: 1.0 };
                        if c.tier >= 3 && hit < 0.62 {
                            let step = (hit * 16.0) as u32;
                            let far = 5.0 * scale * (1.0 - hit);
                            m.at[0] += (chance(step, c.count) - 0.5) * 2.0 * far;
                            m.at[1] += (chance(step, c.count + 1) - 0.5) * far;
                        }
                    }
                    let long = (c.until - c.hit).max(1.0);
                    m.left = ((c.until - now) / long) as f32;
                    card.show(&a.look.motion, &m, &mut pen);
                }
            }
        }
        bursts.show(&mut pen);
        flying |= self.paint_air(true, &mut pen);
        self.paint_layers(true, now, &mut pen);
        (self.bursts, self.show, self.tags) = (bursts, show, tags);
        if self.marking {
            self.drawn = out.quads.iter().map(|q| q.at).collect();
        }
        self.next_film = self.used(false).filter_map(|id| self.pictures.changes(id, now)).reduce(Now::min);
        flying
    }

    /// What drifts through the picture. Returns whether there is anything that moves.
    fn paint_air(&self, above: bool, pen: &mut Pen<'_>) -> bool {
        let of = &self.design.scene.air;
        let there = if of.with_chat { self.company.at.clamp(0.0, 1.0) } else { 1.0 };
        match self.air.as_ref().filter(|_| of.above == above && self.parts.chat() && there > 0.0) {
            Some(air) => air.show(there, pen),
            None => return false,
        }
        true
    }

    /// Where messages can be seen, if not everywhere: they slide under the big cards instead of
    /// showing behind them, and under the edge of the box that everything stands in.
    fn window(&self) -> Option<Window> {
        let (design, scale) = (&self.design, self.scale());
        let [w, h] = self.size.map(|v| v as f32);
        let (pad, gap) = (self.outside()[1], self.between());
        let (top, bottom) = (self.strip_at(true), self.strip_at(false));
        let mut at = [0.0, 0.0, w, h];
        let mut bend = [0.0; 4];
        let panel = &design.scene.panel;
        if panel.on {
            let ([x, y], [wide, high]) = (self.panel.at, self.panel.size);
            let edge = (panel.border * scale).ceil();
            at = [x.round() + edge, y.round() + edge, (x + wide).round() - edge, (y + high).round() - edge];
            bend = card::corners(panel, self.panel.size, scale).map(|b| (b - edge).max(0.0));
        }
        let mut cut = |side: usize, place: f32| {
            let far = if side == 1 { place - at[1] } else { at[3] - place };
            if far > 0.0 {
                at[side] = place;
                for bend in &mut bend[side - 1..=side] {
                    *bend = (*bend - far).max(0.0);
                }
            }
        };
        if top > 0.5 {
            cut(1, (pad + top - gap).round());
        }
        if bottom > 0.5 {
            // The corners at the bottom are the third and the fourth.
            cut(3, (h - pad - bottom + gap).round());
        }
        if at == [0.0, 0.0, w, h] && bend == [0.0; 4] {
            return None;
        }
        at = [at[0], at[1], at[2].max(at[0]), at[3].max(at[1])];
        let most = ((at[2] - at[0]) / 2.0).min((at[3] - at[1]) / 2.0);
        Some(Window { at, bend: bend.map(|b| b.min(most)) })
    }

    /// How much room the big cards take at this end right now.
    fn strip_at(&self, top: bool) -> f32 {
        let d = &self.design;
        let row = if top { 0.0 } else { 1.0 };
        let mut size = if top { self.top.size.at } else { self.bottom.size.at };
        if self.parts != Parts::Chat {
            for (at, room, space) in [(d.spot.at, d.spot.room, d.spot.space), (d.combo.at, d.combo.room, d.combo.space)]
            {
                if room == Room::Reserve && place(at)[1] == row {
                    size += self.size[1] as f32 * space / 100.0;
                }
            }
        }
        size
    }

    fn paint_panel(&self, now: Now, pen: &mut Pen<'_>) {
        if let Some(card) = &self.panel.card {
            pen.owner = Owner::Panel;
            let still = Still { at: self.panel.at, alpha: self.panel.seen.at, idle: &[], seed: 0 };
            self.paint_still(card, &still, now, pen);
        }
    }

    fn paint_layers(&self, above: bool, now: Now, pen: &mut Pen<'_>) {
        let source = self.size.map(|v| v as f32);
        for (i, card) in &self.layers {
            let Some(l) = self.layer(*i).filter(|l| l.above == above) else { continue };
            let at = [0, 1].map(|a| {
                let middle = source[a] * if a == 0 { l.x } else { l.y } / 100.0;
                (middle - card.size[a] / 2.0).round()
            });
            pen.owner = Owner::Layer(*i);
            let seen = if l.with_chat { self.company.at.clamp(0.0, 1.0) } else { 1.0 };
            let still = Still { at, alpha: l.alpha / 100.0 * seen, idle: &l.idle, seed: *i as u32 + 1 };
            self.paint_still(card, &still, now, pen);
        }
    }

    fn paint_still(&self, card: &Built, still: &Still<'_>, now: Now, pen: &mut Pen<'_>) {
        let nothing = Move { ms: 0.0, ..Move::default() };
        let motion = Motion { arrive: nothing.clone(), leave: nothing, idle: still.idle.to_vec(), ..Motion::default() };
        let moment = Moment {
            age: now.rem_euclid(LONG_AGO) as f32,
            haste: 1.0,
            leaving: None,
            takes: false,
            gives: false,
            at: still.at,
            turn: 0.0,
            alpha: still.alpha,
            seed: still.seed,
            scale: self.scale(),
            source: self.size.map(|v| v as f32),
            lively: self.lively.at,
            punch: Pose::REST,
            left: 1.0,
        };
        card.show(&motion, &moment, pen);
    }

    /// The pictures on screen; `all`: also those of messages there is no room for right now.
    fn used(&self, all: bool) -> impl Iterator<Item = PictureId> + '_ {
        let away = 60.0 * self.scale();
        let messages = self.messages.iter().filter(move |a| all || a.body.shown() > 0.0 && self.near(a, away));
        messages
            .chain(&self.spots)
            .chain(self.combos.iter().map(|c| &c.0))
            .filter_map(|a| a.card.as_ref())
            .chain(self.layers.iter().map(|l| &l.1))
            .chain(&self.panel.card)
            .flat_map(|c| c.pictures.iter().chain(&c.open).copied())
            .chain(self.bursts.pictures())
            .chain(self.show.pictures())
    }

    fn sweep(&mut self, now: Now) {
        if now - self.swept < SWEEP && now >= self.swept {
            return;
        }
        self.swept = now;
        let used: HashSet<PictureId> = self.used(true).collect();
        // What waits for its pictures needs them, too.
        if self.messages.iter().all(|a| a.card.is_some()) {
            self.pictures.sweep(&used, now, &mut self.atlas);
        }
    }

    // ---------------------------------------------------------------- the editor

    /// Whether [`Stage::hit`] will be asked: remembering what belongs to what takes a little time.
    pub fn set_marking(&mut self, on: bool) {
        self.marking = on;
        self.redraw = true;
    }

    /// What was drawn last at this place of the picture.
    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        let [x, y] = lens::under(&self.design.scene.lens, self.size, x, y);
        let mut all = self.drawn.iter().zip(&self.tags).rev();
        let found = all.find(|(at, tag)| tag.1 != Part::Shade && covers(at, x, y))?;
        Some(self.marked(*found.1))
    }

    /// Somebody wants to know where this part is, with every picture from now on, and right away.
    pub fn set_watch(&mut self, watch: Option<Watch>) {
        self.watch = watch;
        self.tell_watcher();
    }

    fn tell_watcher(&mut self) {
        let Some(mut watch) = self.watch.take() else { return };
        let hit = self.find(watch.owner, watch.part, None);
        if self.held.is_some()
            && let Some(hit) = &hit
            && !watch.owner.is_some_and(|owner| self.tags.iter().any(|tag| tag.0 == owner))
        {
            // From now on it is this one that keeps its place.
            watch.owner = Some(hit.owner);
        }
        (watch.tell)(hit);
        self.watch = Some(watch);
    }

    /// Where this part was drawn last: on this message, or on the newest one that has it. `alone`: only emotes
    /// of messages with nothing but emotes, or only the others.
    pub fn find(&self, owner: Option<Owner>, part: Part, alone: Option<bool>) -> Option<Hit> {
        let fits = |tag: &&(Owner, Part)| {
            belongs(tag.1, part) && (part != Part::Emote || alone.is_none_or(|alone| alone == self.is_alone(tag.0)))
        };
        let own = owner.and_then(|owner| self.tags.iter().filter(|tag| tag.0 == owner).find(fits));
        let found = own.or_else(|| self.tags.iter().rev().find(fits))?;
        Some(self.marked((found.0, part)))
    }

    /// Whether this message has nothing but emotes, and these the size they have then.
    fn is_alone(&self, owner: Owner) -> bool {
        let of = |a: &Actor| a.card.as_ref().is_some_and(|c| c.alone);
        match owner {
            Owner::Message(key) => self.messages.iter().any(|a| a.key == key && of(a)),
            Owner::Combo(key) => self.combos.iter().any(|(a, _)| a.key == key && of(a)),
            Owner::Spot => self.spots.iter().any(of),
            _ => false,
        }
    }

    fn marked(&self, (owner, part): (Owner, Part)) -> Hit {
        let mut around = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for (at, _) in self.drawn.iter().zip(&self.tags).filter(|(_, tag)| tag.0 == owner && belongs(tag.1, part)) {
            for [x, y, _] in at {
                around = [around[0].min(*x), around[1].min(*y), around[2].max(*x), around[3].max(*y)];
            }
        }
        let look = match owner {
            Owner::Message(key) => self.messages.iter().find(|a| a.key == key).map(|a| a.look.special),
            _ => None,
        };
        let look = look.unwrap_or(0);
        let special = self.design.special.iter().enumerate().filter(|(i, _)| look >> i & 1 != 0);
        let special = special.map(|(_, s)| s.id.clone()).collect();
        Hit { owner, part, around, special, alone: part == Part::Emote && self.is_alone(owner) }
    }

    /// How many messages are to be seen, for tests and for the status line of a preview.
    pub fn count(&self) -> usize {
        self.messages.iter().filter(|a| a.leaving.is_none() && a.born.is_some() && a.body.shown() > 0.0).count()
    }
}

/// Whether something that was drawn counts as this part. The shadow of a box is no part of anything: nobody
/// means it when they point at the box.
fn belongs(drawn: Part, part: Part) -> bool {
    drawn == part || part == Part::All && drawn != Part::Shade
}

/// How what stands behind the messages comes and goes.
fn quick(pull: Pull) -> Pull {
    if pull == Pull::AT_ONCE { pull } else { Pull::new(PANEL, Ease::Smooth) }
}

/// Whatever has a side of its own around the messages, the other way round.
fn turn_round(d: &mut Design) {
    let scene = &mut d.scene;
    std::mem::swap(&mut scene.fade_left, &mut scene.fade_right);
    card::turn_box(&mut scene.panel);
    (scene.lens.tilt_y, scene.lens.turn) = (-scene.lens.tilt_y, -scene.lens.turn);
    for l in &mut scene.layers {
        card::turn_box(&mut l.frame);
        (l.x, l.turn) = (100.0 - l.x, -l.turn);
    }
    for at in [&mut d.flow.at, &mut d.spot.at, &mut d.combo.at] {
        *at = card::turn_place(*at);
    }
}

/// Takes over a new card; the old one stays when there is no new one yet.
fn adopt(a: &mut Actor, made: Result<Built, card::NotYet>) {
    if let Ok(card) = made {
        a.card = Some(card);
        a.stale = false;
    }
}

/// Moves one of the big cards to its place.
fn settle(a: &mut Actor, to: [f32; 2], dt: f32, pull: Pull, _now: Now) -> bool {
    let to = to.map(f32::round);
    if !a.body.placed {
        a.body.x.jump(to[0]);
        a.body.y.jump(to[1]);
        a.body.placed = true;
        return true;
    }
    let x = a.body.x.go(to[0], dt, pull);
    let y = a.body.y.go(to[1], dt, pull);
    x || y
}

/// Whether a place is inside the four corners: top left, top right, bottom left, bottom right.
fn covers(at: &[[f32; 3]; 4], x: f32, y: f32) -> bool {
    let ring = [at[0], at[1], at[3], at[2]];
    let mut sides = [false; 2];
    for i in 0..4 {
        let (a, b) = (ring[i], ring[(i + 1) % 4]);
        let cross = (b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0]);
        sides[usize::from(cross > 0.0)] |= cross != 0.0;
    }
    sides[0] != sides[1]
}

#[cfg(test)]
mod drafts;
#[cfg(test)]
mod fits;
#[cfg(test)]
mod tests;
