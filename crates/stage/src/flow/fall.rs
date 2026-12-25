//! Messages as solid boxes that fall, bounce, tip over and pile up.
//!
//! The method is the one of Erin Catto's Box2D Lite: where two boxes touch comes from clipping the
//! edge of one against the other, impulses are applied in turns until they agree, and the result of
//! one step is the first guess of the next.

use std::collections::HashMap;

use super::{Body, Pin, Space};
use crate::design::{Flow, Side};

type V = [f32; 2];

fn add(a: V, b: V) -> V {
    [a[0] + b[0], a[1] + b[1]]
}
fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1]]
}
fn mul(a: V, k: f32) -> V {
    [a[0] * k, a[1] * k]
}
fn dot(a: V, b: V) -> f32 {
    a[0] * b[0] + a[1] * b[1]
}
fn cross(a: V, b: V) -> f32 {
    a[0] * b[1] - a[1] * b[0]
}

/// Seconds per step, and how often the impulses take turns in each.
const STEP: f32 = 1.0 / 120.0;
const ROUNDS: usize = 8;
const FRICTION: f32 = 0.5;
/// Pixels a second, every second.
const GRAVITY: f32 = 1900.0;
/// Messages want to be read: they turn the right way up, in the air and, weaker, on the ground.
/// Radians a second, every second.
const UPRIGHT: (f32, f32) = (45.0, 45.0);
/// Pixels two boxes may sink into each other: keeps things that lie still from trembling.
const SLOP: f32 = 0.6;
/// Whatever is that deep in something else must not stay there: somebody could not be read.
const DEEP: f32 = -3.0;
/// What lies on something and has stayed in its place for this long becomes a part of the ground:
/// a pile of boxes wedged into each other would tremble for ever otherwise. Seconds; pixels and
/// radians it may have moved meanwhile, more of them the longer nothing new has come.
const REST: f32 = 0.45;
const PLACE: (f32, f32) = (1.5, 0.03);
/// After this time without anything new all that lies comes to rest, wherever it is.
const ENOUGH: f32 = 6.0;
/// Seconds a message waits for its turn, when more than so many of them do.
const PATIENCE: f32 = 1.5;
const QUEUE: usize = 4;
/// Seconds after which a thrown message is solid even if it is still inside of another one.
const GHOST: f32 = 0.2;
/// How much of the picture may be full of messages after a change: boxes never pack without gaps.
const FULL: f32 = 0.7;
/// How much of the height of the picture something rises that is thrown in from a side.
const RISE: f32 = 0.12;
/// The same for one that comes back: it must not make the pile higher than the picture.
const LOOSE: f32 = 0.55;
/// How much of the height of the picture a fountain needs for itself: the pile stays below that.
const AIR: f32 = 0.25;
/// While somebody is at work on the design, a pile comes to rest at once: after so many steps at the latest, and
/// every so many of them it is looked who may come in.
const SETTLE: usize = 960;
const GLANCE: usize = 12;

#[derive(Clone, Copy, Debug)]
struct Solid {
    key: u64,
    /// Its middle.
    at: V,
    /// Clockwise, in radians.
    turn: f32,
    speed: V,
    spin: f32,
    /// What takes boxes apart that sank into each other: moves them once, without speeding them up.
    nudge: V,
    twist: f32,
    half: V,
    /// One divided by the mass and by the inertia.
    light: f32,
    loose: f32,
    /// Where it was when it last moved, how long ago that is, and whether it lies for good.
    mark: (V, f32),
    rest: f32,
    lies: bool,
    /// It has been thrown in and is not solid yet.
    thrown: Option<Throw>,
}

/// On its way in: through everything.
#[derive(Clone, Copy, Debug)]
struct Throw {
    /// From below: where it is highest, and falls from then on. From a side: nothing.
    top: Option<V>,
    /// For how long it has been where it can fall by now, in seconds.
    inside: f32,
}

impl Solid {
    fn resize(&mut self, size: V) {
        self.half = mul(size, 0.5);
        let mass = (size[0] * size[1]).max(1.0);
        self.light = 1.0 / mass;
        // Twice as hard to turn as a real box: what lands stays readable more often.
        self.loose = 6.0 / (mass * dot(size, size)).max(1.0);
    }

    /// Its own two directions.
    fn axes(&self) -> [V; 2] {
        let (s, c) = self.turn.sin_cos();
        [[c, s], [-s, c]]
    }

    /// Nothing moves what lies for good.
    fn give(&self, arm: V, along: V) -> f32 {
        if self.lies { 0.0 } else { self.light + self.loose * (dot(arm, arm) - dot(arm, along).powi(2)) }
    }

    fn wake(&mut self) {
        (self.mark, self.rest, self.lies) = ((self.at, self.turn), 0.0, false);
    }

    fn push(&mut self, what: What, impulse: V, arm: V) {
        if self.lies {
            return;
        }
        let (speed, spin) = match what {
            What::Speed => (&mut self.speed, &mut self.spin),
            What::Nudge => (&mut self.nudge, &mut self.twist),
        };
        *speed = add(*speed, mul(impulse, self.light));
        *spin += self.loose * cross(arm, impulse);
    }

    fn speed_at(&self, what: What, arm: V) -> V {
        let (speed, spin) = match what {
            What::Speed => (self.speed, self.spin),
            What::Nudge => (self.nudge, self.twist),
        };
        add(speed, [-spin * arm[1], spin * arm[0]])
    }

    /// Whether the upright boxes around the two of them overlap.
    fn covers(&self, other: &Solid) -> bool {
        let (d, a, b) = (sub(self.at, other.at), self.around(), other.around());
        d[0].abs() < a[0] + b[0] && d[1].abs() < a[1] + b[1]
    }

    fn reach(&self) -> f32 {
        dot(self.half, self.half).sqrt()
    }

    /// How far any part of it gets in one step, at most: whatever is that near may be hit.
    fn pace(&self) -> f32 {
        if self.lies { 0.0 } else { (dot(self.speed, self.speed).sqrt() + self.spin.abs() * self.reach()) * STEP }
    }

    /// Half the size of the upright box around it.
    fn around(&self) -> V {
        let (s, c) = self.turn.sin_cos();
        let [w, h] = self.half;
        [(w * c).abs() + (h * s).abs(), (w * s).abs() + (h * c).abs()]
    }
}

#[derive(Clone, Copy)]
enum What {
    Speed,
    Nudge,
}

/// A point where two things press against each other.
#[derive(Clone, Copy, Debug, Default)]
struct Touch {
    /// Which corner or edge it is, to find it again in the next step.
    id: u32,
    at: V,
    /// From the first to the second.
    normal: V,
    /// Below 0: how deep they are in each other.
    apart: f32,
    pushed: f32,
    rubbed: f32,
    nudged: f32,
    give: f32,
    slide: f32,
    /// How much they hold each other: the sides of the picture hold nothing.
    grip: f32,
    /// How fast they may still come together: they touch at the end of this step.
    room: f32,
    /// How fast they should move apart: after a hard hit, and because they are too deep.
    back: f32,
    out: f32,
}

#[derive(Default)]
pub(crate) struct World {
    solids: Vec<Solid>,
    touches: HashMap<(u64, u64), Vec<Touch>>,
    left_over: f32,
    /// Whether nothing moves.
    calm: bool,
    /// Seconds since something came or went.
    quiet: f32,
    crowded: f32,
    /// How many wait for their turn to come in.
    waiting: usize,
    area: [f32; 4],
    /// The message nothing moves, because somebody is at work on it.
    held: Option<u64>,
    /// How everything lay when they began. Every design they try is laid out from there: whoever has no room in one
    /// is back in the next, and what is undone lies as if nothing had happened.
    start: Option<Start>,
}

/// A pile at the moment when somebody began to work on the design.
#[derive(Default)]
struct Start {
    solids: Vec<Solid>,
    area: [f32; 4],
    /// It has lain there before. Nobody comes back who was gone by then. Another arrangement begins with nothing,
    /// and everybody may come in.
    lived: bool,
}

const FLOOR: u64 = u64::MAX;
const LEFT: u64 = u64::MAX - 1;
const RIGHT: u64 = u64::MAX - 2;
/// What a pile lies in: where each side of it is, and how much it holds.
const WALLS: [(u64, V, f32); 3] = [(FLOOR, [0.0, 1.0], FRICTION), (LEFT, [-1.0, 0.0], 0.0), (RIGHT, [1.0, 0.0], 0.0)];

impl World {
    pub fn arrange(&mut self, bodies: &mut [Body], flow: &Flow, space: &Space, anew: bool, pin: Option<Pin>) -> bool {
        if !space.still {
            self.start = None;
        } else if self.start.is_none() {
            self.start = Some(Start { solids: self.solids.clone(), area: self.area, lived: !self.solids.is_empty() });
        }
        if self.area != space.area || self.held != space.held {
            (self.area, self.held) = (space.area, space.held);
            self.wake();
        }
        let tried = space.still && (anew || bodies.iter().any(|b| !b.placed && !b.out && !b.leaving));
        if tried {
            self.begin_again(bodies);
        }
        if anew || tried {
            self.thin_out(bodies, space);
        }
        self.follow(bodies, flow, space, pin);
        if !space.still {
            self.left_over = (self.left_over + space.dt).min(0.1);
            while self.left_over >= STEP {
                self.left_over -= STEP;
                if !self.calm {
                    self.step(space.scale, flow.bounce / 100.0);
                }
            }
            self.make_room(bodies, flow, space);
        } else if tried && !self.is_as_before() {
            self.settle(bodies, flow, space, pin);
            let start = &mut self.start.get_or_insert_default().solids;
            for s in &self.solids {
                if start.iter().all(|o| o.key != s.key) {
                    start.push(*s);
                }
            }
        }
        for b in bodies.iter_mut() {
            if let Some(s) = self.solids.iter().find(|s| s.key == b.key) {
                b.put(s.at[0] - s.half[0], s.at[1] - s.half[1]);
                b.turn = s.turn.to_degrees();
                b.behind = s.thrown.is_some();
            }
        }
        !self.calm || self.crowded > 0.0
    }

    /// Whatever lies may move again, except what is held.
    fn wake(&mut self) {
        self.calm = false;
        self.solids.iter_mut().for_each(Solid::wake);
        self.hold_on();
    }

    /// Whatever is held stays where it is.
    fn hold_on(&mut self) {
        for s in self.solids.iter_mut().filter(|s| self.held == Some(s.key)) {
            (s.lies, s.speed, s.spin, s.thrown) = (true, [0.0; 2], 0.0, None);
        }
    }

    /// Puts everybody back to where they were when somebody began to work on the design.
    fn begin_again(&mut self, bodies: &mut [Body]) {
        let start = self.start.get_or_insert_default();
        self.solids.clone_from(&start.solids);
        self.touches.clear();
        (self.calm, self.quiet, self.crowded) = (false, 0.0, 0.0);
        for b in bodies.iter_mut().filter(|b| !b.leaving && !b.out) {
            let known = start.solids.iter().any(|s| s.key == b.key);
            b.placed |= known;
            b.out = start.lived && !known && self.held != Some(b.key);
        }
        self.hold_on();
    }

    /// Whether there is nothing to settle: everybody is there, and as large as when somebody began.
    fn is_as_before(&self) -> bool {
        let as_before = |start: &Start| {
            let same = |(s, o): (&Solid, &Solid)| s.key == o.key && s.half == o.half;
            start.area == self.area
                && start.solids.len() == self.solids.len()
                && start.solids.iter().zip(&self.solids).all(same)
        };
        self.waiting == 0 && self.start.as_ref().is_some_and(as_before)
    }

    /// Lets the time go by until everything lies.
    fn settle(&mut self, bodies: &mut [Body], flow: &Flow, space: &Space, pin: Option<Pin>) {
        let space = Space { dt: GLANCE as f32 * STEP, ..*space };
        // The one that is held may be anywhere: it says nothing about the others.
        let high = |s: &Solid| space.held != Some(s.key) && s.at[1] - s.around()[1] < space.area[1] - SLOP;
        for k in 1..=SETTLE {
            if self.calm && self.waiting == 0 {
                // Under something that nothing moves there may be less room than somebody needs, and a pile that is
                // too high gets lower with every message that goes.
                let oldest = bodies.iter().find(|b| b.stands() && space.held != Some(b.key));
                let going = self.wedged().or(oldest.filter(|_| self.solids.iter().any(high)).map(|b| b.key));
                let Some(b) = bodies.iter_mut().find(|b| going == Some(b.key)) else { break };
                b.dismissed = true;
                self.follow(bodies, flow, &space, pin);
            }
            self.step(space.scale, flow.bounce / 100.0);
            if k % GLANCE == 0 {
                self.make_room(bodies, flow, &space);
                self.follow(bodies, flow, &space, pin);
            }
        }
        // Whoever still has no room of its own does not get any, and whoever is still outside has come too late.
        while let Some(b) = self.wedged().and_then(|key| bodies.iter_mut().find(|b| b.key == key)) {
            b.dismissed = true;
            self.follow(bodies, flow, &space, pin);
        }
        for b in bodies.iter_mut().filter(|b| space.held != Some(b.key)) {
            b.out |= b.waiting && !b.placed;
            b.dismissed |= self.solids.iter().any(|s| s.key == b.key && high(s));
        }
        self.waiting = 0;
    }

    /// Somebody who lies deep in the ground or in another one.
    fn wedged(&self) -> Option<u64> {
        let deep = |list: Vec<Touch>| list.iter().any(|t| t.apart < DEEP);
        let may = |s: &&Solid| self.held != Some(s.key);
        self.solids.iter().filter(may).find_map(|s| {
            let outside = WALLS.iter().any(|(_, normal, _)| deep(against_wall(s, *normal, self.limit(*normal), 0.0)));
            let others = self.solids.iter().filter(|o| o.key != s.key);
            (outside || others.into_iter().any(|o| deep(against_box(s, o, 0.0)))).then_some(s.key)
        })
    }

    /// After a change: when there cannot be room for all of them any more, the oldest go at once.
    fn thin_out(&self, bodies: &mut [Body], space: &Space) {
        let room = space.length(0).max(0.0) * space.length(1).max(0.0) * FULL;
        let mut full: f32 = bodies.iter().filter(|b| b.stands()).map(|b| b.size[0] * b.size[1]).sum();
        let mut left = bodies.iter().filter(|b| b.stands()).count();
        for b in bodies.iter_mut().filter(|b| b.stands() && space.held != Some(b.key)) {
            if full <= room || left < 2 {
                break;
            }
            b.dismissed = true;
            (full, left) = (full - b.size[0] * b.size[1], left - 1);
        }
    }

    /// Makes the message that is held larger or smaller without moving its corner, and not into the ground.
    fn resize_held(&mut self, size: V, pin: Option<Pin>) {
        let area = self.area;
        let Some(s) = self.solids.iter_mut().find(|s| self.held == Some(s.key)) else { return };
        let far = pin.map_or([false, true], |pin| pin.far);
        let corner = |s: &Solid| {
            let [ax, ay] = s.axes();
            let half = [0, 1].map(|a| if far[a] { s.half[a] } else { -s.half[a] });
            add(s.at, add(mul(ax, half[0]), mul(ay, half[1])))
        };
        let was = corner(s);
        s.resize(size);
        s.at = add(s.at, sub(was, corner(s)));
        let around = s.around();
        s.at[0] = s.at[0].min(area[2] - around[0]).max(area[0] + around[0]);
        s.at[1] = s.at[1].max(area[1] + around[1]).min(area[3] - around[1]);
    }

    /// New messages come in, the ones that leave are no longer solid.
    fn follow(&mut self, bodies: &mut [Body], flow: &Flow, space: &Space, pin: Option<Pin>) {
        let newest = bodies.iter().rposition(Body::stands);
        for b in bodies.iter_mut().take(newest.unwrap_or(0)) {
            let back = b.old && !b.placed && !b.leaving && space.held != Some(b.key);
            b.out |= back && !self.has_room(b.size, LOOSE, space);
        }
        let before = self.solids.len();
        // While the chat is held, nobody waits for them to leave.
        let gone = |b: &Body| b.leaving || b.out || space.still && b.dismissed;
        self.solids.retain(|s| bodies.iter().any(|b| b.key == s.key && !gone(b)));
        let mut changed = self.solids.len() != before;
        // Whatever lay on it falls now.
        let mut wake = changed;
        let mut waiting = 0;
        for b in bodies.iter_mut().filter(|b| !gone(b)) {
            if let Some(s) = self.solids.iter_mut().find(|s| s.key == b.key) {
                if mul(b.size, 0.5) != s.half {
                    if self.held == Some(b.key) {
                        self.resize_held(b.size, pin);
                    } else {
                        s.resize(b.size);
                    }
                    (changed, wake) = (true, true);
                }
                continue;
            }
            let mut s = Solid {
                key: b.key,
                at: [0.0; 2],
                turn: (b.luck(2) - 0.5) * 0.45,
                speed: [(b.luck(3) - 0.5) * 160.0 * space.scale, 220.0 * space.scale],
                spin: (b.luck(4) - 0.5) * 2.0,
                nudge: [0.0; 2],
                twist: 0.0,
                half: [0.0; 2],
                light: 0.0,
                loose: 0.0,
                mark: ([0.0; 2], 0.0),
                rest: 0.0,
                lies: false,
                thrown: None,
            };
            s.resize(b.size);
            if self.held == Some(b.key) {
                // Somebody is at work on it: it comes from where it was in another arrangement.
                s.at = [0, 1].map(|a| {
                    let (first, last) = (space.area[a] + s.half[a], space.area[a + 2] - s.half[a]);
                    (b.side(a).at + s.half[a]).min(last).max(first)
                });
                s.turn = 0.0;
                b.placed = true;
                self.solids.push(s);
                (changed, wake) = (true, true);
                continue;
            }
            match self.entrance(b, &s, flow, space) {
                Some(s) if waiting == 0 => {
                    (b.waiting, b.placed) = (false, true);
                    self.solids.push(s);
                    changed = true;
                }
                _ => {
                    waiting += 1;
                    b.waiting = true;
                    b.waited += space.dt;
                }
            }
        }
        // A chat that is busier than the entrance: what waits longest is old news.
        for b in bodies.iter_mut().filter(|b| b.waiting && !b.out && !b.leaving) {
            if waiting > QUEUE && b.waited > PATIENCE && !b.precious {
                (b.out, waiting) = (true, waiting - 1);
            }
        }
        self.waiting = waiting;
        if wake {
            self.wake();
        }
        if changed {
            (self.calm, self.quiet) = (false, 0.0);
        }
    }

    /// Whether no more than this part of the picture is full of messages when this one is there as well.
    fn has_room(&self, size: V, part: f32, space: &Space) -> bool {
        let full: f32 = self.solids.iter().map(|s| s.half[0] * s.half[1] * 4.0).sum();
        full + size[0] * size[1] <= space.length(0) * space.length(1) * part
    }

    /// How it comes in: from a free place right outside of the picture. When there is none, something is just coming
    /// in there.
    fn entrance(&self, b: &Body, s: &Solid, flow: &Flow, space: &Space) -> Option<Solid> {
        let free = (space.length(0) - b.size[0]).max(0.0);
        let size = s.around();
        let lucks = (0..8).map(|k| (b.luck(1) + k as f32 * 0.618).fract());
        // From above nobody gets into a pile that is as high as the picture. Whoever is thrown goes through others,
        // so it has to be looked whether there is room.
        if flow.from != Side::Top && !self.has_room(b.size, FULL, space) && !self.solids.is_empty() {
            return None;
        }
        if flow.from == Side::Bottom {
            return self.fountain(b, s, flow, space);
        }
        if let Side::Left | Side::Right = flow.from {
            let from_left = flow.from == Side::Left;
            let x = if from_left { space.area[0] - size[0] - 4.0 } else { space.area[2] + size[0] + 4.0 };
            let s = Solid { at: [x, 0.0], thrown: Some(Throw { top: None, inside: 0.0 }), ..*s };
            let speed = thrown_in(b, &s, flow, space);
            // Where it is when all of it is inside, and becomes solid.
            let after = (size[0] * 2.0 + 4.0) / speed[0].abs();
            let way = [speed[0] * after, (speed[1] + GRAVITY * space.scale * after / 2.0) * after];
            let first = space.area[1] + size[1] + space.length(1) * RISE;
            let high = (space.length(1) * (0.55 - RISE) - size[1] * 2.0).max(0.0);
            let mut ats = lucks.map(|luck| [x, first + luck * high]);
            // Nobody is in the way, neither outside nor there.
            let at = ats.find(|at| {
                let ghosts = [*at, add(*at, way)].map(|at| Solid { at, ..s });
                !self.solids.iter().any(|o| ghosts.iter().any(|g| g.covers(o)))
            })?;
            return Some(Solid { at, speed, ..s });
        }
        let y = space.area[1] - size[1] - 4.0;
        lucks
            .map(|luck| space.area[0] + free * (0.5 + (luck - 0.5) * flow.spread / 100.0) + s.half[0])
            .find(|x| {
                self.solids.iter().all(|o| {
                    let other = o.around();
                    (o.at[0] - x).abs() > other[0] + size[0] + 4.0 || o.at[1] - y > other[1] + size[1] + 2.0
                })
            })
            .map(|x| Solid { at: [x, y], ..*s })
    }

    /// Out of one mouth below the picture, one after another, behind whatever lies there: each up to a place where
    /// there is nobody, because there it becomes solid.
    fn fountain(&self, b: &Body, s: &Solid, flow: &Flow, space: &Space) -> Option<Solid> {
        let free = (space.length(0) - b.size[0]).max(0.0);
        let high = s.around()[1];
        let middle = (space.area[0] + space.area[2]) / 2.0;
        let at = [middle + (b.luck(1) - 0.5) * free * 0.15, space.area[3] + high + 4.0];
        if self.solids.iter().any(|o| o.thrown.is_some() && o.covers(&Solid { at, ..*s })) {
            return None;
        }
        let gravity = GRAVITY * space.scale;
        let tops = (0..12).map(|k| {
            let luck = |question, step: f32| (b.luck(question) + k as f32 * step).fract();
            // It gets as far aside on its way up as on its way down.
            let aside = (lands(b, luck(6, 0.618), flow, space) - at[0]) / 2.0;
            let top = [at[0] + aside, space.area[1] + high + space.length(1) * (0.05 + 0.25 * luck(5, 0.382))];
            (top, (2.0 * gravity * (at[1] - top[1]).max(1.0)).sqrt())
        });
        let (top, up) = tops.into_iter().find(|(top, up)| {
            let there = Solid { at: *top, ..*s };
            !self.solids.iter().any(|o| {
                // One that is on its way up will be on its way down by then.
                let at = o.thrown.and_then(|t| t.top).map(|top| {
                    let falls = (up + o.speed[1]).max(0.0) / gravity;
                    add(top, [o.speed[0] * falls, gravity * falls * falls / 2.0])
                });
                Solid { at: at.unwrap_or(o.at), ..*o }.covers(&there)
            })
        })?;
        let speed = [(top[0] - at[0]) * gravity / up, -up];
        Some(Solid { at, speed, thrown: Some(Throw { top: Some(top), inside: 0.0 }), ..*s })
    }

    /// When the pile reaches the top, the oldest message goes.
    fn make_room(&mut self, bodies: &mut [Body], flow: &Flow, space: &Space) {
        let air = if flow.from == Side::Bottom { space.length(1) * AIR } else { 0.0 };
        let slow = |s: &Solid| dot(s.speed, s.speed) < 900.0 * space.scale * space.scale;
        let lies = |s: &Solid| s.thrown.is_none() && slow(s) && space.held != Some(s.key);
        let high = |s: &Solid| lies(s) && s.at[1] - s.around()[1] < space.area[1] + air;
        let full = self.waiting > 0 || self.solids.iter().any(high);
        self.crowded = if full { self.crowded + space.dt } else { 0.0 };
        if self.crowded > if self.waiting > QUEUE { 0.2 } else { 0.6 } {
            self.crowded = 0.0;
            let oldest = |b: &Body| b.stands() && space.held != Some(b.key);
            // One that comes back does not chase away those that came after it.
            let back = |b: &Body| b.old && !b.placed && !b.out && !b.leaving;
            match bodies.iter().position(|b| oldest(b) || back(b)) {
                Some(i) if bodies[i].placed => bodies[i].dismissed = true,
                Some(i) => bodies[i].out = true,
                None => {}
            }
        }
    }

    fn step(&mut self, scale: f32, bounce: f32) {
        self.land();
        self.meet();
        self.quiet += STEP;
        for s in self.solids.iter_mut().filter(|s| !s.lies) {
            s.speed[1] += GRAVITY * scale * STEP;
            // On the ground only what stands on its end or on its head gets a hand.
            let flies = !self.touches.keys().any(|(a, b)| *a == s.key || *b == s.key);
            if flies {
                s.spin -= (UPRIGHT.0 * s.turn.sin() + 2.0 * s.spin) * STEP;
            } else if s.turn.cos() < 0.8 {
                s.spin -= UPRIGHT.1 * s.turn.sin() * STEP;
            }
        }
        let mut pairs: Vec<(usize, Option<usize>, u64, Vec<Touch>)> = Vec::with_capacity(self.touches.len());
        for ((a, b), list) in self.touches.drain() {
            let find = |k: u64| self.solids.iter().position(|s| s.key == k);
            if let Some(a) = find(a) {
                pairs.push((a, find(b), b, list));
            }
        }
        pairs.sort_unstable_by_key(|p| (p.0, p.1, p.2));
        for (a, b, _, list) in &mut pairs {
            for t in list {
                self.prepare(*a, *b, t, bounce);
            }
        }
        for (a, b, _, list) in &pairs {
            for t in list {
                let along = [t.normal[1], -t.normal[0]];
                let before = add(mul(t.normal, t.pushed), mul(along, t.rubbed));
                self.hit(What::Speed, *a, *b, self.arms(*a, *b, t), before);
            }
        }
        for _ in 0..ROUNDS {
            for (a, b, _, list) in &mut pairs {
                for t in list {
                    self.press(*a, *b, t);
                }
            }
        }
        // Something that has become solid between others that lie for good could not get out of there.
        if self.start.is_none() && self.quiet < ENOUGH {
            for (a, b, _, list) in &pairs {
                if let Some(b) = b.filter(|_| list.iter().any(|t| t.apart < DEEP)) {
                    self.solids[*a].wake();
                    self.solids[b].wake();
                }
            }
        }
        let patience = 1.0 + self.quiet;
        // Nothing comes to rest against the sides of the picture alone.
        let firm: Vec<bool> = (0..self.solids.len())
            .map(|i| {
                let holds = |k: usize| self.solids[k].lies || self.quiet > ENOUGH;
                pairs.iter().any(|(a, b, other, _)| match b {
                    None => *a == i && *other == FLOOR,
                    Some(b) => *a == i && holds(*b) || *b == i && holds(*a),
                })
            })
            .collect();
        for (s, firm) in self.solids.iter_mut().zip(firm).filter(|(s, _)| !s.lies) {
            s.at = add(s.at, mul(add(s.speed, s.nudge), STEP));
            s.turn += (s.spin + s.twist) * STEP;
            (s.nudge, s.twist) = ([0.0; 2], 0.0);
            if s.thrown.is_none() {
                // The way of a throw is worked out as if there were no air.
                s.speed = mul(s.speed, 0.998);
            }
            s.spin *= 0.994;
            let far = sub(s.at, s.mark.0);
            let stays =
                dot(far, far).sqrt() < PLACE.0 * scale * patience && (s.turn - s.mark.1).abs() < PLACE.1 * patience;
            s.rest += STEP;
            if !stays {
                s.wake();
            } else if firm && s.rest > REST {
                (s.lies, s.speed, s.spin) = (true, [0.0; 2], 0.0);
            }
        }
        // Now they touch: whatever hit hard bounces back.
        for (a, b, _, list) in &mut pairs {
            for t in list.iter_mut().filter(|t| t.back > 0.0) {
                if t.pushed > 0.0 {
                    let arms = self.arms(*a, *b, t);
                    let push = t.give * (t.back - dot(self.drift(What::Speed, *a, *b, arms), t.normal));
                    self.hit(What::Speed, *a, *b, arms, mul(t.normal, push.max(0.0)));
                }
                // The force of a hit is no guess for what holds them afterwards.
                (t.pushed, t.rubbed) = (0.0, 0.0);
            }
        }
        self.calm = self.solids.iter().all(|s| s.lies);
        for (a, _, other, list) in pairs {
            self.touches.insert((self.solids[a].key, other), list);
        }
    }

    /// Makes the thrown ones solid that are where they can fall: those from below when they do, those from a side
    /// as soon as they are inside. If there is somebody they wait a little, so that nobody is hit out of nowhere.
    fn land(&mut self) {
        for i in 0..self.solids.len() {
            let s = self.solids[i];
            let Some(Throw { top, inside }) = s.thrown else { continue };
            let [wide, high] = s.around();
            let arrived = if top.is_some() {
                s.speed[1] >= 0.0
            } else {
                let fits = s.at[0] - wide >= self.area[0] && s.at[0] + wide <= self.area[2];
                // What is wider than the picture never fits, but it reaches the ground.
                fits || s.at[1] + high >= self.area[3]
            };
            if !arrived {
                continue;
            }
            let free = !self.solids.iter().any(|o| o.key != s.key && o.thrown.is_none() && o.covers(&s));
            let throw = Throw { top, inside: inside + STEP };
            self.solids[i].thrown = (!free && inside < GHOST).then_some(throw);
        }
    }

    /// Where the wall in this direction begins.
    fn limit(&self, normal: V) -> f32 {
        match normal {
            [x, _] if x < 0.0 => -self.area[0],
            [x, _] if x > 0.0 => self.area[2],
            _ => self.area[3],
        }
    }

    /// Finds everything that touches; what already touched before keeps its impulses.
    fn meet(&mut self) {
        let mut now: HashMap<(u64, u64), Vec<Touch>> = HashMap::with_capacity(self.touches.len());
        let mut keep = |key: (u64, u64), mut list: Vec<Touch>, before: &HashMap<(u64, u64), Vec<Touch>>| {
            if list.is_empty() {
                return;
            }
            if let Some(old) = before.get(&key) {
                for t in &mut list {
                    if let Some(o) = old.iter().find(|o| o.id == t.id) {
                        (t.pushed, t.rubbed) = (o.pushed, o.rubbed);
                    }
                }
            }
            now.insert(key, list);
        };
        for (i, a) in self.solids.iter().enumerate().filter(|(_, a)| a.thrown.is_none()) {
            for (wall, normal, grip) in WALLS {
                if !a.lies {
                    let mut list = against_wall(a, normal, self.limit(normal), a.pace());
                    list.iter_mut().for_each(|t| t.grip = grip);
                    keep((a.key, wall), list, &self.touches);
                }
            }
            for b in self.solids[i + 1..].iter().filter(|b| b.thrown.is_none() && !(a.lies && b.lies)) {
                let near = a.pace() + b.pace();
                let (d, r) = (sub(b.at, a.at), a.reach() + b.reach() + near);
                if dot(d, d) < r * r {
                    keep((a.key, b.key), against_box(a, b, near), &self.touches);
                }
            }
        }
        self.touches = now;
    }

    fn arms(&self, a: usize, b: Option<usize>, t: &Touch) -> (V, V) {
        (sub(t.at, self.solids[a].at), b.map_or([0.0; 2], |b| sub(t.at, self.solids[b].at)))
    }

    /// How fast the second moves away from the first at this point.
    fn drift(&self, what: What, a: usize, b: Option<usize>, arms: (V, V)) -> V {
        sub(b.map_or([0.0; 2], |b| self.solids[b].speed_at(what, arms.1)), self.solids[a].speed_at(what, arms.0))
    }

    fn hit(&mut self, what: What, a: usize, b: Option<usize>, arms: (V, V), impulse: V) {
        self.solids[a].push(what, mul(impulse, -1.0), arms.0);
        if let Some(b) = b {
            self.solids[b].push(what, impulse, arms.1);
        }
    }

    /// Before anything is pushed: a push from one side would look like a hit to the other.
    fn prepare(&self, a: usize, b: Option<usize>, t: &mut Touch, bounce: f32) {
        let arms = self.arms(a, b, t);
        let along = [t.normal[1], -t.normal[0]];
        let first = self.solids[a];
        let second = b.map(|b| self.solids[b]);
        let give = |n: V| 1.0 / (first.give(arms.0, n) + second.as_ref().map_or(0.0, |s| s.give(arms.1, n))).max(1e-12);
        (t.give, t.slide) = (give(t.normal), give(along));
        let closing = -dot(self.drift(What::Speed, a, b, arms), t.normal);
        t.back = if closing > 130.0 { closing * bounce } else { 0.0 };
        t.room = t.apart.max(0.0) / STEP;
        t.out = 0.2 / STEP * (-t.apart - SLOP).max(0.0);
    }

    fn press(&mut self, a: usize, b: Option<usize>, t: &mut Touch) {
        let arms = self.arms(a, b, t);
        let along = [t.normal[1], -t.normal[0]];
        let was = t.pushed;
        t.pushed = (was - t.give * (t.room + dot(self.drift(What::Speed, a, b, arms), t.normal))).max(0.0);
        self.hit(What::Speed, a, b, arms, mul(t.normal, t.pushed - was));
        let was = t.rubbed;
        let most = t.grip * t.pushed;
        t.rubbed = (was - t.slide * dot(self.drift(What::Speed, a, b, arms), along)).clamp(-most, most);
        self.hit(What::Speed, a, b, arms, mul(along, t.rubbed - was));
        let was = t.nudged;
        t.nudged = (was + t.give * (t.out - dot(self.drift(What::Nudge, a, b, arms), t.normal))).max(0.0);
        self.hit(What::Nudge, a, b, arms, mul(t.normal, t.nudged - was));
    }
}

/// The place across the picture where chance wants something to come down.
fn lands(b: &Body, luck: f32, flow: &Flow, space: &Space) -> f32 {
    let free = (space.length(0) - b.size[0]).max(0.0);
    space.area[0] + b.size[0] / 2.0 + free * (0.5 + (luck - 0.5) * flow.spread / 100.0)
}

/// How fast something has to be thrown to get there from a side.
fn thrown_in(b: &Body, s: &Solid, flow: &Flow, space: &Space) -> V {
    let gravity = GRAVITY * space.scale;
    // Seconds until something has come up and down so much of the height of the picture.
    let falls = |part: f32| (2.0 * part * space.length(1).max(1.0) / gravity).sqrt();
    let rises = falls(RISE);
    let way = lands(b, b.luck(6), flow, space) - s.at[0];
    // It has to come in completely, wherever it is going.
    let least = (s.around()[0] * 2.0 + 8.0) / (rises + falls(0.15));
    let along = (way / (rises + falls(0.6))).abs().max(least);
    [if flow.from == Side::Left { along } else { -along }, -rises * gravity]
}

/// The corners of a box that are behind a wall, or may be in a moment: `normal` points into it, `limit`
/// is where it begins, `near` how far the box may move meanwhile.
fn against_wall(s: &Solid, normal: V, limit: f32, near: f32) -> Vec<Touch> {
    let [ax, ay] = s.axes();
    let mut out: Vec<Touch> = Vec::new();
    for (id, (sx, sy)) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].into_iter().enumerate() {
        let at = add(s.at, add(mul(ax, sx * s.half[0]), mul(ay, sy * s.half[1])));
        let apart = limit - dot(at, normal);
        if apart <= near {
            out.push(Touch { id: id as u32, at, normal, apart, ..Touch::default() });
        }
    }
    out.sort_by(|a, b| a.apart.total_cmp(&b.apart));
    out.truncate(2);
    out
}

/// Up to two points where two boxes touch, or may touch in a moment.
fn against_box(a: &Solid, b: &Solid, near: f32) -> Vec<Touch> {
    let (xa, xb) = (a.axes(), b.axes());
    let d = sub(b.at, a.at);
    // The direction in which they overlap least; a little loyalty to the first keeps it from
    // changing all the time between two that are almost the same.
    let mut best: Option<(f32, usize, V)> = None;
    for (which, (axis, own)) in
        [(xa[0], a.half[0]), (xa[1], a.half[1]), (xb[0], b.half[0]), (xb[1], b.half[1])].into_iter().enumerate()
    {
        let other = if which < 2 {
            (dot(xb[0], axis) * b.half[0]).abs() + (dot(xb[1], axis) * b.half[1]).abs()
        } else {
            (dot(xa[0], axis) * a.half[0]).abs() + (dot(xa[1], axis) * a.half[1]).abs()
        };
        let along = dot(d, axis);
        let apart = along.abs() - own - other;
        if apart > near {
            return Vec::new();
        }
        if best.is_none_or(|(most, _, _): (f32, usize, V)| apart > most + 0.05 * most.abs() + 0.01 * own) {
            best = Some((apart, which, if along > 0.0 { axis } else { mul(axis, -1.0) }));
        }
    }
    let Some((_, which, normal)) = best else { return Vec::new() };
    // One box offers the face, the other the edge that lies against it.
    let (face, edge_of, front) = if which < 2 { (a, b, normal) } else { (b, a, mul(normal, -1.0)) };
    let axes = face.axes();
    let (deep, wide) = (which % 2, 1 - which % 2);
    let limit = dot(face.at, front) + face.half[deep];
    let side = axes[wide];
    let middle = dot(face.at, side);
    let mut line = facing_edge(edge_of, front);
    for (n, offset) in [(mul(side, -1.0), face.half[wide] - middle), (side, face.half[wide] + middle)] {
        match clip(line, n, offset) {
            Some(l) => line = l,
            None => return Vec::new(),
        }
    }
    let mut out = Vec::with_capacity(2);
    for (i, p) in line.into_iter().enumerate() {
        let apart = dot(front, p) - limit;
        if apart <= near {
            let at = sub(p, mul(front, apart));
            out.push(Touch { id: (which * 2 + i) as u32, at, normal, apart, grip: FRICTION, ..Touch::default() });
        }
    }
    out
}

/// The edge of a box that faces something coming from the direction `front`.
fn facing_edge(s: &Solid, front: V) -> [V; 2] {
    let [ax, ay] = s.axes();
    let n = [-dot(ax, front), -dot(ay, front)];
    let [x, y] = s.half;
    let [p, q] = match (n[0].abs() > n[1].abs(), n) {
        (true, [k, _]) if k > 0.0 => [[x, -y], [x, y]],
        (true, _) => [[-x, y], [-x, -y]],
        (false, [_, k]) if k > 0.0 => [[x, y], [-x, y]],
        (false, _) => [[-x, -y], [x, -y]],
    };
    [p, q].map(|c| add(s.at, add(mul(ax, c[0]), mul(ay, c[1]))))
}

/// The part of a line on the inner side of `dot(normal, p) = offset`.
fn clip(line: [V; 2], normal: V, offset: f32) -> Option<[V; 2]> {
    let [p, q] = line;
    let (dp, dq) = (dot(normal, p) - offset, dot(normal, q) - offset);
    let between = || add(p, mul(sub(q, p), dp / (dp - dq)));
    match (dp <= 0.0, dq <= 0.0) {
        (true, true) => Some(line),
        (true, false) => Some([p, between()]),
        (false, true) => Some([between(), q]),
        (false, false) => None,
    }
}
