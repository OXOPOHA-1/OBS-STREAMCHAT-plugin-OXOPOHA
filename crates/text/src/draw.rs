//! Drawing single letters and signs into small pictures.

use parley::FontData;
use skrifa::instance::{LocationRef, NormalizedCoord, Size};
use skrifa::outline::{DrawSettings, Engine, HintingInstance, HintingOptions, OutlinePen, SmoothMode, Target};
use skrifa::{FontRef, GlyphId, MetadataProvider};
use vello_cpu::color::{AlphaColor, Srgb};
use vello_cpu::kurbo::{Affine, BezPath, Cap, Join, Rect, Shape as _, Stroke};
use vello_cpu::{Glyph as Placed, Pixmap, RasterizerSettings, RenderContext, ResetOptions, Resources};

use crate::marks::{Draw, Mark};
use crate::soften::Mask;
use crate::{FaceId, Fonts};

/// How a letter is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Look {
    Plain,
    /// Its silhouette, thicker by this many eighths of a pixel on every side: for outlines.
    Wide(u16),
    /// The same out of focus, sigma in eighths of a pixel: for shadows and glows.
    Soft(u16, u16),
}

/// A drawn letter.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub size: [u32; 2],
    /// Where its upper left corner is, seen from the pen, in pixels of the screen.
    pub at: [i32; 2],
    /// Pixels of the screen per pixel of the picture: what is out of focus needs fewer of them.
    pub zoom: u32,
    /// With colours of its own (red, green, blue, alpha, premultiplied) instead of only coverage.
    pub colored: bool,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct FaceKey {
    pub font: u64,
    pub index: u32,
    pub size: u32,
    pub coords: Vec<i16>,
    pub skew: u32,
    pub bold: bool,
}

pub(crate) struct Face {
    pub font: FontData,
    size: f32,
    coords: Vec<NormalizedCoord>,
    /// The font has no slanted or no bold version: it is leaned or thickened.
    skew: f32,
    bold: bool,
    /// How to fit the strokes to whole pixels; worked out when the first letter is drawn.
    hints: Option<Option<HintingInstance>>,
}

impl Face {
    pub fn new(font: FontData, key: FaceKey) -> Face {
        Face {
            font,
            size: f32::from_bits(key.size),
            coords: key.coords.iter().map(|c| NormalizedCoord::from_bits(*c)).collect(),
            skew: f32::from_bits(key.skew),
            bold: key.bold,
            hints: None,
        }
    }
}

/// The largest letter that is drawn, in pixels.
const LARGEST: i32 = 2048;

pub(crate) struct Brush {
    canvas: RenderContext,
    paper: Pixmap,
    tools: Resources,
}

impl Brush {
    pub fn new() -> Brush {
        Brush { canvas: RenderContext::new(64, 64), paper: Pixmap::new(64, 64), tools: Resources::new() }
    }

    /// Clean paper for this area; returns its corner and its size.
    fn begin(&mut self, area: Rect) -> Option<([i32; 2], [u16; 2])> {
        let at = [area.x0.floor() as i32, area.y0.floor() as i32];
        let size = [area.x1.ceil() as i32 - at[0], area.y1.ceil() as i32 - at[1]];
        if size.iter().any(|s| !(1..=LARGEST).contains(s)) {
            return None;
        }
        let size = size.map(|s| s as u16);
        self.canvas.reset_with(ResetOptions { size: Some((size[0], size[1])), ..ResetOptions::default() });
        self.paper.resize(size[0], size[1]);
        self.canvas.set_transform(Affine::translate((-f64::from(at[0]), -f64::from(at[1]))));
        Some((at, size))
    }

    fn end(&mut self) -> &[u8] {
        self.canvas.flush();
        self.canvas.render_with(&mut self.paper, &mut self.tools, RasterizerSettings::default());
        self.paper.data_as_u8_slice()
    }

    /// The coverage of a path that is `wide` pixels thicker on every side.
    fn silhouette(&mut self, path: &BezPath, wide: f64) -> Option<([i32; 2], Mask)> {
        if path.elements().is_empty() {
            return None;
        }
        let (at, size) = self.begin(path.bounding_box().inflate(wide, wide))?;
        self.canvas.set_paint(vello_cpu::color::palette::css::WHITE);
        if wide > 0.0 {
            self.canvas.set_stroke(Stroke::new(wide * 2.0).with_join(Join::Round).with_caps(Cap::Round));
            self.canvas.stroke_path(path);
        }
        self.canvas.fill_path(path);
        let bytes = self.end().as_chunks::<4>().0.iter().map(|p| p[3]).collect();
        Some((at, Mask { size: size.map(usize::from), bytes }))
    }
}

/// How much smaller something may be stored that is this much out of focus.
fn coarse(sigma: f32) -> u32 {
    match sigma {
        s if s >= 12.0 => 4,
        s if s >= 4.5 => 2,
        _ => 1,
    }
}

impl Fonts {
    /// Draws a letter. `sub`: the part of a pixel its pen stands to the right of a whole one, in
    /// quarters.
    pub fn draw(&mut self, face: FaceId, id: u32, sub: u8, look: Look) -> Option<Picture> {
        let face = self.faces.get_mut(face.0 as usize)?;
        let font = face.font.clone();
        let font = FontRef::from_index(font.data.as_ref(), font.index).ok()?;
        let glyph = GlyphId::new(id);
        let (wide, sigma) = match look {
            Look::Plain => (0.0, 0.0),
            Look::Wide(w) => (f32::from(w) / 8.0, 0.0),
            Look::Soft(w, s) => (f32::from(w) / 8.0, f32::from(s) / 8.0),
        };
        let zoom = coarse(sigma);
        if font.color_glyphs().get(glyph).is_some() {
            let own = self.brush.colored(face, id)?;
            return if look == Look::Plain { Some(own) } else { silhouette_of(&own, wide, sigma, zoom) };
        }
        let small = 1.0 / f64::from(zoom);
        let mut path = face.outline(&font, glyph)?;
        path.apply_affine(Affine::scale(small) * Affine::translate((f64::from(sub) / 4.0, 0.0)));
        // As thick as other programs make letters whose font has no bold version.
        let bold = if face.bold { face.size / 48.0 } else { 0.0 };
        let (at, mask) = self.brush.silhouette(&path, f64::from(wide + bold) * small)?;
        Some(softened(at, mask, sigma, zoom))
    }

    /// Draws a sign `px` pixels high, in its own colours or as coverage to be painted.
    pub fn sign(&mut self, mark: &Mark, px: u32, colored: bool) -> Option<Picture> {
        let k = f64::from(px) / f64::from(mark.size[1]);
        let area = Rect::new(0.0, 0.0, f64::from(mark.size[0]) * k, f64::from(px));
        let (at, size) = self.brush.begin(area)?;
        let canvas = &mut self.brush.canvas;
        canvas.set_transform(Affine::scale(k));
        let parts = if colored || mark.plain.is_empty() { mark.parts } else { mark.plain };
        for part in parts {
            let [_, r, g, b] = part.color.to_be_bytes();
            let ink = match (colored, part.solid) {
                (true, _) => [r, g, b],
                (false, true) => [255; 3],
                (false, false) => [0; 3],
            };
            canvas.set_paint(AlphaColor::<Srgb>::from_rgba8(ink[0], ink[1], ink[2], 255));
            match part.draw {
                Draw::Fill(d) => canvas.fill_path(&BezPath::from_svg(d).ok()?),
                Draw::Line(d, width) => {
                    canvas.set_stroke(Stroke::new(f64::from(width)).with_join(Join::Round).with_caps(Cap::Round));
                    canvas.stroke_path(&BezPath::from_svg(d).ok()?);
                }
                Draw::Rect([x, y, w, h], r) => {
                    let [x, y, w, h, r] = [x, y, w, h, r].map(f64::from);
                    canvas.fill_path(&Rect::new(x, y, x + w, y + h).to_rounded_rect(r).to_path(0.02));
                }
                Draw::Circle([x, y], r) => {
                    let circle = vello_cpu::kurbo::Circle::new((f64::from(x), f64::from(y)), f64::from(r));
                    canvas.fill_path(&circle.to_path(0.02));
                }
            }
        }
        let bytes = self.brush.end();
        // Cut-out parts were painted black: what is left is red.
        let bytes = if colored { bytes.to_vec() } else { bytes.as_chunks::<4>().0.iter().map(|p| p[0]).collect() };
        Some(Picture { size: size.map(u32::from), at, zoom: 1, colored, bytes })
    }
}

fn softened(at: [i32; 2], mask: Mask, sigma: f32, zoom: u32) -> Picture {
    let sigma = sigma / zoom as f32;
    let room = (sigma * 3.0).ceil() as usize;
    let mask = if sigma > 0.0 { mask.with_room(room).blurred(sigma) } else { mask };
    let room = if sigma > 0.0 { room as i32 } else { 0 };
    Picture {
        size: mask.size.map(|s| s as u32),
        at: at.map(|v| (v - room) * zoom as i32),
        zoom,
        colored: false,
        bytes: mask.bytes,
    }
}

/// The silhouette of a coloured letter, thicker and out of focus.
fn silhouette_of(own: &Picture, wide: f32, sigma: f32, zoom: u32) -> Option<Picture> {
    let bytes = own.bytes.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
    let room = wide.ceil() as usize;
    let mut mask = Mask { size: own.size.map(|s| s as usize), bytes }.with_room(room);
    if wide > 0.0 {
        mask = mask.grown(wide);
    }
    let at = own.at.map(|v| v - room as i32);
    let k = zoom as i32;
    let missing = at.map(|v| v.rem_euclid(k) as usize);
    let small = if zoom > 1 { mask.shrunk(zoom as usize, missing) } else { mask };
    Some(softened(at.map(|v| v.div_euclid(k)), small, sigma, zoom))
}

impl Face {
    fn outline(&mut self, font: &FontRef<'_>, glyph: GlyphId) -> Option<BezPath> {
        let outlines = font.outline_glyphs();
        let drawing = outlines.get(glyph)?;
        let (size, place) = (Size::new(self.size), LocationRef::new(&self.coords));
        let hints = self.hints.get_or_insert_with(|| {
            if self.skew != 0.0 {
                return None;
            }
            // Only up and down: letters keep the widths the lines were broken with.
            let mode = SmoothMode::Lcd;
            let target = Target::Smooth { mode, symmetric_rendering: false, preserve_linear_metrics: true };
            HintingInstance::new(&outlines, size, place, HintingOptions { engine: Engine::AutoFallback, target }).ok()
        });
        let mut pen = Pen(BezPath::new());
        match hints {
            Some(h) => drawing.draw(DrawSettings::hinted(h, false), &mut pen),
            None => drawing.draw(DrawSettings::unhinted(size, place), &mut pen),
        }
        .ok()?;
        if self.skew != 0.0 {
            pen.0.apply_affine(Affine::skew(-f64::from(self.skew).to_radians().tan(), 0.0));
        }
        Some(pen.0)
    }
}

/// Fonts count upwards, pictures downwards.
struct Pen(BezPath);

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to((x, -y));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to((x, -y));
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.0.quad_to((cx, -cy), (x, -y));
    }
    fn curve_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
        self.0.curve_to((ax, -ay), (bx, -by), (x, -y));
    }
    fn close(&mut self) {
        self.0.close_path();
    }
}

impl Brush {
    /// A letter with colours of its own: an emoji.
    fn colored(&mut self, face: &Face, id: u32) -> Option<Picture> {
        // Such letters may be larger than the box of their font: room enough, then cut to size.
        let s = f64::from(face.size);
        let (at, size) = self.begin(Rect::new(-s * 0.5, -s * 1.5, s * 2.5, s * 0.75))?;
        self.canvas.set_paint(vello_cpu::color::palette::css::WHITE);
        self.canvas.set_transform(Affine::IDENTITY);
        let coords: Vec<i16> = face.coords.iter().map(|c| c.to_bits()).collect();
        self.canvas
            .glyph_run(&mut self.tools, &face.font)
            .font_size(face.size)
            .hint(false)
            .normalized_coords(&coords)
            .fill_glyphs(std::iter::once(Placed { id, x: -at[0] as f32, y: -at[1] as f32 }))
            .ok()?;
        let [w, h] = size.map(usize::from);
        let all = self.end();
        let (mut left, mut top, mut right, mut bottom) = (w, h, 0, 0);
        for (i, _) in all.as_chunks::<4>().0.iter().enumerate().filter(|(_, p)| p[3] != 0) {
            let (x, y) = (i % w, i / w);
            (left, right) = (left.min(x), right.max(x + 1));
            (top, bottom) = (top.min(y), bottom.max(y + 1));
        }
        if left >= right {
            return None;
        }
        let rows = (top..bottom).flat_map(|y| &all[(y * w + left) * 4..(y * w + right) * 4]);
        Some(Picture {
            size: [(right - left) as u32, (bottom - top) as u32],
            at: [at[0] + left as i32, at[1] + top as i32],
            zoom: 1,
            colored: true,
            bytes: rows.copied().collect(),
        })
    }
}
