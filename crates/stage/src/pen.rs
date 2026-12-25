//! Writes a picture down: quads in the order they are painted, collected into batches that need
//! the same textures.

use streamchat_draw::{Batch, Frame, Quad, Tex};

use crate::atlas::Atlas;
use crate::card::{Part, Skin};
use crate::chat::Now;
use crate::pictures::{PictureId, Pictures};

/// What a quad belongs to, for the editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Owner {
    /// A message in the chat, by its key.
    Message(u64),
    Combo(u64),
    Spot,
    /// One of the design's layers.
    Layer(usize),
    /// The box behind the whole chat.
    Panel,
    Nobody,
}

pub struct Pen<'a> {
    pub frame: &'a mut Frame,
    pub atlas: &'a Atlas,
    pub pictures: &'a Pictures,
    pub now: Now,
    /// Quads that begin to be drawn from here on fade out towards the edges of the picture…
    pub fade: bool,
    /// …and are cut off here.
    pub clip: Option<[f32; 4]>,
    pub owner: Owner,
    /// Who each quad belongs to, when somebody wants to know.
    pub tags: Option<&'a mut Vec<(Owner, Part)>>,
}

impl Pen<'_> {
    pub fn put(&mut self, quad: Quad, mask: Option<Tex>, image: Option<Tex>, part: Part) {
        let batch = Batch { mask, image, fade: self.fade, clip: self.clip, ..Batch::default() };
        add(&mut self.frame.quads, &mut self.frame.batches, quad, batch);
        if let Some(tags) = &mut self.tags {
            tags.push((self.owner, part));
        }
    }

    /// A pane that puts what is behind it out of focus.
    fn pane(&mut self, quad: Quad, sigma: f32) {
        let glass = &mut self.frame.glass;
        glass.sigma = glass.sigma.max(sigma);
        let batch = Batch { fade: self.fade, clip: self.clip, ..Batch::default() };
        add(&mut glass.quads, &mut glass.batches, quad, batch);
    }

    /// Whatever a sprite shows: finds its texture and puts it down.
    pub fn show(&mut self, mut quad: Quad, skin: Skin, part: Part) {
        match skin {
            Skin::None => self.put(quad, None, None, part),
            Skin::Glass(sigma) => self.pane(quad, sigma),
            Skin::Mask(tex) => self.put(quad, Some(tex), None, part),
            Skin::Image(tex) => self.put(quad, None, Some(tex), part),
            Skin::Film(id) => {
                let Some((tex, [l, t, r, b])) = self.pictures.frame(id, self.now, self.atlas) else { return };
                let uv = quad.uv;
                quad.uv = [l + uv[0] * (r - l), t + uv[1] * (b - t), l + uv[2] * (r - l), t + uv[3] * (b - t)];
                self.put(quad, None, Some(tex), part);
            }
        }
    }

    pub fn is_here(&self, id: PictureId) -> bool {
        self.pictures.is_here(id)
    }

    /// Whether any of it can be seen in the picture.
    pub fn sees(&self, [l, t, r, b]: [f32; 4]) -> bool {
        let [w, h] = self.frame.size.map(|v| v as f32);
        let [cl, ct, cr, cb] = self.clip.unwrap_or([0.0, 0.0, w, h]);
        r > cl.max(0.0) && b > ct.max(0.0) && l < cr.min(w) && t < cb.min(h)
    }
}

/// Adds a quad to the last batch if that needs nothing else, or begins a new one.
fn add(quads: &mut Vec<Quad>, batches: &mut Vec<Batch>, quad: Quad, need: Batch) {
    let next = quads.len() as u32;
    let fits = |b: &Batch| {
        let same = |have: Option<Tex>, need: Option<Tex>| have.is_none() || need.is_none() || have == need;
        b.fade == need.fade && b.clip == need.clip && same(b.mask, need.mask) && same(b.image, need.image)
    };
    match batches.last_mut().filter(|b| fits(b)) {
        Some(b) => {
            b.end = next + 1;
            b.mask = b.mask.or(need.mask);
            b.image = b.image.or(need.image);
        }
        None => batches.push(Batch { first: next, end: next + 1, ..need }),
    }
    quads.push(quad);
}
