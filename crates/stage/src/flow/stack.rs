//! Messages that stand still: a column, a row, scattered places, one at a time.

use std::cmp::Reverse;

use super::{Body, Pin, Space, direction};
use crate::design::{Flow, Place};
use crate::motion::Spring;

/// One after another, the newest at one end. Older ones make room, and whoever is new comes in the
/// way the others move, as if all of them were written on one strip: nobody ever covers anybody.
/// Returns whether anything is on its way, and where those that stay begin and end.
pub(super) fn stack(bodies: &mut [Body], flow: &Flow, space: &Space, pin: Option<Pin>) -> (bool, Option<[f32; 2]>) {
    let (axis, far) = direction(flow);
    let gap = flow.gap * space.scale;
    // Which messages stand close to the one that is a little older.
    let close: Vec<bool> =
        (0..bodies.len()).map(|i| if far { bodies[i].joined } else { i > 0 && bodies[i - 1].joined }).collect();
    let mut edge = if far { space.area[axis + 2] } else { space.area[axis] };
    // Whatever leaves at the far end keeps moving with the others instead of being run over.
    let last_here = bodies.iter().position(|b| !b.leaving).unwrap_or(bodies.len());
    let mut ats: Vec<Option<f32>> = vec![None; bodies.len()];
    for (i, b) in bodies.iter().enumerate().rev() {
        if b.out || (b.leaving && (i > last_here || !b.placed)) {
            continue;
        }
        let gap = if close[i] { (gap * 0.4).min(3.0 * space.scale) } else { gap };
        let at = if far { edge - b.size[axis] } else { edge };
        edge = if far { at - gap } else { at + b.size[axis] + gap };
        ats[i] = Some(at);
    }
    // One of them does not move, or has to be seen at least: then the whole strip moves.
    if let Some(i) = bodies.iter().position(|b| space.held == Some(b.key))
        && let Some(at) = ats[i]
    {
        let [first, last] = [space.area[axis], space.area[axis + 2] - bodies[i].size[axis]];
        let to = pin.map_or(at.min(last).max(first), |pin| pin.place(bodies[i].size)[axis]);
        ats.iter_mut().flatten().for_each(|place| *place += to - at);
    }
    let mut extent: Option<[f32; 2]> = None;
    let [from, to] = [space.area[axis] - 0.5, space.area[axis + 2] + 0.5];
    // From the newest to the oldest: where they should be, and how much of them is hidden there.
    let mut places: Vec<Option<([f32; 2], f32)>> = vec![None; bodies.len()];
    for (i, b) in bodies.iter_mut().enumerate().rev() {
        let Some(at) = ats[i] else { continue };
        let newest = extent.is_none() || space.held == Some(b.key);
        b.inside = newest || (at >= from && at + b.size[axis] <= to);
        let fits = b.inside || !space.whole;
        if !b.leaving && fits {
            let [from, to] = extent.unwrap_or([f32::MAX, f32::MIN]);
            extent = Some([from.min(at), to.max(at + b.size[axis])]);
        }
        let mut place = [space.across(1 - axis, b.size[1 - axis], flow, b); 2];
        place[axis] = at.round();
        places[i] = Some((place, if fits || b.leaving { 0.0 } else { 100.0 }));
    }
    // From the oldest to the newest: how they get there.
    let off = |b: &Body, place: [f32; 2]| b.side(axis).shifted(-place[axis]);
    let mut moving = false;
    let mut before: Option<Spring> = None;
    for i in 0..bodies.len() {
        let Some((place, hidden)) = places[i] else { continue };
        if !bodies[i].placed {
            let own = bodies[i].size[axis] + gap;
            let way = before.unwrap_or_else(|| {
                if !bodies[i].old {
                    return Spring::new(if far { own } else { -own });
                }
                // One that was there all along comes back into view together with the next one.
                let next = (i + 1..bodies.len()).find(|k| bodies[*k].placed && places[*k].is_some());
                next.and_then(|k| Some(off(&bodies[k], places[k]?.0))).unwrap_or_default()
            });
            let b = &mut bodies[i];
            b.put(place[0], place[1]);
            *b.side_mut(axis) = way.shifted(place[axis]);
            b.hidden.jump(hidden);
        } else if bodies[i].was != bodies[i].size {
            // It grows towards the older ones; its other end stays where it is.
            let b = &mut bodies[i];
            if far {
                *b.side_mut(axis) = b.side(axis).shifted(b.was[axis] - b.size[axis]);
            }
            let before = space.across(1 - axis, b.was[1 - axis], flow, b);
            *b.side_mut(1 - axis) = b.side(1 - axis).shifted(place[1 - axis] - before);
        }
        let b = &mut bodies[i];
        before = Some(off(b, place));
        if !b.leaving {
            moving |= b.hidden.go(hidden, space.dt, space.pull);
        }
        moving |= b.x.go(place[0], space.dt, space.pull);
        moving |= b.y.go(place[1], space.dt, space.pull);
    }
    (moving, extent)
}

/// The area as messages see it that stand anywhere in it.
struct Field<'a> {
    flow: &'a Flow,
    space: &'a Space,
    gap: f32,
    /// Where the streamer wants to see the game and not the chat.
    clear: Body,
}

impl<'a> Field<'a> {
    fn new(flow: &'a Flow, space: &'a Space) -> Field<'a> {
        let clear = flow.clear / 200.0;
        let middle = [0, 1].map(|a| (space.area[a] + space.area[a + 2]) / 2.0);
        let clear = Body {
            to: [middle[0] - space.length(0) * clear, middle[1] - space.length(1) * clear],
            size: [space.length(0) * clear * 2.0, space.length(1) * clear * 2.0],
            ..Body::default()
        };
        Field { flow, space, gap: flow.gap.max(0.0) * space.scale, clear }
    }

    /// Where something of this size stands: `part` goes from 0 to 1, across and down.
    fn place(&self, size: [f32; 2], part: [f32; 2]) -> [f32; 2] {
        let reach = self.flow.spread / 100.0;
        [0, 1].map(|a| {
            let room = (self.space.length(a) - size[a]).max(0.0);
            (self.space.area[a] + room * (0.5 + (part[a] - 0.5) * reach)).round()
        })
    }

    /// Which part of the way it is there, as near as [`Field::place`] gets; what cannot be said is as it was.
    fn part(&self, size: [f32; 2], at: [f32; 2], was: [f32; 2]) -> [f32; 2] {
        let reach = self.flow.spread / 100.0;
        [0, 1].map(|a| {
            let room = self.space.length(a) - size[a];
            let off = at[a] - self.space.area[a] - room / 2.0;
            if room * reach > 1.0 { (0.5 + off / (room * reach)).clamp(0.0, 1.0) } else { was[a] }
        })
    }

    /// How much of the place is taken already; donations count more, and so does what has to stay free.
    fn taken<'b>(&self, at: [f32; 2], size: [f32; 2], others: impl Iterator<Item = &'b Body>) -> f32 {
        let of = |o: &Body| overlap(at, size, o, self.gap) * if o.precious { 4.0 } else { 1.0 };
        others.map(of).sum::<f32>() + overlap(at, size, &self.clear, 0.0) * 4.0
    }

    /// The place of which the least is taken, and of several the one next to `near`: which part of the way that is,
    /// and how much is taken.
    fn best<'b, I: Iterator<Item = &'b Body>>(
        &self,
        size: [f32; 2],
        near: [f32; 2],
        others: impl Fn() -> I,
    ) -> ([f32; 2], f32) {
        /// So many columns and rows are looked through.
        const GRID: u32 = 24;
        let far = |at: [f32; 2]| (at[0] - near[0]).hypot(at[1] - near[1]);
        let part = |k: u32| k as f32 / (GRID - 1) as f32;
        let mut best = ([0.5; 2], f32::MAX, f32::MAX);
        for part in (0..GRID * GRID).map(|k| [part(k % GRID), part(k / GRID)]) {
            let at = self.place(size, part);
            let found = (self.taken(at, size, others()), far(at));
            if found < (best.1, best.2) {
                best = (part, found.0, found.1);
            }
        }
        (best.0, best.1)
    }

    /// After a change: everybody stays where they are if they can, or finds the nearest free place. Donations and
    /// the newest messages choose first, and who finds none has to go.
    fn arrange_anew(&self, bodies: &mut [Body], pin: Option<Pin>) {
        let held = self.space.held;
        let mut order: Vec<usize> = (0..bodies.len()).filter(|i| bodies[*i].stands()).collect();
        order.sort_by_key(|i| (held != Some(bodies[*i].key), !bodies[*i].precious, Reverse(*i)));
        let mut settled: Vec<usize> = Vec::with_capacity(order.len());
        for i in order {
            let b = &bodies[i];
            let others = || settled.iter().map(|k| &bodies[*k]);
            let bearable = |at: [f32; 2]| others().all(|o| overlap(at, b.size, o, 0.0) == 0.0);
            let free = |at: &[f32; 2]| self.taken(*at, b.size, others()) == 0.0;
            let home = self.place(b.size, b.home);
            let aside = self.place(b.size, self.part(b.size, b.to, b.home));
            let (mut own, mut to) = (b.home, Some(home));
            if held == Some(b.key) {
                if let Some(pin) = pin {
                    let at = pin.place_inside(b.size, self.space);
                    (own, to) = (self.part(b.size, at, b.home), Some(at));
                }
            } else if !free(&home) && !free(&aside) {
                let (part, taken) = self.best(b.size, home, others);
                let best = self.place(b.size, part);
                to = if taken == 0.0 { Some(best) } else { [home, best].into_iter().find(|at| bearable(*at)) };
            } else if !free(&home) {
                to = Some(aside);
            }
            let b = &mut bodies[i];
            b.home = own;
            match to {
                Some(to) => {
                    b.to = to;
                    settled.push(i);
                }
                None => b.dismissed = true,
            }
        }
    }
}

/// Every message gets a free place, if there is one. Whoever cannot be read any more because of a
/// newer one goes.
pub(super) fn free(bodies: &mut [Body], flow: &Flow, space: &Space, anew: bool, pin: Option<Pin>) -> bool {
    /// Places tried by chance before all of them are looked through.
    const TRIES: u32 = 40;
    let field = Field::new(flow, space);
    if anew {
        field.arrange_anew(bodies, pin);
    }
    let mut moving = false;
    for i in 0..bodies.len() {
        let b = &bodies[i];
        if b.out || b.leaving {
            continue;
        }
        if b.placed {
            let b = &mut bodies[i];
            moving |= b.x.go(b.to[0], space.dt, space.pull);
            moving |= b.y.go(b.to[1], space.dt, space.pull);
            continue;
        }
        let size = b.size;
        let others = || bodies.iter().filter(|o| o.stands());
        let mut tries = (0..TRIES).map(|k| [b.luck(k * 2), b.luck(k * 2 + 1)]);
        let lucky = tries.find(|part| field.taken(field.place(size, *part), size, others()) == 0.0);
        let (part, taken) = lucky.map(|part| (part, 0.0)).unwrap_or_else(|| {
            let first = field.place(size, [b.luck(0), b.luck(1)]);
            field.best(size, first, others)
        });
        // One that comes back does not chase away those that came after it.
        if b.old && taken > 0.0 && bodies[i + 1..].iter().any(Body::stands) {
            bodies[i].out = true;
            continue;
        }
        let at = field.place(size, part);
        for o in bodies.iter_mut().filter(|o| o.here()) {
            // Two on top of each other can be read by nobody.
            o.dismissed |= overlap(at, size, o, 0.0) > 0.0;
        }
        let b = &mut bodies[i];
        (b.to, b.home) = (at, part);
        b.put(at[0], at[1]);
        moving = true;
    }
    moving
}

/// How much two messages cover of each other when each of them wants this much air around it, in
/// pixels.
fn overlap(at: [f32; 2], size: [f32; 2], other: &Body, gap: f32) -> f32 {
    let o = other.to;
    let side = |a: usize| ((at[a] + size[a]).min(o[a] + other.size[a]) - at[a].max(o[a]) + gap).max(0.0);
    side(0) * side(1)
}

/// Nobody can read faster than this, in seconds.
const GLANCE: f32 = 0.9;

/// One message at a time. Donations wait for their turn; of everything else only the newest is worth
/// showing. Returns whether something changes right now, and after how many seconds it will.
pub(super) fn single(bodies: &mut [Body], flow: &Flow, space: &Space) -> (bool, Option<f32>) {
    let waits = |b: &Body| !b.placed && !b.leaving && !b.out;
    let held = |b: &Body| space.held == Some(b.key);
    let patient = |b: &Body| b.precious && !b.old;
    let newest = bodies.iter().position(|b| waits(b) && held(b));
    let newest = newest.or(bodies.iter().rposition(|b| waits(b) && !patient(b)));
    let shown = bodies.iter().rposition(|b| b.placed && !b.out);
    for (i, b) in bodies.iter_mut().enumerate().filter(|(_, b)| waits(b) && !patient(b)) {
        // What was there before anybody looked had its moment already, and so had what came before the one that is
        // shown now.
        let had = b.old && (flow.life > 0.0 && !b.stays || shown > Some(i));
        b.out = Some(i) != newest || had && !held(b);
    }
    let next = bodies.iter().position(|b| waits(b) && patient(b)).or(newest.filter(|i| !bodies[*i].out));
    let mut until = None;
    if let Some(now) = bodies.iter().position(Body::here) {
        let hurry = next.is_some_and(|n| patient(&bodies[n]));
        let b = &mut bodies[now];
        let time = match next {
            // A donation does not have to wait until small talk has been read to the end.
            Some(_) if hurry && !b.precious => Some((b.need * 0.6).max(GLANCE)),
            Some(_) => Some(b.need.max(GLANCE)),
            None if flow.life > 0.0 && !b.stays => Some(flow.life.max(b.need)),
            None => None,
        };
        match time {
            _ if space.still => {}
            Some(time) if b.age >= time && !space.paused => b.dismissed = true,
            Some(time) => until = Some((time - b.age).max(0.02)),
            None => {}
        }
    }
    let free = !space.paused && !bodies.iter().any(|b| b.placed && !b.out);
    let mut moving = false;
    for (i, b) in bodies.iter_mut().enumerate().filter(|(_, b)| !b.out) {
        if !b.placed {
            b.waiting = !(free && next == Some(i));
            if b.waiting {
                continue;
            }
        }
        let [col, row] = place(flow.at);
        let to = [(0, col), (1, row)]
            .map(|(a, part)| (space.area[a] + ((space.length(a) - b.size[a]) * part).max(0.0)).round());
        if !b.placed || b.was != b.size {
            moving |= !b.placed;
            b.put(to[0], to[1]);
        }
        moving |= b.x.go(to[0], space.dt, space.pull);
        moving |= b.y.go(to[1], space.dt, space.pull);
    }
    (moving, until)
}

/// The column and the row of a place, from 0 to 1.
pub fn place(at: Place) -> [f32; 2] {
    match at {
        Place::TopLeft => [0.0, 0.0],
        Place::Top => [0.5, 0.0],
        Place::TopRight => [1.0, 0.0],
        Place::Left => [0.0, 0.5],
        Place::Center => [0.5, 0.5],
        Place::Right => [1.0, 0.5],
        Place::BottomLeft => [0.0, 1.0],
        Place::Bottom => [0.5, 1.0],
        Place::BottomRight => [1.0, 1.0],
    }
}
