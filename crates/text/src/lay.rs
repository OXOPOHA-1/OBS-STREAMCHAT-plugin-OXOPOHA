//! Breaking a text into lines and finding the place of every letter.

use std::borrow::Cow;
use std::ops::Range;

use parley::{
    BaseDirection, BreakReason, FontFamily, FontFamilyName, FontFeatures, FontStyle, FontWeight, FontWidth,
    GenericFamily, InlineBox, Layout, OverflowWrap, StyleProperty, TextWrapMode, VerticalAlign,
};
use skrifa::MetadataProvider;
use skrifa::instance::{LocationRef, NormalizedCoord, Size};

use crate::draw::{Face, FaceKey};
use crate::ties::ties;
use crate::{FaceId, Fonts};

/// Stands for a [`Piece::Room`] in the text.
pub(crate) const PLACEHOLDER: char = '\u{FFFC}';
/// How high the box of a letter is, compared with its size: enough for "Й" and "у". The middle of
/// the capital letters is its middle, whatever the font says about its own height.
const LETTER: f32 = 1.3;
/// The height of the capital letters where a font does not tell.
const CAPITAL: f32 = 0.7;

/// How a stretch of text is written.
#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    pub family: String,
    pub size: f32,
    pub weight: f32,
    /// How wide the letters are, 1 as usual: only fonts that have wider or narrower ones change.
    pub wide: f32,
    pub italic: bool,
    /// Between the letters, in pixels.
    pub spacing: f32,
    /// Between the words, in pixels, besides the space itself.
    pub words: f32,
    /// The distance from line to line, compared with the size of the letters.
    pub line: f32,
    /// What is written in it stays in one line if that is long enough.
    pub whole: bool,
}

/// What a text is put together from.
#[derive(Clone, Copy, Debug)]
pub enum Piece<'a> {
    /// The number says which of the styles.
    Text(&'a str, u16),
    /// Free space for something else, a badge or an emote, in the middle of the line.
    Room(Room),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Room {
    pub id: u32,
    pub size: [f32; 2],
    /// Nothing stands in it: at the beginning and at the end of a line it is left out, as a space
    /// would be.
    pub blank: bool,
    /// Its middle is that of the capital letters of this style.
    pub by: u16,
}

/// Which side the lines keep to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Side {
    #[default]
    Start,
    Center,
    End,
}

/// What is done about lines of different lengths.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Even {
    #[default]
    No,
    /// Only that no short word is left alone in the last line.
    Last,
    /// Lines are broken a little earlier, so that all of them are about equally long.
    All,
}

#[derive(Clone, Copy, Debug)]
pub struct Lines {
    /// Longer lines are broken.
    pub width: f32,
    /// What does not fit into this many lines is replaced by "…"; 0: no limit.
    pub most: u32,
    /// Letters that may merge into one: off when each of them moves on its own.
    pub merge: bool,
    /// Things stand from left to right even if the first word is Hebrew or Arabic.
    pub ltr: bool,
    pub even: Even,
    /// The style no line is lower than.
    pub main: u16,
    /// So many pieces at the beginning stay in one line, if that is long enough.
    pub together: usize,
}

impl Default for Lines {
    fn default() -> Lines {
        Lines { width: f32::MAX, most: 0, merge: true, ltr: false, even: Even::No, main: 0, together: 0 }
    }
}

/// Longer texts are not made even: nobody notices.
const EVEN: usize = 4;
/// Nobody looks for a single word at the end of more lines than this.
const MANY: usize = 20;
/// A last line shorter than this part of the width looks forgotten.
const ALONE: f32 = 0.4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Glyphs,
    Space,
    Room(u32),
}

/// What a reader sees as one letter: possibly several characters, or a whole emoji.
#[derive(Clone, Debug)]
pub struct Letter {
    pub kind: Kind,
    /// The upper left corner of the box it takes in its line.
    pub at: [f32; 2],
    pub size: [f32; 2],
    pub base: f32,
    /// Counted in the order of reading. Spaces have the numbers of the letter before them.
    pub line: u32,
    pub word: u32,
    pub number: u32,
    pub style: u16,
    /// Which of [`Block::glyphs`] it is made of.
    pub glyphs: Range<u32>,
    text: Range<usize>,
}

#[cfg(test)]
impl Letter {
    pub fn text(&self) -> Range<usize> {
        self.text.clone()
    }
}

/// One drawing from a font.
#[derive(Clone, Copy, Debug)]
pub struct Glyph {
    pub face: FaceId,
    pub id: u32,
    /// Where the pen stands.
    pub at: [f32; 2],
    /// Which of [`Block::letters`].
    pub letter: u32,
}

/// A text with a place for everything in it.
#[derive(Clone, Debug, Default)]
pub struct Block {
    pub letters: Vec<Letter>,
    pub glyphs: Vec<Glyph>,
    pub size: [f32; 2],
    pub lines: u32,
    pub words: u32,
    /// How many letters, without spaces.
    pub count: u32,
    /// Something did not fit.
    pub cut: bool,
    /// Whether it is read from right to left.
    pub rtl: bool,
}

impl Block {
    /// The left and the right end of what is to be seen of every line.
    pub fn ends(&self) -> Vec<[f32; 2]> {
        let mut ends = vec![[f32::MAX, f32::MIN]; self.lines as usize];
        for l in self.letters.iter().filter(|l| l.kind != Kind::Space) {
            let e = &mut ends[l.line as usize];
            *e = [e[0].min(l.at[0]), e[1].max(l.at[0] + l.size[0])];
        }
        ends.into_iter().map(|e| if e[0] > e[1] { [0.0; 2] } else { e }).collect()
    }

    /// Moves every line to its side of a box this wide. The block itself is only as wide as its
    /// longest line.
    pub fn align(&mut self, width: f32, side: Side) {
        let ends = self.ends();
        let shift: Vec<f32> = ends
            .iter()
            .map(|[from, to]| {
                let free = (width - (to - from)).max(0.0);
                let part = match (side, self.rtl) {
                    (Side::Center, _) => 0.5,
                    (Side::Start, false) | (Side::End, true) => 0.0,
                    (Side::Start, true) | (Side::End, false) => 1.0,
                };
                free * part - from
            })
            .collect();
        for l in &mut self.letters {
            l.at[0] += shift[l.line as usize];
        }
        for g in &mut self.glyphs {
            g.at[0] += shift[self.letters[g.letter as usize].line as usize];
        }
    }
}

/// The whole text in one string, and what belongs to which part of it.
#[derive(Clone, Default)]
struct Source {
    text: String,
    runs: Vec<(u16, Range<usize>)>,
    rooms: Vec<(usize, Room)>,
    /// Emoji for which the wanted font has only a black-and-white drawing.
    emoji: Vec<Range<usize>>,
    /// Behind these characters no line ends.
    ties: Vec<Range<usize>>,
}

impl Source {
    fn new(pieces: &[Piece<'_>], styles: &[Style], together: usize) -> Source {
        let mut src = Source::default();
        let mut held = 0;
        for (number, p) in pieces.iter().enumerate() {
            let from = src.text.len();
            match *p {
                Piece::Text(t, style) => {
                    // Somebody may type the placeholder; it must not be taken for a picture.
                    src.text.extend(t.chars().map(|c| if c == PLACEHOLDER { '\u{FFFD}' } else { c }));
                    src.runs.push((style, from..src.text.len()));
                }
                Piece::Room(room) => {
                    src.rooms.push((from, room));
                    src.text.push(PLACEHOLDER);
                }
            }
            if number < together {
                held = src.text.len();
            }
        }
        src.ties = ties(&src.text);
        // Behind the last character a line may end.
        let but_last = |r: Range<usize>, text: &str| {
            let last = text[r.clone()].char_indices().next_back().map_or(0, |c| c.0);
            r.start..r.start + last
        };
        src.ties.push(but_last(0..held, &src.text));
        for (number, range) in &src.runs {
            if styles.get(usize::from(*number)).is_some_and(|s| s.whole) {
                src.ties.push(but_last(range.clone(), &src.text));
            }
        }
        src.ties.retain(|t| !t.is_empty());
        src
    }

    /// Words are torn at these places, maybe only because they had to stay with their neighbours: "я
    /// вскрикнула". Better the short one alone at the end of a line. Returns whether there was
    /// anything to let go of.
    fn untie(&mut self, torn: &[usize]) -> bool {
        let gap = |c: char| c.is_whitespace() || c == PLACEHOLDER;
        let before = self.ties.len();
        for &at in torn {
            let from = self.text[..at].rfind(gap).map_or(0, |i| i + 1);
            let to = self.text[at..].find(gap).map_or(self.text.len(), |i| at + i);
            self.ties.retain(|t| t.end < from || t.start > to || (t.start > from && t.end < to));
        }
        self.ties.len() < before
    }

    /// Only what stands behind this place.
    fn from(&self, at: usize) -> Source {
        let rest = |r: &Range<usize>| r.start.max(at) - at..r.end.max(at) - at;
        let still = |r: &Range<usize>| !r.is_empty();
        Source {
            text: self.text[at..].to_string(),
            runs: self.runs.iter().map(|r| (r.0, rest(&r.1))).filter(|r| still(&r.1)).collect(),
            rooms: self.rooms.iter().filter(|r| r.0 >= at).map(|r| (r.0 - at, r.1)).collect(),
            emoji: self.emoji.iter().map(rest).filter(still).collect(),
            ties: self.ties.iter().map(rest).filter(still).collect(),
        }
    }

    /// Only what stands before this place, and "…" in this style.
    fn until(&self, at: usize, style: u16) -> Source {
        let rest = |r: &Range<usize>| r.start.min(at)..r.end.min(at);
        let still = |r: &Range<usize>| !r.is_empty();
        let text = format!("{}\u{2026}", &self.text[..at]);
        let dots = (style, at..text.len());
        Source {
            runs: self.runs.iter().map(|r| (r.0, rest(&r.1))).filter(|r| still(&r.1)).chain([dots]).collect(),
            rooms: self.rooms.iter().filter(|r| r.0 < at).copied().collect(),
            emoji: self.emoji.iter().map(rest).filter(still).collect(),
            ties: self.ties.iter().map(rest).filter(still).collect(),
            text,
        }
    }
}

/// What a style makes of a line, in pixels: how high the line, the capital letters and the boxes of
/// the letters are.
#[derive(Clone, Copy)]
struct Measure {
    line: f32,
    capital: f32,
    letter: f32,
}

impl Fonts {
    pub fn lay(&mut self, pieces: &[Piece<'_>], styles: &[Style], lines: &Lines) -> Block {
        self.fit(&mut Source::new(pieces, styles, lines.together), styles, lines)
    }

    /// As much of the beginning of a text as fits into one line, with "…" behind it; nothing if all
    /// of it fits.
    pub fn shortened(&mut self, text: &str, style: &Style, width: f32) -> Option<String> {
        let styles = std::slice::from_ref(style);
        let mut src = Source::new(&[Piece::Text(text, 0)], styles, 0);
        let block = self.fit(&mut src, styles, &Lines { width, most: 1, ..Lines::default() });
        block.cut.then_some(src.text)
    }

    /// The text may be another one afterwards: shorter.
    fn fit(&mut self, src: &mut Source, styles: &[Style], lines: &Lines) -> Block {
        if src.text.is_empty() || styles.is_empty() {
            return Block::default();
        }
        let mut block = self.pass(src, styles, lines);
        let emoji = self.black_and_white(&src.text, &block);
        if !emoji.is_empty() {
            src.emoji = emoji;
            block = self.pass(src, styles, lines);
        }
        if block.size[0] > lines.width + 0.5 && !src.ties.is_empty() {
            // What should stay together is longer than a line.
            src.ties.clear();
            block = self.pass(src, styles, lines);
        }
        while !self.torn.is_empty() && src.untie(&self.torn) {
            block = self.pass(src, styles, lines);
        }
        if lines.most == 0 || block.lines <= lines.most {
            return block;
        }
        // A line may come out a little longer than the sum of its letters.
        for less in [0.5, 2.0, 6.0, 20.0] {
            let shorter = self.shorter(src, styles, &Lines { width: lines.width - less, ..*lines });
            block = self.pass(&shorter, styles, lines);
            if block.lines <= lines.most {
                *src = shorter;
                break;
            }
        }
        block.cut = true;
        block
    }

    /// The text that ends with "…" on the last line it may use.
    fn shorter(&mut self, src: &Source, styles: &[Style], lines: &Lines) -> Source {
        // Where that line begins; from there on everything in one line, because a word that was too
        // long for the rest of it can still show its first letters.
        let greedy = self.pass(src, styles, &Lines { even: Even::No, ..*lines });
        let last = greedy.letters.iter().filter(|l| l.line + 1 == lines.most);
        let from = last.map(|l| l.text.start).min().unwrap_or(0);
        let endless = Lines { width: f32::MAX, even: Even::No, ..*lines };
        let mut rest = self.pass(&src.from(from), styles, &endless).letters;
        rest.sort_by_key(|l| l.text.start);
        let mut style = rest.first().map_or(0, |l| l.style);
        let dots = Source { text: "\u{2026}".into(), runs: vec![(style, 0..3)], ..Source::default() };
        let room = lines.width - self.pass(&dots, styles, &endless).size[0];
        let (mut used, mut cut) = (0.0, from);
        for l in &rest {
            used += l.size[0];
            if used > room {
                break;
            }
            // No space before the dots.
            if l.kind != Kind::Space {
                (cut, style) = (from + l.text.end, l.style);
            }
        }
        src.until(cut, style)
    }

    fn measure(&mut self, s: &Style) -> Measure {
        Measure { line: s.size * s.line, capital: (self.capital(s) * s.size).round(), letter: s.size * LETTER }
    }

    /// How high the capital letters are, compared with the size.
    pub(crate) fn capital(&mut self, s: &Style) -> f32 {
        let key = (s.family.clone(), s.weight.to_bits(), s.wide.to_bits(), s.italic);
        if let Some(known) = self.capitals.get(&key) {
            return *known;
        }
        let found = self.look_at_h(s).filter(|v| (0.3..1.3).contains(v)).unwrap_or(CAPITAL);
        if self.capitals.len() > 500 {
            self.capitals.clear();
        }
        self.capitals.insert(key, found);
        found
    }

    fn look_at_h(&mut self, s: &Style) -> Option<f32> {
        const SIZE: f32 = 100.0;
        let style = Style { size: SIZE, spacing: 0.0, words: 0.0, line: 1.0, whole: false, ..s.clone() };
        let styles = [style];
        self.build(&Source::new(&[Piece::Text("H", 0)], &styles, 0), &styles, &Lines::default());
        self.layout.break_all_lines(None);
        let line = self.layout.get(0)?;
        let run = line.runs().next()?;
        let id = run.visual_clusters().next()?.glyphs().next()?.id;
        let font = skrifa::FontRef::from_index(run.font().data.as_ref(), run.font().index).ok()?;
        let coords: Vec<_> = run.normalized_coords().iter().map(|c| NormalizedCoord::from_bits(c.to_bits())).collect();
        let (size, at) = (Size::new(SIZE), LocationRef::new(&coords));
        let drawn = font.glyph_metrics(size, at).bounds(skrifa::GlyphId::new(id)).map(|b| b.y_max);
        drawn.or(font.metrics(size, at).cap_height).map(|v| v / SIZE)
    }

    fn pass(&mut self, src: &Source, styles: &[Style], lines: &Lines) -> Block {
        let measures: Vec<Measure> = styles.iter().map(|s| self.measure(s)).collect();
        self.build(src, styles, lines);
        self.layout.break_all_lines((lines.width < f32::MAX).then_some(lines.width));
        match lines.even {
            Even::No => {}
            Even::Last => nobody_alone(&mut self.layout, lines.width),
            Even::All => {
                let narrowest = even(&mut self.layout, lines.width);
                nobody_alone(&mut self.layout, narrowest);
            }
        }
        let mut block = self.collect(src, &measures, usize::from(lines.main).min(styles.len() - 1));
        let torn = self.layout.lines().filter(|l| l.break_reason() == BreakReason::Emergency);
        self.torn = torn.map(|l| l.text_range().end).collect();
        self.layout.clear();
        count(&mut block, &src.text);
        block.size[0] = block.ends().iter().map(|e| e[1] - e[0]).fold(0.0, f32::max);
        block.align(block.size[0], Side::Start);
        block
    }

    /// Finds the letters, without breaking lines.
    fn build(&mut self, src: &Source, styles: &[Style], lines: &Lines) {
        const APART: &str = "\"liga\" 0, \"clig\" 0, \"dlig\" 0, \"calt\" 0";
        let members: Vec<_> = styles.iter().map(|s| self.member(&s.family)).collect();
        let mut b = self.work.ranged_builder(&mut self.cx, &src.text, 1.0, true);
        b.push_default(StyleProperty::FontSize(styles[0].size));
        b.push_default(OverflowWrap::Anywhere);
        if lines.ltr {
            b.set_base_direction(BaseDirection::Ltr);
        }
        if !lines.merge {
            b.push_default(FontFeatures::Source(Cow::Borrowed(APART)));
        }
        for (number, range) in &src.runs {
            let which = usize::from(*number).min(styles.len() - 1);
            let (s, member) = (&styles[which], &members[which]);
            let names = std::iter::once(&member.family).chain(&self.after).map(|n| FontFamilyName::named(n)).collect();
            b.push(StyleProperty::FontFamily(FontFamily::List(Cow::Owned(names))), range.clone());
            b.push(StyleProperty::FontSize(s.size), range.clone());
            b.push(StyleProperty::FontWeight(FontWeight::new(member.weight.unwrap_or(s.weight))), range.clone());
            let wide = member.width.unwrap_or(1.0) * s.wide;
            if wide != 1.0 {
                b.push(StyleProperty::FontWidth(FontWidth::from_ratio(wide)), range.clone());
            }
            if s.italic {
                b.push(StyleProperty::FontStyle(FontStyle::Italic), range.clone());
            }
            if s.spacing != 0.0 {
                b.push(StyleProperty::LetterSpacing(s.spacing), range.clone());
            }
            if s.words != 0.0 {
                b.push(StyleProperty::WordSpacing(s.words), range.clone());
            }
            b.push(StyleProperty::Brush(*number), range.clone());
        }
        for range in &src.emoji {
            b.push(StyleProperty::FontFamily(GenericFamily::Emoji.into()), range.clone());
        }
        for range in &src.ties {
            b.push(StyleProperty::TextWrapMode(TextWrapMode::NoWrap), range.clone());
        }
        for &(index, room) in &src.rooms {
            b.push(StyleProperty::Brush(room.by), index..index + PLACEHOLDER.len_utf8());
            // How high it stands is none of the library's business; see `collect`.
            b.push_inline_box(InlineBox {
                id: index as u64,
                index,
                width: room.size[0],
                height: 0.0,
                baseline: None,
                vertical_align: VerticalAlign::BASELINE,
            });
        }
        b.build_into(&mut self.layout, &src.text);
    }

    /// Every letter with its place. Across it is the library's; up and down everything in a line has
    /// one middle: that of the capital letters. So a name in a box, a badge and a word stand level in
    /// any font, and lines are as far from each other as their style says, whatever fonts help out.
    fn collect(&mut self, src: &Source, measures: &[Measure], main: usize) -> Block {
        let layout = &self.layout;
        let mut block = Block { lines: layout.len() as u32, rtl: layout.is_rtl(), ..Block::default() };
        let of = |style: u16| &measures[usize::from(style).min(measures.len() - 1)];
        let reach = |high: f32, m: &Measure| [(high + m.capital) / 2.0, (high - m.capital) / 2.0];
        let mut top = 0.0;
        for (number, line) in layout.lines().enumerate() {
            let m = line.metrics();
            let mut x = m.inline_min_coord + m.offset;
            let began = block.letters.len();
            // How far the line reaches above and below the feet of its letters.
            let [mut up, mut down] = reach(measures[main].line, &measures[main]);
            for run in line.runs() {
                let mut face: Option<FaceId> = None;
                for c in run.visual_clusters() {
                    let text = c.text_range();
                    let written = &src.text[text.clone()];
                    let first = block.glyphs.len() as u32;
                    let letter = block.letters.len() as u32;
                    let room = src.rooms.iter().find(|r| r.0 == text.start).map(|r| r.1);
                    let style = c.style().brush;
                    let (mut kind, mut high, mut needs) = (Kind::Glyphs, of(style).letter, of(style).line);
                    if let Some(room) = room {
                        kind = if room.blank { Kind::Space } else { Kind::Room(room.id) };
                        (high, needs) = (room.size[1], room.size[1]);
                    } else if written.chars().all(|c| c.is_whitespace() || c == '\u{200B}') {
                        kind = Kind::Space;
                    } else {
                        let mut pen = x;
                        for g in c.glyphs() {
                            let face = *face.get_or_insert_with(|| {
                                let made_up = run.synthesis();
                                let key = FaceKey {
                                    font: run.font().data.id(),
                                    index: run.font().index,
                                    size: run.font_size().to_bits(),
                                    coords: run.normalized_coords().iter().map(|c| c.to_bits()).collect(),
                                    skew: made_up.skew().unwrap_or(0.0).to_bits(),
                                    bold: made_up.embolden(),
                                };
                                let next = FaceId(self.faces.len() as u32);
                                *self.face_ids.entry(key.clone()).or_insert_with(|| {
                                    self.faces.push(Face::new(run.font().clone(), key));
                                    next
                                })
                            });
                            block.glyphs.push(Glyph { face, id: g.id, at: [pen + g.x, g.y], letter });
                            pen += g.advance;
                        }
                    }
                    let [above, below] = reach(needs, of(style));
                    (up, down) = (up.max(above), down.max(below));
                    block.letters.push(Letter {
                        kind,
                        // Seen from the feet of the letters, until it is known where those are.
                        at: [x, -reach(high, of(style))[0]],
                        size: [c.advance(), high],
                        base: 0.0,
                        line: number as u32,
                        // Whether a new word begins here is all that is known so far; see `count`.
                        word: u32::from(c.is_word_boundary()),
                        number: 0,
                        style,
                        glyphs: first..block.glyphs.len() as u32,
                        text,
                    });
                    x += c.advance();
                }
            }
            // Whole pixels: all lines are equally far from each other then, and what stands in the
            // middle of a line stands in the middle of a box around it, too.
            let high = (up + down).round().max(1.0);
            let base = top + (up + (high - up - down) / 2.0 + 0.01).floor();
            for l in &mut block.letters[began..] {
                (l.at[1], l.base) = (l.at[1] + base, base);
                for g in &mut block.glyphs[l.glyphs.start as usize..l.glyphs.end as usize] {
                    g.at[1] += base;
                }
            }
            top += high;
        }
        block.size[1] = top;
        block
    }

    /// The places of emoji that were drawn without colour: some text fonts have a few of them.
    fn black_and_white(&self, text: &str, block: &Block) -> Vec<Range<usize>> {
        let plain = |g: &Glyph| {
            let font = &self.faces[g.face.0 as usize].font;
            let Ok(font) = skrifa::FontRef::from_index(font.data.as_ref(), font.index) else { return false };
            let colored = font.color_glyphs().get(skrifa::GlyphId::new(g.id)).is_some()
                || font.bitmap_strikes().format().is_some();
            g.id != 0 && !colored
        };
        block
            .letters
            .iter()
            .filter(|l| l.kind == Kind::Glyphs && is_emoji(&text[l.text.clone()]))
            .filter(|l| block.glyphs[l.glyphs.start as usize..l.glyphs.end as usize].iter().any(plain))
            .map(|l| l.text.clone())
            .collect()
    }
}

/// Whether this is meant to be a coloured picture: an emoji that is one by default, or any
/// character followed by the sign that asks for one.
fn is_emoji(s: &str) -> bool {
    let first = s.chars().next().map_or(0, u32::from);
    s.contains('\u{FE0F}') && !s.contains('\u{FE0E}')
        || matches!(first, 0x1F300..=0x1F64F | 0x1F680..=0x1F6FF | 0x1F900..=0x1F9FF | 0x1FA70..=0x1FAFF | 0x1F1E6..=0x1F1FF)
}

/// Numbers lines, words and letters in the order of reading, which is not the order on screen.
fn count(block: &mut Block, text: &str) {
    let mut order: Vec<usize> = (0..block.letters.len()).collect();
    order.sort_unstable_by_key(|&i| block.letters[i].text.start);
    let (mut words, mut count, mut open) = (0u32, 0u32, false);
    for i in order {
        let l = &mut block.letters[i];
        let begins = l.word != 0 && text[l.text.clone()].chars().next().is_some_and(without_spaces);
        match l.kind {
            Kind::Space => {
                open = false;
                (l.word, l.number) = (words.saturating_sub(1), count.saturating_sub(1));
                continue;
            }
            Kind::Room(_) => {
                words += 1;
                open = false;
            }
            Kind::Glyphs if !open || begins => {
                words += 1;
                open = true;
            }
            Kind::Glyphs => {}
        }
        (l.word, l.number) = (words - 1, count);
        count += 1;
    }
    (block.words, block.count) = (words, count);
}

/// Scripts written without spaces, where a dictionary says what a word is.
fn without_spaces(c: char) -> bool {
    matches!(c as u32, 0x0E00..=0x0EFF | 0x1000..=0x109F | 0x1780..=0x17FF | 0x3040..=0x30FF | 0x3400..=0x9FFF
        | 0xF900..=0xFAFF | 0x2_0000..=0x3_FFFF)
}

/// How many lines there are, and how many of them end in the middle of a word: no word may be torn
/// for a better look that was whole.
fn look(l: &Layout<u16>) -> (usize, usize) {
    (l.len(), l.lines().filter(|l| l.break_reason() == BreakReason::Emergency).count())
}

/// How long the lines are, without the spaces at their ends.
fn lengths(layout: &Layout<u16>) -> Vec<f32> {
    layout.lines().map(|l| l.metrics().advance - l.metrics().hanging_advance).collect()
}

/// No line is longer than `width`, and the one with the number `line` not longer than `at`.
fn break_one_earlier(layout: &mut Layout<u16>, width: f32, line: usize, at: f32) {
    let mut lines = layout.break_lines();
    for n in 0.. {
        lines.state_mut().set_layout_max_advance(width);
        lines.state_mut().set_line_max_advance(if n == line { at } else { width });
        if lines.break_next().is_none() {
            break;
        }
    }
    lines.finish();
}

/// Breaks the lines before the last one earlier until that is not a single short word any more.
fn nobody_alone(layout: &mut Layout<u16>, width: f32) {
    let now = look(layout);
    if !(2..=MANY).contains(&now.0) {
        return;
    }
    let alone = |all: &[f32]| all.last().is_some_and(|last| *last < width * ALONE);
    if !alone(&lengths(layout)) || now.0 <= EVEN && all_earlier(layout, width, &alone) {
        return;
    }
    // Then only the line before it gives something away, as long as it stays the longer one.
    let line = now.0 - 2;
    let mut all = lengths(layout);
    while alone(&all) && all[line] > all[line + 1] {
        let at = all[line] - 0.5;
        // A letter that is wider than all the room there is does not get narrower.
        if at >= width {
            break;
        }
        break_one_earlier(layout, width, line, at);
        if look(layout) != now {
            break;
        }
        let shorter = lengths(layout);
        // A word that must not be torn stays where it is.
        if shorter[line] >= all[line] {
            break;
        }
        all = shorter;
    }
    if look(layout) != now || alone(&all) || all[line] < all[line + 1] * 0.7 {
        layout.break_all_lines(Some(width));
    }
}

/// The same with all lines: they are even then. Returns whether that has helped.
fn all_earlier(layout: &mut Layout<u16>, width: f32, alone: &dyn Fn(&[f32]) -> bool) -> bool {
    let now = look(layout);
    let mut all = lengths(layout);
    let mut at = width;
    while alone(&all) && at > width * 0.6 {
        let next = all[..all.len() - 1].iter().fold(0.0, |a: f32, b| a.max(*b)) - 0.5;
        // A letter that is wider than all the room there is does not get narrower.
        if next >= at {
            break;
        }
        at = next;
        layout.break_all_lines(Some(at));
        if look(layout) != now {
            break;
        }
        all = lengths(layout);
    }
    let helped = look(layout) == now && !alone(&all);
    if !helped {
        layout.break_all_lines(Some(width));
    }
    helped
}

/// Finds the narrowest place in which a text has as many lines as before, and returns its width.
fn even(layout: &mut Layout<u16>, width: f32) -> f32 {
    let now = look(layout);
    if !(2..=EVEN).contains(&now.0) {
        return width;
    }
    let all: f32 = layout.lines().map(|l| l.metrics().advance).sum();
    let (mut low, mut high) = ((all / now.0 as f32).min(width), width);
    while high - low > 1.5 {
        let middle = (low + high) / 2.0;
        layout.break_all_lines(Some(middle));
        if look(layout) == now { high = middle } else { low = middle }
    }
    layout.break_all_lines(Some(high));
    high
}
