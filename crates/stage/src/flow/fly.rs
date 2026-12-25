//! Messages that travel: a running line, lanes across the picture, the way around its edge.

use std::collections::HashMap;

use streamchat_draw::chance;

use super::{Body, Pin, Space, direction};
use crate::design::{Align, Flow, Side};

/// A running line or film credits: one endless strip that is pulled through the picture.
#[derive(Default)]
pub(super) struct Run {
    /// How much of the strip has come in so far, and where it ends.
    done: f32,
    end: f32,
}

impl Run {
    pub fn arrange(&mut self, bodies: &mut [Body], flow: &Flow, space: &Space, anew: bool) -> bool {
        let (axis, far) = direction(flow);
        let gap = flow.gap * space.scale;
        let length = space.length(axis).max(1.0);
        if anew {
            self.join_anew(bodies, axis, gap, length, space.held);
        }
        // While nobody looked, more has come: the strip is laid anew, and what came last is to be seen.
        if bodies.iter().any(|b| b.old && !b.placed && !b.out) {
            *self = Run::default();
            bodies.iter_mut().filter(|b| !b.out).for_each(|b| (b.placed, b.old) = (false, true));
        }
        // The strip runs faster while more is waiting than fits into the picture.
        let queue = (self.end - self.done).max(0.0) / length;
        let haste = 1.0 + (queue * 1.5).min(4.0);
        let step = flow.speed * space.scale * haste * space.dt;
        self.done += step;
        // What was there before the chat was opened fills the picture from the start.
        let before: f32 = bodies.iter().filter(|b| !b.placed && !b.out && b.old).map(|b| b.size[axis] + gap).sum();
        if before > 0.0 {
            self.end = self.done - before;
        }
        let mut here = false;
        for b in bodies.iter_mut().filter(|b| !b.out) {
            if !b.placed {
                if !b.old && !b.precious && self.end - self.done > QUEUE * length {
                    // By the time it came nobody would know any more what it was about.
                    b.out = true;
                    continue;
                }
                b.way = if b.old { self.end } else { self.end.max(self.done) };
                b.pace = b.way - self.end;
                self.end = b.way + b.size[axis] + gap;
            }
            let to_come = b.way - self.done;
            let mut at = [space.across(1 - axis, b.size[1 - axis], flow, b); 2];
            at[axis] = if far { space.area[axis + 2] + to_come } else { space.area[axis] - b.size[axis] - to_come };
            b.put(at[0], at[1]);
            b.out = -to_come > length + b.size[axis] + 80.0 * space.scale;
            here |= !b.out;
        }
        if !here {
            // Small numbers stay exact however long the stream lasts.
            *self = Run::default();
        }
        here
    }

    /// Some of them have another length now: the strip is put together once more, so that none lies on the next
    /// one and no holes are left. One of them stays where it is, the one that is `held` or the one in the middle
    /// of the picture. While they travel, `pace` is how much later than it could have come each of them came.
    fn join_anew(&mut self, bodies: &mut [Body], axis: usize, gap: f32, length: f32, held: Option<u64>) {
        let strip: Vec<usize> = (0..bodies.len()).filter(|i| bodies[*i].placed && !bodies[*i].out).collect();
        let off = |i: &usize| (bodies[*i].way + bodies[*i].size[axis] / 2.0 - self.done + length / 2.0).abs();
        let middle = (0..strip.len()).min_by(|a, b| off(&strip[*a]).total_cmp(&off(&strip[*b])));
        let held = strip.iter().position(|i| held == Some(bodies[*i].key));
        let (Some(middle), Some(&last)) = (held.or(middle), strip.last()) else { return };
        for k in middle + 1..strip.len() {
            let before = &bodies[strip[k - 1]];
            let end = before.way + before.size[axis] + gap;
            bodies[strip[k]].way = end + bodies[strip[k]].pace;
        }
        for k in (0..middle).rev() {
            let next = &bodies[strip[k + 1]];
            let end = next.way - next.pace;
            bodies[strip[k]].way = end - gap - bodies[strip[k]].size[axis];
        }
        self.end = bodies[last].way + bodies[last].size[axis] + gap;
    }
}

/// How many pictures long the part of a running line may get that has not come in yet.
const QUEUE: f32 = 3.0;

/// How long a message waits for a free lane, in seconds. Then it is left out: two texts on top of
/// each other can be read by nobody.
const LANE_PATIENCE: f32 = 6.0;

/// Messages that may look for a lane in one picture.
const LOOKERS: usize = 10;

/// How much of the picture there may be behind the end of a lane.
const EDGE: f32 = 24.0;

/// Every message flies across the picture on a lane where it neither covers nor catches up with
/// another one.
pub(super) fn lanes(bodies: &mut [Body], flow: &Flow, space: &Space, anew: bool) -> bool {
    let (axis, far) = direction(flow);
    let length = space.length(axis).max(1.0);
    if anew {
        find_lanes_anew(bodies, flow, space);
    }
    for b in bodies.iter_mut().filter(|b| b.placed && !b.out) {
        b.way += b.pace * space.dt;
        travel(b, axis, far, space);
        b.out = b.way > length + b.size[axis] + 80.0 * space.scale;
    }
    let mut flying = bodies.iter().filter(|b| b.here()).count();
    let mut lookers = 0;
    // Donations and mentions go first, and while one of them waits nobody else takes its lane.
    let mut kept: Option<[f32; 2]> = None;
    let mut order: Vec<usize> = (0..bodies.len()).collect();
    order.sort_by_key(|i| !bodies[*i].precious);
    for i in order {
        let b = &bodies[i];
        if b.placed || b.out || b.leaving {
            continue;
        }
        if b.old && space.held == Some(b.key) {
            // Somebody is at work on it: it is halfway across.
            let b = &mut bodies[i];
            let at = space.across(1 - axis, b.size[1 - axis], flow, b);
            (b.pace, b.way) = (pace(b, flow, space), (length + b.size[axis]) / 2.0);
            b.put(at, at);
            travel(b, axis, far, space);
            continue;
        }
        if b.old {
            // Nobody wants to see the last minutes fly by all at once.
            bodies[i].out = true;
            continue;
        }
        lookers += 1;
        let may = (flying < flow.max as usize || b.precious) && lookers <= LOOKERS;
        let found = may.then(|| lane(bodies, i, kept, flow, space)).flatten();
        let b = &mut bodies[i];
        let Some((pace, at)) = found.filter(|l| l.wait <= 0.0).map(|l| (l.pace, l.at)) else {
            if let Some(l) = found.filter(|_| b.precious && kept.is_none()) {
                kept = Some([l.at, l.at + b.size[1 - axis]]);
            }
            b.waited += space.dt;
            b.waiting = true;
            b.out = b.waited > LANE_PATIENCE && !b.precious;
            continue;
        };
        flying += 1;
        (b.pace, b.way) = (pace, 0.0);
        b.put(at, at);
        travel(b, axis, far, space);
    }
    bodies.iter().any(|b| !b.out)
}

/// How fast a message flies: they differ a little, so that it does not look like a train.
fn pace(b: &Body, flow: &Flow, space: &Space) -> f32 {
    let differ = flow.spread / 100.0 * 0.5;
    (flow.speed * space.scale * (1.0 + (b.luck(3) * 2.0 - 1.0) * differ)).max(1.0)
}

/// After a change: whoever covers another one now, or would catch up with it, flies on beside it. When there is
/// no room, one of the two goes: not the one that is held, not a donation, and not the one that is further ahead.
fn find_lanes_anew(bodies: &mut [Body], flow: &Flow, space: &Space) {
    let axis = direction(flow).0;
    let gap = flow.gap.max(0.0) * space.scale;
    let seen = space.length(axis).max(1.0) + EDGE * space.scale;
    let mut order: Vec<usize> = (0..bodies.len()).filter(|i| bodies[*i].stands()).collect();
    order.sort_by(|a, b| {
        let [a, b] = [a, b].map(|i| &bodies[*i]);
        let first = |b: &Body| (space.held == Some(b.key), b.precious);
        first(b).cmp(&first(a)).then(b.way.total_cmp(&a.way))
    });
    let mut settled: Vec<usize> = Vec::with_capacity(order.len());
    for i in order {
        let own = pace(&bodies[i], flow, space);
        let b = &mut bodies[i];
        b.pace = own;
        let b = &bodies[i];
        let size = b.size[1 - axis];
        let from = space.area[1 - axis];
        let room = (space.length(1 - axis) - size).max(0.0);
        let now = b.side(1 - axis).at.clamp(from, from + room);
        let free = |at: &f32| {
            settled.iter().map(|k| &bodies[*k]).all(|o| {
                let other = o.side(1 - axis).at;
                let beside = at + size + gap <= other || other + o.size[1 - axis] + gap <= *at;
                beside || clear_of(o, b, axis, gap, seen)
            })
        };
        let step = (size * 0.34).max(6.0);
        let tries = (room / step) as u32 + 1;
        let near = (0..=tries).flat_map(|k| [now - k as f32 * step, now + k as f32 * step]);
        let mut near = near.chain([from, from + room]).filter(|at| (from..=from + room).contains(at));
        let found = near.find(free).or((space.held == Some(b.key)).then_some(now));
        let b = &mut bodies[i];
        match found {
            Some(at) => {
                b.side_mut(1 - axis).jump(at.round());
                settled.push(i);
            }
            None => b.dismissed = true,
        }
    }
}

/// Whether two messages on the same lane never touch before one of them has left the picture.
fn clear_of(a: &Body, b: &Body, axis: usize, gap: f32, length: f32) -> bool {
    let (ahead, behind) = if a.way >= b.way { (a, b) } else { (b, a) };
    let between = ahead.way - ahead.size[axis] - gap - behind.way;
    let gone = (length + ahead.size[axis] - ahead.way).max(0.0) / ahead.pace.max(1.0);
    between >= 0.0 && between >= (behind.pace - ahead.pace) * gone
}

/// A place across the flow where a message could fly.
#[derive(Clone, Copy)]
struct Lane {
    pace: f32,
    at: f32,
    /// Seconds until it is free.
    wait: f32,
}

/// The lane that is free first. `kept`: somebody else waits for this one.
fn lane(bodies: &[Body], i: usize, kept: Option<[f32; 2]>, flow: &Flow, space: &Space) -> Option<Lane> {
    let axis = direction(flow).0;
    let b = &bodies[i];
    let gap = flow.gap.max(0.0) * space.scale;
    let length = space.length(axis).max(1.0);
    let pace = pace(b, flow, space);
    let size = b.size[1 - axis];
    let room = (space.length(1 - axis) - size).max(0.0);
    let tries = ((room / (size * 0.34).max(6.0)) as u32 + 1).min(64);
    let first = b.luck(4);
    let mut best: Option<Lane> = None;
    for k in 0..tries {
        let part = if tries < 2 { 0.0 } else { k as f32 / (tries - 1) as f32 };
        let part = match flow.align {
            Align::Start => part,
            Align::End => 1.0 - part,
            Align::Center => 0.5 + if k % 2 == 0 { part * 0.5 } else { -part * 0.5 },
            Align::Zigzag | Align::Sides => (first + part).fract(),
        };
        let at = (space.area[1 - axis] + room * part).round();
        let beside = |from: f32, to: f32| at + size + gap <= from || to + gap <= at;
        if kept.is_some_and(|[from, to]| !beside(from, to)) {
            continue;
        }
        let in_the_way = bodies.iter().filter(|o| o.placed && !o.out).filter(|o| {
            let from = o.side(1 - axis).at;
            !beside(from, from + o.size[1 - axis])
        });
        let seen = length + EDGE * space.scale;
        let wait = in_the_way.map(|o| wait(o, pace, axis, gap, seen)).fold(0.0, f32::max);
        if best.is_none_or(|b| wait < b.wait) {
            best = Some(Lane { pace, at, wait });
        }
        if wait <= 0.0 {
            break;
        }
    }
    best
}

fn travel(b: &mut Body, axis: usize, far: bool, space: &Space) {
    let at = if far { space.area[axis + 2] - b.way } else { space.area[axis] - b.size[axis] + b.way };
    if axis == 0 { b.x.jump(at) } else { b.y.jump(at) }
}

/// How many seconds a message has to wait before it may follow `other` on the same lane with this
/// pace: it must neither touch it nor catch up with it.
fn wait(other: &Body, pace: f32, axis: usize, gap: f32, length: f32) -> f32 {
    let quick = other.pace.max(1.0);
    // It has not come in completely yet.
    let enters = (other.size[axis] + gap - other.way) / quick;
    // By the time it is gone the new one must not have reached the end.
    let gone = (length + other.size[axis] - other.way) / quick;
    let catches = if pace > quick { gone - (length - gap) / pace } else { 0.0 };
    enters.max(catches).max(0.0)
}

/// How long it takes at least from one message that has to go to the next one, in seconds.
const TURN_TAKING: f32 = 1.2;

/// How long a message waits for a place on the way around. Then it is left out.
const RING_PATIENCE: f32 = 4.0;

/// Around the edge of the picture, clockwise, all of them with the same pace and evenly spread.
///
/// `way` is how far ahead of the beginning somebody is, the middle of the side messages come from.
#[derive(Default)]
pub(super) struct Orbit {
    /// How far apart two messages of these sizes have to be on their way, see [`Orbit::need`], and the
    /// picture this holds for.
    known: HashMap<[u32; 4], f32>,
    picture: [f32; 3],
    /// Seconds until the next one may be sent away.
    rest: f32,
}

impl Orbit {
    pub fn arrange(&mut self, bodies: &mut [Body], flow: &Flow, space: &Space, anew: bool, pin: Option<Pin>) -> bool {
        let gap = flow.gap.max(0.0) * space.scale;
        let picture = [space.length(0), space.length(1), gap];
        if self.picture != picture {
            (self.picture, self.known) = (picture, HashMap::new());
        }
        self.rest -= space.dt;
        let around = length(space);
        let step = flow.speed * space.scale * space.dt;
        let held = pin.and_then(|pin| Some((bodies.iter().position(|b| b.key == pin.key && b.stands())?, pin)));
        if let Some((i, pin)) = held {
            bodies[i].way = way_near(&bodies[i], pin.place_inside(bodies[i].size, space), start(flow, space), space);
        }
        if anew {
            self.settle(bodies, space);
        }
        if bodies.iter().any(|b| b.old && !b.placed && !b.out && !b.leaving) && !bodies.iter().any(Body::here) {
            self.fill(bodies, space);
        }
        for b in bodies.iter_mut().filter(|b| b.placed && !b.out) {
            b.way = (b.way + step).rem_euclid(around);
        }
        let next = self.admit(bodies, space);
        self.spread(bodies, next, step, space);
        let start = start(flow, space);
        for b in bodies.iter_mut().filter(|b| b.placed && !b.out) {
            let at = circle(b, start, space);
            b.put(at[0], at[1]);
        }
        if let Some((i, pin)) = held {
            let [x, y] = pin.place_inside(bodies[i].size, space);
            bodies[i].put(x, y);
        }
        bodies.iter().any(|b| !b.out)
    }

    /// Everybody at once: the newest at the beginning, the older ones ahead of it, as many as have room.
    fn fill(&mut self, bodies: &mut [Body], space: &Space) {
        let around = length(space);
        let all: Vec<usize> = (0..bodies.len()).rev().filter(|i| !bodies[*i].out && !bodies[*i].leaving).collect();
        let mut ring: Vec<usize> = Vec::new();
        let mut full = false;
        for i in all {
            ring.push(i);
            full |= ring.len() > 1 && self.needs(bodies, &ring, space).iter().sum::<f32>() > around;
            if full {
                ring.pop();
                (bodies[i].placed, bodies[i].out) = (false, true);
            }
        }
        let needs = self.needs(bodies, &ring, space);
        let spare = (around - needs.iter().sum::<f32>()) / ring.len().max(1) as f32;
        let mut way = 0.0;
        for (i, need) in ring.into_iter().zip(needs) {
            (bodies[i].way, bodies[i].placed, bodies[i].waiting) = (way, true, false);
            way += need + spare;
        }
    }

    /// Lets those in who find a place where they come near nobody. Returns who comes next and for whom
    /// the others have to make room, and between whom that is.
    fn admit(&mut self, bodies: &mut [Body], space: &Space) -> Option<(usize, usize)> {
        let waits = |b: &Body| !b.placed && !b.out && !b.leaving;
        for b in bodies.iter_mut().filter(|b| waits(b)) {
            b.waited += if b.waiting { space.dt } else { 0.0 };
            b.waiting = true;
            b.out = b.waited > RING_PATIENCE && !b.precious;
        }
        loop {
            // Donations first; of everything else the newest matters most.
            let precious = bodies.iter().position(|b| waits(b) && b.precious);
            let new = precious.or(bodies.iter().rposition(waits))?;
            // Whoever fades away still has a place.
            let ring = ring(bodies, |b| b.placed && !b.out);
            let around = length(space);
            let far = |way: f32| way.min(around - way);
            let mut free: Option<f32> = ring.is_empty().then_some(0.0);
            let mut widest = (f32::MIN, 0);
            for (k, &a) in ring.iter().enumerate() {
                let b = ring[(k + 1) % ring.len()];
                let from = bodies[a].way + self.need(&bodies[a], &bodies[new], space);
                let ahead = (bodies[b].way - bodies[a].way).rem_euclid(around);
                let ahead = if a == b { around } else { ahead };
                let to = bodies[a].way + ahead - self.need(&bodies[new], &bodies[b], space);
                if to - from > widest.0 {
                    widest = (to - from, a);
                }
                if to < from {
                    continue;
                }
                // As near as possible to the beginning, which may lie between the two.
                let way = if to >= around && from <= around { 0.0 } else { from.rem_euclid(around) };
                let end = to.rem_euclid(around);
                let way = if way > 0.0 && far(end) < far(way) { end } else { way };
                if free.is_none_or(|best| far(way) < far(best)) {
                    free = Some(way);
                }
            }
            let Some(way) = free else {
                if bodies[new].old && bodies[new + 1..].iter().any(Body::stands) {
                    // One that comes back does not chase away those that came after it.
                    bodies[new].out = true;
                    continue;
                }
                return Some((new, widest.1));
            };
            let b = &mut bodies[new];
            (b.way, b.placed, b.waiting) = (way, true, false);
        }
    }

    /// Moves everybody a little towards the place where all of them are equally far from each other.
    /// `next`: somebody who waits for a place behind the second one.
    fn spread(&mut self, bodies: &mut [Body], next: Option<(usize, usize)>, step: f32, space: &Space) {
        let around = length(space);
        let mut ring = ring(bodies, |b| b.here() && !b.dismissed);
        if let Some((new, behind)) = next {
            let at = ring.iter().position(|i| *i == behind).map_or(0, |k| k + 1);
            ring.insert(at, new);
            bodies[new].way = bodies[behind].way;
        }
        let needs = self.needs(bodies, &ring, space);
        let long: f32 = needs.iter().sum();
        if ring.len() > 1 && long > around {
            // Too many. The ones who have been there longest go, one after another.
            let going = bodies.iter().any(|b| b.placed && !b.out && (b.leaving || b.dismissed));
            if !going && self.rest <= 0.0 {
                let stands = |b: &Body| b.here() && !b.dismissed;
                let oldest = bodies.iter().position(|b| stands(b) && !b.precious).or(bodies.iter().position(stands));
                if let Some(i) = oldest {
                    bodies[i].dismissed = true;
                    self.rest = TURN_TAKING;
                }
            }
            if next.is_some() {
                return;
            }
        }
        let spare = (around - long) / ring.len().max(1) as f32;
        // Where they would be if the first one stood at 0, and how far they are from there on average.
        let mut end = 0.0;
        let to: Vec<f32> = needs
            .iter()
            .map(|need| {
                let own = end;
                end += need + spare;
                own
            })
            .collect();
        let here = || ring.iter().zip(&to).filter(|(i, _)| bodies[**i].placed);
        let mean = here().map(|(i, to)| bodies[*i].way - to).sum::<f32>() / here().count().max(1) as f32;
        for (i, to) in ring.iter().zip(&to) {
            let b = &mut bodies[*i];
            // Nobody ever goes back, and nobody runs.
            let off = (to + mean - b.way).clamp(-0.7 * step, step);
            b.way = if b.placed { (b.way + off).rem_euclid(around) } else { b.way };
        }
    }

    /// After a change: those who come too near to each other now are apart at once, and those who have no room
    /// any more go. The one that is held stays where it is.
    fn settle(&mut self, bodies: &mut [Body], space: &Space) {
        let around = length(space);
        let held = |b: &Body| space.held == Some(b.key);
        loop {
            let ring = ring(bodies, Body::stands);
            let needs = self.needs(bodies, &ring, space);
            let long: f32 = needs.iter().sum();
            if ring.len() < 2 {
                return;
            }
            if long > around {
                let may = |b: &Body| b.stands() && !held(b);
                let oldest = bodies.iter().position(|b| may(b) && !b.precious).or(bodies.iter().position(may));
                let Some(i) = oldest else { return };
                bodies[i].dismissed = true;
                continue;
            }
            let ahead = |k: usize| {
                let next = ring[(k + 1) % ring.len()];
                (bodies[next].way - bodies[ring[k]].way).rem_euclid(around)
            };
            if (0..ring.len()).all(|k| ahead(k) >= needs[k] - 0.5) {
                return;
            }
            let first = ring.iter().position(|i| held(&bodies[*i])).unwrap_or(0);
            let spare = (around - long) / ring.len() as f32;
            let mut way = bodies[ring[first]].way;
            for k in (first..ring.len()).chain(0..first) {
                bodies[ring[k]].way = way.rem_euclid(around);
                way += needs[k] + spare;
            }
            return;
        }
    }

    /// How far each of them has to be behind the next one, all around.
    fn needs(&mut self, bodies: &[Body], ring: &[usize], space: &Space) -> Vec<f32> {
        let next = ring.iter().cycle().skip(1);
        ring.iter().zip(next).map(|(a, b)| self.need(&bodies[*a], &bodies[*b], space)).collect()
    }

    /// How far apart two messages have to be on their way so that they never come closer to each other
    /// than the gap: a long one has less way to go than a short one, so that differs from side to side.
    fn need(&mut self, a: &Body, b: &Body, space: &Space) -> f32 {
        let whole = |b: &Body| b.size.map(|v| v.ceil().max(0.0) as u32);
        let (mut a, mut b) = (whole(a), whole(b));
        if a > b {
            std::mem::swap(&mut a, &mut b);
        }
        let gap = self.picture[2];
        *self.known.entry([a[0], a[1], b[0], b[1]]).or_insert_with(|| {
            let around = length(space);
            let size = |s: [u32; 2]| s.map(|v| v as f32);
            let (own, other) = (tour(size(a), space), tour(size(b), space));
            let meet = |apart: f32| {
                let steps = apart / around * LOOKS as f32;
                let (whole, part) = (steps as usize, steps.fract());
                (0..LOOKS).any(|k| {
                    let (p, q) = (other[(k + whole) % LOOKS], other[(k + whole + 1) % LOOKS]);
                    (0..2).all(|i| {
                        let (p, own) = (p[i] + (q[i] - p[i]) * part, own[k][i]);
                        own < p + b[i] as f32 + gap && p < own + a[i] as f32 + gap
                    })
                })
            };
            // At the far end of the picture at the latest: more room there is not.
            let (mut near, mut far) = (0.0, around / 2.0);
            for _ in 0..12 {
                let middle = (near + far) / 2.0;
                if meet(middle) { near = middle } else { far = middle }
            }
            far
        })
    }
}

/// Those on the way around, in their order.
fn ring(bodies: &[Body], there: impl Fn(&Body) -> bool) -> Vec<usize> {
    let mut ring: Vec<usize> = (0..bodies.len()).filter(|i| there(&bodies[*i])).collect();
    ring.sort_by(|a, b| bodies[*a].way.total_cmp(&bodies[*b].way));
    ring
}

/// How long the way around is.
fn length(space: &Space) -> f32 {
    2.0 * (space.length(0).max(1.0) + space.length(1).max(1.0))
}

/// The middle of the side messages come from, from the upper left corner on.
fn start(flow: &Flow, space: &Space) -> f32 {
    match flow.from {
        Side::Top => space.length(0) * 0.5,
        Side::Right => space.length(0) + space.length(1) * 0.5,
        Side::Bottom => space.length(0) * 1.5 + space.length(1),
        Side::Left => 2.0 * space.length(0) + space.length(1) * 1.5,
    }
}

/// Places on the way around that are compared.
const LOOKS: usize = 120;

/// Where a message of this size is on one whole way around.
fn tour(size: [f32; 2], space: &Space) -> [[f32; 2]; LOOKS] {
    let still = Body { size, ..Body::default() };
    std::array::from_fn(|k| circle(&still, length(space) * k as f32 / LOOKS as f32, space))
}

/// The upper left corner of a message on its way around, with the corners of the way rounded.
fn circle(b: &Body, start: f32, space: &Space) -> [f32; 2] {
    let round = 0.2 * space.length(0).min(space.length(1));
    let mut sum = [0.0; 2];
    const STEPS: i32 = 4;
    for k in -STEPS..=STEPS {
        let at = corner(b, start + b.way + round * k as f32 / STEPS as f32, space);
        sum = [sum[0] + at[0], sum[1] + at[1]];
    }
    let n = (2 * STEPS + 1) as f32;
    [sum[0] / n, sum[1] / n]
}

/// How far along its way a message is when it is as near as possible to this place.
fn way_near(b: &Body, to: [f32; 2], start: f32, space: &Space) -> f32 {
    let around = length(space);
    let off = |way: f32| {
        let at = circle(&Body { way, ..b.clone() }, start, space);
        (at[0] - to[0]).hypot(at[1] - to[1])
    };
    let mut step = around / LOOKS as f32;
    let mut way = (0..LOOKS).map(|k| k as f32 * step).min_by(|a, b| off(*a).total_cmp(&off(*b))).unwrap_or_default();
    while step > 0.1 {
        step /= 2.0;
        way = [way, way - step, way + step].into_iter().min_by(|a, b| off(*a).total_cmp(&off(*b))).unwrap_or(way);
    }
    way.rem_euclid(around)
}

fn corner(b: &Body, way: f32, space: &Space) -> [f32; 2] {
    let [w, h] = [space.length(0).max(1.0), space.length(1).max(1.0)];
    let way = way.rem_euclid(2.0 * (w + h));
    let (col, row) = if way < w {
        (way / w, 0.0)
    } else if way < w + h {
        (1.0, (way - w) / h)
    } else if way < 2.0 * w + h {
        (1.0 - (way - w - h) / w, 1.0)
    } else {
        (0.0, 1.0 - (way - 2.0 * w - h) / h)
    };
    [space.area[0] + (w - b.size[0]) * col, space.area[1] + (h - b.size[1]) * row]
}

/// Everybody walks about along one edge of the picture, each with the last thing they said. Nobody
/// walks through anybody: the ground between two neighbours belongs to whoever has chosen it.
///
/// `way` is where somebody is (the middle of the message), `pace` where they want to go, `waited` how
/// long they still rest or, before they have come, how long they wait.
pub(super) fn walk(bodies: &mut [Body], flow: &Flow, space: &Space, anew: bool, pin: Option<Pin>) -> bool {
    let gap = flow.gap.max(0.0) * space.scale;
    if let Some(pin) = pin
        && let Some(b) = bodies.iter_mut().find(|b| b.key == pin.key && b.stands())
    {
        b.way = pin.place_inside(b.size, space)[0] + b.size[0] / 2.0;
        b.pace = b.way;
    }
    if anew {
        step_apart(bodies, flow, gap, space);
    }
    for i in 0..bodies.len() {
        if bodies[i].placed || bodies[i].out || bodies[i].leaving {
            continue;
        }
        // Whoever speaks again goes on from where they are; what they said before is gone.
        let person = bodies[i].person;
        if bodies[i + 1..].iter().any(|o| o.person == person && !o.leaving && !o.out) {
            bodies[i].out = true;
            continue;
        }
        let mut before = None;
        for o in bodies[..i].iter_mut().filter(|o| o.person == person && !o.leaving && !o.out) {
            o.out = true;
            if o.placed {
                before = Some((o.way, o.pace, o.waited, o.steps));
            }
        }
        if let Some(before) = before {
            let b = &mut bodies[i];
            (b.way, b.pace, b.waited, b.steps) = before;
            (b.placed, b.waiting, b.old) = (true, false, true);
        }
    }
    // From the newest to the oldest: when not all of them fit, the newest matter most.
    for i in (0..bodies.len()).rev() {
        if bodies[i].placed || bodies[i].out || bodies[i].leaving {
            continue;
        }
        // One that comes back does not chase away those that came after it.
        let back = bodies[i].old && bodies[i + 1..].iter().any(Body::stands);
        let many = back && bodies.iter().filter(|b| b.stands()).count() >= flow.max as usize;
        let at = if many { None } else { entrance(bodies, i, gap, space) };
        let b = &mut bodies[i];
        match at {
            Some(at) => {
                (b.way, b.pace, b.steps, b.waited) = (at, at, 1, 1.0 + 2.0 * b.luck(21));
                (b.placed, b.waiting) = (true, false);
            }
            None if back => b.out = true,
            None => {
                if !b.waiting {
                    (b.waiting, b.waited) = (true, 0.0);
                    bodies[i].way = widest(bodies, i, space);
                }
                bodies[i].waited += space.dt;
            }
        }
    }
    make_way(bodies, flow, gap, space);

    let speed = flow.speed * space.scale * 0.5;
    let mut arrived = Vec::new();
    for (i, b) in bodies.iter_mut().enumerate().filter(|(_, b)| b.placed && !b.out) {
        let far = b.pace - b.way;
        let quick = speed * (0.6 + 0.8 * chance(b.person as u32, 22));
        let mut hop = [0.0; 2];
        if b.leaving || b.waited > 0.0 {
            b.waited -= space.dt;
        } else if far.abs() <= quick * space.dt {
            b.way = b.pace;
            b.steps = b.steps.wrapping_add(1);
            arrived.push(i);
            b.waited = 0.6 + 3.4 * chance(b.person as u32 ^ b.steps, 23);
        } else {
            b.way += quick * space.dt * far.signum();
            // Steps: a little up and down, a little from side to side.
            let stride = b.way / (22.0 * space.scale).max(1.0);
            hop = [stride.sin() * 3.0, -(stride.sin().abs()) * 5.0 * space.scale];
        }
        let half = b.size[0] / 2.0;
        let x = (b.way - half).min(space.area[2] - b.size[0]).max(space.area[0]);
        let y = if flow.from == Side::Top { space.area[1] - hop[1] } else { space.area[3] - b.size[1] + hop[1] };
        (b.x, b.y) = (crate::motion::Spring::new(x), crate::motion::Spring::new(y));
        b.turn = hop[0];
    }
    for i in arrived {
        // Anywhere on their own ground.
        let [from, to] = ground(bodies, i, gap, space);
        let b = &mut bodies[i];
        b.pace = if to > from { from + (to - from) * chance(b.person as u32 ^ b.steps, 24) } else { b.way };
    }
    bodies.iter().any(|b| !b.out)
}

/// After a change: everybody has room at once, as near as possible to where they are, and those who find none go.
/// The one that is held does not move.
fn step_apart(bodies: &mut [Body], flow: &Flow, gap: f32, space: &Space) {
    let held = |b: &Body| space.held == Some(b.key);
    let mut row: Vec<usize> = (0..bodies.len()).filter(|i| bodies[*i].stands()).collect();
    let long = |row: &[usize]| row.iter().map(|i| bodies[*i].size[0] + gap).sum::<f32>() - gap;
    while row.len() > 1 && (row.len() > flow.max as usize || long(&row) > space.length(0)) {
        let least = |i: &usize| (held(&bodies[*i]), bodies[*i].precious, *i);
        let Some(going) = (0..row.len()).min_by_key(|k| least(&row[*k])) else { break };
        row.remove(going);
    }
    for (i, b) in bodies.iter_mut().enumerate() {
        b.dismissed |= b.stands() && !row.contains(&i);
    }
    row.sort_by(|a, b| bodies[*a].way.total_cmp(&bodies[*b].way));
    let fixed = row.iter().position(|i| held(&bodies[*i]));
    let half = |i: usize| bodies[i].size[0] / 2.0;
    // Where the middle of each of them may be at most to the left and at most to the right.
    let mut to: Vec<f32> = row.iter().map(|i| bodies[*i].way).collect();
    let mut edge = space.area[0];
    for (k, i) in row.iter().enumerate() {
        to[k] = if fixed == Some(k) { to[k] } else { to[k].max(edge + half(*i)) };
        edge = to[k] + half(*i) + gap;
    }
    let mut edge = space.area[2];
    for (k, i) in row.iter().enumerate().rev() {
        to[k] = if fixed == Some(k) { to[k] } else { to[k].min(edge - half(*i)) };
        edge = to[k] - half(*i) - gap;
    }
    let fixed = fixed.map(|k| (to[k], half(row[k]) + gap - 0.5));
    for (at, i) in to.into_iter().zip(row) {
        let b = &mut bodies[i];
        // Pushed out of the picture, or between its edge and the one that does not move.
        let outside = at - b.size[0] / 2.0 < space.area[0] - 0.5;
        let squeezed = fixed.is_some_and(|(middle, half)| (at - middle).abs() < half + b.size[0] / 2.0);
        b.dismissed |= (outside || squeezed) && space.held != Some(b.key);
        if (at - b.way).abs() > 0.5 {
            (b.way, b.pace) = (at, at);
        }
    }
    // Whoever was on the way somewhere may not walk through their neighbours to get there.
    for i in 0..bodies.len() {
        if bodies[i].stands() {
            let [from, to] = ground(bodies, i, gap, space);
            let b = &mut bodies[i];
            b.pace = if from <= to { b.pace.clamp(from, to) } else { b.way };
        }
    }
}

/// The ground somebody stands on or will walk over: nobody else goes there.
fn stride(b: &Body) -> [f32; 2] {
    let half = b.size[0] / 2.0;
    [b.way.min(b.pace) - half, b.way.max(b.pace) + half]
}

/// From where to where the middle of somebody may go without meeting anybody.
fn ground(bodies: &[Body], i: usize, gap: f32, space: &Space) -> [f32; 2] {
    let b = &bodies[i];
    let half = b.size[0] / 2.0;
    let mut own = [space.area[0] + half, space.area[2] - half];
    for (k, o) in bodies.iter().enumerate().filter(|(k, o)| *k != i && o.placed && !o.out) {
        let [from, to] = stride(o);
        if (o.way, k) < (b.way, i) {
            own[0] = own[0].max(to + gap + half);
        } else {
            own[1] = own[1].min(from - gap - half);
        }
    }
    own
}

/// The middle of a free place for somebody new, somewhere in the largest gap between the others.
fn entrance(bodies: &[Body], i: usize, gap: f32, space: &Space) -> Option<f32> {
    let b = &bodies[i];
    let half = b.size[0] / 2.0;
    let mut taken: Vec<[f32; 2]> = bodies.iter().filter(|o| o.placed && !o.out).map(stride).collect();
    if taken.is_empty() && half * 2.0 >= space.length(0) {
        return Some(space.area[0] + half);
    }
    // The others have made room for it.
    let clear = |[from, to]: &[f32; 2]| to + gap <= b.way - half + 0.5 || *from >= b.way + half + gap - 0.5;
    if b.waiting && taken.iter().all(clear) {
        return Some(b.way);
    }
    taken.sort_by(|a, b| a[0].total_cmp(&b[0]));
    // Nobody stands behind the edges.
    taken.push([space.area[2] + gap; 2]);
    let mut from = space.area[0] - gap;
    let mut best: Option<[f32; 2]> = None;
    for [left, right] in taken {
        let free = [from + gap + half, left - gap - half];
        if free[1] >= free[0] && best.is_none_or(|b| free[1] - free[0] > b[1] - b[0]) {
            best = Some(free);
        }
        from = from.max(right);
    }
    best.map(|[from, to]| from + (to - from) * b.luck(20))
}

/// Where somebody who has to wait will come in: in the middle of the widest gap between those who are
/// there, or at an edge.
fn widest(bodies: &[Body], i: usize, space: &Space) -> f32 {
    let half = bodies[i].size[0] / 2.0;
    let mut all: Vec<[f32; 2]> = bodies.iter().filter(|o| o.here()).map(|o| [o.way, o.size[0] / 2.0]).collect();
    all.sort_by(|a, b| a[0].total_cmp(&b[0]));
    all.push([space.area[2], 0.0]);
    let (mut from, mut best) = (space.area[0], [f32::MIN, space.area[0]]);
    for [middle, own] in all {
        if middle - own - from > best[0] {
            best = [middle - own - from, (middle - own + from) / 2.0];
        }
        from = middle + own;
    }
    best[1].min(space.area[2] - half).max(space.area[0] + half)
}

/// Sends those apart who stand too close, because one of them says something longer now or because
/// somebody new needs a place, and lets the oldest go when there are too many.
fn make_way(bodies: &mut [Body], flow: &Flow, gap: f32, space: &Space) {
    let stands = |b: &Body| b.here() && !b.dismissed;
    let waits = |b: &Body| b.waiting && !b.out && !b.leaving;
    let mut row: Vec<usize> = (0..bodies.len()).filter(|i| stands(&bodies[*i])).collect();
    // Donations first, then whoever has waited the longest.
    let next = bodies.iter().position(|b| waits(b) && b.precious).or(bodies.iter().position(waits));
    row.extend(next);
    let long: f32 = row.iter().map(|i| bodies[*i].size[0] + gap).sum();
    if row.len() > flow.max as usize || (row.len() > 1 && long - gap > space.length(0)) {
        let going = bodies.iter().any(|b| b.placed && !b.out && (b.leaving || b.dismissed));
        let patient = next.is_some_and(|i| !bodies[i].precious && bodies[i].waited < TURN_TAKING);
        if !going && !patient {
            let oldest = bodies.iter().position(|b| stands(b) && !b.precious).or(bodies.iter().position(stands));
            if let Some(i) = oldest {
                bodies[i].dismissed = true;
            }
        }
        return;
    }
    row.sort_by(|a, b| bodies[*a].way.total_cmp(&bodies[*b].way));
    let ground = |i: usize| {
        let b = &bodies[i];
        if b.placed { stride(b) } else { [b.way - b.size[0] / 2.0, b.way + b.size[0] / 2.0] }
    };
    let close = |w: &[usize]| ground(w[1])[0] < ground(w[0])[1] + gap - 0.5;
    let outside = |i: &usize| {
        let [from, to] = ground(*i);
        from < space.area[0] - 0.5 || to > space.area[2] + 0.5
    };
    if !row.windows(2).any(close) && !row.iter().any(outside) {
        return;
    }
    // Everybody as near as possible to where they are.
    let mut to: Vec<f32> = row.iter().map(|i| bodies[*i].way).collect();
    let mut edge = space.area[0];
    for (at, i) in to.iter_mut().zip(&row) {
        let half = bodies[*i].size[0] / 2.0;
        *at = at.max(edge + half);
        edge = *at + half + gap;
    }
    let mut edge = space.area[2];
    for (at, i) in to.iter_mut().zip(&row).rev() {
        let half = bodies[*i].size[0] / 2.0;
        *at = at.min(edge - half);
        edge = *at - half - gap;
    }
    for (at, i) in to.into_iter().zip(row) {
        let b = &mut bodies[i];
        if b.placed {
            (b.pace, b.waited) = (at, 0.0);
        } else {
            b.way = at;
        }
    }
}
