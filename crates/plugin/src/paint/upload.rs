//! Bringing new pixels to the graphics card: everything that is new in a frame is laid side by side
//! into one texture that can be written to and copied from there. Handing over such a texture is
//! what costs; one per letter would take longer than drawing the whole chat.

use streamchat_draw::Tex;

/// The sizes such a texture comes in, both ways.
pub(super) const SIDES: [u32; 3] = [256, 512, 1024];
const LARGEST: u32 = SIDES[SIDES.len() - 1];

/// A rectangle of a texture that has to change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Piece<'a> {
    pub tex: Tex,
    pub to: [u32; 2],
    pub size: [u32; 2],
    /// Its first row begins here, the others follow `pitch` bytes apart.
    pub bytes: &'a [u8],
    pub pitch: usize,
}

/// Cuts a rectangle into pieces that are not too large. What does not fit into the texture, `room`
/// large, is left out, and so are rows without bytes.
pub(super) fn cut<'a>(
    tex: Tex,
    room: [u32; 2],
    at: [u32; 2],
    size: [u32; 2],
    depth: usize,
    bytes: &'a [u8],
    pieces: &mut Vec<Piece<'a>>,
) {
    let pitch = size[0] as usize * depth;
    if pitch == 0 || at[0] >= room[0] || at[1] >= room[1] {
        return;
    }
    let rows = u32::try_from(bytes.len() / pitch).unwrap_or(u32::MAX);
    let [w, h] = [size[0].min(room[0] - at[0]), size[1].min(rows).min(room[1] - at[1])];
    for y in (0..h).step_by(LARGEST as usize) {
        for x in (0..w).step_by(LARGEST as usize) {
            let from = y as usize * pitch + x as usize * depth;
            let size = [(w - x).min(LARGEST), (h - y).min(LARGEST)];
            pieces.push(Piece { tex, to: [at[0] + x, at[1] + y], size, bytes: &bytes[from..], pitch });
        }
    }
}

/// Finds places for the first of these pieces, as many as fit, and says how large the texture has
/// to be. There is always room for one.
pub(super) fn pack(pieces: &[Piece], places: &mut Vec<[u32; 2]>) -> u32 {
    for side in SIDES {
        lay(pieces, side, places);
        if places.len() == pieces.len() {
            return side;
        }
    }
    LARGEST
}

/// Row by row, in order.
fn lay(pieces: &[Piece], side: u32, places: &mut Vec<[u32; 2]>) {
    places.clear();
    let (mut x, mut y, mut high) = (0, 0, 0);
    for [w, h] in pieces.iter().map(|p| p.size) {
        if x + w > side {
            (x, y, high) = (0, y + high, 0);
        }
        if w > side || y + h > side {
            return;
        }
        places.push([x, y]);
        (x, high) = (x + w, high.max(h));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEX: Tex = Tex(1);

    #[test]
    fn a_large_picture_comes_in_pieces_and_none_of_it_is_lost() {
        let (w, h) = (2500u32, 1100u32);
        let bytes: Vec<u8> = (0..w * h).map(|i| (i % 251) as u8).collect();
        let mut pieces = Vec::new();
        cut(TEX, [3000, 1200], [7, 9], [w, h], 1, &bytes, &mut pieces);
        assert_eq!(pieces.len(), 6);
        let mut there = vec![0u8; (w * h) as usize];
        for p in &pieces {
            assert!(p.size[0] <= LARGEST && p.size[1] <= LARGEST);
            for y in 0..p.size[1] {
                let to = ((p.to[1] - 9 + y) * w + p.to[0] - 7) as usize;
                there[to..][..p.size[0] as usize]
                    .copy_from_slice(&p.bytes[y as usize * p.pitch..][..p.size[0] as usize]);
            }
        }
        assert_eq!(there, bytes);
    }

    #[test]
    fn what_does_not_fit_is_left_out() {
        let mut pieces = Vec::new();
        cut(TEX, [32, 32], [30, 30], [9, 9], 4, &[0; 9 * 9 * 4], &mut pieces);
        assert_eq!((pieces[0].size, pieces[0].pitch), ([2, 2], 36));
        pieces.clear();
        // Two and a half rows.
        cut(TEX, [32, 32], [0, 0], [4, 4], 1, &[0; 10], &mut pieces);
        assert_eq!(pieces[0].size, [4, 2]);
        pieces.clear();
        cut(TEX, [32, 32], [32, 0], [4, 4], 1, &[0; 16], &mut pieces);
        cut(TEX, [32, 32], [0, 0], [0, 4], 1, &[0; 16], &mut pieces);
        cut(TEX, [32, 32], [0, 0], [4, 4], 1, &[], &mut pieces);
        assert_eq!(pieces.iter().map(|p| p.size[0] * p.size[1]).sum::<u32>(), 0);
    }

    #[test]
    fn pieces_lie_side_by_side() {
        let bytes = [];
        let piece = |w, h| Piece { tex: TEX, to: [0, 0], size: [w, h], bytes: &bytes, pitch: 0 };
        let mut places = Vec::new();
        let letters: Vec<Piece> = (0..100).map(|i| piece(10 + i % 13, 12 + i % 17)).collect();
        assert_eq!(pack(&letters, &mut places), 256);
        assert_eq!(places.len(), 100);
        for (i, (a, p)) in places.iter().zip(&letters).enumerate() {
            assert!(a[0] + p.size[0] <= 256 && a[1] + p.size[1] <= 256);
            for (b, q) in places.iter().zip(&letters).take(i) {
                let apart = |k: usize| a[k] >= b[k] + q.size[k] || b[k] >= a[k] + p.size[k];
                assert!(apart(0) || apart(1), "{a:?} {b:?}");
            }
        }
        assert_eq!(pack(&[piece(256, 1), piece(300, 9)], &mut places), 512);
        // More than fits at once: the rest has to wait.
        assert_eq!(pack(&[piece(600, 600); 3], &mut places), 1024);
        assert_eq!(places, [[0, 0]]);
        assert_eq!(pack(&[piece(1024, 1024); 2], &mut places), 1024);
        assert_eq!(places.len(), 1);
    }
}
