//! Boxes: backgrounds, borders, shadows, stripes, speech bubbles.

use streamchat_draw::{Kind, Quad, Shape};

use super::make::Maker;
use super::{ALONE, Part, Skin, Sprite};
use crate::colors::{Brush, Rgba, Spot};
use crate::design::{self as d, Corner, Edge, Frame, ImageFit, Ink, Paint, StripeSide, Tail};
use crate::pictures::{Fit, Known};

/// Tiles of a background picture in one box.
const TILES: usize = 400;
/// How much of what one can see through frosted glass is covered where there is no such glass.
const WITHOUT_FROST: f32 = 0.4;

/// The outline of a box: its size, its corners, its pointer.
#[derive(Clone, Copy)]
struct Form {
    shape: Shape,
    middle: [f32; 2],
    half: [f32; 2],
    /// Top left, top right, bottom left, bottom right.
    bend: [f32; 4],
    /// The tip and the middle of the base, from the centre.
    pointer: Option<[f32; 4]>,
}

/// How far a box reaches beyond the place of its content: left, top, right, bottom. Like all the
/// room around things in whole pixels: edges are sharp then, and what is in the middle stays there.
pub(super) fn pointer_room(f: &Frame, scale: f32) -> [f32; 4] {
    let size = (f.tail_size * scale).round();
    // One without an edge of its own cannot point at anything.
    if !f.on || blurred(f, scale).is_some() {
        return [0.0; 4];
    }
    match f.tail {
        Tail::None => [0.0; 4],
        Tail::Left => [size, 0.0, 0.0, 0.0],
        Tail::Right => [0.0, 0.0, size, 0.0],
        Tail::TopLeft | Tail::Top | Tail::TopRight => [0.0, size, 0.0, 0.0],
        Tail::BottomLeft | Tail::Bottom | Tail::BottomRight => [0.0, 0.0, 0.0, size],
    }
}

/// How soft the edge of a haze is.
fn blurred(f: &Frame, scale: f32) -> Option<f32> {
    let sigma = f.soft * scale / 2.0;
    (sigma > 0.3).then_some(sigma)
}

/// How round the corners of whatever slides about in a box of this size have to be cut off, so that
/// nothing sticks out of it.
pub fn corners(f: &Frame, size: [f32; 2], scale: f32) -> [f32; 4] {
    let form = Form::new(f, [0.0, 0.0, size[0], size[1]], scale);
    match form.shape {
        _ if blurred(f, scale).is_some() => [0.0; 4],
        Shape::Slant => [0.0; 4],
        // The arc that touches the straight cut in its middle.
        Shape::Cut => form.bend.map(|b| b * 1.7),
        _ => form.bend,
    }
}

/// How far a box reaches beyond its own place at both sides.
pub(super) fn out(f: &Frame, scale: f32) -> f32 {
    if f.on { (f.out.min(f.pad_x) * scale).round() } else { 0.0 }
}

/// The room a box takes around its content: left, top, right, bottom.
pub(super) fn padding(f: &Frame, scale: f32) -> [f32; 4] {
    if !f.on {
        return [0.0; 4];
    }
    let [x, y] = [(f.pad_x * scale).round() - out(f, scale), (f.pad_y * scale).round()];
    let mut p = pointer_room(f, scale);
    let bar = bar(f, scale);
    // A bar inside the box needs some air on both sides, one along its edge brings its own.
    let bar = if f.stripe_inset { bar + inset(f, scale) } else { bar };
    let [left, top, right, bottom] = match f.stripe {
        StripeSide::None => [0.0; 4],
        StripeSide::Left => [bar, 0.0, 0.0, 0.0],
        StripeSide::Right => [0.0, 0.0, bar, 0.0],
        StripeSide::Top => [0.0, bar, 0.0, 0.0],
        StripeSide::Bottom => [0.0, 0.0, 0.0, bar],
        StripeSide::Both => [bar, 0.0, bar, 0.0],
    };
    p[0] += x + left + (f.more_left * scale).round();
    p[1] += y + top;
    p[2] += x + right + (f.more_right * scale).round();
    p[3] += (y + (f.drop * scale).round()).max(0.0) + bottom;
    p
}

/// How wide its stripe is.
fn bar(f: &Frame, scale: f32) -> f32 {
    (f.stripe_width * scale).round().max(1.0)
}

/// Where the box itself is when it takes this place together with its pointer.
pub(super) fn inner_rect(f: &Frame, at: [f32; 2], size: [f32; 2], scale: f32) -> [f32; 4] {
    let ([l, t, r, b], out) = (pointer_room(f, scale), out(f, scale));
    [at[0] + l - out, at[1] + t, at[0] + size[0] - r + out, at[1] + size[1] - b]
}

/// How far a bar inside a box is from its edge.
fn inset(f: &Frame, scale: f32) -> f32 {
    ((f.radius * 0.3).max(4.0) * scale).round()
}

impl Form {
    /// `rect` is the box without its pointer.
    fn new(f: &Frame, rect: [f32; 4], scale: f32) -> Form {
        let [l, t, r, b] = rect;
        let half = [(r - l) / 2.0, (b - t) / 2.0];
        let most = half[0].min(half[1]);
        let bend = |c: Corner| {
            let radius = if f.sharp.contains(&c) { f.sharp_radius } else { f.radius };
            (radius * scale).min(most)
        };
        let shape = match f.shape {
            d::Shape::Round => Shape::Round,
            d::Shape::Cut => Shape::Cut,
            d::Shape::Slant => Shape::Slant,
        };
        let bend = if shape == Shape::Slant {
            [(f.radius * scale).min(half[0]); 4]
        } else {
            [bend(Corner::TopLeft), bend(Corner::TopRight), bend(Corner::BottomLeft), bend(Corner::BottomRight)]
        };
        let mut form = Form { shape, middle: [(l + r) / 2.0, (t + b) / 2.0], half, bend, pointer: None };
        if f.tail != Tail::None && blurred(f, scale).is_none() {
            let size = f.tail_size * scale;
            let foot = size * 0.55;
            // Where the pointer begins: next to the corner, or in the middle when the box is small.
            let near = |half: f32, bend: f32| -(half - bend - foot).max(0.0);
            let [x, y] = half;
            form.shape = Shape::Bubble;
            form.pointer = Some(match f.tail {
                Tail::Left | Tail::None => [-x - size, near(y, bend[0]), -x, near(y, bend[0])],
                Tail::Right => [x + size, near(y, bend[1]), x, near(y, bend[1])],
                Tail::TopLeft => [near(x, bend[0]) - foot * 0.6, -y - size, near(x, bend[0]), -y],
                Tail::Top => [0.0, -y - size, 0.0, -y],
                Tail::Bottom => [0.0, y + size, 0.0, y],
                Tail::TopRight => [foot * 0.6 - near(x, bend[1]), -y - size, -near(x, bend[1]), -y],
                Tail::BottomLeft => [near(x, bend[2]) - foot * 0.6, y + size, near(x, bend[2]), y],
                Tail::BottomRight => [foot * 0.6 - near(x, bend[3]), y + size, -near(x, bend[3]), y],
            });
        }
        form
    }

    /// Left, top, right, bottom.
    fn rect(&self) -> [f32; 4] {
        let ([x, y], [w, h]) = (self.middle, self.half);
        [x - w, y - h, x + w, y + h]
    }

    /// The same, but its corners do not stick out of those of the box it stands in, whose border is
    /// this wide.
    fn within(mut self, outer: &Form, line: f32) -> Form {
        let (own, all) = (self.rect(), outer.rect());
        for (n, bend) in self.bend.iter_mut().enumerate() {
            let (right, low) = (n % 2 == 1, n > 1);
            let x = if right { all[2] - own[2] } else { own[0] - all[0] };
            let y = if low { all[3] - own[3] } else { own[1] - all[1] };
            let near = x.min(y);
            // Whatever reaches out of it on purpose does not belong into its corner.
            if near >= 0.0 && x.max(y) < outer.bend[n] {
                let round = outer.bend[n] - near.max(line);
                if round > *bend {
                    *bend = round.min(self.half[0]).min(self.half[1]);
                    if outer.shape == Shape::Cut && self.shape == Shape::Round {
                        self.shape = Shape::Cut;
                    }
                }
            }
        }
        self
    }

    /// The same, smaller by `d` on every side (larger when it is below 0).
    fn inside(&self, d: f32) -> Form {
        let half = self.half.map(|h| (h - d).max(0.0));
        let bend = match self.shape {
            // It leans as much as before.
            Shape::Slant => self.bend.map(|b| b * half[1] / self.half[1].max(0.01)),
            _ => self.bend.map(|b| (b - d).max(0.0)),
        };
        // The sides of a pointer lean, so its tip moves further than they do.
        let pointer = self.pointer.map(|[tx, ty, bx, by]| {
            let [x, y] = [tx - bx, ty - by];
            let long = x.hypot(y).max(0.01);
            let tip = (2.0 * d).min(long) / long;
            let base = if x.abs() > y.abs() { [bx - d * x.signum(), by] } else { [bx, by - d * y.signum()] };
            [tx - x * tip, ty - y * tip, base[0], base[1]]
        });
        Form { half, bend, pointer, ..*self }
    }

    /// A shadow around it, or one that falls into it: larger by `spread` and moved.
    fn shadow(&self, kind: Kind, sigma: f32, spread: f32, [x, y]: [f32; 2]) -> Vec<Quad> {
        // Less than this would not be a soft edge any more but a ragged one.
        let sigma = sigma.max(0.3);
        let grown = self.inside(-spread);
        let moved = Form { middle: [self.middle[0] + x, self.middle[1] + y], ..grown };
        let room = if kind == Kind::Inset { x.abs().max(y.abs()) + spread.abs() + 1.0 } else { sigma * 3.0 };
        moved.cut_quads(kind, sigma, room, None, Some((self, [-x, -y, spread])))
    }

    /// The quads that show it: one, or one for each corner when these differ. `clip`: only this
    /// part of it, measured from the centre.
    fn quads(&self, kind: Kind, line: f32, room: f32, clip: Option<[f32; 4]>) -> Vec<Quad> {
        self.cut_quads(kind, line, room, clip, None)
    }

    /// `cut`: the box a shadow belongs to, where that is and how much smaller.
    fn cut_quads(
        &self,
        kind: Kind,
        line: f32,
        room: f32,
        clip: Option<[f32; 4]>,
        cut: Option<(&Form, [f32; 3])>,
    ) -> Vec<Quad> {
        let [x, y] = self.half;
        let mut all = [-x - room, -y - room, x + room, y + room];
        if let Some([px, py, ..]) = self.pointer {
            all = [all[0].min(px - room), all[1].min(py - room), all[2].max(px + room), all[3].max(py + room)];
        }
        let quad = |on: [f32; 4], corner: usize| {
            let on = clip.map_or(on, |c| [on[0].max(c[0]), on[1].max(c[1]), on[2].min(c[2]), on[3].min(c[3])]);
            let q = Quad {
                on,
                half: self.half,
                bend: self.bend[corner],
                line,
                cut: cut.map_or([0.0; 4], |(of, [x, y, less])| [x, y, less, of.bend[corner]]),
                kind,
                shape: self.shape,
                uv: self.pointer.unwrap_or_default(),
                ..Quad::default()
            };
            (on[0] < on[2] && on[1] < on[3]).then(|| q.spread(self.middle[0], self.middle[1]))
        };
        let [l, t, r, b] = all;
        let alike = |form: &Form| form.bend.iter().all(|v| *v == form.bend[0]);
        if alike(self) && cut.is_none_or(|(of, _)| alike(of)) {
            return quad(all, 0).into_iter().collect();
        }
        let corners = [[l, t, 0.0, 0.0], [0.0, t, r, 0.0], [l, 0.0, 0.0, b], [0.0, 0.0, r, b]];
        corners.into_iter().enumerate().filter_map(|(corner, on)| quad(on, corner)).collect()
    }
}

/// Whether nothing can be seen through a coat of this paint.
fn opaque(paint: &Paint, alpha: f32) -> bool {
    let full = |ink: &Ink| match ink {
        Ink::Rgba([.., a]) => *a == 255,
        Ink::Toned(tone) => tone.on([0, 0, 0, 255])[3] == 255,
        _ => true,
    };
    alpha >= 100.0
        && match paint {
            Paint::Plain(ink) => full(ink),
            Paint::Fade { stops: all, .. } | Paint::Any { of: all, .. } => all.iter().all(full),
        }
}

/// The box something stands in.
#[derive(Clone, Copy)]
pub(super) struct Outer<'a> {
    pub frame: &'a Frame,
    pub rect: [f32; 4],
}

fn mixed(c: Rgba, with: u8, much: f32) -> Rgba {
    let mix = |v: u8| (f32::from(v) + (f32::from(with) - f32::from(v)) * much) as u8;
    [mix(c[0]), mix(c[1]), mix(c[2]), c[3]]
}

impl Maker<'_, '_> {
    /// Paints a box around `rect`; its pointer reaches beyond that.
    pub(super) fn frame(&mut self, f: &Frame, rect: [f32; 4], part: Part) {
        self.frame_in(f, rect, part, None);
    }

    /// The same for a box in another one: it keeps to the border and the corners of that.
    pub(super) fn frame_in(&mut self, f: &Frame, rect: [f32; 4], part: Part, outer: Option<Outer>) {
        if !f.on || rect[0] >= rect[2] || rect[1] >= rect[3] {
            return;
        }
        let s = self.scale;
        let mut rect = rect.map(f32::round);
        let outer = outer.filter(|o| o.frame.on && blurred(o.frame, s).is_none());
        let mut corners = None;
        if let Some(o) = outer {
            let line = if o.frame.border_alpha > 0.0 { (o.frame.border * s).round() } else { 0.0 };
            let all = o.rect.map(f32::round);
            for side in 0..4 {
                let sign = if side < 2 { 1.0 } else { -1.0 };
                let from_edge = (rect[side] - all[side]) * sign;
                if (0.0..line).contains(&from_edge) {
                    rect[side] = all[side] + line * sign;
                }
            }
            corners = Some((Form::new(o.frame, all, s), line));
        }
        let mut form = Form::new(f, rect, s);
        if let Some((outer, line)) = &corners {
            form = form.within(outer, *line);
        }
        let form = form;
        let spot = Spot { word: self.number, letter: self.number, region: rect, ..Spot::default() };
        let soft = blurred(f, s);
        let washed = opaque(&f.wash, f.wash_alpha);
        // What is behind a box one can see through must not show in it. Behind any other box it
        // goes on: two soft edges that only touch would let some light through.
        let around = if washed || opaque(&f.paint, f.alpha) || soft.is_some() { Kind::Blur } else { Kind::Halo };

        if f.shadow.alpha > 0.0 {
            let brush = self.brush(&f.shadow.paint);
            let quads =
                form.shadow(around, f.shadow.blur * s / 2.0, f.shadow.spread * s, [f.shadow.x * s, f.shadow.y * s]);
            self.painted(quads, &brush, &spot, f.shadow.alpha / 100.0, Part::Shade);
        }
        if f.glow.size > 0.0 && f.glow.power > 0.0 {
            let brush = self.brush(&f.glow.paint);
            let mut quads = form.shadow(around, f.glow.size * s / 2.4, 0.0, [0.0; 2]);
            quads.iter_mut().for_each(|q| q.add = GLOW);
            self.shone(quads, &brush, &spot, f.glow.power / 100.0, Part::Shade);
        }
        // Under a border that hides it the box ends a little earlier: two edges in the same place let
        // some of the lower one through.
        let line = f.border * s;
        let bordered = line >= 1.0 && f.edge != Edge::Double && opaque(&f.border_paint, f.border_alpha);
        let filled = if bordered { form.inside((line / 2.0).min(1.0)) } else { form };
        let body = || match soft {
            Some(sigma) => form.shadow(Kind::Blur, sigma, 0.0, [0.0; 2]),
            None => filled.quads(Kind::Fill, 0.0, 1.0, None),
        };
        // Nothing is left of a colour under a second one that hides it, except at the edge.
        let mut alpha = if washed { 0.0 } else { f.alpha };
        if f.frost > 0.0 && !washed {
            if self.t.glass {
                body().into_iter().for_each(|q| self.put(q, Skin::Glass(f.frost * s), part, ALONE, 0.0));
            } else {
                // Sharp things right behind letters are harder to bear than blurred ones.
                alpha += (100.0 - alpha) * WITHOUT_FROST;
            }
        }
        if alpha > 0.0 {
            let brush = self.brush(&f.paint);
            self.painted(body(), &brush, &spot, alpha / 100.0, part);
        }
        if f.wash_alpha > 0.0 {
            let brush = self.brush(&f.wash);
            self.painted(body(), &brush, &spot, f.wash_alpha / 100.0, part);
        }
        if !f.image.is_empty() && f.image_alpha > 0.0 {
            self.background(f, &form, part);
        }
        if f.inner.alpha > 0.0 {
            let brush = self.brush(&f.inner.paint);
            let quads =
                form.shadow(Kind::Inset, f.inner.blur * s / 2.0, -f.inner.spread * s, [f.inner.x * s, f.inner.y * s]);
            self.painted(quads, &brush, &spot, f.inner.alpha / 100.0, part);
        }
        if f.stripe != StripeSide::None {
            self.stripe(f, &form, &spot, part);
        }
        if f.border > 0.0 && f.border_alpha > 0.0 {
            self.border(f, &form, &spot, part);
        }
    }

    fn painted(&mut self, quads: Vec<Quad>, brush: &Brush, spot: &Spot, alpha: f32, part: Part) {
        for mut quad in quads {
            brush.paint(&mut quad, spot, alpha);
            self.put(quad, Skin::None, part, ALONE, brush.run());
        }
    }

    /// Light may be stronger than one coat of paint.
    fn shone(&mut self, quads: Vec<Quad>, brush: &Brush, spot: &Spot, power: f32, part: Part) {
        for coat in 0..3 {
            let alpha = (power - coat as f32).min(1.0);
            if alpha > 0.01 {
                self.painted(quads.clone(), brush, spot, alpha, part);
            }
        }
    }

    fn stripe(&mut self, f: &Frame, form: &Form, spot: &Spot, part: Part) {
        let brush = self.brush(&f.stripe_paint);
        let wide = bar(f, self.scale);
        let [x, y] = form.half;
        let sides: &[StripeSide] = match f.stripe {
            StripeSide::None => &[],
            StripeSide::Both => &[StripeSide::Left, StripeSide::Right],
            StripeSide::Left => &[StripeSide::Left],
            StripeSide::Right => &[StripeSide::Right],
            StripeSide::Top => &[StripeSide::Top],
            StripeSide::Bottom => &[StripeSide::Bottom],
        };
        for side in sides {
            if f.stripe_inset {
                let gap = inset(f, self.scale);
                let [cx, cy] = form.middle;
                let (at, half) = match side {
                    StripeSide::Right => ([cx + x - gap - wide / 2.0, cy], [wide / 2.0, y - gap]),
                    StripeSide::Top => ([cx, cy - y + gap + wide / 2.0], [x - gap, wide / 2.0]),
                    StripeSide::Bottom => ([cx, cy + y - gap - wide / 2.0], [x - gap, wide / 2.0]),
                    _ => ([cx - x + gap + wide / 2.0, cy], [wide / 2.0, y - gap]),
                };
                let half = half.map(|h| h.max(0.5));
                let quad = Quad { bend: half[0].min(half[1]), ..Quad::shape(at[0], at[1], half, 1.0) };
                let region = [at[0] - half[0], at[1] - half[1], at[0] + half[0], at[1] + half[1]];
                self.painted(vec![quad], &brush, &Spot { region, ..*spot }, 1.0, part);
                continue;
            }
            let on = match side {
                StripeSide::Right => [x - wide, -y - 1.0, x + 1.0, y + 1.0],
                StripeSide::Top => [-x - 1.0, -y - 1.0, x + 1.0, wide - y],
                StripeSide::Bottom => [-x - 1.0, y - wide, x + 1.0, y + 1.0],
                _ => [-x - 1.0, -y - 1.0, wide - x, y + 1.0],
            };
            let [cx, cy] = form.middle;
            let region = [cx + on[0], cy + on[1], cx + on[2], cy + on[3]];
            let quads = form.quads(Kind::Fill, 0.0, 1.0, Some(on));
            self.painted(quads, &brush, &Spot { region, ..*spot }, 1.0, part);
        }
    }

    fn border(&mut self, f: &Frame, form: &Form, spot: &Spot, part: Part) {
        let brush = self.brush(&f.border_paint);
        let (line, alpha) = (f.border * self.scale, f.border_alpha / 100.0);
        match f.edge {
            Edge::Plain => self.painted(form.quads(Kind::Ring, line, 1.0, None), &brush, spot, alpha, part),
            Edge::Double => {
                let thin = (line / 3.0).max(1.0);
                self.painted(form.quads(Kind::Ring, thin, 1.0, None), &brush, spot, alpha, part);
                let inner = form.inside((line - thin).max(thin * 2.0));
                self.painted(inner.quads(Kind::Ring, thin, 1.0, None), &brush, spot, alpha, part);
            }
            Edge::Bevel => {
                let mut base = Quad::default();
                brush.paint(&mut base, &Spot::default(), 1.0);
                let color = if base.row < 0.0 { base.tint } else { [192, 192, 192, 255] };
                let halves = Brush::halves(mixed(color, 255, 0.6), mixed(color, 0, 0.55), self.t.ramps);
                for mut quad in form.quads(Kind::Ring, line, 1.0, None) {
                    halves.paint(&mut quad, spot, alpha);
                    // The light part ends exactly in the corners, whatever the proportions.
                    let [l, t, r, b] = quad.on;
                    let at = |x: f32, y: f32| 0.5 + (x / form.half[0] + y / form.half[1]) / 8.0;
                    quad.ramp = [at(l, t), at(r, t), at(l, b), at(r, b)];
                    self.put(quad, Skin::None, part, ALONE, 0.0);
                }
            }
        }
    }

    /// A picture in the box.
    fn background(&mut self, f: &Frame, form: &Form, part: Part) {
        let id = self.t.pictures.need(&f.image.as_str().into(), Fit::Inside(1024, 1024), false, self.t.now);
        self.pictures.push(id);
        let size = match self.t.pictures.known(id, self.t.now) {
            Known::Size(s) => s.map(|v| v as f32),
            Known::Coming(_) | Known::Failed => {
                self.open.push(id);
                return;
            }
        };
        let tint = [255, 255, 255, (f.image_alpha * 2.55).round() as u8];
        let scale = self.scale;
        let [x, y] = form.half;
        let mut put = |quads: Vec<Quad>, uv: &dyn Fn([f32; 4]) -> [f32; 4]| {
            for mut quad in quads {
                (quad.uv, quad.tint) = (uv(quad.on), tint);
                self.put(quad, Skin::Film(id), part, ALONE, 0.0);
            }
        };
        // A picture cannot have a pointer: it ends at the box.
        let form =
            Form { shape: if form.pointer.is_some() { Shape::Round } else { form.shape }, pointer: None, ..*form };
        match f.image_fit {
            ImageFit::Stretch | ImageFit::Cover => {
                // How much of the picture is to be seen, across and down.
                let (wide, high) = (x / size[0], y / size[1]);
                let seen = if f.image_fit == ImageFit::Stretch {
                    [1.0, 1.0]
                } else {
                    [(wide / high).min(1.0), (high / wide).min(1.0)]
                };
                let at = |v: f32, half: f32, seen: f32| 0.5 + v / half / 2.0 * seen;
                put(form.quads(Kind::Picture, 0.0, 1.0, None), &|on| {
                    [at(on[0], x, seen[0]), at(on[1], y, seen[1]), at(on[2], x, seen[0]), at(on[3], y, seen[1])]
                });
            }
            ImageFit::Tile => {
                let tile = size.map(|v| (v * scale).max(4.0));
                let count = [(x * 2.0 / tile[0]).ceil() as usize, (y * 2.0 / tile[1]).ceil() as usize];
                for i in 0..(count[0] * count[1]).min(TILES) {
                    let [l, t] = [(i % count[0]) as f32 * tile[0] - x, (i / count[0]) as f32 * tile[1] - y];
                    let one = [l, t, (l + tile[0]).min(x), (t + tile[1]).min(y)];
                    put(form.quads(Kind::Picture, 0.0, 0.0, Some(one)), &|on| {
                        [(on[0] - l) / tile[0], (on[1] - t) / tile[1], (on[2] - l) / tile[0], (on[3] - t) / tile[1]]
                    });
                }
            }
            ImageFit::Frame => {
                // Corners keep their size, everything between them is stretched.
                let edge = [0, 1].map(|a| f.image_edge.min(size[a] / 2.0 - 0.5));
                let wide = [0, 1].map(|a| (edge[a] * scale).min(form.half[a]));
                let cuts = |a: usize| {
                    let h = form.half[a];
                    ([-h, wide[a] - h, h - wide[a], h], [0.0, edge[a] / size[a], 1.0 - edge[a] / size[a], 1.0])
                };
                let ((xs, us), (ys, vs)) = (cuts(0), cuts(1));
                let plain = Form { shape: Shape::Round, bend: [0.0; 4], ..form };
                for row in 0..3 {
                    for col in 0..3 {
                        let one = [xs[col], ys[row], xs[col + 1], ys[row + 1]];
                        put(plain.quads(Kind::Picture, 0.0, 0.0, Some(one)), &|_| {
                            [us[col], vs[row], us[col + 1], vs[row + 1]]
                        });
                    }
                }
            }
        }
    }

    pub(super) fn put(&mut self, quad: Quad, skin: Skin, part: Part, letter: u32, run: f32) {
        if quad.tint[3] == 0 {
            return;
        }
        self.runs |= run != 0.0;
        self.out.push(Sprite { quad, skin, instead: self.instead, part, letter, run });
    }
}

/// How much of a glow is light: with 1 it would not be seen on anything bright, with 0 it would
/// look like a stain.
pub(super) const GLOW: f32 = 0.55;
