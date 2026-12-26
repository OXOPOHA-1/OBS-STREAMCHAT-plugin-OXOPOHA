//! A card at one moment: arriving, standing, leaving, letter by letter if need be.

use streamchat_draw::{Plane, chance};

use super::{ALONE, Built, Count, Group, Unit};
use crate::colors::Rgba;
use crate::design::{Idle, Motion, Move, Unit as By, What, var::Facts};
use crate::motion::{Pose, Thing};
use crate::pen::Pen;

/// The moment a card is shown at.
#[derive(Clone, Copy, Debug)]
pub struct Moment {
    /// Milliseconds since it arrived.
    pub age: f32,
    /// How many times faster than usual it arrives.
    pub haste: f32,
    /// Milliseconds since it began to leave, and how many times faster than usual it does.
    pub leaving: Option<(f32, f32)>,
    /// It takes the place of a message that has just left, and another one will take its place. When only
    /// letters come and go, the boxes stand all the time then.
    pub takes: bool,
    pub gives: bool,
    /// Where its upper left corner is.
    pub at: [f32; 2],
    /// In degrees, on top of how it stands anyway.
    pub turn: f32,
    pub alpha: f32,
    /// A number of its own.
    pub seed: u32,
    pub scale: f32,
    pub source: [f32; 2],
    /// How much of what moves all the time is to be seen, 0 to 1.
    pub lively: f32,
    /// Moves the number of a combo.
    pub punch: Pose,
    /// How much of its time is left, 0 to 1.
    pub left: f32,
}

/// The longest a box takes to come when its letters come one by one, in milliseconds.
const BOX: f32 = 200.0;
/// What a moderator took away is gone after this time, in milliseconds, however long the design
/// takes to say goodbye.
pub const AT_ONCE: f32 = 200.0;

fn how_many(count: &Count, what: What) -> u32 {
    match what {
        What::All => count.all,
        What::Name => count.name,
        What::Text => count.text,
    }
}

impl Built {
    fn count(&self, by: By, what: What) -> u32 {
        match by {
            By::Card => 1,
            By::Word => how_many(&self.word_count, what),
            By::Letter => how_many(&self.letter_count, what),
        }
    }

    /// How long all of it takes to arrive or to leave, in milliseconds.
    pub fn length(&self, m: &Move) -> f32 {
        m.length(self.count(m.unit, m.what).max(1))
    }

    /// How long it takes until a new message has come to rest.
    fn settled(&self, m: &Move) -> f32 {
        m.settled(self.count(m.unit, m.what).max(1))
    }

    /// Whether it changes from one picture to the next.
    pub fn moves(&self, motion: &Motion, m: &Moment) -> bool {
        m.leaving.is_some()
            || self.runs
            || m.age * m.haste < self.settled(&motion.arrive)
            || motion.idle.iter().any(|i| i.strength(m.age / 1000.0) > 0.0)
    }

    /// Whether the message is gone.
    pub fn has_left(&self, motion: &Motion, ms: f32) -> bool {
        ms >= self.length(&motion.leave)
    }

    pub fn show(&self, motion: &Motion, m: &Moment, pen: &mut Pen<'_>) {
        let facts = Facts {
            t: m.age / 1000.0,
            p: 1.0,
            n: 1.0,
            q: chance(m.seed, 11),
            r: chance(m.seed, 12),
            // Lengths of a design, like everything else in it.
            source: m.source.map(|v| v / m.scale),
            own: self.size.map(|v| v / m.scale),
            ..Facts::default()
        };
        let whole = Thing {
            pivot: [self.size[0] / 2.0, self.size[1] / 2.0],
            size: self.size,
            em: self.em,
            scale: m.scale,
            mirror: self.mirror,
        };
        // The card as a whole.
        let mut card = Pose { alpha: m.alpha, ..Pose::REST };
        let mut boxes = 1.0;
        let since = m.age * m.haste;
        let arriving = since < self.settled(&motion.arrive);
        if arriving {
            if motion.arrive.unit == By::Card {
                card = card.then(&motion.arrive.arriving(since, &whole, &facts));
            } else if !m.takes {
                boxes *= (since / motion.arrive.ms.clamp(1.0, BOX)).clamp(0.0, 1.0);
            }
        }
        for idle in motion.idle.iter().filter(|i| i.unit == By::Card) {
            card = card.then(&idle.pose(&whole, &facts, m.lively));
        }
        if self.turn + m.turn != 0.0 {
            let turn = Plane::turn(self.turn + m.turn).around(whole.pivot[0], whole.pivot[1]);
            card.plane = card.plane.then(&turn);
        }
        if let Some((ms, faster)) = m.leaving {
            let ms = ms * faster;
            let facts = Facts { t: ms / 1000.0, ..facts };
            if motion.leave.unit == By::Card {
                card = card.then(&motion.leave.leaving(ms, &whole, &facts));
            } else if !m.gives {
                let last = self.length(&motion.leave);
                boxes *= ((last - ms) / BOX.min(last.max(1.0))).clamp(0.0, 1.0);
            }
        }
        card.plane = card.plane.then(&Plane::shift(m.at[0], m.at[1]));
        if card.alpha <= 0.003 || !pen.sees(around(&card.plane, self.reach)) {
            return;
        }

        // Its words and letters.
        let words = self.poses(&self.words, By::Word, motion, m, &facts, arriving);
        let mut letters = self.poses(&self.letters, By::Letter, motion, m, &facts, arriving);
        if let Some(c) = self.counter.filter(|_| !m.punch.is_rest()) {
            let c = c as usize;
            letters.resize(self.letters.len(), Pose::REST);
            let Unit { pivot: [x, y], size: [w, h], .. } = self.letters[c];
            let jump = m.punch.plane.around(x, y);
            // However large it gets, all of it stays in the picture.
            let [l, _, r, _] = around(&jump.then(&card.plane), [x - w / 2.0, y - h / 2.0, x + w / 2.0, y + h / 2.0]);
            let back = (m.source[0] - 2.0 - r).min(0.0).max(2.0 - l);
            letters[c].plane = jump.then(&Plane::shift(if l < 2.0 || r > m.source[0] - 2.0 { back } else { 0.0 }, 0.0));
        }

        let still = card.plane.as_shift();
        let time = pen.now / 1000.0;
        for s in &self.sprites {
            if s.instead.is_some_and(|id| pen.is_here(id)) {
                continue;
            }
            let mut quad = s.quad;
            let mut alpha = card.alpha;
            let mut moved = false;
            if s.letter == ALONE {
                alpha *= boxes;
            } else {
                let unit = &self.letters[s.letter as usize];
                let mut own = letters.get(s.letter as usize).copied().unwrap_or(Pose::REST);
                if let Some(word) = words.get(unit.word as usize).filter(|w| !w.is_rest()) {
                    own = own.then(word);
                }
                alpha *= own.alpha;
                if own.plane != Plane::IDENTITY {
                    quad = quad.moved(&own.plane.then(&card.plane));
                    moved = true;
                }
                // Whatever does not move by itself comes and goes with the box.
                if boxes < 1.0 && self.stays(unit, motion, m) {
                    alpha *= boxes;
                }
            }
            if alpha <= 0.003 {
                continue;
            }
            if !moved {
                quad = match still {
                    Some([x, y]) => quad.shifted(x, y),
                    None => quad.moved(&card.plane),
                };
            }
            if alpha < 1.0 {
                quad.tint[3] = (f32::from(quad.tint[3]) * alpha).round() as u8;
            }
            if s.run != 0.0 {
                let turned = (time * f64::from(s.run)).rem_euclid(1.0) as f32;
                quad.ramp.iter_mut().for_each(|g| *g -= turned);
            }
            pen.show(quad, s.skin, s.part);
        }
        if let Some(bar) = &self.bar {
            self.show_bar(bar.rect, bar.color, m.left, &card, pen);
        }
    }

    fn show_bar(&self, [l, t, r, b]: [f32; 4], color: Rgba, left: f32, card: &Pose, pen: &mut Pen<'_>) {
        let wide = (r - l) * left.clamp(0.0, 1.0);
        let half = [wide / 2.0, (b - t) / 2.0];
        if half[0] < half[1] {
            return;
        }
        let mut quad = streamchat_draw::Quad::shape(l + half[0], (t + b) / 2.0, half, 1.0).moved(&card.plane);
        quad.bend = half[1];
        quad.tint = color;
        quad.tint[3] = (f32::from(color[3]) * card.alpha).round() as u8;
        pen.put(quad, None, None, super::Part::Count);
    }

    /// Whether this letter neither comes nor goes on its own right now.
    fn stays(&self, u: &Unit, motion: &Motion, m: &Moment) -> bool {
        let of = |mv: &Move| {
            mv.unit != By::Card
                && match mv.what {
                    What::All => true,
                    What::Name => u.group == Group::Name,
                    What::Text => u.group == Group::Text,
                }
        };
        !of(if m.leaving.is_some() { &motion.leave } else { &motion.arrive })
    }

    /// Where the letters (or words) are, compared with their places. Empty when none of them
    /// moves on its own.
    fn poses(&self, units: &[Unit], by: By, motion: &Motion, m: &Moment, card: &Facts, arriving: bool) -> Vec<Pose> {
        let arrive = Some(&motion.arrive).filter(|a| arriving && a.unit == by);
        let leave = m.leaving.filter(|_| motion.leave.unit == by).map(|(ms, faster)| (&motion.leave, ms * faster));
        let idle: Vec<&Idle> =
            motion.idle.iter().filter(|i| i.unit == by && i.strength(m.age / 1000.0) > 0.0).collect();
        if arrive.is_none() && leave.is_none() && idle.is_empty() {
            return Vec::new();
        }
        units
            .iter()
            .enumerate()
            .map(|(k, u)| {
                // Its number among those that move together with it.
                let number = |what: What| match what {
                    What::All => Some(u.number),
                    What::Name => (u.group == Group::Name).then_some(u.in_group),
                    What::Text => (u.group == Group::Text).then_some(u.in_group),
                };
                let thing = Thing { pivot: u.pivot, size: u.size, em: u.em, scale: m.scale, mirror: self.mirror };
                let facts = |i: u32, what: What| Facts {
                    i: i as f32,
                    n: self.count(by, what) as f32,
                    word: self.words.get(u.word as usize).map_or(k as f32, |w| w.number as f32),
                    line: u.line as f32,
                    r: chance(m.seed ^ (k as u32).wrapping_mul(0x9E37), 13),
                    own: u.size.map(|v| v / m.scale),
                    ..*card
                };
                let mut pose = Pose::REST;
                for i in &idle {
                    if let Some(n) = number(i.what) {
                        pose = pose.then(&i.pose(&thing, &facts(n, i.what), m.lively));
                    }
                }
                if let Some((a, n)) = arrive.and_then(|a| Some((a, number(a.what)?))) {
                    let wait = a.delay(n, self.count(by, a.what), m.seed);
                    pose = pose.then(&a.arriving(m.age * m.haste - wait, &thing, &facts(n, a.what)));
                }
                if let Some((l, ms, n)) = leave.and_then(|(l, ms)| Some((l, ms, number(l.what)?))) {
                    let wait = l.delay(n, self.count(by, l.what), m.seed);
                    let facts = Facts { t: ms / 1000.0, ..facts(n, l.what) };
                    pose = pose.then(&l.leaving(ms - wait, &thing, &facts));
                }
                pose
            })
            .collect()
    }
}

/// The upright rectangle around a moved one.
fn around(plane: &Plane, [l, t, r, b]: [f32; 4]) -> [f32; 4] {
    let mut all = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for [x, y] in [[l, t], [r, t], [l, b], [r, b]] {
        let [x, y] = plane.point(x, y);
        all = [all[0].min(x), all[1].min(y), all[2].max(x), all[3].max(y)];
    }
    all
}
