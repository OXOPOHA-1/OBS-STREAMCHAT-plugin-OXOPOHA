//! What is kept on the graphics card, as things that free themselves.
//!
//! All of this needs the graphics context, dropping included: [`super::Painter`] sees to that.

use std::cell::Cell;
use std::ffi::{CStr, CString, c_int, c_void};
use std::marker::PhantomData;
use std::ptr::{NonNull, null, null_mut};
use std::slice::from_raw_parts_mut;

use streamchat_draw::Format;

use super::frost::Place;
use super::mesh::{Corners, SETS, TRIANGLES};
use crate::obs::take_bstr;
use crate::sys;

/// What could not be done, for the log.
pub(super) type Result<T> = std::result::Result<T, String>;

pub(super) struct Texture(NonNull<sys::gs_texture_t>);

/// The same in libobs.
fn known(format: Format) -> c_int {
    match format {
        Format::Mask => sys::GS_R8,
        Format::Image => sys::GS_RGBA,
    }
}

impl Texture {
    /// `format` is one of libobs. Nobody knows what is in it.
    pub fn new(format: c_int, [w, h]: [u32; 2], flags: u32) -> Result<Texture> {
        // SAFETY: without data the texture is only made.
        let tex = unsafe { sys::gs_texture_create(w, h, format, 1, null(), flags) };
        NonNull::new(tex).map(Texture).ok_or_else(|| format!("no texture of {w} x {h} pixels"))
    }

    /// An empty one.
    pub fn empty(format: Format, size: [u32; 2]) -> Result<Texture> {
        let tex = Texture::new(known(format), size, sys::GS_RENDER_TARGET)?;
        // A new texture may hold whatever was in that memory before.
        // SAFETY: a live texture that can be drawn to; whatever was drawn to before is put back.
        unsafe {
            let (old, depth, space) =
                (sys::gs_get_render_target(), sys::gs_get_zstencil_target(), sys::gs_get_color_space());
            sys::gs_set_render_target_with_color_space(tex.raw(), null_mut(), 0);
            sys::gs_clear(sys::GS_CLEAR_COLOR, &sys::vec4::default(), 0.0, 0);
            sys::gs_set_render_target_with_color_space(old, depth, space);
        }
        Ok(tex)
    }

    /// One the processor can write to.
    pub fn writable(format: Format, side: u32) -> Result<Texture> {
        Texture::new(known(format), [side; 2], sys::GS_DYNAMIC)
    }

    pub fn raw(&self) -> *mut sys::gs_texture_t {
        self.0.as_ptr()
    }

    /// Hands out its memory, `high` rows of it, and how many bytes a row has. What was in there is
    /// lost. Only for a [`Texture::writable`] one.
    pub fn write(&mut self, high: u32, fill: impl FnOnce(&mut [u8], usize)) -> Result<()> {
        let (mut to, mut pitch) = (null_mut(), 0);
        // SAFETY: while it is mapped the memory is ours, `pitch` bytes for each row.
        unsafe {
            if !sys::gs_texture_map(self.raw(), &mut to, &mut pitch) || to.is_null() {
                return Err("a texture cannot be written to".to_string());
            }
            fill(from_raw_parts_mut(to, pitch as usize * high as usize), pitch as usize);
            sys::gs_texture_unmap(self.raw());
        }
        Ok(())
    }

    /// Takes over a rectangle of another texture of the same format. It has to be inside of both.
    pub fn copy(&self, to: [u32; 2], from: &Texture, at: [u32; 2], [w, h]: [u32; 2]) {
        // SAFETY: two live textures.
        unsafe { sys::gs_copy_texture_region(self.raw(), to[0], to[1], from.raw(), at[0], at[1], w, h) };
    }
}

impl Drop for Texture {
    fn drop(&mut self) {
        // SAFETY: ours, and not used after this.
        unsafe { sys::gs_texture_destroy(self.raw()) };
    }
}

/// The size of a texture; nothing if there is none.
pub(super) fn size(tex: *mut sys::gs_texture_t) -> [u32; 2] {
    if tex.is_null() {
        return [0; 2];
    }
    // SAFETY: a live texture; this only asks.
    unsafe { [sys::gs_texture_get_width(tex), sys::gs_texture_get_height(tex)] }
}

/// The picture OBS is drawing to, with the things that are behind a source in it.
pub(super) struct Scene {
    picture: *mut sys::gs_texture_t,
    pub format: c_int,
    /// How the source lies in it that is being drawn.
    pub place: Place,
    /// Whether it is a canvas: what is transparent in it is black for the viewers. Everything else
    /// is put in front of other things later.
    pub solid: bool,
    /// Whether it is as large as the main canvas, as pictures of whole scenes are: OBS makes them
    /// for transitions, for scenes with filters and for scenes in other ones.
    whole: bool,
}

impl Scene {
    /// Nothing if it cannot be read, or not as the numbers of sRGB: OBS draws straight into some
    /// windows, and canvases with a high dynamic range hold light.
    pub fn here() -> Option<Scene> {
        // SAFETY: all of this only asks.
        unsafe {
            let picture = sys::gs_get_render_target();
            if picture.is_null() || sys::gs_get_color_space() != sys::GS_CS_SRGB {
                return None;
            }
            let format = sys::gs_texture_get_color_format(picture);
            if format != sys::GS_BGRA && format != sys::GS_RGBA {
                return None;
            }
            // Only canvases are in this order; pictures of sources, items and scenes are RGBA.
            let solid = format == sys::GS_BGRA;
            let mut video = sys::obs_video_info::default();
            sys::obs_get_video_info(&mut video);
            let size = size(picture);
            let whole = size == [video.base_width, video.base_height];
            let mut matrix = sys::matrix4::default();
            sys::gs_matrix_get(&mut matrix);
            Some(Scene { picture, format, place: Place::new(size, &matrix, solid || whole), solid, whole })
        }
    }

    /// Whether anything can be behind a source of this size.
    pub fn is_shared(&self, size: [u32; 2]) -> bool {
        self.solid || self.whole || !self.place.alone(size)
    }

    /// Copies a part of it. It has to be inside of both.
    pub fn copy(&self, to: &Texture, [x, y]: [u32; 2], [w, h]: [u32; 2]) {
        // SAFETY: two live textures of the same format. The target of the drawing may be copied.
        unsafe { sys::gs_copy_texture_region(to.raw(), 0, 0, self.picture, x, y, w, h) };
    }
}

/// A picture that is drawn to.
pub(super) struct Target(NonNull<sys::gs_texrender_t>);

impl Target {
    pub fn new(format: c_int) -> Result<Target> {
        // SAFETY: only makes the object; its texture comes with the first picture.
        let raw = unsafe { sys::gs_texrender_create(format, sys::GS_ZS_NONE) };
        NonNull::new(raw).map(Target).ok_or_else(|| "nothing to draw to".to_string())
    }

    /// Starts with an empty picture and has `paint` draw it, in pixels from the upper left corner.
    pub fn draw(&self, [w, h]: [u32; 2], paint: impl FnOnce()) -> Result<()> {
        let raw = self.0.as_ptr();
        // SAFETY: a live object; every begin is followed by an end, which puts back what was drawn
        // to before, together with the view and the matrices.
        unsafe {
            sys::gs_texrender_reset(raw);
            if !sys::gs_texrender_begin(raw, w, h) {
                return Err(format!("no picture of {w} x {h} pixels"));
            }
            sys::gs_clear(sys::GS_CLEAR_COLOR, &sys::vec4::default(), 0.0, 0);
            sys::gs_ortho(0.0, w as f32, 0.0, h as f32, -100.0, 100.0);
            paint();
            sys::gs_texrender_end(raw);
        }
        Ok(())
    }

    /// Like [`Target::draw`], but the texture stays when it is larger than the picture: making a new
    /// one takes longer than drawing it.
    pub fn draw_within(&self, size: [u32; 2], paint: impl FnOnce()) -> Result<()> {
        self.draw(larger(size, self::size(self.texture())), paint)
    }

    /// Null before the first picture.
    pub fn texture(&self) -> *mut sys::gs_texture_t {
        // SAFETY: a live object.
        unsafe { sys::gs_texrender_get_texture(self.0.as_ptr()) }
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        // SAFETY: ours, and not used after this.
        unsafe { sys::gs_texrender_destroy(self.0.as_ptr()) };
    }
}

/// The smallest size that both fit in.
pub(super) fn larger(a: [u32; 2], b: [u32; 2]) -> [u32; 2] {
    [a[0].max(b[0]), a[1].max(b[1])]
}

/// The corners of the quads and how they make up triangles.
pub(super) struct Mesh {
    corners: NonNull<sys::gs_vertbuffer_t>,
    triangles: *mut sys::gs_indexbuffer_t,
    /// How many quads fit in.
    room: usize,
}

/// Memory of libobs, for things it takes over and frees itself.
unsafe fn given<T>(count: usize) -> *mut T {
    let size = count * size_of::<T>();
    // SAFETY: `bmalloc` never returns null, it ends the program instead. Everything made here may
    // be all zero.
    unsafe {
        let memory = sys::bmalloc(size);
        memory.write_bytes(0, size);
        memory.cast()
    }
}

impl Mesh {
    pub fn new(room: usize) -> Result<Mesh> {
        let corners = room * 4;
        // SAFETY: libobs takes over the struct, its arrays and the indices, all made with its own
        // allocator and as long as the struct says.
        unsafe {
            let data: *mut sys::gs_vb_data = given(1);
            (*data).num = corners;
            (*data).points = given(corners);
            (*data).colors = given(corners);
            (*data).num_tex = SETS;
            (*data).tvarray = given(SETS);
            for i in 0..SETS {
                (*data).tvarray.add(i).write(sys::gs_tvertarray { width: 4, array: given::<[f32; 4]>(corners).cast() });
            }
            let buffer = sys::gs_vertexbuffer_create(data, sys::GS_DYNAMIC);
            let mut mesh = Mesh {
                corners: NonNull::new(buffer).ok_or_else(|| format!("no room for {room} quads"))?,
                triangles: null_mut(),
                room,
            };
            let indices: *mut u32 = given(room * TRIANGLES.len());
            for (i, index) in from_raw_parts_mut(indices, room * TRIANGLES.len()).iter_mut().enumerate() {
                *index = (i / TRIANGLES.len() * 4) as u32 + TRIANGLES[i % TRIANGLES.len()];
            }
            let count = room * TRIANGLES.len();
            mesh.triangles = sys::gs_indexbuffer_create(sys::GS_UNSIGNED_LONG, indices.cast::<c_void>(), count, 0);
            if mesh.triangles.is_null() {
                return Err(format!("no room for the corners of {room} quads"));
            }
            Ok(mesh)
        }
    }

    pub fn room(&self) -> usize {
        self.room
    }

    /// Has `write` write down the corners and hands them over.
    pub fn fill(&mut self, write: impl FnOnce(&mut Corners)) {
        let count = self.room * 4;
        // SAFETY: the arrays are the ones made in `new`, `count` long, and libobs only looks at
        // them during the flush.
        unsafe {
            let data = sys::gs_vertexbuffer_get_data(self.corners.as_ptr());
            let set = |i: usize| from_raw_parts_mut((*(*data).tvarray.add(i)).array.cast(), count);
            let mut corners = Corners {
                points: from_raw_parts_mut((*data).points, count),
                colors: from_raw_parts_mut((*data).colors, count),
                sets: std::array::from_fn(set),
                count: 0,
            };
            write(&mut corners);
            let quads = corners.count.min(self.room);
            if quads > 0 {
                // Only what is used is copied. Afterwards it has to be the full number again:
                // after the loss of the graphics device the buffer is made anew in that size.
                (*data).num = quads * 4;
                sys::gs_vertexbuffer_flush(self.corners.as_ptr());
                (*data).num = count;
            }
        }
    }

    /// Has `draw` draw with it. To be called while a technique is active.
    pub fn used(&self, draw: impl FnOnce(&Loaded)) {
        // SAFETY: both buffers live longer than the call and are taken away again.
        unsafe {
            sys::gs_load_vertexbuffer(self.corners.as_ptr());
            sys::gs_load_indexbuffer(self.triangles);
            draw(&Loaded(PhantomData));
            sys::gs_load_vertexbuffer(null_mut());
            sys::gs_load_indexbuffer(null_mut());
        }
    }
}

impl Drop for Mesh {
    fn drop(&mut self) {
        // SAFETY: ours, and not used after this.
        unsafe {
            sys::gs_vertexbuffer_destroy(self.corners.as_ptr());
            if !self.triangles.is_null() {
                sys::gs_indexbuffer_destroy(self.triangles);
            }
        }
    }
}

/// A mesh that is being used.
pub(super) struct Loaded<'a>(PhantomData<&'a Mesh>);

impl Loaded<'_> {
    pub fn draw(&self, first: u32, count: u32) {
        let each = TRIANGLES.len() as u32;
        // To libobs a count of 0 means everything.
        if count > 0 {
            // SAFETY: the buffers are loaded.
            unsafe { sys::gs_draw(sys::GS_TRIS, first * each, count * each) };
        }
    }
}

/// Something `paint.effect` has to be told. Forgotten again after every technique.
#[derive(Clone, Copy)]
pub(super) struct Param(*mut sys::gs_eparam_t);

impl Param {
    // SAFETY (all of them): the parameter lives as long as its effect, which hands it out only
    // while a technique is active; the values are copied, and a texture is only used for drawing
    // while it is alive.

    pub fn int(self, v: i32) {
        unsafe { sys::gs_effect_set_int(self.0, v) };
    }

    pub fn float(self, v: f32) {
        unsafe { sys::gs_effect_set_float(self.0, v) };
    }

    pub fn two(self, [x, y]: [f32; 2]) {
        unsafe { sys::gs_effect_set_vec2(self.0, &sys::vec2 { x, y }) };
    }

    pub fn four(self, v: sys::vec4) {
        unsafe { sys::gs_effect_set_vec4(self.0, &v) };
    }

    pub fn texture(self, tex: *mut sys::gs_texture_t) {
        unsafe { sys::gs_effect_set_texture(self.0, tex) };
    }
}

macro_rules! params {
    ($($name:ident)*) => {
        pub(super) struct Params {
            $(pub $name: Param,)*
        }

        impl Params {
            #[cfg(test)]
            const NAMES: &[&str] = &[$(stringify!($name),)*];

            fn of(effect: *mut sys::gs_effect_t) -> Result<Params> {
                Ok(Params { $($name: param(effect, concat!(stringify!($name), "\0"))?,)* })
            }
        }
    };
}

params! {
    mask image ramps size fade window corners tilt_x tilt_y tilt_w curve wave torn torn_beat blocks split turn_r turn_g turn_b
    finish grain_beat sum_room sum_scale sum_first sum_step sum_count sum_within sum_bell glow_side glow_size glow
    blurred solid part scene small small_side vivid
}

fn param(effect: *mut sys::gs_effect_t, name: &str) -> Result<Param> {
    let c = CStr::from_bytes_with_nul(name.as_bytes()).unwrap_or_default();
    // SAFETY: a live effect and a proper string.
    let raw = unsafe { sys::gs_effect_get_param_by_name(effect, c.as_ptr()) };
    if raw.is_null() { Err(format!("the effect has no {name:?}")) } else { Ok(Param(raw)) }
}

/// `paint.effect`, translated for the graphics card.
pub(super) struct Effect {
    raw: NonNull<sys::gs_effect_t>,
    params: Params,
}

// SAFETY: a handle of libobs and what belongs to it, for any thread that has the graphics context,
// and only one at a time has that.
unsafe impl Send for Effect {}
unsafe impl Sync for Effect {}

impl Effect {
    pub fn new(text: &str) -> Result<Effect> {
        let text = CString::new(text).unwrap_or_default();
        let mut error = null_mut();
        // SAFETY: two proper strings; an error text is ours to free. No file name: effects with one
        // are never freed.
        unsafe {
            let raw = sys::gs_effect_create(text.as_ptr(), null(), &mut error);
            let error = take_bstr(error).unwrap_or_default();
            let raw = NonNull::new(raw).ok_or_else(|| format!("the effect cannot be translated: {}", error.trim()))?;
            match Params::of(raw.as_ptr()) {
                Ok(params) => Ok(Effect { raw, params }),
                Err(e) => {
                    sys::gs_effect_destroy(raw.as_ptr());
                    Err(e)
                }
            }
        }
    }

    /// Has `draw` draw with one of its techniques.
    pub fn with(&self, technique: &CStr, mut draw: impl FnMut(&Params)) {
        // SAFETY: a live effect. The loop runs once for each pass, and not at all when the
        // technique is missing.
        while unsafe { sys::gs_effect_loop(self.raw.as_ptr(), technique.as_ptr()) } {
            draw(&self.params);
        }
    }

    /// Fills the whole picture that is drawn to. `any` is not used, but libobs wants a texture.
    pub fn fill(&self, technique: &CStr, any: *mut sys::gs_texture_t, [w, h]: [u32; 2], set: impl Fn(&Params)) {
        self.with(technique, |params| {
            set(params);
            // SAFETY: a live texture; a technique is active.
            unsafe { sys::gs_draw_sprite(any, 0, w, h) };
        });
    }

    /// Fills a part of the source that is being drawn: left, top, width, height.
    pub fn fill_part(
        &self,
        technique: &CStr,
        any: *mut sys::gs_texture_t,
        [x, y, w, h]: [u32; 4],
        set: impl Fn(&Params),
    ) {
        // SAFETY: what is pushed is taken away again.
        unsafe {
            sys::gs_matrix_push();
            sys::gs_matrix_translate3f(x as f32, y as f32, 0.0);
        }
        self.fill(technique, any, [w, h], set);
        // SAFETY: as above.
        unsafe { sys::gs_matrix_pop() };
    }
}

impl Drop for Effect {
    fn drop(&mut self) {
        // SAFETY: ours, and not used after this.
        unsafe { sys::gs_effect_destroy(self.raw.as_ptr()) };
    }
}

/// How colours are mixed while the picture is drawn: on the sRGB values, as browsers do it. Puts
/// back what was set before.
pub(super) struct Mixing {
    srgb: bool,
    cull: c_int,
    /// Whether there is a rectangle nothing is drawn outside of. What was set before nobody can
    /// tell: it stays as it is until there is one.
    limited: Cell<bool>,
}

impl Mixing {
    pub fn start() -> Mixing {
        // SAFETY: only reads and sets how things are drawn; `drop` undoes all of it.
        unsafe {
            let (srgb, cull) = (sys::gs_framebuffer_srgb_enabled(), sys::gs_get_cull_mode());
            let before = Mixing { srgb, cull, limited: Cell::new(false) };
            sys::gs_blend_state_push();
            sys::gs_enable_framebuffer_srgb(false);
            sys::gs_enable_blending(true);
            sys::gs_blend_function(sys::GS_BLEND_ONE, sys::GS_BLEND_INVSRCALPHA);
            sys::gs_blend_op(sys::GS_BLEND_OP_ADD);
            // A quad may be seen from behind.
            sys::gs_set_cull_mode(sys::GS_NEITHER);
            before
        }
    }

    /// From here on nothing is mixed: what is drawn replaces what was there.
    pub fn replace(&self) {
        // SAFETY: as above.
        unsafe { sys::gs_enable_blending(false) };
    }

    /// Nothing is drawn outside of this rectangle.
    pub fn limit(&self, to: Option<sys::gs_rect>) {
        if to.is_none() && !self.limited.get() {
            return;
        }
        self.limited.set(to.is_some());
        // SAFETY: the rectangle is copied; null takes the limit away.
        unsafe { sys::gs_set_scissor_rect(to.as_ref().map_or(null(), |r| r as *const _)) };
    }
}

impl Drop for Mixing {
    fn drop(&mut self) {
        self.limit(None);
        // SAFETY: as in `start`.
        unsafe {
            sys::gs_set_cull_mode(self.cull);
            sys::gs_enable_framebuffer_srgb(self.srgb);
            sys::gs_blend_state_pop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A missing one would only show on a graphics card, and there the whole effect fails.
    #[test]
    fn the_effect_has_everything_that_is_set() {
        let text = super::super::EFFECT;
        let uniforms: Vec<&str> = text
            .lines()
            .filter_map(|l| l.strip_prefix("uniform ")?.strip_suffix(';')?.split(' ').nth(1))
            .filter(|name| *name != "ViewProj")
            .collect();
        for name in Params::NAMES {
            assert!(uniforms.contains(name), "{name}");
        }
        for name in uniforms {
            assert!(Params::NAMES.contains(&name), "{name} is never set");
        }
        for name in ["Quads", "Lens", "Seen", "Sum", "Glow", "Behind", "Frost"] {
            assert!(text.contains(&format!("\ntechnique {name}\n")), "{name}");
        }
    }
}
