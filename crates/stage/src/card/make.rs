//! Putting a message together: what stands where.

use std::borrow::Cow;
use std::sync::Arc;

use streamchat_draw::Shape;
use streamchat_text::{Even, Fonts, marks};

use super::boxes::{Outer, inner_rect, padding, pointer_room};
use super::write::{Boxed, Cells, Paragraph, Portrait, Thing, Voice, What, Writer, side};
use super::{ALONE, Bar, Built, Count, Group, NotYet, PATIENCE, Part, Sprite, Unit};
use crate::atlas::Atlas;
use crate::chat::{Line, Now, Piece, Size, color::Ground};
use crate::colors::{Brush, Inks, Ramps, Rgba, lightness};
use crate::design::{
    self as d, AvatarShape, Card, Choice, Decor, Face, Fit as Wide, Frame, Ink, Label, Layer, LayerKind, Lines, Mark,
    MarkInk, Marks, Paint, Plan, TitleAt,
};
use crate::flow::place;
use crate::glyphs::Glyphs;
use crate::pictures::{Fit, Known, PictureId, Pictures};

/// A name gives way to what stands next to it as long as this much of it can be read, compared
/// with the size of its letters.
const NAME: f32 = 3.5;
/// What was given is not broken unless it is longer than this: the names of rewards are.
const WHOLE: usize = 24;

/// Everything that is shared by the cards of a chat.
pub struct Tools<'a> {
    pub fonts: &'a mut Fonts,
    pub glyphs: &'a mut Glyphs,
    pub atlas: &'a mut Atlas,
    pub pictures: &'a mut Pictures,
    pub ramps: &'a mut Ramps,
    /// Whether frosted glass can be had: whoever draws knows what is behind the chat.
    pub glass: bool,
    pub now: Now,
}

/// A card to be made.
#[derive(Clone, Copy)]
pub struct Order<'a> {
    pub line: &'a Line,
    pub card: &'a Card,
    /// How many times it was written, when repeats are collected in the message.
    pub count: u32,
    /// A number of its own: decides chances and palettes.
    pub number: u32,
    /// The number of the writer.
    pub who: u32,
    /// Pixels of the picture per pixel of the design.
    pub scale: f32,
    /// The widest it may get, and the highest: what is longer is written smaller.
    pub width: f32,
    pub high: f32,
    /// Only as wide as its content, whatever the design says.
    pub hug: bool,
    /// Letters move on their own: none of them may merge.
    pub apart: bool,
    /// Whether it may wait for the sizes of its pictures.
    pub patient: bool,
    /// It stands on the right side: laid out the other way round, if the design wants that.
    pub right: bool,
    /// The message before it is by the same person.
    pub joined: bool,
    /// So is the one after it.
    pub followed: bool,
    /// Channels of one platform only are connected: its mark says nothing.
    pub sole: bool,
    /// There is no box around the whole chat: nothing shows how wide its place is.
    pub open: bool,
    /// Whether the box around the whole chat is light or dark, if it hides what is behind it.
    pub panel: Option<bool>,
    /// How far its box may reach beyond its place at the sides, in pixels.
    pub free: f32,
    pub counter: Option<Counter<'a>>,
}

impl Order<'_> {
    /// Repeats collected in one message are nobody's: only what was written, and how often.
    fn nobody(&self) -> bool {
        self.count > 1 || self.counter.is_some()
    }

    fn one_piece(&self) -> bool {
        self.card.plan == Plan::Line && !self.card.bubble.on
    }

    /// Whether several messages of one person in a row are shown as one.
    fn joins(&self) -> bool {
        self.card.join && !self.nobody() && !self.one_piece()
    }

    /// Whether anything is written where the text goes. A raid may come without a word.
    fn has_text(&self) -> bool {
        let title = match self.card.title_at {
            TitleAt::Text => self.title().is_some(),
            TitleAt::Amount => self.amount().is_some(),
            _ => false,
        };
        let empty = |piece: &Piece| matches!(piece, Piece::Text(t) | Piece::Stars(t) if t.trim().is_empty());
        title || !self.line.pieces.iter().all(empty)
    }

    /// What the title says: what happened and, unless that has a place of its own, how much.
    fn title(&self) -> Option<&str> {
        let event = self.line.event.as_ref().filter(|_| self.counter.is_none())?;
        let (kind, value) = event.halves();
        let in_head = !self.nobody() && self.card.parts.contains(&d::Part::Value);
        let apart = !value.is_empty() && (in_head || self.card.title_at == TitleAt::Amount);
        Some(if apart { kind } else { &event.label }).filter(|s| !s.is_empty())
    }

    /// How much it was. Some labels cannot be taken apart: "Gives 5 subscriptions". Then all of it is
    /// said here, unless the title says it already.
    fn amount(&self) -> Option<&str> {
        let event = self.line.event.as_ref().filter(|_| self.counter.is_none())?;
        let value = event.halves().1;
        let titled =
            !matches!(self.card.title_at, TitleAt::None | TitleAt::Amount) || self.card.parts.contains(&d::Part::Title);
        Some(if value.is_empty() && !titled { &event.label } else { value }).filter(|s| !s.is_empty())
    }
}

/// The number of a combo.
#[derive(Clone, Copy)]
pub struct Counter<'a> {
    pub count: u32,
    pub face: &'a Face,
    /// Instead of the colour of the face.
    pub color: Option<Rgba>,
    pub bar: bool,
}

pub(super) struct Maker<'t, 'a> {
    pub t: &'t mut Tools<'a>,
    pub scale: f32,
    pub inks: Inks,
    /// Whether what is written now stands on something light.
    light: bool,
    /// The font of whatever names none of its own.
    pub font: String,
    /// What is made now is no part of the message: its letters stay together.
    pub fixed: bool,
    pub number: u32,
    pub apart: bool,

    pub out: Vec<Sprite>,
    pub letters: Vec<Unit>,
    pub words: Vec<Unit>,
    pub word_boxes: Vec<[f32; 4]>,
    pub letter_count: Count,
    pub word_count: Count,
    pub pictures: Vec<PictureId>,
    pub open: Vec<PictureId>,
    pub runs: bool,
    /// What is painted now is only there until this picture comes.
    pub instead: Option<PictureId>,
    /// The text was longer than it may be.
    cut: bool,
    size: [f32; 2],
    counter: Option<u32>,
    alone: bool,
    bar: Option<Bar>,
}

/// Whether a message stands on something light, so that names need darker colours. `behind`: what
/// is known about the box around the whole chat.
pub fn is_light(card: &Card, behind: Option<bool>) -> bool {
    ground(card, behind) == Ground::Light
}

fn ground(card: &Card, behind: Option<bool>) -> Ground {
    match lights(&card.frame).or_else(|| lights(&card.bubble)).or(behind) {
        Some(true) => Ground::Light,
        Some(false) => Ground::Dark,
        None if dark_letters(card) => Ground::Light,
        // A thin veil helps little.
        None => Ground::Open,
    }
}

/// Dark letters without a box are meant for something light behind the chat.
fn dark_letters(card: &Card) -> bool {
    let face = &card.text.face;
    let dark = |p: &Paint| matches!(p, Paint::Plain(Ink::Rgba([r, g, b, _])) if lightness([*r, *g, *b]) < 0.1);
    !card.bubble.on && dark(&face.paint) && face.outline < 1.0
}

/// Whether what stands in this box stands on something light. Nothing: the box hides too little
/// of what is behind it, or its colour comes with the message.
pub fn lights(f: &Frame) -> Option<bool> {
    lights_with(f, |ink| if let Ink::Rgba(c) = ink { Some(c) } else { None })
}

fn lights_with(f: &Frame, color: impl Fn(Ink) -> Option<Rgba>) -> Option<bool> {
    let coat = |paint: &Paint, alpha: f32| {
        let ink = match paint {
            Paint::Plain(ink) => Some(*ink),
            Paint::Fade { stops, .. } => stops.get(stops.len() / 2).copied(),
            Paint::Any { of, .. } => of.first().copied(),
        };
        let [r, g, b, a] = color(ink?)?;
        Some(([r, g, b], alpha / 100.0 * f32::from(a) / 255.0))
    };
    if !f.on {
        return None;
    }
    // Two coats of paint: the upper one hides some of the lower one.
    let (below, above) = (coat(&f.paint, f.alpha), coat(&f.wash, f.wash_alpha).filter(|c| c.1 > 0.0));
    let (rgb, seen) = match (below, above) {
        (Some((a, much)), Some((b, over))) => {
            let all = over + much * (1.0 - over);
            let part = over / all.max(0.001);
            let mix = |i: usize| (f32::from(b[i]) * part + f32::from(a[i]) * (1.0 - part)) as u8;
            ([mix(0), mix(1), mix(2)], all)
        }
        (Some(one), None) | (None, Some(one)) => one,
        (None, None) => return None,
    };
    (seen >= 0.5).then(|| lightness(rgb) > 0.4)
}

/// The same box in a mirror.
pub fn turn_box(f: &mut Frame) {
    use d::{Corner, StripeSide, Tail};
    f.tail = match f.tail {
        Tail::Left => Tail::Right,
        Tail::Right => Tail::Left,
        Tail::TopLeft => Tail::TopRight,
        Tail::TopRight => Tail::TopLeft,
        Tail::BottomLeft => Tail::BottomRight,
        Tail::BottomRight => Tail::BottomLeft,
        same => same,
    };
    f.stripe = match f.stripe {
        StripeSide::Left => StripeSide::Right,
        StripeSide::Right => StripeSide::Left,
        same => same,
    };
    std::mem::swap(&mut f.more_left, &mut f.more_right);
    for paint in [&mut f.paint, &mut f.wash, &mut f.border_paint] {
        if let Paint::Fade { angle, .. } = paint {
            *angle = 180.0 - *angle;
        }
    }
    for corner in &mut f.sharp {
        *corner = match corner {
            Corner::TopLeft => Corner::TopRight,
            Corner::TopRight => Corner::TopLeft,
            Corner::BottomLeft => Corner::BottomRight,
            Corner::BottomRight => Corner::BottomLeft,
        };
    }
}

/// The place opposite of this one.
pub fn turn_place(at: d::Place) -> d::Place {
    use d::Place;
    match at {
        Place::TopLeft => Place::TopRight,
        Place::TopRight => Place::TopLeft,
        Place::Left => Place::Right,
        Place::Right => Place::Left,
        Place::BottomLeft => Place::BottomRight,
        Place::BottomRight => Place::BottomLeft,
        same => same,
    }
}

/// The same card for the other side: what pointed to the left points to the right.
fn mirrored(card: &Card) -> Card {
    let mut c = card.clone();
    [&mut c.frame, &mut c.bubble, &mut c.head].into_iter().for_each(turn_box);
    for label in [&mut c.name, &mut c.text, &mut c.time, &mut c.title, &mut c.value] {
        turn_box(&mut label.tag);
        (label.x, label.turn) = (-label.x, -label.turn);
    }
    (c.avatar.x, c.avatar.turn, c.turn) = (-c.avatar.x, -c.avatar.turn, -c.turn);
    for d in &mut c.decor {
        (d.x, d.turn, d.at) = (-d.x, -d.turn, turn_place(d.at));
    }
    // Text in a box reads best from its left edge; without one it leans on the edge of the source.
    if !c.frame.on {
        c.lines = match c.lines {
            Lines::Start => Lines::End,
            Lines::End => Lines::Start,
            Lines::Center => Lines::Center,
        };
    }
    c
}

/// The same card among several by one person: only the first of them points up and only the last
/// one down.
fn grouped(card: &Card, first: bool, last: bool) -> Card {
    use d::{Corner, Tail};
    let mut c = card.clone();
    for f in [&mut c.frame, &mut c.bubble] {
        f.sharp.retain(|c| match c {
            Corner::TopLeft | Corner::TopRight => first,
            Corner::BottomLeft | Corner::BottomRight => last,
        });
        let stays = match f.tail {
            Tail::TopLeft | Tail::Top | Tail::TopRight => first,
            Tail::BottomLeft | Tail::Bottom | Tail::BottomRight => last,
            Tail::None | Tail::Left | Tail::Right => true,
        };
        if !stays {
            f.tail = Tail::None;
        }
    }
    c
}

/// A box without its pointer to the side; the room for that stays free.
fn quiet(f: &Frame) -> Frame {
    use d::Tail;
    Frame { tail: if matches!(f.tail, Tail::Left | Tail::Right) { Tail::None } else { f.tail }, ..f.clone() }
}

/// How much smaller what is too long gets with every attempt.
const STEP: f32 = 0.08;
/// What does not fit into the source, or must not be cut, gets smaller down to this part of its size.
const SMALLEST: f32 = 0.6;

/// Makes a card, or says that it has to wait for its pictures.
pub fn build(t: &mut Tools<'_>, o: &Order<'_>) -> Result<Built, NotYet> {
    let turned = (o.right && o.card.mirror).then(|| mirrored(o.card));
    let o = &Order { card: turned.as_ref().unwrap_or(o.card), ..*o };
    let (joined, followed) = (o.joined && o.joins(), o.followed && o.joins());
    let one_of_many = (joined || followed).then(|| grouped(o.card, !joined, !followed));
    let o = &Order { card: one_of_many.as_ref().unwrap_or(o.card), joined, followed, ..*o };
    // A big card has bigger margins, but the source ends where it ended before.
    let far = o.card.frame.on && o.card.frame.out * o.scale > o.free;
    let shorter = far.then(|| {
        let mut c = o.card.clone();
        c.frame.out = o.free / o.scale;
        c
    });
    let o = &Order { card: shorter.as_ref().unwrap_or(o.card), ..*o };
    let inks = Inks::of(o.line, o.who, o.number, ground(o.card, o.panel));
    let inks = match &o.counter {
        // On a box in the colour of the event a number of the same colour could not be read.
        Some(_) if o.card.frame.paint.of_event() => inks,
        Some(Counter { color: Some(color), .. }) => inks.counting(*color),
        Some(c) if !c.face.paint.of_event() => inks.counting(inks.rgba(c.face.paint.first())),
        _ => inks,
    };
    let paid = o.counter.is_none() && o.line.event.as_ref().is_some_and(|e| e.class == d::EventClass::Paid);
    let least = (1.0 - o.card.shrink / 100.0).min(if paid { SMALLEST } else { 1.0 });
    let (mut part, mut whole, mut smaller) = (1.0f32, 1.0f32, None::<Card>);
    let m = loop {
        let scale = o.scale * whole;
        let now = &Order { card: smaller.as_ref().unwrap_or(o.card), scale, ..*o };
        let mut m = Maker::new(t, scale, inks, o.number, o.apart);
        m.font = o.card.text.face.font.clone();
        m.message(now)?;
        // What is higher than the source gets smaller as a whole.
        if m.size[1] > o.high && whole > SMALLEST {
            whole = (whole - STEP).max(SMALLEST);
            continue;
        }
        // And if that is not enough it says less.
        if m.size[1] > o.high && !paid && now.card.max_lines > 1.0 {
            let mut c = now.card.clone();
            c.max_lines -= 1.0;
            smaller = Some(c);
            continue;
        }
        let least = if m.cut { least } else { 1.0 };
        // Smaller than that nobody can read it: then it takes the lines it needs.
        let all_of_it = paid && m.cut && part <= least && now.card.max_lines > 0.0;
        if part <= least && !all_of_it {
            break m;
        }
        part = (part - STEP).max(least);
        let mut c = now.card.clone();
        c.text.face.size = o.card.text.face.size * part;
        if all_of_it {
            c.max_lines = 0.0;
        }
        smaller = Some(c);
    };
    Ok(Built { mirror: turned.is_some(), ..m.finish(o.card) })
}

/// Makes something of the streamer's own: a text, a picture, a box. `source`: the size of the
/// whole picture, `font`: the one of the messages.
pub fn build_layer(t: &mut Tools<'_>, layer: &Layer, font: &str, source: [f32; 2], scale: f32, number: u32) -> Built {
    let mut m = Maker::new(t, scale, Inks::NOBODY, number, !layer.idle.is_empty());
    m.font = font.to_string();
    m.layer(layer, source);
    m.finish(&Card { turn: layer.turn, jitter: 0.0, ..Card::default() })
}

/// How much of the free space stands before the lines.
fn part_of(lines: Lines) -> f32 {
    match lines {
        Lines::Start => 0.0,
        Lines::Center => 0.5,
        Lines::End => 1.0,
    }
}

/// A part of a card and where it goes.
struct Placed {
    text: Paragraph,
    at: [f32; 2],
}

impl Paragraph {
    fn placed(mut self, at: [f32; 2], width: f32, lines: Lines) -> Placed {
        self.align(width, side(lines));
        Placed { text: self, at }
    }
}

impl<'t, 'a> Maker<'t, 'a> {
    fn new(t: &'t mut Tools<'a>, scale: f32, inks: Inks, number: u32, apart: bool) -> Self {
        Maker {
            t,
            scale,
            inks,
            light: false,
            font: String::new(),
            fixed: false,
            number,
            apart,
            out: Vec::new(),
            letters: Vec::new(),
            words: Vec::new(),
            word_boxes: Vec::new(),
            letter_count: Count::default(),
            word_count: Count::default(),
            pictures: Vec::new(),
            open: Vec::new(),
            runs: false,
            instead: None,
            cut: false,
            size: [0.0; 2],
            counter: None,
            alone: false,
            bar: None,
        }
    }

    pub(super) fn brush(&mut self, paint: &Paint) -> Brush {
        Brush::new(paint, &self.inks, self.t.ramps)
    }

    /// Whether what stands in this box of the message stands on something light.
    fn lights(&self, f: &Frame) -> Option<bool> {
        lights_with(f, |ink| Some(self.inks.rgba(ink)))
    }

    /// For letters that stand on something `light` or dark.
    pub(super) fn letter_brush(&mut self, paint: &Paint, light: bool) -> Brush {
        Brush::new(paint, &self.inks.for_letters(light), self.t.ramps)
    }

    fn message(&mut self, o: &Order<'_>) -> Result<(), NotYet> {
        let (card, s) = (o.card, self.scale);
        let (nobody, one_piece) = (o.nobody(), o.one_piece());
        // Of several messages by one person only one shows the picture, and points to it.
        let has_portrait = if card.avatar.low { !o.followed } else { !o.joined };
        let pad = padding(&card.frame, s);
        let inner = (o.width - pad[0] - pad[2]).max(24.0 * s);
        let counter = o.counter.as_ref().map(|c| self.counter(c, inner));
        let beside = counter.as_ref().map_or(0.0, |c| c.size()[0] + c.block.size[1] * 0.3);
        let room = (inner - beside).max(24.0 * s);
        let hug = o.hug || card.frame.fit == Wide::Hug;
        let gap = card.part_gap * s;

        // What stands at the side of everything else, or below it.
        let portrait = (!nobody).then(|| (card.avatar.size * s).round());
        let aside = portrait.filter(|_| card.plan == Plan::Side).map(|d| d + (card.avatar.gap * s).round());
        let below = portrait.filter(|_| card.plan == Plan::Over);
        let room = (room - aside.unwrap_or(0.0)).max(24.0 * s);
        let aside_right = aside.is_some() && o.right && card.mirror;

        let bubble = &card.bubble;
        let bubble_pad = padding(bubble, s);
        let bubble_room = bubble_pad[0] + bubble_pad[2];
        let head_box = Some(&card.head).filter(|h| h.on && !one_piece);
        let head_pad = head_box.map_or([0.0; 4], |h| padding(h, s));
        let head_room = head_pad[0] + head_pad[2];
        let columns = card.plan == Plan::Columns && !nobody;
        // Above a bubble the name begins where the text in it does, a box around the name where the
        // box around the text does.
        let over = match head_box {
            _ if !bubble.on || columns || below.is_some() => [0.0; 2],
            Some(_) => [0, 2].map(|side| pointer_room(bubble, s)[side]),
            None if card.frame.on => [0.0; 2],
            None => [bubble_pad[0], bubble_pad[2]],
        };
        let over_room = over[0] + over[1];
        let name_part = if card.name_width == 0.0 { 50.0 } else { card.name_width };
        let name_width = if columns { (room * name_part / 100.0).round() } else { room - over_room };
        let most = card.max_lines as u32;
        let shrinks = if bubble.on { bubble.fit == Wide::Hug || hug } else { o.open && (hug || !card.frame.on) };
        let even = match card.text.even {
            true if shrinks => Even::All,
            true => Even::Last,
            false => Even::No,
        };

        // Texts first: their sizes decide about everything else.
        let around = self.lights(&card.frame).or(o.panel).unwrap_or(dark_letters(card));
        let in_text = self.lights(bubble).unwrap_or(around);
        let head_width = (name_width - head_room).max(8.0);
        // Who wrote it stands above the first of them.
        let named = !nobody && !o.joined;
        self.light = head_box.and_then(|h| self.lights(h)).unwrap_or(around);
        let mut first = Writer::default();
        if one_piece && named {
            let limit = self.name_in_line(o, head_width);
            self.head(&mut first, o, head_width, limit);
        }
        let mut head = if one_piece || !named { None } else { self.headline(o, head_width) };
        // A card as wide as its content has a column as wide as this name.
        let mut head_column = match &head {
            Some(h) if columns && (hug || card.name_width == 0.0) => h.size()[0] + head_room,
            _ => name_width,
        };
        let mut side_by_side = if columns { head_column + gap } else { 0.0 };
        let body_width = (room - bubble_room - side_by_side).max(16.0 * s);
        first.gap(gap);
        self.light = in_text;
        self.body(&mut first, o, nobody, body_width)?;
        if columns && first.is_empty() && head.is_some() {
            // Nothing stands beside the name: a long one may have all of the width.
            self.light = head_box.and_then(|h| self.lights(h)).unwrap_or(around);
            head = self.headline(o, (room - head_room).max(8.0));
            head_column = head.as_ref().map_or(0.0, |h| h.size()[0] + head_room).max(head_column).min(room);
            side_by_side = head_column;
        }
        self.light = around;
        // The title stands in the box around the name, if there is one.
        let title_inside = head_box.is_some() && head.is_some() && !columns && below.is_none();
        let title_room = (room - over_room - if title_inside { head_room } else { 0.0 }).max(8.0);
        let title = self.title(o, title_room);
        let title = title.map(|w| self.lay(w, title_room, 2, Even::No));
        let mut body = (!first.is_empty()).then(|| self.lay(first, body_width, most, even));
        self.cut = body.as_ref().is_some_and(|b| b.block.cut);
        if one_piece {
            // Everything stands in one text, as wide as a line with a name.
            head = body.take();
        }

        // How large they are together.
        let size = |p: &Option<Paragraph>| p.as_ref().map_or([0.0; 2], Paragraph::size);
        let (title_size, body_size) = (size(&title), size(&body));
        let title_gap = if title.is_some() { s.round() } else { 0.0 };
        let title_high = title_size[1] + title_gap;
        let (title_in, title_over) = if title_inside { (title_high, 0.0) } else { (0.0, title_high) };
        let head_size = head.as_ref().map_or([0.0; 2], |h| {
            let [w, h] = h.size();
            [
                w.max(if title_inside { title_size[0] } else { 0.0 }) + head_room,
                h + title_in + head_pad[1] + head_pad[3],
            ]
        });
        let mut boxed = match &body {
            Some(_) => [body_size[0] + bubble_room, body_size[1] + bubble_pad[1] + bubble_pad[3]],
            None => [0.0; 2],
        };
        let natural = if columns { side_by_side + boxed[0] } else { (head_size[0] + over_room).max(boxed[0]) }
            .max(title_size[0] + over_room)
            .max(below.unwrap_or(0.0));
        let width = if hug { natural.ceil().min(room) } else { room };
        // A least height that no other box can take belongs to the one around the text. As wide as the
        // message it stands there without a text, too.
        let least = (card.min_high * s).round().min(o.high);
        let tall_bubble = least > 0.0 && bubble.on && !card.frame.on && !columns && below.is_none();
        let has_body = body.is_some() || tall_bubble && bubble.fit == Wide::Wide;
        let body_gap = if head.is_some() && has_body && !columns { (card.body_gap * s).round() } else { 0.0 };
        if tall_bubble && has_body {
            boxed[1] = boxed[1].max(least - title_over - head_size[1] - body_gap);
        }
        if has_body && bubble.on && bubble.fit == Wide::Wide {
            boxed[0] = width - side_by_side;
        }
        // In two columns the letters of the first lines stand on the same level, or their middles do.
        let (mut head_top, mut body_top) = (0.0, 0.0);
        if let (true, Some(h), Some(b)) = (columns, &head, &body) {
            let off = if card.name_middle {
                ((boxed[1] - head_size[1]) / 2.0).round()
            } else {
                b.first_base() + bubble_pad[1] - h.first_base() - head_pad[1]
            };
            (head_top, body_top) = (off.max(0.0), (-off).max(0.0));
        }
        let portrait_gap = (card.body_gap.max(2.0) * s).round();
        let portrait_room = below.map_or(0.0, |d| d + 2.0 * portrait_gap);
        let texts_height = if columns {
            (head_top + head_size[1]).max(body_top + boxed[1])
        } else {
            head_size[1] + body_gap + boxed[1] + portrait_room
        };
        let texts = [width, title_over + texts_height];
        let left = pad[0] + if aside_right { 0.0 } else { aside.unwrap_or(0.0) };
        let counter_size = size(&counter);
        // In a group it may reach up beside the message before this one: that shows none.
        let reaches = card.avatar.low && o.joined;
        let portrait_high = portrait.filter(|_| aside.is_some() && has_portrait && !reaches).unwrap_or(0.0);
        // The picture stands in the box, or next to it.
        let outside = aside.filter(|_| card.avatar.out && card.frame.on);
        let content = texts[1].max(if outside.is_some() { 0.0 } else { portrait_high });
        let content = content.max(counter_size[1]).max(least - pad[1] - pad[3]).max(1.0);
        let all = pad[0] + aside.unwrap_or(0.0) + width + beside + pad[2];
        let high = (pad[1] + content + pad[3]).ceil();
        let total = [if hug { all } else { o.width }.ceil(), high.max(outside.map_or(0.0, |_| portrait_high))];
        // The box around all of it.
        let around_at = [
            if aside_right { 0.0 } else { outside.unwrap_or(0.0) },
            if card.avatar.low { total[1] - high } else { 0.0 },
        ];
        let around_size = [total[0] - outside.unwrap_or(0.0), high];
        let first_y = pad[1] + around_at[1];

        // Now everything has its place.
        self.decorate(&card.decor, true, around_at, around_size);
        let mute = if has_portrait { None } else { Some((quiet(&card.frame), quiet(bubble))) };
        let frame = mute.as_ref().map_or(&card.frame, |m| &m.0);
        let outer = Outer { frame, rect: inner_rect(&card.frame, around_at, around_size, s) };
        self.frame(frame, outer.rect, Part::Frame);
        let top = first_y + ((content - texts[1]) / 2.0).floor();
        let lines = card.lines;
        let texts_top = top + title_over;
        let body_y = if columns {
            texts_top + body_top
        } else if below.is_some() {
            texts_top
        } else {
            texts_top + head_size[1] + body_gap
        };
        let body_space = width - side_by_side;
        let bubble_x = left + side_by_side + (body_space - boxed[0]) * part_of(lines);
        if has_body && bubble.on {
            // In two columns both boxes are as high as the row.
            let (at, high) = if columns { (texts_top, texts_height) } else { (body_y, boxed[1]) };
            let place = inner_rect(bubble, [bubble_x, at], [boxed[0], high], s);
            let frame = mute.as_ref().map_or(bubble, |m| &m.1);
            self.frame_in(frame, place, Part::Bubble, Some(outer));
        }
        if let (Some(_), Some(d), true) = (aside, portrait, has_portrait) {
            let room = if outside.is_some() { total[1] } else { content };
            let high = if card.avatar.tall { room.max(d) } else { d };
            let free = room - high;
            let first = [&title, &head, &body].into_iter().flatten().next().map_or(0.0, Paragraph::first_line);
            let y = match texts[1] {
                _ if card.avatar.low => free,
                texts if texts < d && outside.is_none() => (free / 2.0).floor(),
                _ if card.avatar.tall => 0.0,
                // A small one stands level with the first line.
                _ if outside.is_none() => ((first - d) / 2.0).floor().max(0.0),
                _ => 0.0,
            };
            let edge = if outside.is_some() { [0.0; 3] } else { [pad[0], first_y, pad[2]] };
            let x = if aside_right { total[0] - edge[2] - d } else { edge[0] };
            self.avatar_at(o, [x, edge[1] + y], [d, high]);
        }
        let inside = if title_inside { head_pad } else { [0.0; 4] };
        let title_at = [left + over[0] + inside[0], top + inside[1]];
        let title = title.map(|text| text.placed(title_at, width - over_room - inside[0] - inside[2], lines));
        // With the picture of the writer below, the name stands under that.
        let head_y = match below {
            Some(_) => texts_top + texts_height - head_size[1],
            None => texts_top + head_top,
        };
        let head_lines = if columns { Lines::End } else { lines };
        if let Some(h) = &mut head {
            // What stands behind free space goes to the far end of the line.
            h.stretch(head_column.min(width - over_room) - head_room);
        }
        if let (Some(h), Some(f)) = (&head, head_box) {
            let column = if columns { head_column } else { width - over_room };
            let wide = if f.fit == Wide::Wide { column } else { head_size[0].max(h.size()[0] + head_room) };
            let (y, high) = if columns && bubble.on { (texts_top, texts_height) } else { (head_y, head_size[1]) };
            let at = [left + over[0] + (column - wide) * part_of(head_lines), y];
            self.frame_in(f, inner_rect(f, at, [wide, high], s), Part::Head, Some(outer));
        }
        let head = head.map(|text| {
            let column = if columns { head_column } else { width - over_room };
            let at = [left + over[0] + head_pad[0], head_y + head_pad[1] + title_in];
            text.placed(at, column - head_room, head_lines)
        });
        if let Some(d) = below {
            let y = body_y + boxed[1] + portrait_gap;
            self.avatar_at(o, [left + (width - d) * part_of(lines), y], [d, d]);
        }
        let (body_x, body_width, body_lines) = if bubble.on {
            let inside = if lines == Lines::Center { Lines::Center } else { Lines::Start };
            (bubble_x + bubble_pad[0], boxed[0] - bubble_room, inside)
        } else {
            (left + side_by_side, body_space, lines)
        };
        let body = body.map(|text| text.placed([body_x, body_y + bubble_pad[1]], body_width, body_lines));
        for p in [title, head, body].into_iter().flatten() {
            self.paragraph(&p.text, p.at);
        }
        if let Some(c) = counter {
            // The whole number is one thing: it jumps as one when it grows.
            let (from, first) = (self.out.len(), self.letters.len());
            let right = around_at[0] + around_size[0];
            let at = [right - pad[2] - counter_size[0], first_y + (content - counter_size[1]) / 2.0];
            self.paragraph(&c, at);
            self.letters.truncate(first + 1);
            if let Some(whole) = self.letters.get_mut(first) {
                whole.pivot = [at[0] + counter_size[0] / 2.0, at[1] + counter_size[1] / 2.0];
                whole.size = counter_size;
                self.out[from..].iter_mut().filter(|s| s.letter != ALONE).for_each(|s| s.letter = first as u32);
                self.counter = Some(first as u32);
            }
        }
        if let Some(c) = o.counter.as_ref().filter(|c| c.bar) {
            let [l, _, r, b] = inner_rect(&card.frame, around_at, around_size, s);
            let side = (card.frame.radius * s).max(pad[0]).min((r - l) / 4.0);
            let mut paint = streamchat_draw::Quad::default();
            self.brush(&c.face.paint).paint(&mut paint, &crate::colors::Spot::default(), 1.0);
            let color =
                c.color.unwrap_or(if paint.row < 0.0 { paint.tint } else { self.inks.rgba(c.face.paint.first()) });
            let high = (c.face.size * s * 0.1).max(2.0);
            self.bar = Some(Bar { rect: [l + side, b - high * 1.6, r - side, b - high * 0.6], color });
        }
        self.decorate(&card.decor, false, around_at, around_size);
        self.size = total;
        Ok(())
    }

    /// The streamer's own signs and pictures on the box, or behind it.
    fn decorate(&mut self, all: &[Decor], behind: bool, at: [f32; 2], size: [f32; 2]) {
        let s = self.scale;
        for d in all.iter().filter(|d| d.on && d.behind == behind && d.alpha > 0.0) {
            let from = (self.out.len(), self.letters.len(), self.words.len());
            let [col, row] = place(d.at);
            let middle = [at[0] + size[0] * col + d.x * s, at[1] + size[1] * row + d.y * s];
            self.fixed = true;
            if !d.image.is_empty() {
                let high = (d.size * s).round().clamp(4.0, 1024.0);
                let id = self.t.pictures.need(&d.image.as_str().into(), Fit::Height(high as u32), false, self.t.now);
                match self.t.pictures.known(id, self.t.now) {
                    Known::Size([w, h]) => {
                        let wide = w as f32 * high / h.max(1) as f32;
                        let at = [(middle[0] - wide / 2.0).round(), (middle[1] - high / 2.0).round()];
                        self.film(id, [at[0], at[1], wide, high], Part::Decor, ALONE);
                    }
                    Known::Coming(_) | Known::Failed => self.open.push(id),
                }
            } else if !d.text.is_empty() {
                let mut w = Writer::default();
                let voice = w.voice(Voice::plain(d.face.clone(), Group::Rest, Part::Decor, false));
                w.text(&d.text, voice);
                let text = self.lay(w, 4000.0 * s, 1, Even::No);
                let [w, h] = text.size();
                self.paragraph(&text, [middle[0] - w / 2.0, middle[1] - h / 2.0]);
            }
            self.fixed = false;
            if d.turn != 0.0 {
                self.moved(from, &streamchat_draw::Plane::turn(d.turn).around(middle[0], middle[1]));
            }
            if d.alpha < 100.0 {
                for sprite in &mut self.out[from.0..] {
                    sprite.quad.tint[3] = (f32::from(sprite.quad.tint[3]) * d.alpha / 100.0).round() as u8;
                }
            }
        }
    }

    // ---------------------------------------------------------------- the parts of a message

    fn voice(&self, label: &Label, group: Group, part: Part) -> Voice {
        let within = group != Group::Text;
        let cells = label.cell.on.then(|| Cells { frame: label.cell.clone(), by: label.cell_by, within });
        let light = self.lights(&label.cell).or(self.lights(&label.tag)).unwrap_or(self.light);
        let shift = [label.x * self.scale, label.y * self.scale];
        Voice { face: label.face.clone(), group, part, shift, light, cells, whole: false }
    }

    /// Adds a text with what belongs around it. With a box of its own, or turned, it becomes one
    /// thing in the line.
    fn label(&mut self, w: &mut Writer, label: &Label, text: &str, group: Group, part: Part, width: f32) {
        let text = format!("{}{text}{}", label.before, label.after);
        let whole = part == Part::Value && text.chars().count() <= WHOLE;
        let voice = Voice { whole, ..self.voice(label, group, part) };
        let cell = padding(&label.cell, self.scale);
        if !label.tag.on && label.turn == 0.0 {
            let voice = w.voice(voice);
            if label.cell.on {
                w.room(cell[0]);
            }
            w.text(&text, voice);
            if label.cell.on {
                w.room(cell[2]);
            }
            return;
        }
        let shift = voice.shift;
        let pad = padding(&label.tag, self.scale);
        let mut inside = Writer::default();
        let cells = voice.cells.map(|c| Cells { within: false, ..c });
        let voice = inside.voice(Voice { shift: [0.0; 2], cells, ..voice });
        inside.text(text.trim(), voice);
        let text = self.lay(inside, (width - pad[0] - pad[2]).max(8.0), 1, Even::No);
        let [tw, th] = text.size();
        let size = [tw + pad[0] + pad[2], th + pad[1] + pad[3]];
        let what = What::Label(Box::new(super::write::Label { text, frame: label.tag.clone(), pad }));
        w.thing(Thing { what, size, part, group, shift, turn: label.turn }, size);
    }

    /// What happened, above everything else.
    fn title(&mut self, o: &Order<'_>, width: f32) -> Option<Writer> {
        if o.card.title_at != TitleAt::Above || o.card.parts.contains(&d::Part::Title) {
            return None;
        }
        let mut w = Writer::default();
        self.label(&mut w, &o.card.title, o.title()?, Group::Rest, Part::Title, width);
        Some(w)
    }

    /// The line with the name. What does not fit goes into a second one, but the name gives way
    /// first, as long as enough of it can be read.
    fn headline(&mut self, o: &Order<'_>, width: f32) -> Option<Paragraph> {
        let mut w = Writer::default();
        self.head(&mut w, o, width, None);
        if w.is_empty() {
            return None;
        }
        let line = self.lay(w, f32::MAX, 0, Even::No);
        let all = line.size()[0];
        if all <= width {
            return Some(line);
        }
        let limit = line.extent(Part::Name).map(|[from, to]| {
            let left = width - (all - (to - from));
            let enough = NAME * o.card.name.face.size * self.scale;
            if left >= enough { left } else { (width - from).max(enough).min(width) }
        });
        let mut w = Writer::default();
        self.head(&mut w, o, width, limit);
        Some(self.lay(w, width, 0, Even::No))
    }

    /// How long a name may be that the text follows in the same line: it is not broken, and what
    /// stands before it stays with it. Where one line is all there is, half of it is left for the text.
    fn name_in_line(&mut self, o: &Order<'_>, width: f32) -> Option<f32> {
        let em = o.card.name.face.size * self.scale;
        let most = if o.card.max_lines == 1.0 && o.has_text() { width / 2.0 } else { width };
        if short(&o.line.name).chars().count() as f32 * em * 1.1 + 9.0 * em < most {
            return None;
        }
        let mut w = Writer::default();
        self.head(&mut w, o, width, None);
        let [from, to] = self.lay(w, f32::MAX, 0, Even::No).extent(Part::Name)?;
        (to > most).then(|| (most - from).max(NAME * em).min(width))
    }

    /// The name and the small things next to it. `limit`: the longest the name may get.
    fn head(&mut self, w: &mut Writer, o: &Order<'_>, width: f32, limit: Option<f32>) {
        let (card, line, s) = (o.card, o.line, self.scale);
        let gap = card.part_gap * s;
        let em = card.name.face.size * s;
        w.ordered = true;
        // Everything stands level with the letters of the name, even if these have a box of their
        // own.
        w.main = w.voice(Voice::plain(card.name.face.clone(), Group::Rest, Part::Frame, false));
        for part in &card.parts {
            match part {
                d::Part::Avatar if card.plan != Plan::Side => {
                    w.gap(gap);
                    let size = (card.avatar.size * s).round();
                    let thing = self.avatar(o, [size, size]);
                    w.thing(thing, [size, size]);
                }
                d::Part::Avatar => {}
                d::Part::Icon => {
                    let told = !o.sole || card.marks == Marks::Always;
                    if let Some(mark) = marks::find(line.platform.as_str()).filter(|_| told) {
                        w.gap(gap);
                        self.mark(w, &card.icon, mark, em, Part::Icon);
                    }
                    if let Some(via) = &line.via {
                        w.gap(gap);
                        let size = (em * card.icon.size / 100.0).round().max(4.0);
                        let id = via.picture.as_ref().map(|url| self.filling(url, [size, size]));
                        let portrait =
                            Portrait { id, name: via.name.clone(), shape: Shape::Round, bend: size, border: None };
                        w.thing(self.small(What::Portrait(portrait), size, &card.icon, Part::Icon), [size, size]);
                    }
                }
                d::Part::Badges => {
                    for badge in &line.badges {
                        let own = marks::find(&badge.kind);
                        match (&badge.picture, own) {
                            (_, Some(mark)) if card.badge.ink != MarkInk::Own || badge.picture.is_none() => {
                                w.gap(gap);
                                self.mark(w, &card.badge, mark, em, Part::Badge);
                            }
                            (Some(url), _) => {
                                w.gap(gap);
                                let px = (em * card.badge.size / 100.0).round().max(4.0);
                                let id = self.t.pictures.need(url, Fit::Height(px as u32), true, self.t.now);
                                self.boxed(w, What::Film { id, char: None }, px, &card.badge, Part::Badge);
                            }
                            (None, _) => {}
                        }
                    }
                }
                d::Part::Name => {
                    w.gap(gap);
                    let mut name = short(&line.name);
                    let mut look = Cow::Borrowed(&card.name);
                    if look.after.trim_end().ends_with(':') && !o.has_text() {
                        // It leads to what somebody says, and nothing is said.
                        let look = look.to_mut();
                        look.after.truncate(look.after.trim_end().trim_end_matches(':').len());
                    }
                    if let Some(limit) = limit {
                        let voice = self.voice(&look, Group::Name, Part::Name);
                        let pad = padding(&look.tag, s);
                        let around = format!("{}{}", look.before, look.after);
                        name = self.fitting(&voice, &name, &around, limit - pad[0] - pad[2]);
                    }
                    self.label(w, &look, &name, Group::Name, Part::Name, limit.unwrap_or(width));
                    if o.one_piece() {
                        w.hold();
                    }
                }
                d::Part::Time => {
                    if !line.time.is_empty() {
                        w.gap(gap);
                        self.label(w, &card.time, &line.time, Group::Rest, Part::Time, width);
                    }
                }
                d::Part::Sign => {
                    let class = line.event.as_ref().map(|e| e.class);
                    if let Some(mark) = class.and_then(|c| marks::find(&format!("event-{}", c.name()))) {
                        w.gap(gap);
                        self.mark(w, &card.sign, mark, em, Part::Sign);
                    }
                }
                d::Part::Title => {
                    if let Some(text) = o.title() {
                        w.gap(gap);
                        self.label(w, &card.title, text, Group::Rest, Part::Title, width);
                    }
                }
                d::Part::Value => {
                    if let Some(value) = o.amount() {
                        w.gap(gap);
                        self.label(w, &card.value, value, Group::Rest, Part::Value, width);
                    }
                }
                d::Part::Space => w.spring(gap),
            }
        }
        w.end();
    }

    fn small(&self, what: What, px: f32, mark: &Mark, part: Part) -> Thing {
        let shift = [mark.x * self.scale, mark.y * self.scale];
        Thing { what, size: [px, px], part, group: Group::Rest, shift, turn: mark.turn }
    }

    fn mark(&mut self, w: &mut Writer, look: &Mark, mark: &'static marks::Mark, em: f32, part: Part) {
        let px = (em * look.size / 100.0).round().max(4.0);
        let light = self.lights(&look.tag).unwrap_or(self.light);
        let what = match look.ink {
            MarkInk::Own => What::Sign { mark, paint: None },
            MarkInk::Paint => What::Sign { mark, paint: Some((look.paint.clone(), light)) },
            MarkInk::Dot => What::Dot(look.paint.clone()),
        };
        self.boxed(w, what, px, look, part);
    }

    /// Puts something small into the line, with the disc around it if it has one.
    fn boxed(&self, w: &mut Writer, what: What, px: f32, look: &Mark, part: Part) {
        let thing = self.small(what, px, look, part);
        if !look.tag.on {
            w.thing(thing, [px, px]);
            return;
        }
        let pad = padding(&look.tag, self.scale);
        let size = [px + pad[0] + pad[2], px + pad[1] + pad[3]];
        let (group, shift, turn) = (thing.group, thing.shift, thing.turn);
        let thing = Thing { shift: [0.0; 2], turn: 0.0, ..thing };
        let what = What::Boxed(Box::new(Boxed { thing, frame: look.tag.clone(), pad }));
        w.thing(Thing { what, size, part, group, shift, turn }, size);
    }

    /// A picture that covers all of this place.
    fn filling(&mut self, url: &Arc<str>, [w, h]: [f32; 2]) -> PictureId {
        self.t.pictures.need(url, Fit::Cover(w as u32, h as u32), false, self.t.now)
    }

    fn avatar(&mut self, o: &Order<'_>, all: [f32; 2]) -> Thing {
        let (look, s, size) = (&o.card.avatar, self.scale, all[0]);
        let own = look.pictures.get(o.line.person as usize % look.pictures.len().max(1));
        let id = own.map(|url| url.as_str().into()).or(o.line.avatar.clone()).map(|url| self.filling(&url, all));
        let (shape, bend) = match look.shape {
            AvatarShape::Circle => (Shape::Round, size),
            AvatarShape::Round => (Shape::Round, size * 0.24),
            AvatarShape::Square => (Shape::Round, 0.0),
            AvatarShape::Hexagon => (Shape::Hexagon, size * 0.06),
        };
        let border = (look.border > 0.0).then(|| (look.border * s, look.border_paint.clone()));
        Thing {
            what: What::Portrait(Portrait { id, name: o.line.name.clone(), shape, bend, border }),
            size: all,
            part: Part::Avatar,
            group: Group::Rest,
            shift: [look.x * s, look.y * s],
            turn: look.turn,
        }
    }

    /// The avatar in a place of its own. It counts as a letter.
    fn avatar_at(&mut self, o: &Order<'_>, at: [f32; 2], size: [f32; 2]) {
        let size = size.map(f32::round);
        let thing = self.avatar(o, size);
        let mut w = Writer::default();
        w.thing(thing, size);
        let text = self.lay(w, size[0] * 2.0, 1, Even::No);
        // The line it stands in may be higher than itself.
        let off = text.block.letters.first().map_or([0.0; 2], |l| l.at);
        self.paragraph(&text, [at[0] - off[0], at[1] - off[1]]);
    }

    /// What was written.
    fn body(&mut self, w: &mut Writer, o: &Order<'_>, nobody: bool, width: f32) -> Result<(), NotYet> {
        let (card, line, s) = (o.card, o.line, self.scale);
        let em = card.text.face.size * s;
        let mut label = card.text.clone();
        if line.action {
            label.face.italic = true;
            if matches!(label.face.paint, Paint::Plain(_)) {
                label.face.paint = Paint::Plain(Ink::User);
            }
        }
        let voice = self.voice(&label, Group::Text, Part::Text);
        let shift = voice.shift;
        let voice = w.voice(voice);
        w.main = voice;
        if let Some(name) = line.reply.as_ref().filter(|_| card.reply && !nobody) {
            let mut face = label.face.clone();
            face.size *= card.reply_size / 100.0;
            face.alpha *= 0.65;
            let voice = w.voice(Voice::plain(face, Group::Rest, Part::Reply, self.light));
            w.text(&format!("↪ @{name}"), voice);
            // A box behind the text begins further to the left than the text.
            w.gap(em * 0.3 + padding(&card.text.cell, s)[0]);
        }
        // What happened, or only how much of it, unless the line with the name says that.
        let here = |part: d::Part| nobody || !card.parts.contains(&part);
        let title = match card.title_at {
            TitleAt::Text if here(d::Part::Title) => o.title().map(|t| (&card.title, t, Part::Title)),
            TitleAt::Amount if here(d::Part::Value) => o.amount().map(|t| (&card.value, t, Part::Value)),
            _ => None,
        };
        if let Some((look, title, part)) = title {
            self.label(w, look, title, Group::Rest, part, width);
            if !line.pieces.is_empty() {
                w.gap(em * 0.4 + padding(&card.text.cell, s)[0]);
            }
        }
        w.text(&label.before, voice);
        let cell = padding(&card.text.cell, s);
        let few = line.pieces.iter().filter(|p| matches!(p, Piece::Picture(_))).count() <= 3;
        let alone = line.emotes_only && few;
        self.alone = alone && line.pieces.iter().any(|p| matches!(p, Piece::Picture(p) if p.size != Size::Sticker));
        let mut wait = false;
        for piece in &line.pieces {
            let p = match piece {
                Piece::Text(t) | Piece::Stars(t) => {
                    w.text(t, voice);
                    continue;
                }
                Piece::Picture(p) => p,
            };
            let part = if alone { card.emote.alone } else { card.emote.size } / 100.0;
            let high = match p.size {
                Size::Emote => em * part,
                Size::Emoji => em * part * 0.775,
                Size::Sticker => em * 3.2 * card.emote.size / 155.0,
            };
            let high = high.round().max(4.0);
            let id = self.t.pictures.need(&p.url, Fit::Height(high as u32), !card.emote.moving, self.t.now);
            let size = match self.t.pictures.known(id, self.t.now) {
                Known::Size([w, h]) => [w as f32 * high / h as f32, high],
                Known::Coming(ms) => {
                    self.open.push(id);
                    match self.t.pictures.ratio(id) {
                        Some(ratio) => [high * ratio, high],
                        None => {
                            wait |= ms < PATIENCE;
                            [high, high]
                        }
                    }
                }
                Known::Failed => {
                    self.open.push(id);
                    w.text(p.char.as_deref().unwrap_or(&p.name), voice);
                    continue;
                }
            };
            let fit = (width / size[0]).min(1.0);
            let size = size.map(|v| (v * fit).round().max(1.0));
            // Emotes may reach a little into the lines above and below instead of pushing them
            // apart.
            let over = if alone || p.size == Size::Sticker { -0.08 * em } else { 0.36 * em };
            // With a box of its own it needs the room for that as well.
            let boxed = if card.text.cell_by == d::Cell::Line { 0.0 } else { cell[0] + cell[2] + 3.0 * s };
            let place = [size[0] + 0.08 * em + boxed, (size[1] - over).max(1.0)];
            let what = What::Film { id, char: p.char.clone() };
            let shift = [shift[0], shift[1] + card.emote.y * s];
            w.thing(Thing { what, size, part: Part::Emote, group: Group::Text, shift, turn: 0.0 }, place);
        }
        w.text(&label.after, voice);
        if wait && o.patient {
            return Err(NotYet);
        }
        if o.count > 1 {
            w.gap(em * 0.45);
            self.label(w, &many(&card.text.face), &format!("×{}", o.count), Group::Rest, Part::Count, width);
        }
        Ok(())
    }

    fn counter(&mut self, c: &Counter<'_>, width: f32) -> Paragraph {
        let mut face = c.face.clone();
        if let Some(color) = c.color {
            face.paint = Paint::Plain(Ink::Rgba(color));
        }
        let mut w = Writer::default();
        let voice = w.voice(Voice::plain(face, Group::Rest, Part::Count, self.light));
        w.text(&format!("×{}", c.count), voice);
        self.lay(w, width, 1, Even::No)
    }

    fn layer(&mut self, layer: &Layer, source: [f32; 2]) {
        let s = self.scale;
        let asked = [layer.w * source[0] / 100.0, layer.h * source[1] / 100.0];
        let pad = padding(&layer.frame, s);
        let around = [pad[0] + pad[2], pad[1] + pad[3]];
        let mut content = [0.0; 2];
        let mut text = None;
        let mut picture = None;
        match layer.kind {
            LayerKind::Text if !layer.text.is_empty() => {
                let mut w = Writer::default();
                let face = layer.face.clone();
                let voice =
                    w.voice(Voice::plain(face, Group::Text, Part::Layer, lights(&layer.frame).unwrap_or(false)));
                w.text(&layer.text, voice);
                let width = if asked[0] > 0.0 { asked[0] - around[0] } else { source[0] };
                let p = self.lay(w, width.max(8.0), 0, Even::No);
                content = p.size();
                text = Some(p);
            }
            LayerKind::Image if !layer.image.is_empty() => {
                let most = |v: f32, all: f32| (if v > 0.0 { v } else { all }).clamp(1.0, 2048.0) as u32;
                let fit = Fit::Inside(most(asked[0], source[0]), most(asked[1], source[1]));
                let id = self.t.pictures.need(&layer.image.as_str().into(), fit, false, self.t.now);
                match self.t.pictures.known(id, self.t.now) {
                    Known::Size(size) => {
                        let [w, h] = size.map(|v| v as f32);
                        content = match [layer.w > 0.0, layer.h > 0.0] {
                            [true, true] => [asked[0] - around[0], asked[1] - around[1]],
                            [true, false] => [asked[0] - around[0], (asked[0] - around[0]) * h / w],
                            [false, true] => [(asked[1] - around[1]) * w / h, asked[1] - around[1]],
                            [false, false] => [w * s, h * s],
                        }
                        .map(|v| v.max(1.0));
                        picture = Some(id);
                    }
                    Known::Coming(_) | Known::Failed => self.open.push(id),
                }
            }
            _ => {}
        }
        let total = [0, 1].map(|a| if asked[a] > 0.0 { asked[a] } else { content[a] + around[a] }.ceil().max(1.0));
        self.frame(&layer.frame, inner_rect(&layer.frame, [0.0; 2], total, s), Part::Layer);
        let free = [0, 1].map(|a| (total[a] - around[a] - content[a]) / 2.0);
        let at = [pad[0] + free[0], pad[1] + free[1]];
        if let Some(mut p) = text {
            p.block.align(content[0], streamchat_text::Side::Center);
            self.paragraph(&p, at);
        }
        if let Some(id) = picture {
            self.film(id, [at[0], at[1], content[0], content[1]], Part::Layer, ALONE);
        }
        self.size = total;
    }

    fn finish(self, card: &Card) -> Built {
        let mut reach = [0.0, 0.0, self.size[0], self.size[1]];
        for s in &self.out {
            let b = s.quad.bounds();
            reach = [reach[0].min(b[0]), reach[1].min(b[1]), reach[2].max(b[2]), reach[3].max(b[3])];
        }
        let lean = (streamchat_draw::chance(self.number, 3) - 0.5) * 2.0 * card.jitter;
        Built {
            size: self.size,
            reach,
            turn: card.turn + lean,
            em: card.text.face.size * self.scale,
            sprites: self.out,
            letters: self.letters,
            words: self.words,
            letter_count: self.letter_count,
            word_count: self.word_count,
            pictures: self.pictures,
            open: self.open,
            epoch: self.t.glyphs.epoch,
            runs: self.runs,
            mirror: false,
            counter: self.counter,
            alone: self.alone,
            bar: self.bar,
        }
    }
}

/// The "×3" at the end of a message that was written three times.
fn many(text: &Face) -> Label {
    Label {
        face: Face {
            font: text.font.clone(),
            size: text.size * 0.9,
            weight: 900.0,
            line: 115.0,
            paint: Paint::hex("#1a1203"),
            ..Face::default()
        },
        tag: Frame {
            on: true,
            fit: Wide::Hug,
            paint: Paint::hex("#ffb020"),
            alpha: 100.0,
            radius: text.size * 0.45,
            pad_x: text.size * 0.4,
            pad_y: 0.0,
            ..Frame::default()
        },
        ..Label::default()
    }
}

/// Names on YouTube may be a hundred characters long.
fn short(name: &str) -> String {
    const MOST: usize = 36;
    if name.chars().count() <= MOST {
        return name.to_string();
    }
    name.chars().take(MOST - 1).chain(['…']).collect()
}
