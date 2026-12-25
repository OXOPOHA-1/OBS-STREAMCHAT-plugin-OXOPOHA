//! For graphics cards that cannot draw a chat, or refuse to at the moment: the thread of the show
//! paints it with nothing but the processor, and the graphics card gets finished pixels.
//!
//! This takes many times longer than the [`Painter`](crate::paint::Painter), but it works wherever
//! OBS does. Only frosted glass is missing.

use std::ptr::{NonNull, null, null_mut};
use std::sync::{Arc, Mutex, MutexGuard};

use streamchat_draw::soft::Soft;
use streamchat_draw::{Frame, Load};
use streamchat_show::Screen;

use crate::sys;

/// Holds the newest picture until the graphics thread takes it.
#[derive(Clone, Default)]
pub struct Tray(Arc<Mutex<Slot>>);

#[derive(Default)]
struct Slot {
    pixels: Pixels,
    fresh: bool,
    /// Nobody wants pictures until the show begins anew.
    deaf: bool,
}

/// A picture: red, green, blue, alpha, premultiplied, row by row from the top.
#[derive(Default)]
pub struct Pixels {
    pub size: [u32; 2],
    pub bytes: Vec<u8>,
}

impl Tray {
    fn lock(&self) -> MutexGuard<'_, Slot> {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The end where the pictures go in: paints them, too.
    pub fn screen(&self) -> Box<dyn Screen> {
        Box::new(Hand { soft: Soft::new(), spare: Vec::new(), tray: self.clone() })
    }

    pub fn is_empty(&self) -> bool {
        !self.lock().fresh
    }

    /// Exchanges `into` for the newest picture, if there is one.
    pub fn take(&self, into: &mut Pixels) -> bool {
        let mut slot = self.lock();
        let fresh = std::mem::take(&mut slot.fresh);
        if fresh {
            std::mem::swap(into, &mut slot.pixels);
        }
        fresh
    }

    /// Nobody looks any more. Until the show begins anew nothing is painted.
    pub fn close(&self) {
        *self.lock() = Slot { deaf: true, ..Slot::default() };
    }
}

/// On the thread of the show.
struct Hand {
    soft: Soft,
    /// The memory of an older picture.
    spare: Vec<u8>,
    tray: Tray,
}

impl Screen for Hand {
    fn show(&mut self, frame: &mut Frame) -> bool {
        if !self.tray.lock().deaf {
            let picture = self.soft.draw(frame);
            self.spare.clear();
            self.spare.extend_from_slice(&picture.pixels);
            let mut slot = self.tray.lock();
            std::mem::swap(&mut slot.pixels.bytes, &mut self.spare);
            slot.pixels.size = picture.size;
            slot.fresh = !slot.deaf;
        }
        // Whoever takes it says when the next one is wanted.
        false
    }

    fn load(&mut self, loads: &mut Vec<Load>) -> bool {
        self.soft.load(loads);
        true
    }

    fn restart(&mut self) {
        self.soft = Soft::new();
        self.tray.lock().deaf = false;
    }
}

/// Where the graphics card keeps the picture that is shown.
pub trait Sheet: Default + Send {
    /// Takes over a picture. Needs the graphics context.
    fn put(&mut self, pixels: &Pixels) -> bool;
    /// Puts it into the scene. In `video_render`.
    fn show(&self);
}

/// A texture the processor can write to.
#[derive(Default)]
pub struct Texture {
    /// And its size.
    made: Option<(NonNull<sys::gs_texture_t>, [u32; 2])>,
    /// The log knows already that it does not work.
    failed: bool,
}

// SAFETY: a handle of libobs, which may be used from any thread that has the graphics context.
unsafe impl Send for Texture {}

impl Texture {
    /// Needs the graphics context.
    fn free(&mut self) {
        if let Some((texture, _)) = self.made.take() {
            // SAFETY: ours, and not used after this.
            unsafe { sys::gs_texture_destroy(texture.as_ptr()) };
        }
    }

    /// The texture for pictures of this size.
    fn of_size(&mut self, size: [u32; 2]) -> Option<NonNull<sys::gs_texture_t>> {
        if self.made.is_some_and(|(_, made)| made != size) {
            self.free();
        }
        if self.made.is_none() {
            // SAFETY: without data the texture is only made.
            let new = unsafe { sys::gs_texture_create(size[0], size[1], sys::GS_RGBA, 1, null(), sys::GS_DYNAMIC) };
            self.made = NonNull::new(new).map(|new| (new, size));
        }
        self.made.map(|(texture, _)| texture)
    }
}

impl Sheet for Texture {
    fn put(&mut self, pixels: &Pixels) -> bool {
        let [w, h] = pixels.size;
        let row = w as usize * 4;
        if row == 0 || h == 0 || pixels.bytes.len() < row * h as usize {
            return false;
        }
        let (mut to, mut pitch) = (null_mut(), 0);
        // SAFETY: a live texture; the pointers are for the answer.
        let texture = self
            .of_size(pixels.size)
            .filter(|texture| unsafe { sys::gs_texture_map(texture.as_ptr(), &mut to, &mut pitch) && !to.is_null() });
        let Some(texture) = texture else {
            if !std::mem::replace(&mut self.failed, true) {
                log::warn!(target: "plugin", "a chat of {w} x {h} cannot be shown: the graphics card has no texture for it");
            }
            return false;
        };
        // SAFETY: while the texture is mapped its memory is ours: `h` rows, `pitch` bytes apart, each
        // at least as long as the pixels in it. The source has as many, which was checked above.
        unsafe {
            for (y, line) in pixels.bytes.chunks_exact(row).take(h as usize).enumerate() {
                std::ptr::copy_nonoverlapping(line.as_ptr(), to.add(y * pitch as usize), row);
            }
            sys::gs_texture_unmap(texture.as_ptr());
        }
        true
    }

    fn show(&self) {
        if let Some((texture, size)) = self.made {
            // SAFETY: a live texture of this size.
            unsafe { place(texture.as_ptr(), size) };
        }
    }
}

impl Drop for Texture {
    fn drop(&mut self) {
        if self.made.is_none() {
            return;
        }
        // SAFETY: the context may be taken by any thread, also by one that has it already, and is
        // given back at once.
        unsafe { sys::obs_enter_graphics() };
        self.free();
        // SAFETY: as above.
        unsafe { sys::obs_leave_graphics() };
    }
}

/// Draws a picture into the scene exactly as OBS does it with the one of a browser: its colours are
/// read as sRGB and mixed with the scene as light.
///
/// # Safety
/// In `video_render`; `texture` is alive.
unsafe fn place(texture: *mut sys::gs_texture_t, [w, h]: [u32; 2]) {
    // SAFETY: an effect of libobs and a live texture; the state is put back afterwards.
    unsafe {
        let effect = sys::obs_get_base_effect(sys::OBS_EFFECT_DEFAULT);
        let image = sys::gs_effect_get_param_by_name(effect, c"image".as_ptr());
        if image.is_null() {
            return;
        }
        let before = sys::gs_framebuffer_srgb_enabled();
        sys::gs_enable_framebuffer_srgb(true);
        sys::gs_blend_state_push();
        sys::gs_blend_function(sys::GS_BLEND_ONE, sys::GS_BLEND_INVSRCALPHA);
        sys::gs_effect_set_texture_srgb(image, texture);
        while sys::gs_effect_loop(effect, c"Draw".as_ptr()) {
            sys::gs_draw_sprite(texture, 0, w, h);
        }
        sys::gs_blend_state_pop();
        sys::gs_enable_framebuffer_srgb(before);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use streamchat_draw::{Batch, Quad};

    /// A picture that is one box.
    fn frame(size: [u32; 2]) -> Frame {
        let [w, h] = size.map(|v| v as f32);
        let quad = Quad {
            at: [[0.0, 0.0, 1.0], [w, 0.0, 1.0], [0.0, h, 1.0], [w, h, 1.0]],
            on: [-w / 2.0, -h / 2.0, w / 2.0, h / 2.0],
            half: [w / 2.0, h / 2.0],
            ..Quad::default()
        };
        let batch = Batch { first: 0, end: 1, ..Batch::default() };
        Frame { size, quads: vec![quad], batches: vec![batch], ..Frame::default() }
    }

    #[test]
    fn the_newest_picture_comes_out_painted() {
        let tray = Tray::default();
        let mut screen = tray.screen();
        assert!(tray.is_empty());
        assert!(!screen.show(&mut frame([10, 10])), "the next one waits until it is wanted");
        screen.show(&mut frame([20, 8]));
        let mut got = Pixels::default();
        assert!(tray.take(&mut got) && got.size == [20, 8]);
        assert_eq!(got.bytes.len(), 20 * 8 * 4);
        assert!(got.bytes.iter().any(|b| *b != 0));
        assert!(tray.is_empty() && !tray.take(&mut got), "each one comes once");
    }

    #[test]
    fn a_closed_one_is_silent_until_the_show_begins_anew() {
        let tray = Tray::default();
        let mut screen = tray.screen();
        screen.show(&mut frame([10, 10]));
        tray.close();
        assert!(tray.is_empty());
        screen.show(&mut frame([10, 10]));
        assert!(tray.is_empty());
        screen.restart();
        screen.show(&mut frame([10, 10]));
        assert!(!tray.is_empty());
    }
}
