//! Draws the pictures of `streamchat-draw` with the graphics functions of OBS, by the rules written
//! down there: the same picture as from its software renderer, for a fraction of the time.
//!
//! All quads of a [`Frame`] go into one buffer and are drawn into a texture of their own with a
//! handful of calls; a lens is a second pass over that texture. Only then is the finished picture
//! shown in the scene, where OBS may ask for it several times per frame.
//!
//! Frosted glass is the only thing that depends on the scene: while the picture is shown, what is
//! behind it is copied, put out of focus and drawn where the glass is, before the picture itself.
//!
//! * [`mesh`]: quads as corners, and which of them are drawn together.
//! * [`upload`]: new letters and pictures on their way to the graphics card.
//! * [`glass`]: the numbers of a lens.
//! * [`frost`]: the numbers of frosted glass.
//! * [`blur`]: the steps that put a picture out of focus.
//! * [`gpu`]: the only part that talks to libobs.
//! * `paint.effect`: what happens for every corner and every pixel.

mod blur;
mod frost;
mod glass;
mod gpu;
mod mesh;
mod upload;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::CStr;
use std::sync::{Arc, Mutex};

use streamchat_draw::{Format, Frame, Lens, Load, Tex, VIVID};

use self::blur::Sum;
use self::frost::{Frost, Panes};
use self::glass::Glass;
use self::gpu::{Effect, Mesh, Mixing, Params, Result, Scene, Target, Texture};
use self::mesh::{Known, List, Run};
use self::upload::Piece;
use crate::sys;

const EFFECT: &str = include_str!("paint.effect");

/// [`EFFECT`] for all painters. Translating it takes some milliseconds, and a graphics driver keeps
/// most of a megabyte for every translation, also after the end of it. So it is done only once.
static SHARED: Mutex<Option<Arc<Effect>>> = Mutex::new(None);

/// With the graphics context.
fn effect() -> Result<Arc<Effect>> {
    let mut shared = SHARED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    match &*shared {
        Some(effect) => Ok(effect.clone()),
        None => Ok(shared.insert(Arc::new(Effect::new(EFFECT)?)).clone()),
    }
}

/// OBS is closing: gives back what all painters share, as soon as the last of them is gone. Without
/// the graphics context.
pub fn end() {
    // SAFETY: the context may be taken by any thread and is given back below.
    unsafe { sys::obs_enter_graphics() };
    let shared = SHARED.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take();
    drop(shared);
    // SAFETY: as above.
    unsafe { sys::obs_leave_graphics() };
}

/// Room for so many quads to begin with; a chat has a few hundred of them.
const QUADS: usize = 1024;

/// Draws pictures and keeps what they need on the graphics card.
///
/// Nothing is made before it is needed. Whoever calls [`Painter::load`], [`Painter::draw`],
/// [`Painter::show`] or [`Painter::lost`] has the graphics context, as in `video_render`. A painter
/// may be made and dropped anywhere.
pub struct Painter {
    state: State,
    /// Stays also when nothing works: a new graphics device is a new chance.
    #[cfg(windows)]
    loss: Option<loss::Watch>,
}

enum State {
    New,
    Ready(Box<Gpu>),
    /// This graphics card, or its driver, cannot do it.
    Broken,
}

// SAFETY: it is only a set of handles of libobs, which may be used from any thread that has the
// graphics context.
unsafe impl Send for Painter {}

impl Default for Painter {
    fn default() -> Painter {
        Painter::new()
    }
}

impl Painter {
    pub fn new() -> Painter {
        Painter {
            state: State::New,
            #[cfg(windows)]
            loss: None,
        }
    }

    /// Carries out the changes of the textures. Every one of them has to come by here once and in
    /// order, also those of frames that are not drawn: [`Painter::draw`] does not look at them.
    pub fn load(&mut self, loads: &[Load]) {
        if !loads.is_empty() {
            self.attempt(|gpu| gpu.load(loads));
        }
    }

    /// Draws a frame, to be shown from now on. Says whether that worked; if it did not, it never
    /// will with this graphics card ([`Painter::works`]).
    pub fn draw(&mut self, frame: &Frame) -> bool {
        self.attempt(|gpu| gpu.draw(frame))
    }

    /// Puts the finished picture into the scene, this large, exactly as OBS shows a browser.
    /// Without a finished picture nothing happens.
    ///
    /// For a frame with frosted glass it says whether there can be any at this place, as
    /// [`Painter::glass_here`] does; if not, only the glass is missing. Without glass nobody asks,
    /// and the answer is `None`.
    ///
    /// OBS may show a source at several places in every frame, and the answers may differ: a
    /// preview that is drawn straight into a window has no glass, while the canvas next to it has.
    /// Glass is worth having if there is some at one of them.
    pub fn show(&self, size: [u32; 2]) -> Option<bool> {
        // What was drawn before the graphics device got lost is not there any more.
        #[cfg(windows)]
        if self.loss.as_ref().is_some_and(|watch| watch.happened()) {
            return None;
        }
        match &self.state {
            State::Ready(gpu) => gpu.show(size),
            _ => None,
        }
    }

    /// Whether there can be frosted glass where OBS wants a source of this size to be drawn right
    /// now: to be asked in `video_render`, for frames that do without it so far.
    ///
    /// It takes the things behind the source, as numbers of sRGB, in the same picture. There are
    /// none to be had in windows OBS draws straight into and in canvases with more than 8 bits, and
    /// nothing is behind a source that gets a texture to itself: because it has filters, or because
    /// its item is cropped, blended or scaled in a special way. That cannot be told from the picture
    /// of a whole scene if the source is exactly as large as the main canvas; then it is taken for
    /// one, or the answer would change during every transition.
    ///
    /// Scenes in other scenes are fine, but only what is behind the source in its own one shows
    /// through the glass.
    pub fn glass_here(size: [u32; 2]) -> bool {
        Scene::here().is_some_and(|scene| scene.is_shared(size))
    }

    /// Whether pictures can be drawn this way. If not, something else has to draw them; the reason
    /// is in the log.
    pub fn works(&self) -> bool {
        !matches!(self.state, State::Broken)
    }

    /// Says once that the graphics device was lost and made anew. All textures are gone then and
    /// have to be loaded again, from [`Load::New`] on. To be asked before every frame.
    pub fn lost(&mut self) -> bool {
        #[cfg(windows)]
        if self.loss.as_ref().is_some_and(|watch| watch.take()) {
            // libobs has made everything anew as well, but nobody knows what is in it.
            self.state = State::New;
            return true;
        }
        false
    }

    fn attempt(&mut self, work: impl FnOnce(&mut Gpu) -> Result<()>) -> bool {
        #[cfg(windows)]
        self.loss.get_or_insert_with(loss::Watch::new);
        let done = match &mut self.state {
            State::Ready(gpu) => work(gpu),
            State::Broken => return false,
            State::New => Gpu::new().and_then(|gpu| {
                self.state = State::Ready(Box::new(gpu));
                let State::Ready(gpu) = &mut self.state else { return Ok(()) };
                work(gpu)
            }),
        };
        match done {
            Ok(()) => true,
            Err(why) => {
                log::warn!(target: "paint", "the chat cannot be drawn with the graphics card: {why}");
                self.state = State::Broken;
                false
            }
        }
    }
}

impl Drop for Painter {
    fn drop(&mut self) {
        #[cfg(windows)]
        let untouched = self.loss.is_none();
        #[cfg(not(windows))]
        let untouched = matches!(self.state, State::New);
        if untouched {
            return;
        }
        // SAFETY: the context may be taken by any thread, also by one that has it already, and is
        // given back at once.
        unsafe { sys::obs_enter_graphics() };
        self.state = State::New;
        #[cfg(windows)]
        drop(self.loss.take());
        // SAFETY: as above.
        unsafe { sys::obs_leave_graphics() };
    }
}

/// Only Direct3D loses its device: when a driver is updated or crashes. libobs makes everything
/// anew then, but textures without what was in them.
#[cfg(windows)]
mod loss {
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, Ordering};

    use crate::sys;

    /// Needs the graphics context, also to be dropped.
    pub struct Watch(Box<AtomicBool>);

    unsafe extern "C" fn going(_: *mut c_void) {}

    unsafe extern "C" fn renewed(_: *mut c_void, lost: *mut c_void) {
        // SAFETY: the flag of a `Watch` that has not been dropped yet.
        unsafe { (*lost.cast::<AtomicBool>()).store(true, Ordering::Release) };
    }

    impl Watch {
        pub fn new() -> Watch {
            let watch = Watch(Box::new(AtomicBool::new(false)));
            let calls =
                sys::gs_device_loss { device_loss_release: going, device_loss_rebuild: renewed, data: watch.data() };
            // SAFETY: the struct is copied; the flag stays where it is until `drop`.
            unsafe { sys::gs_register_loss_callbacks(&calls) };
            watch
        }

        fn data(&self) -> *mut c_void {
            self.0.as_ptr().cast()
        }

        pub fn happened(&self) -> bool {
            self.0.load(Ordering::Acquire)
        }

        pub fn take(&self) -> bool {
            self.0.swap(false, Ordering::AcqRel)
        }
    }

    impl Drop for Watch {
        fn drop(&mut self) {
            // SAFETY: `data` is what this one was registered with.
            unsafe { sys::gs_unregister_loss_callbacks(self.data()) };
        }
    }
}

/// A texture of a frame.
struct Sheet {
    texture: Texture,
    format: Format,
    size: [u32; 2],
}

#[derive(Default)]
struct Shelf(HashMap<Tex, Sheet>);

impl Known for Shelf {
    fn format(&self, tex: Tex) -> Option<Format> {
        self.0.get(&tex).map(|s| s.format)
    }

    fn rows(&self, tex: Tex) -> u32 {
        self.0.get(&tex).map_or(0, |s| s.size[1])
    }
}

/// Everything on the graphics card.
struct Gpu {
    effect: Arc<Effect>,
    /// The quads of the picture, then those of the glass.
    mesh: Mesh,
    runs: Vec<Run>,
    panes: Vec<Run>,
    shelf: Shelf,
    /// What new pixels are written to first: one for each format and each size of
    /// [`upload::SIDES`], made when it is needed.
    ferries: [[Option<Texture>; upload::SIDES.len()]; 2],
    places: Vec<[u32; 2]>,
    /// Stands in for textures a batch does without.
    blank: Texture,
    /// The finished picture, if there is one. Nothing but [`Gpu::show`] reads it: an OpenGL driver
    /// was seen to go on reading a texture without converting its colours from sRGB, or with it,
    /// after that had been changed.
    picture: Target,
    finished: bool,
    glazed: Option<Glazed>,
    frosted: Option<Frosted>,
}

/// What a lens needs besides.
struct Glazed {
    /// The picture as the quads make it.
    plain: Target,
    glow: Option<GlowTargets>,
}

struct GlowTargets {
    seen: Target,
    /// Where the steps of [`glass::Glow`] go, one after the other.
    steps: [Target; 4],
}

/// What frosted glass needs besides. OBS may show the picture at several places in one frame, one
/// after the other: none of the textures gets smaller again for a place that needs less.
struct Frosted {
    /// The alpha of this picture says how much of a pane there is.
    panes: Target,
    /// Nothing if none of it can be seen.
    glass: Option<Panes>,
    /// What is behind the chat, in each of the two formats OBS draws to.
    behind: RefCell<[Option<Texture>; 2]>,
    /// Where the steps of [`Frost`] go, one after the other.
    steps: [Target; 4],
    /// Whether the log knows already that it does not work.
    failed: Cell<bool>,
}

impl Gpu {
    fn new() -> Result<Gpu> {
        // SAFETY: only asks.
        if unsafe { sys::gs_get_device_type() } == sys::GS_DEVICE_METAL {
            // libobs' Metal device refuses copies that reach the edge of a texture, and more.
            return Err("OBS draws with Metal".to_string());
        }
        Ok(Gpu {
            effect: effect()?,
            mesh: Mesh::new(QUADS)?,
            runs: Vec::new(),
            panes: Vec::new(),
            shelf: Shelf::default(),
            ferries: Default::default(),
            places: Vec::new(),
            blank: Texture::empty(Format::Image, [1, 1])?,
            picture: Target::new(sys::GS_RGBA)?,
            finished: false,
            glazed: None,
            frosted: None,
        })
    }

    fn load(&mut self, loads: &[Load]) -> Result<()> {
        // Pieces wait until the end, so that all of them can go together.
        let mut waiting = Vec::new();
        for load in loads {
            match load {
                Load::New { tex, format, size } => {
                    self.settle(*tex, &mut waiting)?;
                    self.shelf.0.remove(tex);
                    if size[0] > 0 && size[1] > 0 {
                        let sheet = Sheet { texture: Texture::empty(*format, *size)?, format: *format, size: *size };
                        self.shelf.0.insert(*tex, sheet);
                    }
                }
                Load::Part { tex, at, size, bytes } => {
                    if let Some(sheet) = self.shelf.0.get(tex) {
                        upload::cut(*tex, sheet.size, *at, *size, sheet.format.bytes(), bytes, &mut waiting);
                    }
                }
                Load::Drop(tex) => {
                    self.settle(*tex, &mut waiting)?;
                    self.shelf.0.remove(tex);
                }
            }
        }
        self.send(&mut waiting)
    }

    /// Before a texture goes: nothing may be on its way to it.
    fn settle(&mut self, tex: Tex, waiting: &mut Vec<Piece>) -> Result<()> {
        if waiting.iter().any(|p| p.tex == tex) { self.send(waiting) } else { Ok(()) }
    }

    fn send(&mut self, waiting: &mut Vec<Piece>) -> Result<()> {
        for (which, format) in [Format::Mask, Format::Image].into_iter().enumerate() {
            let own: Vec<Piece> =
                waiting.iter().filter(|p| self.shelf.format(p.tex) == Some(format)).copied().collect();
            let mut rest = own.as_slice();
            while !rest.is_empty() {
                let side = upload::pack(rest, &mut self.places);
                let (now, later) = rest.split_at(self.places.len());
                rest = later;
                let size = upload::SIDES.iter().position(|s| *s == side).unwrap_or_default();
                let ferry = match &mut self.ferries[which][size] {
                    Some(ferry) => ferry,
                    none => none.insert(Texture::writable(format, side)?),
                };
                ship(now, &self.places, format.bytes(), ferry, &self.shelf)?;
            }
        }
        waiting.clear();
        Ok(())
    }

    fn draw(&mut self, frame: &Frame) -> Result<()> {
        self.finished = false;
        let [w, h] = frame.size;
        if w == 0 || h == 0 {
            return Ok(());
        }
        let (own, glass) = (List::of(frame), List::of_glass(frame));
        let most = own.most() + glass.most();
        if most > self.mesh.room() {
            self.mesh = Mesh::new(most.next_power_of_two())?;
        }
        let mut around = None;
        self.mesh.fill(|corners| {
            mesh::write(frame, own, &self.shelf, corners, &mut self.runs);
            around = mesh::write(frame, glass, &self.shelf, corners, &mut self.panes);
        });
        if glass.quads.is_empty() {
            self.frosted = None;
        } else {
            let mut frosted = match self.frosted.take() {
                Some(frosted) => frosted,
                None => Frosted::new()?,
            };
            frosted.glass = around.map(|around| Panes { size: frame.size, sigma: frame.glass.sigma, around });
            if around.is_some() {
                self.quads(frame, &self.panes, &frosted.panes)?;
            }
            self.frosted = Some(frosted);
        }
        if let Some(lens) = &frame.lens {
            let mut glazed = match self.glazed.take() {
                Some(glazed) => glazed,
                None => Glazed { plain: Target::new(sys::GS_RGBA)?, glow: None },
            };
            self.quads(frame, &self.runs, &glazed.plain)?;
            self.glaze(lens, &mut glazed, frame.size)?;
            self.glazed = Some(glazed);
        } else {
            self.glazed = None;
            self.quads(frame, &self.runs, &self.picture)?;
        }
        self.finished = true;
        Ok(())
    }

    fn quads(&self, frame: &Frame, runs: &[Run], to: &Target) -> Result<()> {
        let mixing = Mixing::start();
        let texture = |tex: Option<Tex>| {
            let sheet = tex.and_then(|t| self.shelf.0.get(&t));
            sheet.map_or(self.blank.raw(), |s| s.texture.raw())
        };
        let four = |[x, y, z, w]: [f32; 4]| sys::vec4 { x, y, z, w };
        let window = frame.seen();
        to.draw(frame.size, || {
            if runs.is_empty() {
                return;
            }
            self.effect.with(c"Quads", |params| {
                params.size.two(frame.size.map(|v| v as f32));
                params.fade.four(four(frame.fade));
                params.window.four(four(window.at));
                params.corners.four(four(window.bend));
                params.ramps.texture(texture(frame.ramps));
                self.mesh.used(|mesh| {
                    for run in runs {
                        params.mask.texture(texture(run.mask));
                        params.image.texture(texture(run.image));
                        mixing.limit(run.clip);
                        mesh.draw(run.first, run.count);
                    }
                });
            });
            mixing.limit(None);
        })
    }

    /// Looks at the picture through a lens.
    fn glaze(&self, lens: &Lens, glazed: &mut Glazed, size: [u32; 2]) -> Result<()> {
        let mixing = Mixing::start();
        mixing.replace();
        let glass = Glass::new(lens, size);
        let full = size.map(|v| v as f32);
        let plain = glazed.plain.texture();
        let Some(glow) = &glass.glow else {
            glazed.glow = None;
            return self.picture.draw(size, || {
                self.effect.fill(c"Lens", plain, size, |params| {
                    params.image.texture(plain);
                    params.size.two(full);
                    seen(params, &glass);
                    finish(params, &glass);
                });
            });
        };
        let targets = match &mut glazed.glow {
            Some(targets) => targets,
            none => none.insert(GlowTargets::new()?),
        };
        targets.seen.draw(size, || {
            self.effect.fill(c"Seen", plain, size, |params| {
                params.image.texture(plain);
                params.size.two(full);
                seen(params, &glass);
            });
        })?;
        let seen = targets.seen.texture();
        let light = blur(&self.effect, c"Sum", &glow.steps, &targets.steps, seen, 0.0)?;
        self.picture.draw(size, || {
            self.effect.fill(c"Glow", seen, size, |params| {
                params.image.texture(seen);
                params.mask.texture(light);
                params.size.two(full);
                params.glow_side.float(glow.side as f32);
                params.glow_size.two(reals(gpu::size(light)));
                params.glow.float(glow.times);
                finish(params, &glass);
            });
        })
    }

    fn show(&self, [w, h]: [u32; 2]) -> Option<bool> {
        let texture = self.picture.texture();
        if !self.finished || texture.is_null() || w == 0 || h == 0 {
            return None;
        }
        let glass = self.frosted.as_ref().map(|frosted| frosted.show(&self.effect, [w, h]));
        // SAFETY: a live texture and an effect of libobs; the state is put back afterwards. The
        // colours are read as sRGB, and OBS mixes them with the scene as light.
        unsafe {
            let effect = sys::obs_get_base_effect(sys::OBS_EFFECT_DEFAULT);
            let image = sys::gs_effect_get_param_by_name(effect, c"image".as_ptr());
            if image.is_null() {
                return glass;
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
        glass
    }
}

/// Writes the pieces into one texture and has the graphics card copy them where they belong.
fn ship(pieces: &[Piece], places: &[[u32; 2]], depth: usize, ferry: &mut Texture, shelf: &Shelf) -> Result<()> {
    let high = pieces.iter().zip(places).map(|(p, at)| at[1] + p.size[1]).max().unwrap_or_default();
    ferry.write(high, |to, pitch| {
        for (p, at) in pieces.iter().zip(places) {
            let wide = p.size[0] as usize * depth;
            for (y, row) in p.bytes.chunks(p.pitch).take(p.size[1] as usize).enumerate() {
                let start = (at[1] as usize + y) * pitch + at[0] as usize * depth;
                to[start..start + wide].copy_from_slice(&row[..wide]);
            }
        }
    })?;
    for (p, at) in pieces.iter().zip(places) {
        if let Some(sheet) = shelf.0.get(&p.tex) {
            sheet.texture.copy(p.to, ferry, *at, p.size);
        }
    }
    Ok(())
}

/// Finer than one byte: faint light would show steps when it is spread out.
fn fine() -> Result<[Target; 4]> {
    let one = || Target::new(sys::GS_RGBA16F);
    Ok([one()?, one()?, one()?, one()?])
}

impl GlowTargets {
    fn new() -> Result<GlowTargets> {
        Ok(GlowTargets { seen: Target::new(sys::GS_RGBA)?, steps: fine()? })
    }
}

fn reals(size: [u32; 2]) -> [f32; 2] {
    size.map(|v| v as f32)
}

/// Carries out the steps of a blur, the first one with this technique, each into a picture of its
/// own. The last one is the result. The textures may be larger than the pictures in them.
fn blur(
    effect: &Effect,
    first: &CStr,
    steps: &[Sum],
    to: &[Target],
    mut from: *mut sys::gs_texture_t,
    solid: f32,
) -> Result<*mut sys::gs_texture_t> {
    for (i, (step, to)) in steps.iter().zip(to).enumerate() {
        to.draw_within(step.size, || {
            effect.fill(if i == 0 { first } else { c"Sum" }, from, step.size, |params| {
                params.image.texture(from);
                params.sum_room.two(reals(gpu::size(from)));
                params.sum_scale.two(step.scale);
                params.sum_first.two(step.first);
                params.sum_step.two(step.step);
                params.sum_count.int(step.count);
                params.sum_within.two(step.within);
                params.sum_bell.four(step.bell);
                params.solid.float(solid);
            });
        })?;
        from = to.texture();
    }
    Ok(from)
}

impl Frosted {
    fn new() -> Result<Frosted> {
        Ok(Frosted {
            panes: Target::new(sys::GS_RGBA)?,
            glass: None,
            behind: RefCell::default(),
            steps: fine()?,
            failed: Cell::new(false),
        })
    }

    /// Puts what is behind the panes out of focus, if it is known here. Says whether it is.
    fn show(&self, effect: &Effect, size: [u32; 2]) -> bool {
        let Some(scene) = Scene::here().filter(|scene| scene.is_shared(size)) else { return false };
        let Some(frost) = self.glass.and_then(|panes| Frost::new(&scene.place, size, &panes)) else { return true };
        match self.melt(effect, &scene, &frost, size) {
            Ok(()) => true,
            Err(why) => {
                if !self.failed.replace(true) {
                    log::warn!(target: "paint", "no frosted glass: {why}");
                }
                false
            }
        }
    }

    fn melt(&self, effect: &Effect, scene: &Scene, frost: &Frost, size: [u32; 2]) -> Result<()> {
        // The scene cannot be read while it is drawn to, and OBS reads it in another way later: an
        // OpenGL driver mixes these up (see `Gpu::picture`). So all of this works with a copy.
        let mut behind = self.behind.borrow_mut();
        let behind = &mut behind[usize::from(scene.format == sys::GS_BGRA)];
        let room = behind.as_ref().map_or([0; 2], |b| gpu::size(b.raw()));
        let need = gpu::larger(room, frost.size);
        let behind = match behind {
            Some(copy) if need == room => copy,
            old => {
                *old = None;
                old.insert(Texture::new(scene.format, need, 0)?)
            }
        };
        scene.copy(behind, frost.from, frost.size);

        let mixing = Mixing::start();
        mixing.replace();
        let solid = if scene.solid { 1.0 } else { 0.0 };
        let sharp = behind.raw();
        let blurred = blur(effect, c"Behind", frost.steps(), &self.steps, sharp, solid)?;
        let ([x, y], [w, h], [rim_x, rim_y]) = (reals(frost.from), reals(frost.size), reals(frost.rim));
        let [room_x, room_y] = reals(gpu::size(blurred));
        let [full_x, full_y] = reals(size);
        let [left, top, wide, high] = frost.part.map(|v| v as f32);
        effect.fill_part(c"Frost", sharp, frost.part, |params| {
            params.image.texture(sharp);
            params.mask.texture(self.panes.texture());
            params.blurred.texture(blurred);
            params.sum_room.two(reals(need));
            params.part.four(sys::vec4 { x: left / full_x, y: top / full_y, z: wide / full_x, w: high / full_y });
            params.scene.four(sys::vec4 { x, y, z: w, w: h });
            params.small.four(sys::vec4 { x: rim_x, y: rim_y, z: room_x, w: room_y });
            params.small_side.float(frost.side as f32);
            params.solid.float(solid);
            params.vivid.float(VIVID);
        });
        Ok(())
    }
}

/// The steps of a lens that move things.
fn seen(params: &Params, glass: &Glass) {
    params.tilt_x.four(glass.tilt[0]);
    params.tilt_y.four(glass.tilt[1]);
    params.tilt_w.four(glass.tilt[2]);
    params.curve.float(glass.curve);
    params.wave.four(glass.wave);
    params.torn.four(glass.torn);
    params.torn_beat.int(glass.torn_beat);
    params.blocks.float(glass.blocks);
    params.split.float(glass.split);
}

/// The steps that only change colours.
fn finish(params: &Params, glass: &Glass) {
    params.turn_r.four(glass.turn[0]);
    params.turn_g.four(glass.turn[1]);
    params.turn_b.four(glass.turn[2]);
    params.finish.four(glass.finish);
    params.grain_beat.int(glass.grain_beat);
}
