//! What takes long the first time, done before anybody looks.
//!
//! A graphics driver translates a shader when something is drawn with it for the first time, and OBS
//! stands still meanwhile, up to a twentieth of a second for each on a busy computer. So one small
//! picture of every kind is drawn and thrown away while OBS is still starting.

use streamchat_draw::{Batch, Format, Frame, Glass, Kind, Lens, Load, Quad, Tex};

use crate::obs::Graphics;
use crate::paint::Painter;
use crate::sys;

const SIDE: u32 = 64;

/// UI thread, before OBS loads the scenes.
pub fn prepare_graphics() {
    let _graphics = Graphics::enter();
    // Like the canvas of OBS: the painter asks what it is drawing to.
    // SAFETY: with the graphics context; destroyed below.
    let canvas = unsafe { sys::gs_texrender_create(sys::GS_BGRA, sys::GS_ZS_NONE) };
    if canvas.is_null() {
        return;
    }
    let mut painter = Painter::new();
    for frame in pictures() {
        painter.load(&frame.loads);
        painter.draw(&frame);
        // SAFETY: a live object. What is begun is ended, which puts back what was drawn to before.
        unsafe {
            sys::gs_texrender_reset(canvas);
            if sys::gs_texrender_begin(canvas, SIDE, SIDE) {
                sys::gs_ortho(0.0, SIDE as f32, 0.0, SIDE as f32, -100.0, 100.0);
                painter.show(frame.size);
                sys::gs_texrender_end(canvas);
            }
        }
    }
    // SAFETY: made above, and not used after this.
    unsafe { sys::gs_texrender_destroy(canvas) };
}

/// A box, a letter and an emote on frosted glass; the same through a lens; and through one that glows.
fn pictures() -> [Frame; 3] {
    let (letters, emotes) = (Tex(1), Tex(2));
    let texture = |tex, format: Format| {
        let bytes = vec![255; (SIDE * SIDE) as usize * format.bytes()];
        [Load::New { tex, format, size: [SIDE; 2] }, Load::Part { tex, at: [0; 2], size: [SIDE; 2], bytes }]
    };
    let quad = |kind, x| Quad { kind, uv: [0.0, 0.0, 1.0, 1.0], ..Quad::shape(x, 32.0, [8.0; 2], 1.0) };
    let batch = |end| Batch { end, mask: Some(letters), image: Some(emotes), ..Batch::default() };
    let plain = Frame {
        size: [SIDE; 2],
        quads: vec![quad(Kind::Fill, 12.0), quad(Kind::Mask, 32.0), quad(Kind::Picture, 52.0)],
        batches: vec![batch(3)],
        ..Frame::default()
    };
    let lens = |glow| Some(Lens { glow, ..Lens::default() });
    [
        Frame {
            loads: [texture(letters, Format::Mask), texture(emotes, Format::Image)].concat(),
            glass: Glass { sigma: 6.0, quads: vec![quad(Kind::Fill, 32.0)], batches: vec![batch(1)] },
            ..plain.clone()
        },
        Frame { lens: lens(0.0), ..plain.clone() },
        Frame { lens: lens(1.0), ..plain },
    ]
}

#[cfg(test)]
mod tests {
    use streamchat_draw::soft::Soft;

    use super::*;

    #[test]
    fn the_pictures_have_everything_in_them() {
        let mut soft = Soft::default();
        for frame in pictures() {
            let picture = soft.draw(&frame);
            // The middle of the box, of the letter and of the emote.
            for x in [12, 32, 52] {
                let alpha = picture.pixels[(32 * SIDE + x) as usize * 4 + 3];
                assert!(alpha > 200, "{alpha} at {x} with {:?}", frame.lens);
            }
        }
    }
}
