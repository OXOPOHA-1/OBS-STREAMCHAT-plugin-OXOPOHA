//! What is the same for every chat on stream, and the looks from before there were designs.
//!
//! A *look* is a flat JSON object of settings (layout, colours, text, motion…) for a chat drawn by
//! a page in a browser. Styles are designs now, and the crate `streamchat-stage` makes one of
//! every look that comes from an older version. A style with CSS of its own still lives on its
//! look, because only a page understands CSS.
//!
//! The settings of [`chat_keys`] never belonged to a style: which messages are shown, and how.
//!
//! [`FIELDS`] is the single source of truth for the keys, their types, limits and defaults.

use serde_json::{Map, Value, json};

/// What a field may hold.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Bool,
    /// A whole number from `min` to `max`.
    Int {
        min: i64,
        max: i64,
    },
    /// One of the listed values.
    Choice(&'static [&'static str]),
    /// `#rrggbb`.
    Color,
    /// A font family name.
    Font,
    /// Any text of at most so many characters.
    Text(usize),
    /// Comma-separated subset of `youtube,twitch,kick`.
    Platforms,
}

#[derive(Clone, Copy, Debug)]
pub struct Field {
    pub key: &'static str,
    pub kind: Kind,
    /// What it is about: `layout`, `background`, `stripe`, `text`, `names`, `motion`, `combo`,
    /// `featured`, `advanced`, or [`CHAT_GROUP`].
    pub group: &'static str,
    pub default: Default,
}

/// A default value. A plain enum, so the table below can be a constant.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Default {
    Bool(bool),
    Int(i64),
    Str(&'static str),
}

impl Default {
    pub fn to_json(self) -> Value {
        match self {
            Default::Bool(b) => json!(b),
            Default::Int(n) => json!(n),
            Default::Str(s) => json!(s),
        }
    }
}

const fn int(min: i64, max: i64) -> Kind {
    Kind::Int { min, max }
}

const fn f(key: &'static str, kind: Kind, group: &'static str, default: Default) -> Field {
    Field { key, kind, group, default }
}

pub const PLATFORMS_ALL: &str = "youtube,twitch,kick";

/// What a kind of event does: highlighted with its label, shown like any message, not shown.
const EV: &[&str] = &["show", "plain", "hide"];

/// Where a card (the "show on screen" one, the combo) goes: a place of its own the chat never
/// uses (`reserve`, its height in percent of the source), over the chat, or pushing the chat aside.
const PLACE: &[&str] = &["push", "reserve", "over"];

/// Every setting of a look.
pub const FIELDS: &[Field] = &[
    // layout: nick column | text, everything in one line, cards, or chat bubbles
    f("theme", Kind::Choice(&["columns", "inline", "cards", "bubbles"]), "layout", Default::Str("columns")),
    f("align", Kind::Choice(&["bottom", "top"]), "layout", Default::Str("bottom")),
    f("gap", int(0, 32), "layout", Default::Int(4)),
    f("pad", int(0, 32), "layout", Default::Int(8)),
    f("namew", int(10, 80), "layout", Default::Int(40)),
    // background of a message
    f("bgColor", Kind::Color, "background", Default::Str("#000000")),
    f("bg", int(0, 100), "background", Default::Int(60)),
    f("radius", int(0, 32), "background", Default::Int(8)),
    f("border", int(0, 6), "background", Default::Int(0)),
    f("borderColor", Kind::Color, "background", Default::Str("#ffffff")),
    // a coloured stripe along the side of each message: its colour (the platform's, the name's,
    // one chosen) and its side
    f("accent", Kind::Choice(&["none", "platform", "user", "custom"]), "stripe", Default::Str("none")),
    f("accentColor", Kind::Color, "stripe", Default::Str("#ffb020")),
    f("accentSide", Kind::Choice(&["left", "right", "both"]), "stripe", Default::Str("left")),
    // its shape: along the edge, following the message's rounded corners, or a bar of its own set
    // inside them; its thickness and how round its ends are
    f("accentShape", Kind::Choice(&["edge", "bar"]), "stripe", Default::Str("edge")),
    f("accentWidth", int(1, 12), "stripe", Default::Int(4)),
    f("accentRound", int(0, 100), "stripe", Default::Int(100)),
    // text
    f("font", Kind::Font, "text", Default::Str("Segoe UI")),
    f("size", int(8, 80), "text", Default::Int(20)),
    f("weight", int(100, 900), "text", Default::Int(700)),
    f("color", Kind::Color, "text", Default::Str("#ffffff")),
    f("shadow", int(0, 3), "text", Default::Int(2)),
    f("shadowColor", Kind::Color, "text", Default::Str("#000000")),
    f("emote", int(100, 300), "text", Default::Int(100)),
    // names
    f("nameColor", Kind::Choice(&["user", "platform", "custom"]), "names", Default::Str("user")),
    f("nameCustom", Kind::Color, "names", Default::Str("#ffffff")),
    f("upper", Kind::Bool, "names", Default::Bool(false)),
    f("at", Kind::Bool, "chat", Default::Bool(true)),
    f("icons", Kind::Bool, "chat", Default::Bool(true)),
    f("badges", Kind::Bool, "chat", Default::Bool(true)),
    // the pictures of the people who write (Twitch and Kick ones are looked up on demand)
    f("avatars", Kind::Bool, "chat", Default::Bool(false)),
    // which messages and how many
    f("max", int(1, 200), "chat", Default::Int(30)),
    f("hide", int(0, 3600), "chat", Default::Int(0)),
    f("p", Kind::Platforms, "chat", Default::Str(PLATFORMS_ALL)),
    f("nocmd", Kind::Bool, "chat", Default::Bool(true)),
    // messages from a partner's chat in a shared session: marked with that channel's picture,
    // shown like any other, or not shown
    f("via", Kind::Choice(&["mark", "plain", "hide"]), "chat", Default::Str("mark")),
    // paid messages, subscriptions, raids, the rest (announcements, rewards): highlighted with
    // their label, shown like any message, or not shown
    f("evPaid", Kind::Choice(EV), "chat", Default::Str("show")),
    f("evSubs", Kind::Choice(EV), "chat", Default::Str("show")),
    f("evRaids", Kind::Choice(EV), "chat", Default::Str("show")),
    f("evOther", Kind::Choice(EV), "chat", Default::Str("show")),
    // motion: how a new message enters, and how fast
    f(
        "anim",
        Kind::Choice(&["none", "fade", "slide", "left", "right", "pop", "fly", "type"]),
        "motion",
        Default::Str("slide"),
    ),
    f("animSpeed", Kind::Choice(&["fast", "normal", "slow"]), "motion", Default::Str("normal")),
    // the "×N" combo of a message many people repeat: under or above the chat, how long it stays
    f("comboPos", Kind::Choice(&["bottom", "top"]), "combo", Default::Str("bottom")),
    // its place: kept free for it (the chat never goes there), over the chat, or pushing the chat
    f("comboLayout", Kind::Choice(PLACE), "combo", Default::Str("push")),
    f("comboSpace", int(5, 50), "combo", Default::Int(15)),
    f("comboSec", int(2, 30), "combo", Default::Int(6)),
    f("comboSize", int(100, 250), "combo", Default::Int(140)),
    // how the combo card looks: its own background, the counter's colour (by the combo's strength
    // or one chosen), the glow
    f("comboBgColor", Kind::Color, "combo", Default::Str("#14161b")),
    f("comboBg", int(0, 100), "combo", Default::Int(86)),
    f("comboTint", Kind::Choice(&["tiers", "custom"]), "combo", Default::Str("tiers")),
    f("comboTintColor", Kind::Color, "combo", Default::Str("#ffd23f")),
    f("comboGlow", Kind::Bool, "combo", Default::Bool(true)),
    // the large "show on screen" card
    f("featured", Kind::Choice(&["top", "bottom", "off"]), "featured", Default::Str("top")),
    f("featLayout", Kind::Choice(PLACE), "featured", Default::Str("push")),
    f("featSpace", int(10, 60), "featured", Default::Int(25)),
    // custom CSS appended to the page
    f("css", Kind::Text(20_000), "advanced", Default::Str("")),
];

/// The group of the settings that no look had a say in: they were the same for every chat on
/// stream (`chat` in the settings file), whatever a look held under these keys.
pub const CHAT_GROUP: &str = "chat";

/// Those of [`CHAT_GROUP`] that every style has for itself since there are designs. Settings files
/// of older versions still have them for all chats together.
pub const MOVED: [&str; 5] = ["icons", "badges", "avatars", "max", "hide"];

/// The settings that are the same for every chat on stream.
pub fn chat_keys() -> impl Iterator<Item = &'static str> {
    FIELDS.iter().filter(|f| f.group == CHAT_GROUP && !MOVED.contains(&f.key)).map(|f| f.key)
}

/// The settings of all chats from untrusted input (only [`chat_keys`]), invalid values falling
/// back to `base`, then to the defaults. A look works as input too: the first version had these
/// settings there.
pub fn chat_settings(input: &Value, base: Option<&Value>) -> Map<String, Value> {
    pick(chat_keys(), input, base)
}

/// The settings called [`MOVED`], read in the same way.
pub fn moved_settings(input: &Value) -> Map<String, Value> {
    pick(MOVED.into_iter(), input, None)
}

fn pick(keys: impl Iterator<Item = &'static str>, input: &Value, base: Option<&Value>) -> Map<String, Value> {
    let all = sanitize(input, base);
    keys.filter_map(|k| all.get(k).map(|v| (k.to_string(), v.clone()))).collect()
}

pub fn field(key: &str) -> Option<&'static Field> {
    FIELDS.iter().find(|f| f.key == key)
}

/// The default look.
pub fn defaults() -> Value {
    Value::Object(FIELDS.iter().map(|f| (f.key.to_string(), f.default.to_json())).collect())
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() == Some(1.0),
        Value::String(s) => s == "1" || s == "true",
        _ => false,
    }
}

fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) if !s.trim().is_empty() => s.trim().parse().ok(),
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        _ => None,
    }
    .filter(|n| n.is_finite())
}

/// `#rgb` or `#rrggbb` → lower-case `#rrggbb`.
pub fn clean_color(s: &str) -> Option<String> {
    let hex = s.trim().strip_prefix('#')?;
    if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    match hex.len() {
        3 => Some(format!("#{}", hex.chars().flat_map(|c| [c, c]).collect::<String>().to_ascii_lowercase())),
        6 => Some(format!("#{}", hex.to_ascii_lowercase())),
        _ => None,
    }
}

fn clean_font(s: &str) -> Option<String> {
    let s = s.trim();
    let ok =
        (1..=40).contains(&s.chars().count()) && s.chars().all(|c| c.is_alphanumeric() || matches!(c, ' ' | '_' | '-'));
    ok.then(|| s.to_string())
}

/// Keeps only the known platforms, in the canonical order. May be empty.
pub fn clean_platforms(s: &str) -> String {
    let asked: Vec<&str> = s.split(',').map(str::trim).collect();
    ["youtube", "twitch", "kick"].into_iter().filter(|p| asked.contains(p)).collect::<Vec<_>>().join(",")
}

fn clean(field: &Field, v: &Value) -> Option<Value> {
    match field.kind {
        Kind::Bool => Some(json!(truthy(v))),
        Kind::Int { min, max } => number(v).map(|n| json!((n.clamp(min as f64, max as f64)).round() as i64)),
        Kind::Choice(options) => match v {
            Value::String(s) if options.contains(&s.as_str()) => Some(json!(s)),
            // Looks saved by version 1 stored "anim" as a boolean.
            Value::Bool(b) if field.key == "anim" => Some(json!(if *b { "slide" } else { "none" })),
            _ => None,
        },
        Kind::Color => v.as_str().and_then(clean_color).map(|s| json!(s)),
        Kind::Font => v.as_str().and_then(clean_font).map(|s| json!(s)),
        Kind::Text(max) => v.as_str().map(|s| json!(s.chars().take(max).collect::<String>())),
        Kind::Platforms => v.as_str().map(|s| json!(clean_platforms(s))),
    }
}

/// A value from a key older versions used instead: `"events": false` (one switch for every
/// event) became "shown like any message" for each kind.
fn legacy(field: &Field, src: &Value) -> Option<Value> {
    let ev = matches!(field.key, "evPaid" | "evSubs" | "evRaids" | "evOther");
    (ev && src.get("events") == Some(&Value::Bool(false))).then(|| json!("plain"))
}

/// Builds a valid look from untrusted input: unknown keys are dropped, invalid values fall back
/// to `base` (normally the previous look) and then to the defaults.
pub fn sanitize(input: &Value, base: Option<&Value>) -> Value {
    let mut out = Map::with_capacity(FIELDS.len());
    for field in FIELDS {
        let pick = |src: Option<&Value>| {
            src.and_then(|s| s.get(field.key).and_then(|v| clean(field, v)).or_else(|| legacy(field, s)))
        };
        let value = pick(Some(input)).or_else(|| pick(base)).unwrap_or_else(|| field.default.to_json());
        out.insert(field.key.to_string(), value);
    }
    Value::Object(out)
}

/// A look that came with the first versions.
#[derive(Clone, Debug, PartialEq)]
pub struct Builtin {
    pub id: &'static str,
    pub look: Value,
}

/// The id of the style used when nothing else is chosen.
pub const DEFAULT_STYLE: &str = "classic";

/// The looks that came with the first versions. Their ids never change: scenes refer to them.
pub fn builtin_styles() -> Vec<Builtin> {
    builtins().into_iter().map(|(id, look)| Builtin { id, look: sanitize(&look, None) }).collect()
}

/// One of [`builtin_styles`].
pub fn builtin_look(id: &str) -> Option<Value> {
    builtins().into_iter().find(|b| b.0 == id).map(|(_, look)| sanitize(&look, None))
}

/// What is different from [`defaults`] in each of them.
fn builtins() -> [(&'static str, Value); 11] {
    [
        // The familiar look: a nick column on a translucent dark plate.
        ("classic", json!({})),
        // Text straight over the game, readable thanks to a strong outline.
        ("inline", json!({ "theme": "inline", "bg": 0, "shadow": 3, "pad": 2, "gap": 2 })),
        // Solid cards with a platform-coloured edge.
        (
            "cards",
            json!({ "theme": "cards", "bg": 78, "bgColor": "#14161b", "radius": 12, "pad": 10, "gap": 8, "accent": "platform", "shadow": 0, "weight": 600 }),
        ),
        // Rounded chat bubbles, like a messenger.
        (
            "bubbles",
            json!({ "theme": "bubbles", "bg": 88, "bgColor": "#1f2430", "radius": 18, "pad": 10, "gap": 8, "shadow": 0, "weight": 600, "anim": "pop" }),
        ),
        // Nothing but names and text.
        (
            "minimal",
            json!({ "theme": "inline", "bg": 0, "shadow": 1, "weight": 600, "size": 18, "icons": false, "badges": false, "pad": 2, "gap": 4, "anim": "fade" }),
        ),
        // Dark cards with a glowing outline.
        (
            "neon",
            json!({ "theme": "cards", "bg": 82, "bgColor": "#0b0b14", "border": 2, "borderColor": "#7c4dff", "radius": 10, "pad": 10, "gap": 8, "shadow": 0, "upper": true, "weight": 700,
            "css": ".msg { box-shadow: 0 0 12px rgba(124, 77, 255, .55); }\n.name { text-shadow: 0 0 8px currentColor; }" }),
        ),
        // Light cards for bright scenes.
        (
            "light",
            json!({ "theme": "cards", "bg": 94, "bgColor": "#ffffff", "color": "#15171c", "shadow": 0, "radius": 12, "pad": 10, "gap": 8, "weight": 600, "accent": "platform" }),
        ),
        // Monospace green on black.
        (
            "terminal",
            json!({ "theme": "inline", "font": "Consolas", "color": "#7dfc8a", "bg": 78, "bgColor": "#000000", "radius": 0, "pad": 6, "gap": 0, "shadow": 0, "weight": 400, "nameColor": "custom", "nameCustom": "#7dfc8a", "badges": false, "icons": false, "anim": "none" }),
        ),
        // More messages in less space.
        ("compact", json!({ "size": 16, "gap": 0, "pad": 4, "radius": 0, "bg": 50, "namew": 34, "weight": 600 })),
        // Blocky pixel letters with a hard shadow, like the chat of a voxel game. Uses the bundled
        // Monocraft font (SIL Open Font License).
        (
            "pixel",
            json!({ "theme": "inline", "font": "Monocraft", "size": 20, "weight": 400, "bg": 45, "bgColor": "#000000", "radius": 0, "pad": 4, "gap": 0, "shadow": 0, "anim": "none",
                "css": ".msg { text-shadow: 0.1em 0.1em 0 #3f3f3f; }" }),
        ),
        // Large and bold for small screens and far viewers.
        (
            "big",
            json!({ "theme": "bubbles", "size": 30, "weight": 800, "bg": 85, "bgColor": "#101218", "radius": 20, "pad": 14, "gap": 10, "shadow": 0, "max": 12 }),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid_and_stable() {
        let d = defaults();
        assert_eq!(sanitize(&d, None), d);
        assert_eq!(d["theme"], "columns");
        assert_eq!(d["size"], 20);
        assert_eq!(d["p"], PLATFORMS_ALL);
        assert_eq!(d.as_object().unwrap().len(), FIELDS.len());
    }

    #[test]
    fn invalid_values_fall_back() {
        let prev = sanitize(&json!({ "size": 30, "theme": "cards" }), None);
        let next = sanitize(
            &json!({ "size": "abc", "theme": "nope", "bg": 250, "color": "#ABC", "font": "<script>", "p": "kick,vk,youtube", "icons": "0", "anim": false, "junk": 1 }),
            Some(&prev),
        );
        assert_eq!(next["size"], 30);
        assert_eq!(next["theme"], "cards");
        assert_eq!(next["bg"], 100);
        assert_eq!(next["color"], "#aabbcc");
        assert_eq!(next["font"], "Segoe UI");
        assert_eq!(next["p"], "youtube,kick");
        assert_eq!(next["icons"], false);
        assert_eq!(next["anim"], "none");
        assert!(next.get("junk").is_none());
    }

    #[test]
    fn built_in_styles_are_complete_and_unique() {
        let styles = builtin_styles();
        assert_eq!(styles[0].id, DEFAULT_STYLE);
        assert_eq!(styles[0].look, defaults());
        let mut ids: Vec<&str> = styles.iter().map(|s| s.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), styles.len());
        for s in &styles {
            assert_eq!(sanitize(&s.look, None), s.look, "{}", s.id);
        }
    }

    #[test]
    fn what_all_chats_share_and_what_went_over_to_the_styles() {
        let input = json!({ "p": "kick", "max": 9, "icons": false, "size": 40, "via": "nobody" });
        let shared = chat_settings(&input, Some(&json!({ "via": "plain", "nocmd": false })));
        assert_eq!(
            Value::Object(shared),
            json!({ "at": true, "p": "kick", "nocmd": false, "via": "plain",
                "evPaid": "show", "evSubs": "show", "evRaids": "show", "evOther": "show" })
        );
        assert_eq!(
            Value::Object(moved_settings(&input)),
            json!({ "icons": false, "badges": true, "avatars": false, "max": 9, "hide": 0 })
        );
        let all = FIELDS.iter().filter(|f| f.group == CHAT_GROUP).count();
        assert_eq!(chat_keys().count() + MOVED.len(), all);
    }

    #[test]
    fn one_events_switch_of_older_versions_becomes_plain_events() {
        let next = sanitize(&json!({ "events": false }), None);
        for key in ["evPaid", "evSubs", "evRaids", "evOther"] {
            assert_eq!(next[key], "plain", "{key}");
        }
        assert!(next.get("events").is_none());
        let next = sanitize(&json!({ "events": false, "evPaid": "show" }), None);
        assert_eq!((next["evPaid"].as_str(), next["evRaids"].as_str()), (Some("show"), Some("plain")));
        let next = sanitize(&json!({}), None);
        assert_eq!(next["evSubs"], "show");
        assert_eq!(sanitize(&json!({ "anim": "fly", "comboLayout": "reserve" }), None)["comboLayout"], "reserve");
    }
}
