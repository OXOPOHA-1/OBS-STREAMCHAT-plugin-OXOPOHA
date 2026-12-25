//! Putting a picture in front of something.

use super::Picture;
use super::blend::Wide;

/// What is behind a preview.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ground<'a> {
    Colour([u8; 3]),
    /// Squares in turn, `side` pixels each.
    Checker {
        one: [u8; 3],
        other: [u8; 3],
        side: u32,
    },
    /// Red, green, blue, row by row. Repeats when it is smaller than the picture.
    Picture {
        size: [u32; 2],
        rgb: &'a [u8],
    },
}

impl Picture {
    /// The picture in front of `ground`, opaque: red, green, blue, 255. `out` is filled anew.
    pub fn over(&self, ground: &Ground, out: &mut Vec<u8>) {
        let w = self.size[0] as usize;
        out.clear();
        if w == 0 {
            return;
        }
        out.resize(self.pixels.len(), 0);
        let rows = self.pixels.as_chunks::<4>().0.chunks_exact(w).zip(out.as_chunks_mut::<4>().0.chunks_exact_mut(w));
        for (y, (from, to)) in rows.enumerate() {
            let mut put = |x: usize, [r, g, b]: [u8; 3]| to[x] = Wide::of(from[x]).over([r, g, b, 255]);
            match *ground {
                Ground::Colour(c) => (0..w).for_each(|x| put(x, c)),
                Ground::Checker { one, other, side } => {
                    let side = side.max(1) as usize;
                    (0..w).for_each(|x| put(x, if (x / side + y / side).is_multiple_of(2) { one } else { other }));
                }
                Ground::Picture { size, rgb } => {
                    let [gw, gh] = size.map(|v| v as usize);
                    let row = rgb.as_chunks::<3>().0.get(y % gh.max(1) * gw..).and_then(|cells| cells.get(..gw));
                    let row = row.filter(|row| !row.is_empty()).unwrap_or(&[[0; 3]]);
                    let mut cells = row.iter().cycle();
                    (0..w).for_each(|x| put(x, *cells.next().unwrap_or(&[0; 3])));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn over(px: [u8; 4], ground: Ground) -> Vec<u8> {
        let mut out = Vec::new();
        Picture { size: [3, 1], pixels: px.repeat(3) }.over(&ground, &mut out);
        out
    }

    #[test]
    fn added_light_makes_the_ground_brighter() {
        assert_eq!(over([100, 0, 0, 0], Ground::Colour([50, 50, 200]))[..4], [150, 50, 200, 255]);
        assert_eq!(over([100, 0, 0, 0], Ground::Colour([250, 50, 200]))[..4], [255, 50, 200, 255]);
        assert_eq!(over([100, 0, 0, 255], Ground::Colour([250, 50, 200]))[..4], [100, 0, 0, 255]);
        // Half of a white picture over black and over white.
        assert_eq!(over([128, 128, 128, 128], Ground::Colour([0; 3]))[..4], [128, 128, 128, 255]);
        assert_eq!(over([128, 128, 128, 128], Ground::Colour([255; 3]))[..4], [255; 4]);
    }

    #[test]
    fn the_ground_shows_through() {
        let checker = Ground::Checker { one: [1; 3], other: [2; 3], side: 1 };
        assert_eq!(over([0; 4], checker), [1, 1, 1, 255, 2, 2, 2, 255, 1, 1, 1, 255]);
        let picture = Ground::Picture { size: [2, 1], rgb: &[1, 2, 3, 4, 5, 6] };
        assert_eq!(over([0; 4], picture), [1, 2, 3, 255, 4, 5, 6, 255, 1, 2, 3, 255]);
        // A ground that is not there is black.
        assert_eq!(over([0; 4], Ground::Picture { size: [2, 1], rgb: &[] })[..4], [0, 0, 0, 255]);
    }
}
