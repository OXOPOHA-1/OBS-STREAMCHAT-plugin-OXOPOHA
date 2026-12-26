//! The design document: everything about how a chat looks and moves, as data.
//!
//! A design says how messages are arranged ([`Flow`]), what one message is made of ([`Card`]),
//! how it arrives, lives and leaves ([`Motion`]), which messages are special ([`Rule`]), how the
//! "×N" combo and the message shown on screen look, and what surrounds the chat ([`Scene`]).
//! Files hold only what differs from the defaults, so a small idea stays a small file.
//!
//! Lengths are in pixels of the source at 100 % text size, times in milliseconds or seconds as
//! the unit of the field says, angles in degrees.

pub mod node;
pub mod old;
pub mod paint;
pub mod var;

use serde_json::{Value, json};

pub use node::{Choice, Node, merge, patched};
use node::{Kind, changes, choice, ends, flag, inner, many, many_then, node, num, pick, several, word_list, words};
pub use paint::{By, Ink, Over, Paint};
use paint::{color, paint};
pub use var::Var;
use var::var;

/// The version of the format this crate writes.
pub const VERSION: f32 = 1.0;

/// Every Windows has it, with Latin, Cyrillic and much more.
pub const FONT: &str = "Segoe UI";

node! {
    /// A whole design.
    pub struct Design {
        v: f32 = num(1.0, 1000.0, 1.0, ""), VERSION;
        colors: Colors = inner(), Colors::default();
        flow: Flow = Arrangement, Flow::default();
        card: Card = inner(), Card::default();
        motion: Motion = inner(), Motion::default();
        /// Messages that look or move differently; later rules win over earlier ones.
        special: Vec<Rule> = many_then(40, Rule::sensible), Rule::usual();
        spot: Spot = inner(), Spot::default();
        combo: Combo = inner(), Combo::default();
        scene: Scene = inner(), Scene::default();
    }
}

impl Design {
    /// The same with colours in the place of their names.
    pub fn colored(&self) -> Design {
        let mut d = self.clone();
        self.colors.apply(&mut d);
        d
    }
}

node! {
    /// The colours that the rest of a design calls by their names: change one of them, and a whole
    /// style looks different.
    pub struct Colors {
        /// What is to be noticed first: donations.
        accent: [u8; 4] = color(), [0xFF, 0xD2, 0x3F, 255];
        /// What is to be noticed as well: subscriptions, raids.
        second: [u8; 4] = color(), [0x91, 0x46, 0xFF, 255];
        /// What messages stand on.
        base: [u8; 4] = color(), [0, 0, 0, 255];
        /// What they are written with.
        text: [u8; 4] = color(), [255; 4];
    }
}

impl Colors {
    pub fn apply(&self, node: &mut impl Node) {
        node.paints(&mut |paint| paint.inks().iter_mut().for_each(|ink| *ink = self.of(*ink)));
    }

    /// The colour for a name; whatever is none of the design's own stays as it is.
    pub(crate) fn of(&self, ink: Ink) -> Ink {
        Ink::Rgba(match ink {
            Ink::Accent => self.accent,
            Ink::OnAccent => on(self.accent),
            Ink::Second => self.second,
            Ink::OnSecond => on(self.second),
            Ink::Base => self.base,
            Ink::Text => self.text,
            Ink::Toned(tone) => match self.of(tone.ink()) {
                Ink::Rgba(c) => tone.on(c),
                _ => return ink,
            },
            other => return other,
        })
    }
}

/// White or, where white can hardly be read, a very dark tone of the same colour.
pub(crate) fn on([r, g, b, _]: [u8; 4]) -> [u8; 4] {
    let white = 1.05 / (crate::colors::lightness([r, g, b]) + 0.05);
    let dark = |v: u8| (f32::from(v) * 0.08) as u8;
    if white >= 3.6 { [255; 4] } else { [dark(r), dark(g), dark(b), 255] }
}

// ------------------------------------------------------------------------------- arrangement

choice! {
    /// How messages are arranged.
    pub enum FlowKind {
        /// One under another.
        Column = "column",
        /// Side by side, new ones push the others along.
        Row = "row",
        /// A running line or, going up or down, film credits: everything moves all the time.
        Run = "run",
        /// Each message flies across the source in a free lane.
        Lanes = "lanes",
        /// Messages pop up at free places.
        Free = "free",
        /// Messages fall and pile up.
        Fall = "fall",
        /// One message at a time.
        Single = "single",
        /// Messages travel around the edge of the source, for example around a camera.
        Orbit = "orbit",
        /// Everybody walks about with what they said last.
        Walk = "walk",
    }
}

choice! {
    /// The side new messages come from.
    pub enum Side { Bottom = "bottom", Top = "top", Left = "left", Right = "right" }
}

choice! {
    /// Where a message stands across the flow.
    pub enum Align {
        Start = "start",
        Center = "center",
        End = "end",
        /// One left, one right.
        Zigzag = "zigzag",
        /// Every person keeps a side, like in a messenger.
        Sides = "sides",
    }
}

node! {
    pub struct Flow {
        kind: FlowKind = pick(), FlowKind::Column;
        from: Side = pick(), Side::Bottom;
        align: Align = pick(), Align::Start;
        /// Everything the other way round, as in a mirror: for a chat at the right edge of the
        /// screen.
        mirror: bool = flag(), false;
        /// Single: where it stands.
        at: Place = pick(), Place::Center;
        gap: f32 = num(-60.0, 200.0, 1.0, "px"), 4.0;
        /// Free space along the edges of the source.
        pad: f32 = num(0.0, 300.0, 1.0, "px"), 8.0;
        /// The widest a message may get.
        width: f32 = num(5.0, 100.0, 1.0, "%"), 100.0;
        max: f32 = num(1.0, 200.0, 1.0, ""), 30.0;
        /// How long a message stays; 0: until newer ones push it out.
        life: f32 = num(0.0, 3600.0, 1.0, "s"), 0.0;
        /// Column and row: what does not fit any more fades away as a whole instead of being cut
        /// by the edge of the source.
        whole: bool = flag(), true;
        /// Run, lanes, orbit and walk.
        speed: f32 = num(5.0, 2000.0, 5.0, "px/s"), 120.0;
        /// Free: how far from the middle; lanes: how much speeds differ; fall: how far sideways.
        spread: f32 = num(0.0, 100.0, 1.0, "%"), 60.0;
        /// Fall: how much of its speed is left after a hit.
        bounce: f32 = num(0.0, 100.0, 1.0, "%"), 35.0;
        /// Free: how much of the middle of the source stays empty.
        clear: f32 = num(0.0, 90.0, 1.0, "%"), 0.0;
    }
}

impl Flow {
    /// Where messages come from when a design does not say so: nothing falls upwards.
    fn usual_side(kind: FlowKind) -> Side {
        if kind == FlowKind::Fall { Side::Top } else { Flow::default().from }
    }
}

/// How a design writes its [`Flow`]: `from` is only left out where it is the usual side for the kind.
struct Arrangement;

impl Kind<Flow> for Arrangement {
    fn read(&self, value: Option<&Value>, default: Flow) -> Flow {
        let side = value.and_then(|v| v.get("from")).and_then(Value::as_str).and_then(Side::parse);
        let flow = inner().read(value, default);
        Flow { from: side.unwrap_or(Flow::usual_side(flow.kind)), ..flow }
    }
    fn write(&self, value: &Flow) -> Value {
        let mut all = value.write_full();
        if value.from == Flow::usual_side(value.kind)
            && let Some(all) = all.as_object_mut()
        {
            all.remove("from");
        }
        all
    }
    fn write_full(&self, value: &Flow) -> Value {
        value.write_full()
    }
    fn clean(&self, value: &Value) -> Option<Value> {
        Kind::<Flow>::clean(&inner(), value)
    }
    fn schema(&self, default: &Flow) -> Value {
        inner().schema(default)
    }
    fn paints(&self, value: &mut Flow, each: &mut dyn FnMut(&mut Paint)) {
        value.paints(each);
    }
}

// ------------------------------------------------------------------------------- text and boxes

node! {
    /// Letters: font, size, colour, effects.
    pub struct Face {
        /// Several names with commas between them: the first one this computer has. Empty: the font
        /// of the message's text.
        font: String = words(120), String::new();
        size: f32 = num(6.0, 300.0, 1.0, "px"), 20.0;
        weight: f32 = num(100.0, 900.0, 100.0, ""), 600.0;
        /// Narrower and wider letters, if the font has them.
        width: f32 = num(50.0, 200.0, 1.0, "%"), 100.0;
        italic: bool = flag(), false;
        upper: bool = flag(), false;
        spacing: f32 = num(-20.0, 100.0, 0.1, "px"), 0.0;
        line: f32 = num(70.0, 300.0, 1.0, "%"), 130.0;
        paint: Paint = paint(), Paint::Plain(Ink::Text);
        alpha: f32 = num(0.0, 100.0, 1.0, "%"), 100.0;
        outline: f32 = num(0.0, 24.0, 0.5, "px"), 0.0;
        outline_paint: Paint = paint(), Paint::Plain(Ink::BLACK);
        shadow: Shadow = inner(), Shadow { alpha: 0.0, ..Shadow::default() };
        /// A second, wider one below it: letters without a box can be read on anything then.
        haze: Shadow = inner(), Shadow { blur: 12.0, alpha: 0.0, ..Shadow::default() };
        glow: Glow = inner(), Glow::default();
        /// Bends the line into an arc: 0 is straight, 100 a half circle, below 0 the other way.
        bend: f32 = num(-100.0, 100.0, 1.0, "%"), 0.0;
    }
}

node! {
    pub struct Shadow {
        x: f32 = num(-60.0, 60.0, 1.0, "px"), 0.0;
        y: f32 = num(-60.0, 60.0, 1.0, "px"), 2.0;
        blur: f32 = num(0.0, 60.0, 1.0, "px"), 4.0;
        /// How much larger it is than what throws it, on every side.
        spread: f32 = num(0.0, 30.0, 0.5, "px"), 0.0;
        paint: Paint = paint(), Paint::Plain(Ink::BLACK);
        alpha: f32 = num(0.0, 100.0, 1.0, "%"), 80.0;
    }
}

node! {
    pub struct Glow {
        /// 0: none.
        size: f32 = num(0.0, 80.0, 1.0, "px"), 0.0;
        paint: Paint = paint(), Paint::Plain(Ink::User);
        power: f32 = num(0.0, 300.0, 5.0, "%"), 100.0;
    }
}

choice! {
    /// Whether a box takes the whole width or only what its content needs.
    pub enum Fit { Wide = "wide", Hug = "hug" }
}

choice! {
    pub enum Shape {
        Round = "round",
        /// Corners cut off at an angle.
        Cut = "cut",
        /// A parallelogram.
        Slant = "slant",
    }
}

choice! {
    pub enum Edge {
        Plain = "plain",
        Double = "double",
        /// Lit from the top left, like old windows and buttons.
        Bevel = "bevel",
    }
}

choice! {
    /// The pointer of a speech bubble.
    pub enum Tail {
        None = "none",
        Left = "left",
        Right = "right",
        TopLeft = "topLeft",
        Top = "top",
        TopRight = "topRight",
        BottomLeft = "bottomLeft",
        Bottom = "bottom",
        BottomRight = "bottomRight",
    }
}

choice! {
    pub enum ImageFit {
        Cover = "cover",
        Stretch = "stretch",
        Tile = "tile",
        /// Corners keep their size, the middle stretches: for frames drawn as a picture.
        Frame = "frame",
    }
}

choice! {
    pub enum StripeSide {
        None = "none",
        Left = "left",
        Right = "right",
        Top = "top",
        Bottom = "bottom",
        Both = "both",
    }
}

choice! {
    pub enum Corner {
        TopLeft = "topLeft",
        TopRight = "topRight",
        BottomLeft = "bottomLeft",
        BottomRight = "bottomRight",
    }
}

node! {
    /// A background with everything around it.
    pub struct Frame {
        on: bool = flag(), true;
        fit: Fit = pick(), Fit::Wide;
        paint: Paint = paint(), Paint::Plain(Ink::Base);
        alpha: f32 = num(0.0, 100.0, 1.0, "%"), 60.0;
        /// Whatever is behind it is out of focus by this much: frosted glass.
        frost: f32 = num(0.0, 60.0, 1.0, "px"), 0.0;
        /// Its own edge is out of focus by this much: a dark haze instead of a box.
        soft: f32 = num(0.0, 200.0, 1.0, "px"), 0.0;
        /// A second colour over the first one: a tint for donations or mentions.
        wash: Paint = paint(), Paint::vanishing(Ink::Event);
        wash_alpha: f32 = num(0.0, 100.0, 1.0, "%"), 0.0;
        /// A picture on top of the colour, by its address in the plugin (`/img/…`).
        image: String = words(300), String::new();
        image_fit: ImageFit = pick(), ImageFit::Cover;
        image_alpha: f32 = num(0.0, 100.0, 1.0, "%"), 100.0;
        /// [`ImageFit::Frame`]: how much of the picture's edge is the frame.
        image_edge: f32 = num(1.0, 200.0, 1.0, "px"), 16.0;
        shape: Shape = pick(), Shape::Round;
        radius: f32 = num(0.0, 200.0, 1.0, "px"), 8.0;
        /// Corners with a radius of their own, like the one a messenger's bubble points with.
        sharp: Vec<Corner> = several(), Vec::new();
        sharp_radius: f32 = num(0.0, 200.0, 1.0, "px"), 3.0;
        pad_x: f32 = num(0.0, 200.0, 0.5, "px"), 10.0;
        pad_y: f32 = num(0.0, 200.0, 0.5, "px"), 6.0;
        /// Room for something at one side only: a sign, a picture.
        more_left: f32 = num(0.0, 400.0, 1.0, "px"), 0.0;
        more_right: f32 = num(0.0, 400.0, 1.0, "px"), 0.0;
        /// How much of the room at both sides lies outside of its place: letters in the box and
        /// letters without one then begin at the same edge.
        out: f32 = num(0.0, 200.0, 0.5, "px"), 0.0;
        /// More room below than above, or less.
        drop: f32 = num(-60.0, 60.0, 0.5, "px"), 0.0;
        border: f32 = num(0.0, 40.0, 0.5, "px"), 0.0;
        border_paint: Paint = paint(), Paint::Plain(Ink::Text);
        border_alpha: f32 = num(0.0, 100.0, 1.0, "%"), 100.0;
        edge: Edge = pick(), Edge::Plain;
        shadow: Shadow = inner(), Shadow { alpha: 0.0, ..Shadow::default() };
        /// The same inside: light along the upper edge, darkness in the corners.
        inner: Shadow = inner(), Shadow { alpha: 0.0, ..Shadow::default() };
        glow: Glow = inner(), Glow::default();
        tail: Tail = pick(), Tail::None;
        tail_size: f32 = num(4.0, 80.0, 1.0, "px"), 12.0;
        stripe: StripeSide = pick(), StripeSide::None;
        stripe_width: f32 = num(1.0, 40.0, 1.0, "px"), 4.0;
        stripe_paint: Paint = paint(), Paint::Plain(Ink::Platform);
        /// The stripe as a rounded bar inside the box instead of along its very edge.
        stripe_inset: bool = flag(), false;
    }
}

impl Frame {
    /// A box that is switched off until somebody wants it.
    fn off() -> Frame {
        Frame { on: false, fit: Fit::Hug, ..Frame::default() }
    }
}

// ------------------------------------------------------------------------------- one message

choice! {
    /// Where the name stands and where the text goes.
    pub enum Plan {
        /// Everything in one line, the text wraps under it.
        Line = "line",
        /// The name above, the text below.
        Stack = "stack",
        /// Names in a column of their own, texts in another.
        Columns = "columns",
        /// The picture of the writer at the side, name and text next to it.
        Side = "side",
        /// The picture of the writer below, name and text above it.
        Over = "over",
    }
}

choice! {
    /// The small things next to the name.
    pub enum Part {
        Avatar = "avatar",
        Icon = "icon",
        Badges = "badges",
        Name = "name",
        Time = "time",
        /// A drawing of what happened: a coin, a star, a present.
        Sign = "sign",
        /// What happened, for example a donation: here instead of in a line of its own.
        Title = "title",
        /// Only how much: "500 ₽", "7 months". Then the title leaves it out.
        Value = "value",
        /// Free space: what follows stands at the far end of the line.
        Space = "space",
    }
}

choice! {
    pub enum Lines { Start = "start", Center = "center", End = "end" }
}

choice! {
    /// Where it says what happened, unless that stands next to the name.
    pub enum TitleAt {
        /// In a line of its own above everything.
        Above = "above",
        /// Before the text, in the same line.
        Text = "text",
        /// The same, but only how much: "500 ₽".
        Amount = "amount",
        None = "none",
    }
}

choice! {
    /// The side a message stands on.
    pub enum Stand {
        /// Where all of them do.
        Flow = "flow",
        Start = "start",
        Center = "center",
        End = "end",
    }
}

node! {
    /// What one message is made of.
    pub struct Card {
        plan: Plan = pick(), Plan::Stack;
        /// What stands next to the name, in this order; what is missing is not shown.
        parts: Vec<Part> = several(), vec![Part::Icon, Part::Badges, Part::Name];
        /// When [`Part::Icon`] is there: always, or only while it can tell platforms apart.
        marks: Marks = pick(), Marks::Auto;
        lines: Lines = pick(), Lines::Start;
        stand: Stand = pick(), Stand::Flow;
        /// [`Plan::Columns`]: how much of the width the names take; 0: every name as much as it needs.
        name_width: f32 = num(0.0, 80.0, 1.0, "%"), 35.0;
        /// [`Plan::Columns`]: the name stands beside the middle of the text, not beside its first line.
        name_middle: bool = flag(), false;
        part_gap: f32 = num(0.0, 60.0, 1.0, "px"), 5.0;
        body_gap: f32 = num(-40.0, 80.0, 1.0, "px"), 2.0;
        /// No message is lower than this; 0: as high as its content. Without a box around all of it the
        /// box around the text grows.
        min_high: f32 = num(0.0, 400.0, 1.0, "px"), 0.0;
        turn: f32 = num(-180.0, 180.0, 1.0, "°"), 0.0;
        /// Turns every message a little differently, up to this angle.
        jitter: f32 = num(0.0, 90.0, 1.0, "°"), 0.0;
        /// Messages that stand on the right side are laid out the other way round.
        mirror: bool = flag(), true;
        /// Several messages of one person in a row show the name only once.
        join: bool = flag(), false;
        /// Around everything.
        frame: Frame = inner(), Frame::default();
        /// Around the line with the name.
        head: Frame = inner(), Frame::off();
        /// Around the text only.
        bubble: Frame = inner(), Frame::off();
        name: Label = inner(), Label {
            face: Face { weight: 700.0, paint: Paint::Plain(Ink::User), ..Face::default() },
            ..Label::default()
        };
        text: Label = inner(), Label {
            face: Face { font: FONT.to_string(), ..Face::default() },
            ..Label::default()
        };
        time: Label = inner(), Label { face: Face { size: 14.0, alpha: 60.0, ..Face::default() }, ..Label::default() };
        /// "Super Chat · 500 ₽", "Raid · 250 viewers"…
        title: Label = inner(), Label {
            face: Face { size: 17.0, weight: 800.0, paint: Paint::Plain(Ink::Event), ..Face::default() },
            before: "★ ".to_string(),
            ..Label::default()
        };
        title_at: TitleAt = pick(), TitleAt::Above;
        value: Label = inner(), Label {
            face: Face { size: 17.0, weight: 800.0, paint: Paint::Plain(Ink::Event), ..Face::default() },
            ..Label::default()
        };
        sign: Mark = inner(), Mark { ink: MarkInk::Paint, paint: Paint::Plain(Ink::Event), ..Mark::default() };
        icon: Mark = inner(), Mark::default();
        badge: Mark = inner(), Mark::default();
        avatar: Avatar = inner(), Avatar::default();
        emote: Emotes = inner(), Emotes::default();
        /// Whom a message answers, small before it.
        reply: bool = flag(), true;
        /// Compared with the text.
        reply_size: f32 = num(40.0, 150.0, 5.0, "%"), 80.0;
        /// Longer texts end with "…"; 0: all of it.
        max_lines: f32 = num(0.0, 50.0, 1.0, ""), 0.0;
        /// Before that they get smaller, by this much at most. What somebody has paid for is never
        /// cut off.
        shrink: f32 = num(0.0, 60.0, 5.0, "%"), 0.0;
        /// Things of the streamer's own on every message.
        decor: Vec<Decor> = many(8), Vec::new();
    }
}

node! {
    /// A sign or a picture pinned to every message.
    pub struct Decor {
        id: String = words(40), String::new();
        on: bool = flag(), true;
        text: String = words(40), String::new();
        /// Instead of the text: a picture by its address in the plugin (`/img/…`).
        image: String = words(300), String::new();
        /// How high the picture is; for the text its face says it.
        size: f32 = num(4.0, 600.0, 1.0, "px"), 32.0;
        face: Face = inner(), Face::default();
        /// Its middle stands at this place of the box…
        at: Place = pick(), Place::TopRight;
        /// …moved by this much.
        x: f32 = num(-1000.0, 1000.0, 1.0, "px"), 0.0;
        y: f32 = num(-1000.0, 1000.0, 1.0, "px"), 0.0;
        turn: f32 = num(-180.0, 180.0, 1.0, "°"), 0.0;
        alpha: f32 = num(0.0, 100.0, 1.0, "%"), 100.0;
        /// Behind the box instead of on it.
        behind: bool = flag(), false;
    }
}

choice! {
    pub enum Cell { Line = "line", Word = "word", Letter = "letter" }
}

node! {
    /// A piece of text with a place of its own.
    pub struct Label {
        face: Face = inner(), Face::default();
        /// A box around just this text.
        tag: Frame = inner(), Frame::off();
        /// A box behind every line, word or letter of it.
        cell: Frame = inner(), Frame::off();
        cell_by: Cell = pick(), Cell::Line;
        /// The lines of a longer text are about equally long: no word stands alone in the last
        /// one. Only where no wide box shows how much room there would have been.
        even: bool = flag(), true;
        x: f32 = num(-500.0, 500.0, 1.0, "px"), 0.0;
        y: f32 = num(-500.0, 500.0, 1.0, "px"), 0.0;
        turn: f32 = num(-180.0, 180.0, 1.0, "°"), 0.0;
        /// Written right before and right after it, for example a colon after the name.
        before: String = ends(12), String::new();
        after: String = ends(12), String::new();
    }
}

choice! {
    /// When the mark of the platform is shown.
    pub enum Marks {
        /// While channels of more than one platform are connected.
        Auto = "auto",
        Always = "always",
    }
}

choice! {
    pub enum MarkInk {
        /// As the platform or the channel made it.
        Own = "own",
        /// In the paint next to this setting.
        Paint = "paint",
        /// Only a round dot in that paint.
        Dot = "dot",
    }
}

node! {
    /// A platform mark, a badge or the sign of an event.
    pub struct Mark {
        /// Compared with the letters of the name.
        size: f32 = num(20.0, 400.0, 5.0, "%"), 100.0;
        ink: MarkInk = pick(), MarkInk::Own;
        paint: Paint = paint(), Paint::Plain(Ink::WHITE);
        /// A disc or a box around it.
        tag: Frame = inner(), Frame {
            paint: Paint::Plain(Ink::Platform), alpha: 100.0, radius: 200.0, pad_x: 4.0, pad_y: 4.0, ..Frame::off()
        };
        x: f32 = num(-500.0, 500.0, 1.0, "px"), 0.0;
        y: f32 = num(-500.0, 500.0, 1.0, "px"), 0.0;
        turn: f32 = num(-180.0, 180.0, 1.0, "°"), 0.0;
    }
}

choice! {
    pub enum AvatarShape { Circle = "circle", Round = "round", Square = "square", Hexagon = "hexagon" }
}

node! {
    pub struct Avatar {
        size: f32 = num(8.0, 400.0, 1.0, "px"), 36.0;
        shape: AvatarShape = pick(), AvatarShape::Circle;
        border: f32 = num(0.0, 20.0, 0.5, "px"), 0.0;
        border_paint: Paint = paint(), Paint::Plain(Ink::User);
        /// Everybody gets one of these pictures, always the same one, instead of their own. Addresses as for
        /// the picture of a decor.
        pictures: Vec<String> = word_list(12, 300), Vec::new();
        /// At the bottom, and next to the last of several messages in a row instead of the first.
        low: bool = flag(), false;
        /// At the side: next to the box around the message instead of in it.
        out: bool = flag(), false;
        /// At the side: as high as the message.
        tall: bool = flag(), false;
        /// At the side: how far from the text, or from the box.
        gap: f32 = num(0.0, 200.0, 1.0, "px"), 12.0;
        x: f32 = num(-500.0, 500.0, 1.0, "px"), 0.0;
        y: f32 = num(-500.0, 500.0, 1.0, "px"), 0.0;
        turn: f32 = num(-180.0, 180.0, 1.0, "°"), 0.0;
    }
}

node! {
    pub struct Emotes {
        /// Compared with the letters. Ordinary emoji are a little smaller, stickers twice as big.
        size: f32 = num(50.0, 800.0, 5.0, "%"), 155.0;
        /// The same for a message of up to three emotes and nothing else.
        alone: f32 = num(50.0, 1200.0, 5.0, "%"), 250.0;
        moving: bool = flag(), true;
        y: f32 = num(-200.0, 200.0, 1.0, "px"), 0.0;
    }
}

// ------------------------------------------------------------------------------- motion

choice! {
    /// What moves on its own.
    pub enum Unit { Card = "card", Word = "word", Letter = "letter" }
}

choice! {
    /// Which words and letters move on their own.
    pub enum What { All = "all", Name = "name", Text = "text" }
}

choice! {
    /// Who goes first when words or letters move one after another.
    pub enum Order { First = "first", Last = "last", Middle = "middle", Edges = "edges", Random = "random" }
}

choice! {
    pub enum Ease {
        Linear = "linear",
        Smooth = "smooth",
        Soft = "soft",
        Fast = "fast",
        /// A little too far, then back.
        Back = "back",
        Elastic = "elastic",
        Bounce = "bounce",
        /// In a few visible jumps, like an old game.
        Steps = "steps",
    }
}

node! {
    /// One way of coming or going: where it starts from (arriving) or ends up (leaving), compared
    /// with the place it has in the chat.
    pub struct Move {
        unit: Unit = pick(), Unit::Card;
        what: What = pick(), What::All;
        ms: f32 = num(0.0, 5000.0, 10.0, "ms"), 260.0;
        /// The delay from one word or letter to the next.
        each: f32 = num(0.0, 1000.0, 1.0, "ms"), 0.0;
        order: Order = pick(), Order::First;
        ease: Ease = pick(), Ease::Smooth;
        x: Var = var(-4000.0, 4000.0, 1.0, "px"), Var::Is(0.0);
        y: Var = var(-4000.0, 4000.0, 1.0, "px"), Var::Is(0.0);
        scale: Var = var(0.0, 1000.0, 1.0, "%"), Var::Is(100.0);
        turn: Var = var(-1080.0, 1080.0, 1.0, "°"), Var::Is(0.0);
        /// Around the horizontal and the vertical axis.
        flip_x: Var = var(-360.0, 360.0, 1.0, "°"), Var::Is(0.0);
        flip_y: Var = var(-360.0, 360.0, 1.0, "°"), Var::Is(0.0);
        skew: Var = var(-80.0, 80.0, 1.0, "°"), Var::Is(0.0);
        alpha: Var = var(0.0, 100.0, 1.0, "%"), Var::Is(0.0);
        /// How much it wobbles like jelly when it arrives, and for a moment after that.
        jelly: f32 = num(0.0, 200.0, 1.0, "%"), 0.0;
    }
}

choice! {
    /// What a message does while it stands.
    pub enum IdleKind {
        Wave = "wave",
        Shake = "shake",
        Pulse = "pulse",
        Swing = "swing",
        Float = "float",
        Jelly = "jelly",
        Flicker = "flicker",
        Spin = "spin",
        Glitch = "glitch",
        /// By the formulas below.
        Own = "own",
    }
}

node! {
    pub struct Idle {
        kind: IdleKind = pick(), IdleKind::Wave;
        unit: Unit = pick(), Unit::Letter;
        what: What = pick(), What::All;
        power: f32 = num(0.0, 300.0, 1.0, "%"), 40.0;
        speed: f32 = num(0.0, 1000.0, 5.0, "%"), 100.0;
        /// How far each letter is behind the one before it.
        phase: f32 = num(0.0, 100.0, 1.0, "%"), 10.0;
        /// Seconds it lasts after the message arrived; 0: all the time.
        secs: f32 = num(0.0, 600.0, 1.0, "s"), 0.0;
        x: Var = var(-4000.0, 4000.0, 1.0, "px"), Var::Is(0.0);
        y: Var = var(-4000.0, 4000.0, 1.0, "px"), Var::Is(0.0);
        scale: Var = var(0.0, 1000.0, 1.0, "%"), Var::Is(100.0);
        turn: Var = var(-36000.0, 36000.0, 1.0, "°"), Var::Is(0.0);
        alpha: Var = var(0.0, 100.0, 1.0, "%"), Var::Is(100.0);
    }
}

node! {
    pub struct Motion {
        arrive: Move = inner(), Move { y: Var::Is(18.0), ..Move::default() };
        leave: Move = inner(), Move { ms: 220.0, ..Move::default() };
        idle: Vec<Idle> = many(4), Vec::new();
        /// How the others make room for a new message.
        shift: f32 = num(0.0, 3000.0, 10.0, "ms"), 220.0;
        shift_ease: Ease = pick(), Ease::Smooth;
    }
}

// ------------------------------------------------------------------------------- special messages

choice! {
    pub enum EventClass {
        /// Super Chats, Super Stickers, bits, Kicks.
        Paid = "paid",
        /// Subscriptions, memberships and their anniversaries.
        Subs = "subs",
        Gifts = "gifts",
        Raids = "raids",
        /// Channel points and other rewards.
        Rewards = "rewards",
        /// Announcements and everything else.
        Notices = "notices",
    }
}

choice! {
    pub enum Role {
        Streamer = "streamer",
        Moderator = "moderator",
        Vip = "vip",
        Subscriber = "subscriber",
        Artist = "artist",
        Bot = "bot",
        /// Nobody of the above.
        Viewer = "viewer",
    }
}

choice! {
    pub enum Origin { Youtube = "youtube", Twitch = "twitch", Kick = "kick" }
}

node! {
    /// Which messages a rule is for: every condition that is set must hold; within one condition
    /// any of its values is enough. A rule without conditions is for every message.
    pub struct When {
        events: Vec<EventClass> = several(), Vec::new();
        roles: Vec<Role> = several(), Vec::new();
        platforms: Vec<Origin> = several(), Vec::new();
        /// Whole words, in any case.
        words: Vec<String> = word_list(40, 60), Vec::new();
        people: Vec<String> = word_list(40, 60), Vec::new();
        /// Only messages that mention the streamer.
        mention: bool = flag(), false;
        /// Only messages of nothing but emotes.
        emotes: bool = flag(), false;
        /// Only messages with at least this many letters, and with at most this many; 0: any.
        letters: f32 = num(0.0, 500.0, 1.0, ""), 0.0;
        letters_max: f32 = num(0.0, 500.0, 1.0, ""), 0.0;
        /// Only ordinary messages: no donations and the like, no mentions.
        plain: bool = flag(), false;
        /// Only messages mostly in capitals.
        loud: bool = flag(), false;
    }
}

choice! {
    /// What bursts out of a message when it arrives.
    pub enum BurstKind {
        None = "none",
        Confetti = "confetti",
        Hearts = "hearts",
        Stars = "stars",
        Sparks = "sparks",
        Coins = "coins",
        Bubbles = "bubbles",
        Rings = "rings",
        /// The message's own emotes.
        Emotes = "emotes",
    }
}

node! {
    pub struct Burst {
        kind: BurstKind = pick(), BurstKind::None;
        count: f32 = num(1.0, 300.0, 1.0, ""), 40.0;
        size: f32 = num(2.0, 200.0, 1.0, "px"), 12.0;
        power: f32 = num(0.0, 300.0, 5.0, "%"), 100.0;
        secs: f32 = num(0.2, 10.0, 0.1, "s"), 1.6;
        /// Behind the message it comes from: that can still be read.
        behind: bool = flag(), true;
        paint: Paint = paint(), Paint::Any {
            of: ["#ff5c7a", "#ffd23f", "#4adb8b", "#5b8cff", "#c792ea"].iter().filter_map(|c| Ink::parse(c)).collect(),
            by: By::Letter,
        };
    }
}

node! {
    pub struct Rule {
        id: String = words(40), String::new();
        name: String = words(40), String::new();
        on: bool = flag(), true;
        when: When = inner(), When::default();
        card: Value = changes::<Card>(), Value::Object(Default::default());
        motion: Value = changes::<Motion>(), Value::Object(Default::default());
        burst: Burst = inner(), Burst::default();
    }
}

impl Rule {
    /// A condition that names only things nobody knows holds for nobody, not for everybody.
    fn sensible(written: &Value, mut read: Rule) -> Rule {
        let lost = |name: &str, nothing: bool| {
            nothing && written["when"][name].as_array().is_some_and(|list| !list.is_empty())
        };
        let w = &read.when;
        if lost("events", w.events.is_empty())
            || lost("roles", w.roles.is_empty())
            || lost("platforms", w.platforms.is_empty())
            || lost("words", w.words.is_empty())
            || lost("people", w.people.is_empty())
        {
            read.on = false;
        }
        read
    }

    /// What a new design begins with: donations, subscriptions and mentions can be told apart.
    fn usual() -> Vec<Rule> {
        let wash = |alpha: i32| json!({ "frame": { "washAlpha": alpha } });
        let rule =
            |id: &str, when: When, alpha: i32| Rule { id: id.into(), when, card: wash(alpha), ..Rule::default() };
        vec![
            rule("events", When { events: EventClass::ALL.to_vec(), ..When::default() }, 32),
            rule("mentions", When { mention: true, ..When::default() }, 24),
        ]
    }
}

// ------------------------------------------------------------------------------- the big ones

choice! {
    /// Whether something next to the chat has room of its own.
    pub enum Room {
        /// The chat moves aside while it is there.
        Push = "push",
        /// A strip the chat never uses.
        Reserve = "reserve",
        /// On top of the chat.
        Over = "over",
    }
}

choice! {
    pub enum Place {
        TopLeft = "topLeft", Top = "top", TopRight = "topRight",
        Left = "left", Center = "center", Right = "right",
        BottomLeft = "bottomLeft", Bottom = "bottom", BottomRight = "bottomRight",
    }
}

node! {
    /// The message the streamer shows on screen.
    pub struct Spot {
        on: bool = flag(), true;
        at: Place = pick(), Place::Top;
        room: Room = pick(), Room::Push;
        /// [`Room::Reserve`]: how much of the source is kept free.
        space: f32 = num(5.0, 80.0, 1.0, "%"), 25.0;
        size: f32 = num(50.0, 500.0, 5.0, "%"), 140.0;
        card: Value = changes::<Card>(), Value::Object(Default::default());
        motion: Value = changes::<Motion>(), Value::Object(Default::default());
        burst: Burst = inner(), Burst::default();
    }
}

node! {
    /// The "×N" card of something many people write.
    pub struct Combo {
        at: Place = pick(), Place::Bottom;
        room: Room = pick(), Room::Push;
        space: f32 = num(5.0, 80.0, 1.0, "%"), 15.0;
        size: f32 = num(50.0, 500.0, 5.0, "%"), 140.0;
        secs: f32 = num(1.0, 60.0, 1.0, "s"), 6.0;
        /// The colour of the counter gets hotter as the combo grows, beginning with `count.paint`; off: it stays that.
        tiers: bool = flag(), true;
        /// A line that shows how much time is left.
        bar: bool = flag(), true;
        /// How much larger the number gets for a moment with every repeat.
        jump: f32 = num(0.0, 150.0, 5.0, "%"), 40.0;
        count: Face = inner(), Face { size: 26.0, weight: 800.0, italic: true, paint: Paint::hex("#ffd23f"), ..Face::default() };
        card: Value = changes::<Card>(), Value::Object(Default::default());
        motion: Value = changes::<Motion>(), Value::Object(Default::default());
        burst: Burst = inner(), Burst::default();
    }
}

// ------------------------------------------------------------------------------- around the chat

node! {
    pub struct Scene {
        /// Behind the whole chat: as long as the chat is right now ([`Fit::Hug`]) or as large as
        /// the source.
        panel: Frame = inner(), Frame { on: false, fit: Fit::Hug, radius: 14.0, ..Frame::default() };
        /// It stays while nobody writes.
        keep: bool = flag(), false;
        /// Messages fade out towards these edges.
        fade_top: f32 = num(0.0, 60.0, 1.0, "%"), 0.0;
        fade_bottom: f32 = num(0.0, 60.0, 1.0, "%"), 0.0;
        fade_left: f32 = num(0.0, 60.0, 1.0, "%"), 0.0;
        fade_right: f32 = num(0.0, 60.0, 1.0, "%"), 0.0;
        lens: Lens = inner(), Lens::default();
        air: Air = inner(), Air::default();
        emotes: EmoteShow = inner(), EmoteShow::default();
        layers: Vec<Layer> = many(16), Vec::new();
    }
}

node! {
    /// What happens to the finished picture of the chat.
    pub struct Lens {
        tilt_x: f32 = num(-80.0, 80.0, 1.0, "°"), 0.0;
        tilt_y: f32 = num(-80.0, 80.0, 1.0, "°"), 0.0;
        turn: f32 = num(-180.0, 180.0, 1.0, "°"), 0.0;
        /// Around a tube, as on an old screen.
        curve: f32 = num(-100.0, 100.0, 1.0, "%"), 0.0;
        wave: f32 = num(0.0, 100.0, 1.0, "%"), 0.0;
        wave_speed: f32 = num(0.0, 500.0, 5.0, "%"), 100.0;
        lines: f32 = num(0.0, 100.0, 1.0, "%"), 0.0;
        pixels: f32 = num(0.0, 40.0, 0.1, "px"), 0.0;
        split: f32 = num(0.0, 40.0, 0.1, "px"), 0.0;
        noise: f32 = num(0.0, 100.0, 1.0, "%"), 0.0;
        glitch: f32 = num(0.0, 100.0, 1.0, "%"), 0.0;
        /// How many of the strips are torn off at a time.
        glitch_share: f32 = num(1.0, 100.0, 1.0, "%"), 15.0;
        /// How fast they are torn off and come back; slow ones glide.
        glitch_speed: f32 = num(5.0, 300.0, 5.0, "%"), 100.0;
        /// How long the picture is still between two fits; 0: it never is.
        glitch_pause: f32 = num(0.0, 60.0, 0.5, "s"), 0.0;
        /// How long a fit takes.
        glitch_time: f32 = num(0.1, 10.0, 0.1, "s"), 0.5;
        glow: f32 = num(0.0, 200.0, 5.0, "%"), 0.0;
        hue: f32 = num(-180.0, 180.0, 1.0, "°"), 0.0;
        gray: f32 = num(0.0, 100.0, 1.0, "%"), 0.0;
        alpha: f32 = num(0.0, 100.0, 1.0, "%"), 100.0;
    }
}

choice! {
    /// What drifts through the picture all the time.
    pub enum AirKind {
        None = "none",
        Snow = "snow",
        Rain = "rain",
        Petals = "petals",
        Leaves = "leaves",
        Confetti = "confetti",
        Bubbles = "bubbles",
        Hearts = "hearts",
        /// Glowing, on their way up.
        Embers = "embers",
        /// Small lights that wander about.
        Fireflies = "fireflies",
        /// They twinkle where they are.
        Stars = "stars",
        /// They fly across.
        Bats = "bats",
    }
}

node! {
    pub struct Air {
        kind: AirKind = pick(), AirKind::None;
        /// How many pieces there are at the same time.
        count: f32 = num(1.0, 300.0, 1.0, ""), 40.0;
        size: f32 = num(1.0, 120.0, 1.0, "px"), 14.0;
        speed: f32 = num(0.0, 400.0, 5.0, "%"), 100.0;
        /// To the right; below zero to the left.
        wind: f32 = num(-100.0, 100.0, 5.0, "%"), 15.0;
        paint: Paint = paint(), Paint::Plain(Ink::Text);
        alpha: f32 = num(0.0, 100.0, 1.0, "%"), 100.0;
        /// In front of the messages instead of behind them.
        above: bool = flag(), false;
        /// Only while there are messages.
        with_chat: bool = flag(), false;
    }
}

choice! {
    /// What emotes from the chat do on their own, apart from the messages.
    pub enum ShowKind {
        None = "none",
        Rain = "rain",
        Rise = "rise",
        /// Bounce off the edges.
        Bounce = "bounce",
        /// Pop up at random places.
        Pop = "pop",
        /// Fly across.
        Fly = "fly",
        /// Fall down and pile up.
        Pile = "pile",
    }
}

node! {
    pub struct EmoteShow {
        kind: ShowKind = pick(), ShowKind::None;
        size: f32 = num(8.0, 400.0, 1.0, "px"), 64.0;
        secs: f32 = num(0.5, 60.0, 0.5, "s"), 6.0;
        max: f32 = num(1.0, 300.0, 1.0, ""), 60.0;
        alpha: f32 = num(0.0, 100.0, 1.0, "%"), 100.0;
        turn: bool = flag(), true;
        /// Only the emotes, no messages.
        alone: bool = flag(), false;
    }
}

choice! {
    pub enum LayerKind { Text = "text", Image = "image", Frame = "frame" }
}

node! {
    /// Something of the streamer's own next to, behind or in front of the chat.
    pub struct Layer {
        id: String = words(40), String::new();
        kind: LayerKind = pick(), LayerKind::Text;
        on: bool = flag(), true;
        text: String = words(200), String::new();
        image: String = words(300), String::new();
        face: Face = inner(), Face { size: 28.0, weight: 700.0, ..Face::default() };
        frame: Frame = inner(), Frame::off();
        /// The centre, in percent of the source.
        x: f32 = num(-50.0, 150.0, 0.5, "%"), 50.0;
        y: f32 = num(-50.0, 150.0, 0.5, "%"), 10.0;
        /// The width in percent of the source; 0: as wide as the content.
        w: f32 = num(0.0, 200.0, 0.5, "%"), 0.0;
        h: f32 = num(0.0, 200.0, 0.5, "%"), 0.0;
        turn: f32 = num(-180.0, 180.0, 1.0, "°"), 0.0;
        alpha: f32 = num(0.0, 100.0, 1.0, "%"), 100.0;
        above: bool = flag(), false;
        /// Only to be seen while there are messages.
        with_chat: bool = flag(), false;
        idle: Vec<Idle> = many(2), Vec::new();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_document_is_the_default_design_and_writes_nothing_back() {
        let d = Design::read(&json!({}));
        assert_eq!(d, Design::default());
        assert_eq!(d.write(), json!({}));
        assert_eq!(Design::read(&d.write_full()), d);
    }

    #[test]
    fn a_file_holds_only_what_differs() {
        let mut d = Design::default();
        d.card.name.face.size = 30.0;
        d.flow.kind = FlowKind::Lanes;
        d.motion.arrive.x = Var::formula("-W").unwrap();
        assert_eq!(
            d.write(),
            json!({ "flow": { "kind": "lanes" }, "card": { "name": { "face": { "size": 30 } } },
                    "motion": { "arrive": { "x": "-W" } } })
        );
        assert_eq!(Design::read(&d.write()), d);
    }

    #[test]
    fn what_falls_comes_from_above_unless_the_design_says_otherwise() {
        let side = |flow: Value| Design::read(&json!({ "flow": flow })).flow.from;
        assert_eq!(side(json!({ "kind": "fall" })), Side::Top);
        assert_eq!(side(json!({ "kind": "fall", "from": "nowhere" })), Side::Top);
        assert_eq!(side(json!({ "kind": "column" })), Side::Bottom);
        for kind in ["fall", "column", "lanes"] {
            for from in ["bottom", "top", "left", "right"] {
                let d = Design::read(&json!({ "flow": { "kind": kind, "from": from } }));
                assert_eq!(d.flow.from.name(), from);
                assert_eq!(Design::read(&d.write()), d, "{kind} {from}: {}", d.write());
                assert_eq!(Design::read(&d.write_full()), d);
            }
        }
        let fountain = json!({ "flow": { "kind": "fall", "from": "bottom" } });
        assert_eq!((Design::read(&fountain).write(), Design::clean(&fountain)), (fountain.clone(), fountain));
    }

    #[test]
    fn defaults_of_a_nested_part_are_its_own() {
        // A name is bold and takes the writer's colour; naming one setting must not reset the others.
        let d = Design::read(&json!({ "card": { "name": { "face": { "size": 40 } } } }));
        assert_eq!(d.card.name.face.weight, 700.0);
        assert_eq!(d.card.name.face.paint, Paint::Plain(Ink::User));
        assert_eq!(d.card.text.face.paint, Paint::Plain(Ink::Text));
    }

    #[test]
    fn nonsense_never_breaks_a_design() {
        let d = Design::read(&json!({
            "flow": { "kind": "sideways", "gap": 9999, "max": -3, "speed": "fast" },
            "card": [1, 2], "motion": { "idle": [{ "kind": "wave" }, 5, null] },
            "special": "x", "unknown": { "a": 1 }, "scene": { "layers": [{ "text": "a\u{7}b" }] }
        }));
        assert_eq!(d.flow.kind, FlowKind::Column);
        assert_eq!((d.flow.gap, d.flow.max, d.flow.speed), (200.0, 1.0, 120.0));
        assert_eq!(d.card, Card::default());
        assert_eq!(d.motion.idle.len(), 1);
        assert_eq!(d.scene.layers[0].text, "ab");
        for v in [json!(null), json!(7), json!("x"), json!([])] {
            assert_eq!(Design::read(&v), Design::default());
        }
    }

    #[test]
    fn a_rule_for_nobody_known_is_not_for_everybody() {
        let on = |when: Value| Design::read(&json!({ "special": [{ "when": when }] })).special[0].on;
        assert!(on(json!({ "roles": ["moderator", "mod"] })));
        assert!(on(json!({ "roles": [] })));
        assert!(!on(json!({ "roles": ["mod"] })));
        assert!(!on(json!({ "events": ["donations"], "roles": ["vip"] })));
        assert!(!on(json!({ "people": ["", 5] })));
    }

    #[test]
    fn a_rule_keeps_only_the_changes_it_makes() {
        let d = Design::read(&json!({ "special": [{
            "id": "mods", "when": { "roles": ["moderator", "nobody", "moderator"] },
            "card": { "frame": { "paint": "#00ff00", "junk": 1 }, "plan": "nonsense" }
        }] }));
        let rule = &d.special[0];
        assert_eq!(rule.when.roles, vec![Role::Moderator]);
        assert_eq!(rule.card, json!({ "frame": { "paint": "#00ff00" } }));
        let card = patched(&d.card, &rule.card);
        assert_eq!(card.frame.paint, Paint::hex("#00ff00"));
        assert_eq!(card.name, d.card.name);
    }

    #[test]
    fn paints_read_and_write_in_all_their_forms() {
        for (given, want) in [
            (json!("#abc"), json!("#aabbcc")),
            (json!("#11223344"), json!("#11223344")),
            (json!("user"), json!("user")),
            (
                json!({ "fade": ["#ff0000", "platform"], "angle": 45 }),
                json!({ "fade": ["#ff0000", "platform"], "angle": 45, "run": 0, "over": "all" }),
            ),
            (
                json!({ "any": ["#ff0000", "bad", "#00ff00"], "by": "person" }),
                json!({ "any": ["#ff0000", "#00ff00"], "by": "person" }),
            ),
            (json!({ "fade": ["#ff0000"] }), json!("#ff0000")),
            (json!("accent-15"), json!("accent-15")),
            (json!(" user+20/40 "), json!("user+20/40")),
            (json!("onEvent/5"), json!("onEvent/5")),
            (json!("user+0/100"), json!("user")),
            (json!("soft~60"), json!("soft~60")),
            (json!("accent~200-5/40"), json!("accent~200-5/40")),
            (json!("user~0+10"), json!("user+10")),
        ] {
            assert_eq!(Paint::from_json(&given).map(|p| p.to_json()), Some(want));
        }
        for bad in [json!("#12"), json!("#zzzzzz"), json!("red"), json!({ "fade": [] }), json!(5), json!("#ééé")] {
            assert_eq!(Paint::from_json(&bad), None, "{bad}");
        }
        for bad in ["user+", "user+101", "user*2", "user/", "red-10", "user+-5", "user/1000", "+5", "", "user é", "é"]
        {
            assert_eq!(Ink::parse(bad), None, "{bad}");
        }
        for bad in ["user~", "user~360", "user+20~60", "user~60~60", "user~60é", "user/40+20", "user~-20"] {
            assert_eq!(Ink::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn tones_of_the_designs_own_colours_are_known_at_once() {
        let d = Design::read(&json!({
            "colors": { "accent": "#ff8000", "base": "#101010" },
            "card": { "frame": { "paint": "accent-50" }, "head": { "paint": "base/40" },
                      "name": { "face": { "paint": "user+20" } } }
        }));
        let c = d.colored().card;
        let Paint::Plain(Ink::Rgba([r, g, b, 255])) = c.frame.paint else { panic!("{:?}", c.frame.paint) };
        assert!(r < 180 && g < r && b < g, "{r} {g} {b}");
        assert_eq!(c.head.paint, Paint::hex("#10101066"));
        assert_eq!(c.name.face.paint.clone().to_json(), "user+20", "whose colour that is comes with the message");
    }

    #[test]
    fn a_paint_takes_the_place_of_another_one_as_a_whole() {
        let fade = json!({ "frame": { "paint": { "fade": ["#ff0000", "#00ff00"], "angle": 90 } } });
        let card = patched(&Card::default(), &fade);
        let palette = json!({ "frame": { "paint": { "any": ["#0000ff"] } } });
        assert!(matches!(patched(&card, &palette).frame.paint, Paint::Any { .. }));
        let other = patched(&card, &json!({ "frame": { "paint": { "fade": ["#fff", "#000"] } } }));
        assert!(matches!(other.frame.paint, Paint::Fade { angle: 0.0, .. }));
        // Only one of its settings: the colours stay.
        let turned = patched(&card, &json!({ "frame": { "paint": { "angle": 45 } } }));
        assert!(matches!(&turned.frame.paint, Paint::Fade { angle: 45.0, stops, .. } if stops.len() == 2));
    }

    #[test]
    fn words_may_be_one_text_with_commas() {
        let d = Design::read(&json!({ "special": [{ "when": { "words": "gg, well played ,, wp" } }] }));
        assert_eq!(d.special[0].when.words, ["gg", "well played", "wp"]);
    }

    #[test]
    fn a_few_colours_change_a_whole_design() {
        let d = Design::read(&json!({
            "colors": { "accent": "#ffd23f", "base": "#0e0e10", "text": "user" },
            "card": { "frame": { "border": 1, "wash": { "fade": ["accent", "second"] } },
                      "decor": [{ "face": { "paint": "onAccent" } }] },
            "scene": { "layers": [{ "face": { "paint": { "any": ["onSecond", "soft"] } } }] }
        }));
        // A palette holds colours, not names.
        assert_eq!(d.colors.text, [255; 4]);
        let c = d.colored();
        assert_eq!(c.card.frame.paint, Paint::hex("#0e0e10"));
        assert_eq!((&c.card.frame.border_paint, &c.card.text.face.paint), (&Paint::hex("#fff"), &Paint::hex("#fff")));
        assert_eq!(
            c.card.frame.wash.clone().inks(),
            [Ink::Rgba([0xFF, 0xD2, 0x3F, 255]), Ink::Rgba([0x91, 0x46, 0xFF, 255])]
        );
        // Dark on yellow, white on purple; what depends on the message stays.
        assert_eq!(c.card.decor[0].face.paint, Paint::hex("#141005"));
        assert_eq!(c.scene.layers[0].face.paint.clone().inks(), [Ink::WHITE, Ink::Soft]);
        assert_eq!(c.card.name.face.paint, Paint::Plain(Ink::User));
        // The names are kept in the file.
        assert_eq!(d.write()["card"]["decor"][0]["face"]["paint"], "onAccent");
    }

    #[test]
    fn the_description_for_the_editor_names_every_field() {
        let schema = Design::schema();
        assert_eq!(schema["flow"]["node"]["kind"]["options"][0], "column");
        assert_eq!(schema["card"]["node"]["name"]["node"]["face"]["node"]["size"]["max"], 300);
        assert_eq!(schema["card"]["node"]["name"]["default"]["face"]["weight"], 700);
        assert_eq!(schema["motion"]["node"]["arrive"]["node"]["x"]["kind"], "var");
    }
}
