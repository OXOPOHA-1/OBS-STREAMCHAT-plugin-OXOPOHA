//! Textures and how they are read.

use super::blend::{Px, Wide};
use super::four;
use crate::{Format, Load, Tex};
use std::collections::HashMap;

/// Places in a texture are counted in 65536ths of a texel, 0 being the middle of the first one.
pub(super) const ONE: i32 = 1 << 16;

/// From texels, counted from the edge of the texture.
#[inline(always)]
pub(super) fn place(texels: f32) -> i32 {
    ((texels - 0.5) * ONE as f32) as i32
}

pub(super) trait Texel: Copy + Default {
    /// Between two neighbours, `at` of 256.
    fn between(a: Self, b: Self, at: u32) -> Self;

    /// Between four neighbours: two above, two below.
    fn among(above: &[Self; 2], below: &[Self; 2], right: u32, down: u32) -> Self;

    fn bytes(cells: &[Self]) -> &[u8];
    fn bytes_mut(cells: &mut [Self]) -> &mut [u8];
}

impl Texel for u8 {
    #[inline(always)]
    fn between(a: u8, b: u8, at: u32) -> u8 {
        ((a as u32 * (256 - at) + b as u32 * at + 128) >> 8) as u8
    }

    #[inline(always)]
    fn among([a, b]: &[u8; 2], [c, d]: &[u8; 2], right: u32, down: u32) -> u8 {
        let above = *a as u32 * (256 - right) + *b as u32 * right;
        let below = *c as u32 * (256 - right) + *d as u32 * right;
        ((above * (256 - down) + below * down + 0x8000) >> 16) as u8
    }

    fn bytes(cells: &[u8]) -> &[u8] {
        cells
    }

    fn bytes_mut(cells: &mut [u8]) -> &mut [u8] {
        cells
    }
}

impl Texel for Px {
    #[inline(always)]
    fn between(a: Px, b: Px, at: u32) -> Px {
        Wide::of(a).toward(Wide::of(b), at).px()
    }

    #[inline(always)]
    fn among(above: &[Px; 2], below: &[Px; 2], right: u32, down: u32) -> Px {
        four::among(above, below, right, down)
    }

    fn bytes(cells: &[Px]) -> &[u8] {
        cells.as_flattened()
    }

    fn bytes_mut(cells: &mut [Px]) -> &mut [u8] {
        cells.as_flattened_mut()
    }
}

/// The pixels of a texture or of a picture.
#[derive(Clone, Copy)]
pub(super) struct Grid<'a, T> {
    pub w: usize,
    pub h: usize,
    pub cells: &'a [T],
}

/// A place taken apart: the texel before it and how far it is to the next one, of 256.
#[inline(always)]
fn split(at: i32) -> (i32, u32) {
    let at = at.saturating_add(128) >> 8;
    (at >> 8, (at & 255) as u32)
}

impl<'a, T: Texel> Grid<'a, T> {
    fn row(&self, y: i32) -> &'a [T] {
        let y = y.clamp(0, self.h as i32 - 1) as usize;
        &self.cells[y * self.w..][..self.w]
    }

    /// Read with linear filtering; outside, the outermost texels go on.
    #[inline(always)]
    pub fn spot(&self, x: i32, y: i32) -> T {
        let ((y, down), (x, right)) = (split(y), split(x));
        let (w, h) = (self.w as i32, self.h as i32);
        if x >= 0 && y >= 0 && x + 1 < w && y + 1 < h {
            let four = &self.cells[y as usize * self.w + x as usize..][..self.w + 2];
            return T::among(&[four[0], four[1]], &[four[self.w], four[self.w + 1]], right, down);
        }
        let (x0, x1) = (x.clamp(0, w - 1) as usize, x.saturating_add(1).clamp(0, w - 1) as usize);
        let (a, b) = (self.row(y), self.row(y.saturating_add(1)));
        T::among(&[a[x0], a[x1]], &[b[x0], b[x1]], right, down)
    }

    /// The texels under `count` times `high` places from `x`, `y` on, if the places are one texel
    /// apart, unturned and all inside. `steps` lead to the right and down.
    #[inline(always)]
    pub fn block(&self, [x, y]: [i32; 2], steps: [[i32; 2]; 2], count: usize, high: usize) -> Option<Block<'a, T>> {
        let ((x, right), (y, down)) = (split(x), split(y));
        let [[across, a], [b, along]] = steps;
        // A step a little off (a scale of 1.0001) must not drift by a visible part of a texel.
        let drifts = |step: i32, count: usize| step.abs_diff(ONE) as u64 * count as u64 >= 256;
        if a != 0 || b != 0 || x < 0 || y < 0 || drifts(across, count) || drifts(along, high) {
            return None;
        }
        let (x, y) = (x as usize, y as usize);
        let (wide, more) = (count + (right != 0) as usize, (down != 0) as usize);
        let inside = x + wide <= self.w && y + high + more <= self.h;
        inside.then(|| Block {
            cells: &self.cells[y * self.w + x..],
            w: self.w,
            wide,
            below: more * self.w,
            right,
            down,
        })
    }

    /// Whether all four texels around a place are there, and a little more for rounding.
    fn within(&self, x: i32, y: i32) -> bool {
        let inside = |v: i32, size: usize| v >= 0 && (v >> 16) + 2 < size as i32;
        inside(x, self.w) && inside(y, self.h)
    }

    /// [`Grid::line`] for a row that begins and ends inside the texture.
    fn inner(&self, out: &mut [T], x: i32, y: i32, step: [i32; 2]) {
        // Half of the finest step a texel is divided into.
        let (mut x, mut y) = (x + 128, y + 128);
        for v in out {
            let at = (y >> 16) as usize * self.w + (x >> 16) as usize;
            let four = &self.cells[at..][..self.w + 2];
            let (right, down) = ((x >> 8) as u32 & 255, (y >> 8) as u32 & 255);
            *v = T::among(&[four[0], four[1]], &[four[self.w], four[self.w + 1]], right, down);
            (x, y) = (x.wrapping_add(step[0]), y.wrapping_add(step[1]));
        }
    }

    /// Fills `out` with the places from `x`, `y` on, `step` apart.
    pub fn line(&self, out: &mut [T], mut x: i32, mut y: i32, step: [i32; 2]) {
        if let Some(block) = self.block([x, y], [step, [0, ONE]], out.len(), 1) {
            return block.read(0, out);
        }
        let last = |v: i32, step: i32| v.wrapping_add(step.wrapping_mul(out.len() as i32 - 1));
        if self.within(x, y) && self.within(last(x, step[0]), last(y, step[1])) {
            return self.inner(out, x, y, step);
        }
        if step[1] != 0 {
            for v in out {
                *v = self.spot(x, y);
                (x, y) = (x.wrapping_add(step[0]), y.wrapping_add(step[1]));
            }
            return;
        }
        let (first, down) = split(y);
        let (a, b) = (self.row(first), self.row(first.saturating_add(1)));
        let last = self.w as i32 - 1;
        for v in out {
            let (at, right) = split(x);
            let (x0, x1) = (at.clamp(0, last) as usize, at.saturating_add(1).clamp(0, last) as usize);
            *v = T::among(&[a[x0], a[x1]], &[b[x0], b[x1]], right, down);
            x = x.wrapping_add(step[0]);
        }
    }
}

/// A part of a texture that is only moved, by a part of a texel at the most.
pub(super) struct Block<'a, T> {
    cells: &'a [T],
    w: usize,
    /// How many texels of a row are needed, and how far the row below is.
    wide: usize,
    below: usize,
    /// The parts of a texel, of 256.
    right: u32,
    down: u32,
}

impl<'a, T: Texel> Block<'a, T> {
    /// Whether its rows can be used as they are.
    pub fn plain(&self) -> bool {
        self.right == 0 && self.down == 0
    }

    #[inline(always)]
    pub fn row(&self, n: usize) -> &'a [T] {
        &self.cells[n * self.w..][..self.wide]
    }

    #[inline(always)]
    pub fn read(&self, n: usize, out: &mut [T]) {
        let above = self.row(n);
        if self.plain() {
            return out.copy_from_slice(above);
        }
        let below = &self.cells[n * self.w + self.below..][..self.wide];
        let next = self.wide - out.len();
        if size_of_val(out) >= 8 {
            let next = next * size_of::<T>();
            return eights(T::bytes_mut(out), T::bytes(above), T::bytes(below), next, self.right, self.down);
        }
        for (i, v) in out.iter_mut().enumerate() {
            *v = T::among(&[above[i], above[i + next]], &[below[i], below[i + next]], self.right, self.down);
        }
    }
}

/// A moved row in blocks of eight bytes, the last one overlapping the one before it. The neighbour
/// to the right is `next` bytes away.
#[inline(always)]
fn eights(out: &mut [u8], above: &[u8], below: &[u8], next: usize, right: u32, down: u32) {
    let last = out.len() - 8;
    let at = |row: &[u8], i: usize| -> [u8; 8] { row[i..].first_chunk().copied().unwrap_or_default() };
    let mut i = 0;
    loop {
        let left = [&at(above, i), &at(below, i)];
        let v = four::eight(left, [&at(above, i + next), &at(below, i + next)], right, down);
        out[i..i + 8].copy_from_slice(&v);
        if i == last {
            return;
        }
        i = (i + 8).min(last);
    }
}

enum Cells {
    Mask(Vec<u8>),
    Image(Vec<Px>),
}

struct Sheet {
    w: usize,
    h: usize,
    cells: Cells,
}

/// The textures that are loaded.
#[derive(Default)]
pub(super) struct Shelf {
    sheets: HashMap<Tex, Sheet>,
}

/// Copies a rectangle into a texture, as far as both have it.
fn put<T: Copy>(into: &mut [T], w: usize, h: usize, at: [u32; 2], size: [u32; 2], from: &[T]) {
    let ([x, y], [sw, sh]) = (at.map(|v| v as usize), size.map(|v| v as usize));
    if x >= w || y >= h || sw == 0 {
        return;
    }
    let count = sw.min(w - x);
    for (row, cells) in from.chunks_exact(sw).take(sh.min(h - y)).enumerate() {
        into[(y + row) * w + x..][..count].copy_from_slice(&cells[..count]);
    }
}

impl Shelf {
    pub fn load(&mut self, load: &Load) {
        match load {
            Load::New { tex, format, size } => {
                let [w, h] = size.map(|v| v as usize);
                let cells = match format {
                    Format::Mask => Cells::Mask(vec![0; w * h]),
                    Format::Image => Cells::Image(vec![[0; 4]; w * h]),
                };
                self.sheets.insert(*tex, Sheet { w, h, cells });
            }
            Load::Part { tex, at, size, bytes } => {
                let Some(sheet) = self.sheets.get_mut(tex) else { return };
                match &mut sheet.cells {
                    Cells::Mask(cells) => put(cells, sheet.w, sheet.h, *at, *size, bytes),
                    Cells::Image(cells) => put(cells, sheet.w, sheet.h, *at, *size, bytes.as_chunks().0),
                }
            }
            Load::Drop(tex) => {
                self.sheets.remove(tex);
            }
        }
    }

    pub fn mask(&self, tex: Option<Tex>) -> Option<Grid<'_, u8>> {
        let sheet = self.sheets.get(&tex?)?;
        match &sheet.cells {
            Cells::Mask(cells) if !cells.is_empty() => Some(Grid { w: sheet.w, h: sheet.h, cells }),
            _ => None,
        }
    }

    pub fn image(&self, tex: Option<Tex>) -> Option<Grid<'_, Px>> {
        let sheet = self.sheets.get(&tex?)?;
        match &sheet.cells {
            Cells::Image(cells) if !cells.is_empty() => Some(Grid { w: sheet.w, h: sheet.h, cells }),
            _ => None,
        }
    }
}
