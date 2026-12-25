//! What is different between two pictures.

/// The rectangles (left, top, width, height) in which two pictures of the same size, four bytes
/// per pixel, are not the same. They consist of squares with this side; neighbours in a row are
/// one rectangle, and so are equal stretches of rows below each other.
pub fn changed(before: &[u8], after: &[u8], [w, h]: [u32; 2], side: u32) -> Vec<[u32; 4]> {
    let whole = w as usize * h as usize * 4;
    if w == 0 || h == 0 || after.len() < whole {
        return Vec::new();
    }
    if before.len() != after.len() {
        return vec![[0, 0, w, h]];
    }
    let side = side.max(1);
    let row = w as usize * 4;
    let mut out: Vec<[u32; 4]> = Vec::new();
    for top in (0..h).step_by(side as usize) {
        let high = side.min(h - top);
        let lines = (top..top + high).map(|y| y as usize * row);
        // Most rows of a chat stand still.
        let moving: Vec<usize> = lines.filter(|at| before[*at..at + row] != after[*at..at + row]).collect();
        if moving.is_empty() {
            continue;
        }
        let mut open: Option<[u32; 4]> = None;
        for left in (0..w).step_by(side as usize) {
            let wide = side.min(w - left);
            let (from, to) = (left as usize * 4, (left + wide) as usize * 4);
            if moving.iter().any(|at| before[at + from..at + to] != after[at + from..at + to]) {
                match &mut open {
                    Some(r) => r[2] += wide,
                    None => open = Some([left, top, wide, high]),
                }
            } else {
                out.extend(open.take());
            }
        }
        out.extend(open);
    }
    joined(out)
}

/// Rectangles with the same left and right edge below each other become one.
fn joined(all: Vec<[u32; 4]>) -> Vec<[u32; 4]> {
    let mut out: Vec<[u32; 4]> = Vec::with_capacity(all.len());
    for r in all {
        match out.iter_mut().rev().find(|o| o[0] == r[0] && o[2] == r[2] && o[1] + o[3] == r[1]) {
            Some(above) => above[3] += r[3],
            None => out.push(r),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(points: &[[u32; 2]], [w, h]: [u32; 2]) -> Vec<u8> {
        let mut out = vec![0; (w * h * 4) as usize];
        for [x, y] in points {
            out[((y * w + x) * 4 + 2) as usize] = 9;
        }
        out
    }

    #[test]
    fn only_the_squares_that_differ() {
        let size = [100, 50];
        let before = with(&[], size);
        assert_eq!(changed(&before, &before, size, 16), [] as [[u32; 4]; 0]);
        assert_eq!(changed(&before, &with(&[[0, 0]], size), size, 16), [[0, 0, 16, 16]]);
        // The last column and the last row are narrower.
        assert_eq!(changed(&before, &with(&[[99, 49]], size), size, 16), [[96, 48, 4, 2]]);
        // Neighbours are one, also those below.
        let after = with(&[[17, 0], [33, 0], [20, 17], [40, 30], [80, 5]], size);
        assert_eq!(changed(&before, &after, size, 16), [[16, 0, 32, 32], [80, 0, 16, 16]]);
    }

    #[test]
    fn another_size_is_all_new_and_nonsense_is_nothing() {
        let size = [20, 10];
        let after = with(&[], size);
        assert_eq!(changed(&[], &after, size, 16), [[0, 0, 20, 10]]);
        assert_eq!(changed(&after, &after[4..], size, 16), [] as [[u32; 4]; 0]);
        assert_eq!(changed(&[], &[], [0, 0], 16), [] as [[u32; 4]; 0]);
    }

    #[test]
    fn everything_that_differs_is_inside() {
        let size = [90, 70];
        let mut seed = 5u32;
        let mut next = |n: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16) % n
        };
        for _ in 0..200 {
            let points: Vec<[u32; 2]> = (0..next(12)).map(|_| [next(90), next(70)]).collect();
            let (before, after) = (with(&[], size), with(&points, size));
            let found = changed(&before, &after, size, 16);
            for p in &points {
                let hits = found.iter().filter(|r| (0..2).all(|a| p[a] >= r[a] && p[a] < r[a] + r[a + 2])).count();
                assert_eq!(hits, 1, "{p:?} {found:?}");
            }
        }
    }
}
