//! Colours of a design: fixed, taken from the message, or running from one to another.

use serde_json::{Value, json};

use super::node::{Choice, Kind, choice, number};

/// One colour: chosen by the person, or whatever the message brings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ink {
    Rgba([u8; 4]),
    /// The colour of the writer's name.
    User,
    /// The same, toned down: every name equally bright and none of them glaring.
    Soft,
    /// Very light and very dark in the writer's colour: for whatever dark or white letters stand on.
    Pale,
    Deep,
    /// YouTube red, Twitch purple, Kick green.
    Platform,
    /// The colour of the event (a Super Chat's tier, a subscription…) or of a mention, else the
    /// platform's.
    Event,
    /// What can be read on something in one of these colours: white or nearly black.
    OnUser,
    OnPlatform,
    OnEvent,
    /// One of the design's own colours ([`super::Colors`]), or what can be read on it.
    Accent,
    OnAccent,
    Second,
    OnSecond,
    Base,
    Text,
    /// One of these a little lighter, darker or thinner.
    Toned(Tone),
}

/// `accent-15`: by 15 % of the way darker; `user+20`: lighter; `user/40`: 40 % of it; `user~60`: so
/// many degrees further on the wheel of colours; all together: `user~60+20/40`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Tone {
    /// Which of [`NAMED`].
    of: u8,
    /// 0 to 359.
    turn: u16,
    /// -100 is black, 100 is white.
    light: i8,
    /// In percent.
    seen: u8,
}

impl Tone {
    fn parse(s: &str) -> Option<Ink> {
        let end = s.find(|c: char| !c.is_ascii_alphabetic())?;
        let of = NAMED.iter().position(|(_, name)| *name == &s[..end])?;
        let (mut turn, mut light, mut seen) = (0u16, 0i8, 100u8);
        // A sign and a number, each at most once and in this order.
        let (mut rest, mut last) = (&s[end..], 0);
        while let Some((sign, after)) = rest.split_at_checked(1) {
            let long = after.bytes().take_while(u8::is_ascii_digit).count();
            let value = after.get(..long).filter(|_| (1..=3).contains(&long))?.parse::<u16>().ok()?;
            let (place, most) = match sign {
                "~" => (1, 359),
                "+" | "-" => (2, 100),
                "/" => (3, 100),
                _ => return None,
            };
            if place <= last || value > most {
                return None;
            }
            match sign {
                "~" => turn = value,
                "+" => light = value as i8,
                "-" => light = -(value as i8),
                _ => seen = value as u8,
            }
            (rest, last) = (&after[long..], place);
        }
        if !rest.is_empty() {
            return None;
        }
        let plain = turn == 0 && light == 0 && seen == 100;
        Some(if plain { NAMED[of].0 } else { Ink::Toned(Tone { of: of as u8, turn, light, seen }) })
    }

    fn text(self) -> String {
        let mut out = NAMED[usize::from(self.of)].1.to_string();
        if self.turn != 0 {
            out += &format!("~{}", self.turn);
        }
        if self.light != 0 {
            out += &format!("{:+}", self.light);
        }
        if self.seen != 100 {
            out += &format!("/{}", self.seen);
        }
        out
    }

    /// The colour it is a tone of.
    pub fn ink(self) -> Ink {
        NAMED[usize::from(self.of)].0
    }

    pub fn on(self, [r, g, b, a]: [u8; 4]) -> [u8; 4] {
        let turned = crate::chat::color::turned([r, g, b], self.turn);
        let [r, g, b] = crate::chat::color::toned(turned, self.light);
        [r, g, b, (f32::from(a) * f32::from(self.seen) / 100.0).round() as u8]
    }
}

/// All that have a name instead of numbers.
const NAMED: [(Ink, &str); 15] = [
    (Ink::User, "user"),
    (Ink::Soft, "soft"),
    (Ink::Pale, "pale"),
    (Ink::Deep, "deep"),
    (Ink::Platform, "platform"),
    (Ink::Event, "event"),
    (Ink::OnUser, "onUser"),
    (Ink::OnPlatform, "onPlatform"),
    (Ink::OnEvent, "onEvent"),
    (Ink::Accent, "accent"),
    (Ink::OnAccent, "onAccent"),
    (Ink::Second, "second"),
    (Ink::OnSecond, "onSecond"),
    (Ink::Base, "base"),
    (Ink::Text, "text"),
];

impl Ink {
    pub const WHITE: Ink = Ink::Rgba([255; 4]);
    pub const BLACK: Ink = Ink::Rgba([0, 0, 0, 255]);

    /// `#rgb`, `#rrggbb`, `#rrggbbaa`, one of the names above, or a [`Tone`] of one.
    pub fn parse(s: &str) -> Option<Ink> {
        let s = s.trim();
        if let Some((ink, _)) = NAMED.iter().find(|(_, name)| *name == s) {
            return Some(*ink);
        }
        let Some(hex) = s.strip_prefix('#') else { return Tone::parse(s) };
        if !hex.is_ascii() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
        let digit = |i: usize| u8::from_str_radix(&hex[i..=i], 16).ok().map(|v| v * 17);
        Some(Ink::Rgba(match hex.len() {
            3 => [digit(0)?, digit(1)?, digit(2)?, 255],
            6 => [byte(0)?, byte(2)?, byte(4)?, 255],
            8 => [byte(0)?, byte(2)?, byte(4)?, byte(6)?],
            _ => return None,
        }))
    }

    pub fn text(self) -> String {
        match self {
            Ink::Rgba([r, g, b, 255]) => format!("#{r:02x}{g:02x}{b:02x}"),
            Ink::Rgba([r, g, b, a]) => format!("#{r:02x}{g:02x}{b:02x}{a:02x}"),
            Ink::Toned(tone) => tone.text(),
            named => NAMED.iter().find(|(ink, _)| *ink == named).map_or("", |(_, name)| name).into(),
        }
    }
}

choice! {
    /// What one run of a gradient covers.
    pub enum Over {
        /// The whole box or the whole text.
        All = "all",
        Line = "line",
        Word = "word",
        Letter = "letter",
    }
}

choice! {
    /// What gets a colour of its own from a palette.
    pub enum By {
        Message = "message",
        Person = "person",
        Word = "word",
        Letter = "letter",
        /// The longest word of a line gets the second one, all others the first.
        Key = "key",
    }
}

/// What something is painted with.
#[derive(Clone, Debug, PartialEq)]
pub enum Paint {
    /// `"#ffcc00"`, `"user"`
    Plain(Ink),
    /// `{ "fade": ["#ff0080", "user"], "angle": 90, "run": 0.2, "over": "all" }`: `angle` in
    /// degrees (0: left to right, 90: top to bottom), `run` in full turns a second (0: still).
    Fade { stops: Vec<Ink>, angle: f32, run: f32, over: Over },
    /// `{ "any": ["#ffd54f", "#80d8ff"], "by": "message" }`: one of these for each.
    Any { of: Vec<Ink>, by: By },
}

const MAX_STOPS: usize = 8;
const MAX_PALETTE: usize = 24;

impl Paint {
    pub fn hex(s: &str) -> Paint {
        Paint::Plain(Ink::parse(s).unwrap_or(Ink::WHITE))
    }

    /// Whether the colour of the event is in it, a tone of it, or what can be read on it.
    pub fn of_event(&self) -> bool {
        let its = |i: Ink| matches!(i, Ink::Event | Ink::OnEvent);
        let is = |i: &Ink| its(*i) || matches!(i, Ink::Toned(t) if its(t.ink()));
        match self {
            Paint::Plain(i) => is(i),
            Paint::Fade { stops: of, .. } | Paint::Any { of, .. } => of.iter().any(is),
        }
    }

    /// The colour it has, or begins with.
    pub fn first(&self) -> Ink {
        match self {
            Paint::Plain(ink) => *ink,
            Paint::Fade { stops: of, .. } | Paint::Any { of, .. } => of.first().copied().unwrap_or(Ink::WHITE),
        }
    }

    /// From a colour on the left to nothing on the right.
    pub fn vanishing(ink: Ink) -> Paint {
        Paint::Fade { stops: vec![ink, Ink::Rgba([0; 4])], angle: 0.0, run: 0.0, over: Over::All }
    }

    pub fn from_json(value: &Value) -> Option<Paint> {
        let inks = |v: &Value, max: usize| -> Option<Vec<Ink>> {
            let list: Vec<Ink> =
                v.as_array()?.iter().filter_map(Value::as_str).filter_map(Ink::parse).take(max).collect();
            (!list.is_empty()).then_some(list)
        };
        let float = |k: &str, min: f32, max: f32| {
            let v = value.get(k).and_then(Value::as_f64).unwrap_or(0.0) as f32;
            if v.is_finite() { v.clamp(min, max) } else { 0.0 }
        };
        let name = |k: &str| value.get(k).and_then(Value::as_str).unwrap_or("");
        if let Some(s) = value.as_str() {
            return Ink::parse(s).map(Paint::Plain);
        }
        if let Some(stops) = value.get("fade").and_then(|v| inks(v, MAX_STOPS)) {
            if stops.len() == 1 {
                return Some(Paint::Plain(stops[0]));
            }
            return Some(Paint::Fade {
                stops,
                angle: float("angle", -360.0, 360.0),
                run: float("run", -5.0, 5.0),
                over: Over::parse(name("over")).unwrap_or(Over::All),
            });
        }
        let of = value.get("any").and_then(|v| inks(v, MAX_PALETTE))?;
        Some(Paint::Any { of, by: By::parse(name("by")).unwrap_or(By::Message) })
    }

    pub fn to_json(&self) -> Value {
        let texts = |inks: &[Ink]| json!(inks.iter().map(|i| i.text()).collect::<Vec<_>>());
        match self {
            Paint::Plain(ink) => json!(ink.text()),
            Paint::Fade { stops, angle, run, over } => {
                json!({ "fade": texts(stops), "angle": number(*angle), "run": number(*run), "over": over.name() })
            }
            Paint::Any { of, by } => json!({ "any": texts(of), "by": by.name() }),
        }
    }

    /// Every colour in it.
    pub fn inks(&mut self) -> &mut [Ink] {
        match self {
            Paint::Plain(ink) => std::slice::from_mut(ink),
            Paint::Fade { stops: all, .. } | Paint::Any { of: all, .. } => all,
        }
    }

    /// Whether it changes by itself, so that a picture that stands still must still be redrawn.
    pub fn runs(&self) -> bool {
        matches!(self, Paint::Fade { run, .. } if *run != 0.0)
    }
}

/// The kind of a colour field.
pub struct Painted;

pub const fn paint() -> Painted {
    Painted
}

impl Kind<Paint> for Painted {
    fn read(&self, value: Option<&Value>, default: Paint) -> Paint {
        value.and_then(Paint::from_json).unwrap_or(default)
    }
    fn write(&self, value: &Paint) -> Value {
        value.to_json()
    }
    fn clean(&self, value: &Value) -> Option<Value> {
        Paint::from_json(value).map(|p| p.to_json())
    }
    fn schema(&self, default: &Paint) -> Value {
        json!({ "kind": "paint", "default": default.to_json() })
    }
    fn paints(&self, value: &mut Paint, each: &mut dyn FnMut(&mut Paint)) {
        each(value);
    }
}

/// The kind of a field that holds one fixed colour: red, green, blue, alpha.
pub struct Coloured;

pub const fn color() -> Coloured {
    Coloured
}

fn fixed(value: &Value) -> Option<[u8; 4]> {
    if let Ink::Rgba(c) = Ink::parse(value.as_str()?)? { Some(c) } else { None }
}

impl Kind<[u8; 4]> for Coloured {
    fn read(&self, value: Option<&Value>, default: [u8; 4]) -> [u8; 4] {
        value.and_then(fixed).unwrap_or(default)
    }
    fn write(&self, value: &[u8; 4]) -> Value {
        json!(Ink::Rgba(*value).text())
    }
    fn clean(&self, value: &Value) -> Option<Value> {
        fixed(value).map(|c| self.write(&c))
    }
    fn schema(&self, default: &[u8; 4]) -> Value {
        json!({ "kind": "color", "default": self.write(default) })
    }
}
