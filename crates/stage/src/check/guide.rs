//! The format of a design in words, for whoever writes one without the editor: a person, or an AI
//! that is asked for a style.
//!
//! [`super::schema`] says the same for a program, and writes out every box and every piece of text
//! wherever one can be. That is far too long to hand to anybody. Here each of them is described
//! once, under a name.

use std::fmt::Write;

use serde_json::{Map, Value, json};

use super::schema;
use crate::presets;

/// What there is more than once, by the way to one of them.
const NAMED: [(&str, &str); 9] = [
    ("Box", "card.frame"),
    ("Label", "card.text"),
    ("Letters", "card.text.face"),
    ("Icon", "card.icon"),
    ("Shadow", "card.frame.shadow"),
    ("Glow", "card.frame.glow"),
    ("Move", "motion.arrive"),
    ("Idle", "motion.idle"),
    ("Burst", "special.burst"),
];

/// What the name of a setting and its values do not say. The way to it begins at the design, or at
/// what has a name in [`NAMED`].
const NOTES: &[(&str, &str)] = &[
    ("card", "one message"),
    ("card.avatar", "the picture of the person; low: at the bottom; out: beside the box instead of in it"),
    ("card.avatar.pictures", "every person gets one of them, always the same one, instead of their own picture"),
    ("card.badge", "of moderators, subscribers and so on"),
    ("card.bodyGap", "between the name and the text below it"),
    ("card.bubble", "around the text only"),
    ("card.decor", "a sign or a picture pinned to every message, its middle at this place of the box"),
    ("card.emote", "compared with the letters; alone: up to three emotes and no text"),
    ("card.frame", "around the whole message"),
    ("card.head", "around the line with the name"),
    ("card.icon", "the mark of YouTube, Twitch or Kick"),
    ("card.jitter", "each message is turned a little, up to this angle"),
    ("card.join", "several messages of one person in a row show the name once"),
    ("card.lines", "how the lines of a message stand"),
    ("card.marks", "when the platform mark is shown; auto: only while channels of several platforms are connected"),
    ("card.maxLines", "a longer text ends with three dots; 0: all of it"),
    ("card.mirror", "messages on the right side are laid out the other way round"),
    ("card.minHigh", "a short message is at least so high"),
    ("card.nameMiddle", "for the plan columns: in the middle of the height of a long message"),
    ("card.nameWidth", "of the chat, for the plan columns"),
    ("card.partGap", "between the parts"),
    (
        "card.parts",
        "what stands beside the name, in this order; for events, sign: a drawing, title: what happened, value: only how much; space: the rest stands at the far end",
    ),
    (
        "card.plan",
        "line: all in one line; stack: the name above the text; columns: names in a column of their own; side: the picture beside name and text; over: the picture below them",
    ),
    ("card.reply", "says whom a message answers"),
    ("card.shrink", "a long text gets smaller, down to this many percent less"),
    ("card.sign", "a drawing of what happened: a coin, a star, a present"),
    ("card.stand", "the side it stands on; flow: as align of flow says"),
    ("card.text", "what the person wrote"),
    ("card.time", "when it came"),
    ("card.title", "what happened: Super Chat · 500 ₽"),
    ("card.titleAt", "where that stands if it is not among the parts"),
    ("card.value", "only how much: 500 ₽"),
    ("combo", "a card with a number, for what many people write at the same time"),
    ("combo.bar", "how much time is left"),
    ("combo.room", "as for spot"),
    ("combo.tiers", "the number changes its colour as it grows; false: the paint of count"),
    ("flow", "how messages are arranged"),
    ("flow.align", "zigzag: one left, one right; sides: every person keeps a side"),
    ("flow.at", "for the kind single"),
    ("flow.bounce", "for the kind fall"),
    ("flow.clear", "the middle that stays empty, for the kind free"),
    ("flow.from", "where new messages come from; fall: top if nothing else is said, bottom throws them up first"),
    ("flow.gap", "between messages"),
    (
        "flow.kind",
        "column: one under another; row: side by side; run: a running line; lanes: each flies across; free: pops up anywhere; fall: they fall and pile up; single: one at a time; orbit: around the edge; walk: everybody walks about with what they said",
    ),
    ("flow.life", "how long a message stays; 0: until newer ones push it out"),
    ("flow.max", "so many messages at once"),
    ("flow.pad", "free space along the edges"),
    ("flow.speed", "for run, lanes, orbit and walk"),
    ("flow.spread", "free: how far from the middle; lanes: how much speeds differ; fall: how far to the sides"),
    ("flow.whole", "a message that does not fit any more fades away; false: the edge cuts it"),
    ("flow.width", "of the chat, the most a message takes"),
    ("motion", "how messages come, stay and go"),
    ("motion.arrive", "where a message comes from, compared with its place"),
    ("motion.idle", "what it does while it stands"),
    ("motion.leave", "where it goes, compared with its place"),
    ("motion.shift", "how long the others take to make room"),
    ("scene", "around the chat"),
    ("scene.air", "what falls or flies in the air all the time; withChat: only while there are messages"),
    ("scene.emotes", "emotes of the chat that move on their own; alone: only they are shown"),
    (
        "scene.emotes.kind",
        "rain: they fall; bounce: off the edges; pop: up anywhere; fly: across; pile: they fall and pile up",
    ),
    ("scene.fadeTop", "messages fade out towards this edge"),
    ("scene.keep", "the messages stay while nobody writes, whatever flow.life says"),
    (
        "scene.layers",
        "something of its own beside the chat, behind it or above it; x, y: its middle; w, h: 0 is as large as the content",
    ),
    ("scene.lens", "effects on the whole picture; curve: as on an old screen"),
    ("scene.panel", "behind the whole chat"),
    ("special", "messages that look or move differently"),
    ("special.burst", "what flies out of a message when it comes"),
    ("special.when", "in one condition any of the values is enough; without conditions: every message"),
    ("special.when.emotes", "nothing but emotes"),
    (
        "special.when.events",
        "paid: donations; subs: subscriptions; rewards: channel points; notices: announcements and the like",
    ),
    ("special.when.letters", "at least so many"),
    ("special.when.loud", "mostly capitals"),
    ("special.when.mention", "somebody calls the streamer"),
    ("special.when.people", "names"),
    ("special.when.roles", "viewer: none of the others"),
    ("special.when.words", "whole words"),
    ("spot", "the message the streamer shows on screen"),
    (
        "spot.room",
        "push: the chat moves aside; reserve: a strip the chat never uses, as high as space says; over: on top of the chat",
    ),
    ("Box.drop", "moves it down compared with what is in it"),
    ("Box.edge", "bevel: lit from the top left, like old windows"),
    ("Box.fit", "the whole width, or only what the content needs"),
    ("Box.frost", "the game behind it is blurred by this much"),
    ("Box.imageEdge", "for frame: how much of the picture is the edge"),
    ("Box.imageFit", "frame: corners keep their size, the middle is stretched"),
    ("Box.inner", "light or darkness along the edge, inside"),
    ("Box.out", "how far it reaches beyond its place at both sides"),
    ("Box.shape", "cut: corners cut off; slant: leans to the side"),
    ("Box.sharp", "corners that have sharpRadius"),
    ("Box.soft", "its own edge is blurred by this much"),
    ("Box.stripe", "a line along one side"),
    ("Box.stripeInset", "a rounded bar inside the box"),
    ("Box.tail", "the pointer of a speech bubble"),
    ("Box.wash", "a second paint over the first one, as strong as washAlpha"),
    ("Label.after", "written right behind it"),
    ("Label.before", "written right before it"),
    ("Label.cell", "a box behind every line, word or letter, see cellBy"),
    ("Label.even", "lines of about the same length"),
    ("Label.tag", "a box around this text"),
    ("Letters.bend", "into an arc: 100 is half a circle, below 0 the other way"),
    ("Letters.font", "empty: the one of the text of a message"),
    ("Letters.haze", "a second, wider shadow: letters without a box can be read on anything then"),
    ("Letters.line", "from one line to the next, compared with the size"),
    ("Letters.width", "narrower or wider letters, if the font has them"),
    ("Icon.ink", "own: in its own colours; paint: in the paint; dot: only a dot"),
    ("Icon.size", "compared with the letters beside it"),
    ("Icon.tag", "a disc or a box around it"),
    ("Shadow.spread", "how much larger it is than what throws it"),
    ("Glow.size", "0: no glow"),
    ("Move.each", "from one word or letter to the next"),
    ("Move.ease", "back: a little too far, then back; steps: in a few jumps"),
    ("Move.flipX", "around the horizontal axis"),
    ("Move.flipY", "around the vertical axis"),
    ("Move.jelly", "arriving: it wobbles like jelly, and for a moment after it is there"),
    ("Move.order", "which word or letter goes first"),
    ("Move.unit", "what moves by itself"),
    ("Idle.kind", "own: by the formulas in x, y, scale, turn and alpha"),
    ("Idle.phase", "how far each letter is behind the one before it"),
    ("Idle.secs", "0: all the time"),
];

/// The preset that is shown as an example.
const EXAMPLE: &str = "plates";

const HEAD: &str = r##"# How to write a style for Stream Chat

Stream Chat shows the chat of a live stream on top of the game. A style is one JSON object:

    { "streamchatStyle": 2, "name": "Evening", "design": { ... } }

The settings of `design` are listed below. Behind each one stand the values it can have, the usual one in brackets, and
sometimes a note. Write only what differs from the usual. An object is taken setting by setting, a list as a whole.

* Lengths are pixels, times are what the unit says. A chat is mostly 350 to 600 pixels wide and 600 to 1000 high.
* colour: "#rrggbb", or "#rrggbbaa" if something shines through.
* paint: a colour or one of these names:
    base, text, accent, second: the four of the style, set in `colors`; use these wherever you can
    onAccent, onSecond: black or white, whatever can be read on that one
    user: the colour of the person who writes; soft, pale, deep: the same, toned down, light, dark
    platform: red for YouTube, purple for Twitch, green for Kick
    event: the colour of what happened, for example of a donation
    onUser, onPlatform, onEvent: what can be read on that one
    a name may be changed: accent-15 is darker, user+20 lighter, base/40 shows through, user~60 is 60 degrees further on
      the wheel of colours; all together: user~60+20/40
  or more than one:
    { "fade": ["accent", "#ff0080"], "angle": 90, "run": 0.2, "over": "all" }: from one to the next; angle 0 is to the
      right, 90 is down; run is how many times a second it goes round; over: all, line, word, letter
    { "any": ["#ffd54f", "#80d8ff"], "by": "person" }: one of these for each; by: message, person, word, letter
* var: a number, or [from, to] for a random one, or a formula in quotes such as "sin(t*4 + i/2) * 6". A formula knows
  t (seconds since the message came), p (how much of the movement is done, 0 to 1), i and n (which letter it is, and how
  many there are), word, line, r and q (random, 0 to 1: one for each letter, one for the message), W and H (the size of
  the chat), w and h (the size of what moves), and + - * / % ^ < > == && ||, sin cos tan abs sign floor ceil round fract
  sqrt exp ln min max mod clamp mix smooth tri saw square beat rand noise if.
* changes to card: settings of `card`, only those that are different here. The same goes for `motion`.
* Fonts are called as in Windows. Several with commas: the first one the computer has. People write in Latin and in
  Cyrillic letters.
* A picture is an address that begins with /img/. Leave pictures out: they are added in the program.

What makes a good style:

* Everything can be read, on snow as well as at night: a box with an alpha of 60 or more behind the letters, or an
  outline around them.
* Donations stand out from other messages, subscriptions and mentions a little: that is what `special` is for. A rule
  applies to the messages that meet all of its conditions in `when`, and later rules win.
* It moves when a message comes, and is still while people read.
"##;

/// The whole text, in Markdown.
pub fn guide() -> String {
    let schema = schema();
    let mut writer = Writer { named: Vec::new(), out: String::from(HEAD) };
    let mut parts = Vec::new();
    for (name, path) in NAMED {
        if let Some(node) = field(&schema, path).and_then(|f| f["node"].as_object()) {
            writer.named.push((name, shape(node)));
            parts.push((name, node));
        }
    }
    let _ = writeln!(writer.out, "\n## design\n");
    if let Some(all) = schema.as_object() {
        writer.fields("", all, &usual(all));
    }
    for (name, node) in parts {
        let _ = writeln!(writer.out, "\n## {name}\n");
        writer.fields(name, node, &usual(node));
    }
    if let Some(example) = presets::find(EXAMPLE) {
        let _ = writeln!(writer.out, "\n## An example: \"{}\"\n\n{}", example.preset.name.en, example.design());
    }
    writer.out
}

fn field<'a>(schema: &'a Value, path: &str) -> Option<&'a Value> {
    let mut names = path.split('.');
    let first = schema.get(names.next()?)?;
    names.try_fold(first, |field, name| field.get("node")?.get(name))
}

/// The usual value of everything in it.
fn usual(node: &Map<String, Value>) -> Value {
    let one = |field: &Value| field.get("default").cloned().unwrap_or_else(|| json!({}));
    node.iter().map(|(key, field)| (key.clone(), one(field))).collect::<Map<_, _>>().into()
}

/// The same for two objects with the same settings, whatever is usual for them.
fn shape(node: &Map<String, Value>) -> String {
    let mut out = String::new();
    for (key, field) in node {
        let _ = write!(out, "{key}:");
        for (name, value) in field.as_object().into_iter().flatten() {
            match value.as_object().filter(|_| name == "node") {
                Some(inner) => out += &format!("{{{}}}", shape(inner)),
                None if name == "default" => {}
                None => out += &value.to_string(),
            }
        }
    }
    out
}

/// What in `value` is not as in `usual`.
fn other(value: &Value, usual: &Value) -> Value {
    let (Some(value), Some(usual)) = (value.as_object(), usual.as_object()) else { return value.clone() };
    let differs = value.iter().filter(|(key, v)| usual.get(*key) != Some(v));
    differs
        .map(|(key, v)| (key.clone(), other(v, usual.get(key).unwrap_or(&Value::Null))))
        .collect::<Map<_, _>>()
        .into()
}

struct Writer {
    named: Vec<(&'static str, String)>,
    out: String,
}

impl Writer {
    /// `at`: the way to the object that has these settings.
    fn fields(&mut self, at: &str, node: &Map<String, Value>, usual: &Value) {
        for (key, field) in node {
            // The version of the format: a program writes that.
            if key != "v" {
                let way = if at.is_empty() { key.clone() } else { format!("{at}.{key}") };
                self.field(&way, key, field, &usual[key]);
            }
        }
    }

    fn field(&mut self, way: &str, key: &str, field: &Value, now: &Value) {
        let names = |list: &Value| {
            let names = list.as_array().into_iter().flatten().filter_map(Value::as_str);
            names.collect::<Vec<_>>().join(", ")
        };
        let between = || {
            let unit = field["unit"].as_str().unwrap_or_default();
            format!("{} to {}{}{unit}", field["min"], field["max"], if unit.is_empty() { "" } else { " " })
        };
        let mut below = None;
        let mut line = match field["kind"].as_str().unwrap_or_default() {
            "number" => format!("{} ({now})", between()),
            "var" => format!("var, {} ({now})", between()),
            "flag" => format!("true or false ({now})"),
            "pick" => format!("{} ({})", names(&field["options"]), now.as_str().unwrap_or_default()),
            "several" => format!("a list of {} ({now})", names(&field["options"])),
            "words" => format!("text ({now})"),
            "wordList" => format!("a list of texts ({now})"),
            "color" => format!("colour ({now})"),
            "changes" => format!("changes to {}", field["of"].as_str().unwrap_or_default()),
            kind => match field["node"].as_object() {
                Some(node) => {
                    let (line, usual) = self.object(field, node, now);
                    below = usual.map(|usual| (node, usual));
                    line
                }
                None => format!("{kind} ({now})"),
            },
        };
        if let Some((_, note)) = NOTES.iter().find(|(of, _)| *of == way) {
            line += if line.is_empty() { "" } else { "; " };
            line += note;
        }
        let deep =
            way.matches('.').count() - usize::from(NAMED.iter().any(|(name, _)| way.starts_with(&format!("{name}."))));
        let _ = writeln!(self.out, "{}{}", "  ".repeat(deep), format!("{key}: {line}").trim_end());
        if let Some((node, usual)) = below {
            self.fields(way, node, &usual);
        }
    }

    /// What to say about an object or a list of them, and, if it is described right here, what is
    /// usual in it.
    fn object(&self, field: &Value, node: &Map<String, Value>, now: &Value) -> (String, Option<Value>) {
        let (its, shape) = (usual(node), shape(node));
        let name = self.named.iter().find(|(_, known)| *known == shape).map(|(name, _)| *name);
        if field["kind"] == "many" {
            let list: Vec<Value> = now.as_array().into_iter().flatten().map(|one| other(one, &its)).collect();
            let what = name.unwrap_or("objects with these settings");
            let line = format!("a list of up to {} {what} ({})", field["max"], json!(list));
            return (line, name.is_none().then_some(its));
        }
        match name {
            Some(name) if *now != its => (format!("{name}, but usually with {}", other(now, &its)), None),
            Some(name) => (name.to_string(), None),
            None => (String::new(), Some(now.clone())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::check;
    use crate::design::var::Formula;

    fn keys<'a>(node: &'a Value, all: &mut Vec<&'a str>) {
        for (key, field) in node.as_object().unwrap() {
            all.push(key);
            if let Some(inner) = field.get("node") {
                keys(inner, all);
            }
        }
    }

    #[test]
    fn it_names_everything_and_stays_short() {
        let (guide, schema) = (guide(), schema());
        let mut all = Vec::new();
        keys(&schema, &mut all);
        all.sort_unstable();
        all.dedup();
        let has = |key: &str| guide.lines().any(|l| l.trim_start().starts_with(&format!("{key}:")));
        let missing: Vec<&str> = all.into_iter().filter(|key| *key != "v" && !has(key)).collect();
        assert!(missing.is_empty(), "{missing:?}");
        for (name, path) in NAMED {
            assert!(field(&schema, path).is_some(), "{path}");
            assert!(guide.contains(&format!("\n## {name}\n")), "{name}");
        }
        for (way, note) in NOTES {
            let known = NAMED.iter().find_map(|(name, path)| Some(format!("{path}{}", way.strip_prefix(name)?)));
            assert!(field(&schema, known.as_deref().unwrap_or(way)).is_some(), "there is no {way} any more");
            assert!(guide.contains(note), "{way}");
        }
        // It has to fit into a question to an AI.
        assert!(guide.len() < 24_000, "{} bytes", guide.len());
    }

    #[test]
    fn what_it_says_is_true() {
        // The paints of the text.
        let paints: Vec<Value> = HEAD
            .lines()
            .filter_map(|l| l.trim().split_once("}: ").map(|(paint, _)| format!("{paint}}}")))
            .map(|paint| serde_json::from_str(&paint).unwrap())
            .collect();
        assert_eq!(paints.len(), 2);
        for paint in &paints {
            assert_eq!(check(&json!({ "card": { "frame": { "paint": paint } } })), []);
        }
        for name in ["base", "text", "accent", "second", "onAccent", "onSecond", "user", "soft", "platform", "event"] {
            assert!(
                HEAD.contains(name) && check(&json!({ "card": { "frame": { "paint": name } } })).is_empty(),
                "{name}"
            );
        }
        // The functions, with one, two or three values.
        let (_, functions) = HEAD.split_once("&& ||, ").unwrap();
        for name in functions.split_once('.').unwrap().0.split_whitespace() {
            let works = ["(t)", "(t, i)", "(t, i, n)"].iter().any(|v| Formula::new(&format!("{name}{v}")).is_ok());
            assert!(works, "{name}");
        }
        assert!(Formula::new("word + line + p + r*q + W/H - w%h ^ 2 + (t < 1 && i > 2 || n == 3)").is_ok());
        // The example can be given back as it stands there.
        let guide = guide();
        let example: Value = serde_json::from_str(guide.lines().last().unwrap()).unwrap();
        assert_eq!(check(&example), []);
        assert_eq!(example, presets::find(EXAMPLE).unwrap().design());
    }

    #[test]
    fn a_setting_in_a_line() {
        let guide = guide();
        for line in [
            "  gap: -60 to 200 px (4); between messages",
            "  life: 0 to 3600 s (0); how long a message stays; 0: until newer ones push it out",
            "  bubble: Box, but usually with {\"fit\":\"hug\",\"on\":false}; around the text only",
            "colors:",
            "    mention: true or false (false); somebody calls the streamer",
            "x: var, -4000 to 4000 px (0)",
            "  accent: colour (\"#ffd23f\")",
        ] {
            assert!(guide.lines().any(|l| l == line), "{line}\n{guide}");
        }
    }
}
