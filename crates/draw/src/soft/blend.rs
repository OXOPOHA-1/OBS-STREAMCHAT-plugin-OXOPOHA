//! Integer arithmetic on pixels: red, green, blue, alpha, one byte each, premultiplied.

use super::four::Four;

/// A pixel as it lies in a picture.
pub(super) type Px = [u8; 4];

const BYTES: u64 = 0x00ff_00ff_00ff_00ff;
const HALF: u64 = 0x0080_0080_0080_0080;
const CARRY: u64 = 0x0001_0001_0001_0001;

/// The four numbers of a pixel in one register with room to multiply: 16 bits each, in the order
/// red, blue, green, alpha. Works the same everywhere and needs no vector instructions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Wide(u64);

/// Divides every lane by 255 and rounds; exact for products of two bytes.
#[inline(always)]
fn by_255(v: u64) -> u64 {
    let v = v + HALF;
    ((v + ((v >> 8) & BYTES)) >> 8) & BYTES
}

/// Cuts lanes of up to 9 bits down to 255.
#[inline(always)]
fn cut(v: u64) -> u64 {
    let over = (v >> 8) & CARRY;
    (v | ((over << 8) - over)) & BYTES
}

impl Wide {
    pub const NONE: Wide = Wide(0);

    #[inline(always)]
    pub fn of(px: Px) -> Wide {
        let v = u32::from_le_bytes(px) as u64;
        Wide((v | (v << 24)) & BYTES)
    }

    #[inline(always)]
    pub fn px(self) -> Px {
        ((self.0 | (self.0 >> 24)) as u32).to_le_bytes()
    }

    #[inline(always)]
    pub fn alpha(self) -> u32 {
        (self.0 >> 48) as u32
    }

    #[inline(always)]
    pub fn with_alpha(self, alpha: u32) -> Wide {
        Wide((self.0 & (BYTES >> 16)) | ((alpha as u64) << 48))
    }

    /// Times `by` / 255.
    #[inline(always)]
    pub fn scaled(self, by: u32) -> Wide {
        Wide(by_255(self.0 * by as u64))
    }

    /// Number by number: `self * by / 255`.
    #[inline(always)]
    pub fn times(self, by: Wide) -> Wide {
        let lane = |at: u32| ((self.0 >> at) & 255) * ((by.0 >> at) & 255);
        Wide(by_255(lane(0) | (lane(16) << 16) | (lane(32) << 32) | (lane(48) << 48)))
    }

    /// The way from `self` to `to`, `at` of 256.
    #[inline(always)]
    pub fn toward(self, to: Wide, at: u32) -> Wide {
        Wide(((self.0 * (256 - at) as u64 + to.0 * at as u64 + HALF) >> 8) & BYTES)
    }

    /// `self` painted over `under`. Light that is only added may not fit: it is cut off at 255.
    #[inline(always)]
    pub fn over(self, under: Px) -> Px {
        let kept = by_255(Wide::of(under).0 * (255 - self.alpha()) as u64);
        Wide(cut(self.0 + kept)).px()
    }
}

/// Where the colour of the pixels of a row comes from.
pub(super) trait Ink {
    /// Paints `count` pixels beginning with `from`, `cover` of 255 each.
    fn run(&self, row: &mut [Px], from: usize, count: usize, cover: u8);
    /// Paints the pixels from `from` up to `to`, each one as much as its `cover` says.
    fn stain(&self, from: usize, to: usize, row: &mut [Px], cover: &[u8]);
}

/// The same colour everywhere.
pub(super) struct Flat(pub Wide);

/// A colour for every pixel of the row.
pub(super) struct Each<'a>(pub &'a [Px]);

impl Ink for Flat {
    #[inline(always)]
    fn run(&self, row: &mut [Px], from: usize, count: usize, cover: u8) {
        if cover != 0 {
            let ink = if cover == 255 { self.0 } else { self.0.scaled(cover as u32) };
            flood(&mut row[from..from + count], ink);
        }
    }

    #[inline(always)]
    fn stain(&self, from: usize, to: usize, row: &mut [Px], cover: &[u8]) {
        let (row, cover) = (&mut row[from..to], &cover[from..to]);
        let ink = Four::all(self.0.px());
        let ((fours, last), (covers, rest)) = (row.as_chunks_mut::<4>(), cover.as_chunks::<4>());
        for (px, &cover) in fours.iter_mut().zip(covers) {
            if cover != [0; 4] {
                let ink = ink.times(Four::each(cover));
                ink.over(ink.left(), px);
            }
        }
        for (px, &cover) in last.iter_mut().zip(rest) {
            if cover != 0 {
                *px = self.0.scaled(cover as u32).over(*px);
            }
        }
    }
}

impl Ink for Each<'_> {
    #[inline(always)]
    fn run(&self, row: &mut [Px], from: usize, count: usize, cover: u8) {
        if cover == 0 {
            return;
        }
        let (row, inks) = (&mut row[from..from + count], &self.0[from..from + count]);
        let ((fours, last), (inks, rest)) = (row.as_chunks_mut::<4>(), inks.as_chunks::<4>());
        for (px, ink) in fours.iter_mut().zip(inks) {
            if *ink == [[0; 4]; 4] {
                continue;
            }
            if cover == 255 && ink.iter().all(|px| px[3] == 255) {
                *px = *ink;
            } else {
                let ink = Four::of(ink).times(Four::each([cover; 4]));
                ink.over(ink.left(), px);
            }
        }
        for (px, &ink) in last.iter_mut().zip(rest) {
            *px = Wide::of(ink).scaled(cover as u32).over(*px);
        }
    }

    #[inline(always)]
    fn stain(&self, from: usize, to: usize, row: &mut [Px], cover: &[u8]) {
        let (row, cover) = (&mut row[from..to], &cover[from..to]);
        let ((fours, last), (covers, rest)) = (row.as_chunks_mut::<4>(), cover.as_chunks::<4>());
        let (inks, others) = self.0[from..to].as_chunks::<4>();
        for ((px, &cover), ink) in fours.iter_mut().zip(covers).zip(inks) {
            if cover != [0; 4] {
                let ink = Four::of(ink).times(Four::each(cover));
                ink.over(ink.left(), px);
            }
        }
        for ((px, &cover), &ink) in last.iter_mut().zip(rest).zip(others) {
            *px = Wide::of(ink).scaled(cover as u32).over(*px);
        }
    }
}

/// One colour over a stretch of pixels.
fn flood(row: &mut [Px], ink: Wide) {
    if ink == Wide::NONE {
        return;
    }
    if ink.alpha() == 255 {
        return row.fill(ink.px());
    }
    let (fours, last) = row.as_chunks_mut::<4>();
    let four = Four::all(ink.px());
    let left = four.left();
    for px in fours {
        four.over(left, px);
    }
    for px in last {
        *px = ink.over(*px);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pixel_survives_being_widened() {
        assert_eq!(Wide::of([1, 2, 3, 4]).px(), [1, 2, 3, 4]);
        assert_eq!(Wide::of([1, 2, 3, 4]).alpha(), 4);
        assert_eq!(Wide::of([1, 2, 3, 4]).with_alpha(200).px(), [1, 2, 3, 200]);
    }

    #[test]
    fn products_are_rounded_exactly() {
        for a in 0..=255u32 {
            for b in 0..=255u32 {
                let right = ((a * b) as f32 / 255.0).round() as u8;
                assert_eq!(Wide::of([a as u8, 0, 255, a as u8]).scaled(b).px(), [right, 0, b as u8, right]);
                let by = Wide::of([b as u8, 255, 0, b as u8]);
                assert_eq!(Wide::of([a as u8; 4]).times(by).px(), [right, a as u8, 0, right]);
            }
        }
    }

    #[test]
    fn too_much_light_stays_white() {
        assert_eq!(Wide::of([200, 10, 255, 0]).over([100, 20, 255, 60]), [255, 30, 255, 60]);
    }

    #[test]
    fn covers_scale_each_pixel() {
        let covers = [0, 255, 100, 3, 0, 0, 0, 0, 77, 255];
        let row = [[10, 90, 200, 220]; 10];
        for ink in [[90, 20, 0, 120], [255, 255, 255, 255], [80, 0, 0, 0]] {
            let single: Vec<Px> = covers.iter().map(|&c| Wide::of(ink).scaled(c as u32).over(row[0])).collect();
            let (mut flat, mut each) = (row, row);
            Flat(Wide::of(ink)).stain(0, 10, &mut flat, &covers);
            Each(&[ink; 10]).stain(0, 10, &mut each, &covers);
            assert_eq!((&flat[..], &each[..]), (&single[..], &single[..]));
        }
    }

    #[test]
    fn a_stretch_looks_like_its_single_pixels() {
        for ink in [[90, 20, 0, 120], [200, 200, 200, 0], [7, 8, 9, 255], [0; 4]] {
            let mut row: Vec<Px> = (0..7).map(|i| [i * 30, 255 - i, 128, i * 40]).collect();
            let single: Vec<Px> = row.iter().map(|px| Wide::of(ink).over(*px)).collect();
            let mut each = row.clone();
            flood(&mut row, Wide::of(ink));
            Each(&[ink; 7]).run(&mut each, 0, 7, 255);
            assert_eq!((&row, &each), (&single, &single));
        }
    }
}
