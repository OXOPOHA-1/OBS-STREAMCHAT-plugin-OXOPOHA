//! What is seen of the window besides its chat. While it is being arranged: a frame with eight
//! handles, and a card with everything that can be done. For a moment after that, if nobody has
//! written anything yet: where it is. In the colours of the plugin's own pages.

use std::sync::{Mutex, PoisonError};

use streamchat_core::i18n::{self, Lang};
use streamchat_core::{TEXT_ZOOM_MAX, TEXT_ZOOM_MIN, t};
use streamchat_draw::soft::{Picture, Soft};
use streamchat_draw::{Batch, Format, Frame, Kind, Load, Quad, Tex};
use streamchat_text::Fonts;

use crate::letters::{Word, write};
use crate::place::{Edge, PLAIN, Rect, scaled};

const VEIL: [u8; 4] = [12, 12, 13, 112];
const PANEL: [u8; 4] = [23, 23, 24, 255];
const BORDER: [u8; 4] = [47, 47, 50, 255];
const RAISED: [u8; 4] = [35, 35, 37, 255];
const HOVER: [u8; 4] = [46, 46, 49, 255];
const PRESSED: [u8; 4] = [58, 58, 62, 255];
const TEXT: [u8; 4] = [238, 238, 240, 255];
const MUTED: [u8; 4] = [162, 162, 168, 255];
const FAINT: [u8; 4] = [139, 139, 145, 255];
const ACCENT: [u8; 4] = [138, 180, 248, 255];
const ACCENT_HOVER: [u8; 4] = [168, 199, 250, 255];
const ACCENT_PRESSED: [u8; 4] = [116, 161, 236, 255];
const ACCENT_TEXT: [u8; 4] = [13, 26, 46, 255];
const SHADOW: [u8; 4] = [0, 0, 0, 110];

// Lengths in pixels of the design.
const CORNER: i32 = 12;
const LINE: i32 = 2;
/// How thick the handles are, how long at a corner and in the middle of a side.
const HANDLE: [i32; 3] = [5, 24, 36];
/// How far from the edge the pointer takes hold of it, and how far from a corner of both.
const GRASP: [i32; 2] = [10, 26];
const MARGIN: i32 = 12;
/// The card has two rows. It is no wider than this, however large the window is.
const ROW: i32 = 50;
const CARD: i32 = 440;
const ROUND: i32 = 10;
const PADDING: i32 = 8;
const BUTTON: i32 = 34;
const BUTTON_ROUND: i32 = 7;
/// Where the words of a row begin, and how far away from them everything else stays.
const INDENT: i32 = 38;
const GAP: i32 = 12;

/// What the pointer is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    Done,
    Smaller,
    Larger,
    Edge(Edge),
    /// Anywhere else: the window can be dragged by it.
    Body,
}

/// Everything its picture depends on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub size: [u32; 2],
    pub dpi: u32,
    /// Nothing: it only says where the window is.
    pub tools: Option<Tools>,
}

/// What the window can be arranged with.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tools {
    /// The size of the text in percent.
    pub zoom: u32,
    /// Under the pointer.
    pub hot: Option<Spot>,
    pub pressed: bool,
}

#[derive(Default)]
pub struct Panel {
    look: Option<Look>,
    words: Option<Words>,
    layout: Layout,
    behind: Picture,
    front: Picture,
}

/// The words, by their number in [`Words::all`].
const TITLE: usize = 0;
/// The longer one first.
const HINTS: [usize; 2] = [1, 2];
const DONE: usize = 3;
const SIZE: usize = 4;
const WHEEL: usize = 5;
const HERE: usize = 6;
const PERCENT: usize = 7;

struct Words {
    dpi: u32,
    lang: Lang,
    zoom: u32,
    all: [Word; 8],
    /// The widest that the percents can be: the buttons next to them stand still.
    widest: i32,
}

impl Words {
    fn new(fonts: &mut Fonts, dpi: u32, zoom: u32) -> Words {
        let mut say =
            |key: &str, size: f32, weight: f32| write(fonts, &t!(key), size * dpi as f32 / PLAIN as f32, weight);
        let (large, small) = ((13.0, 600.0), (12.0, 400.0));
        let words = [
            ("Desk.Title", large),
            ("Desk.Hint", small),
            ("Desk.Hint.Short", small),
            ("Desk.Done", large),
            ("Desk.Size", large),
            ("Desk.Size.Hint", small),
            ("Desk.Here", large),
        ]
        .map(|(key, (size, weight))| say(key, size, weight));
        let [title, hint, short, done, size, wheel, here] = words;
        let widest = Words::percent(fonts, dpi, TEXT_ZOOM_MAX).width.ceil() as i32;
        let percent = Words::percent(fonts, dpi, zoom);
        let all = [title, hint, short, done, size, wheel, here, percent];
        Words { dpi, lang: i18n::lang(), zoom, all, widest }
    }

    fn percent(fonts: &mut Fonts, dpi: u32, zoom: u32) -> Word {
        write(fonts, &t!("Desk.Percent", n = zoom), 13.0 * dpi as f32 / PLAIN as f32, 600.0)
    }

    fn width(&self, number: usize) -> i32 {
        self.all[number].width.ceil() as i32
    }
}

#[derive(Default)]
struct Layout {
    size: [i32; 2],
    dpi: u32,
    card: Rect,
    done: Rect,
    smaller: Rect,
    larger: Rect,
}

impl Layout {
    fn new(size: [u32; 2], dpi: u32, words: &Words) -> Layout {
        let px = |v: i32| scaled(v, dpi);
        let [w, h] = size.map(|v| v as i32);
        let (padding, button) = (px(PADDING), px(BUTTON));
        let wide = (w - 2 * px(MARGIN)).min(px(CARD));
        let card = Rect { x: (w - wide) / 2, y: px(MARGIN), w: wide, h: 2 * px(ROW) };
        let end = card.right() - padding;
        let wide = words.width(DONE) + 2 * px(16);
        let done = Rect { x: end - wide, y: card.y + padding, w: wide, h: button };
        let larger = Rect { x: end - button, y: card.y + px(ROW) + padding, w: button, h: button };
        // Without room for the words in front of them the buttons have the row for themselves.
        let beside = larger.x - 2 * px(PADDING) - words.widest - button;
        let room = beside - px(GAP) - card.x - px(INDENT);
        let x = if words.width(SIZE) <= room { beside } else { card.x + padding };
        Layout { size: [w, h], dpi, card, done, smaller: Rect { x, ..larger }, larger }
    }

    fn spot(&self, [x, y]: [i32; 2]) -> Spot {
        let on = |r: &Rect| x >= r.x && x < r.right() && y >= r.y && y < r.bottom();
        for (rect, spot) in [(&self.done, Spot::Done), (&self.smaller, Spot::Smaller), (&self.larger, Spot::Larger)] {
            if on(rect) {
                return spot;
            }
        }
        let [side, corner] = GRASP.map(|v| scaled(v, self.dpi));
        let near = |at: i32, size: i32, reach: i32| i8::from(at >= size - reach) - i8::from(at < reach);
        let [w, h] = self.size;
        let edge = Edge { x: near(x, w, side), y: near(y, h, side) };
        match edge {
            Edge { x: 0, y: 0 } => Spot::Body,
            // Near the end of a side its neighbour comes along.
            Edge { x: 0, .. } => Spot::Edge(Edge { x: near(x, w, corner), ..edge }),
            Edge { y: 0, .. } => Spot::Edge(Edge { y: near(y, h, corner), ..edge }),
            _ => Spot::Edge(edge),
        }
    }
}

impl Panel {
    /// Makes the pictures for this look. False if they are the ones there are.
    pub fn paint(&mut self, look: Look, fonts: &Mutex<Fonts>) -> bool {
        let known = self.words.take().filter(|w| w.dpi == look.dpi && w.lang == i18n::lang());
        let same = self.look == Some(look) && known.is_some();
        let fonts = || fonts.lock().unwrap_or_else(PoisonError::into_inner);
        let zoom = look.tools.map_or(100, |t| t.zoom);
        let words = match known {
            Some(mut words) => {
                if words.zoom != zoom {
                    words.zoom = zoom;
                    words.all[PERCENT] = Words::percent(&mut fonts(), look.dpi, zoom);
                }
                words
            }
            None => Words::new(&mut fonts(), look.dpi, zoom),
        };
        let words = self.words.insert(words);
        if same {
            return false;
        }
        self.layout = Layout::new(look.size, look.dpi, words);
        if self.look.is_none_or(|l| (l.size, l.dpi) != (look.size, look.dpi)) {
            self.behind = Soft::new().draw(&veil(&self.layout)).clone();
        }
        let front = match &look.tools {
            Some(tools) => tooled(tools, &self.layout, words),
            None => outlined(&self.layout, words),
        };
        self.front = Soft::new().draw(&front).clone();
        self.look = Some(look);
        true
    }

    /// Nothing of it is needed any more. False: nothing was there.
    pub fn clear(&mut self) -> bool {
        std::mem::take(self).look.is_some()
    }

    /// Seen through the chat: Windows gives the window the pointer only where something is.
    pub fn behind(&self) -> &Picture {
        &self.behind
    }

    pub fn front(&self) -> &Picture {
        &self.front
    }

    /// What is at this place of the window.
    pub fn spot(&self, at: [i32; 2]) -> Spot {
        self.layout.spot(at)
    }

    /// Whether a click on it would change anything.
    pub fn works(spot: Spot, zoom: u32) -> bool {
        match spot {
            Spot::Smaller => zoom > TEXT_ZOOM_MIN,
            Spot::Larger => zoom < TEXT_ZOOM_MAX,
            _ => true,
        }
    }
}

/// The texture with all words, one below the other.
const SHEET: Tex = Tex(1);

struct Paper {
    frame: Frame,
    sheet: [u32; 2],
}

impl Paper {
    fn new(layout: &Layout, words: &[Word]) -> Paper {
        let wide = words.iter().map(|w| w.size[0]).max().unwrap_or(0).max(1);
        let high = words.iter().map(|w| w.size[1]).sum::<u32>().max(1);
        let sheet = [wide, high];
        let mut loads = vec![Load::New { tex: SHEET, format: Format::Mask, size: sheet }];
        let mut top = 0;
        for word in words {
            loads.push(Load::Part { tex: SHEET, at: [0, top], size: word.size, bytes: word.bytes.clone() });
            top += word.size[1];
        }
        let size = layout.size.map(|v| v as u32);
        let mut paper = Paper { frame: Frame { size, loads, ..Frame::default() }, sheet };
        paper.clip(None);
        paper
    }

    /// What follows is only seen inside this rectangle.
    fn clip(&mut self, clip: Option<Rect>) {
        let first = self.frame.quads.len() as u32;
        let clip = clip.map(|r| [r.x, r.y, r.right(), r.bottom()].map(|v| v as f32));
        self.frame.batches.push(Batch { first, end: first, mask: Some(SHEET), clip, ..Batch::default() });
    }

    fn quad(&mut self, quad: Quad) {
        self.frame.quads.push(quad);
        if let Some(batch) = self.frame.batches.last_mut() {
            batch.end += 1;
        }
    }

    fn shape(&mut self, rect: Rect, bend: i32, room: f32) -> Quad {
        let half = [rect.w as f32 / 2.0, rect.h as f32 / 2.0];
        Quad { bend: bend as f32, ..Quad::shape(rect.x as f32 + half[0], rect.y as f32 + half[1], half, room) }
    }

    fn fill(&mut self, rect: Rect, bend: i32, tint: [u8; 4]) {
        let quad = Quad { tint, ..self.shape(rect, bend, 1.0) };
        self.quad(quad);
    }

    fn ring(&mut self, rect: Rect, bend: i32, line: i32, tint: [u8; 4]) {
        let quad = Quad { kind: Kind::Ring, line: line as f32, tint, ..self.shape(rect, bend, 1.0) };
        self.quad(quad);
    }

    fn shadow(&mut self, rect: Rect, bend: i32, sigma: f32) {
        let quad = Quad { kind: Kind::Blur, line: sigma, tint: SHADOW, ..self.shape(rect, bend, sigma * 3.0) };
        self.quad(quad);
    }

    /// `number`: which of the words the paper was made with. `pen`: where it begins to write.
    fn word(&mut self, words: &[Word], number: usize, pen: [i32; 2], tint: [u8; 4]) {
        let Some(word) = words.get(number).filter(|w| w.size[0] > 0) else { return };
        let above: u32 = words[..number].iter().map(|w| w.size[1]).sum();
        let [w, h] = word.size.map(|v| v as f32);
        let [wide, high] = self.sheet.map(|v| v as f32);
        let quad = Quad {
            kind: Kind::Mask,
            uv: [0.0, above as f32 / high, w / wide, (above as f32 + h) / high],
            on: [-w / 2.0, -h / 2.0, w / 2.0, h / 2.0],
            half: [w / 2.0 + 2.0, h / 2.0 + 2.0],
            tint,
            ..Quad::default()
        };
        let [x, y] = [pen[0] - word.pen[0], pen[1] - word.pen[1]].map(|v| v as f32);
        self.quad(quad.spread(x + w / 2.0, y + h / 2.0));
    }

    /// Something words lie on.
    fn card(&mut self, rect: Rect, dpi: u32) {
        let px = |v: i32| scaled(v, dpi);
        self.shadow(Rect { y: rect.y + px(3), ..rect }, px(ROUND), px(8) as f32);
        self.fill(rect, px(ROUND), PANEL);
        self.ring(rect, px(ROUND), px(1).max(1), BORDER);
    }
}

impl Layout {
    fn whole(&self) -> Rect {
        Rect { x: 0, y: 0, w: self.size[0], h: self.size[1] }
    }

    /// Where the pen begins to write the large words, for them to be in the middle of this.
    fn middle(&self, rect: Rect, width: i32) -> [i32; 2] {
        // Capital letters of these fonts are seven tenths of their size high.
        let half = scaled(13, self.dpi) as f32 * 0.35;
        [rect.x + (rect.w - width) / 2, rect.y + (rect.h as f32 / 2.0 + half).round() as i32]
    }
}

fn veil(layout: &Layout) -> Frame {
    let mut paper = Paper::new(layout, &[]);
    paper.fill(layout.whole(), scaled(CORNER, layout.dpi), VEIL);
    paper.frame
}

/// Where the window is.
fn outlined(layout: &Layout, words: &Words) -> Frame {
    let px = |v: i32| scaled(v, layout.dpi);
    let whole = layout.whole();
    let mut paper = Paper::new(layout, &words.all);
    paper.ring(whole, px(CORNER), px(LINE), ACCENT);
    let (w, h) = (words.width(HERE) + 2 * px(14), px(38));
    if w < whole.w {
        let card = Rect { x: (whole.w - w) / 2, y: (whole.h - h) / 2, w, h };
        paper.card(card, layout.dpi);
        paper.word(&words.all, HERE, layout.middle(card, words.width(HERE)), TEXT);
    }
    paper.frame
}

/// Everything the window is arranged with.
fn tooled(tools: &Tools, layout: &Layout, words: &Words) -> Frame {
    let px = |v: i32| scaled(v, layout.dpi);
    let hot = |spot: Spot| tools.hot == Some(spot) && Panel::works(spot, tools.zoom);
    let mut paper = Paper::new(layout, &words.all);
    let ([w, h], whole, corner) = (layout.size, layout.whole(), px(CORNER));

    paper.ring(whole, corner, px(LINE), ACCENT);
    let [thick, long, middle] = HANDLE.map(px);
    let lit = |x: i8, y: i8| if hot(Spot::Edge(Edge { x, y })) { ACCENT_HOVER } else { ACCENT };
    for (x, y) in [(-1, -1), (1, -1), (-1, 1), (1, 1)] {
        let at = |side: i8, size: i32| if side < 0 { 0 } else { size - long };
        paper.clip(Some(Rect { x: at(x, w), y: at(y, h), w: long, h: long }));
        paper.ring(whole, corner, thick, lit(x, y));
    }
    paper.clip(None);
    for (x, y) in [(0, -1), (0, 1), (-1, 0), (1, 0)] {
        // Half of it lies outside the window: only the inner corners are round.
        let at = |side: i8, size: i32| match side {
            0 => ((size - middle) / 2, middle),
            s if s < 0 => (-thick, 2 * thick),
            _ => (size - thick, 2 * thick),
        };
        let ((left, wide), (top, high)) = (at(x, w), at(y, h));
        paper.fill(Rect { x: left, y: top, w: wide, h: high }, px(2), lit(x, y));
    }

    let (card, line) = (layout.card, px(1).max(1));
    paper.card(card, layout.dpi);
    paper.fill(Rect { x: card.x + line, y: card.y + px(ROW), w: card.w - 2 * line, h: line }, 0, BORDER);
    let dot = px(3);
    for (column, row) in [(0, 0), (1, 0), (0, 1), (1, 1), (0, 2), (1, 2)] {
        let top = card.y + (px(ROW) - 5 * dot) / 2;
        let at = Rect { x: card.x + px(14) + column * 2 * dot, y: top + row * 2 * dot, w: dot, h: dot };
        paper.fill(at, dot, FAINT);
    }
    let left = card.x + px(INDENT);
    for (row, title, hints, end) in [(0, TITLE, &HINTS[..], layout.done.x), (1, SIZE, &[WHEEL], layout.smaller.x)] {
        let fits = |n: &usize| words.width(*n) <= end - px(GAP) - left;
        let row = Rect { x: left, y: card.y + row * px(ROW), w: words.width(title), h: px(ROW) };
        match hints.iter().find(|n| fits(n)) {
            _ if !fits(&title) => {}
            Some(hint) => {
                paper.word(&words.all, title, [left, row.y + px(21)], TEXT);
                paper.word(&words.all, *hint, [left, row.y + px(38)], MUTED);
            }
            None => paper.word(&words.all, title, layout.middle(row, row.w), TEXT),
        }
    }

    let tone = |spot: Spot, colors: [[u8; 4]; 3]| colors[usize::from(hot(spot)) * (1 + usize::from(tools.pressed))];
    let (done, button) = (layout.done, px(BUTTON_ROUND));
    paper.fill(done, button, tone(Spot::Done, [ACCENT, ACCENT_HOVER, ACCENT_PRESSED]));
    paper.word(&words.all, DONE, layout.middle(done, words.width(DONE)), ACCENT_TEXT);

    let stroke = px(2).max(1);
    let (smaller, larger) = (layout.smaller, layout.larger);
    for (spot, rect) in [(Spot::Smaller, smaller), (Spot::Larger, larger)] {
        paper.fill(rect, button, tone(spot, [RAISED, HOVER, PRESSED]));
        let ink = if Panel::works(spot, tools.zoom) { TEXT } else { [FAINT[0], FAINT[1], FAINT[2], 110] };
        // An odd length with an odd stroke, or both even: the cross is even on all sides.
        let long = px(12) + (px(12) - stroke) % 2;
        let sign = |w: i32, h: i32| Rect { x: rect.x + (rect.w - w) / 2, y: rect.y + (rect.h - h) / 2, w, h };
        paper.fill(sign(long, stroke), 0, ink);
        if spot == Spot::Larger {
            let half = (long - stroke) / 2;
            let up = sign(stroke, long);
            paper.fill(Rect { h: half, ..up }, 0, ink);
            paper.fill(Rect { y: up.y + half + stroke, h: half, ..up }, 0, ink);
        }
    }
    let between = Rect { x: smaller.right(), w: larger.x - smaller.right(), ..smaller };
    paper.word(&words.all, PERCENT, layout.middle(between, words.width(PERCENT)), TEXT);
    paper.frame
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::OnceLock;

    fn fonts() -> &'static Mutex<Fonts> {
        static FONTS: OnceLock<Mutex<Fonts>> = OnceLock::new();
        crate::register_locales();
        FONTS.get_or_init(|| Mutex::new(Fonts::new()))
    }

    fn look(size: [u32; 2], dpi: u32) -> Look {
        with(Tools { zoom: 100, ..Tools::default() }, size, dpi)
    }

    fn with(tools: Tools, size: [u32; 2], dpi: u32) -> Look {
        Look { size, dpi, tools: Some(tools) }
    }

    fn painted(look: Look) -> Panel {
        let mut panel = Panel::default();
        assert!(panel.paint(look, fonts()));
        panel
    }

    #[test]
    fn everything_can_be_reached_in_the_smallest_window() {
        for dpi in [96, 120, 144, 192, 240] {
            let size = crate::place::least(dpi);
            let panel = painted(look(size.map(|v| v as u32), dpi));
            let l = &panel.layout;
            assert!(l.card.x > 0 && l.card.right() < size[0] && l.card.bottom() < size[1], "{dpi}: {:?}", l.card);
            for (rect, spot) in [(l.done, Spot::Done), (l.smaller, Spot::Smaller), (l.larger, Spot::Larger)] {
                let inside = rect.x > l.card.x && rect.right() < l.card.right() && rect.bottom() < l.card.bottom();
                assert!(inside, "{dpi}: {spot:?} {rect:?}");
                assert_eq!(panel.spot([rect.x + rect.w / 2, rect.y + rect.h / 2]), spot);
            }
            let between = l.larger.x - l.smaller.right();
            assert!(between > panel.words.as_ref().unwrap().widest, "{dpi}: {between}");
            assert_eq!(panel.spot([l.card.x + 4, l.card.y + 25]), Spot::Body);
        }
    }

    #[test]
    fn every_edge_and_every_corner_is_a_handle() {
        let panel = painted(look([420, 620], 96));
        let edge = |x, y| Spot::Edge(Edge { x, y });
        for (at, spot) in [
            ([0, 0], edge(-1, -1)),
            ([20, 3], edge(-1, -1)),
            ([3, 20], edge(-1, -1)),
            ([210, 0], edge(0, -1)),
            ([419, 0], edge(1, -1)),
            ([419, 300], edge(1, 0)),
            ([419, 619], edge(1, 1)),
            ([400, 615], edge(1, 1)),
            ([210, 619], edge(0, 1)),
            ([0, 619], edge(-1, 1)),
            ([0, 300], edge(-1, 0)),
            ([20, 20], Spot::Body),
            ([210, 300], Spot::Body),
        ] {
            assert_eq!(panel.spot(at), spot, "{at:?}");
        }
    }

    #[test]
    fn it_catches_the_pointer_everywhere() {
        // Windows lets clicks through where a window is entirely transparent.
        let panel = painted(look([300, 200], 96));
        let mut all = vec![0; 300 * 200 * 4];
        crate::canvas::put(&[panel.behind(), panel.front()], [300, 200], [0, 0, 300, 200], &mut all);
        let holes = |inset: usize| {
            let row = |y: usize| &all[y * 1200..(y + 1) * 1200];
            (inset..200 - inset)
                .flat_map(|y| row(y).chunks(4).skip(inset).take(300 - 2 * inset))
                .filter(|p| p[3] == 0)
                .count()
        };
        assert_eq!(holes(4), 0);
        assert!(holes(0) < 100, "only the round corners: {}", holes(0));
    }

    #[test]
    fn it_is_painted_anew_only_when_it_looks_different() {
        let mut panel = painted(look([420, 620], 96));
        let before = panel.front.clone();
        let tools = Tools { zoom: 100, ..Tools::default() };
        assert!(!panel.paint(look([420, 620], 96), fonts()));
        for other in [Tools { hot: Some(Spot::Done), ..tools }, Tools { zoom: 135, ..tools }] {
            assert!(panel.paint(with(other, [420, 620], 96), fonts()));
            assert_ne!(panel.front, before);
        }
        assert!(panel.paint(look([420, 620], 96), fonts()));
        assert_eq!(panel.front, before);
        // Another size.
        assert!(panel.paint(look([500, 620], 96), fonts()));
        assert_eq!((panel.front.size, panel.behind.size), ([500, 620], [500, 620]));
        assert!(panel.clear() && !panel.clear());
        assert_eq!((panel.front.size, panel.behind.size), ([0, 0], [0, 0]));
        assert!(!Panel::works(Spot::Smaller, 50) && Panel::works(Spot::Larger, 50));
        assert!(Panel::works(Spot::Smaller, 300) && !Panel::works(Spot::Larger, 300));
    }

    #[test]
    fn it_says_where_the_window_is() {
        // Its words fit into the smallest window, whatever the resolution.
        for dpi in [96, 144, 192] {
            let size = crate::place::least(dpi).map(|v| v as u32);
            let panel = painted(Look { size, dpi, tools: None });
            let [w, h] = size.map(|v| v as usize);
            let middle = &panel.front.pixels[h / 2 * w * 4..(h / 2 + 1) * w * 4];
            let bright = middle.chunks(4).filter(|p| p[..3].iter().all(|v| *v > 150)).count();
            assert!(bright > 10, "{dpi}: {bright}");
        }
    }

    #[test]
    #[ignore = "writes pictures to look at into the folder OUT"]
    fn pictures() {
        i18n::set_lang(Lang::Ru);
        let tools = Tools { zoom: 100, ..Tools::default() };
        let hot = |spot| Tools { hot: Some(spot), ..tools };
        for (name, look) in [
            ("panel-100", look([420, 620], 96)),
            ("panel-100-hot", with(hot(Spot::Done), [420, 620], 96)),
            ("panel-100-wide", with(hot(Spot::Larger), [760, 300], 96)),
            ("panel-100-narrow", look([300, 400], 96)),
            ("panel-100-least", look([220, 160], 96)),
            ("panel-125", look([525, 775], 120)),
            ("panel-150", look([630, 930], 144)),
            ("panel-200-least", with(Tools { zoom: 50, ..tools }, [440, 320], 192)),
            ("panel-100-here", Look { size: [420, 620], dpi: 96, tools: None }),
        ] {
            let panel = painted(look);
            let [w, h] = look.size;
            let mut bytes = vec![0; w as usize * h as usize * 4];
            crate::canvas::put(&[&panel.behind, &panel.front], look.size, [0, 0, w, h], &mut bytes);
            crate::testing::save(name, look.size, &bytes);
        }
    }
}
