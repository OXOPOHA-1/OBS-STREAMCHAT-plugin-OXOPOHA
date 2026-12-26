//! What a [`Lens`] does to the finished picture.
//!
//! For every pixel of the result the steps that move things are walked backwards to the place it
//! shows, so the picture is filtered once, however many of them there are. Then come the steps that
//! only change colours. What the contract leaves open is settled like this, `c` being premultiplied:
//!
//! ```text
//! wave, torn   content moves right by the sum: read at x - (wave + torn), y at pixel centres
//! split        only red and blue move, green and alpha stay
//! glow         c.rgb += blurred(c).rgb * glow; the alpha stays, so it is light and hides nothing
//! hue          the matrix of the CSS filter hue-rotate, c.rgb cut to 0..1 after hue and gray
//! gray         c.rgb = mix(c.rgb, dot(c.rgb, [0.2126, 0.7152, 0.0722]), gray)
//! lines        c.rgb *= 1 - lines where floor(y / 2) is odd
//! noise        c.rgb += (chance(x + 1013 * beat, y + 1619 * beat) - 0.5) * noise * c.a,
//!              beat = floor(time * 24), x and y whole pixels
//! alpha        c *= alpha
//! ```
//!
//! Half a texel around the picture it fades to nothing: a tilted picture has smooth edges.

use super::blend::{Px, Wide};
use super::blur::Blur;
use super::four::Light;
use super::texels::{Grid, Texel};
use crate::{Lens, chance};

/// Memory that is kept from picture to picture.
#[derive(Default)]
pub(super) struct Work {
    /// A row before its colours are split.
    long: Vec<Px>,
    glow: Blur,
}

impl Work {
    pub fn apply(&mut self, lens: &Lens, size: [u32; 2], from: &[Px], to: &mut [Px]) {
        let [w, h] = size.map(|v| v as usize);
        if from.is_empty() || from.len() != to.len() {
            return;
        }
        let paths = Paths::new(lens, Grid { w, h, cells: from });
        // By how many pixels the colours are split, if it is a whole number and not out of reason.
        let whole = if lens.split.fract() == 0.0 && lens.split < 200.0 { lens.split.max(0.0) as usize } else { 0 };
        self.long.resize(w + 2 * whole, [0; 4]);
        let colours = Colours::new(lens);
        let glows = lens.glow > 0.0;
        for (y, row) in to.chunks_exact_mut(w).enumerate() {
            if whole > 0 {
                // All three colours are in the same row, only longer.
                paths.row(y, -lens.split, &mut self.long);
                let (middle, right) = (&self.long[whole..], &self.long[2 * whole..]);
                for (((px, left), middle), right) in row.iter_mut().zip(&self.long).zip(middle).zip(right) {
                    *px = [left[0], middle[1], right[2], middle[3]];
                }
            } else {
                paths.row(y, 0.0, row);
            }
            if whole == 0 && lens.split != 0.0 {
                for (k, aside) in [(0, -lens.split), (2, lens.split)] {
                    paths.row(y, aside, &mut self.long);
                    row.iter_mut().zip(&self.long).for_each(|(px, from)| px[k] = from[k]);
                }
            }
            if !glows {
                colours.row(y, row);
            }
        }
        if glows {
            self.glow.prepare(w, h, to, (h as f32 * 0.012).max(4.0));
            for (y, row) in to.chunks_exact_mut(w).enumerate() {
                self.glow.row(y, w, lens.glow, |x, light| {
                    let px = &mut row[x];
                    let [r, g, b, _] = Light::of(*px).plus(light, 1.0).px();
                    *px = [r, g, b, px[3]];
                });
                colours.row(y, row);
            }
        }
    }
}

/// Which place of the picture a pixel shows.
struct Paths<'a> {
    lens: &'a Lens,
    from: Grid<'a, Px>,
    /// The tilt, from pixels to pixels.
    tilt: [[f32; 3]; 3],
    /// Lines stay lines and are only moved sideways.
    level: bool,
    /// Nothing is turned towards or away from the viewer.
    flat: bool,
    /// One divided by half the size.
    per_half: [f32; 2],
}

impl<'a> Paths<'a> {
    fn new(lens: &'a Lens, from: Grid<'a, Px>) -> Paths<'a> {
        let size = [from.w as f32, from.h as f32, 1.0];
        let mut tilt = lens.tilt.0;
        for (r, row) in tilt.iter_mut().enumerate() {
            for (c, v) in row.iter_mut().enumerate() {
                *v *= size[r] / size[c];
            }
        }
        let level = lens.tilt.as_shift() == Some([0.0; 2]) && lens.curve == 0.0;
        let per_half = [2.0 / size[0], 2.0 / size[1]];
        Paths { lens, from, tilt, level, flat: tilt[2] == [0.0, 0.0, 1.0], per_half }
    }

    /// How far the line `y` is moved to the right.
    fn moved(&self, y: f32) -> f32 {
        let [far, tight, at] = self.lens.wave;
        let wave = if far == 0.0 { 0.0 } else { far * (y * tight + at).sin() };
        wave + self.lens.torn(y)
    }

    /// Fills a row with what its pixels show, read `aside` pixels further to the right.
    fn row(&self, y: usize, aside: f32, out: &mut [Px]) {
        let line = y;
        let y = y as f32 + 0.5;
        if let Some((block, seen)) = self.lens.blocks() {
            if seen < 1.0 {
                self.plain(line, aside, out);
            }
            let share = (seen * 256.0) as u32;
            let y = ((y / block).floor() + 0.5) * block;
            let moved = self.moved(y);
            let mut last = (f32::MIN, [0; 4]);
            for (x, px) in out.iter_mut().enumerate() {
                let at = ((x as f32 + 0.5 + aside) / block).floor();
                if at != last.0 {
                    last = (at, self.single((at + 0.5) * block - moved, y));
                }
                *px = if share == 256 {
                    last.1
                } else {
                    std::array::from_fn(|k| {
                        ((u32::from(px[k]) * (256 - share) + u32::from(last.1[k]) * share + 128) >> 8) as u8
                    })
                };
            }
            return;
        }
        self.plain(line, aside, out);
    }

    /// The same without blocks.
    fn plain(&self, y: usize, aside: f32, out: &mut [Px]) {
        let y = y as f32 + 0.5;
        let x = 0.5 + aside - self.moved(y);
        if self.level {
            self.slide(x, y as usize, out);
        } else if self.lens.curve != 0.0 {
            for (i, px) in out.iter_mut().enumerate() {
                *px = self.single(x + i as f32, y);
            }
        } else {
            self.straight(x, y, out);
        }
    }

    /// What is seen at this place of the screen.
    #[inline(always)]
    fn single(&self, mut x: f32, mut y: f32) -> Px {
        if self.lens.curve != 0.0 {
            let half = [self.from.w as f32 * 0.5, self.from.h as f32 * 0.5];
            let c = [x * self.per_half[0] - 1.0, y * self.per_half[1] - 1.0];
            let by = 1.0 + self.lens.curve * 0.25 * (c[0] * c[0] + c[1] * c[1]);
            (x, y) = ((c[0] * by + 1.0) * half[0], (c[1] * by + 1.0) * half[1]);
        }
        let at = |k: usize| self.tilt[k][0] * x + self.tilt[k][1] * y + self.tilt[k][2];
        let (a, b, c) = (at(0), at(1), at(2));
        if self.flat {
            edged(&self.from, a, b)
        } else if c > 0.0 {
            edged(&self.from, a / c, b / c)
        } else {
            [0; 4]
        }
    }

    /// A row that is a straight line in the picture as well.
    fn straight(&self, x: f32, y: f32, out: &mut [Px]) {
        let start = self.tilt.map(|m| m[0] * x + m[1] * y + m[2]);
        let step = self.tilt.map(|m| m[0]);
        let at = |k: usize, i: f32| start[k] + step[k] * i;
        if self.flat {
            for (i, px) in out.iter_mut().enumerate() {
                *px = edged(&self.from, at(0, i as f32), at(1, i as f32));
            }
            return;
        }
        for (i, px) in out.iter_mut().enumerate() {
            let i = i as f32;
            let c = at(2, i);
            *px = if c > 0.0 {
                let c = 1.0 / c;
                edged(&self.from, at(0, i) * c, at(1, i) * c)
            } else {
                [0; 4]
            };
        }
    }

    /// The row `y` of the picture from the place `x` on.
    fn slide(&self, x: f32, y: usize, out: &mut [Px]) {
        let row = &self.from.cells[y * self.from.w..][..self.from.w];
        let at = ((x - 0.5) * 256.0).round() as i64;
        let (first, right) = (at >> 8, (at & 255) as u32);
        // Beginning with the pixel left of the picture, which is empty like everything outside.
        let get = |i: i64| usize::try_from(i).ok().and_then(|i| row.get(i)).copied().unwrap_or_default();
        let from = (-first).clamp(0, out.len() as i64) as usize;
        let to = (row.len() as i64 - 1 - first).clamp(from as i64, out.len() as i64) as usize;
        for i in (0..from).chain(to..out.len()) {
            let i_from = first + i as i64;
            out[i] = Px::between(get(i_from), get(i_from + 1), right);
        }
        if from < to {
            let inner = &row[(first + from as i64) as usize..];
            if right == 0 {
                out[from..to].copy_from_slice(&inner[..to - from]);
            } else {
                for (px, pair) in out[from..to].iter_mut().zip(inner.windows(2)) {
                    *px = if pair[0] == pair[1] { pair[0] } else { Px::between(pair[0], pair[1], right) };
                }
            }
        }
    }
}

/// Reads the picture at a place in pixels, with nothing around it.
#[inline(always)]
fn edged(from: &Grid<Px>, x: f32, y: f32) -> Px {
    let (x, y) = (x + 0.5, y + 0.5);
    if !(x > 0.0 && y > 0.0 && x < from.w as f32 + 1.0 && y < from.h as f32 + 1.0) {
        return [0; 4];
    }
    // One texel further than it is, so that nothing here is below 0.
    let (x, y) = ((x * 256.0 + 0.5) as i32 as usize, (y * 256.0 + 0.5) as i32 as usize);
    let (right, down) = ((x & 255) as u32, (y & 255) as u32);
    let (x, y) = (x >> 8, y >> 8);
    let [a, b, c, d] = if x >= 1 && y >= 1 && x < from.w && y < from.h {
        let two = &from.cells[(y - 1) * from.w + x - 1..][..from.w + 2];
        [two[0], two[1], two[from.w], two[from.w + 1]]
    } else {
        let get = |x: usize, y: usize| {
            if x >= 1 && y >= 1 && x <= from.w && y <= from.h { from.cells[(y - 1) * from.w + x - 1] } else { [0; 4] }
        };
        [get(x, y), get(x + 1, y), get(x, y + 1), get(x + 1, y + 1)]
    };
    // Even areas, empty ones above all, need no arithmetic.
    if a == b && c == d && a == c {
        return a;
    }
    Px::among(&[a, b], &[c, d], right, down)
}

/// The steps that leave everything in its place.
struct Colours {
    /// Hue and gray in 4096ths.
    turn: Option<[[i32; 3]; 3]>,
    /// What is left of the dark lines, of 255.
    dark: u32,
    noise: f32,
    beat: u32,
    alpha: u32,
}

fn byte(v: f32) -> u32 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32
}

/// The hue-rotate and grayscale filters of CSS, one after the other.
fn turned(hue: f32, gray: f32) -> [[i32; 3]; 3] {
    const LIGHT: [f32; 3] = [0.213, 0.715, 0.072];
    const SIN: [[f32; 3]; 3] = [[-0.213, -0.715, 0.928], [0.143, 0.140, -0.283], [-0.787, 0.715, 0.072]];
    const GRAY: [f32; 3] = [0.2126, 0.7152, 0.0722];
    let (s, c) = hue.sin_cos();
    let same = |r: usize, col: usize| if r == col { 1.0 } else { 0.0 };
    let hue = |r: usize, col: usize| LIGHT[col] + (same(r, col) - LIGHT[col]) * c + SIN[r][col] * s;
    let gray = gray.clamp(0.0, 1.0);
    std::array::from_fn(|r| {
        std::array::from_fn(|col| {
            let light: f32 = (0..3).map(|k| GRAY[k] * hue(k, col)).sum();
            ((hue(r, col) * (1.0 - gray) + light * gray) * 4096.0).round() as i32
        })
    })
}

impl Colours {
    fn new(lens: &Lens) -> Colours {
        Colours {
            turn: (lens.hue != 0.0 || lens.gray > 0.0).then(|| turned(lens.hue, lens.gray)),
            dark: byte(1.0 - lens.lines),
            noise: lens.noise,
            beat: (lens.time * 24.0).floor() as u32,
            alpha: byte(lens.alpha),
        }
    }

    fn row(&self, y: usize, row: &mut [Px]) {
        if let Some(turn) = &self.turn {
            for px in row.iter_mut().filter(|px| **px != [0; 4]) {
                let c = [px[0] as i32, px[1] as i32, px[2] as i32];
                for (v, m) in px.iter_mut().zip(turn) {
                    *v = ((m[0] * c[0] + m[1] * c[1] + m[2] * c[2] + 2048) >> 12).clamp(0, 255) as u8;
                }
            }
        }
        if self.dark != 255 && (y / 2) % 2 == 1 {
            for px in &mut *row {
                *px = Wide::of(*px).scaled(self.dark).with_alpha(px[3] as u32).px();
            }
        }
        if self.noise > 0.0 {
            let y = (y as u32).wrapping_add(self.beat.wrapping_mul(1619));
            let shift = self.beat.wrapping_mul(1013);
            for (x, px) in row.iter_mut().enumerate().filter(|(_, px)| px[3] != 0) {
                let grain = (chance((x as u32).wrapping_add(shift), y) - 0.5) * self.noise * px[3] as f32;
                for v in &mut px[..3] {
                    *v = (*v as f32 + grain + 0.5) as u8;
                }
            }
        }
        if self.alpha != 255 {
            for px in row {
                *px = Wide::of(*px).scaled(self.alpha).px();
            }
        }
    }
}
