//! The styles that come with the plugin.
//!
//! Each of them is a file in the folder `designs`; a new one needs nothing but its file:
//!
//! ```json
//! {
//!   "id": "plates",
//!   "group": "cards",
//!   "order": 10,
//!   "name": { "en": "Cards", "ru": "Карточки", "uk": "Картки" },
//!   "about": { "en": "…", "ru": "…", "uk": "…" },
//!   "size": [420, 700],
//!   "design": { "card": { "frame": { "radius": 14 } } },
//!   "themes": [
//!     { "id": "rose", "name": { "en": "Rose", "ru": "Роза", "uk": "Троянда" },
//!       "colors": { "accent": "#ff8fab", "second": "#b388ff", "base": "#1b1216", "text": "#f6e9ee" },
//!       "changes": { "card": { "frame": { "alpha": 80 } } } }
//!   ]
//! }
//! ```
//!
//! * `id`: the name of the file; scenes refer to it, so it stays for ever. Small letters, digits
//!   and dashes.
//! * `group`: one of [`GROUPS`]. `order`: its place in there, small numbers first; if nothing is
//!   said, it comes last. `about` may be left out.
//! * `size`: of the source it looks best in; the editor offers it. It has to work in others, too:
//!   `stage/fits.rs` tries them.
//! * `design`: only what differs from the ordinary design ([`crate::design`]).
//! * `themes`: colours for it. What four colours cannot do is in `changes`, a part of a design that
//!   is laid over the one of the preset. If the design has no `colors`, the first theme is the one
//!   the preset is shown in when nobody has chosen any; otherwise that is the design as it stands.
//!
//! The tests at the end of this module read every file and say what is wrong with which setting.

use std::sync::LazyLock;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::design::{Colors, Node, merge, patched};

/// Names and texts of the files.
const FILES: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/designs.rs"));

/// The same words in every language of the plugin.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Texts {
    pub en: String,
    pub ru: String,
    pub uk: String,
}

impl Texts {
    /// `lang`: `ru`, `uk`; anything else is English.
    pub fn get(&self, lang: &str) -> &str {
        match lang {
            "ru" => &self.ru,
            "uk" => &self.uk,
            _ => &self.en,
        }
    }
}

/// A group of the gallery.
#[derive(Clone, Copy, Debug)]
pub struct Group {
    pub id: &'static str,
    en: &'static str,
    ru: &'static str,
    uk: &'static str,
}

impl Group {
    pub fn name(&self, lang: &str) -> &'static str {
        match lang {
            "ru" => self.ru,
            "uk" => self.uk,
            _ => self.en,
        }
    }
}

/// In the order of the gallery.
pub const GROUPS: [Group; 9] = [
    Group { id: "simple", en: "Simple", ru: "Простые", uk: "Прості" },
    Group { id: "cards", en: "Cards", ru: "Карточки", uk: "Картки" },
    Group { id: "bubbles", en: "Bubbles", ru: "Пузыри", uk: "Бульбашки" },
    Group { id: "glass", en: "Glass", ru: "Стекло", uk: "Скло" },
    Group { id: "show", en: "On air", ru: "Для эфира", uk: "Для ефіру" },
    Group {
        id: "season", en: "Seasons and weather", ru: "Сезоны и погода", uk: "Сезони й погода"
    },
    Group { id: "cute", en: "Cute", ru: "Милые", uk: "Милі" },
    Group { id: "fun", en: "Fun", ru: "С фантазией", uk: "З фантазією" },
    Group { id: FIRST, en: "Earlier", ru: "Прежние", uk: "Попередні" },
];

/// The group of the styles from before there were designs.
pub const FIRST: &str = "first";

/// A style that comes with the plugin.
#[derive(Clone, Debug)]
pub struct Preset {
    pub id: &'static str,
    /// One of [`GROUPS`].
    pub group: &'static str,
    order: u32,
    pub name: Texts,
    pub about: Option<Texts>,
    /// The size of the source it looks best in.
    pub size: [u32; 2],
    /// The four it is shown in without a theme, as in a design.
    pub colors: Value,
    /// What these are called, if they have a name.
    pub first: Option<Texts>,
    /// The others.
    pub themes: Vec<Theme>,
    /// The design is read again whenever it is needed: that is quick, and there will be many.
    text: &'static str,
}

/// Other colours for a preset.
#[derive(Clone, Debug)]
pub struct Theme {
    pub id: String,
    pub name: Texts,
    /// The four, as in a design.
    pub colors: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    id: String,
    group: String,
    #[serde(default = "last")]
    order: u32,
    name: Texts,
    #[serde(default)]
    about: Option<Texts>,
    size: [u32; 2],
    design: Value,
    #[serde(default)]
    themes: Vec<Colouring>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Colouring {
    id: String,
    name: Texts,
    colors: Value,
    #[serde(default)]
    changes: Value,
}

impl File {
    /// The theme it is shown in when nobody has chosen any.
    fn take_first(&mut self) -> Option<Colouring> {
        let own = self.design.get("colors").is_some() || self.themes.is_empty();
        (!own).then(|| self.themes.remove(0))
    }
}

fn last() -> u32 {
    u32::MAX
}

fn read(id: &'static str, text: &'static str) -> Result<Preset, String> {
    let mut file: File = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let first = file.take_first();
    if file.id != id {
        return Err(format!("its id is \"{}\", which is not the name of the file", file.id));
    }
    let group = GROUPS.iter().find(|g| g.id == file.group).ok_or(format!("there is no group \"{}\"", file.group))?;
    let colors = |of: &Value| patched(&Colors::default(), of).write_full();
    Ok(Preset {
        id,
        group: group.id,
        order: file.order,
        name: file.name,
        about: file.about,
        size: file.size,
        colors: colors(first.as_ref().map_or(&file.design["colors"], |theme| &theme.colors)),
        first: first.map(|theme| theme.name),
        themes: file.themes.into_iter().map(|t| Theme { id: t.id, name: t.name, colors: colors(&t.colors) }).collect(),
        text,
    })
}

/// All of them, in the order of the gallery.
pub fn all() -> &'static [Preset] {
    static ALL: LazyLock<Vec<Preset>> = LazyLock::new(|| {
        // Every file can be read: there is a test for that.
        let mut all: Vec<Preset> = FILES.iter().filter_map(|(id, text)| read(id, text).ok()).collect();
        let place = |p: &Preset| GROUPS.iter().position(|g| g.id == p.group);
        all.sort_by(|a, b| (place(a), a.order, a.id).cmp(&(place(b), b.order, b.id)));
        all
    });
    &ALL
}

/// A preset in one of its themes, or in its own colours.
#[derive(Clone, Copy, Debug)]
pub struct Found {
    pub preset: &'static Preset,
    pub theme: Option<&'static Theme>,
}

/// What `plates/rose` or `plates` means. A theme nobody knows is no reason to show something else:
/// the preset comes in its own colours then.
pub fn find(reference: &str) -> Option<Found> {
    let (id, theme) = reference.split_once('/').unwrap_or((reference, ""));
    let preset = all().iter().find(|p| p.id == id)?;
    Some(Found { preset, theme: preset.themes.iter().find(|t| t.id == theme) })
}

impl Found {
    /// The way to refer to it.
    pub fn reference(&self) -> String {
        self.theme.map_or_else(|| self.preset.id.to_string(), |theme| format!("{}/{}", self.preset.id, theme.id))
    }

    /// The four colours it is shown in.
    pub fn colors(&self) -> &'static Value {
        self.theme.map_or(&self.preset.colors, |theme| &theme.colors)
    }

    /// Only what differs from the ordinary design.
    pub fn design(&self) -> Value {
        let Ok(mut file) = serde_json::from_str::<File>(self.preset.text) else { return json!({}) };
        let first = file.take_first();
        let mut design = file.design;
        let chosen = self.theme.and_then(|theme| file.themes.into_iter().find(|t| t.id == theme.id));
        if let Some(theme) = chosen.or(first) {
            merge(&mut design, &json!({ "colors": theme.colors }));
            if theme.changes.is_object() {
                merge(&mut design, &theme.changes);
            }
        }
        design
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::fmt;
    use std::sync::Arc;

    use serde::Deserializer;
    use serde::de::{Error, MapAccess, SeqAccess, Visitor};

    use super::*;
    use crate::chat::{Event, Line};
    use crate::check::check;
    use crate::design::{Card, Choice, Design, EventClass, Face, Frame, Ink, Label, Paint, Part, TitleAt, old};
    use crate::looks::{Looks, Where};
    use crate::stage::TIERS;

    /// The styles from before there were designs. Scenes refer to them for ever.
    const ELEVEN: [&str; 11] =
        ["classic", "inline", "cards", "bubbles", "minimal", "neon", "light", "terminal", "compact", "pixel", "big"];

    fn complain(complaints: Vec<String>) {
        assert!(complaints.is_empty(), "\n\n{}\n", complaints.join("\n"));
    }

    #[test]
    fn a_design_is_the_same_after_writing_and_reading() {
        for preset in all() {
            for theme in std::iter::once(None).chain(preset.themes.iter().map(Some)) {
                let found = Found { preset, theme };
                let design = Design::read(&found.design());
                for text in [design.write(), design.write_full()] {
                    assert!(Design::read(&text) == design, "{}", found.reference());
                }
            }
        }
        // A list of colours is one thing: half of it means something else.
        let burst = serde_json::json!({ "spot": { "burst": { "kind": "confetti", "paint": { "any": ["accent", "second"], "by": "letter" } } } });
        let design = Design::read(&burst);
        assert!(Design::read(&design.write()) == design, "{}", design.write());
    }

    #[test]
    fn every_file_is_a_preset() {
        // Every colour on every ground takes its time: a few files on each of several threads.
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get().clamp(2, 12));
        let some = |nth: usize| -> Vec<String> {
            let mut wrong = Vec::new();
            for (id, text) in FILES.iter().skip(nth).step_by(threads) {
                let mut say = |what: String| wrong.push(format!("designs/{id}.json: {what}"));
                if let Err(e) = serde_json::from_str::<Once>(text) {
                    say(e.to_string());
                    continue;
                }
                match read(id, text) {
                    Ok(preset) => about(&preset, &mut say),
                    Err(e) => say(e),
                }
            }
            wrong
        };
        let wrong = std::thread::scope(|scope| {
            let parts: Vec<_> = (0..threads).map(|nth| scope.spawn(move || some(nth))).collect();
            parts.into_iter().flat_map(|part| part.join().unwrap()).collect()
        });
        complain(wrong);
    }

    fn about(preset: &Preset, say: &mut impl FnMut(String)) {
        let good = |id: &str| {
            !id.is_empty() && id.len() <= 24 && id.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-'))
        };
        if !good(preset.id) {
            say("the name of the file: up to 24 small letters, digits and dashes".into());
        }
        if (preset.group == FIRST) != ELEVEN.contains(&preset.id) {
            say(format!("the group \"{FIRST}\" is only for the styles that were there before all others"));
        }
        let mut words = vec![("name".to_string(), &preset.name)];
        words.extend(preset.about.iter().map(|t| ("about".to_string(), t)));
        words.extend(preset.themes.iter().map(|t| (format!("themes: {}: name", t.id), &t.name)));
        for (at, texts) in words {
            for (lang, text) in [("en", &texts.en), ("ru", &texts.ru), ("uk", &texts.uk)] {
                if text.trim().is_empty() || text.trim() != text {
                    say(format!("{at}.{lang}: is empty or has spaces at its ends"));
                }
                if at.ends_with("name") && text.chars().count() > 24 {
                    say(format!("{at}.{lang}: longer than 24 letters"));
                }
            }
        }
        if preset.size.iter().any(|v| !(40..=7680).contains(v)) {
            say("size: 40 to 7680 pixels".into());
        }

        let mut file: File = serde_json::from_str(preset.text).expect("it was read already");
        for problem in file.take_first().iter().filter(|t| !t.changes.is_null()).flat_map(|t| check(&t.changes)) {
            say(format!("the first theme: changes: {problem}"));
        }
        for problem in check(&file.design) {
            say(format!("design: {problem}"));
        }
        let mut looks = vec![(String::new(), Found { preset: leak(preset), theme: None })];
        let (mut ids, mut colours) = (HashSet::new(), HashSet::from([preset.colors.to_string()]));
        for (theme, read) in file.themes.iter().zip(&preset.themes) {
            let id = &theme.id;
            if !good(id) {
                say(format!("themes: \"{id}\": up to 24 small letters, digits and dashes"));
            }
            if !ids.insert(id.clone()) {
                say(format!("themes: \"{id}\" is there twice"));
            }
            if !colours.insert(read.colors.to_string()) {
                say(format!("themes: {id}: its colours are those of another one"));
            }
            for name in ["accent", "second", "base", "text"] {
                if theme.colors.get(name).is_none() {
                    say(format!("themes: {id}: colors.{name} is missing"));
                }
            }
            for problem in check(&json!({ "colors": theme.colors })) {
                say(format!("themes: {id}: {problem}"));
            }
            if !theme.changes.is_null() {
                for problem in check(&theme.changes) {
                    say(format!("themes: {id}: changes: {problem}"));
                }
            }
            let theme = leak(preset).themes.iter().find(|t| t.id == *id);
            looks.push((format!("themes: {id}: "), Found { preset: leak(preset), theme }));
        }
        for (at, look) in looks {
            let written = look.design();
            let read = Design::read(&written);
            for place in differences(&written, &read.write_full(), "") {
                say(format!("{at}{place}: is read as something else"));
            }
            if preset.group != FIRST {
                for (what, contrast, enough) in unreadable(&read) {
                    say(format!("{at}{what} can hardly be read: a contrast of {contrast:.1}, not {enough}"));
                }
            }
        }
    }

    fn leak(preset: &Preset) -> &'static Preset {
        Box::leak(Box::new(preset.clone()))
    }

    /// Every place where `written` holds something else than `read`.
    fn differences(written: &Value, read: &Value, at: &str) -> Vec<String> {
        match (written, read) {
            (Value::Object(a), Value::Object(b)) => a
                .iter()
                .flat_map(|(k, v)| differences(v, b.get(k).unwrap_or(&Value::Null), &format!("{at}.{k}")))
                .collect(),
            (Value::Array(a), Value::Array(b)) if a.len() == b.len() => {
                a.iter().zip(b).enumerate().flat_map(|(n, (a, b))| differences(a, b, &format!("{at}[{n}]"))).collect()
            }
            (Value::Number(a), Value::Number(b)) if (a.as_f64().unwrap() - b.as_f64().unwrap()).abs() < 0.001 => vec![],
            // `#fc0` and `#ffcc00` are the same colour.
            (Value::String(a), Value::String(b)) if Ink::parse(a).is_some() && Ink::parse(a) == Ink::parse(b) => vec![],
            (a, b) if a == b => vec![],
            _ => vec![at.trim_start_matches('.').to_string()],
        }
    }

    // ---- can it be read?

    /// The contrast letters need to be read without an effort, and large and heavy ones.
    const ENOUGH: f32 = 4.5;
    const ENOUGH_LARGE: f32 = 3.0;

    /// Large is what the guidelines for the web call so: 24 px, or 19 px if they are bold.
    fn enough(face: &Face) -> f32 {
        let large = face.size >= 24.0 || face.size >= 18.6 && face.weight >= 700.0;
        if large { ENOUGH_LARGE } else { ENOUGH }
    }

    /// What a game can be like behind a box that is not quite opaque: snow in the sun, a night.
    const BEHIND: [f32; 2] = [0.95, 0.03];
    /// A box that covers less than this, in percent, is there for its looks: letters on it need an
    /// outline or a shadow, and whether that is enough only a look at it can tell.
    const COVERS: f32 = 40.0;

    fn fixed(paint: &Paint) -> Option<[f32; 4]> {
        if let Paint::Plain(Ink::Rgba(c)) = paint { Some(c.map(|v| f32::from(v) / 255.0)) } else { None }
    }

    fn over(below: [f32; 3], [r, g, b, a]: [f32; 4], alpha: f32) -> [f32; 3] {
        let a = a * alpha / 100.0;
        [r, g, b].iter().zip(below).map(|(c, below)| c * a + below * (1.0 - a)).collect::<Vec<_>>().try_into().unwrap()
    }

    fn contrast(a: [f32; 3], b: [f32; 3]) -> f32 {
        let light = |c: [f32; 3]| crate::colors::lightness(c.map(|v| (v * 255.0).round() as u8)) + 0.05;
        let (a, b) = (light(a), light(b));
        a.max(b) / a.min(b)
    }

    /// The colour that letters stand on in these boxes, the outermost first, with `behind` as the
    /// brightness of the game. Nothing if it is mostly the game that is behind them, or if every
    /// message brings a colour of its own.
    fn ground(boxes: &[&Frame], behind: f32) -> Option<[f32; 3]> {
        let mut seen = None;
        for f in boxes.iter().filter(|f| f.on) {
            let paint = fixed(&f.paint);
            seen = match (seen, paint) {
                (Some(below), Some(c)) => Some(over(below, c, f.alpha)),
                (None, Some(c)) if f.alpha >= COVERS => Some(over([behind; 3], c, f.alpha)),
                (_, None) if f.alpha >= 10.0 => return None,
                (seen, _) => seen,
            };
            seen = match (seen, fixed(&f.wash)) {
                (Some(below), Some(wash)) => Some(over(below, wash, f.wash_alpha)),
                (Some(_), None) if f.wash_alpha >= 10.0 => return None,
                (seen, _) => seen,
            };
        }
        seen
    }

    /// The boxes that may be behind the letters of one part of a card, the outermost first.
    fn boxes<'a>(card: &'a Card, label: &'a Label, around: &'a Frame) -> [&'a Frame; 4] {
        [&card.frame, around, &label.tag, &label.cell]
    }

    /// Messages of every kind that can look different: a plain one, one for the streamer, and events
    /// with and without a word from the person.
    fn kinds() -> Vec<(String, Line)> {
        let line = || crate::card::tests::line("Ann", "hi");
        let mut all = vec![("a message".to_string(), line())];
        all.push(("a mention".into(), Line { mention: Some([255, 176, 32]), ..line() }));
        for class in EventClass::ALL {
            let event = || Some(Event { class: *class, label: "Event · 500".into(), color: None });
            all.push((format!("{} with a text", class.name()), Line { event: event(), ..line() }));
            let mute = Line { event: event(), pieces: Vec::new(), low: String::new(), letters: 0, ..line() };
            all.push((class.name().into(), mute));
        }
        all
    }

    /// Texts with a colour of their own that stand out too little from what is behind them, and how
    /// much of a contrast they have and need.
    fn unreadable(design: &Design) -> Vec<(String, f32, f32)> {
        let colored = design.colored();
        let panel = std::slice::from_ref(&colored.scene.panel);
        let mut looks = Looks::new(Arc::new(design.clone()));
        let mut found: Vec<(String, f32, f32)> = Vec::new();
        let mut judge = |what: String, ink: Option<[f32; 4]>, alpha: f32, on: &[&Frame], enough: f32| {
            let Some(ink) = ink else { return };
            let grounds = BEHIND.iter().filter_map(|behind| ground(on, *behind));
            let contrasts = grounds.map(|ground| contrast(over(ground, ink, alpha), ground));
            if let Some(worst) = contrasts.min_by(f32::total_cmp).filter(|worst| *worst < enough) {
                found.push((what, worst, enough));
            }
        };
        let mut combo = None;
        for (at, place, panel) in [("", Where::Chat, panel), (" on screen", Where::Spot, &[])] {
            for (kind, line) in kinds() {
                let mut card = looks.of(&line, place).card.clone();
                design.colors.apply(&mut card);
                let has = |part| card.parts.contains(&part);
                let event = line.event.is_some();
                // Beside the name, in the box of the text, or in a line of its own.
                let nothing = Frame { on: false, ..Frame::default() };
                let title = if has(Part::Title) {
                    Some(&card.head)
                } else {
                    [(TitleAt::Text, &card.bubble), (TitleAt::Above, &nothing)]
                        .into_iter()
                        .find_map(|(at, around)| (card.title_at == at).then_some(around))
                };
                let value = if has(Part::Value) {
                    Some(&card.head)
                } else {
                    (card.title_at == TitleAt::Amount).then_some(&card.bubble)
                };
                for (part, there, label, around) in [
                    ("text", !line.pieces.is_empty(), &card.text, Some(&card.bubble)),
                    ("name", has(Part::Name), &card.name, Some(&card.head)),
                    ("value", event, &card.value, value),
                    ("title", event, &card.title, title),
                ] {
                    if let Some(around) = around.filter(|_| there) {
                        let on: Vec<&Frame> = panel.iter().chain(boxes(&card, label, around)).collect();
                        let face = &label.face;
                        judge(format!("{kind}{at}: the {part}"), fixed(&face.paint), face.alpha, &on, enough(face));
                    }
                }
                if combo.is_none() {
                    let mut card = looks.of(&line, Where::Combo).card.clone();
                    design.colors.apply(&mut card);
                    let face = &card.text.face;
                    let on: Vec<&Frame> = boxes(&card, &card.text, &card.bubble).to_vec();
                    judge("a combo: the text".into(), fixed(&face.paint), face.alpha, &on, enough(face));
                    combo = Some(card);
                }
            }
        }
        let Some(combo) = combo else { return found };
        let mut count = colored.combo.count;
        design.colors.apply(&mut count);
        let inks =
            if design.combo.tiers { TIERS[1..].iter().map(|c| Paint::Plain(Ink::Rgba(*c))).collect() } else { vec![] };
        let inks = [vec![count.paint.clone()], inks].concat();
        for ink in inks {
            judge("the number of a combo".into(), fixed(&ink), count.alpha, &[&combo.frame], ENOUGH_LARGE);
        }
        found
    }

    /// For whoever makes presets: `DESIGNS` names a file with a list of designs; what cannot be read
    /// in each of them is written next to it, as `[["what", contrast, enough], …]`.
    #[test]
    #[ignore = "a tool, not a test"]
    fn say_what_cannot_be_read() {
        let path = std::env::var("DESIGNS").expect("DESIGNS=<file>");
        let designs: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let all: Vec<_> = designs.iter().map(|design| unreadable(&Design::read(design))).collect();
        std::fs::write(path + ".out", serde_json::to_string(&all).unwrap()).unwrap();
    }

    // ---- the list

    #[test]
    fn the_first_styles_look_as_they_always_did() {
        let first = old::first_styles();
        assert_eq!(first.len(), ELEVEN.len());
        for id in ELEVEN {
            let found = find(id).unwrap_or_else(|| panic!("{id} is gone"));
            let [mut now, before] = [found.design(), first[id].clone()].map(|d| Design::read(&d));
            // The card that counts a repeated message was the same in all of them and is now one of the style.
            now.combo = before.combo.clone();
            assert_eq!(now, before, "{id}");
        }
        let group: Vec<&str> = all().iter().filter(|p| p.group == FIRST).map(|p| p.id).collect();
        assert_eq!(group, ELEVEN);
    }

    #[test]
    fn they_stand_in_the_order_of_the_gallery() {
        assert_eq!(all().len(), FILES.len());
        let place = |p: &Preset| GROUPS.iter().position(|g| g.id == p.group).unwrap();
        assert!(all().is_sorted_by_key(|p| (place(p), p.order)));
        for lang in ["en", "ru", "uk"] {
            let mut names = HashSet::new();
            for p in all().iter().filter(|p| p.group != FIRST) {
                assert!(names.insert(p.name.get(lang)), "two presets are called {}", p.name.get(lang));
            }
        }
        // A view is named after its style, and the engine cuts longer names off.
        for p in all() {
            for t in &p.themes {
                assert!(format!("style:{}/{}", p.id, t.id).len() <= 64);
            }
        }
    }

    #[test]
    fn a_theme_changes_the_colours_and_what_goes_with_them() {
        let find = |reference: &str| find(reference).unwrap();
        let own = find("plates");
        assert_eq!((own.reference().as_str(), own.theme.is_none()), ("plates", true));
        let milk = find("plates/milk");
        assert_eq!(milk.reference(), "plates/milk");
        let (a, b) = (Design::read(&own.design()), Design::read(&milk.design()));
        assert_eq!((a.colors.base, b.colors.base), ([7, 7, 10, 255], [255; 4]));
        assert!(b.card.frame.alpha > a.card.frame.alpha, "a light one is less see-through");
        assert_eq!((a.card.frame.radius, a.special.len()), (b.card.frame.radius, b.special.len()));
        assert_eq!(milk.colors()["base"], "#ffffff");
        assert_eq!(own.colors()["accent"], own.design()["colors"]["accent"]);
        // Nobody knows this theme: better the preset as it is than something else.
        for reference in ["plates/", "plates/nothing", "plates/milk/x"] {
            assert_eq!(find(reference).reference(), "plates");
        }
        assert!(super::find("nothing").is_none() && super::find("").is_none() && super::find("/milk").is_none());
    }

    /// JSON in which no setting stands twice: only the last one of them would count.
    struct Once;

    impl<'de> Deserialize<'de> for Once {
        fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Once, D::Error> {
            struct Any;
            impl<'de> Visitor<'de> for Any {
                type Value = Once;
                fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                    f.write_str("JSON")
                }
                fn visit_bool<E>(self, _: bool) -> Result<Once, E> {
                    Ok(Once)
                }
                fn visit_i64<E>(self, _: i64) -> Result<Once, E> {
                    Ok(Once)
                }
                fn visit_u64<E>(self, _: u64) -> Result<Once, E> {
                    Ok(Once)
                }
                fn visit_f64<E>(self, _: f64) -> Result<Once, E> {
                    Ok(Once)
                }
                fn visit_str<E>(self, _: &str) -> Result<Once, E> {
                    Ok(Once)
                }
                fn visit_unit<E>(self) -> Result<Once, E> {
                    Ok(Once)
                }
                fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<Once, A::Error> {
                    while list.next_element::<Once>()?.is_some() {}
                    Ok(Once)
                }
                fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Once, A::Error> {
                    let mut names = HashSet::new();
                    while let Some(name) = map.next_key::<String>()? {
                        map.next_value::<Once>()?;
                        if !names.insert(name.clone()) {
                            return Err(A::Error::custom(format!("\"{name}\" is there twice")));
                        }
                    }
                    Ok(Once)
                }
            }
            from.deserialize_any(Any)
        }
    }
}
