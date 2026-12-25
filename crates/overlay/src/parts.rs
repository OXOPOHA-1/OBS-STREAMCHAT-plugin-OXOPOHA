//! Which parts of the window have to be painted again, told from what its pictures consist of.
//!
//! Most of the time nothing moves in a chat but an emote or two. Painting every letter again for
//! them, sixty times in a second, would cost a game more than everything else here together.

use streamchat_draw::{Batch, Frame, Kind, Load, Quad, Tex};

use crate::canvas::{Area, joined};

/// If there are more parts than this, they are painted as one.
const MOST: usize = 8;
/// Parts that are not further away from each other than this become one, in pixels.
const NEAR: u32 = 8;
/// From here on the window is painted as a whole, in hundredths of it.
const MUCH: u64 = 60;

/// The last picture, as it was written down.
#[derive(Default)]
pub struct Last {
    /// Nothing: there was none.
    frame: Option<Frame>,
    /// The textures that have changed since.
    touched: Vec<Tex>,
}

/// A quad and what it is painted with.
#[derive(Clone, Copy)]
struct Piece<'a> {
    quad: &'a Quad,
    batch: &'a Batch,
}

fn pieces(frame: &Frame) -> Vec<Piece<'_>> {
    let of = |batch| quads(frame, batch).iter().map(move |quad| Piece { quad, batch });
    frame.batches.iter().flat_map(of).collect()
}

fn quads<'a>(frame: &'a Frame, batch: &Batch) -> &'a [Quad] {
    let last = (batch.end as usize).min(frame.quads.len());
    frame.quads.get(batch.first as usize..last).unwrap_or_default()
}

impl Piece<'_> {
    fn texture(&self) -> Option<Tex> {
        match self.quad.kind {
            Kind::Mask => self.batch.mask,
            Kind::Picture => self.batch.image,
            _ => None,
        }
    }

    fn looks_like(&self, other: &Piece<'_>) -> bool {
        self.quad == other.quad
            && self.texture() == other.texture()
            && (self.batch.fade, self.batch.clip) == (other.batch.fade, other.batch.clip)
    }

    /// Which pixels it may change.
    fn area(&self, size: [u32; 2]) -> Area {
        let [l, t, r, b] = within(self.quad.bounds(), self.batch.clip);
        let [w, h] = size;
        [(l.floor() as u32).min(w), (t.floor() as u32).min(h), (r.ceil() as u32).min(w), (b.ceil() as u32).min(h)]
    }
}

fn within([l, t, r, b]: [f32; 4], clip: Option<[f32; 4]>) -> [f32; 4] {
    clip.map_or([l, t, r, b], |c| [l.max(c[0]), t.max(c[1]), r.min(c[2]), b.min(c[3])])
}

impl Last {
    pub fn touch(&mut self, loads: &[Load]) {
        for load in loads {
            let (Load::New { tex, .. } | Load::Part { tex, .. } | Load::Drop(tex)) = load;
            if !self.touched.contains(tex) {
                self.touched.push(*tex);
            }
        }
    }

    /// The parts of this picture that may look different from the last one. None of them touches
    /// another. Nothing: all of it.
    pub fn compare(&mut self, frame: &Frame) -> Option<Vec<Area>> {
        self.touch(&frame.loads);
        let last = self.frame.as_ref()?;
        let touched = |tex: Option<Tex>| tex.is_some_and(|t| self.touched.contains(&t));
        let alike = (last.size, last.fade, last.ramps) == (frame.size, frame.fade, frame.ramps);
        // A lens takes the pixels of the picture from anywhere.
        if !alike || last.lens.is_some() || frame.lens.is_some() || touched(frame.ramps) {
            return None;
        }
        let same = |(a, b): &(&Piece<'_>, &Piece<'_>)| a.looks_like(b) && !touched(b.texture());
        let (old, new) = (pieces(last), pieces(frame));
        let mut parts = Parts { size: frame.size, all: Vec::new() };
        if old.len() == new.len() {
            for (a, b) in old.iter().zip(&new).filter(|both| !same(both)) {
                parts.add(a.area(frame.size));
                parts.add(b.area(frame.size));
            }
        } else {
            // Something has come or gone. What lies below it and above it is the same.
            let below = old.iter().zip(&new).take_while(same).count();
            let (old, new) = (&old[below..], &new[below..]);
            let above = old.iter().rev().zip(new.iter().rev()).take_while(same).count();
            for piece in old[..old.len() - above].iter().chain(&new[..new.len() - above]) {
                parts.add(piece.area(frame.size));
            }
        }
        parts.few()
    }

    /// This is the last picture now. Its buffers change places with the ones that are kept.
    pub fn keep(&mut self, frame: &mut Frame) {
        let last = self.frame.get_or_insert_default();
        (last.size, last.fade) = (frame.size, frame.fade);
        (last.ramps, last.lens) = (frame.ramps, frame.lens);
        std::mem::swap(&mut last.quads, &mut frame.quads);
        std::mem::swap(&mut last.batches, &mut frame.batches);
        self.touched.clear();
    }
}

struct Parts {
    size: [u32; 2],
    all: Vec<Area>,
}

impl Parts {
    fn add(&mut self, mut part: Area) {
        if part[0] >= part[2] || part[1] >= part[3] {
            return;
        }
        let near = |a: &Area, b: &Area| {
            (0..2).all(|i| a[i] <= b[i + 2].saturating_add(NEAR) && b[i] <= a[i + 2].saturating_add(NEAR))
        };
        while let Some(n) = self.all.iter().position(|p| near(p, &part)) {
            part = joined(Some(self.all.swap_remove(n)), Some(part)).unwrap_or(part);
        }
        self.all.push(part);
        if self.all.len() > MOST {
            let all = self.all.drain(..).map(Some).reduce(joined).flatten();
            self.all.extend(all);
        }
    }

    /// Nothing if it is so much that nothing is won.
    fn few(self) -> Option<Vec<Area>> {
        let much = |[l, t, r, b]: &Area| u64::from(r - l) * u64::from(b - t);
        let all = u64::from(self.size[0]) * u64::from(self.size[1]);
        (self.all.iter().map(much).sum::<u64>() * 100 <= all * MUCH).then_some(self.all)
    }
}

/// What has to be painted for these parts of a frame to be complete.
pub fn limited(frame: &Frame, parts: &[Area]) -> Vec<Batch> {
    let mut all = Vec::new();
    for part in parts {
        for batch in &frame.batches {
            let clip = within(part.map(|v| v as f32), batch.clip);
            let reaches = |q: &Quad| {
                let [l, t, r, b] = q.bounds();
                l < clip[2] && r > clip[0] && t < clip[3] && b > clip[1]
            };
            // Those that follow one another stay together.
            let mut first = batch.first;
            for run in quads(frame, batch).chunk_by(|a, b| reaches(a) == reaches(b)) {
                let end = first + run.len() as u32;
                if run.first().is_some_and(reaches) {
                    all.push(Batch { first, end, clip: Some(clip), ..batch.clone() });
                }
                first = end;
            }
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use streamchat_draw::Format;
    use streamchat_draw::soft::Soft;

    const SIZE: [u32; 2] = [200, 160];

    fn image(at: [f32; 2], uv: f32) -> Quad {
        let part = [uv, 0.0, uv + 0.25, 1.0];
        let quad = Quad { kind: Kind::Picture, uv: part, ..Quad::shape(0.0, 0.0, [12.0, 12.0], 0.0) };
        quad.shifted(at[0], at[1])
    }

    /// A card in two colours with letters and two pictures on it.
    fn frame() -> Frame {
        let card = Quad { tint: [40, 50, 160, 160], bend: 12.0, ..Quad::shape(100.0, 80.0, [90.0, 70.0], 1.0) };
        let glow = Quad { kind: Kind::Blur, line: 9.0, tint: [200, 30, 30, 120], ..card };
        let letter = |x: f32| Quad { kind: Kind::Mask, uv: [0.0, 0.0, 1.0, 1.0], ..image([x, 40.3], 0.0) };
        let quads =
            vec![glow, card, letter(30.0), letter(60.5), image([40.0, 100.0], 0.0), image([150.0, 110.0], 0.25)];
        let whole = Batch { first: 0, end: 6, mask: Some(Tex(2)), image: Some(Tex(1)), fade: true, clip: None };
        let clipped = Batch { first: 6, clip: Some([10.0, 10.5, 190.0, 118.0]), ..whole.clone() };
        let batches = vec![Batch { end: 4, ..whole.clone() }, Batch { first: 4, end: 6, ..clipped }];
        Frame { size: SIZE, quads, batches, fade: [30.0, 0.0, 0.0, 12.0], ..Frame::default() }
    }

    fn textures() -> Vec<Load> {
        let colours: Vec<u8> = (0..32 * 8).flat_map(|n: u32| [(n * 3) as u8 / 2, (n * 7) as u8 / 2, 90, 200]).collect();
        let forms: Vec<u8> = (0..64).map(|n: u32| (n * 37) as u8).collect();
        vec![
            Load::New { tex: Tex(1), format: Format::Image, size: [32, 8] },
            Load::Part { tex: Tex(1), at: [0, 0], size: [32, 8], bytes: colours },
            Load::New { tex: Tex(2), format: Format::Mask, size: [8, 8] },
            Load::Part { tex: Tex(2), at: [0, 0], size: [8, 8], bytes: forms },
        ]
    }

    /// What is seen after both, painting only the parts of the second one, and how much that was.
    #[track_caller]
    fn check(before: Frame, after: Frame) -> Option<u64> {
        let mut soft = Soft::new();
        soft.load(&textures());
        let mut picture = soft.draw(&before).pixels.clone();
        let mut last = Last::default();
        assert_eq!(last.compare(&before), None, "nothing is known yet");
        last.keep(&mut before.clone());
        let parts = last.compare(&after)?;
        let part = Frame { batches: limited(&after, &parts), ..after.clone() };
        let painted = soft.draw(&part).pixels.clone();
        let mut much = 0;
        for [l, t, r, b] in parts {
            for y in t..b {
                let row = ((y * SIZE[0] + l) * 4) as usize..((y * SIZE[0] + r) * 4) as usize;
                picture[row.clone()].copy_from_slice(&painted[row]);
            }
            much += u64::from(r - l) * u64::from(b - t);
        }
        let whole = &soft.draw(&after).pixels;
        let far = picture.iter().zip(whole).map(|(a, b)| a.abs_diff(*b)).max();
        assert!(far <= Some(1), "{far:?}");
        Some(much)
    }

    #[test]
    fn an_emote_that_moves_is_painted_alone() {
        let mut after = frame();
        after.quads[4] = image([40.0, 100.0], 0.5);
        assert_eq!(check(frame(), after.clone()), Some(24 * 24));
        // Both of them.
        after.quads[5] = image([150.0, 110.0], 0.75);
        // The second one reaches out of its clip.
        assert_eq!(check(frame(), after), Some(24 * 24 + 24 * 20));
        assert_eq!(check(frame(), frame()), Some(0));
    }

    #[test]
    fn what_comes_and_goes_leaves_the_rest_alone() {
        let mut fewer = frame();
        fewer.quads.remove(2);
        fewer.batches[0].end = 3;
        (fewer.batches[1].first, fewer.batches[1].end) = (3, 5);
        let letter = check(frame(), fewer.clone()).unwrap();
        assert!((24 * 24..=25 * 26).contains(&letter), "{letter}");
        assert_eq!(check(fewer, frame()), Some(letter));
        // Something that has moved: where it was, and where it is.
        let mut after = frame();
        after.quads[3] = after.quads[3].shifted(60.0, 90.0);
        assert!(check(frame(), after).unwrap() > 2 * 24 * 24);
        let nothing = Frame { quads: Vec::new(), batches: Vec::new(), ..frame() };
        assert_eq!(check(nothing.clone(), nothing.clone()), Some(0));
        assert_eq!(check(frame(), nothing), None, "the card is most of it");
    }

    #[test]
    fn everything_is_painted_when_everything_may_be_different() {
        let with = |change: fn(&mut Frame)| {
            let mut frame = frame();
            change(&mut frame);
            frame
        };
        for (what, after) in [
            ("size", with(|f| f.size = [201, 160])),
            ("fade", with(|f| f.fade[0] = 10.0)),
            ("ramps", with(|f| f.ramps = Some(Tex(3)))),
            ("lens", with(|f| f.lens = Some(Default::default()))),
            ("card", with(|f| f.quads[1].tint[3] = 161)),
        ] {
            let mut last = Last::default();
            last.keep(&mut frame());
            assert_eq!(last.compare(&after), None, "{what}");
        }
    }

    #[test]
    fn what_a_changed_texture_is_seen_on_is_painted_again() {
        let part = |tex| Load::Part { tex, at: [0, 0], size: [1, 1], bytes: vec![0; 4] };
        let mut last = Last::default();
        last.keep(&mut frame());
        // Changes that came without a picture count as well.
        last.touch(&[part(Tex(1))]);
        assert_eq!(last.compare(&frame()), Some(vec![[28, 88, 52, 112], [138, 98, 162, 118]]));
        last.keep(&mut frame());
        assert_eq!(last.compare(&frame()), Some(vec![]));
        // One that nothing is painted with.
        assert_eq!(last.compare(&Frame { loads: vec![part(Tex(9)), Load::Drop(Tex(8))], ..frame() }), Some(vec![]));
        let ramps = Frame { ramps: Some(Tex(3)), ..frame() };
        last.keep(&mut ramps.clone());
        assert_eq!(last.compare(&ramps), Some(vec![]));
        assert_eq!(last.compare(&Frame { loads: vec![part(Tex(3))], ..ramps }), None);
    }

    #[test]
    fn many_parts_become_one_and_nonsense_does_no_harm() {
        let mut parts = Parts { size: [1000, 1000], all: Vec::new() };
        for n in 0..8 {
            parts.add([n * 50, 0, n * 50 + 10, 10]);
        }
        parts.add([5, 5, 5, 90]);
        assert_eq!(parts.all.len(), 8);
        // One that is near two of them.
        parts.add([10, 0, 45, 20]);
        assert_eq!(parts.all.len(), 7);
        parts.add([500, 500, 510, 510]);
        parts.add([600, 500, 610, 510]);
        assert_eq!(parts.all, [[0, 0, 610, 510]]);

        for wrong in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1e30, 1e30] {
            let mut after = frame();
            after.quads[4] = image([wrong, wrong], 0.0);
            check(frame(), after);
        }
        let mut beyond = frame();
        beyond.batches[1].end = 90;
        beyond.batches.push(Batch { first: 700, end: 800, ..Batch::default() });
        beyond.batches.push(Batch { first: 3, end: 1, ..Batch::default() });
        assert_eq!(check(frame(), beyond), Some(0));
    }
}
