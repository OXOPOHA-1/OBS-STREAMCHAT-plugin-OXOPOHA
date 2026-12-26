//! The rules of `streamchat_draw` written down as slowly and plainly as possible: every pixel on
//! its own, in floating point, with shapes as outlines of many short lines. What the renderer does
//! is measured against this.
#![allow(dead_code)]

use std::collections::HashMap;
use streamchat_draw::{Format, Frame, Kind, Lens, Load, Quad, Shape, Tex, chance};

pub type Colour = [f64; 4];
type Spot = [f64; 2];

pub struct Texture {
    w: usize,
    h: usize,
    cells: Vec<Colour>,
}

impl Texture {
    fn cell(&self, x: i64, y: i64) -> Colour {
        self.cells[y.clamp(0, self.h as i64 - 1) as usize * self.w + x.clamp(0, self.w as i64 - 1) as usize]
    }

    /// Linear filtering at a place in texels.
    fn read(&self, x: f64, y: f64, cell: impl Fn(i64, i64) -> Colour) -> Colour {
        let (x, y) = (x - 0.5, y - 0.5);
        let (i, j) = (x.floor(), y.floor());
        let (fx, fy) = (x - i, y - j);
        let (i, j) = (i as i64, j as i64);
        let (a, b, c, d) = (cell(i, j), cell(i + 1, j), cell(i, j + 1), cell(i + 1, j + 1));
        std::array::from_fn(|k| (a[k] * (1.0 - fx) + b[k] * fx) * (1.0 - fy) + (c[k] * (1.0 - fx) + d[k] * fx) * fy)
    }

    fn at(&self, u: f64, v: f64) -> Colour {
        self.read(u * self.w as f64, v * self.h as f64, |x, y| self.cell(x, y))
    }

    fn gradient(&self, row: f64, g: f64) -> Colour {
        let g = g - g.floor();
        let y = (row as usize).min(self.h - 1);
        let w = self.w as i64;
        self.read(g * w as f64, y as f64 + 0.5, |x, y| {
            self.cells[y.max(0) as usize * w as usize + x.rem_euclid(w) as usize]
        })
    }
}

/// A closed line around a shape.
struct Outline(Vec<Spot>);

impl Outline {
    /// Rounds the corners with arcs that touch both sides.
    fn rounded(corners: &[Spot], r: f64) -> Outline {
        let n = corners.len();
        let mut points = Vec::new();
        for i in 0..n {
            let (a, v, b) = (corners[(i + n - 1) % n], corners[i], corners[(i + 1) % n]);
            let unit = |to: Spot| {
                let d = [to[0] - v[0], to[1] - v[1]];
                let l = d[0].hypot(d[1]);
                [d[0] / l, d[1] / l]
            };
            let (a, b) = (unit(a), unit(b));
            let half = ((a[0] * b[0] + a[1] * b[1]).clamp(-1.0, 1.0)).acos() / 2.0;
            let mid = [a[0] + b[0], a[1] + b[1]];
            let l = mid[0].hypot(mid[1]);
            let centre = [v[0] + mid[0] / l * r / half.sin(), v[1] + mid[1] / l * r / half.sin()];
            let touch = |side: Spot| [v[0] + side[0] * r / half.tan(), v[1] + side[1] * r / half.tan()];
            let (from, to) = (touch(a), touch(b));
            let angle = |p: Spot| (p[1] - centre[1]).atan2(p[0] - centre[0]);
            let start = angle(from);
            let mut way = angle(to) - start;
            way -= (way / std::f64::consts::TAU).round() * std::f64::consts::TAU;
            let steps = if r > 0.0 { 24 } else { 0 };
            points.push(from);
            for s in 1..=steps {
                let t = start + way * s as f64 / steps as f64;
                points.push([centre[0] + r * t.cos(), centre[1] + r * t.sin()]);
            }
        }
        Outline(points)
    }

    fn distance(&self, p: Spot) -> f64 {
        let (mut near, mut inside) = (f64::MAX, false);
        for (i, &a) in self.0.iter().enumerate() {
            let b = self.0[(i + 1) % self.0.len()];
            let (d, to) = ([b[0] - a[0], b[1] - a[1]], [p[0] - a[0], p[1] - a[1]]);
            let long = d[0] * d[0] + d[1] * d[1];
            let t = if long > 0.0 { ((to[0] * d[0] + to[1] * d[1]) / long).clamp(0.0, 1.0) } else { 0.0 };
            near = near.min((to[0] - d[0] * t).hypot(to[1] - d[1] * t));
            if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < a[0] + (p[1] - a[1]) * d[0] / d[1] {
                inside = !inside;
            }
        }
        if inside { -near } else { near }
    }
}

fn outlines(q: &Quad) -> Vec<Outline> {
    let [w, h] = q.half.map(|v| v as f64);
    let bend = q.bend as f64;
    let least = w.min(h);
    let corners = [[-w, -h], [w, -h], [w, h], [-w, h]];
    match q.shape {
        Shape::Round => vec![Outline::rounded(&corners, bend.min(least))],
        Shape::Cut => {
            let c = bend.min(least);
            let points =
                [[c - w, -h], [w - c, -h], [w, c - h], [w, h - c], [w - c, h], [c - w, h], [-w, h - c], [-w, c - h]];
            vec![Outline(points.to_vec())]
        }
        Shape::Slant => vec![Outline(vec![[-w + bend, -h], [w, -h], [w - bend, h], [-w, h]])],
        Shape::Hexagon => {
            let points = [[0.0, -h], [w, -h / 2.0], [w, h / 2.0], [0.0, h], [-w, h / 2.0], [-w, -h / 2.0]];
            vec![Outline::rounded(&points, bend)]
        }
        Shape::Bubble => {
            let [tx, ty, bx, by] = q.uv.map(|v| v as f64);
            let (dx, dy) = (tx - bx, ty - by);
            let long = dx.hypot(dy);
            let side = [-dy * 0.55, dx * 0.55];
            let inner = [bx - dx / long * least, by - dy / long * least];
            let pointer = vec![
                [tx, ty],
                [bx + side[0], by + side[1]],
                [inner[0] + side[0], inner[1] + side[1]],
                [inner[0] - side[0], inner[1] - side[1]],
                [bx - side[0], by - side[1]],
            ];
            vec![Outline::rounded(&corners, bend.min(least)), Outline(pointer)]
        }
    }
}

/// `u` and `v` at a place of the picture, if the quad is there.
fn place(q: &Quad, x: f64, y: f64) -> Option<Spot> {
    let uv = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]];
    for [i, j, k] in [[0, 1, 2], [1, 3, 2]] {
        let [a, b, c] = [i, j, k].map(|n| q.at[n].map(|v| v as f64));
        let area = |a: Spot, b: Spot, c: Spot| (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        let (pa, pb, pc) = ([a[0], a[1]], [b[0], b[1]], [c[0], c[1]]);
        let all = area(pa, pb, pc);
        let p = [x, y];
        let part = [area(p, pb, pc) / all, area(pa, p, pc) / all, area(pa, pb, p) / all];
        if part.iter().all(|v| *v >= -1e-9) {
            let w = [part[0] / a[2], part[1] / b[2], part[2] / c[2]];
            let sum = w[0] + w[1] + w[2];
            let mix = |n: usize| (uv[i][n] * w[0] + uv[j][n] * w[1] + uv[k][n] * w[2]) / sum;
            return Some([mix(0), mix(1)]);
        }
    }
    None
}

#[derive(Default)]
pub struct Reference {
    textures: HashMap<Tex, Texture>,
}

impl Reference {
    fn load(&mut self, load: &Load) {
        match load {
            Load::New { tex, size, .. } => {
                let [w, h] = size.map(|v| v as usize);
                self.textures.insert(*tex, Texture { w, h, cells: vec![[0.0; 4]; w * h] });
            }
            Load::Part { tex, at, size, bytes } => {
                let t = self.textures.get_mut(tex).unwrap();
                let each = bytes.len() / (size[0] * size[1]) as usize;
                let format = if each == 1 { Format::Mask } else { Format::Image };
                for (i, cell) in bytes.chunks(format.bytes()).enumerate() {
                    let (x, y) = (i % size[0] as usize + at[0] as usize, i / size[0] as usize + at[1] as usize);
                    t.cells[y * t.w + x] = std::array::from_fn(|k| cell[k.min(each - 1)] as f64 / 255.0);
                }
            }
            Load::Drop(tex) => {
                self.textures.remove(tex);
            }
        }
    }

    /// `aside` is a tiny way: see where it is used. Neither of two answers for two different ways
    /// is more right than the other.
    pub fn draw(&mut self, frame: &Frame, aside: Spot) -> Vec<Colour> {
        frame.loads.iter().for_each(|l| self.load(l));
        let [w, h] = frame.size.map(|v| v as usize);
        let mut picture = vec![[0.0; 4]; w * h];
        for batch in &frame.batches {
            for q in &frame.quads[batch.first as usize..batch.end as usize] {
                let shapes = outlines(q);
                let edges = outlines(&Quad { half: q.half.map(|h| h - q.cut[2]), bend: q.cut[3], ..*q });
                for (i, px) in picture.iter_mut().enumerate() {
                    let (x, y) = ((i % w) as f64 + 0.5, (i / w) as f64 + 0.5);
                    if let Some([l, t, r, b]) = batch.clip
                        && (x < l as f64 || x >= r as f64 || y < t as f64 || y >= b as f64)
                    {
                        continue;
                    }
                    let Some(uv) = place(q, x, y) else { continue };
                    let mask = batch.mask.and_then(|t| self.textures.get(&t));
                    let image = batch.image.and_then(|t| self.textures.get(&t));
                    let ramps = frame.ramps.and_then(|t| self.textures.get(&t));
                    let mut out = pixel(q, [&shapes, &edges], uv, [x, y], mask, image, ramps, aside);
                    if batch.fade {
                        let left = frame.faded(x as f32, y as f32) as f64;
                        out = out.map(|v| v * left);
                    }
                    *px = std::array::from_fn(|k| (out[k] + px[k] * (1.0 - out[3])).min(1.0));
                }
            }
        }
        match &frame.lens {
            Some(lens) => looked_through(lens, w, h, picture),
            None => picture,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn pixel(
    q: &Quad,
    [shapes, edges]: [&[Outline]; 2],
    [u, v]: Spot,
    [x, y]: Spot,
    mask: Option<&Texture>,
    image: Option<&Texture>,
    ramps: Option<&Texture>,
    aside: Spot,
) -> Colour {
    let mix = |a: f32, b: f32, t: f64| a as f64 + (b as f64 - a as f64) * t;
    let [l, t, r, b] = q.uv;
    let (tu, tv) = (mix(l, r, u), mix(t, b, v));
    // The distance from the edge of some outlines around a middle, and how much of the pixel is
    // inside at a distance.
    let measured = |outlines: &[Outline], middle: [f32; 2]| {
        let distance = |x: f64, y: f64| {
            // A place next to the edge may be off the quad: the plane goes on.
            let [u, v] = place(q, x, y)?;
            let p = [mix(q.on[0], q.on[2], u), mix(q.on[1], q.on[3], v)];
            let p = [p[0] - middle[0] as f64, p[1] - middle[1] as f64];
            Some(outlines.iter().map(|s| s.distance(p)).fold(f64::MAX, f64::min))
        };
        let d = distance(x, y).unwrap();
        // The slope of the distance on the screen, a little aside: where two sides are equally far
        // it depends on the direction which of them counts.
        let ([x, y], step) = ([x + aside[0], y + aside[1]], 1e-5);
        let slope = || {
            let here = distance(x, y)?;
            Some(((distance(x + step, y)? - here) / step).hypot((distance(x, y + step)? - here) / step))
        };
        (d, slope().unwrap_or(1.0).max(1e-6))
    };
    let cover = if q.kind == Kind::Mask {
        mask.map_or(0.0, |m| m.at(tu, tv)[3])
    } else {
        let (d, aa) = measured(shapes, [0.0; 2]);
        let inside = |d: f64, aa: f64| (0.5 - d / aa).clamp(0.0, 1.0);
        let blur = 1.0 / (1.0 + (1.7 * d / q.line as f64).exp());
        let in_box = || {
            let (h, aa) = measured(edges, [q.cut[0], q.cut[1]]);
            inside(h, aa)
        };
        match q.kind {
            Kind::Ring => inside(d, aa) - inside(d + q.line as f64, aa),
            Kind::Blur => blur,
            Kind::Halo => blur * (1.0 - in_box()),
            Kind::Inset => (1.0 - blur) * in_box(),
            _ => inside(d, aa),
        }
    };
    let mut colour = q.tint.map(|v| v as f64 / 255.0);
    if q.row >= 0.0
        && let Some(ramps) = ramps
    {
        let [a, b, c, d] = q.ramp;
        let g = mix(a, b, u) * (1.0 - v) + mix(c, d, u) * v;
        let c = ramps.gradient(q.row as f64, g);
        colour = std::array::from_fn(|k| colour[k] * c[k]);
    }
    let a = colour[3];
    let mut out = [colour[0] * a, colour[1] * a, colour[2] * a, a].map(|v| v * cover);
    if q.kind == Kind::Picture {
        let c = image.map_or([0.0; 4], |i| i.at(tu, tv));
        out = std::array::from_fn(|k| out[k] * c[k]);
    }
    out[3] *= 1.0 - q.add as f64;
    out
}

type Look<'a> = Box<dyn Fn(f64, f64) -> Colour + 'a>;

/// Every step of the lens as a function of the place that asks the step before it.
fn looked_through(lens: &Lens, w: usize, h: usize, cells: Vec<Colour>) -> Vec<Colour> {
    let (fw, fh) = (w as f64, h as f64);
    let picture = Texture { w, h, cells };
    let nothing = |x: i64, y: i64| {
        let there = (0..w as i64).contains(&x) && (0..h as i64).contains(&y);
        if there { picture.cell(x, y) } else { [0.0; 4] }
    };
    let look: Look = Box::new(|x, y| picture.read(x, y, nothing));
    let m = lens.tilt.0.map(|row| row.map(|v| v as f64));
    let tilted: Look = Box::new(move |x, y| {
        let [a, b, c] = m.map(|m| m[0] * x / fw + m[1] * y / fh + m[2]);
        if c > 0.0 { look(a / c * fw, b / c * fh) } else { [0.0; 4] }
    });
    let curved: Look = Box::new(move |x, y| {
        let c = [x / fw * 2.0 - 1.0, y / fh * 2.0 - 1.0];
        let by = 1.0 + lens.curve as f64 * 0.25 * (c[0] * c[0] + c[1] * c[1]);
        tilted((c[0] * by + 1.0) / 2.0 * fw, (c[1] * by + 1.0) / 2.0 * fh)
    });
    let [far, tight, at] = lens.wave.map(|v| v as f64);
    let waved: Look = Box::new(move |x, y| curved(x - far * (y * tight + at).sin(), y));
    let torn: Look = Box::new(move |x, y| waved(x - lens.torn(y as f32) as f64, y));
    let block = lens.pixels as f64;
    let blocks: Look = Box::new(move |x, y| {
        if block <= 0.0 {
            return torn(x, y);
        }
        let (size, seen) = (block.max(2.0), (block / 2.0).min(1.0));
        let middle = |v: f64| ((v / size).floor() + 0.5) * size;
        let (plain, blocks) = (torn(x, y), torn(middle(x), middle(y)));
        std::array::from_fn(|k| plain[k] * (1.0 - seen) + blocks[k] * seen)
    });
    let split = lens.split as f64;
    let mut out = Vec::new();
    for i in 0..w * h {
        let (x, y) = ((i % w) as f64 + 0.5, (i / w) as f64 + 0.5);
        let [_, g, _, a] = blocks(x, y);
        out.push([blocks(x - split, y)[0], g, blocks(x + split, y)[2], a]);
    }
    if lens.glow > 0.0 {
        let light = blurred(&out, w, h, (fh * 0.012).max(4.0));
        for (px, light) in out.iter_mut().zip(light) {
            (0..3).for_each(|k| px[k] = (px[k] + light[k] * lens.glow as f64).min(1.0));
        }
    }
    let beat = (lens.time * 24.0).floor() as u32;
    for (i, px) in out.iter_mut().enumerate() {
        let (x, y) = ((i % w) as u32, (i / w) as u32);
        let [r, g, b, a] = *px;
        let [r, g, b] = turned([r, g, b], lens.hue as f64);
        let grey = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let dark = if (y / 2) % 2 == 1 { 1.0 - lens.lines as f64 } else { 1.0 };
        let grain = (chance(x + 1013 * beat, y + 1619 * beat) as f64 - 0.5) * (lens.noise as f64) * a;
        let finish = |v: f64| {
            let v = (v + (grey - v) * lens.gray as f64).clamp(0.0, 1.0);
            (v * dark + grain).clamp(0.0, 1.0) * lens.alpha as f64
        };
        *px = [finish(r), finish(g), finish(b), a * lens.alpha as f64];
    }
    out
}

/// `hue-rotate` as the filter effects of CSS define it.
fn turned([r, g, b]: [f64; 3], angle: f64) -> [f64; 3] {
    let (s, c) = angle.sin_cos();
    [
        (0.213 + c * 0.787 - s * 0.213) * r + (0.715 - c * 0.715 - s * 0.715) * g + (0.072 - c * 0.072 + s * 0.928) * b,
        (0.213 - c * 0.213 + s * 0.143) * r + (0.715 + c * 0.285 + s * 0.140) * g + (0.072 - c * 0.072 - s * 0.283) * b,
        (0.213 - c * 0.213 - s * 0.787) * r + (0.715 - c * 0.715 + s * 0.715) * g + (0.072 + c * 0.928 + s * 0.072) * b,
    ]
}

pub fn blurred(from: &[Colour], w: usize, h: usize, sigma: f64) -> Vec<Colour> {
    let reach = (sigma * 4.0) as i64;
    let weights: Vec<f64> = (-reach..=reach).map(|i| (-0.5 * (i as f64 / sigma).powi(2)).exp()).collect();
    let sum: f64 = weights.iter().sum();
    let pass = |from: &[Colour], dx: i64, dy: i64| -> Vec<Colour> {
        let mut out = vec![[0.0; 4]; w * h];
        for (n, px) in out.iter_mut().enumerate() {
            let (x, y) = ((n % w) as i64, (n / w) as i64);
            for (i, weight) in (-reach..=reach).zip(&weights) {
                let (x, y) = (x + i * dx, y + i * dy);
                if (0..w as i64).contains(&x) && (0..h as i64).contains(&y) {
                    let c = from[y as usize * w + x as usize];
                    (0..4).for_each(|k| px[k] += c[k] * weight / sum);
                }
            }
        }
        out
    };
    pass(&pass(from, 1, 0), 0, 1)
}
