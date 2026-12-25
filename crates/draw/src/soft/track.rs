//! Which pixels a quad covers and which place on it each of them shows.

use crate::Quad;

/// One straight edge, always walked downwards so that neighbours calculate the same places.
#[derive(Clone, Copy, Default)]
struct Edge {
    top: f32,
    bottom: f32,
    x: f32,
    slope: f32,
}

impl Edge {
    fn new(a: [f32; 3], b: [f32; 3]) -> Edge {
        let (a, b) = if (a[1], a[0]) <= (b[1], b[0]) { (a, b) } else { (b, a) };
        Edge { top: a[1], bottom: b[1], x: a[0], slope: (b[0] - a[0]) / (b[1] - a[1]) }
    }
}

/// The first pixel whose centre is at or behind this place.
#[inline(always)]
pub(super) fn first(place: f32) -> i32 {
    let place = place - 0.5;
    let whole = place as i32;
    // Rounded up; `f32::ceil` is a call where the processor may be an old one.
    whole.saturating_add(((whole as f32) < place) as i32)
}

/// A quad or half of one. Pixels count when their centre is inside or on the left or upper edge:
/// quads that share an edge leave no holes and paint nothing twice.
pub(super) struct Area {
    edges: [Edge; 4],
    count: usize,
    /// The outermost ones: from and to.
    pub columns: [i32; 2],
    pub rows: [i32; 2],
}

impl Area {
    fn new(corners: &[[f32; 3]]) -> Area {
        let mut area = Area { edges: Default::default(), count: corners.len(), columns: [0; 2], rows: [0; 2] };
        let ([mut left, mut top], [mut right, mut bottom]) = ([f32::MAX; 2], [f32::MIN; 2]);
        for (i, &a) in corners.iter().enumerate() {
            area.edges[i] = Edge::new(a, corners[(i + 1) % corners.len()]);
            (left, right) = (left.min(a[0]), right.max(a[0]));
            (top, bottom) = (top.min(a[1]), bottom.max(a[1]));
        }
        (area.columns, area.rows) = ([first(left), first(right)], [first(top), first(bottom)]);
        area
    }

    /// The pixels of a row: from and to.
    #[inline(always)]
    pub fn row(&self, y: i32) -> [i32; 2] {
        let y = y as f32 + 0.5;
        let (mut left, mut right) = (f32::MAX, f32::MIN);
        for e in &self.edges[..self.count] {
            if e.top <= y && y < e.bottom {
                let x = e.x + (y - e.top) * e.slope;
                (left, right) = (left.min(x), right.max(x));
            }
        }
        [first(left), first(right)]
    }
}

/// A number that changes evenly over the picture: at the centre of the first pixel, per pixel to
/// the right, per pixel down.
#[derive(Clone, Copy, Debug)]
struct Even([f32; 3]);

impl Even {
    fn through(at: [[f32; 3]; 3], v: [f32; 3]) -> Even {
        let ([ax, ay, _], [bx, by, _], [cx, cy, _]) = (at[0], at[1], at[2]);
        let det = (bx - ax) * (cy - ay) - (cx - ax) * (by - ay);
        let right = ((v[1] - v[0]) * (cy - ay) - (v[2] - v[0]) * (by - ay)) / det;
        let down = ((v[2] - v[0]) * (bx - ax) - (v[1] - v[0]) * (cx - ax)) / det;
        Even([v[0] + (0.5 - ax) * right + (0.5 - ay) * down, right, down])
    }

    #[inline(always)]
    fn at(&self, x: i32, y: i32) -> f32 {
        self.0[0] + self.0[1] * x as f32 + self.0[2] * y as f32
    }
}

/// `u` and `v` for every pixel. With perspective both are divided by `w`, and so is 1.
#[derive(Clone, Copy, Debug)]
pub(super) struct Map {
    u: Even,
    v: Even,
    w: Even,
    /// No perspective: `w` is 1 everywhere.
    pub flat: bool,
}

impl Map {
    fn through(at: [[f32; 3]; 3], uv: [[f32; 2]; 3]) -> Map {
        if at[0][2] == at[1][2] && at[0][2] == at[2][2] {
            let (u, v) = (Even::through(at, uv.map(|c| c[0])), Even::through(at, uv.map(|c| c[1])));
            return Map { u, v, w: Even([1.0, 0.0, 0.0]), flat: true };
        }
        let over = |i: usize, v: f32| v / at[i][2];
        let all = |f: &dyn Fn(usize) -> f32| Even::through(at, [over(0, f(0)), over(1, f(1)), over(2, f(2))]);
        Map { u: all(&|i| uv[i][0]), v: all(&|i| uv[i][1]), w: all(&|_| 1.0), flat: false }
    }

    /// Whether the map of one half of the quad is right for this corner as well.
    fn fits(&self, [x, y, w]: [f32; 3], uv: [f32; 2]) -> bool {
        let at = |e: &Even| e.0[0] + e.0[1] * (x - 0.5) + e.0[2] * (y - 0.5);
        let one = at(&self.w);
        let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
        let depth = if self.flat { 1.0 } else { 1.0 / w };
        (one / depth - 1.0).abs() < 1e-4 && near(at(&self.u) / one, uv[0]) && near(at(&self.v) / one, uv[1])
    }

    #[inline(always)]
    pub fn line(&self, x: i32, y: i32) -> Line {
        Line {
            now: [self.u.at(x, y), self.v.at(x, y), self.w.at(x, y)],
            right: [self.u.0[1], self.v.0[1], self.w.0[1]],
            down: [self.u.0[2], self.v.0[2], self.w.0[2]],
            flat: self.flat,
        }
    }
}

/// One row of a [`Map`].
#[derive(Clone, Copy, Debug)]
pub(super) struct Line {
    now: [f32; 3],
    right: [f32; 3],
    down: [f32; 3],
    pub flat: bool,
}

impl Line {
    /// `u` and `v` at the pixel `i` of the row.
    #[inline(always)]
    pub fn at(&self, i: usize) -> [f32; 2] {
        let i = i as f32;
        let (u, v) = (self.now[0] + self.right[0] * i, self.now[1] + self.right[1] * i);
        if self.flat {
            return [u, v];
        }
        let w = 1.0 / (self.now[2] + self.right[2] * i);
        [u * w, v * w]
    }

    /// How `u` and `v` change from pixel to pixel, to the right and down.
    #[inline(always)]
    pub fn slope(&self, i: usize) -> [[f32; 2]; 2] {
        if self.flat {
            return [[self.right[0], self.right[1]], [self.down[0], self.down[1]]];
        }
        let [u, v] = self.at(i);
        let w = 1.0 / (self.now[2] + self.right[2] * i as f32);
        let by = |d: [f32; 3]| [(d[0] - u * d[2]) * w, (d[1] - v * d[2]) * w];
        [by(self.right), by(self.down)]
    }
}

/// How a quad lies in the picture.
pub(super) enum Track {
    /// Unturned: columns, rows.
    Upright([i32; 2], [i32; 2], Map),
    Turned(Area, Map),
    /// Its corners fit no single plane: two triangles, as graphics cards draw it.
    Bent([(Area, Map); 2]),
}

impl Track {
    /// Nothing when there is nothing to see of it.
    pub fn of(q: &Quad) -> Option<Track> {
        let [a, b, c, d] = q.at;
        if !q.at.iter().flatten().all(|v| v.is_finite()) || q.at.iter().any(|c| c[2] <= 0.0) {
            return None;
        }
        let level = a[2] == b[2] && a[2] == c[2] && a[2] == d[2];
        if level && a[1] == b[1] && c[1] == d[1] && a[0] == c[0] && b[0] == d[0] {
            let (wide, high) = (b[0] - a[0], c[1] - a[1]);
            if wide == 0.0 || high == 0.0 {
                return None;
            }
            let u = Even([(0.5 - a[0]) / wide, 1.0 / wide, 0.0]);
            let v = Even([(0.5 - a[1]) / high, 0.0, 1.0 / high]);
            let span = |a: f32, b: f32| [first(a.min(b)), first(a.max(b))];
            let map = Map { u, v, w: Even([1.0, 0.0, 0.0]), flat: true };
            return Some(Track::Upright(span(a[0], b[0]), span(a[1], c[1]), map));
        }
        let half = |at: [[f32; 3]; 3], uv: [[f32; 2]; 3]| (Area::new(&at), Map::through(at, uv));
        let (area, map) = half([a, b, c], [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]);
        if map.fits(d, [1.0, 1.0]) {
            return Some(Track::Turned(Area::new(&[a, b, d, c]), map));
        }
        Some(Track::Bent([(area, map), half([b, d, c], [[1.0, 0.0], [1.0, 1.0], [0.0, 1.0]])]))
    }
}
