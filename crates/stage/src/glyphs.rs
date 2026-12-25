//! Drawn letters and signs, kept for as long as there is room.

use std::collections::HashMap;

use streamchat_draw::{Format, Kind, Plane, Quad, Tex};
use streamchat_text::{FaceId, Fonts, Look, Picture, marks::Mark};

use crate::atlas::{Atlas, Cell, Rim};
use crate::card::{Part, Skin};
use crate::colors::Rgba;
use crate::pen::Pen;

/// A drawn letter and how to put it down.
#[derive(Clone, Copy, Debug)]
pub struct Stamp {
    pub tex: Tex,
    /// Left, top, right, bottom in the texture, with the empty pixels around it.
    uv: [f32; 4],
    /// The same rectangle seen from the pen, in pixels.
    on: [f32; 4],
    pub colored: bool,
}

impl Stamp {
    /// A quad that shows it with the pen at `x`, `y`.
    pub fn at(&self, x: f32, y: f32) -> Quad {
        let [l, t, r, b] = self.on;
        let half = [(r - l) / 2.0, (b - t) / 2.0];
        let kind = if self.colored { Kind::Picture } else { Kind::Mask };
        // The shape is a little larger than the quad: nothing is cut off at the edge.
        let quad = Quad {
            uv: self.uv,
            on: [-half[0], -half[1], half[0], half[1]],
            half: [half[0] + 2.0, half[1] + 2.0],
            kind,
            ..Quad::default()
        };
        quad.spread(x + l + half[0], y + t + half[1])
    }

    /// The middle and half the size of the drawing, seen from the pen.
    pub fn middle(&self) -> [f32; 4] {
        let [l, t, r, b] = self.on;
        [(l + r) / 2.0, (t + b) / 2.0, (r - l) / 2.0, (b - t) / 2.0]
    }

    /// Puts it down with its middle at `at`: `big` times as large as it was drawn, turned by
    /// `turn` degrees, `thin` as wide as that would be.
    pub fn put(&self, at: [f32; 2], big: f32, turn: f32, thin: f32, tint: Rgba, pen: &mut Pen<'_>) {
        let [x, y, ..] = self.middle();
        let mut q = self.at(-x, -y);
        q.tint = tint;
        let way = Plane::scale(big * thin, big).then(&Plane::turn(turn)).then(&Plane::shift(at[0], at[1]));
        let skin = if self.colored { Skin::Image(self.tex) } else { Skin::Mask(self.tex) };
        pen.show(q.moved(&way), skin, Part::Layer);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    Letter { face: FaceId, id: u32, sub: u8, look: Look },
    Sign { name: &'static str, px: u32, colored: bool },
}

/// More drawn letters than this many bytes, and all of them are forgotten: somebody is trying out
/// sizes in the editor.
const PLENTY: usize = 16 << 20;

#[derive(Default)]
pub struct Glyphs {
    known: HashMap<Key, Option<(Cell, Stamp)>>,
    /// Changes when everything was forgotten: whoever kept a [`Stamp`] needs a new one.
    pub epoch: u32,
}

impl Glyphs {
    pub fn letter(
        &mut self,
        fonts: &mut Fonts,
        atlas: &mut Atlas,
        face: FaceId,
        id: u32,
        sub: u8,
        look: Look,
    ) -> Option<Stamp> {
        self.get(atlas, Key::Letter { face, id, sub, look }, || fonts.draw(face, id, sub, look))
    }

    /// A sign `px` pixels high, its upper left corner where the pen is.
    pub fn sign(
        &mut self,
        fonts: &mut Fonts,
        atlas: &mut Atlas,
        mark: &'static Mark,
        px: u32,
        colored: bool,
    ) -> Option<Stamp> {
        self.get(atlas, Key::Sign { name: mark.name, px, colored }, || fonts.sign(mark, px, colored))
    }

    fn get(&mut self, atlas: &mut Atlas, key: Key, draw: impl FnOnce() -> Option<Picture>) -> Option<Stamp> {
        if let Some(known) = self.known.get(&key) {
            return known.map(|k| k.1);
        }
        let made = draw().and_then(|p| {
            let format = if p.colored { Format::Image } else { Format::Mask };
            let cell = atlas.put(format, p.size, &p.bytes, Rim::Clear)?;
            let (tex, [l, t, r, b]) = atlas.look_up(cell)?;
            let [w, h] = p.size.map(|v| v as f32);
            let one = [(r - l) / w, (b - t) / h];
            let z = p.zoom as f32;
            let at = p.at.map(|v| v as f32);
            let stamp = Stamp {
                tex,
                uv: [l - one[0], t - one[1], r + one[0], b + one[1]],
                on: [at[0] - z, at[1] - z, at[0] + (w + 1.0) * z, at[1] + (h + 1.0) * z],
                colored: p.colored,
            };
            Some((cell, stamp))
        });
        self.known.insert(key, made);
        made.map(|m| m.1)
    }

    pub fn too_many(&self, atlas: &Atlas) -> bool {
        atlas.bytes(Format::Mask) > PLENTY
    }

    pub fn forget(&mut self, atlas: &mut Atlas) {
        for (cell, _) in self.known.drain().filter_map(|(_, made)| made) {
            atlas.free(cell);
        }
        self.epoch += 1;
    }

    /// The textures are gone, and with them every drawn letter.
    pub fn lost(&mut self) {
        self.known.clear();
        self.epoch += 1;
    }
}
