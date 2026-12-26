//! One picture of the chat as plain data.
//!
//! `streamchat-stage` works out what is to be seen and writes it down as a [`Frame`]: a list of
//! [`Quad`]s, the textures they need and what a [`Lens`] does to the finished picture. A renderer
//! turns that into pixels: the plugin with OBS's own graphics functions, [`soft`] with nothing but
//! the processor (previews, the window over the game, tests). Neither knows anything about chats,
//! and whatever one of them can draw, the other draws the same way.
//!
//! # Rules for renderers
//!
//! Places are pixels of the picture, `x` to the right, `y` down. Colours are sRGB and blended as
//! browsers do: on the sRGB values themselves, with premultiplied alpha.
//!
//! For every pixel centre inside a quad, `u` and `v` run from 0 to 1 between its corners (with
//! perspective, see [`Quad::at`]) and give `p`, the place on the shape ([`Quad::on`]), `t`, the
//! place in the texture ([`Quad::uv`]), and `g`, the place on the gradient ([`Quad::ramp`]).
//! `d` is the distance of `p` from the edge of the shape, negative inside, and `aa` the size of
//! one pixel of the picture in the units of `p`, measured across that edge. `h` is the same
//! distance from the edge of the box a shadow belongs to ([`Quad::cut`]). Then
//!
//! ```text
//! inside(d) = clamp(0.5 - d / aa, 0, 1)
//! blur(d)   = 1 / (1 + exp(1.7 * d / line))
//! cover     = Fill, Picture: inside(d)
//!             Ring:          inside(d) - inside(d + line)
//!             Blur:          blur(d)
//!             Halo:          blur(d) * (1 - inside(h))
//!             Inset:         (1 - blur(d)) * inside(h)
//!             Mask:          texture(mask, t)
//! colour    = tint, times gradient(row, fract(g)) when row >= 0
//! out       = premultiplied(colour) * cover          (Picture: texture(image, t) * colour * cover)
//! out.a    *= 1 - add
//! out      *= faded(x, y)                            (only in batches with `fade`)
//! picture   = out + picture * (1 - out.a)
//! ```
//!
//! Textures are read with linear filtering. A [`Lens`] is applied to the finished picture, and what
//! a [`Glass`] does to the things behind the chat happens before the picture is put in front of them.

pub mod plane;
pub mod soft;

pub use plane::Plane;

/// The name of a texture. Whoever makes the frames gives them out; 0 is never used.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Tex(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// One byte per pixel: how much of it is covered.
    Mask,
    /// Four bytes per pixel: red, green, blue, alpha, premultiplied.
    Image,
}

impl Format {
    pub fn bytes(self) -> usize {
        match self {
            Format::Mask => 1,
            Format::Image => 4,
        }
    }
}

/// A change of the textures.
#[derive(Clone, Debug, PartialEq)]
pub enum Load {
    /// A new texture, empty (all zero).
    New { tex: Tex, format: Format, size: [u32; 2] },
    /// A rectangle of it; `bytes` has no gaps between the rows.
    Part { tex: Tex, at: [u32; 2], size: [u32; 2], bytes: Vec<u8> },
    /// Not needed any more.
    Drop(Tex),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    /// The shape, filled.
    #[default]
    Fill = 0,
    /// Only its edge, [`Quad::line`] wide, inside the shape.
    Ring = 1,
    /// The shape out of focus: shadows and light around boxes. [`Quad::line`] is the sigma.
    Blur = 2,
    /// Letters and marks: a part of a [`Format::Mask`] texture, painted.
    Mask = 3,
    /// A part of a [`Format::Image`] texture, cut to the shape. The tint colours it.
    Picture = 4,
    /// Like `Blur`, but nothing of it inside the box it belongs to ([`Quad::cut`]): the shadow of
    /// a box one can see through.
    Halo = 5,
    /// What `Blur` leaves out, and nothing of it outside the box it belongs to: shadows and light
    /// that fall into a box from its edges.
    Inset = 6,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Shape {
    /// A rectangle; [`Quad::bend`] is the radius of its corners.
    #[default]
    Round = 0,
    /// Corners cut off at 45 degrees; `bend` is the length of the cut along the side.
    Cut = 1,
    /// A parallelogram: the top edge is moved to the right and the bottom edge to the left by half
    /// of `bend` each, inside the same rectangle.
    Slant = 2,
    /// Six corners, two of them at the top and the bottom; `bend` rounds them.
    Hexagon = 3,
    /// Like `Round`, joined with a pointer. [`Quad::uv`] says where: the tip and the middle of its
    /// base, both from the centre of the shape. The base is 1.1 times as wide as the pointer is long.
    Bubble = 4,
}

/// One rectangle of a picture, possibly turned, stretched or seen in perspective.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
pub struct Quad {
    /// The corners: top left, top right, bottom left, bottom right, each as `x`, `y`, `w`. Without
    /// perspective every `w` is 1. With it, what lies on the quad is interpolated divided by `w`
    /// and multiplied back, as graphics cards do for a vertex at `(x * w, y * w, 0, w)`.
    pub at: [[f32; 3]; 4],
    /// [`Kind::Mask`], [`Kind::Picture`]: left, top, right, bottom in the texture, 0 to 1.
    /// [`Shape::Bubble`]: see there. A picture cut to a bubble does not exist.
    pub uv: [f32; 4],
    /// Which part of the shape's plane the quad shows: left, top, right, bottom from the centre of
    /// the shape. Larger than the shape for soft edges, smaller for a stripe along one side.
    pub on: [f32; 4],
    /// Half the width and half the height of the shape.
    pub half: [f32; 2],
    pub bend: f32,
    /// See [`Kind::Ring`] and [`Kind::Blur`].
    pub line: f32,
    /// [`Kind::Halo`], [`Kind::Inset`]: the box the shadow belongs to. It has the same form as the
    /// shape, pointer included: where its middle is, seen from the middle of the shape, by how much
    /// less it reaches to every side, and its `bend`.
    pub cut: [f32; 4],
    pub kind: Kind,
    pub shape: Shape,
    /// 0: painted over what is there, 1: only adds light to it.
    pub add: f32,
    /// The place on the gradient at each corner; whole numbers are full turns of it.
    pub ramp: [f32; 4],
    /// Which row of [`Frame::ramps`]; below 0: no gradient.
    pub row: f32,
    /// Red, green, blue, alpha, not premultiplied.
    pub tint: [u8; 4],
}

impl Default for Quad {
    fn default() -> Quad {
        Quad {
            at: [[0.0, 0.0, 1.0]; 4],
            uv: [0.0; 4],
            on: [0.0; 4],
            half: [0.0; 2],
            bend: 0.0,
            line: 0.0,
            cut: [0.0; 4],
            kind: Kind::Fill,
            shape: Shape::Round,
            add: 0.0,
            ramp: [0.0; 4],
            row: -1.0,
            tint: [255; 4],
        }
    }
}

impl Quad {
    /// A shape with its centre at `x`, `y`, `half` its size, drawn with `room` around it: 1 is
    /// enough for a smooth edge, a blur needs about three times its sigma.
    pub fn shape(x: f32, y: f32, half: [f32; 2], room: f32) -> Quad {
        let on = [-half[0] - room, -half[1] - room, half[0] + room, half[1] + room];
        Quad { half, on, ..Quad::default() }.spread(x, y)
    }

    /// Puts the corners where [`Quad::on`] says, with the centre of the shape at `x`, `y`.
    pub fn spread(mut self, x: f32, y: f32) -> Quad {
        let [l, t, r, b] = self.on;
        self.at = [[x + l, y + t, 1.0], [x + r, y + t, 1.0], [x + l, y + b, 1.0], [x + r, y + b, 1.0]];
        self
    }

    /// Moves the corners; what is on the quad moves along.
    pub fn moved(mut self, plane: &Plane) -> Quad {
        for c in &mut self.at {
            *c = plane.corner(*c);
        }
        self
    }

    /// Moves it without turning: much cheaper than [`Quad::moved`].
    pub fn shifted(mut self, x: f32, y: f32) -> Quad {
        for c in &mut self.at {
            c[0] += x;
            c[1] += y;
        }
        self
    }

    /// The smallest upright rectangle around it: left, top, right, bottom.
    pub fn bounds(&self) -> [f32; 4] {
        let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for [x, y, _] in self.at {
            b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
        }
        b
    }
}

/// Quads that follow one another and use the same textures.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Batch {
    /// Which quads of the frame: the first and the one after the last.
    pub first: u32,
    pub end: u32,
    pub mask: Option<Tex>,
    pub image: Option<Tex>,
    /// Whether they fade out towards the edges ([`Frame::fade`]) and are seen only through the
    /// window ([`Frame::window`]).
    pub fade: bool,
    /// Nothing is drawn outside this rectangle: left, top, right, bottom.
    pub clip: Option<[f32; 4]>,
}

/// The part of the picture some of it can be seen in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Window {
    /// Left, top, right, bottom, in whole pixels.
    pub at: [f32; 4],
    /// How round its corners are: top left, top right, bottom left, bottom right. Never more than
    /// half of its size.
    pub bend: [f32; 4],
}

impl Window {
    /// How much can be seen of the pixel with this centre.
    pub fn sees(&self, x: f32, y: f32) -> f32 {
        let [l, t, r, b] = self.at;
        let [x, y] = [x - (l + r) / 2.0, y - (t + b) / 2.0];
        let bend = self.bend[usize::from(x >= 0.0) + 2 * usize::from(y >= 0.0)];
        let out = [x.abs() - (r - l) / 2.0 + bend, y.abs() - (b - t) / 2.0 + bend];
        let far = if out[0] > 0.0 && out[1] > 0.0 { out[0].hypot(out[1]) } else { out[0].max(out[1]) };
        (0.5 - (far - bend)).clamp(0.0, 1.0)
    }
}

/// The number of colours in one row of [`Frame::ramps`].
pub const RAMP: u32 = 256;

/// One picture.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    pub size: [u32; 2],
    /// To be carried out in this order before drawing, and also when the picture itself is skipped.
    pub loads: Vec<Load>,
    pub quads: Vec<Quad>,
    pub batches: Vec<Batch>,
    /// A [`Format::Image`] texture, [`RAMP`] wide, with one gradient per row (not premultiplied).
    /// It repeats to the right, so the last colour of a row is next to the first.
    pub ramps: Option<Tex>,
    /// How far from the top, bottom, left and right edge of the window things fade out, in pixels.
    pub fade: [f32; 4],
    /// Without one it is the whole picture.
    pub window: Option<Window>,
    pub lens: Option<Lens>,
    pub glass: Glass,
}

/// Panes of frosted glass: whatever is behind the chat is out of focus where they are.
///
/// Drawn like the rest of a frame, but into a picture of their own, their quads say how much of a
/// pane there is at every pixel: `pane` is the alpha of that picture. Then, before the frame itself
/// is put in front of it, what is behind the chat becomes
///
/// ```text
/// grey(c)  = 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b
/// vivid(c) = clamp(grey(c) + (c - grey(c)) * VIVID, 0, 1)
/// behind   = mix(behind, vivid(blurred(behind, sigma)), pane)
/// ```
///
/// Only for renderers that know what is behind the chat; the others leave it out. Never together
/// with a [`Lens`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Glass {
    /// In pixels.
    pub sigma: f32,
    pub quads: Vec<Quad>,
    pub batches: Vec<Batch>,
}

impl Glass {
    pub fn is_empty(&self) -> bool {
        self.quads.is_empty()
    }

    pub fn clear(&mut self) {
        self.sigma = 0.0;
        self.quads.clear();
        self.batches.clear();
    }
}

/// Out of focus things look dull; glass is a little more colourful than that.
pub const VIVID: f32 = 1.3;

impl Frame {
    /// The part of the picture that batches with [`Batch::fade`] can be seen in.
    pub fn seen(&self) -> Window {
        let [w, h] = self.size.map(|v| v as f32);
        self.window.unwrap_or(Window { at: [0.0, 0.0, w, h], bend: [0.0; 4] })
    }

    /// How much is left of a pixel at this place in a batch with [`Batch::fade`]: the product of
    /// one smooth step per edge, and nothing outside of the window.
    pub fn faded(&self, x: f32, y: f32) -> f32 {
        let window = self.seen();
        let [l, t, r, b] = window.at;
        let step = |from_edge: f32, over: f32| {
            if over <= 0.0 {
                return 1.0;
            }
            let v = (from_edge / over).clamp(0.0, 1.0);
            v * v * (3.0 - 2.0 * v)
        };
        let [top, bottom, left, right] = self.fade;
        window.sees(x, y) * step(y - t, top) * step(b - y, bottom) * step(x - l, left) * step(r - x, right)
    }
}

/// What happens to the finished picture. Every step reads the result of the one before it, in the
/// order of the fields.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lens {
    /// For a place on the screen the place in the picture it shows, both from 0 to 1 across the
    /// picture: `[x', y', w'] = tilt * [x, y, 1]`, then divided by `w'`. Outside of 0 to 1 there is
    /// nothing.
    pub tilt: Plane,
    /// -1 to 1. With `c` the place from the middle (-1 to 1 in both directions), the picture is
    /// read at `c * (1 + curve * 0.25 * dot(c, c))`.
    pub curve: f32,
    /// Moves every line sideways by `wave[0] * sin(y * wave[1] + wave[2])` pixels, `y` in pixels.
    pub wave: [f32; 3],
    /// 0 to 1: how far strips of the picture are thrown aside, see [`Lens::torn`], and how many of them.
    pub glitch: f32,
    pub glitch_share: f32,
    /// How many times a second other strips are torn off, and which part of the way they have gone, 0 to 1.
    pub glitch_rate: f32,
    pub glitch_pull: f32,
    /// The size of the blocks in pixels. Every block shows its middle. Nothing is smaller than two
    /// pixels: below that, blocks of two shine through the picture, more and more of them.
    pub pixels: f32,
    /// Red is read this many pixels to the left, blue to the right.
    pub split: f32,
    /// Adds the picture out of focus (sigma 1.2 % of its height, at least 4 pixels) this many times.
    pub glow: f32,
    /// Turns the colours, in radians, and takes them away, 0 to 1.
    pub hue: f32,
    pub gray: f32,
    /// Darkens every other line (two pixels each) by this much, 0 to 1.
    pub lines: f32,
    /// Grain, 0 to 1.
    pub noise: f32,
    pub alpha: f32,
    /// Seconds, for whatever moves by itself.
    pub time: f32,
}

impl Default for Lens {
    fn default() -> Lens {
        Lens {
            tilt: Plane::IDENTITY,
            curve: 0.0,
            wave: [0.0; 3],
            glitch: 0.0,
            glitch_share: 0.35,
            glitch_rate: 12.0,
            glitch_pull: 1.0,
            pixels: 0.0,
            split: 0.0,
            glow: 0.0,
            hue: 0.0,
            gray: 0.0,
            lines: 0.0,
            noise: 0.0,
            alpha: 1.0,
            time: 0.0,
        }
    }
}

/// A number from 0 to 1 that looks like chance and is the same on every graphics card: the usual
/// `fract(sin(dot))` differs between them.
pub fn chance(x: u32, y: u32) -> f32 {
    let mut n = x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA77);
    n ^= n >> 15;
    n = n.wrapping_mul(0x2C1B_3C6D);
    n ^= n >> 12;
    n = n.wrapping_mul(0x297A_2D39);
    n ^= n >> 15;
    (n >> 8) as f32 / 16_777_216.0
}

impl Lens {
    /// Which strips are torn off now.
    pub fn beat(&self) -> u32 {
        (self.time * self.glitch_rate).floor() as u32
    }

    /// The size of the blocks, and how much of them is seen, 0 to 1.
    pub fn blocks(&self) -> Option<(f32, f32)> {
        (self.pixels > 0.0).then(|| (self.pixels.max(2.0), (self.pixels / 2.0).min(1.0)))
    }

    /// How far a glitch moves the line `y` sideways, in pixels: with every beat other strips of the
    /// picture are torn off.
    pub fn torn(&self, y: f32) -> f32 {
        if self.glitch <= 0.0 {
            return 0.0;
        }
        let beat = self.beat();
        let strip = (y / (6.0 + 26.0 * chance(beat, 7))).floor() as u32;
        if chance(strip, beat) < self.glitch_share {
            (chance(strip, beat.wrapping_add(91)) - 0.5) * 80.0 * self.glitch * self.glitch_pull
        } else {
            0.0
        }
    }
}
