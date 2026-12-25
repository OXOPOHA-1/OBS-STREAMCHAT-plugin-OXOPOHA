//! The newest picture of the chat, between the thread that paints it and the one the window
//! belongs to, and how it is put into the window.

use std::ops::Range;

use streamchat_draw::soft::Picture;
use streamchat_show::changed;

/// Left, top, right and bottom of a part of a picture, in pixels.
pub type Area = [u32; 4];

/// Pictures are compared in squares of this side.
const SIDE: u32 = 16;

#[derive(Default)]
pub struct Canvas {
    picture: Picture,
    /// What is different since somebody looked last.
    news: Option<Area>,
}

impl Canvas {
    /// Takes over a picture. False if it looks like the one before.
    pub fn take(&mut self, new: &Picture) -> bool {
        let Picture { size, pixels } = new;
        if *size != self.picture.size || pixels.len() != self.picture.pixels.len() {
            self.picture.clone_from(new);
            self.news = Some([0, 0, size[0], size[1]]);
            return true;
        }
        let parts = changed(&self.picture.pixels, pixels, *size, SIDE);
        for [x, y, w, h] in &parts {
            self.copy(pixels, [*x, *y, x + w, y + h]);
        }
        !parts.is_empty()
    }

    /// Takes over these parts of a picture; the rest of it counts for nothing.
    pub fn take_parts(&mut self, new: &Picture, parts: &[Area]) {
        if new.size == self.picture.size && new.pixels.len() == self.picture.pixels.len() {
            parts.iter().for_each(|part| self.copy(&new.pixels, *part));
        }
    }

    fn copy(&mut self, pixels: &[u8], part: Area) {
        let [left, top, right, bottom] = part;
        let row = self.picture.size[0] as usize * 4;
        for line in top..bottom {
            let from = line as usize * row + left as usize * 4;
            let to = from + (right - left) as usize * 4;
            self.picture.pixels[from..to].copy_from_slice(&pixels[from..to]);
        }
        self.news = joined(self.news, Some(part));
    }

    pub fn picture(&self) -> &Picture {
        &self.picture
    }

    pub fn take_news(&mut self) -> Option<Area> {
        self.news.take()
    }

    /// Whether there is nothing at all to be seen on it. `news`: what has just changed. Most of the
    /// time it is enough to look there.
    pub fn is_blank(&self, news: Area) -> bool {
        let empty = |bytes: &[u8]| bytes.chunks(64).all(|c| c.iter().fold(0, |all, v| all | v) == 0);
        let [left, top, right, bottom] = news.map(|v| v as usize);
        let row = self.picture.size[0] as usize;
        let part = |y| self.picture.pixels.get((y * row + left) * 4..(y * row + right) * 4).unwrap_or_default();
        (top..bottom).all(|y| empty(part(y))) && empty(&self.picture.pixels)
    }
}

/// The smallest area with both of them in it.
pub fn joined(a: Option<Area>, b: Option<Area>) -> Option<Area> {
    match (a, b) {
        (Some(a), Some(b)) => Some([a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]),
        (a, b) => a.or(b),
    }
}

/// Puts a part of these pictures, one over the other, where Windows reads it: blue comes first
/// there. A picture of another size than `out` counts as empty.
pub fn put(pictures: &[&Picture], [w, h]: [u32; 2], area: Area, out: &mut [u8]) {
    let whole = w as usize * h as usize * 4;
    let fits = |p: &&&Picture| p.size == [w, h] && p.pixels.len() == whole;
    let [left, top, right, bottom] = [area[0].min(w), area[1].min(h), area[2].min(w), area[3].min(h)];
    if out.len() != whole || left >= right {
        return;
    }
    for y in top..bottom {
        let line = (y as usize * w as usize + left as usize) * 4;
        let line = line..line + (right - left) as usize * 4;
        let out = out[line.clone()].as_chunks_mut::<4>().0;
        let mut pictures = pictures.iter().filter(fits);
        match pictures.next() {
            Some(lowest) => out.iter_mut().zip(row(lowest, &line)).for_each(|(o, p)| *o = p.to_le_bytes()),
            None => out.fill([0; 4]),
        }
        for picture in pictures {
            let both = out.iter_mut().zip(row(picture, &line));
            both.for_each(|(o, p)| *o = over(p, u32::from_le_bytes(*o)).to_le_bytes());
        }
    }
}

/// The pixels of a part of a picture with blue in the place of red.
fn row<'a>(p: &'a Picture, line: &Range<usize>) -> impl Iterator<Item = u32> + 'a {
    let blue_first = |p: u32| p & 0xFF00_FF00 | (p >> 16) & 0xFF | (p & 0xFF) << 16;
    p.pixels[line.clone()].as_chunks().0.iter().map(move |p| blue_first(u32::from_le_bytes(*p)))
}

/// `front` in front of `back`; the colours of both are premultiplied.
fn over(front: u32, back: u32) -> u32 {
    let left = 255 - (front >> 24);
    if left == 255 && front == 0 {
        return back;
    }
    // Two channels at a time: what is left of the one behind, divided by 255 and rounded.
    let part = |v: u32| {
        let v = (v & 0x00FF_00FF) * left + 0x0080_0080;
        ((v + ((v >> 8) & 0x00FF_00FF)) >> 8) & 0x00FF_00FF
    };
    let back = part(back) | part(back >> 8) << 8;
    let (front, back) = (front.to_le_bytes(), back.to_le_bytes());
    u32::from_le_bytes(std::array::from_fn(|i| front[i].saturating_add(back[i])))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture([w, h]: [u32; 2], pixel: impl Fn(u32, u32) -> [u8; 4]) -> Picture {
        let pixels = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).flat_map(|(x, y)| pixel(x, y)).collect();
        Picture { size: [w, h], pixels }
    }

    #[test]
    fn it_remembers_what_nobody_has_seen_yet() {
        let size = [100, 80];
        let plain = picture(size, |_, _| [0; 4]);
        let mut canvas = Canvas::default();
        assert!(canvas.is_blank([0; 4]));
        assert!(canvas.take(&plain));
        assert_eq!(canvas.take_news(), Some([0, 0, 100, 80]));
        assert!(canvas.is_blank([0, 0, 100, 80]));
        assert!(!canvas.take(&plain));
        assert_eq!(canvas.take_news(), None);

        let dot = |at: [u32; 2]| picture(size, move |x, y| [if [x, y] == at { 9 } else { 0 }; 4]);
        assert!(canvas.take(&dot([20, 20])));
        assert!(canvas.take(&dot([70, 50])));
        assert_eq!(canvas.picture(), &dot([70, 50]));
        // Also when it is not where something has changed.
        assert!(!canvas.is_blank([64, 48, 80, 64]) && !canvas.is_blank([0, 0, 10, 10]));
        assert!(canvas.take(&dot([99, 79])) && !canvas.is_blank([99, 79, 100, 80]), "the very last pixel");
        assert!(canvas.take(&dot([70, 50])));
        assert_eq!(canvas.take_news(), Some([16, 16, 100, 80]), "the old dots are gone, the new one is there");

        assert!(canvas.take(&picture([10, 10], |_, _| [0; 4])));
        assert_eq!(canvas.take_news(), Some([0, 0, 10, 10]));
    }

    #[test]
    fn of_a_picture_made_in_parts_only_these_count() {
        let size = [100, 80];
        let mut canvas = Canvas::default();
        canvas.take(&picture(size, |x, y| [x as u8, y as u8, 0, 255]));
        canvas.take_news();
        let part = picture(size, |_, _| [7; 4]);
        canvas.take_parts(&part, &[[10, 20, 14, 22], [90, 79, 100, 80]]);
        assert_eq!(canvas.take_news(), Some([10, 20, 100, 80]));
        let inside = |x, y| (10..14).contains(&x) && (20..22).contains(&y) || (90..100).contains(&x) && y == 79;
        let wanted = picture(size, |x, y| if inside(x, y) { [7; 4] } else { [x as u8, y as u8, 0, 255] });
        assert_eq!(canvas.picture(), &wanted);
        // One of another size has nothing to say.
        canvas.take_parts(&picture([50, 80], |_, _| [9; 4]), &[[0, 0, 50, 80]]);
        assert_eq!((canvas.take_news(), canvas.picture()), (None, &wanted));
    }

    #[test]
    fn windows_wants_blue_first() {
        let chat = picture([3, 2], |x, y| [10 + x as u8, 20 + y as u8, 30, 40]);
        let mut out = vec![7; 24];
        put(&[&chat], [3, 2], [1, 0, 3, 1], &mut out);
        assert_eq!(out[..12], [7, 7, 7, 7, 30, 20, 11, 40, 30, 20, 12, 40]);
        assert_eq!(out[12..], [7; 12], "only the part that was asked for");
        // More than there is.
        put(&[&chat], [3, 2], [0, 0, 99, 99], &mut out);
        assert_eq!(out[20..], [30, 21, 12, 40]);
    }

    #[test]
    fn what_is_in_front_covers_the_rest_as_much_as_it_is_opaque() {
        let exact = |f: u8, a: u8, b: u8| (f64::from(f) + f64::from(b) * f64::from(255 - a) / 255.0).min(255.0);
        for a in (0..=255u8).step_by(5) {
            for b in (0..=255u8).step_by(3) {
                let f = a / 2;
                let (back, front) =
                    (picture([1, 1], |_, _| [b, 255 - b, b / 2, b]), picture([1, 1], |_, _| [f, 0, f, a]));
                let mut out = vec![0; 4];
                put(&[&back, &front], [1, 1], [0, 0, 1, 1], &mut out);
                let wanted = [exact(f, a, b / 2), exact(0, a, 255 - b), exact(f, a, b), exact(a, a, b)];
                for (got, wanted) in out.iter().zip(wanted) {
                    assert!((f64::from(*got) - wanted).abs() <= 0.51, "{a} {b}: {out:?} {wanted}");
                }
            }
        }
        // Light that is only added stays, and does not run over.
        let (light, front) = (picture([1, 1], |_, _| [250, 200, 9, 0]), picture([1, 1], |_, _| [20, 20, 20, 0]));
        let mut out = vec![0; 4];
        put(&[&light, &front], [1, 1], [0, 0, 1, 1], &mut out);
        assert_eq!(out, [29, 220, 255, 0]);
        // Three of them.
        let solid = picture([1, 1], |_, _| [1, 2, 3, 255]);
        put(&[&light, &solid, &front], [1, 1], [0, 0, 1, 1], &mut out);
        assert_eq!(out, [23, 22, 21, 255]);
    }

    #[test]
    fn a_picture_of_another_size_does_not_count() {
        let (small, front) = (picture([2, 2], |_, _| [9; 4]), picture([3, 3], |_, _| [1, 2, 3, 4]));
        let mut out = vec![7; 36];
        put(&[&small, &front], [3, 3], [0, 0, 3, 3], &mut out);
        assert_eq!(out[..4], [3, 2, 1, 4]);
        put(&[&small], [3, 3], [0, 0, 3, 3], &mut out);
        assert_eq!(out, [0; 36]);
        // A window without a size.
        put(&[&small], [0, 0], [0, 0, 1, 1], &mut []);
    }
}
