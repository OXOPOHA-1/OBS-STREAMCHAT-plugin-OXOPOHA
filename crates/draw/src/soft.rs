//! Drawing a [`Frame`] with nothing but the processor.
//!
//! For previews, for the window over the game and for tests, where no graphics card is at hand or
//! asking one would take longer than the work itself. Most of a chat is letters at whole pixels
//! and unturned boxes; those go through integer arithmetic only, everything else is worked out
//! pixel by pixel as the rules in [`crate`] say.
//!
//! Where those rules leave a choice:
//! * `aa` is measured across the edge: a box squeezed from the side has equally smooth edges all
//!   around.
//! * The colour of a picture is multiplied by the premultiplied tint, so an alpha of one half
//!   makes it half transparent.
//! * `g` lies between all four corners (`mix(mix(a, b, u), mix(c, d, u), v)`), not on triangles.
//! * A quad whose corners fit no plane is drawn as the triangles 0 1 2 and 1 3 2.
//! * A `bend` larger than fits is made smaller.
//! * A hexagon has one corner at the top and one at the bottom, the others at half the height.
//! * The pointer of a bubble goes on into the body behind its base, as wide as the base: no ring
//!   crosses the opening and nothing shows where both meet.
//! * A clip rectangle that is not at whole pixels decides by the centres of the pixels.
//!
//! What a lens does in detail is written down in `soft/lens.rs`, frosted glass in `soft/glass.rs`.

mod blend;
mod blur;
mod cover;
mod form;
mod four;
mod glass;
mod ground;
mod lens;
mod page;
mod texels;
mod track;

pub use glass::Backdrop;
pub use ground::Ground;

use crate::{Batch, Frame, Load, Quad};

/// A finished picture.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Picture {
    pub size: [u32; 2],
    /// Red, green, blue, alpha, premultiplied, row by row from the top. A colour may be larger than
    /// the alpha: that part is light which is added to whatever is behind the picture.
    pub pixels: Vec<u8>,
}

/// The renderer. Keeps the textures from frame to frame.
pub struct Soft {
    shelf: texels::Shelf,
    bell: cover::Bell,
    scratch: page::Scratch,
    lens: lens::Work,
    picture: Picture,
    /// The picture before the lens.
    plain: Vec<u8>,
    /// Where there is glass.
    panes: Vec<u8>,
}

impl Default for Soft {
    fn default() -> Soft {
        Soft::new()
    }
}

impl Soft {
    pub fn new() -> Soft {
        Soft {
            shelf: Default::default(),
            bell: cover::Bell::new(),
            scratch: Default::default(),
            lens: Default::default(),
            picture: Picture::default(),
            plain: Vec::new(),
            panes: Vec::new(),
        }
    }

    /// Changes the textures: for frames that are not drawn. [`Soft::draw`] does it by itself.
    pub fn load(&mut self, loads: &[Load]) {
        for load in loads {
            self.shelf.load(load);
        }
    }

    /// Draws a frame into an empty picture.
    pub fn draw(&mut self, frame: &Frame) -> &Picture {
        self.load(&frame.loads);
        self.scratch.prepare(frame);
        let mut target = std::mem::take(if frame.lens.is_some() { &mut self.plain } else { &mut self.picture.pixels });
        self.paint(&mut target, frame, &frame.quads, &frame.batches);
        self.picture.size = frame.size;
        if let Some(lens) = &frame.lens {
            let shown = &mut self.picture.pixels;
            shown.resize(target.len(), 0);
            self.lens.apply(lens, frame.size, target.as_chunks().0, shown.as_chunks_mut().0);
            self.plain = target;
        } else {
            self.picture.pixels = target;
        }
        &self.picture
    }

    /// Draws a frame in front of something, with everything that shows only then: its frosted
    /// glass. `out` becomes the whole of it: red, green, blue, 255.
    pub fn draw_over(&mut self, frame: &Frame, behind: &mut Backdrop, out: &mut Vec<u8>) {
        self.draw(frame);
        let glass = &frame.glass;
        if glass.is_empty() || frame.lens.is_some() {
            behind.under(&self.picture, None, out);
            return;
        }
        let mut panes = std::mem::take(&mut self.panes);
        self.paint(&mut panes, frame, &glass.quads, &glass.batches);
        behind.under(&self.picture, Some((&panes, glass.sigma)), out);
        self.panes = panes;
    }

    /// Paints these quads into an empty picture.
    fn paint(&mut self, pixels: &mut Vec<u8>, frame: &Frame, quads: &[Quad], batches: &[Batch]) {
        pixels.clear();
        pixels.resize(frame.size[0] as usize * frame.size[1] as usize * 4, 0);
        for batch in batches {
            let last = (batch.end as usize).min(quads.len());
            let Some(quads) = quads.get(batch.first as usize..last) else { continue };
            let pixels = pixels.as_chunks_mut().0;
            let mut page = page::Page::new(pixels, frame, batch, &self.shelf, &self.bell, &mut self.scratch);
            for quad in quads {
                page.quad(quad);
            }
        }
    }

    /// The picture drawn last.
    pub fn picture(&self) -> &Picture {
        &self.picture
    }
}
