//! From the paints of a design to colours: whose they are, gradients, palettes.

use std::collections::HashMap;

use streamchat_core::model::Platform;
use streamchat_draw::{Format, Load, Quad, RAMP, Tex};

use crate::atlas::Atlas;
use crate::chat::{Line, color, color::Ground};
use crate::design::{By, Colors, Ink, Over, Paint, on};

pub type Rgba = [u8; 4];

/// The colours a message brings along.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Inks {
    /// The colour of the name on something dark and on something light.
    names: [[u8; 3]; 2],
    soft: [[u8; 3]; 2],
    /// Boxes in the writer's colour, for dark letters and for white ones.
    pale: [u8; 3],
    deep: [u8; 3],
    /// Behind the first letter of somebody without a picture: it is white.
    disc: [u8; 3],
    light: bool,
    platform: [u8; 3],
    event: [u8; 3],
    /// The colours of boxes: the writer's, the platform's and that of the event.
    boxes: [[u8; 3]; 3],
    /// Decide which colour of a palette it gets.
    person: u32,
    number: u32,
}

pub fn platform_color(p: Platform) -> [u8; 3] {
    match p {
        Platform::Youtube => [0xFF, 0x00, 0x33],
        Platform::Twitch => [0x91, 0x46, 0xFF],
        Platform::Kick => [0x53, 0xFC, 0x18],
    }
}

impl Inks {
    /// `who`: the number of the writer, `number`: that of the message, `on`: what it stands on.
    pub(crate) fn of(line: &Line, who: u32, number: u32, on: Ground) -> Inks {
        let platform = platform_color(line.platform);
        let event = line.event.as_ref().and_then(|e| e.color).or(line.mention).unwrap_or(platform);
        let dark = if on == Ground::Open { on } else { Ground::Dark };
        let light = on == Ground::Light;
        Inks {
            names: [line.color, line.color_on_light],
            soft: [color::soft(line.color, dark), color::soft(line.color, Ground::Light)],
            pale: color::soft(line.color, Ground::Pale),
            deep: color::soft(line.color, Ground::Deep),
            disc: color::soft(line.color, Ground::Disc),
            light,
            platform,
            event,
            boxes: [if light { line.color_on_light } else { line.color }, platform, event],
            person: who,
            number,
        }
    }

    /// The same for the card that counts a repeated message: what has the colour of an event there has that of
    /// the number, be it the edge, a glow or the letters.
    pub(crate) fn counting(self, number: Rgba) -> Inks {
        let event = [number[0], number[1], number[2]];
        Inks { event, boxes: [self.boxes[0], self.boxes[1], event], ..self }
    }

    /// The same for letters that stand on something `light` or dark: the colours of platforms
    /// and events were made for areas, purple letters on a dark box can hardly be read.
    pub fn for_letters(self, light: bool) -> Inks {
        let readable = if light { color::on_light } else { color::on_dark };
        Inks { light, platform: readable(self.platform), event: readable(self.event), ..self }
    }

    /// For things that are not a message.
    pub const NOBODY: Inks = Inks {
        names: [[255; 3]; 2],
        soft: [[255; 3]; 2],
        pale: [235; 3],
        deep: [48; 3],
        disc: [96, 96, 102],
        light: false,
        platform: [145, 70, 255],
        event: [255, 210, 63],
        boxes: [[255; 3], [145, 70, 255], [255, 210, 63]],
        person: 0,
        number: 0,
    };

    pub fn rgba(&self, ink: Ink) -> Rgba {
        let on = |[r, g, b]: [u8; 3]| on([r, g, b, 255]);
        let [r, g, b] = match ink {
            Ink::Rgba(c) => return c,
            Ink::User => self.names[usize::from(self.light)],
            Ink::Soft => self.soft[usize::from(self.light)],
            Ink::Pale => self.pale,
            Ink::Deep => self.deep,
            Ink::Platform => self.platform,
            Ink::Event => self.event,
            Ink::OnUser => return on(self.boxes[0]),
            Ink::OnPlatform => return on(self.boxes[1]),
            Ink::OnEvent => return on(self.boxes[2]),
            Ink::Toned(tone) => return tone.on(self.rgba(tone.ink())),
            // Those of a design have been put in their places already.
            _ => return self.rgba(Colors::default().of(ink)),
        };
        [r, g, b, 255]
    }

    pub fn disc(&self) -> Rgba {
        let [r, g, b] = self.disc;
        [r, g, b, 255]
    }
}

/// How light something looks, 0 to 1.
pub fn lightness(c: [u8; 3]) -> f32 {
    let part = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * part(c[0]) + 0.7152 * part(c[1]) + 0.0722 * part(c[2])
}

/// A paint made ready for one message.
#[derive(Clone, Debug)]
pub enum Brush {
    Plain(Rgba),
    Palette { of: Vec<Rgba>, by: By },
    Fade { row: f32, along: [f32; 2], over: Over, run: f32 },
}

/// Which letter is being painted.
#[derive(Clone, Copy, Debug, Default)]
pub struct Spot {
    pub word: u32,
    pub letter: u32,
    /// It belongs to the longest word of its line.
    pub key: bool,
    /// What one run of a gradient covers: left, top, right, bottom.
    pub region: [f32; 4],
}

impl Brush {
    pub fn new(paint: &Paint, inks: &Inks, ramps: &mut Ramps) -> Brush {
        match paint {
            Paint::Plain(ink) => Brush::Plain(inks.rgba(*ink)),
            Paint::Any { of, by } => {
                let of: Vec<Rgba> = of.iter().map(|i| inks.rgba(*i)).collect();
                match by {
                    By::Message => Brush::Plain(of[inks.number as usize % of.len()]),
                    By::Person => Brush::Plain(of[inks.person as usize % of.len()]),
                    By::Word | By::Letter | By::Key => Brush::Palette { of, by: *by },
                }
            }
            Paint::Fade { stops, angle, run, over } => {
                let stops: Vec<Rgba> = stops.iter().map(|i| inks.rgba(*i)).collect();
                let row = ramps.row(if *run != 0.0 { Row::Loop(stops) } else { Row::Still(stops) });
                let (s, c) = angle.to_radians().sin_cos();
                Brush::Fade { row, along: [c, s], over: *over, run: *run }
            }
        }
    }

    /// Two halves with a sharp line from the upper right to the lower left corner: raised edges.
    pub fn halves(light: Rgba, dark: Rgba, ramps: &mut Ramps) -> Brush {
        let row = ramps.row(Row::Halves(light, dark));
        Brush::Fade { row, along: [1.0, 1.0], over: Over::All, run: 0.0 }
    }

    pub fn is_by(&self, what: By) -> bool {
        matches!(self, Brush::Palette { by, .. } if *by == what)
    }

    pub fn over(&self) -> Over {
        if let Brush::Fade { over, .. } = self { *over } else { Over::All }
    }

    /// Turns of a running gradient a second.
    pub fn run(&self) -> f32 {
        if let Brush::Fade { run, .. } = self { *run } else { 0.0 }
    }

    /// Paints a quad that has its corners already.
    pub fn paint(&self, quad: &mut Quad, spot: &Spot, alpha: f32) {
        let seen = |c: Rgba| [c[0], c[1], c[2], (f32::from(c[3]) * alpha.clamp(0.0, 1.0)).round() as u8];
        match self {
            Brush::Plain(c) => quad.tint = seen(*c),
            Brush::Palette { of, by } => {
                let which = match by {
                    By::Key => u32::from(spot.key),
                    By::Word => spot.word,
                    _ => spot.letter,
                };
                quad.tint = seen(of[which as usize % of.len()]);
            }
            Brush::Fade { row, along, run, .. } => {
                quad.tint = seen([255; 4]);
                quad.row = *row;
                let [l, t, r, b] = spot.region;
                let middle = [(l + r) / 2.0, (t + b) / 2.0];
                let long = ((r - l) * along[0].abs() + (b - t) * along[1].abs()).max(0.01);
                for (g, c) in quad.ramp.iter_mut().zip(quad.at) {
                    let at = 0.5 + ((c[0] - middle[0]) * along[0] + (c[1] - middle[1]) * along[1]) / long;
                    // A still gradient lies in the middle half of its row, with its first and last
                    // colour on both sides of it.
                    *g = if *run == 0.0 { 0.25 + at.clamp(-0.49, 1.49) * 0.5 } else { at };
                }
            }
        }
    }
}

/// The colours of one row of the gradient texture.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Row {
    /// From the first to the last.
    Still(Vec<Rgba>),
    /// Round and round.
    Loop(Vec<Rgba>),
    Halves(Rgba, Rgba),
}

/// Gradients used at the same time.
const ROWS: u32 = 256;

/// The gradient texture.
#[derive(Default)]
pub struct Ramps {
    rows: HashMap<Row, u32>,
    fresh: Vec<(u32, Row)>,
    tex: Option<Tex>,
}

impl Ramps {
    fn row(&mut self, row: Row) -> f32 {
        let next = self.rows.len() as u32;
        let n = *self.rows.entry(row).or_insert_with_key(|row| {
            self.fresh.push((next, row.clone()));
            next
        });
        n.min(ROWS - 1) as f32
    }

    /// No more room: everything has to be painted anew.
    pub fn full(&self) -> bool {
        self.rows.len() as u32 > ROWS
    }

    pub fn forget(&mut self) {
        self.rows.clear();
        self.fresh.clear();
    }

    /// The texture is gone.
    pub fn lost(&mut self, atlas: &mut Atlas) {
        self.forget();
        if let Some(tex) = self.tex.take() {
            atlas.load(Load::Drop(tex));
        }
    }

    /// Writes down what is new.
    pub fn load(&mut self, atlas: &mut Atlas) -> Option<Tex> {
        if self.fresh.is_empty() {
            return self.tex;
        }
        let tex = *self.tex.get_or_insert_with(|| {
            let tex = atlas.name();
            atlas.load(Load::New { tex, format: Format::Image, size: [RAMP, ROWS] });
            tex
        });
        for (n, row) in self.fresh.drain(..).filter(|(n, _)| *n < ROWS) {
            let bytes = (0..RAMP).flat_map(|i| row.color((i as f32 + 0.5) / RAMP as f32)).collect();
            atlas.load(Load::Part { tex, at: [0, n], size: [RAMP, 1], bytes });
        }
        self.tex
    }
}

impl Row {
    /// `at`: 0 to 1 across the row.
    fn color(&self, at: f32) -> Rgba {
        match self {
            Row::Still(stops) => {
                let at = ((at - 0.25) * 2.0).clamp(0.0, 1.0) * (stops.len() - 1) as f32;
                let i = (at as usize).min(stops.len().saturating_sub(2));
                blend(stops[i], stops[(i + 1).min(stops.len() - 1)], at - i as f32)
            }
            Row::Loop(stops) => {
                let at = at * stops.len() as f32;
                let i = at as usize % stops.len();
                blend(stops[i], stops[(i + 1) % stops.len()], at.fract())
            }
            Row::Halves(light, dark) => {
                if at < 0.5 {
                    *light
                } else {
                    *dark
                }
            }
        }
    }
}

/// Between two colours. Fading into nothing keeps the colour: it must not turn grey on the way.
fn blend(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let (ca, cb) = match (a[3], b[3]) {
        (0, _) => (b, b),
        (_, 0) => (a, a),
        _ => (a, b),
    };
    let mix = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    [mix(ca[0], cb[0]), mix(ca[1], cb[1]), mix(ca[2], cb[2]), mix(a[3], b[3])]
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Rgba = [255, 0, 0, 255];
    const BLUE: Rgba = [0, 0, 255, 255];

    #[test]
    fn a_still_gradient_ends_with_its_own_colours_and_a_running_one_has_no_seam() {
        let still = Row::Still(vec![RED, BLUE]);
        assert_eq!((still.color(0.0), still.color(0.2), still.color(1.0)), (RED, RED, BLUE));
        assert_eq!(still.color(0.5), [128, 0, 128, 255]);
        let round = Row::Loop(vec![RED, BLUE]);
        let (first, last) = (round.color(0.002), round.color(0.998));
        assert!(first.iter().zip(last).all(|(a, b)| a.abs_diff(b) < 4), "{first:?} {last:?}");
        assert_eq!(round.color(0.5), BLUE);
    }

    #[test]
    fn fading_into_nothing_keeps_the_colour() {
        assert_eq!(blend(RED, [0; 4], 0.5), [255, 0, 0, 128]);
    }

    #[test]
    fn a_gradient_lies_across_its_region() {
        let mut ramps = Ramps::default();
        let paint = Paint::from_json(&serde_json::json!({ "fade": ["#ff0000", "#0000ff"], "angle": 0 })).unwrap();
        let brush = Brush::new(&paint, &Inks::NOBODY, &mut ramps);
        let mut q = Quad::shape(50.0, 10.0, [50.0, 10.0], 0.0);
        brush.paint(&mut q, &Spot { region: [0.0, 0.0, 100.0, 20.0], ..Spot::default() }, 0.5);
        assert_eq!((q.ramp, q.row, q.tint), ([0.25, 0.75, 0.25, 0.75], 0.0, [255, 255, 255, 128]));
        // The same colours again: the same row.
        let again = Brush::new(&paint, &Inks::NOBODY, &mut ramps);
        assert!(matches!(again, Brush::Fade { row: 0.0, .. }));
        let mut atlas = Atlas::default();
        let tex = ramps.load(&mut atlas);
        let mut loads = Vec::new();
        atlas.take_loads(&mut loads);
        assert_eq!(loads.len(), 2);
        assert_eq!(ramps.load(&mut atlas), tex);
    }

    #[test]
    fn palettes_go_round() {
        let mut ramps = Ramps::default();
        let of = |by: &str| {
            let v = serde_json::json!({ "any": ["#ff0000", "#0000ff"], "by": by });
            Brush::new(&Paint::from_json(&v).unwrap(), &Inks { number: 3, ..Inks::NOBODY }, &mut Ramps::default())
        };
        let mut q = Quad::default();
        for (letter, want) in [(0, RED), (1, BLUE), (2, RED)] {
            of("letter").paint(&mut q, &Spot { letter, ..Spot::default() }, 1.0);
            assert_eq!(q.tint, want);
        }
        assert!(matches!(of("message"), Brush::Plain(BLUE)));
        for (key, want) in [(false, RED), (true, BLUE)] {
            of("key").paint(&mut q, &Spot { word: 5, key, ..Spot::default() }, 1.0);
            assert_eq!(q.tint, want);
        }
        assert!(!ramps.full());
        ramps.forget();
    }
}
