//! What drifts through the picture all the time: snow, petals, small lights.
//!
//! As with everything else that flies nothing is counted from one picture to the next: where a
//! piece is follows from the time and from its number.

use std::f32::consts::{PI, TAU};

use streamchat_draw::{Kind, Plane, Quad, chance};
use streamchat_text::marks;

use crate::card::{Part, Skin, Tools};
use crate::chat::Now;
use crate::colors::{Inks, Rgba};
use crate::design::{self, AirKind};
use crate::effects::{bubble, colors_of, seen};
use crate::glyphs::Stamp;
use crate::pen::{Owner, Pen};

/// What is known before the first piece is drawn.
pub struct Air {
    of: design::Air,
    scale: f32,
    colors: Vec<Rgba>,
    /// The drawing of a piece and how large it is.
    stamp: Option<(Stamp, f32)>,
}

/// One piece at one moment.
struct Piece {
    /// Its number, another one every time it comes back.
    seed: u32,
    /// 0: far away, small and slow; 1: right in front.
    near: f32,
    size: f32,
    color: Rgba,
    /// How much of its way is behind it, 0 to 1.
    done: f32,
    alpha: f32,
}

/// How much of the source, along each edge, things take to appear and to disappear: the source ends
/// there, the picture of the stream does not.
const EDGE: f32 = 0.12;

impl Air {
    pub fn new(of: &design::Air, scale: f32, t: &mut Tools<'_>) -> Air {
        let mark = match of.kind {
            AirKind::Snow => Some("flake"),
            AirKind::Petals => Some("petal"),
            AirKind::Leaves => Some("leaf"),
            AirKind::Bats => Some("bat"),
            AirKind::Hearts => Some("heart"),
            AirKind::Stars => Some("spark"),
            _ => None,
        };
        // As large as the largest of them: signs that get smaller stay sharp.
        let px = (of.size * scale * 1.5).round().clamp(4.0, 256.0) as u32;
        let stamp = mark.and_then(marks::find).and_then(|m| t.glyphs.sign(t.fonts, t.atlas, m, px, false));
        let colors = colors_of(&of.paint, &Inks::NOBODY, t.ramps);
        Air { of: of.clone(), scale, colors, stamp: stamp.map(|s| (s, px as f32)) }
    }

    /// `there`: how much of it is to be seen, 0 to 1.
    pub fn show(&self, there: f32, pen: &mut Pen<'_>) {
        pen.owner = Owner::Nobody;
        let time = pen.now / 1000.0;
        for k in 0..self.of.count as u32 {
            self.one(k, time, there * self.of.alpha / 100.0, pen);
        }
    }

    fn one(&self, k: u32, time: Now, alpha: f32, pen: &mut Pen<'_>) {
        let (s, kind) = (self.scale, self.of.kind);
        let [w, h] = pen.frame.size.map(|v| v as f32);
        let own = k.wrapping_mul(0x9E37_79B1);
        let always = |q: u32| chance(own, q);
        // Most of them are far away.
        let near = always(1) * always(2).sqrt();
        let size = self.of.size * s * (0.5 + near);
        let speed = self.of.speed / 100.0 * (0.6 + 0.8 * near);
        let wind = self.of.wind / 100.0;
        // How long one way is, and how much of it is done in a second.
        let across = kind == AirKind::Bats;
        let way = if across { w } else { h } + 2.0 * size;
        let rate = match kind {
            AirKind::Stars => speed / (4.0 + 4.0 * always(3)),
            AirKind::Fireflies => speed * 0.1,
            _ => speed * s * pace(kind) / way,
        };
        let far = time * Now::from(rate) + Now::from(always(4));
        let round = far.floor();
        let done = (far - round) as f32;
        let seed = own ^ (round.rem_euclid(1e9) as u32).wrapping_mul(0x85EB_CA6B);
        let luck = |q: u32| chance(seed, q);
        let t = time.rem_euclid(3600.0 * 24.0) as f32;
        let sway = |far: f32, often: f32| ((t * often * (0.7 + 0.6 * always(5)) + always(6)) * TAU).sin() * far;

        let span = w + 2.0 * size;
        // The wind blows everything that falls to one side; what leaves there comes in at the other.
        let blown = |far: f32| (luck(7) * span + wind * 0.8 * way * done + far).rem_euclid(span) - size;
        let [x, y] = match kind {
            AirKind::None => return,
            AirKind::Stars => [w * luck(7), h * luck(8)],
            AirKind::Fireflies => {
                let wander = |q: u32, long: f32| {
                    let home = always(q) * long;
                    let a = (t * speed * (0.031 + 0.02 * always(q + 1)) + always(q + 2)) * TAU;
                    let b = (t * speed * (0.073 + 0.03 * always(q + 3)) + always(q + 4)) * TAU;
                    home + a.sin() * 60.0 * s + b.sin() * 22.0 * s
                };
                [wander(10, w), wander(20, h)]
            }
            AirKind::Bats => {
                let x = done * way - size;
                [if wind < 0.0 { w - x } else { x }, h * (0.05 + 0.9 * luck(8)) + sway(18.0 * s, 0.35)]
            }
            AirKind::Snow => [blown(sway(size * 0.8 + 8.0 * s, 0.16)), done * way - size],
            AirKind::Rain => [blown(0.0), done * way - size],
            AirKind::Petals | AirKind::Leaves => [blown(sway(26.0 * s, 0.17)), done * way - size],
            AirKind::Confetti => [blown(sway(12.0 * s, 0.3)), done * way - size],
            AirKind::Bubbles | AirKind::Embers | AirKind::Hearts => [blown(sway(16.0 * s, 0.2)), h + size - done * way],
        };
        let edge = |v: f32, long: f32| (v.min(long - v) / (long * EDGE)).clamp(0.0, 1.0);
        let alpha = alpha * edge(x, w) * edge(y, h) * (0.55 + 0.45 * near);
        if alpha < 0.004 {
            return;
        }
        let color = self.colors[(luck(9) * self.colors.len() as f32) as usize % self.colors.len()];
        let piece = Piece { seed, near, size, color, done, alpha };
        self.draw(&piece, [x, y], t, wind, pen);
    }

    fn draw(&self, p: &Piece, [x, y]: [f32; 2], t: f32, wind: f32, pen: &mut Pen<'_>) {
        let s = self.scale;
        let luck = |q: u32| chance(p.seed, q);
        // What tumbles is seen from the side now and then.
        let tumble = |often: f32| ((t * often * (0.6 + 0.8 * luck(20)) + luck(21)) * TAU).cos();
        let turning = |often: f32| 360.0 * (luck(22) + t * (luck(23) - 0.5) * often);
        let tint = seen(p.color, p.alpha);
        let dot = |half: f32, soft: f32, tint: Rgba, add: f32, pen: &mut Pen<'_>| {
            let mut q = Quad::shape(x, y, [half, half], if soft > 0.0 { soft * 3.0 } else { 1.0 });
            (q.bend, q.tint, q.add) = (half, tint, add);
            if soft > 0.0 {
                (q.kind, q.line) = (Kind::Blur, soft);
            }
            pen.show(q, Skin::None, Part::Layer);
        };
        match self.of.kind {
            AirKind::None => {}
            // Only those that are near can be seen to have arms.
            AirKind::Snow if p.near > 0.45 => self.stamped([x, y], p.size, turning(0.12), 1.0, tint, pen),
            AirKind::Snow => dot(p.size * 0.3, p.size * 0.1, tint, 0.0, pen),
            AirKind::Rain => {
                let long = p.size * 1.6;
                let mut q = Quad::shape(0.0, 0.0, [(p.size * 0.05).max(0.6 * s), long], 1.0);
                (q.bend, q.tint) = (q.half[0], seen(p.color, p.alpha * 0.6));
                let turn = -(wind * 0.8).atan().to_degrees();
                pen.show(q.moved(&Plane::turn(turn).then(&Plane::shift(x, y))), Skin::None, Part::Layer);
            }
            AirKind::Petals | AirKind::Leaves => {
                self.stamped([x, y], p.size, turning(0.25), 0.2 + 0.8 * tumble(0.3).abs(), tint, pen);
            }
            AirKind::Bats => {
                let flap = 0.45 + 0.55 * tumble(2.2).abs();
                self.stamped([x, y], p.size, tumble(0.3) * 8.0, flap, tint, pen);
            }
            AirKind::Hearts => self.stamped([x, y], p.size, tumble(0.2) * 16.0, 1.0, tint, pen),
            AirKind::Stars => {
                // Dark, bright, dark again.
                let bright = (p.done * PI).sin().powf(1.5);
                self.stamped([x, y], p.size * (0.4 + 0.6 * bright), 0.0, 1.0, seen(tint, bright), pen);
            }
            AirKind::Confetti => {
                let mut q = Quad::shape(0.0, 0.0, [p.size / 2.0, p.size * 0.32], 1.0);
                (q.bend, q.tint) = (p.size * 0.06, tint);
                let way = Plane::scale(1.0, 0.15 + 0.85 * tumble(0.8).abs())
                    .then(&Plane::turn(turning(1.2)))
                    .then(&Plane::shift(x, y));
                pen.show(q.moved(&way), Skin::None, Part::Layer);
            }
            AirKind::Bubbles => bubble([x, y], p.size * 0.6, p.color, p.alpha, pen),
            AirKind::Embers | AirKind::Fireflies => {
                let rises = self.of.kind == AirKind::Embers;
                let often = if rises { 2.6 } else { 0.35 };
                let pulse = 0.5 + 0.5 * ((t * often * (0.6 + 0.8 * luck(20)) + luck(21)) * TAU).sin();
                let light = if rises { (0.6 + 0.4 * pulse) * (1.0 - p.done) } else { pulse * pulse };
                dot(p.size * 0.35, p.size * 0.35, seen(tint, light * 0.5), 0.7, pen);
                let core = std::array::from_fn(|i| if i < 3 { (tint[i] / 2).saturating_add(128) } else { tint[3] });
                dot((p.size * 0.13).max(0.7 * s), 0.0, seen(core, light), 0.4, pen);
            }
        }
    }

    fn stamped(&self, at: [f32; 2], size: f32, turn: f32, thin: f32, tint: Rgba, pen: &mut Pen<'_>) {
        if let Some((stamp, drawn)) = &self.stamp {
            stamp.put(at, size / drawn, turn, thin, tint, pen);
        }
    }
}

/// How far a piece comes in a second, in pixels.
fn pace(kind: AirKind) -> f32 {
    match kind {
        AirKind::None | AirKind::Stars | AirKind::Fireflies => 0.0,
        AirKind::Snow => 48.0,
        AirKind::Rain => 1100.0,
        AirKind::Petals => 54.0,
        AirKind::Leaves => 66.0,
        AirKind::Confetti => 110.0,
        AirKind::Bubbles => 46.0,
        AirKind::Embers => 76.0,
        AirKind::Hearts => 58.0,
        AirKind::Bats => 120.0,
    }
}
