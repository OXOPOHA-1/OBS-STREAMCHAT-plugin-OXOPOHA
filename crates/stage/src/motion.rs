//! Coming, living and leaving: where a message, a word or a letter is at a given moment, compared
//! with the place it has when nothing moves.

use std::f32::consts::TAU;

use streamchat_draw::{Plane, chance};

use crate::design::{Ease, Idle, IdleKind, Move, Order, Unit, Var, var::Facts};

/// How something is moved and how much of it is seen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub plane: Plane,
    /// 0 to 1.
    pub alpha: f32,
}

impl Pose {
    pub const REST: Pose = Pose { plane: Plane::IDENTITY, alpha: 1.0 };

    /// First `self`, then `next`.
    pub fn then(&self, next: &Pose) -> Pose {
        Pose { plane: self.plane.then(&next.plane), alpha: self.alpha * next.alpha }
    }

    pub fn is_rest(&self) -> bool {
        *self == Pose::REST
    }
}

/// The thing that moves: a whole message, a word or a letter.
#[derive(Clone, Copy, Debug)]
pub struct Thing {
    /// The point it turns and grows around.
    pub pivot: [f32; 2],
    pub size: [f32; 2],
    /// The height of its letters: how far "a little" is.
    pub em: f32,
    /// Pixels of the picture per pixel of the design.
    pub scale: f32,
    /// It stands on the right and does everything the other way round.
    pub mirror: bool,
}

/// `t` from 0 to 1 → how much of the way is done. Some go beyond 1 before they come to rest.
pub fn ease(kind: Ease, t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t == 1.0 {
        return 1.0;
    }
    match kind {
        Ease::Linear => t,
        Ease::Smooth => 1.0 - (1.0 - t).powi(3),
        Ease::Soft => t * t * (3.0 - 2.0 * t),
        Ease::Fast => (1.0 - 2.0f32.powf(-10.0 * t)) / (1.0 - 2.0f32.powi(-10)),
        Ease::Back => {
            let back = 1.9;
            let u = t - 1.0;
            1.0 + (back + 1.0) * u.powi(3) + back * u * u
        }
        Ease::Elastic => {
            if t == 0.0 {
                return 0.0;
            }
            1.0 + 2.0f32.powf(-9.0 * t) * ((t * 9.0 - 0.75) * TAU / 3.0).sin()
        }
        Ease::Bounce => {
            let hop = |t: f32| 7.5625 * t * t;
            match t * 2.75 {
                s if s < 1.0 => hop(t),
                s if s < 2.0 => hop(t - 1.5 / 2.75) + 0.75,
                s if s < 2.5 => hop(t - 2.25 / 2.75) + 0.9375,
                _ => hop(t - 2.625 / 2.75) + 0.984_375,
            }
        }
        Ease::Steps => (t * 6.0).floor() / 6.0,
    }
}

/// The longest the last letter may wait for its turn: long messages are written faster.
const PATIENCE: f32 = 2600.0;

/// What arrives like jelly wobbles for so many times as long as it takes to arrive.
const JELLY: f32 = 3.6;

impl Move {
    /// How long after the start the `i`-th of `n` parts begins, in milliseconds.
    pub fn delay(&self, i: u32, n: u32, seed: u32) -> f32 {
        if self.each <= 0.0 || n < 2 {
            return 0.0;
        }
        let last = (n - 1) as f32;
        let i = i as f32;
        let rank = match self.order {
            Order::First => i,
            Order::Last => last - i,
            Order::Middle => (i - last / 2.0).abs() * 2.0,
            Order::Edges => last - (i - last / 2.0).abs() * 2.0,
            Order::Random => chance(i as u32, seed) * last,
        };
        rank * self.each.min(PATIENCE / last)
    }

    /// When the last of `n` parts is done, in milliseconds after the start.
    pub fn length(&self, n: u32) -> f32 {
        let last = n.saturating_sub(1) as f32;
        self.ms + if self.each > 0.0 && last > 0.0 { last * self.each.min(PATIENCE / last) } else { 0.0 }
    }

    /// As `length`, for something that arrives: until it has stopped wobbling, too.
    pub fn settled(&self, n: u32) -> f32 {
        self.length(n) + if self.jelly > 0.0 { self.ms * (JELLY - 1.0) } else { 0.0 }
    }

    /// Whether nothing at all is to be seen of it.
    pub fn is_nothing(&self) -> bool {
        self.ms <= 0.0 && self.each <= 0.0
    }

    /// `ms` since this part began to arrive.
    pub fn arriving(&self, ms: f32, thing: &Thing, facts: &Facts) -> Pose {
        let jelly = self.wobble(ms, thing);
        if ms >= self.ms {
            return jelly;
        }
        let done = if ms <= 0.0 { 0.0 } else { ease(self.ease, ms / self.ms) };
        self.at(1.0 - done, thing, &Facts { p: done, ..*facts }).then(&jelly)
    }

    /// Wide and low, narrow and high, in turns, and less and less of it.
    fn wobble(&self, ms: f32, thing: &Thing) -> Pose {
        let long = self.ms * JELLY;
        if self.jelly <= 0.0 || ms <= 0.0 || ms >= long {
            return Pose::REST;
        }
        let t = ms / long;
        let s = (t * 2.5 * TAU).sin() * 0.2 * self.jelly / 100.0 * ((1.0 - t) / 0.35).min(1.0);
        let mut thing = *thing;
        thing.pivot[1] += thing.size[1] / 2.0;
        Pose { plane: Way { stretch: [1.0 + s, 1.0 - s], ..Way::NONE }.plane(&thing), alpha: 1.0 }
    }

    /// `ms` since this part began to leave.
    pub fn leaving(&self, ms: f32, thing: &Thing, facts: &Facts) -> Pose {
        let t = if self.ms <= 0.0 { 1.0 } else { (ms / self.ms).clamp(0.0, 1.0) };
        // The same curve played backwards: it gathers speed instead of losing it.
        let done = 1.0 - ease(self.ease, 1.0 - t);
        self.at(done, thing, &Facts { p: done, ..*facts })
    }

    /// `away`: 1 at the far end of the way, 0 at the place in the chat.
    fn at(&self, away: f32, thing: &Thing, facts: &Facts) -> Pose {
        let get = |v: &Var, rest: f32| if v.is(rest) { rest } else { rest + (v.get(facts) - rest) * away };
        let way = Way {
            x: get(&self.x, 0.0) * thing.scale,
            y: get(&self.y, 0.0) * thing.scale,
            stretch: [get(&self.scale, 100.0) / 100.0; 2],
            turn: get(&self.turn, 0.0),
            flip: [get(&self.flip_x, 0.0), get(&self.flip_y, 0.0)],
            skew: get(&self.skew, 0.0),
        };
        Pose { plane: way.plane(thing), alpha: (get(&self.alpha, 100.0) / 100.0).clamp(0.0, 1.0) }
    }
}

#[derive(Clone, Copy)]
struct Way {
    x: f32,
    y: f32,
    stretch: [f32; 2],
    turn: f32,
    flip: [f32; 2],
    skew: f32,
}

impl Way {
    const NONE: Way = Way { x: 0.0, y: 0.0, stretch: [1.0; 2], turn: 0.0, flip: [0.0; 2], skew: 0.0 };

    fn plane(self, thing: &Thing) -> Plane {
        let way = if thing.mirror {
            let flip = [self.flip[0], -self.flip[1]];
            Way { x: -self.x, turn: -self.turn, skew: -self.skew, flip, ..self }
        } else {
            self
        };
        way.straight(thing)
    }

    fn straight(&self, thing: &Thing) -> Plane {
        let shift = Plane::shift(self.x, self.y);
        let bends = self.stretch != [1.0; 2] || self.turn != 0.0 || self.flip != [0.0; 2] || self.skew != 0.0;
        if !bends {
            return shift;
        }
        let mut p = Plane::scale(self.stretch[0].max(0.0), self.stretch[1].max(0.0));
        if self.skew != 0.0 {
            p = p.then(&Plane::skew(self.skew));
        }
        if self.flip != [0.0; 2] {
            let far = thing.size[0].max(thing.size[1]) * 2.2 + thing.em * 8.0;
            p = p.then(&Plane::flip(self.flip[0], self.flip[1], far));
        }
        if self.turn != 0.0 {
            p = p.then(&Plane::turn(self.turn));
        }
        p.around(thing.pivot[0], thing.pivot[1]).then(&shift)
    }
}

/// Flickering and jumping stay below three times a second: some people cannot stand more.
const BEATS: f32 = 2.8;

impl Idle {
    /// How much of it is left `t` seconds after the message arrived.
    pub fn strength(&self, t: f32) -> f32 {
        if self.secs <= 0.0 { 1.0 } else { ((self.secs - t) / 0.35).clamp(0.0, 1.0) }
    }

    /// `lively`: how much of it is wanted at all, 0 to 1.
    pub fn pose(&self, thing: &Thing, facts: &Facts, lively: f32) -> Pose {
        let left = self.strength(facts.t) * lively;
        if left <= 0.0 {
            return Pose::REST;
        }
        let power = self.power / 100.0 * left;
        let t = facts.t * self.speed / 100.0;
        let behind = facts.i * self.phase / 100.0;
        let em = thing.em * power;
        let round = |hz: f32| ((t * hz - behind) * TAU).sin();
        let seed = (facts.r * 65_536.0) as u32;
        let mut way = Way::NONE;
        let mut alpha = 1.0;
        let mut thing = *thing;
        match self.kind {
            IdleKind::Wave => way.y = -round(0.9) * 0.34 * em,
            IdleKind::Shake => {
                let step = (t * 22.0) as u32;
                let at = |k: u32| chance(step, seed.wrapping_add(k)) - 0.5;
                way.x = at(1) * 0.34 * em;
                way.y = at(2) * 0.34 * em;
                way.turn = at(3) * 12.0 * power;
            }
            IdleKind::Pulse => way.stretch = [1.0 + 0.22 * power * (0.5 + 0.5 * round(1.0)); 2],
            IdleKind::Swing => {
                way.turn = round(0.55) * 14.0 * power;
                thing.pivot[1] -= thing.size[1] / 2.0;
            }
            IdleKind::Float => {
                // Messages float each in their own way, not all together.
                let behind = if self.unit == Unit::Card { facts.q } else { behind };
                let round = |hz: f32| ((t * hz - behind) * TAU).sin();
                way.x = ((t * 0.21 - behind) * TAU).cos() * 0.3 * em;
                way.y = round(0.29) * 0.5 * em;
                way.turn = ((t * 0.17 - behind) * TAU).cos() * 2.0 * power;
            }
            IdleKind::Jelly => {
                let s = round(1.2) * 0.2 * power;
                way.stretch = [1.0 + s, 1.0 - s];
                thing.pivot[1] += thing.size[1] / 2.0;
            }
            IdleKind::Flicker => {
                let beat = (t * BEATS) as u32;
                let dark = chance(beat, seed) < 0.22 && (t * BEATS).fract() < 0.6;
                alpha = 1.0 - if dark { 0.75 * power.min(1.0) } else { 0.0 };
            }
            IdleKind::Spin => way.turn = ((t * 0.25 - behind) * 360.0).rem_euclid(360.0) * lively,
            IdleKind::Glitch => {
                let beat = (t * BEATS * 3.0) as u32;
                if chance(beat, seed) < 0.12 + 0.12 * power {
                    way.x = (chance(beat, seed ^ 5) - 0.5) * 1.1 * em;
                    way.skew = (chance(beat, seed ^ 9) - 0.5) * 50.0 * power;
                }
            }
            IdleKind::Own => {
                let f = Facts { t, ..*facts };
                let get = |v: &Var, rest: f32| if v.is(rest) { rest } else { rest + (v.get(&f) - rest) * left };
                way.x = get(&self.x, 0.0) * thing.scale;
                way.y = get(&self.y, 0.0) * thing.scale;
                way.stretch = [get(&self.scale, 100.0) / 100.0; 2];
                way.turn = get(&self.turn, 0.0);
                alpha = (get(&self.alpha, 100.0) / 100.0).clamp(0.0, 1.0);
            }
        }
        Pose { plane: way.plane(&thing), alpha }
    }
}

/// How quickly and how loosely something follows the place it should have.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pull {
    /// Radians a second; 0: at once.
    speed: f32,
    /// 1: straight to the place, below: beyond it and back.
    damping: f32,
}

impl Pull {
    pub const AT_ONCE: Pull = Pull { speed: 0.0, damping: 1.0 };

    /// Nearly there after `ms`.
    pub fn new(ms: f32, ease: Ease) -> Pull {
        if ms <= 0.0 {
            return Pull::AT_ONCE;
        }
        let (haste, damping) = match ease {
            Ease::Linear | Ease::Smooth | Ease::Steps => (6.6, 1.0),
            Ease::Soft => (5.2, 1.0),
            Ease::Fast => (9.5, 1.0),
            Ease::Back => (7.0, 0.68),
            Ease::Bounce => (8.0, 0.5),
            Ease::Elastic => (9.0, 0.34),
        };
        Pull { speed: haste * 1000.0 / ms, damping }
    }
}

/// A number on its way to another one. The way is smooth however often the goal changes and does
/// not depend on how many pictures a second are drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spring {
    pub at: f32,
    speed: f32,
}

impl Spring {
    pub fn new(at: f32) -> Spring {
        Spring { at, speed: 0.0 }
    }

    pub fn jump(&mut self, to: f32) {
        *self = Spring::new(to);
    }

    /// The same way, somewhere else.
    pub fn shifted(self, by: f32) -> Spring {
        Spring { at: self.at + by, speed: self.speed }
    }

    /// Moves on by `dt` seconds. Returns whether it is still on its way.
    pub fn go(&mut self, to: f32, dt: f32, pull: Pull) -> bool {
        let off = self.at - to;
        if pull.speed <= 0.0 || (off.abs() < 0.05 && self.speed.abs() < 2.0) {
            let moved = self.at != to;
            self.jump(to);
            return moved;
        }
        let (w, z) = (pull.speed, pull.damping);
        if z >= 1.0 {
            let b = self.speed + w * off;
            let e = (-w * dt).exp();
            self.at = to + (off + b * dt) * e;
            self.speed = (self.speed - w * b * dt) * e;
        } else {
            let wd = w * (1.0 - z * z).sqrt();
            let e = (-z * w * dt).exp();
            let (s, c) = (wd * dt).sin_cos();
            let k = (self.speed + z * w * off) / wd;
            self.at = to + e * (off * c + k * s);
            self.speed = e * (self.speed * c - (k * z * w + off * wd) * s);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::Choice;

    fn thing() -> Thing {
        Thing { pivot: [50.0, 10.0], size: [100.0, 20.0], em: 20.0, scale: 1.0, mirror: false }
    }

    #[test]
    fn every_way_begins_at_zero_and_ends_at_one() {
        for &e in Ease::ALL {
            assert!(ease(e, 0.0).abs() < 1e-3, "{e:?}");
            assert_eq!(ease(e, 1.0), 1.0, "{e:?}");
            assert!((ease(e, 0.9999) - 1.0).abs() < 0.2, "{e:?}");
        }
        assert!(ease(Ease::Back, 0.6) > 1.0 && ease(Ease::Elastic, 0.2) > 1.0);
    }

    #[test]
    fn what_arrives_ends_up_in_its_place() {
        let m = Move { x: Var::Is(-200.0), turn: Var::Is(90.0), ms: 100.0, ..Move::default() };
        let far = m.arriving(0.0, &thing(), &Facts::default());
        assert_eq!(far.alpha, 0.0);
        let p = far.plane.point(50.0, 10.0);
        assert!((p[0] + 150.0).abs() < 0.01 && (p[1] - 10.0).abs() < 0.01, "{p:?}");
        assert!(m.arriving(100.0, &thing(), &Facts::default()).is_rest());
        assert!(m.leaving(0.0, &thing(), &Facts::default()).plane.point(3.0, 4.0)[0] - 3.0 < 0.01);
        assert_eq!(m.leaving(100.0, &thing(), &Facts::default()).alpha, 0.0);
    }

    #[test]
    fn on_the_right_everything_goes_the_other_way_round() {
        let m = Move { x: Var::Is(-200.0), y: Var::Is(30.0), turn: Var::Is(20.0), ms: 100.0, ..Move::default() };
        let at = |mirror| m.arriving(0.0, &Thing { mirror, ..thing() }, &Facts::default()).plane.point(60.0, 14.0);
        let (left, right) = (at(false), at(true));
        // Seen from the middle, which is at 50.
        let other = m.arriving(0.0, &Thing { mirror: true, ..thing() }, &Facts::default()).plane.point(40.0, 14.0);
        assert!((left[0] - 50.0 + (other[0] - 50.0)).abs() < 0.01 && (left[1] - other[1]).abs() < 0.01);
        assert!(left[0] < 0.0 && right[0] > 200.0);
    }

    #[test]
    fn letters_take_turns_and_long_messages_do_not_take_forever() {
        let m = Move { unit: Unit::Letter, each: 40.0, ms: 100.0, ..Move::default() };
        assert_eq!((m.delay(0, 5, 1), m.delay(4, 5, 1)), (0.0, 160.0));
        assert_eq!(m.length(5), 260.0);
        assert!(m.length(2000) <= 100.0 + PATIENCE + 1.0);
        for order in [Order::First, Order::Last, Order::Middle, Order::Edges, Order::Random] {
            let m = Move { order, ..m.clone() };
            for i in 0..9 {
                let d = m.delay(i, 9, 77);
                assert!((0.0..=8.0 * 40.0).contains(&d), "{order:?} {i} {d}");
            }
        }
    }

    #[test]
    fn a_spring_gets_there_the_same_way_at_any_frame_rate() {
        for e in [Ease::Smooth, Ease::Back, Ease::Elastic] {
            let pull = Pull::new(250.0, e);
            let run = |steps: usize, dt: f32| {
                let mut s = Spring::new(0.0);
                for _ in 0..steps {
                    s.go(100.0, dt, pull);
                }
                s.at
            };
            let (slow, fast) = (run(6, 1.0 / 60.0), run(24, 1.0 / 240.0));
            assert!((slow - fast).abs() < 0.2, "{e:?} {slow} {fast}");
            assert!((run(120, 1.0 / 60.0) - 100.0).abs() < 0.05, "{e:?}");
        }
        let mut s = Spring::new(5.0);
        assert!(s.go(9.0, 0.0, Pull::AT_ONCE));
        assert_eq!(s.at, 9.0);
        assert!(!s.go(9.0, 0.1, Pull::AT_ONCE));
    }

    #[test]
    fn jelly_wobbles_on_after_it_has_arrived_and_then_stands_still() {
        let m = Move { ms: 200.0, jelly: 20.0, ..Move::default() };
        let wide = |ms: f32| m.arriving(ms, &thing(), &Facts::default());
        assert!(m.settled(1) > m.length(1) * 2.0);
        assert!((m.length(1) as u32..m.settled(1) as u32).step_by(20).any(|ms| !wide(ms as f32).is_rest()));
        assert!(wide(m.settled(1)).is_rest());
        let still = Move { jelly: 0.0, ..m };
        assert_eq!(still.settled(1), still.length(1));
        assert!(still.arriving(200.0, &thing(), &Facts::default()).is_rest());
    }

    #[test]
    fn nothing_flashes_more_than_three_times_a_second() {
        let idle = Idle { kind: IdleKind::Flicker, power: 100.0, ..Idle::default() };
        for seed in 0..40u32 {
            let mut flashes = 0;
            let mut was = 1.0;
            for k in 0..600 {
                let facts = Facts { t: k as f32 / 60.0, r: seed as f32 / 40.0, ..Facts::default() };
                let a = idle.pose(&thing(), &facts, 1.0).alpha;
                flashes += usize::from(a < was);
                was = a;
            }
            assert!(flashes <= 30, "{flashes} in ten seconds");
        }
    }

    #[test]
    fn a_life_that_is_over_leaves_everything_in_place() {
        for &kind in IdleKind::ALL {
            let idle = Idle { kind, secs: 3.0, ..Idle::default() };
            assert!(idle.pose(&thing(), &Facts { t: 3.0, ..Facts::default() }, 1.0).is_rest(), "{kind:?}");
            assert!(Idle { secs: 0.0, ..idle }.pose(&thing(), &Facts::default(), 0.0).is_rest(), "{kind:?}");
        }
    }
}
