//! Frosted glass: what is behind the chat, and how it looks through a pane.
//!
//! The edges of the picture are no edges of what is behind it, only nobody knows how it goes on:
//! there the blur takes into account only what is known.

use super::blend::{Px, Wide};
use super::blur::Blur;
use super::{Ground, Picture};
use crate::VIVID;

/// What is behind the chat. Kept from frame to frame: putting it out of focus takes longer than
/// drawing the chat.
#[derive(Default)]
pub struct Backdrop {
    size: [u32; 2],
    /// Red, green, blue, 255.
    sharp: Vec<u8>,
    /// The same as frosted glass shows it, and how much that blurs.
    frosted: Vec<u8>,
    sigma: Option<f32>,
    blur: Blur,
}

impl Backdrop {
    /// `size` is that of the frames which are put in front of it.
    pub fn new(ground: &Ground, size: [u32; 2]) -> Backdrop {
        let mut backdrop = Backdrop::default();
        backdrop.set(ground, size);
        backdrop
    }

    /// Something else is behind the chat from now on.
    pub fn set(&mut self, ground: &Ground, size: [u32; 2]) {
        let nothing = Picture { size, pixels: vec![0; size[0] as usize * size[1] as usize * 4] };
        nothing.over(ground, &mut self.sharp);
        (self.size, self.sigma) = (size, None);
    }

    pub fn size(&self) -> [u32; 2] {
        self.size
    }

    fn frost(&mut self, sigma: f32) {
        if self.sigma == Some(sigma) {
            return;
        }
        self.sigma = Some(sigma);
        let [w, h] = self.size.map(|v| v as usize);
        self.frosted.resize(self.sharp.len(), 0);
        if w == 0 || h == 0 {
            return;
        }
        self.blur.prepare(w, h, self.sharp.as_chunks().0, sigma.max(0.5));
        for (y, row) in self.frosted.as_chunks_mut::<4>().0.chunks_exact_mut(w).enumerate() {
            self.blur.row(y, w, 1.0, |x, light| {
                let [r, g, b, a] = light.numbers();
                let c = [r, g, b].map(|v| v * 255.0 / a.max(1.0));
                let grey = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
                let [r, g, b] = c.map(|v| (grey + (v - grey) * VIVID + 0.5) as u8);
                row[x] = [r, g, b, 255];
            });
        }
    }

    /// Puts a picture in front of it. `panes`: a picture whose alpha says how much of a pane there
    /// is at every pixel, and how much the glass blurs.
    pub(super) fn under(&mut self, picture: &Picture, panes: Option<(&[u8], f32)>, out: &mut Vec<u8>) {
        if let Some((_, sigma)) = panes {
            self.frost(sigma);
        }
        let (w, width) = (picture.size[0] as usize, self.size[0] as usize);
        // Where the backdrop is too small there is nothing: black.
        out.clear();
        out.extend([0, 0, 0, 255].iter().cycle().take(picture.pixels.len()));
        if w == 0 {
            return;
        }
        for (y, to) in out.as_chunks_mut::<4>().0.chunks_exact_mut(w).enumerate() {
            for (to, px) in to.iter_mut().zip(row(&self.sharp, width, y)) {
                *to = *px;
            }
            if let Some((panes, _)) = panes {
                for ((to, px), pane) in to.iter_mut().zip(row(&self.frosted, width, y)).zip(row(panes, w, y)) {
                    let pane = pane[3] as u32;
                    if pane > 0 {
                        *to = Wide::of(*to).toward(Wide::of(*px), pane + (pane >> 7)).px();
                    }
                }
            }
            for (to, px) in to.iter_mut().zip(row(&picture.pixels, w, y)).filter(|(_, px)| **px != [0; 4]) {
                *to = Wide::of(*px).over(*to);
            }
        }
    }
}

/// The row `y` of a picture that is `w` pixels wide, or nothing.
fn row(pixels: &[u8], w: usize, y: usize) -> &[Px] {
    pixels.as_chunks::<4>().0.get(y * w..(y + 1) * w).unwrap_or(&[])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Glass of this much over the left half of something, nothing else in front of it.
    fn seen(ground: Ground, size: [u32; 2], pane: u8, sigma: f32) -> Vec<Px> {
        let mut backdrop = Backdrop::new(&ground, size);
        let count = (size[0] * size[1]) as usize;
        let panes: Vec<u8> =
            (0..count).flat_map(|i| [0, 0, 0, if (i as u32 % size[0]) < size[0] / 2 { pane } else { 0 }]).collect();
        let nothing = Picture { size, pixels: vec![0; count * 4] };
        let mut out = Vec::new();
        backdrop.under(&nothing, Some((&panes, sigma)), &mut out);
        out.as_chunks().0.to_vec()
    }

    #[test]
    fn one_colour_stays_one_colour_up_to_the_edges() {
        for sigma in [1.0, 3.0, 9.0, 40.0] {
            let all = seen(Ground::Colour([120; 3]), [50, 31], 255, sigma);
            assert!(all.iter().all(|px| *px == [120, 120, 120, 255]), "{sigma}");
        }
        // A little more colourful behind the glass.
        let all = seen(Ground::Colour([200, 100, 50]), [40, 20], 255, 6.0);
        assert_eq!((all[0], all[39]), ([225, 95, 30, 255], [200, 100, 50, 255]));
    }

    #[test]
    fn stripes_melt_only_behind_the_glass() {
        let stripes = Ground::Checker { one: [0; 3], other: [255; 3], side: 2 };
        let all = seen(stripes, [80, 40], 255, 8.0);
        let grey = |px: &Px| (px[0] as i32 - 128).abs() < 6;
        let inner = |half: std::ops::Range<usize>| all[20 * 80..][half].iter().filter(|px| grey(px)).count();
        assert_eq!((inner(12..40), inner(40..80)), (28, 0));
        // Half a pane shows half of it.
        let half = seen(stripes, [80, 40], 128, 8.0);
        let sharp = |i: usize| if (i % 80 / 2 + i / 80 / 2).is_multiple_of(2) { 0 } else { 255 };
        assert!((0..20).all(|x| (half[1600 + x][0] as i32 - (sharp(1600 + x) + 128) / 2).abs() < 8));
    }

    #[test]
    fn a_backdrop_that_is_too_small_is_black_beyond_its_edges() {
        let mut backdrop = Backdrop::new(&Ground::Colour([9; 3]), [2, 1]);
        let picture = Picture { size: [3, 2], pixels: vec![0; 24] };
        let mut out = Vec::new();
        backdrop.under(&picture, None, &mut out);
        assert_eq!(out.chunks(4).map(|px| px[0]).collect::<Vec<_>>(), [9, 9, 0, 0, 0, 0]);
        backdrop.set(&Ground::Colour([7; 3]), [3, 2]);
        backdrop.under(&picture, Some((&[255; 24], 5.0)), &mut out);
        assert!(out.chunks(4).all(|px| px == [7, 7, 7, 255]));
    }
}
