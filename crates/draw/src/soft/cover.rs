//! How much of a pixel a shape covers.

use super::blend::{Ink, Px};
use super::form::{Form, Spot};
use super::four::Reals;
use super::track::Line;
use crate::{Kind, Quad};

/// `255 / (1 + exp(z))` for `z` from -8 to 8: outside of that nothing is left to see of it.
pub(super) struct Bell(Box<[u8; COUNT]>);

const COUNT: usize = 4096;
const FINE: f32 = 256.0;
const WIDE: f32 = 8.0;

impl Bell {
    pub fn new() -> Bell {
        let at = |i: usize| 255.0 / (1.0 + ((i as f32 + 0.5) / FINE - WIDE).exp());
        Bell(Box::new(std::array::from_fn(|i| (at(i) + 0.5) as u8)))
    }

    #[inline(always)]
    fn at(&self, z: f32) -> u8 {
        self.0[(((z + WIDE) * FINE) as i32).clamp(0, COUNT as i32 - 1) as usize]
    }

    #[inline(always)]
    fn four(&self, z: Reals) -> [u8; 4] {
        let at = z.plus(Reals::all(WIDE)).times(Reals::all(FINE));
        let [a, b, c, d] = at.most(Reals::all(0.0)).least(Reals::all((COUNT - 1) as f32)).whole();
        // Written out, as everything in here that runs for every pixel: a loop over an array stays a
        // loop when the compiler is told to keep the program small.
        let look = |i: u16| self.0[i as usize % COUNT];
        [look(a), look(b), look(c), look(d)]
    }
}

/// What a kind of quad makes of the distance to the edge.
#[derive(Clone, Copy)]
pub(super) enum Rim<'a> {
    Fill,
    Ring(f32),
    /// 1.7 divided by the sigma.
    Blur(f32, &'a Bell),
}

/// Shorter stretches of the same cover are not worth the effort.
const BLOCK: usize = 16;

/// From here on a blur is as good as finished, measured like [`Bell`].
const DONE: f32 = 6.5;

impl<'a> Rim<'a> {
    pub fn of(q: &Quad, bell: &'a Bell) -> Rim<'a> {
        match q.kind {
            Kind::Ring => Rim::Ring(q.line),
            Kind::Blur | Kind::Halo | Kind::Inset => Rim::Blur(1.7 / q.line.max(0.001), bell),
            _ => Rim::Fill,
        }
    }

    /// The cover at the distance `d`. `per_pixel` is one divided by the size of a pixel across the
    /// edge.
    #[inline(always)]
    fn cover(self, d: f32, per_pixel: f32) -> u8 {
        let byte = |v: f32| (v * 255.0 + 0.5) as i32 as u8;
        let inside = |d: f32| (0.5 - d * per_pixel).clamp(0.0, 1.0);
        match self {
            Rim::Fill => byte(inside(d)),
            Rim::Ring(line) => byte(inside(d) - inside(d + line)),
            Rim::Blur(by, bell) => bell.at(d * by),
        }
    }

    /// [`Rim::cover`] for four pixels.
    #[inline(always)]
    fn four(self, d: Reals, per_pixel: f32) -> [u8; 4] {
        let half = Reals::all(0.5);
        let inside = |d: Reals| half.minus(d.times(Reals::all(per_pixel))).most(Reals::all(0.0)).least(Reals::all(1.0));
        let cover = match self {
            Rim::Fill => inside(d),
            Rim::Ring(line) => inside(d).minus(inside(d.plus(Reals::all(line)))),
            Rim::Blur(by, bell) => return bell.four(d.times(Reals::all(by))),
        };
        let [a, b, c, d] = cover.times(Reals::all(255.0)).plus(half).most(half).whole();
        [a as u8, b as u8, c as u8, d as u8]
    }

    /// By how much `d` may change without changing the cover. `most` is the size of a pixel across
    /// any edge nearby.
    #[inline(always)]
    fn rest(self, d: f32, most: f32) -> f32 {
        match self {
            Rim::Fill => d.abs() - most * 0.5,
            Rim::Ring(line) => d.abs().min((d + line).abs()) - most * 0.5,
            Rim::Blur(by, _) => d.abs() - DONE / by,
        }
    }
}

/// The box a shadow belongs to ([`Quad::cut`]).
pub(super) struct Cut {
    form: Form,
    /// Which part of the plane the quad shows, seen from the middle of the box.
    on: [f32; 4],
    /// Whether the shadow falls into the box instead of around it.
    into: bool,
    path: Option<Path>,
}

impl Cut {
    pub fn of(q: &Quad) -> Option<Cut> {
        let into = match q.kind {
            Kind::Halo => false,
            Kind::Inset => true,
            _ => return None,
        };
        let [x, y, less, bend] = q.cut;
        let [l, t, r, b] = q.on;
        let form = Form::of(&Quad { half: q.half.map(|h| h - less), bend, ..*q });
        Some(Cut { form, on: [l - x, t - y, r - x, b - y], into, path: None })
    }

    /// Goes on to another row.
    #[inline(always)]
    pub fn follow(&mut self, line: Line, count: usize) {
        match self.path.as_mut().filter(|_| line.flat) {
            Some(path) => path.follow(line),
            None => self.path = Some(Path::new(line, self.on, count)),
        }
    }
}

/// A row of a quad on the plane of the shape.
pub(super) struct Path {
    line: Line,
    from: Spot,
    size: Spot,
    /// Without perspective: the place of the first pixel and the way to the next one.
    start: Spot,
    step: Spot,
    /// The size of a pixel, if it is the same in every direction and at every place.
    same: Option<f32>,
    /// The size of a pixel in the worst direction.
    most: f32,
    /// One divided by the longest way from one pixel to the next.
    pace: f32,
    /// The rows of the quad are rows of the picture: long stretches of the same distance to the
    /// edge are known in advance.
    upright: bool,
}

impl Path {
    pub fn upright(self, upright: bool) -> Path {
        Path { upright, ..self }
    }

    pub fn new(line: Line, on: [f32; 4], count: usize) -> Path {
        let size = [on[2] - on[0], on[3] - on[1]];
        let none = [0.0; 2];
        let mut path = Path {
            line,
            from: [on[0], on[1]],
            size,
            start: none,
            step: none,
            same: None,
            most: 0.0,
            pace: 0.0,
            upright: false,
        };
        let mut fast = 0f32;
        let ends: &[usize] = if line.flat { &[0] } else { &[0, count - 1] };
        for &i in ends {
            let [a, b] = path.slope(i);
            let (aa, bb, ab) = (dot(a, a), dot(b, b), dot(a, b));
            path.most = path.most.max((aa + bb).sqrt());
            if line.flat && (aa - bb).abs() < 1e-4 * aa && ab.abs() < 1e-4 * aa {
                path.most = aa.sqrt();
                path.same = Some(path.most);
            }
            path.step = a;
            fast = fast.max(aa.sqrt());
        }
        path.pace = 1.0 / fast.max(1e-6);
        path.follow(line);
        path
    }

    /// Another row of the same quad; only without perspective.
    #[inline(always)]
    pub fn follow(&mut self, line: Line) {
        self.line = line;
        self.start = self.place(0);
    }

    #[inline(always)]
    fn place(&self, i: usize) -> Spot {
        let [u, v] = self.line.at(i);
        [self.from[0] + u * self.size[0], self.from[1] + v * self.size[1]]
    }

    #[inline(always)]
    fn at(&self, i: usize) -> Spot {
        if self.line.flat {
            let i = i as f32;
            [self.start[0] + self.step[0] * i, self.start[1] + self.step[1] * i]
        } else {
            self.place(i)
        }
    }

    fn slope(&self, i: usize) -> [Spot; 2] {
        let [a, b] = self.line.slope(i);
        [[a[0] * self.size[0], a[1] * self.size[1]], [b[0] * self.size[0], b[1] * self.size[1]]]
    }

    /// The distance to the edge and one divided by the size of a pixel in its direction.
    #[inline(always)]
    fn gap(&self, form: &Form, same: Option<f32>, i: usize) -> (f32, f32) {
        if let Some(same) = same {
            return (form.gap(self.at(i)).0, 1.0 / same);
        }
        let (d, out) = form.gap(self.at(i));
        // How fast the distance changes on the screen.
        let [a, b] = self.slope(i);
        (d, 1.0 / length([dot(a, out), dot(b, out)]).max(1e-6))
    }

    /// The cover of a pixel and by how much the distance may change without changing it.
    #[inline(always)]
    fn cover(&self, form: &Form, rim: Rim, same: Option<f32>, i: usize) -> (u8, f32) {
        let (d, per_pixel) = self.gap(form, same, i);
        (rim.cover(d, per_pixel), rim.rest(d, self.most))
    }

    /// The covers of a few pixels, whatever they are.
    #[inline(always)]
    fn covers(&self, form: &Form, rim: Rim, same: Option<f32>, i: usize, out: &mut [u8]) {
        let Some(same) = same.filter(|_| self.line.flat) else {
            for (i, out) in (i..).zip(out) {
                let (d, per_pixel) = self.gap(form, same, i);
                *out = rim.cover(d, per_pixel);
            }
            return;
        };
        let per_pixel = 1.0 / same;
        let (mut x, mut y) = (self.steps(0, i), self.steps(1, i));
        let step = [Reals::all(self.step[0] * 4.0), Reals::all(self.step[1] * 4.0)];
        let (fours, last) = out.as_chunks_mut::<4>();
        for four in fours {
            *four = rim.four(form.distances(x, y), per_pixel);
            (x, y) = (x.plus(step[0]), y.plus(step[1]));
        }
        let four = rim.four(form.distances(x, y), per_pixel);
        last.iter_mut().zip(four).for_each(|(out, cover)| *out = cover);
    }

    /// `x` or `y` of the pixel `i` and the three after it.
    #[inline(always)]
    fn steps(&self, k: usize, i: usize) -> Reals {
        let (start, step) = (self.start[k] + self.step[k] * i as f32, self.step[k]);
        Reals::all(start).plus(Reals::of([0.0, step, step * 2.0, step * 3.0]))
    }

    /// For how many pixels in both directions nothing changes, given the second result of
    /// [`Path::cover`].
    #[inline(always)]
    fn run(&self, rest: f32) -> usize {
        1 + (rest * self.pace).max(0.0) as i32 as usize
    }

    /// Paints a row: pixel by pixel along the edges, in stretches where nothing changes.
    #[inline(always)]
    pub fn paint(&self, form: &Form, rim: Rim, ink: &impl Ink, row: &mut [Px], covers: &mut [u8]) {
        let evens = if self.upright { self.evens(form) } else { [[0, 0]; 2] };
        if matches!(rim, Rim::Fill) && form.convex() {
            return self.fill(form, evens[0], ink, row, covers);
        }
        let count = row.len();
        // Pixels from here to `i` have their cover written down and are not painted yet.
        let mut waiting = 0;
        // The size of a pixel does not matter for a blur, and mostly it is the same everywhere.
        let same = if matches!(rim, Rim::Blur(..)) { Some(1.0) } else { self.same };
        let mut i = 0;
        while i < count {
            let (cover, rest) = self.cover(form, rim, same, i);
            let mut run = self.run(rest);
            for [from, to] in evens {
                if from <= i && i < to {
                    run = run.max(to - i);
                }
            }
            let run = run.min(count - i);
            if run < BLOCK {
                // Looking for the next stretch costs more than a pixel: only once in a while.
                let to = (i + BLOCK).min(count);
                self.covers(form, rim, same, i, &mut covers[i..to]);
                i = to;
            } else {
                ink.stain(waiting, i, row, covers);
                ink.run(row, i, run, cover);
                i += run;
                waiting = i;
            }
        }
        ink.stain(waiting, count, row, covers);
    }

    /// Paints a row of a shadow, cut with the edge of its box.
    #[inline(always)]
    pub fn shadow(&self, form: &Form, rim: Rim, cut: &Cut, ink: &impl Ink, row: &mut [Px], covers: &mut [u8]) {
        let Some(path) = &cut.path else { return };
        let evens = if self.upright { [self.evens(form), path.evens(&cut.form)] } else { [[[0, 0]; 2]; 2] };
        // The covers of the blur and of the box that leave nothing of the shadow.
        let nothing = if cut.into { [255, 0] } else { [0, 255] };
        let count = row.len();
        // As in `paint`.
        let (mut waiting, mut i) = (0, 0);
        while i < count {
            let (blur, rest) = self.cover(form, rim, Some(1.0), i);
            let (edge, room) = path.cover(&cut.form, Rim::Fill, path.same, i);
            let mut run = 0;
            for (there, one, evens) in
                [(blur == nothing[0], self.run(rest), evens[0]), (edge == nothing[1], path.run(room), evens[1])]
            {
                if there {
                    let even = evens.iter().find(|[from, to]| *from <= i && i < *to).map_or(0, |e| e[1] - i);
                    run = run.max(one).max(even);
                }
            }
            if run > 0 {
                ink.stain(waiting, i, row, covers);
                i = (i + run).min(count);
                waiting = i;
                continue;
            }
            let to = (i + BLOCK).min(count);
            let mut edges = [0; BLOCK];
            self.covers(form, rim, Some(1.0), i, &mut covers[i..to]);
            path.covers(&cut.form, Rim::Fill, path.same, i, &mut edges[..to - i]);
            for (cover, edge) in covers[i..to].iter_mut().zip(edges) {
                let (a, b) = if cut.into { (255 - *cover, edge) } else { (*cover, 255 - edge) };
                *cover = ((u32::from(a) * u32::from(b) + 127) / 255) as u8;
            }
            i = to;
        }
        ink.stain(waiting, count, row, covers);
    }

    /// A filled shape without dents: from both ends to the first full pixel, everything between
    /// them is full as well. Between the pixels `even` the distance does not change.
    #[inline(always)]
    fn fill(&self, form: &Form, even: [usize; 2], ink: &impl Ink, row: &mut [Px], covers: &mut [u8]) {
        let (mut left, mut right) = (0, row.len());
        while left < right {
            let (cover, rest) = self.cover(form, Rim::Fill, self.same, left);
            if cover == 255 {
                break;
            }
            let run = if even[0] <= left && left < even[1] { even[1] - left } else { self.run(rest) };
            let to = (left + run).min(right);
            covers[left..to].fill(cover);
            left = to;
        }
        while left < right {
            let (cover, rest) = self.cover(form, Rim::Fill, self.same, right - 1);
            if cover == 255 {
                break;
            }
            let from = right.saturating_sub(self.run(rest)).max(left);
            covers[from..right].fill(cover);
            right = from;
        }
        ink.stain(0, left, row, covers);
        ink.run(row, left, right - left, 255);
        ink.stain(right, row.len(), row, covers);
    }

    /// Pixels between which the distance does not change.
    fn evens(&self, form: &Form) -> [[usize; 2]; 2] {
        let ([x, y], step) = (self.start, self.step[0]);
        form.evens(y).map(|[from, to]| {
            if to <= from || step == 0.0 {
                return [0, 0];
            }
            let (a, b) = ((from - x) / step, (to - x) / step);
            [(a.min(b) + 1.0) as usize, (a.max(b) + 0.99) as usize]
        })
    }
}

#[inline(always)]
fn dot(a: Spot, b: Spot) -> f32 {
    a[0] * b[0] + a[1] * b[1]
}

#[inline(always)]
fn length(a: Spot) -> f32 {
    dot(a, a).sqrt()
}
