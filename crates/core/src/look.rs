//! How the chat looks on stream.
//!
//! A *look* is a flat JSON object of settings (layout, colours, text, motion…). A *style* is a
//! named look: a few are built in, and people save their own. Each chat source in OBS picks a
//! style by id.
//!
//! [`FIELDS`] is the single source of truth for the keys of a look, their types, limits and
//! defaults. Validation, the style editor in the settings page and the page that draws the chat
//! are all driven by it.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// How a field is edited and validated.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Bool,
    /// Whole number in `min..=max`; `suffix` is a unit for the UI (`px`, `%`, `s`).
    Int {
        min: i64,
        max: i64,
        step: i64,
        suffix: &'static str,
    },
    /// One of the listed values.
    Choice(&'static [&'static str]),
    /// `#rrggbb`.
    Color,
    /// A font family name.
    Font,
    /// Free text up to `max` characters.
    Text {
        max: usize,
        multiline: bool,
    },
    /// Comma-separated subset of `youtube,twitch,kick`.
    Platforms,
}

#[derive(Clone, Copy, Debug)]
pub struct Field {
    pub key: &'static str,
    pub kind: Kind,
    /// Section of the style editor: `layout`, `background`, `text`, `names`, `messages`,
    /// `details`, `motion`, `featured`, `advanced`.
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

const fn int(min: i64, max: i64, step: i64, suffix: &'static str) -> Kind {
    Kind::Int { min, max, step, suffix }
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

/// Every look setting, in the order the style editor shows them.
pub const FIELDS: &[Field] = &[
    // layout: nick column | text, everything in one line, cards, or chat bubbles
    f("theme", Kind::Choice(&["columns", "inline", "cards", "bubbles"]), "layout", Default::Str("columns")),
    f("align", Kind::Choice(&["bottom", "top"]), "layout", Default::Str("bottom")),
    f("gap", int(0, 32, 1, "px"), "layout", Default::Int(4)),
    f("pad", int(0, 32, 1, "px"), "layout", Default::Int(8)),
    f("namew", int(10, 80, 1, "%"), "layout", Default::Int(40)),
    // background of a message
    f("bgColor", Kind::Color, "background", Default::Str("#000000")),
    f("bg", int(0, 100, 1, "%"), "background", Default::Int(60)),
    f("radius", int(0, 32, 1, "px"), "background", Default::Int(8)),
    f("border", int(0, 6, 1, "px"), "background", Default::Int(0)),
    f("borderColor", Kind::Color, "background", Default::Str("#ffffff")),
    // a coloured stripe along the side of each message: its colour (the platform's, the name's,
    // one chosen) and its side
    f("accent", Kind::Choice(&["none", "platform", "user", "custom"]), "stripe", Default::Str("none")),
    f("accentColor", Kind::Color, "stripe", Default::Str("#ffb020")),
    f("accentSide", Kind::Choice(&["left", "right", "both"]), "stripe", Default::Str("left")),
    // its shape: along the edge, following the message's rounded corners, or a bar of its own set
    // inside them; its thickness and how round its ends are
    f("accentShape", Kind::Choice(&["edge", "bar"]), "stripe", Default::Str("edge")),
    f("accentWidth", int(1, 12, 1, "px"), "stripe", Default::Int(4)),
    f("accentRound", int(0, 100, 5, "%"), "stripe", Default::Int(100)),
    // text
    f("font", Kind::Font, "text", Default::Str("Segoe UI")),
    f("size", int(8, 80, 1, "px"), "text", Default::Int(20)),
    f("weight", int(100, 900, 100, ""), "text", Default::Int(700)),
    f("color", Kind::Color, "text", Default::Str("#ffffff")),
    f("shadow", int(0, 3, 1, ""), "text", Default::Int(2)),
    f("shadowColor", Kind::Color, "text", Default::Str("#000000")),
    f("emote", int(100, 300, 10, "%"), "text", Default::Int(100)),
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
    f("max", int(1, 200, 1, ""), "chat", Default::Int(30)),
    f("hide", int(0, 3600, 1, "s"), "chat", Default::Int(0)),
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
    f("comboSpace", int(5, 50, 1, "%"), "combo", Default::Int(15)),
    f("comboSec", int(2, 30, 1, "s"), "combo", Default::Int(6)),
    f("comboSize", int(100, 250, 10, "%"), "combo", Default::Int(140)),
    // how the combo card looks: its own background, the counter's colour (by the combo's strength
    // or one chosen), the glow
    f("comboBgColor", Kind::Color, "combo", Default::Str("#14161b")),
    f("comboBg", int(0, 100, 1, "%"), "combo", Default::Int(86)),
    f("comboTint", Kind::Choice(&["tiers", "custom"]), "combo", Default::Str("tiers")),
    f("comboTintColor", Kind::Color, "combo", Default::Str("#ffd23f")),
    f("comboGlow", Kind::Bool, "combo", Default::Bool(true)),
    // the large "show on screen" card
    f("featured", Kind::Choice(&["top", "bottom", "off"]), "featured", Default::Str("top")),
    f("featLayout", Kind::Choice(PLACE), "featured", Default::Str("push")),
    f("featSpace", int(10, 60, 1, "%"), "featured", Default::Int(25)),
    // custom CSS appended to the page
    f("css", Kind::Text { max: 20_000, multiline: true }, "advanced", Default::Str("")),
];

/// The group of the settings that are not part of a style: they apply to every chat on stream
/// and are set in "Chat on stream" (config `chat`). A style's own values for them are ignored.
pub const CHAT_GROUP: &str = "chat";

/// The keys of [`CHAT_GROUP`].
pub fn chat_keys() -> impl Iterator<Item = &'static str> {
    FIELDS.iter().filter(|f| f.group == CHAT_GROUP).map(|f| f.key)
}

/// The chat settings from untrusted input (only [`chat_keys`]), invalid values falling back to
/// `base`, then to the defaults. Older versions kept them in each style: such a look works as
/// input too.
pub fn chat_settings(input: &Value, base: Option<&Value>) -> Map<String, Value> {
    let all = sanitize(input, base);
    chat_keys().filter_map(|k| all.get(k).map(|v| (k.to_string(), v.clone()))).collect()
}

pub fn field(key: &str) -> Option<&'static Field> {
    FIELDS.iter().find(|f| f.key == key)
}

/// The default look.
pub fn defaults() -> Value {
    Value::Object(FIELDS.iter().map(|f| (f.key.to_string(), f.default.to_json())).collect())
}

/// The schema as JSON, for the style editor.
pub fn schema() -> Value {
    FIELDS
        .iter()
        .map(|f| {
            let mut o = json!({ "key": f.key, "group": f.group, "default": f.default.to_json() });
            match f.kind {
                Kind::Bool => o["kind"] = json!("bool"),
                Kind::Int { min, max, step, suffix } => {
                    o["kind"] = json!("int");
                    o["min"] = json!(min);
                    o["max"] = json!(max);
                    o["step"] = json!(step);
                    o["suffix"] = json!(suffix);
                }
                Kind::Choice(options) => {
                    o["kind"] = json!("choice");
                    o["options"] = json!(options);
                }
                Kind::Color => o["kind"] = json!("color"),
                Kind::Font => o["kind"] = json!("font"),
                Kind::Text { max, multiline } => {
                    o["kind"] = json!("text");
                    o["max"] = json!(max);
                    o["multiline"] = json!(multiline);
                }
                Kind::Platforms => o["kind"] = json!("platforms"),
            }
            o
        })
        .collect()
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
        Kind::Int { min, max, .. } => number(v).map(|n| json!((n.clamp(min as f64, max as f64)).round() as i64)),
        Kind::Choice(options) => match v {
            Value::String(s) if options.contains(&s.as_str()) => Some(json!(s)),
            // Looks saved by version 1 stored "anim" as a boolean.
            Value::Bool(b) if field.key == "anim" => Some(json!(if *b { "slide" } else { "none" })),
            _ => None,
        },
        Kind::Color => v.as_str().and_then(clean_color).map(|s| json!(s)),
        Kind::Font => v.as_str().and_then(clean_font).map(|s| json!(s)),
        Kind::Text { max, .. } => v.as_str().map(|s| json!(s.chars().take(max).collect::<String>())),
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

/// A named look.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Style {
    /// Stable id. Built-in ids are plain words; saved styles start with `u_`.
    pub id: String,
    /// Display name. For built-in styles this is a translation key (`Style.<id>`); the server
    /// resolves it before sending.
    pub name: String,
    pub look: Value,
    #[serde(default)]
    pub builtin: bool,
}

/// The id of the style used when nothing else is chosen.
pub const DEFAULT_STYLE: &str = "classic";

/// The built-in styles. Their ids never change: scenes refer to them.
pub fn builtin_styles() -> Vec<Style> {
    let style = |id: &str, look: Value| Style {
        id: id.to_string(),
        name: format!("Style.{id}"),
        look: sanitize(&look, None),
        builtin: true,
    };
    vec![
        // The familiar look: a nick column on a translucent dark plate.
        style("classic", json!({})),
        // Text straight over the game, readable thanks to a strong outline.
        style("inline", json!({ "theme": "inline", "bg": 0, "shadow": 3, "pad": 2, "gap": 2 })),
        // Solid cards with a platform-coloured edge.
        style(
            "cards",
            json!({ "theme": "cards", "bg": 78, "bgColor": "#14161b", "radius": 12, "pad": 10, "gap": 8, "accent": "platform", "shadow": 0, "weight": 600 }),
        ),
        // Rounded chat bubbles, like a messenger.
        style(
            "bubbles",
            json!({ "theme": "bubbles", "bg": 88, "bgColor": "#1f2430", "radius": 18, "pad": 10, "gap": 8, "shadow": 0, "weight": 600, "anim": "pop" }),
        ),
        // Nothing but names and text.
        style(
            "minimal",
            json!({ "theme": "inline", "bg": 0, "shadow": 1, "weight": 600, "size": 18, "icons": false, "badges": false, "pad": 2, "gap": 4, "anim": "fade" }),
        ),
        // Dark cards with a glowing outline.
        style(
            "neon",
            json!({ "theme": "cards", "bg": 82, "bgColor": "#0b0b14", "border": 2, "borderColor": "#7c4dff", "radius": 10, "pad": 10, "gap": 8, "shadow": 0, "upper": true, "weight": 700,
            "css": ".msg { box-shadow: 0 0 12px rgba(124, 77, 255, .55); }\n.name { text-shadow: 0 0 8px currentColor; }" }),
        ),
        // Light cards for bright scenes.
        style(
            "light",
            json!({ "theme": "cards", "bg": 94, "bgColor": "#ffffff", "color": "#15171c", "shadow": 0, "radius": 12, "pad": 10, "gap": 8, "weight": 600, "accent": "platform" }),
        ),
        // Monospace green on black.
        style(
            "terminal",
            json!({ "theme": "inline", "font": "Consolas", "color": "#7dfc8a", "bg": 78, "bgColor": "#000000", "radius": 0, "pad": 6, "gap": 0, "shadow": 0, "weight": 400, "nameColor": "custom", "nameCustom": "#7dfc8a", "badges": false, "icons": false, "anim": "none" }),
        ),
        // More messages in less space.
        style("compact", json!({ "size": 16, "gap": 0, "pad": 4, "radius": 0, "bg": 50, "namew": 34, "weight": 600 })),
        // Blocky pixel letters with a hard shadow, like the chat of a voxel game. Uses the bundled
        // Monocraft font (SIL Open Font License).
        style(
            "pixel",
            json!({ "theme": "inline", "font": "Monocraft", "size": 20, "weight": 400, "bg": 45, "bgColor": "#000000", "radius": 0, "pad": 4, "gap": 0, "shadow": 0, "anim": "none",
                "css": ".msg { text-shadow: 0.1em 0.1em 0 #3f3f3f; }" }),
        ),
        // Large and bold for small screens and far viewers.
        style(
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
        assert_eq!(schema().as_array().unwrap().len(), FIELDS.len());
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
        let mut ids: Vec<&str> = styles.iter().map(|s| s.id.as_str()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), styles.len());
        for s in &styles {
            assert!(s.builtin);
            assert_eq!(sanitize(&s.look, None), s.look, "{}", s.id);
        }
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
