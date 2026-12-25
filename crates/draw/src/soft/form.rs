//! The shapes: how far a place is from the edge, and in which direction the edge lies.

use super::four::Reals;
use crate::{Quad, Shape};

/// A place or a direction on the plane of the shape.
pub(super) type Spot = [f32; 2];

/// Distance to the edge, negative inside, and the direction in which it grows fastest.
pub(super) type Gap = (f32, Spot);

/// Two stretches of a row, from and to; empty when `to` is not larger.
pub(super) type Evens = [[f32; 2]; 2];

const NOWHERE: [f32; 2] = [0.0, -1.0];

pub(super) enum Form {
    Round(Round),
    Poly(Poly),
    Bubble(Round, Poly),
}

impl Form {
    pub fn of(q: &Quad) -> Form {
        let half = q.half.map(|v| v.max(0.0));
        let [w, h] = half;
        let bend = q.bend.max(0.0);
        match q.shape {
            Shape::Round => Form::Round(Round::new(half, bend)),
            Shape::Cut => {
                let c = bend.min(w).min(h);
                let quarter = [[w - c, -h], [w, c - h], [w, h - c], [w - c, h]];
                let across = |i: usize| quarter[i].map(|v| -v);
                let [a, b, c, d] = quarter;
                Form::Poly(Poly::new(&[a, b, c, d, across(0), across(1), across(2), across(3)]))
            }
            Shape::Slant => {
                let lean = (q.bend * 0.5).clamp(-w, w);
                let side = w - lean.abs();
                Form::Poly(Poly::new(&[[lean - side, -h], [lean + side, -h], [side - lean, h], [-side - lean, h]]))
            }
            Shape::Hexagon => {
                let k = h * 0.5;
                Form::Poly(Poly::new(&[[0.0, -h], [w, -k], [w, k], [0.0, h], [-w, k], [-w, -k]]).rounded(bend))
            }
            Shape::Bubble => {
                let body = Round::new(half, bend);
                let [tx, ty, bx, by] = q.uv;
                match pointer([tx, ty], [bx, by], w.min(h)) {
                    Some(pointer) => Form::Bubble(body, pointer),
                    None => Form::Round(body),
                }
            }
        }
    }

    #[inline(always)]
    pub fn gap(&self, p: Spot) -> Gap {
        match self {
            Form::Round(r) => r.gap(p),
            Form::Poly(poly) => poly.gap(p),
            Form::Bubble(r, poly) => {
                let gap = r.gap(p);
                // Most places are closer to the body than to anything of the pointer.
                if poly.at_least(p) >= gap.0 {
                    return gap;
                }
                let other = poly.gap(p);
                if other.0 < gap.0 { other } else { gap }
            }
        }
    }

    /// Whether a line that enters and leaves it never does so twice.
    pub fn convex(&self) -> bool {
        !matches!(self, Form::Bubble(..))
    }

    /// Only the distance, for four places at once.
    #[inline(always)]
    pub fn distances(&self, x: Reals, y: Reals) -> Reals {
        match self {
            Form::Round(r) => r.distances(x, y),
            Form::Poly(poly) => poly.distances(x, y),
            Form::Bubble(r, poly) => r.distances(x, y).least(poly.distances(x, y)),
        }
    }

    /// Where the distance stays the same along the row `y`: most of every ordinary box.
    pub fn evens(&self, y: f32) -> Evens {
        match self {
            Form::Round(r) => [r.even(y), NOWHERE],
            Form::Poly(poly) => [poly.even(y), NOWHERE],
            Form::Bubble(r, poly) => {
                let [from, to] = r.even(y);
                let away = r.gap([0.0, y]).0.max(0.0);
                [[from, to.min(poly.around[0] - away)], [from.max(poly.around[2] + away), to]]
            }
        }
    }
}

/// The pointer of a bubble. It goes on into the body: two shapes that only touch would show a line
/// where they meet, and a ring would run across the opening.
fn pointer(tip: Spot, base: Spot, into: f32) -> Option<Poly> {
    let axis = [tip[0] - base[0], tip[1] - base[1]];
    let long = axis[0].hypot(axis[1]);
    if long.is_nan() || long < 0.01 {
        return None;
    }
    let along = [axis[0] / long, axis[1] / long];
    let side = [-along[1] * 0.55 * long, along[0] * 0.55 * long];
    let inner = [base[0] - along[0] * into, base[1] - along[1] * into];
    Some(Poly::new(&[
        tip,
        [base[0] + side[0], base[1] + side[1]],
        [inner[0] + side[0], inner[1] + side[1]],
        [inner[0] - side[0], inner[1] - side[1]],
        [base[0] - side[0], base[1] - side[1]],
    ]))
}

/// A rectangle with round corners.
pub(super) struct Round {
    /// Half the size of the rectangle between the centres of the corners.
    core: Spot,
    r: f32,
}

impl Round {
    fn new(half: Spot, bend: f32) -> Round {
        let r = bend.min(half[0]).min(half[1]);
        Round { core: [half[0] - r, half[1] - r], r }
    }

    #[inline(always)]
    fn gap(&self, [x, y]: Spot) -> Gap {
        let (qx, qy) = (x.abs() - self.core[0], y.abs() - self.core[1]);
        if qx > 0.0 && qy > 0.0 {
            let far = (qx * qx + qy * qy).sqrt();
            (far - self.r, [(qx / far).copysign(x), (qy / far).copysign(y)])
        } else if qx > qy {
            (qx - self.r, [1f32.copysign(x), 0.0])
        } else {
            (qy - self.r, [0.0, 1f32.copysign(y)])
        }
    }

    #[inline(always)]
    fn distances(&self, x: Reals, y: Reals) -> Reals {
        let none = Reals::all(0.0);
        let (x, y) = (x.size().minus(Reals::all(self.core[0])), y.size().minus(Reals::all(self.core[1])));
        let (right, down) = (x.most(none), y.most(none));
        let corner = right.times(right).plus(down.times(down)).root();
        corner.plus(x.most(y).least(none)).minus(Reals::all(self.r))
    }

    fn even(&self, y: f32) -> [f32; 2] {
        let to = self.core[0] + (y.abs() - self.core[1]).min(0.0);
        [-to, to]
    }
}

#[derive(Clone, Copy, Default)]
struct Side {
    from: Spot,
    /// Unit vectors: outwards and along the side.
    out: Spot,
    along: Spot,
    long: f32,
    /// How far out the line of this side is.
    far: f32,
}

/// Up to eight corners, all of them pointing outwards.
pub(super) struct Poly {
    sides: [Side; 8],
    count: usize,
    /// Everything within this distance belongs to it as well: round corners.
    r: f32,
    /// Left, top, right, bottom.
    around: [f32; 4],
}

fn dot(a: Spot, b: Spot) -> f32 {
    a[0] * b[0] + a[1] * b[1]
}

impl Poly {
    fn new(corners: &[Spot]) -> Poly {
        let n = corners.len();
        let next = |i: usize| corners[(i + 1) % n];
        let area: f32 = (0..n).map(|i| corners[i][0] * next(i)[1] - next(i)[0] * corners[i][1]).sum();
        let turn = if area < 0.0 { -1.0 } else { 1.0 };
        let mut poly =
            Poly { sides: Default::default(), count: 0, r: 0.0, around: [f32::MAX, f32::MAX, f32::MIN, f32::MIN] };
        for (i, &from) in corners.iter().enumerate() {
            let a = &mut poly.around;
            *a = [a[0].min(from[0]), a[1].min(from[1]), a[2].max(from[0]), a[3].max(from[1])];
            let way = [next(i)[0] - from[0], next(i)[1] - from[1]];
            let long = way[0].hypot(way[1]);
            // Two corners in one place, as when the cuts take up a whole side.
            if long < 1e-4 {
                continue;
            }
            let along = [way[0] / long, way[1] / long];
            let out = [along[1] * turn, -along[0] * turn];
            poly.sides[poly.count] = Side { from, out, along, long, far: dot(from, out) };
            poly.count += 1;
        }
        poly
    }

    fn sides(&self) -> &[Side] {
        &self.sides[..self.count]
    }

    /// Rounds the corners; the sides stay where they are.
    fn rounded(mut self, r: f32) -> Poly {
        let n = self.count;
        // By how much a side gets shorter at its beginning when everything moves in by one.
        let mut loss = [0.0; 8];
        for (i, loss) in loss.iter_mut().enumerate().take(n) {
            let (a, b) = (self.sides[(i + n - 1) % n].out, self.sides[i].out);
            *loss = (a[0] * b[1] - a[1] * b[0]).abs() / (1.0 + dot(a, b)).max(1e-6);
        }
        let most = (0..n).map(|i| self.sides[i].long / (loss[i] + loss[(i + 1) % n])).fold(f32::MAX, f32::min);
        let r = r.min(most);
        for (i, side) in self.sides[..n].iter_mut().enumerate() {
            for k in 0..2 {
                side.from[k] += side.along[k] * loss[i] * r - side.out[k] * r;
            }
            side.long = (side.long - r * (loss[i] + loss[(i + 1) % n])).max(0.0);
            side.far -= r;
        }
        self.r = r;
        self
    }

    /// Never more than the real distance.
    #[inline(always)]
    fn at_least(&self, [x, y]: Spot) -> f32 {
        let [l, t, r, b] = self.around;
        let out = (l - x).max(x - r).max(t - y).max(y - b);
        if out > 0.0 { out } else { f32::MIN }
    }

    #[inline(always)]
    fn gap(&self, p: Spot) -> Gap {
        let mut inside = (f32::MIN, [0.0, 1.0]);
        for side in self.sides() {
            let v = dot(p, side.out) - side.far;
            if v > inside.0 {
                inside = (v, side.out);
            }
        }
        if inside.0 <= 0.0 {
            return (inside.0 - self.r, inside.1);
        }
        let mut near = (f32::MAX, [0.0; 2]);
        for side in self.sides() {
            // The closest side is one of those that face the place.
            if dot(p, side.out) - side.far <= 0.0 {
                continue;
            }
            let off = [p[0] - side.from[0], p[1] - side.from[1]];
            let t = dot(off, side.along).clamp(0.0, side.long);
            let way = [off[0] - side.along[0] * t, off[1] - side.along[1] * t];
            let square = dot(way, way);
            if square < near.0 {
                near = (square, way);
            }
        }
        let far = near.0.sqrt();
        if far < 1e-6 {
            return (-self.r, inside.1);
        }
        (far - self.r, [near.1[0] / far, near.1[1] / far])
    }

    #[inline(always)]
    fn distances(&self, x: Reals, y: Reals) -> Reals {
        let (mut inside, mut near) = (Reals::all(f32::MIN), Reals::all(f32::MAX));
        for side in self.sides() {
            let (ox, oy) = (Reals::all(side.out[0]), Reals::all(side.out[1]));
            let (ax, ay) = (Reals::all(side.along[0]), Reals::all(side.along[1]));
            let (dx, dy) = (x.minus(Reals::all(side.from[0])), y.minus(Reals::all(side.from[1])));
            let out = dx.times(ox).plus(dy.times(oy));
            inside = inside.most(out);
            // What is left to the end of the side in its direction, if the place is beyond it.
            let along = dx.times(ax).plus(dy.times(ay));
            let beyond = along.minus(along.most(Reals::all(0.0)).least(Reals::all(side.long)));
            near = near.least(out.times(out).plus(beyond.times(beyond)));
        }
        inside.choose(near.root(), inside).minus(Reals::all(self.r))
    }

    fn even(&self, y: f32) -> [f32; 2] {
        let level = |s: &Side| s.along[1].abs() < 1e-6;
        let Some(side) = self.sides().iter().find(|s| level(s) && s.out[1] * y >= 0.0) else { return NOWHERE };
        let deep = side.out[1] * y - side.far;
        if deep > 0.0 {
            let to = side.from[0] + side.along[0] * side.long;
            return [side.from[0].min(to), side.from[0].max(to)];
        }
        // Inside: as long as no other side is closer.
        let mut even = [f32::MIN, f32::MAX];
        for s in self.sides() {
            let rest = deep + s.far - s.out[1] * y;
            if s.out[0] > 1e-6 {
                even[1] = even[1].min(rest / s.out[0]);
            } else if s.out[0] < -1e-6 {
                even[0] = even[0].max(rest / s.out[0]);
            } else if rest < 0.0 {
                return NOWHERE;
            }
        }
        even
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every shape in an ordinary and in an awkward size.
    fn forms() -> Vec<Form> {
        let mut forms = Vec::new();
        for shape in [Shape::Round, Shape::Cut, Shape::Slant, Shape::Hexagon, Shape::Bubble] {
            for (half, bend) in [([30.0, 14.0], 6.0), ([30.0, 14.0], 0.0), ([8.0, 40.0], 100.0), ([20.0, 9.0], -12.0)] {
                forms.push(Form::of(&Quad { shape, half, bend, uv: [-14.0, 26.0, -8.0, 14.0], ..Quad::default() }));
            }
        }
        forms
    }

    #[test]
    fn the_direction_is_the_slope_of_the_distance() {
        for (i, form) in forms().iter().enumerate() {
            for n in 0..400 {
                let p = [(n % 20) as f32 * 4.3 - 41.3, (n / 20) as f32 * 4.9 - 46.7];
                let (d, out) = form.gap(p);
                let ahead = form.gap([p[0] + out[0] * 0.01, p[1] + out[1] * 0.01]).0;
                assert!((out[0].hypot(out[1]) - 1.0).abs() < 1e-3, "form {i} at {p:?}: {out:?}");
                // At a crease inside, where two sides are equally far, either of them will do.
                assert!((ahead - d - 0.01).abs() < 0.002 || d < -1.0, "form {i} at {p:?}: {d} {ahead}");
            }
        }
    }

    #[test]
    fn four_distances_are_like_single_ones() {
        for (i, form) in forms().iter().enumerate() {
            for n in 0..400 {
                let (x, y) = ((n % 20) as f32 * 4.3 - 41.3, (n / 20) as f32 * 4.9 - 46.7);
                let xs = [x, x + 1.0, x + 2.5, x - 7.0];
                let four = form.distances(Reals::of(xs), Reals::all(y));
                // Whole numbers come out: in hundredths, and all of them above 0.
                let four = four.plus(Reals::all(100.0)).times(Reals::all(100.0)).whole();
                for (x, d) in xs.into_iter().zip(four) {
                    let right = (form.gap([x, y]).0 + 100.0) * 100.0;
                    assert!((d as f32 - right).abs() < 1.5, "form {i} at {x} {y}: {d} instead of {right}");
                }
            }
        }
    }

    #[test]
    fn even_stretches_are_even() {
        for (i, form) in forms().iter().enumerate() {
            for y in (-50..50).map(|y| y as f32 + 0.3) {
                for [from, to] in form.evens(y) {
                    let steps = (0..=20).map(|s| from + (to - from) * s as f32 / 20.0);
                    let gaps: Vec<f32> = if to > from { steps.map(|x| form.gap([x, y]).0).collect() } else { vec![] };
                    assert!(gaps.iter().all(|d| (d - gaps[0]).abs() < 1e-3), "form {i}, row {y}: {gaps:?}");
                }
            }
        }
    }
}
