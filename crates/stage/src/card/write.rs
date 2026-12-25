//! Text with badges, emotes and labels in between.

use streamchat_draw::{Kind, Plane, Quad, Shape};
use streamchat_text::{Block, Even, Glyph, Kind as Sort, Lines, Look, Piece, Room, Side, Style, marks::Mark};

use super::boxes::{GLOW, inner_rect, out, padding};
use super::make::Maker;
use super::{ALONE, Group, Part, Skin, Unit};
use crate::colors::{Brush, Rgba, Spot};
use crate::design::{By, Cell, FONT, Face, Frame, Over, Paint};
use crate::pictures::PictureId;

/// How a stretch of text is written and painted.
pub(super) struct Voice {
    pub face: Face,
    pub group: Group,
    pub part: Part,
    pub shift: [f32; 2],
    /// Whether the letters stand on something light.
    pub light: bool,
    pub cells: Option<Cells>,
    /// None of it is broken as long as a line is long enough.
    pub whole: bool,
}

impl Voice {
    pub fn plain(face: Face, group: Group, part: Part, light: bool) -> Voice {
        Voice { face, group, part, shift: [0.0; 2], light, cells: None, whole: false }
    }
}

/// Boxes behind the lines, words or letters of a text.
pub(super) struct Cells {
    pub frame: Frame,
    pub by: Cell,
    /// Only a part of a line has them: the room at both ends is in the line already.
    pub within: bool,
}

/// Pixels of the design between the boxes of two lines, words or letters.
const BETWEEN: f32 = 3.0;

impl Cells {
    /// How much further apart the letters stand because each of them has a box.
    fn apart(&self, pad: &[f32; 4], scale: f32) -> f32 {
        if self.by == Cell::Letter { pad[0] + pad[2] + BETWEEN * scale } else { 0.0 }
    }
}

/// What can stand in a line besides letters. The room it takes there may be larger or smaller
/// than what is drawn.
pub(super) struct Thing {
    pub what: What,
    pub size: [f32; 2],
    pub part: Part,
    pub group: Group,
    pub shift: [f32; 2],
    pub turn: f32,
}

impl Thing {
    fn nothing(what: What) -> Thing {
        Thing { what, size: [0.0; 2], part: Part::Text, group: Group::Rest, shift: [0.0; 2], turn: 0.0 }
    }
}

pub(super) enum What {
    /// Free space.
    Gap,
    /// Free space that takes all there is.
    Spring,
    Sign {
        mark: &'static Mark,
        /// In this instead of its own colours, and whether it stands on something light.
        paint: Option<(Paint, bool)>,
    },
    /// A round dot.
    Dot(Paint),
    Film {
        id: PictureId,
        /// Written until the picture is there.
        char: Option<String>,
    },
    Portrait(Portrait),
    /// A label with a box of its own.
    Label(Box<Label>),
    /// A small thing in a disc or a box.
    Boxed(Box<Boxed>),
}

pub(super) struct Boxed {
    pub thing: Thing,
    pub frame: Frame,
    pub pad: [f32; 4],
}

/// Somebody's picture.
pub(super) struct Portrait {
    pub id: Option<PictureId>,
    /// Its first letter stands there when there is no picture.
    pub name: String,
    pub shape: Shape,
    pub bend: f32,
    /// Width and colour of the line around it.
    pub border: Option<(f32, Paint)>,
}

pub(super) struct Label {
    pub text: Paragraph,
    pub frame: Frame,
    pub pad: [f32; 4],
}

/// The numbers behind sizes: the voice next to whose letters a thing stands.
enum Bit {
    Text(String, u16),
    Thing([f32; 2], u16),
    /// Free space between two things: none at the beginning of a line.
    Gap(f32, u16),
}

/// Collects what a paragraph is made of.
#[derive(Default)]
pub(super) struct Writer {
    bits: Vec<Bit>,
    voices: Vec<Voice>,
    things: Vec<Thing>,
    /// Signs and names stand in their order, even if a name is Hebrew or Arabic.
    pub ordered: bool,
    /// The voice things are written next to, and which no line is lower than.
    pub main: u16,
    /// So many bits at the beginning stay in one line.
    together: usize,
}

impl Writer {
    pub fn is_empty(&self) -> bool {
        self.bits.is_empty()
    }

    pub fn voice(&mut self, voice: Voice) -> u16 {
        self.voices.push(voice);
        (self.voices.len() - 1) as u16
    }

    pub fn text(&mut self, text: &str, voice: u16) {
        if text.is_empty() {
            return;
        }
        let upper = self.voices[usize::from(voice)].face.upper;
        let text = if upper { text.to_uppercase() } else { text.to_string() };
        let held = self.together == self.bits.len();
        match self.bits.last_mut() {
            Some(Bit::Text(before, v)) if *v == voice && !held => before.push_str(&text),
            _ => self.bits.push(Bit::Text(text, voice)),
        }
    }

    /// Everything so far stays in one line.
    pub fn hold(&mut self) {
        self.together = self.bits.len();
    }

    /// `room`: the size of the place it takes in the line.
    pub fn thing(&mut self, thing: Thing, room: [f32; 2]) {
        self.things.push(thing);
        self.bits.push(Bit::Thing(room, self.main));
    }

    /// Free space, unless nothing stands before it.
    pub fn gap(&mut self, width: f32) {
        if !self.bits.is_empty() && width > 0.0 {
            self.things.push(Thing::nothing(What::Gap));
            self.bits.push(Bit::Gap(width, self.main));
        }
    }

    /// Free space, whatever stands before it.
    pub fn room(&mut self, width: f32) {
        self.thing(Thing::nothing(What::Gap), [width, 0.0]);
    }

    /// Whatever comes now stands at the far end of the line.
    pub fn spring(&mut self, least: f32) {
        self.thing(Thing::nothing(What::Spring), [least.max(0.0), 0.0]);
    }

    /// Free space with nothing behind it is none.
    pub fn end(&mut self) {
        while self.things.last().is_some_and(|t| matches!(t.what, What::Spring))
            && matches!(self.bits.last(), Some(Bit::Thing(..)))
        {
            self.things.pop();
            self.bits.pop();
        }
    }
}

/// A text broken into lines.
pub(super) struct Paragraph {
    pub block: Block,
    voices: Vec<Voice>,
    things: Vec<Thing>,
    /// The room around it that the boxes behind its lines and words need, and what bending the
    /// lines makes it higher and lower: left, top, right, bottom.
    around: [f32; 4],
    bent: bool,
}

impl Paragraph {
    pub fn size(&self) -> [f32; 2] {
        let [l, t, r, b] = self.around;
        [self.block.size[0] + l + r, self.block.size[1] + t + b]
    }

    /// From where to where something is to be seen in the line, if it is there.
    pub fn extent(&self, part: Part) -> Option<[f32; 2]> {
        let is_part = |l: &&streamchat_text::Letter| match l.kind {
            Sort::Room(n) => self.things[n as usize].part == part,
            _ => self.face_of(l).part == part,
        };
        self.block.letters.iter().filter(is_part).fold(None, |all: Option<[f32; 2]>, l| {
            let [from, to] = [l.at[0], l.at[0] + l.size[0]];
            Some(all.map_or([from, to], |a| [a[0].min(from), a[1].max(to)]))
        })
    }

    /// How high the first line is.
    pub fn first_line(&self) -> f32 {
        let of = |n: u32| self.block.letters.iter().find(|l| l.line == n).map(|l| l.base);
        match (of(0), of(1)) {
            // All lines of a text are about equally high.
            (Some(first), Some(second)) => (second - first).min(self.size()[1]),
            _ => self.size()[1],
        }
    }

    /// The distance from the top to the feet of the letters of the first line.
    pub fn first_base(&self) -> f32 {
        self.around[1] + self.block.letters.iter().find(|l| l.line == 0).map_or(0.0, |l| l.base)
    }

    /// Moves every line to its side of a box this wide.
    pub fn align(&mut self, width: f32, side: Side) {
        self.block.align(width - self.around[0] - self.around[2], side);
    }

    /// Makes a single line as wide as this by moving apart what stands on both sides of a spring.
    pub fn stretch(&mut self, width: f32) {
        let is_spring = |l: &streamchat_text::Letter| matches!(l.kind, Sort::Room(n) if matches!(self.things[n as usize].what, What::Spring));
        let free = width - self.size()[0];
        if free <= 0.0 || self.block.lines != 1 {
            return;
        }
        // Letters come as they stand in the line: what is behind the spring is right of it, even if
        // the spring itself takes no room.
        let Some(at) = self.block.letters.iter().position(is_spring) else { return };
        self.block.letters[at + 1..].iter_mut().for_each(|l| l.at[0] += free);
        self.block.glyphs.iter_mut().filter(|g| g.letter as usize > at).for_each(|g| g.at[0] += free);
        self.block.size[0] += free;
    }

    fn face_of(&self, letter: &streamchat_text::Letter) -> &Voice {
        &self.voices[usize::from(letter.style).min(self.voices.len() - 1)]
    }
}

/// One coat of paint on the letters.
struct Coat {
    look: Look,
    shift: [f32; 2],
    brush: Brush,
    alpha: f32,
    add: f32,
}

/// Boxes behind lines that are closer to each other than this part of the letters' size touch.
const SLIT: f32 = 0.16;

/// Haze, shadow, glow, outline, letters: each of them for the whole paragraph before the next one.
const LAYERS: usize = 5;

fn eighths(px: f32) -> u16 {
    (px * 8.0).round().clamp(0.0, 4000.0) as u16
}

fn look(wide: f32, sigma: f32) -> Look {
    match (eighths(wide), eighths(sigma)) {
        (0, 0..=2) => Look::Plain,
        (w, 0..=2) => Look::Wide(w),
        (w, s) => Look::Soft(w, s),
    }
}

/// The nearest whole pixel. What lies in the middle between two goes to the lower one, so that a box
/// and what stands in it go the same way.
fn whole(v: f32) -> f32 {
    (v + 0.5).floor()
}

impl Maker<'_, '_> {
    /// How the font is asked for the letters of a voice. `pad`: the room around them in the boxes
    /// behind its words or letters.
    fn style(&self, v: &Voice, pad: &[f32; 4]) -> Style {
        let s = self.scale;
        // Boxes that stand side by side need room between the words or letters.
        let by = v.cells.as_ref().map(|c| c.by);
        let size = (v.face.size * s).max(1.0);
        let higher = if matches!(by, Some(Cell::Word | Cell::Letter)) { pad[1] + pad[3] + BETWEEN * s } else { 0.0 };
        Style {
            family: self.family(&v.face),
            size,
            weight: v.face.weight,
            wide: v.face.width / 100.0,
            italic: v.face.italic,
            spacing: v.face.spacing * s + v.cells.as_ref().map_or(0.0, |c| c.apart(pad, s)),
            words: if by == Some(Cell::Word) { pad[0] + pad[2] } else { 0.0 },
            line: v.face.line / 100.0 + higher / size,
            whole: v.whole,
        }
    }

    /// As much of a name as fits, together with what is written around it.
    pub(super) fn fitting(&mut self, voice: &Voice, name: &str, around: &str, width: f32) -> String {
        let pad = voice.cells.as_ref().map_or([0.0; 4], |c| padding(&c.frame, self.scale));
        let style = self.style(voice, &pad);
        let name = if voice.face.upper { name.to_uppercase() } else { name.to_string() };
        let styles = std::slice::from_ref(&style);
        let taken = self.t.fonts.lay(&[Piece::Text(around, 0)], styles, &Lines::default()).size[0];
        self.t.fonts.shortened(&name, &style, width - taken).unwrap_or(name)
    }

    /// Breaks into lines. `most`: how many of them at most, 0: any number.
    pub(super) fn lay(&mut self, mut w: Writer, width: f32, most: u32, even: Even) -> Paragraph {
        if w.voices.is_empty() {
            w.voices.push(Voice::plain(Face::default(), Group::Rest, Part::Text, false));
        }
        let s = self.scale;
        let pads: Vec<[f32; 4]> =
            w.voices.iter().map(|v| v.cells.as_ref().map_or([0.0; 4], |c| padding(&c.frame, s))).collect();
        let styles: Vec<Style> = w.voices.iter().zip(&pads).map(|(v, pad)| self.style(v, pad)).collect();
        let mut around = [0.0f32; 4];
        for (_, pad) in w.voices.iter().zip(&pads).filter(|(v, _)| v.cells.as_ref().is_some_and(|c| !c.within)) {
            around = [around[0].max(pad[0]), 0.0, around[2].max(pad[2]), 0.0];
        }
        let mut room = 0;
        let pieces: Vec<Piece<'_>> = w
            .bits
            .iter()
            .map(|b| match b {
                Bit::Text(t, voice) => Piece::Text(t, *voice),
                Bit::Thing(size, by) => {
                    room += 1;
                    Piece::Room(Room { id: room - 1, size: *size, blank: false, by: *by })
                }
                Bit::Gap(width, by) => {
                    room += 1;
                    Piece::Room(Room { id: room - 1, size: [*width, 0.0], blank: true, by: *by })
                }
            })
            .collect();
        let bend = w.voices.iter().map(|v| v.face.bend).find(|b| *b != 0.0).unwrap_or(0.0);
        let merge = !self.apart && bend == 0.0;
        let width = (width - around[0] - around[2]).max(1.0);
        let lines = Lines { width, most, merge, ltr: w.ordered, even, main: w.main, together: w.together };
        let block = self.t.fonts.lay(&pieces, &styles, &lines);
        for l in &block.letters {
            let pad = pads[usize::from(l.style).min(pads.len() - 1)];
            around[1] = around[1].max(pad[1] - l.at[1]);
            around[3] = around[3].max(l.at[1] + l.size[1] + pad[3] - block.size[1]);
        }
        let bent = bend != 0.0;
        if bent {
            let deep = block.ends().iter().map(|e| Arc::new(e[1] - e[0], bend).depth()).fold(0.0, f32::max);
            around[if bend > 0.0 { 3 } else { 1 }] += deep;
        }
        Paragraph { block, voices: w.voices, things: w.things, around, bent }
    }

    fn family(&self, face: &Face) -> String {
        let named = [&face.font, &self.font].into_iter().find(|f| !f.trim().is_empty());
        named.map_or(FONT, String::as_str).to_string()
    }

    fn coats(&mut self, voice: &Voice) -> Vec<(usize, Coat)> {
        let (face, light, s) = (&voice.face, voice.light, self.scale);
        let all = face.alpha / 100.0;
        let outline = face.outline * s;
        let mut coats = Vec::new();
        for (layer, f) in [&face.haze, &face.shadow].into_iter().enumerate().filter(|(_, f)| f.alpha > 0.0) {
            let look = look(outline + f.spread * s, f.blur * s / 2.0);
            let (shift, brush) = ([f.x * s, f.y * s], self.letter_brush(&f.paint, light));
            coats.push((layer, Coat { look, shift, brush, alpha: all * f.alpha / 100.0, add: 0.0 }));
        }
        if face.glow.size > 0.0 && face.glow.power > 0.0 {
            let size = face.glow.size * s;
            let brush = self.letter_brush(&face.glow.paint, light);
            for coat in 0..3 {
                let alpha = (face.glow.power / 100.0 - coat as f32).min(1.0) * all;
                if alpha > 0.01 {
                    let look = look(outline + size * 0.14, size * 0.4);
                    coats.push((2, Coat { look, shift: [0.0; 2], brush: brush.clone(), alpha, add: GLOW }));
                }
            }
        }
        if outline > 0.0 {
            let brush = self.letter_brush(&face.outline_paint, light);
            coats.push((3, Coat { look: look(outline, 0.0), shift: [0.0; 2], brush, alpha: all, add: 0.0 }));
        }
        let brush = self.letter_brush(&face.paint, light);
        coats.push((4, Coat { look: Look::Plain, shift: [0.0; 2], brush, alpha: all, add: 0.0 }));
        coats
    }

    /// Paints a paragraph with its upper left corner at `at`.
    pub(super) fn paragraph(&mut self, p: &Paragraph, at: [f32; 2]) {
        let at = [at[0] + p.around[0], whole(at[1] + p.around[1])];
        let from = (self.out.len(), self.letters.len(), self.words.len());
        let units = self.count(p, at);
        self.cells(p, at, &units);
        let coats: Vec<Vec<(usize, Coat)>> = p.voices.iter().map(|v| self.coats(v)).collect();
        let regions = Regions::new(p, at);
        let keys = if coats.iter().flatten().any(|c| c.1.brush.is_by(By::Key)) { keywords(p) } else { Vec::new() };
        for layer in 0..LAYERS {
            for g in &p.block.glyphs {
                let l = &p.block.letters[g.letter as usize];
                let voice = p.face_of(l);
                let of_voice = &coats[usize::from(l.style).min(coats.len() - 1)];
                for (_, coat) in of_voice.iter().filter(|c| c.0 == layer) {
                    let from = [0, 1].map(|a| at[a] + voice.shift[a] + coat.shift[a]);
                    let unit = units[g.letter as usize];
                    let spot = Spot {
                        word: self.letters.get(unit as usize).map_or(0, |u| self.words[u.word as usize].number),
                        letter: self.letters.get(unit as usize).map_or(0, |u| u.number),
                        key: keys.contains(&(l.line, l.word)),
                        region: regions.of(p, g.letter as usize, coat.brush.over()),
                    };
                    self.letter(g, from, coat, &spot, voice.part, unit);
                }
            }
        }
        for (i, l) in p.block.letters.iter().enumerate() {
            if let Sort::Room(n) = l.kind {
                self.stand(&p.things[n as usize], [at[0] + l.at[0], at[1] + l.at[1]], l.size, units[i]);
            }
        }
        if p.bent {
            self.bend(p, at, from);
        }
    }

    /// Boxes behind the lines, words or letters.
    fn cells(&mut self, p: &Paragraph, at: [f32; 2], units: &[u32]) {
        for (n, voice) in p.voices.iter().enumerate() {
            let Some(cells) = &voice.cells else { continue };
            let (pad, out) = (padding(&cells.frame, self.scale), out(&cells.frame, self.scale));
            // A small sign, or a letter of another font, gets a box as high as those of the words
            // around it.
            let letter = |l: &&streamchat_text::Letter| l.kind == Sort::Glyphs && usize::from(l.style) == n;
            let first = p.block.letters.iter().find(letter);
            let high = first.map_or([0.0; 2], |l| [l.base - l.at[1], l.at[1] + l.size[1] - l.base]);
            // One rectangle for each line, word or letter, and the first letter of it.
            let mut all: Vec<(u32, [f32; 4], u32)> = Vec::new();
            for (i, l) in p.block.letters.iter().enumerate() {
                // From the left, and how wide.
                let (off, wide) = match l.kind {
                    Sort::Glyphs if usize::from(l.style) == n => (0.0, l.size[0] - cells.apart(&pad, self.scale)),
                    Sort::Room(k) => {
                        let t = &p.things[k as usize];
                        if t.group != voice.group || matches!(t.what, What::Gap | What::Spring) {
                            continue;
                        }
                        let wide = if cells.by == Cell::Line { l.size[0] } else { t.size[0] };
                        ((l.size[0] - wide) / 2.0, wide)
                    }
                    _ => continue,
                };
                let id = match cells.by {
                    Cell::Line => l.line,
                    Cell::Word => l.word,
                    Cell::Letter => i as u32,
                };
                let x = at[0] + l.at[0] + voice.shift[0] + off;
                let mut ends = [l.at[1], l.at[1] + l.size[1]];
                if first.is_some() {
                    ends = [ends[0].min(l.base - high[0]), ends[1].max(l.base + high[1])];
                }
                let [top, bottom] = ends.map(|y| at[1] + voice.shift[1] + y);
                let rect = [x, top, x + wide, bottom];
                match all.last_mut() {
                    Some((last, r, _)) if *last == id => {
                        *r = [r[0].min(rect[0]), r[1].min(rect[1]), r[2].max(rect[2]), r[3].max(rect[3])];
                    }
                    _ => all.push((id, rect, units[i])),
                }
            }
            let mut before: Option<[f32; 4]> = None;
            for (_, r, unit) in all {
                let mut rect = [r[0] - pad[0] - out, r[1] - pad[1], r[2] + pad[2] + out, r[3] + pad[3]].map(f32::round);
                if let (Cell::Line, Some(b)) = (cells.by, before) {
                    // Lines stand on each other: two layers of a translucent colour would show,
                    // and so would a slit that is there in one font and not in another.
                    if rect[1] - b[3] < voice.face.size * self.scale * SLIT {
                        rect[1] = b[3];
                    }
                }
                before = Some(rect);
                let from = self.out.len();
                self.frame(&cells.frame, rect, voice.part);
                if cells.by != Cell::Line {
                    self.out[from..].iter_mut().for_each(|s| s.letter = unit);
                }
            }
        }
    }

    /// `from`: where the paragraph begins.
    fn letter(&mut self, g: &Glyph, from: [f32; 2], coat: &Coat, spot: &Spot, part: Part, unit: u32) {
        let [x, y] = [from[0] + g.at[0], from[1] + g.at[1]];
        // Letters stand on whole pixels in height and on quarters of one across.
        let quarters = (x * 4.0).round() as i32;
        let soft = matches!(coat.look, Look::Soft(..));
        let part = if soft { Part::Shade } else { part };
        let sub = if soft { 0 } else { quarters.rem_euclid(4) as u8 };
        let Some(stamp) = self.t.glyphs.letter(self.t.fonts, self.t.atlas, g.face, g.id, sub, coat.look) else {
            return;
        };
        let x = if soft { x } else { quarters.div_euclid(4) as f32 };
        let mut quad = stamp.at(x, if soft { y } else { y.round() });
        if stamp.colored {
            quad.tint = [255, 255, 255, (coat.alpha.clamp(0.0, 1.0) * 255.0).round() as u8];
            self.put(quad, Skin::Image(stamp.tex), part, unit, 0.0);
            return;
        }
        coat.brush.paint(&mut quad, spot, coat.alpha);
        quad.add = coat.add;
        self.put(quad, Skin::Mask(stamp.tex), part, unit, coat.brush.run());
    }

    /// Gives every letter and every word its number. Returns the number for each letter of the
    /// block.
    fn count(&mut self, p: &Paragraph, at: [f32; 2]) -> Vec<u32> {
        let letters = &p.block.letters;
        if self.fixed {
            return vec![ALONE; letters.len()];
        }
        let mut order: Vec<usize> = (0..letters.len()).filter(|i| self.counts(p, *i)).collect();
        order.sort_unstable_by_key(|i| letters[*i].number);
        let mut units = vec![ALONE; letters.len()];
        let mut word_now = None;
        for i in order {
            let l = &letters[i];
            let voice = p.face_of(l);
            let (group, em, shift) = match l.kind {
                Sort::Room(n) => (p.things[n as usize].group, l.size[1], [0.0; 2]),
                _ => (voice.group, voice.face.size * self.scale, voice.shift),
            };
            let from = [at[0] + l.at[0] + shift[0], at[1] + l.at[1] + shift[1]];
            let rect = [from[0], from[1], from[0] + l.size[0], from[1] + l.size[1]];
            if word_now != Some(l.word) {
                word_now = Some(l.word);
                let [number, in_group] = self.word_count.next(group);
                let word = Unit { em, group, number, in_group, line: l.line, ..Unit::default() };
                self.words.push(word);
                self.word_boxes.push(rect);
            }
            let word = self.words.len() - 1;
            let b = &mut self.word_boxes[word];
            *b = [b[0].min(rect[0]), b[1].min(rect[1]), b[2].max(rect[2]), b[3].max(rect[3])];
            self.words[word].pivot = [(b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0];
            self.words[word].size = [b[2] - b[0], b[3] - b[1]];
            let [number, in_group] = self.letter_count.next(group);
            units[i] = self.letters.len() as u32;
            self.letters.push(Unit {
                pivot: [(rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0],
                size: l.size,
                em,
                group,
                number,
                in_group,
                word: word as u32,
                line: l.line,
            });
        }
        units
    }

    /// Whether it is something that can move on its own: a label brings its own letters.
    fn counts(&self, p: &Paragraph, i: usize) -> bool {
        match p.block.letters[i].kind {
            Sort::Space => false,
            Sort::Glyphs => true,
            Sort::Room(n) => !matches!(p.things[n as usize].what, What::Gap | What::Spring | What::Label(_)),
        }
    }

    /// Draws a thing into its place in the line.
    fn stand(&mut self, thing: &Thing, at: [f32; 2], room: [f32; 2], unit: u32) {
        let [w, h] = thing.size;
        let x = at[0] + thing.shift[0];
        let y = whole(at[1] + thing.shift[1] + (room[1] - h) / 2.0);
        let from = (self.out.len(), self.letters.len(), self.words.len());
        match &thing.what {
            What::Gap | What::Spring => return,
            What::Sign { mark, paint } => {
                self.sign(mark, paint.as_ref(), [x.round(), y], h, thing.part, unit);
            }
            What::Dot(paint) => {
                let half = [w / 2.0, h / 2.0];
                let quad = Quad { bend: half[0], ..Quad::shape(x + half[0], y + half[1], half, 1.0) };
                self.coloured(quad, Skin::None, paint, None, thing.part, unit);
            }
            What::Film { id, char } => {
                let x = x + (room[0] - w) / 2.0;
                self.film(*id, [x.round(), y, w, h], thing.part, unit);
                if let Some(char) = char {
                    self.instead = Some(*id);
                    self.stand_in(char, [x + w / 2.0, y + h / 2.0], h * 0.8, [255; 4], thing.part, unit);
                    self.instead = None;
                }
            }
            What::Portrait(p) => self.portrait(p, [x.round(), y, w, h], thing.part, unit),
            What::Label(l) => {
                let x = x.round();
                self.frame(&l.frame, inner_rect(&l.frame, [x, y], thing.size, self.scale), thing.part);
                self.paragraph(&l.text, [x + l.pad[0], y + l.pad[1]]);
            }
            What::Boxed(b) => {
                let at = [x.round(), y];
                self.frame(&b.frame, inner_rect(&b.frame, at, thing.size, self.scale), thing.part);
                // The box moves with what stands in it.
                self.out[from.0..].iter_mut().for_each(|s| s.letter = unit);
                self.stand(&b.thing, [at[0] + b.pad[0], at[1] + b.pad[1]], b.thing.size, unit);
            }
        }
        if thing.turn != 0.0 {
            self.moved(from, &Plane::turn(thing.turn).around(x + w / 2.0, y + h / 2.0));
        }
    }

    fn sign(
        &mut self,
        mark: &'static Mark,
        paint: Option<&(Paint, bool)>,
        at: [f32; 2],
        px: f32,
        part: Part,
        unit: u32,
    ) {
        let px = px.round().max(1.0) as u32;
        let Some(stamp) = self.t.glyphs.sign(self.t.fonts, self.t.atlas, mark, px, paint.is_none()) else { return };
        let quad = stamp.at(at[0], at[1]);
        match paint {
            Some((paint, light)) => self.coloured(quad, Skin::Mask(stamp.tex), paint, Some(*light), part, unit),
            None => self.put(quad, Skin::Image(stamp.tex), part, unit, 0.0),
        }
    }

    /// One quad in a paint that covers just this quad. `light`: it is read like letters, on
    /// something light or dark.
    fn coloured(&mut self, mut quad: Quad, skin: Skin, paint: &Paint, light: Option<bool>, part: Part, unit: u32) {
        let brush = match light {
            Some(light) => self.letter_brush(paint, light),
            None => self.brush(paint),
        };
        let spot = Spot { word: self.number, letter: self.number, region: quad.bounds(), ..Spot::default() };
        brush.paint(&mut quad, &spot, 1.0);
        self.put(quad, skin, part, unit, brush.run());
    }

    /// A whole picture: left, top, width, height.
    pub(super) fn film(&mut self, id: PictureId, [x, y, w, h]: [f32; 4], part: Part, unit: u32) {
        self.pictures.push(id);
        // One pixel more on every side: a smooth edge when it is turned.
        let half = [w / 2.0, h / 2.0];
        let on = [-half[0] - 1.0, -half[1] - 1.0, half[0] + 1.0, half[1] + 1.0];
        let quad = Quad {
            uv: [-1.0 / w, -1.0 / h, 1.0 + 1.0 / w, 1.0 + 1.0 / h],
            on,
            half: [half[0] + 3.0, half[1] + 3.0],
            kind: Kind::Picture,
            ..Quad::default()
        };
        self.put(quad.spread(x + half[0], y + half[1]), Skin::Film(id), part, unit, 0.0);
    }

    fn portrait(&mut self, p: &Portrait, [x, y, w, h]: [f32; 4], part: Part, unit: u32) {
        let half = [w / 2.0, h / 2.0];
        let middle = [x + half[0], y + half[1]];
        let form = |kind: Kind| Quad {
            bend: p.bend.min(half[0].min(half[1])),
            shape: p.shape,
            kind,
            ..Quad::shape(middle[0], middle[1], half, 1.0)
        };
        self.instead = p.id;
        self.put(Quad { tint: self.inks.disc(), ..form(Kind::Fill) }, Skin::None, part, unit, 0.0);
        if let Some(first) = p.name.trim_start_matches('@').chars().next() {
            self.stand_in(&first.to_uppercase().to_string(), middle, w.min(h) * 0.5, [255; 4], part, unit);
        }
        self.instead = None;
        if let Some(id) = p.id {
            self.pictures.push(id);
            let uv = [-0.5 / half[0], -0.5 / half[1], 1.0 + 0.5 / half[0], 1.0 + 0.5 / half[1]];
            self.put(Quad { uv, ..form(Kind::Picture) }, Skin::Film(id), part, unit, 0.0);
        }
        if let Some((line, paint)) = &p.border {
            let brush = self.brush(paint);
            let mut quad = Quad { line: *line, ..form(Kind::Ring) };
            brush.paint(&mut quad, &Spot { region: [x, y, x + w, y + h], ..Spot::default() }, 1.0);
            self.put(quad, Skin::None, part, unit, brush.run());
        }
    }

    /// A character in the middle of a place, until something better comes.
    fn stand_in(&mut self, text: &str, middle: [f32; 2], size: f32, ink: Rgba, part: Part, unit: u32) {
        let style = Style {
            family: self.family(&Face::default()),
            size: size.max(1.0),
            weight: 700.0,
            wide: 1.0,
            italic: false,
            spacing: 0.0,
            words: 0.0,
            line: 1.0,
            whole: false,
        };
        let lines = Lines { width: 1e6, most: 1, ..Lines::default() };
        let block = self.t.fonts.lay(&[Piece::Text(text, 0)], &[style], &lines);
        let coat = Coat { look: Look::Plain, shift: [0.0; 2], brush: Brush::Plain(ink), alpha: 1.0, add: 0.0 };
        // In the middle by what is to be seen, not by the line it would stand in.
        let mut seen = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for g in &block.glyphs {
            let stamp = self.t.glyphs.letter(self.t.fonts, self.t.atlas, g.face, g.id, 0, Look::Plain);
            if let Some([x, y, w, h]) = stamp.map(|s| s.middle()) {
                let [x, y] = [x + g.at[0], y + g.at[1]];
                seen = [seen[0].min(x - w), seen[1].min(y - h), seen[2].max(x + w), seen[3].max(y + h)];
            }
        }
        if seen[0] > seen[2] {
            return;
        }
        let at = [middle[0] - (seen[0] + seen[2]) / 2.0, middle[1] - (seen[1] + seen[3]) / 2.0];
        for g in &block.glyphs {
            self.letter(g, at, &coat, &Spot::default(), part, unit);
        }
    }

    /// Bends every line into an arc.
    fn bend(&mut self, p: &Paragraph, at: [f32; 2], from: (usize, usize, usize)) {
        let bend = p.voices.iter().map(|v| v.face.bend).find(|b| *b != 0.0).unwrap_or(0.0);
        let ends = p.block.ends();
        let base = |line: u32| p.block.letters.iter().find(|l| l.line == line).map_or(0.0, |l| at[1] + l.base);
        let ways: Vec<Plane> = self.letters[from.1..]
            .iter()
            .map(|u| {
                let e = ends.get(u.line as usize).copied().unwrap_or_default();
                Arc::new(e[1] - e[0], bend).way(u.pivot[0], at[0] + (e[0] + e[1]) / 2.0, base(u.line))
            })
            .collect();
        for s in &mut self.out[from.0..] {
            if let Some(way) = (s.letter as usize).checked_sub(from.1).and_then(|i| ways.get(i)) {
                s.quad = s.quad.moved(way);
            }
        }
        for (u, way) in self.letters[from.1..].iter_mut().zip(&ways) {
            u.pivot = way.point(u.pivot[0], u.pivot[1]);
        }
    }

    /// Moves everything that was added since `from`.
    pub(super) fn moved(&mut self, from: (usize, usize, usize), way: &Plane) {
        for s in &mut self.out[from.0..] {
            s.quad = s.quad.moved(way);
        }
        for u in self.letters[from.1..].iter_mut().chain(&mut self.words[from.2..]) {
            u.pivot = way.point(u.pivot[0], u.pivot[1]);
        }
    }
}

pub(super) fn side(lines: crate::design::Lines) -> Side {
    match lines {
        crate::design::Lines::Start => Side::Start,
        crate::design::Lines::Center => Side::Center,
        crate::design::Lines::End => Side::End,
    }
}

/// A line of text on a part of a circle.
struct Arc {
    /// Below 0: the middle hangs down.
    radius: f32,
    angle: f32,
}

impl Arc {
    fn new(length: f32, bend: f32) -> Arc {
        let angle = bend / 100.0 * std::f32::consts::PI;
        Arc { radius: length.max(1.0) / angle, angle }
    }

    /// How much lower the ends are than the middle.
    fn depth(&self) -> f32 {
        (self.radius * (1.0 - (self.angle / 2.0).cos())).abs()
    }

    fn way(&self, x: f32, middle: f32, base: f32) -> Plane {
        let turn = (x - middle) / self.radius;
        let to = [middle + self.radius * turn.sin(), base + self.radius * (1.0 - turn.cos())];
        Plane::turn(turn.to_degrees()).around(x, base).then(&Plane::shift(to[0] - x, to[1] - base))
    }
}

/// The longest word of every line, unless it stands there alone or is a short one: the line and the
/// number of the word.
fn keywords(p: &Paragraph) -> Vec<(u32, u32)> {
    /// Fewer letters say nothing.
    const LONG: usize = 4;
    // The line, the word, how wide it is there and how many letters it has.
    let mut words: Vec<(u32, u32, f32, usize)> = Vec::new();
    for l in p.block.letters.iter().filter(|l| l.kind == Sort::Glyphs && p.face_of(l).group == Group::Text) {
        match words.iter_mut().find(|w| (w.0, w.1) == (l.line, l.word)) {
            Some(w) => (w.2, w.3) = (w.2 + l.size[0], w.3 + 1),
            None => words.push((l.line, l.word, l.size[0], 1)),
        }
    }
    let longest = |line: u32| {
        let here = || words.iter().filter(move |w| w.0 == line);
        let best = here().max_by(|a, b| a.2.total_cmp(&b.2)).filter(|w| w.3 >= LONG && here().count() > 1);
        best.map(|w| (w.0, w.1))
    };
    (0..p.block.lines).filter_map(longest).collect()
}

/// What a gradient covers, for every letter.
struct Regions {
    voices: Vec<[f32; 4]>,
    lines: Vec<[f32; 4]>,
    words: Vec<[f32; 4]>,
    letters: Vec<[f32; 4]>,
    count: usize,
}

impl Regions {
    fn new(p: &Paragraph, at: [f32; 2]) -> Regions {
        let none = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        let count = p.block.lines as usize;
        let mut r = Regions {
            voices: vec![none; p.voices.len()],
            lines: vec![none; p.voices.len() * count],
            words: vec![none; p.block.words as usize],
            letters: Vec::with_capacity(p.block.letters.len()),
            count,
        };
        let join = |a: &mut [f32; 4], b: [f32; 4]| {
            *a = [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])];
        };
        for l in &p.block.letters {
            let voice = usize::from(l.style).min(p.voices.len() - 1);
            let [x, y] = [0, 1].map(|a| at[a] + l.at[a] + p.voices[voice].shift[a]);
            let rect = [x, y, x + l.size[0], y + l.size[1]];
            r.letters.push(rect);
            if l.kind == Sort::Glyphs {
                join(&mut r.voices[voice], rect);
                join(&mut r.lines[voice * count + l.line as usize], rect);
                join(&mut r.words[l.word as usize], rect);
            }
        }
        r
    }

    fn of(&self, p: &Paragraph, letter: usize, over: Over) -> [f32; 4] {
        let l = &p.block.letters[letter];
        let voice = usize::from(l.style).min(p.voices.len() - 1);
        match over {
            Over::All => self.voices[voice],
            Over::Line => self.lines[voice * self.count + l.line as usize],
            Over::Word => self.words[l.word as usize],
            Over::Letter => self.letters[letter],
        }
    }
}
