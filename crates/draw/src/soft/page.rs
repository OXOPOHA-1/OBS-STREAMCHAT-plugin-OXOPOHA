//! Painting the quads of a frame.

use super::blend::{Each, Flat, Ink, Px, Wide};
use super::cover::{Bell, Cut, Path, Rim};
use super::form::Form;
use super::texels::{Grid, ONE, Shelf, Texel, place};
use super::track::{Area, Line, Map, Track, first};
use crate::{Batch, Frame, Kind, Quad, Window};

/// Memory that is kept from picture to picture.
#[derive(Default)]
pub(super) struct Scratch {
    inks: Vec<Px>,
    covers: Vec<u8>,
    fade_x: Vec<u8>,
    fade_y: Vec<u8>,
    /// The window: left, top, right, bottom, and what its round corners leave of the pixels in
    /// them.
    window: [i32; 4],
    corners: [Corner; 4],
}

/// A square in a corner of the window, from the outer edges inwards.
#[derive(Default)]
struct Corner {
    bend: f32,
    side: i32,
    cells: Vec<u8>,
}

impl Corner {
    fn prepare(&mut self, bend: f32, byte: impl Fn(f32) -> u8) {
        if bend == self.bend {
            return;
        }
        (self.bend, self.side) = (bend, bend.ceil() as i32);
        let far = 2.0 * bend + 2.0;
        let alone = Window { at: [0.0, 0.0, far, far], bend: [bend; 4] };
        self.cells.clear();
        for y in 0..self.side {
            self.cells.extend((0..self.side).map(|x| byte(alone.sees(x as f32 + 0.5, y as f32 + 0.5))));
        }
    }

    /// The row this far from the outer edge.
    fn row(&self, y: i32) -> &[u8] {
        if (0..self.side).contains(&y) { &self.cells[(y * self.side) as usize..][..self.side as usize] } else { &[] }
    }
}

impl Scratch {
    /// Gets everything ready for a frame.
    pub fn prepare(&mut self, frame: &Frame) {
        let [w, h] = frame.size;
        self.inks.resize(w as usize, [0; 4]);
        self.covers.resize(w as usize, 0);
        let [top, bottom, left, right] = frame.fade;
        let window = frame.seen();
        let [l, t, r, b] = window.at;
        // One direction at a time, through the middle: the other one has no fade in it, and the
        // corners come on their own.
        let plain = Frame { size: frame.size, window: Some(Window { bend: [0.0; 4], ..window }), ..Frame::default() };
        let across = Frame { fade: [0.0, 0.0, left, right], ..plain.clone() };
        let along = Frame { fade: [top, bottom, 0.0, 0.0], ..plain };
        let byte = |v: f32| (v * 255.0 + 0.5) as u8;
        self.fade_x.clear();
        self.fade_x.extend((0..w).map(|x| byte(across.faded(x as f32 + 0.5, (t + b) / 2.0))));
        self.fade_y.clear();
        self.fade_y.extend((0..h).map(|y| byte(along.faded((l + r) / 2.0, y as f32 + 0.5))));
        self.window = window.at.map(first);
        for (corner, bend) in self.corners.iter_mut().zip(window.bend) {
            corner.prepare(bend, byte);
        }
    }

    /// Whether a round corner of the window takes something away from these pixels.
    fn rounded(&self, columns: [i32; 2], rows: [i32; 2]) -> bool {
        let [l, t, r, b] = self.window;
        self.corners.iter().enumerate().any(|(n, c)| {
            let x = if n % 2 == 0 { columns[0] < l + c.side } else { columns[1] > r - c.side };
            let y = if n < 2 { rows[0] < t + c.side } else { rows[1] > b - c.side };
            c.side > 0 && x && y
        })
    }
}

/// Takes away what the round corners of the window hide in one row, which begins at this column.
fn round_off(corners: &[Corner; 4], [l, t, r, b]: [i32; 4], y: i32, from: i32, inks: &mut [Px]) {
    let mut each = |x: i32, left: u8| {
        if left != 255
            && let Some(ink) = usize::try_from(x - from).ok().and_then(|i| inks.get_mut(i))
        {
            *ink = Wide::of(*ink).scaled(left as u32).px();
        }
    };
    for (top, far) in [(true, y - t), (false, b - 1 - y)] {
        let [on_left, on_right] = if top { [&corners[0], &corners[1]] } else { [&corners[2], &corners[3]] };
        for (i, &left) in on_left.row(far).iter().enumerate() {
            each(l + i as i32, left);
        }
        for (i, &left) in on_right.row(far).iter().enumerate() {
            each(r - 1 - i as i32, left);
        }
    }
}

/// The colours of one row of the gradients.
#[derive(Clone, Copy)]
struct Ramp<'a> {
    colours: &'a [Px],
    /// The place at the first corner, its change over `u`, over `v` and over both.
    at: [f32; 4],
}

/// Gradients are read in steps this small: 256 colours to a turn, 65536 steps to a colour.
const TURN: f32 = 16_777_216.0;

impl Ramp<'_> {
    /// The place on the gradient, in steps.
    #[inline(always)]
    fn place(&self, [u, v]: [f32; 2]) -> i32 {
        let g = self.at[0] + self.at[1] * u + (self.at[2] + self.at[3] * u) * v;
        // Full turns are cut off, also below 0.
        (g * TURN) as i64 as i32
    }

    #[inline(always)]
    fn colour(&self, place: i32) -> Px {
        let g = place.wrapping_sub(0x8000);
        let last = self.colours.len() - 1;
        let i = (g >> 16) as usize & last;
        Px::between(self.colours[i], self.colours[(i + 1) & last], (g >> 8) as u32 & 255)
    }

    /// Works out the colour of every pixel of the row that will be seen: `put` gets what is in
    /// `inks` and the colour of the gradient.
    #[inline(always)]
    fn row(&self, line: &Line, seen: Option<&[u8]>, inks: &mut [Px], put: impl Fn(Px, Px) -> Px) {
        let seen = |i: usize| seen.is_none_or(|covers| covers[i] != 0);
        if line.flat && self.at[3] == 0.0 {
            let [du, dv] = line.slope(0)[0];
            let step = ((self.at[1] * du + self.at[2] * dv) * TURN) as i64 as i32;
            let mut place = self.place(line.at(0));
            for (i, ink) in inks.iter_mut().enumerate() {
                if seen(i) {
                    *ink = put(*ink, self.colour(place));
                }
                place = place.wrapping_add(step);
            }
        } else {
            for (i, ink) in inks.iter_mut().enumerate().filter(|(i, _)| seen(*i)) {
                *ink = put(*ink, self.colour(self.place(line.at(i))));
            }
        }
    }
}

/// What the pixels of a quad are painted with, before the edges.
struct Dye<'a> {
    tint: Px,
    /// The tint with its alpha multiplied into it, and whether it changes anything.
    full: Wide,
    white: bool,
    /// How much of the alpha covers what is below, of 255.
    hides: u32,
    ramp: Option<Ramp<'a>>,
    image: Option<Grid<'a, Px>>,
    uv: [f32; 4],
}

fn premultiplied(c: Px) -> Wide {
    Wide::of([c[0], c[1], c[2], 255]).scaled(c[3] as u32)
}

impl Dye<'_> {
    /// A colour of the gradient, tinted.
    #[inline(always)]
    fn tinted(&self, c: Px) -> Wide {
        let c = if self.white { c } else { Wide::of(c).times(Wide::of(self.tint)).px() };
        if c[3] == 255 { Wide::of(c) } else { premultiplied(c) }
    }

    #[inline(always)]
    fn lit(&self, c: Wide) -> Wide {
        if self.hides == 255 { c } else { c.with_alpha((c.alpha() * self.hides + 127) / 255) }
    }

    /// The colour of a whole row, if it has only one.
    fn single(&self, line: &Line) -> Option<Wide> {
        if self.image.is_some() {
            return None;
        }
        let Some(ramp) = &self.ramp else { return Some(self.lit(self.full)) };
        let still = line.flat && line.slope(0)[0][1] == 0.0 && ramp.at[1] == 0.0 && ramp.at[3] == 0.0;
        still.then(|| self.lit(self.tinted(ramp.colour(ramp.place(line.at(0))))))
    }

    /// Whether all rows of an unturned quad look the same.
    fn same_rows(&self) -> bool {
        self.image.is_none() && self.ramp.is_some_and(|r| r.at[2] == 0.0 && r.at[3] == 0.0)
    }

    /// Fills `inks` for a row, at least where `seen` is not 0.
    fn row(&self, inks: &mut [Px], line: &Line, seen: Option<&[u8]>) {
        if let Some(image) = &self.image {
            read(image, inks, line, self.uv);
        }
        match (&self.ramp, &self.image) {
            (Some(ramp), None) => {
                ramp.row(line, seen, inks, |_, c| self.lit(self.tinted(c)).px());
            }
            (Some(ramp), Some(_)) => {
                ramp.row(line, seen, inks, |px, c| self.lit(Wide::of(px).times(self.tinted(c))).px());
            }
            (None, Some(_)) if !self.white || self.hides != 255 => {
                for ink in inks {
                    *ink = self.lit(Wide::of(*ink).times(self.full)).px();
                }
            }
            (None, Some(_)) => {}
            (None, None) => inks.fill(self.lit(self.full).px()),
        }
    }
}

/// Where the first pixel of a row is in a texture, and the ways to the next one and the next row.
#[inline(always)]
fn laid<T>(from: &Grid<T>, line: &Line, [l, t, r, b]: [f32; 4]) -> ([i32; 2], [[i32; 2]; 2]) {
    let size = [(r - l) * from.w as f32, (b - t) * from.h as f32];
    let [u, v] = line.at(0);
    let first = [place(l * from.w as f32 + u * size[0]), place(t * from.h as f32 + v * size[1])];
    let step = |v: f32| (v * ONE as f32 + 0.5f32.copysign(v)) as i32;
    let [a, b] = line.slope(0);
    let steps = [[step(a[0] * size[0]), step(a[1] * size[1])], [step(b[0] * size[0]), step(b[1] * size[1])]];
    (first, steps)
}

/// Reads a row of a texture as it lies on a quad.
fn read<T: Texel>(from: &Grid<T>, out: &mut [T], line: &Line, uv: [f32; 4]) {
    if line.flat {
        let ([x, y], [step, _]) = laid(from, line, uv);
        return from.line(out, x, y, step);
    }
    let [l, t, r, b] = uv;
    let (w, h) = (from.w as f32, from.h as f32);
    for (i, out) in out.iter_mut().enumerate() {
        let [u, v] = line.at(i);
        *out = from.spot(place((l + u * (r - l)) * w), place((t + v * (b - t)) * h));
    }
}

/// The pixels of a picture and all that the quads of a batch have in common.
pub(super) struct Page<'a> {
    pixels: &'a mut [Px],
    width: usize,
    /// Columns and rows that may be painted.
    columns: [i32; 2],
    rows: [i32; 2],
    fade: bool,
    mask: Option<Grid<'a, u8>>,
    image: Option<Grid<'a, Px>>,
    ramps: Option<Grid<'a, Px>>,
    bell: &'a Bell,
    scratch: &'a mut Scratch,
}

fn within(a: [i32; 2], b: [i32; 2]) -> [i32; 2] {
    [a[0].max(b[0]), a[1].min(b[1])]
}

impl<'a> Page<'a> {
    pub fn new(
        pixels: &'a mut [Px],
        frame: &Frame,
        batch: &Batch,
        shelf: &'a Shelf,
        bell: &'a Bell,
        scratch: &'a mut Scratch,
    ) -> Page<'a> {
        let [w, h] = frame.size.map(|v| v as i32);
        let [l, t, r, b] = batch.clip.unwrap_or([f32::MIN, f32::MIN, f32::MAX, f32::MAX]).map(first);
        let window = if batch.fade { scratch.window } else { [0, 0, w, h] };
        Page {
            pixels,
            width: w as usize,
            columns: within(within([0, w], [l, r]), [window[0], window[2]]),
            rows: within(within([0, h], [t, b]), [window[1], window[3]]),
            fade: batch.fade,
            mask: shelf.mask(batch.mask),
            image: shelf.image(batch.image),
            ramps: shelf.image(frame.ramps).filter(|g| g.w.is_power_of_two()),
            bell,
            scratch,
        }
    }

    pub fn quad(&mut self, q: &Quad) {
        if self.outside(q) {
            return;
        }
        let Some(dye) = self.dye(q) else { return };
        match Track::of(q) {
            Some(Track::Upright(columns, rows, map)) => self.upright(q, &dye, columns, rows, &map),
            Some(Track::Turned(area, map)) => self.turned(q, &dye, &area, &map),
            Some(Track::Bent(halves)) => {
                for (area, map) in &halves {
                    self.turned(q, &dye, area, map);
                }
            }
            None => {}
        }
    }

    fn outside(&self, q: &Quad) -> bool {
        let [l, t, r, b] = q.bounds();
        r < self.columns[0] as f32 || l > self.columns[1] as f32 || b < self.rows[0] as f32 || t > self.rows[1] as f32
    }

    /// Nothing if there is nothing to paint with.
    fn dye(&self, q: &Quad) -> Option<Dye<'a>> {
        if q.tint[3] == 0 {
            return None;
        }
        let ramp = self.ramps.filter(|_| q.row >= 0.0).map(|ramps| {
            let row = (q.row + 0.5) as usize;
            let [a, b, c, d] = q.ramp;
            Ramp {
                colours: &ramps.cells[row.min(ramps.h - 1) * ramps.w..][..ramps.w],
                at: [a, b - a, c - a, a + d - b - c],
            }
        });
        let image = if q.kind == Kind::Picture { Some(self.image?) } else { None };
        Some(Dye {
            tint: q.tint,
            full: premultiplied(q.tint),
            white: q.tint == [255; 4],
            hides: ((1.0 - q.add) * 255.0 + 0.5) as u32,
            ramp,
            image,
            uv: q.uv,
        })
    }

    fn upright(&mut self, q: &Quad, dye: &Dye, columns: [i32; 2], rows: [i32; 2], map: &Map) {
        let ([x0, x1], [y0, y1]) = (within(columns, self.columns), within(rows, self.rows));
        if x0 >= x1 || y0 >= y1 || self.letter(q, dye, map, [x0, x1], [y0, y1], |_| [x0, x1]) {
            return;
        }
        let mut stroke = Stroke::new(q, dye, true);
        for y in y0..y1 {
            self.row(&mut stroke, &map.line(x0, y), y, [x0, x1]);
        }
    }

    fn turned(&mut self, q: &Quad, dye: &Dye, area: &Area, map: &Map) {
        let (outer, [y0, y1]) = (within(area.columns, self.columns), within(area.rows, self.rows));
        let limits = self.columns;
        if outer[0] >= outer[1]
            || y0 >= y1
            || self.letter(q, dye, map, outer, [y0, y1], |y| within(area.row(y), limits))
        {
            return;
        }
        let mut stroke = Stroke::new(q, dye, false);
        for y in y0..y1 {
            let [x0, x1] = within(area.row(y), self.columns);
            if x0 < x1 {
                self.row(&mut stroke, &map.line(x0, y), y, [x0, x1]);
            }
        }
    }

    /// Whether the pixels of a row between these columns are not all seen equally well, in any of
    /// these rows. In the middle nothing fades out: looking at both ends is enough.
    fn sides(&self, columns: [i32; 2], rows: [i32; 2]) -> bool {
        let ends = [columns[0], columns[1] - 1];
        self.fade
            && (ends.iter().any(|x| self.scratch.fade_x[*x as usize] != 255) || self.scratch.rounded(columns, rows))
    }

    /// The most common quad of all, a letter in one colour: far less to think about per row than in
    /// [`Page::row`]. Says whether it was one. `columns` are the outermost ones, `span` gives those
    /// of a row.
    #[inline(always)]
    fn letter(
        &mut self,
        q: &Quad,
        dye: &Dye,
        map: &Map,
        columns: [i32; 2],
        [y0, y1]: [i32; 2],
        span: impl Fn(i32) -> [i32; 2],
    ) -> bool {
        let (Kind::Mask, Some(mask), None, true) = (q.kind, self.mask, dye.ramp, map.flat) else { return false };
        let [x0, x1] = columns;
        let (count, high) = ((x1 - x0) as usize, (y1 - y0) as usize);
        if self.sides(columns, [y0, y1]) {
            return false;
        }
        let (first, steps) = laid(&mask, &map.line(x0, y0), q.uv);
        let [across, down] = steps;
        let block = mask.block(first, steps, count, high);
        let ink = dye.lit(dye.full);
        for (n, y) in (y0..y1).enumerate() {
            let [from, to] = span(y);
            if from >= to {
                continue;
            }
            let row = &mut self.pixels[y as usize * self.width..][from as usize..to as usize];
            let left = if self.fade { self.scratch.fade_y[y as usize] as u32 } else { 255 };
            let ink = Flat(if left == 255 { ink } else { ink.scaled(left) });
            let covers = &mut self.scratch.covers[..row.len()];
            match &block {
                Some(block) if block.plain() => ink.stain(0, row.len(), row, block.row(n)),
                Some(block) => {
                    block.read(n, covers);
                    ink.stain(0, row.len(), row, covers);
                }
                None => {
                    let at = |k: usize| {
                        let right = across[k].wrapping_mul(from - x0);
                        first[k].wrapping_add(right).wrapping_add(down[k].wrapping_mul(n as i32))
                    };
                    mask.line(covers, at(0), at(1), across);
                    ink.stain(0, row.len(), row, covers);
                }
            }
        }
        true
    }

    /// One row of a quad, from and to these columns.
    fn row(&mut self, stroke: &mut Stroke, line: &Line, y: i32, [x0, x1]: [i32; 2]) {
        let (from, to) = (x0 as usize, x1 as usize);
        let sides = self.sides([x0, x1], [y, y + 1]);
        let left = if self.fade { self.scratch.fade_y[y as usize] as u32 } else { 255 };
        if left == 0 {
            return;
        }
        let Stroke { q, dye, form, cut, upright, path, ready } = stroke;
        let row = &mut self.pixels[y as usize * self.width..][from..to];
        let Scratch { inks, covers, fade_x, window, corners, .. } = &mut *self.scratch;
        let (inks, covers) = (&mut inks[from..to], &mut covers[from..to]);
        let letter = q.kind == Kind::Mask;
        if letter {
            let Some(mask) = &self.mask else { return };
            read(mask, covers, line, q.uv);
        }
        let single = dye.single(line).filter(|_| !sides);
        if single.is_none() && !*ready {
            *ready = *upright && !self.fade && dye.same_rows();
            dye.row(inks, line, (letter && !*ready).then_some(&*covers));
            if sides || left != 255 {
                for (ink, &side) in inks.iter_mut().zip(&fade_x[from..to]) {
                    *ink = Wide::of(*ink).scaled(side as u32).scaled(left).px();
                }
            }
            if sides {
                round_off(corners, *window, y, x0, inks);
            }
        }
        if letter {
            return match single {
                Some(ink) => Flat(ink.scaled(left)).stain(0, row.len(), row, covers),
                None => Each(inks).stain(0, row.len(), row, covers),
            };
        }
        let rim = Rim::of(q, self.bell);
        if let Some(path) = path.as_mut().filter(|_| line.flat) {
            path.follow(*line);
        } else {
            *path = Some(Path::new(*line, q.on, row.len()).upright(*upright));
        }
        let Some(path) = path else { return };
        if let Some(cut) = cut {
            cut.follow(*line, row.len());
            return match single {
                Some(ink) => path.shadow(form, rim, cut, &Flat(ink.scaled(left)), row, covers),
                None => path.shadow(form, rim, cut, &Each(inks), row, covers),
            };
        }
        match single {
            Some(ink) => path.paint(form, rim, &Flat(ink.scaled(left)), row, covers),
            None => path.paint(form, rim, &Each(inks), row, covers),
        }
    }
}

/// A quad while it is painted.
struct Stroke<'a> {
    q: &'a Quad,
    dye: &'a Dye<'a>,
    form: Form,
    cut: Option<Cut>,
    upright: bool,
    /// The row before: without perspective most of it is good for the next one.
    path: Option<Path>,
    /// The colours have been worked out with an earlier row and are the same in this one.
    ready: bool,
}

impl<'a> Stroke<'a> {
    fn new(q: &'a Quad, dye: &'a Dye<'a>, upright: bool) -> Stroke<'a> {
        Stroke { q, dye, form: Form::of(q), cut: Cut::of(q), upright, path: None, ready: false }
    }
}
