//! What flies around the messages: confetti, hearts, coins, and emotes on their own.
//!
//! Nothing is counted from one picture to the next. Where a thing is follows from when it started
//! and from its number, so a hundred of them cost next to nothing and look the same at any number
//! of pictures a second.

use std::f32::consts::TAU;

use streamchat_draw::{Kind, Plane, Quad, chance};

use crate::card::{Part, Skin, Tools};
use crate::chat::Now;
use crate::colors::{Brush, Inks, Ramps, Rgba};
use crate::design::{Burst, BurstKind, EmoteShow, Flow, FlowKind, Paint, ShowKind, Side};
use crate::flow::{Body, Space, World};
use crate::glyphs::Stamp;
use crate::motion::{Pull, ease};
use crate::pen::{Owner, Pen};
use crate::pictures::{Fit, PictureId};
use streamchat_text::marks;

/// Bursts at the same time; the oldest ends when there are more.
const BURSTS: usize = 12;

struct Blast {
    kind: BurstKind,
    /// The message it comes from, whether it stays behind that, and whether it has been drawn.
    owner: u64,
    behind: bool,
    drawn: bool,
    born: Now,
    seed: u32,
    /// Left, top, right, bottom of the message it comes from.
    from: [f32; 4],
    count: u32,
    size: f32,
    power: f32,
    secs: f32,
    scale: f32,
    colors: Vec<Rgba>,
    films: Vec<PictureId>,
    stamp: Option<Stamp>,
}

#[derive(Default)]
pub struct Bursts {
    all: Vec<Blast>,
}

impl Bursts {
    /// `from`: the message and its place, `films`: its own emotes.
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        &mut self,
        b: &Burst,
        (owner, from): (u64, [f32; 4]),
        inks: &Inks,
        films: Vec<PictureId>,
        seed: u32,
        scale: f32,
        t: &mut Tools<'_>,
    ) {
        let size = b.size * scale;
        let colors = colors_of(&b.paint, inks, t.ramps);
        let mark = match b.kind {
            BurstKind::Hearts => Some("heart"),
            BurstKind::Stars => Some("star"),
            BurstKind::Coins => Some("coin"),
            _ => None,
        };
        let colored = b.kind == BurstKind::Coins;
        let stamp = mark
            .and_then(marks::find)
            .and_then(|m| t.glyphs.sign(t.fonts, t.atlas, m, (size * 1.5).round().max(4.0) as u32, colored));
        if b.kind == BurstKind::Emotes && films.is_empty() {
            return;
        }
        if self.all.len() >= BURSTS {
            self.all.remove(0);
        }
        self.all.push(Blast {
            kind: b.kind,
            owner,
            behind: b.behind,
            drawn: false,
            born: t.now,
            seed,
            from,
            count: b.count as u32,
            size,
            power: b.power / 100.0,
            secs: b.secs,
            scale,
            colors,
            films,
            stamp,
        });
    }

    pub fn pictures(&self) -> impl Iterator<Item = PictureId> + '_ {
        self.all.iter().flat_map(|b| b.films.iter().copied())
    }

    /// The drawn signs are gone, and with them everything that shows one.
    pub fn forget(&mut self) {
        self.all.retain(|b| b.stamp.is_none());
    }

    pub fn clear(&mut self) {
        self.all.clear();
    }

    /// A new picture begins. Returns whether anything is still flying.
    pub fn go(&mut self, now: Now) -> bool {
        self.all.retain(|b| now - b.born < Now::from(b.secs * 1000.0));
        self.all.iter_mut().for_each(|b| b.drawn = false);
        !self.all.is_empty()
    }

    /// What stays behind this message, right before that is drawn.
    pub fn show_behind(&mut self, owner: u64, pen: &mut Pen<'_>) {
        if self.all.iter().any(|b| b.behind && b.owner == owner) {
            // It flies wherever it wants, also where no message may be.
            let (clip, fade) = (pen.clip.take(), std::mem::take(&mut pen.fade));
            self.draw(|b| b.behind && b.owner == owner, pen);
            (pen.clip, pen.fade) = (clip, fade);
        }
    }

    /// Everything else, also what has lost its message.
    pub fn show(&mut self, pen: &mut Pen<'_>) {
        self.draw(|_| true, pen);
    }

    fn draw(&mut self, which: impl Fn(&Blast) -> bool, pen: &mut Pen<'_>) {
        pen.owner = Owner::Nobody;
        for b in self.all.iter_mut().filter(|b| !b.drawn && which(b)) {
            b.drawn = true;
            let t = ((pen.now - b.born) / 1000.0).max(0.0) as f32;
            for k in 0..b.count {
                b.one(k, t, pen);
            }
        }
    }
}

/// How far something slowed down by the air has come: `speed` at the start, `pull` what it is
/// pulled with, `drag` how thick the air is.
fn thrown(speed: f32, pull: f32, drag: f32, t: f32) -> f32 {
    let end = pull / drag;
    end * t + (speed - end) * (1.0 - (-drag * t).exp()) / drag
}

pub fn seen(c: Rgba, alpha: f32) -> Rgba {
    [c[0], c[1], c[2], (f32::from(c[3]) * alpha.clamp(0.0, 1.0)).round() as u8]
}

/// The colours a paint is made of: every piece gets one of them.
pub fn colors_of(paint: &Paint, inks: &Inks, ramps: &mut Ramps) -> Vec<Rgba> {
    match Brush::new(paint, inks, ramps) {
        Brush::Plain(c) => vec![c],
        Brush::Palette { of, .. } => of,
        // A few colours along the way of the gradient would need its stops: the paint has them.
        Brush::Fade { .. } => match paint {
            Paint::Fade { stops, .. } => stops.iter().map(|i| inks.rgba(*i)).collect(),
            _ => vec![[255; 4]],
        },
    }
}

/// A bubble of soap, `half` as high as this.
pub fn bubble([x, y]: [f32; 2], half: f32, color: Rgba, alpha: f32, pen: &mut Pen<'_>) {
    let mut q = Quad::shape(x, y, [half, half], 1.0);
    (q.bend, q.tint) = (half, seen(color, 0.16 * alpha));
    pen.show(q, Skin::None, Part::Layer);
    (q.kind, q.line, q.tint) = (Kind::Ring, (half * 0.12).max(1.0), seen(color, 0.9 * alpha));
    pen.show(q, Skin::None, Part::Layer);
    let mut light = Quad::shape(x - half * 0.36, y - half * 0.4, [half * 0.2, half * 0.14], 1.0);
    (light.bend, light.tint) = (half * 0.14, [255, 255, 255, (190.0 * alpha) as u8]);
    pen.show(light, Skin::None, Part::Layer);
}

impl Blast {
    fn one(&self, k: u32, t: f32, pen: &mut Pen<'_>) {
        let luck = |q: u32| chance(self.seed ^ k.wrapping_mul(0x9E37_79B1), q);
        let [l, top, r, b] = self.from;
        let color = self.colors[(luck(1) * self.colors.len() as f32) as usize % self.colors.len()];
        let life = self.secs * (0.65 + 0.35 * luck(2));
        let done = t / life;
        if done >= 1.0 {
            return;
        }
        let fade = ((1.0 - done) / 0.3).min(1.0);
        let (s, p) = (self.scale, self.power);
        let size = self.size * (0.7 + 0.6 * luck(3));
        let start = [l + (r - l) * (0.1 + 0.8 * luck(4)), (top + b) / 2.0];
        // Up and to the sides, like out of a cannon.
        let fountain = |gravity: f32| {
            let angle = (-90.0 + (luck(5) - 0.5) * 110.0f32).to_radians();
            let speed = (420.0 + 520.0 * luck(6)) * p * s;
            [
                start[0] + thrown(angle.cos() * speed, 0.0, 1.6, t),
                start[1] + thrown(angle.sin() * speed, gravity * s, 1.6, t),
            ]
        };
        match self.kind {
            BurstKind::None => {}
            BurstKind::Confetti => {
                let [x, y] = fountain(1300.0);
                let mut q = Quad::shape(0.0, 0.0, [size / 2.0, size * 0.32], 1.0);
                q.tint = seen(color, fade);
                q.bend = size * 0.06;
                let tumble = ((t * (3.0 + 5.0 * luck(7)) + luck(8)) * TAU).cos();
                let way = Plane::scale(1.0, 0.15 + 0.85 * tumble.abs())
                    .then(&Plane::turn(360.0 * (luck(9) + t * (luck(10) - 0.5) * 2.4)))
                    .then(&Plane::shift(x, y));
                pen.show(q.moved(&way), Skin::None, Part::Layer);
            }
            BurstKind::Hearts => {
                let x = start[0] + ((t * (0.5 + 0.5 * luck(5)) + luck(6)) * TAU).sin() * 14.0 * s;
                let y = b - thrown((130.0 + 170.0 * luck(7)) * p * s, 60.0 * s, 0.6, t);
                let big = ease(crate::design::Ease::Back, (t / 0.35).min(1.0)) * size / self.size;
                self.stamped([x, y], big, (luck(8) - 0.5) * 40.0, 1.0, seen(color, fade), pen);
            }
            BurstKind::Stars => {
                let angle = luck(5) * TAU;
                let far = thrown((260.0 + 420.0 * luck(6)) * p * s, 0.0, 2.2, t);
                let at = [start[0] + angle.cos() * far, start[1] + angle.sin() * far + 90.0 * s * t * t];
                let turn = 360.0 * t * (luck(7) - 0.5) * 2.0;
                self.stamped(at, size / self.size * (1.0 - 0.4 * done), turn, 1.0, seen(color, fade), pen);
            }
            BurstKind::Coins => {
                let [x, y] = fountain(1900.0);
                let thin = ((t * (1.5 + 2.0 * luck(7)) + luck(8)) * TAU).cos();
                self.stamped([x, y], size / self.size, 0.0, 0.12 + 0.88 * thin.abs(), seen([255; 4], fade), pen);
            }
            BurstKind::Sparks => {
                let angle = luck(5) * TAU;
                let speed = (500.0 + 900.0 * luck(6)) * p * s;
                let far = |t: f32| {
                    let d = thrown(speed, 0.0, 4.0, t);
                    [start[0] + angle.cos() * d, start[1] + angle.sin() * d + 160.0 * s * t * t]
                };
                let (a, z) = (far((t - 0.05).max(0.0)), far(t));
                let (dx, dy) = (z[0] - a[0], z[1] - a[1]);
                let long = (dx * dx + dy * dy).sqrt() / 2.0 + size * 0.15;
                let mut q = Quad::shape(0.0, 0.0, [long, (size * 0.12).max(0.7)], 1.0);
                (q.bend, q.add, q.tint) = (q.half[1], 0.7, seen(color, fade));
                let way = Plane::turn(dy.atan2(dx).to_degrees())
                    .then(&Plane::shift((a[0] + z[0]) / 2.0, (a[1] + z[1]) / 2.0));
                pen.show(q.moved(&way), Skin::None, Part::Layer);
            }
            BurstKind::Bubbles => {
                let x = start[0] + ((t * (0.4 + 0.4 * luck(5)) + luck(6)) * TAU).sin() * 20.0 * s;
                let y = b - (70.0 + 150.0 * luck(7)) * p * s * t;
                let pop = ((done - 0.92) / 0.08).max(0.0);
                let half = size * 0.8 * (t / 0.3).min(1.0) * (1.0 + 0.4 * pop);
                bubble([x, y], half, color, 1.0 - pop, pen);
            }
            BurstKind::Rings => {
                // A few of them one after another, however many pieces were asked for.
                let rings = (self.count / 10).clamp(1, 12);
                let wait = k as f32 * self.secs * 0.5 / rings as f32;
                if k >= rings || t < wait {
                    return;
                }
                let done = (t - wait) / (self.secs - wait).max(0.1);
                let half = [(r - l) / 2.0, (b - top) / 2.0]
                    .map(|h| h + ease(crate::design::Ease::Smooth, done) * 160.0 * p * s);
                let mut q = Quad::shape((l + r) / 2.0, (top + b) / 2.0, half, 1.0);
                q.bend = half[0].min(half[1]) * 0.5;
                (q.kind, q.line, q.add) = (Kind::Ring, (self.size * 0.3 * (1.0 - done)).max(0.6), 0.5);
                q.tint = seen(color, 1.0 - done);
                pen.show(q, Skin::None, Part::Layer);
            }
            BurstKind::Emotes => {
                let [x, y] = fountain(1100.0);
                let id = self.films[k as usize % self.films.len()];
                let turn = (luck(9) - 0.5) * 60.0 + t * (luck(10) - 0.5) * 240.0;
                film(id, [x, y], size * 1.6, turn, fade, pen);
            }
        }
    }

    fn stamped(&self, at: [f32; 2], big: f32, turn: f32, thin: f32, tint: Rgba, pen: &mut Pen<'_>) {
        if let Some(stamp) = &self.stamp {
            // It was drawn 1.5 times as large as it is on average: it stays sharp when it grows.
            stamp.put(at, big / 1.5, turn, thin, tint, pen);
        }
    }
}

/// A picture `size` pixels high with its middle at `at`.
fn film(id: PictureId, at: [f32; 2], size: f32, turn: f32, alpha: f32, pen: &mut Pen<'_>) {
    let Some(ratio) = pen.pictures.ratio(id) else { return };
    let half = [size * ratio / 2.0, size / 2.0];
    let mut q = Quad::shape(0.0, 0.0, half, 1.0);
    q.kind = Kind::Picture;
    q.uv = [-0.5 / half[0], -0.5 / half[1], 1.0 + 0.5 / half[0], 1.0 + 0.5 / half[1]];
    q.half = half.map(|h| h + 3.0);
    q.tint = seen([255; 4], alpha);
    let way = Plane::turn(turn).then(&Plane::shift(at[0], at[1]));
    pen.show(q.moved(&way), Skin::Film(id), Part::Emote);
}

struct Flying {
    id: PictureId,
    born: Now,
    seed: u32,
}

/// Emotes that leave the chat and go their own way.
#[derive(Default)]
pub struct Show {
    all: Vec<Flying>,
    count: u32,
    /// Those that lie on one another.
    pile: Vec<Body>,
    world: World,
    last: Option<Now>,
}

/// How long an emote takes to disappear from the pile, in milliseconds.
const MELT: Now = 350.0;

impl Show {
    pub fn add(&mut self, url: &std::sync::Arc<str>, show: &EmoteShow, scale: f32, t: &mut Tools<'_>) {
        if show.kind == ShowKind::None || self.all.len() >= show.max as usize {
            return;
        }
        let high = (show.size * scale).round().clamp(4.0, 512.0) as u32;
        let id = t.pictures.need(url, Fit::Height(high), false, t.now);
        self.count = self.count.wrapping_add(1);
        self.all.push(Flying { id, born: t.now, seed: self.count });
    }

    pub fn pictures(&self) -> impl Iterator<Item = PictureId> + '_ {
        self.all.iter().map(|f| f.id)
    }

    pub fn clear(&mut self) {
        *self = Show { count: self.count, ..Show::default() };
    }

    /// Emotes with a weight: they fall, roll and lie on one another until their time is over.
    fn show_pile(&mut self, show: &EmoteShow, scale: f32, long: Now, pen: &mut Pen<'_>) {
        let now = pen.now;
        let dt = self.last.map_or(0.0, |t| ((now - t) / 1000.0).clamp(0.0, 0.1)) as f32;
        self.last = Some(now);
        let [w, h] = pen.frame.size.map(|v| v as f32);
        self.pile.retain(|b| self.all.iter().any(|f| u64::from(f.seed) == b.key));
        for f in &mut self.all {
            let Some(ratio) = pen.pictures.ratio(f.id).filter(|_| pen.pictures.is_here(f.id)) else { continue };
            let known = self.pile.iter_mut().find(|b| b.key == u64::from(f.seed));
            match known {
                Some(b) => {
                    if b.dismissed {
                        f.born = f.born.min(now - long + MELT);
                    }
                    b.leaving = now - f.born > long - MELT;
                }
                None => {
                    // An emote is seldom a full square: a little smaller they lie closer.
                    let high = show.size * scale * (0.75 + 0.5 * chance(f.seed, 1)) * 0.84;
                    self.pile.push(Body::new(u64::from(f.seed), [high * ratio, high], f.seed, 0, false));
                }
            }
        }
        let flow = Flow { kind: FlowKind::Fall, from: Side::Top, spread: 100.0, bounce: 40.0, ..Flow::default() };
        let floor = h - show.size * scale * 0.08;
        let space = Space {
            area: [0.0, 0.0, w, floor],
            scale,
            dt,
            pull: Pull::AT_ONCE,
            whole: false,
            paused: false,
            still: false,
            held: None,
        };
        self.world.arrange(&mut self.pile, &flow, &space, false, None);
        for b in self.pile.iter().filter(|b| b.placed) {
            let Some(f) = self.all.iter().find(|f| u64::from(f.seed) == b.key) else { continue };
            let left = ((long - (now - f.born)) / MELT).clamp(0.0, 1.0) as f32;
            let at = [b.x.at + b.size[0] / 2.0, b.y.at + b.size[1] / 2.0];
            film(f.id, at, b.size[1] / 0.84 * left, b.turn, show.alpha / 100.0, pen);
        }
    }

    /// Returns whether anything is still flying.
    pub fn show(&mut self, show: &EmoteShow, scale: f32, pen: &mut Pen<'_>) -> bool {
        let now = pen.now;
        let long = Now::from(show.secs * 1000.0);
        for f in &mut self.all {
            // The time of a picture that is not there yet does not run.
            if !pen.pictures.is_here(f.id) && now - f.born < 8000.0 && pen.pictures.may_come(f.id) {
                f.born = f.born.max(now - 1.0);
            }
        }
        self.all.retain(|f| now - f.born < long);
        pen.owner = Owner::Nobody;
        if show.kind == ShowKind::Pile {
            self.show_pile(show, scale, long, pen);
            return !self.all.is_empty();
        }
        let [w, h] = pen.frame.size.map(|v| v as f32);
        let size = show.size * scale;
        for f in &self.all {
            let p = ((now - f.born) / long) as f32;
            let t = p * show.secs;
            let luck = |q: u32| chance(f.seed, q);
            let big = size * (0.75 + 0.5 * luck(1));
            let mut turn = if show.turn { (luck(2) - 0.5) * 60.0 + t * (luck(3) - 0.5) * 90.0 } else { 0.0 };
            let mut alpha = show.alpha / 100.0;
            let ends = |p: f32, over: f32| (p / over).min((1.0 - p) / over).clamp(0.0, 1.0);
            let sway = |far: f32| ((t * (0.25 + 0.2 * luck(4)) + luck(5)) * TAU).sin() * far;
            let mut high = big;
            let at = match show.kind {
                ShowKind::None | ShowKind::Pile => return false,
                ShowKind::Rain => [w * luck(6) + sway(big * 0.3), (p * p * 0.35 + p * 0.65) * (h + big * 2.0) - big],
                ShowKind::Rise => {
                    alpha *= ((1.0 - p) / 0.35).min(1.0);
                    [w * luck(6) + sway(big * 0.5), h + big - p * (h * (0.6 + 0.4 * luck(7)) + big)]
                }
                ShowKind::Bounce => {
                    alpha *= ends(p, 0.08);
                    turn *= 0.3;
                    let speed = 140.0 + 160.0 * luck(8);
                    let along = |room: f32, q: u32, k: f32| {
                        let room = (room - big).max(1.0);
                        let way = luck(q) * 2.0 * room + t * speed * k * scale;
                        let way = way.rem_euclid(2.0 * room);
                        big / 2.0 + if way > room { 2.0 * room - way } else { way }
                    };
                    [along(w, 6, 1.0), along(h, 7, 0.8 + 0.4 * luck(9))]
                }
                ShowKind::Pop => {
                    let come = ease(crate::design::Ease::Elastic, (p / 0.25).min(1.0));
                    let go = ((1.0 - p) / 0.12).min(1.0);
                    high *= come * go;
                    let place = |room: f32, q: u32| big / 2.0 + (room - big).max(0.0) * luck(q);
                    [place(w, 6), place(h, 7)]
                }
                ShowKind::Fly => {
                    let way = -big + p * (w + big * 2.0);
                    [
                        if luck(6) < 0.5 { way } else { w - way },
                        big / 2.0 + (h - big).max(0.0) * luck(7) + sway(big * 0.4),
                    ]
                }
            };
            film(f.id, at, high, turn, alpha, pen);
        }
        !self.all.is_empty()
    }
}
