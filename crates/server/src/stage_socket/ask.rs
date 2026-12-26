//! What a page says, and what is read in it. The table of messages is in the docs of
//! [`stage_socket`](super).

use serde::Deserialize;
use serde_json::{Map, Value};
use streamchat_stage::{Owner, Part};

use super::behind::Wish;
use crate::samples::Rate;

/// One message of a page. What it does not say stays as it was; what nobody knows is ignored.
#[derive(Debug, Deserialize)]
#[serde(tag = "do", rename_all = "lowercase")]
pub enum Ask {
    Open(Box<Open>),
    Size {
        size: Size,
        scale: Option<f64>,
    },
    Zoom {
        zoom: Option<f64>,
    },
    Parts {
        parts: Option<String>,
    },
    Behind {
        behind: Option<Wish>,
    },
    Draft {
        #[serde(default)]
        design: Value,
    },
    Options {
        #[serde(default)]
        options: Map<String, Value>,
    },
    Samples {
        set: Option<String>,
    },
    Say {
        what: String,
    },
    Stream {
        #[serde(default)]
        rate: Pace,
    },
    Hold {
        #[serde(default)]
        on: bool,
    },
    Replay,
    Farewell,
    Mark {
        #[serde(default)]
        on: bool,
    },
    Hit {
        #[serde(default)]
        n: u64,
        at: [f32; 2],
    },
    Find {
        #[serde(default)]
        n: u64,
        owner: Option<String>,
        part: String,
        alone: Option<bool>,
    },
    Follow {
        owner: Option<String>,
        part: Option<String>,
    },
    Next,
}

/// How quickly samples keep coming.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Pace {
    #[default]
    Off,
    #[serde(untagged)]
    On(Rate),
}

/// The first message: which chat, and how it is to be seen.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Open {
    /// `overlay` for a page that puts the chat on stream; anything else is a preview.
    pub kind: Option<String>,
    /// The page a preview belongs to.
    pub pid: Option<String>,
    pub view: Option<String>,
    pub size: Option<Size>,
    pub scale: Option<f64>,
    pub zoom: Option<f64>,
    pub parts: Option<String>,
    pub behind: Option<Wish>,
    pub samples: bool,
    pub live: Option<bool>,
}

/// Width and height in pixels, as the page has measured them.
type Size = [f64; 2];

/// The largest picture that is made: along one side, and all pixels of it. One takes four bytes per
/// pixel, and a chat needs a few of them.
const LONGEST: f64 = 4096.0;
const MOST: f64 = 2560.0 * 2560.0;
/// Smaller than this nothing can be seen.
const SHORTEST: f64 = 16.0;

/// The size of the pictures, and how many of their pixels one of the design gets. What would be too
/// large is made smaller as a whole: a page shows the picture in the room it has for it, so the same is
/// to be seen there, only less sharp. Nothing for sizes that make no sense.
pub fn fit([w, h]: Size, scale: Option<f64>) -> Option<([u32; 2], f32)> {
    let scale = scale.unwrap_or(1.0);
    let sound = |v: f64| v.is_finite() && v > 0.0;
    if !(sound(w) && sound(h) && sound(scale)) {
        return None;
    }
    let less = (LONGEST / w.max(h)).min((MOST / (w * h)).sqrt()).min(1.0);
    let side = |v: f64| (v * less).floor().clamp(SHORTEST, LONGEST) as u32;
    let size = if less < 1.0 { [side(w), side(h)] } else { [w, h].map(|v| v.round().max(SHORTEST) as u32) };
    Some((size, (scale * less).clamp(0.05, 10.0) as f32))
}

/// Parts of a message by their names in the messages.
const PARTS: [(&str, Part); 18] = [
    ("frame", Part::Frame),
    ("head", Part::Head),
    ("bubble", Part::Bubble),
    ("name", Part::Name),
    ("reply", Part::Reply),
    ("text", Part::Text),
    ("time", Part::Time),
    ("title", Part::Title),
    ("value", Part::Value),
    ("sign", Part::Sign),
    ("icon", Part::Icon),
    ("badge", Part::Badge),
    ("avatar", Part::Avatar),
    ("emote", Part::Emote),
    ("count", Part::Count),
    ("decor", Part::Decor),
    ("layer", Part::Layer),
    ("all", Part::All),
];

pub fn part(name: &str) -> Option<Part> {
    PARTS.iter().find(|(known, _)| *known == name).map(|(_, part)| *part)
}

pub fn part_name(part: Part) -> &'static str {
    PARTS.iter().find(|(_, known)| *known == part).map_or("", |(name, _)| *name)
}

/// `m123` is a message, `combo123` the card of a combo, `spot` the message on screen, `layer0` a layer of
/// the design, `panel` the box behind the whole chat.
pub fn owner(name: &str) -> Option<Owner> {
    match name {
        "spot" => return Some(Owner::Spot),
        "panel" => return Some(Owner::Panel),
        _ => {}
    }
    if let Some(number) = name.strip_prefix("combo") {
        return number.parse().ok().map(Owner::Combo);
    }
    if let Some(number) = name.strip_prefix("layer") {
        return number.parse().ok().map(Owner::Layer);
    }
    name.strip_prefix('m')?.parse().ok().map(Owner::Message)
}

/// Nothing for what belongs to nobody: sparks and emotes that fly about.
pub fn owner_name(owner: Owner) -> Option<String> {
    Some(match owner {
        Owner::Message(key) => format!("m{key}"),
        Owner::Combo(key) => format!("combo{key}"),
        Owner::Spot => "spot".into(),
        Owner::Layer(at) => format!("layer{at}"),
        Owner::Panel => "panel".into(),
        Owner::Nobody => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_message_is_read_and_most_of_it_may_be_missing() {
        let all = [
            json!({ "do": "open" }),
            json!({ "do": "open", "view": null, "size": [350.4, 600], "scale": 1.25, "live": false, "later": 1 }),
            json!({ "do": "size", "size": [1, 2] }),
            json!({ "do": "zoom" }),
            json!({ "do": "parts", "parts": "chat" }),
            json!({ "do": "behind", "behind": { "picture": "day" } }),
            json!({ "do": "behind" }),
            json!({ "do": "draft", "design": null }),
            json!({ "do": "draft" }),
            json!({ "do": "options", "options": { "p": "twitch" } }),
            json!({ "do": "samples" }),
            json!({ "do": "say", "what": "raid" }),
            json!({ "do": "stream", "rate": "off" }),
            json!({ "do": "stream", "rate": "flood" }),
            json!({ "do": "hold", "on": true }),
            json!({ "do": "replay" }),
            json!({ "do": "farewell" }),
            json!({ "do": "mark", "on": true }),
            json!({ "do": "hit", "n": 5, "at": [1.5, 2] }),
            json!({ "do": "find", "part": "name" }),
            json!({ "do": "find", "part": "emote", "alone": false }),
            json!({ "do": "follow" }),
            json!({ "do": "next", "whatever": {} }),
        ];
        for message in all {
            assert!(serde_json::from_value::<Ask>(message.clone()).is_ok(), "{message}");
        }
        for message in [
            json!({}),
            json!({ "do": "dance" }),
            json!({ "do": "size" }),
            json!("next"),
            json!({ "do": "stream", "rate": 5 }),
        ] {
            assert!(serde_json::from_value::<Ask>(message.clone()).is_err(), "{message}");
        }
    }

    #[test]
    fn samples_come_in_three_ways_or_not_at_all() {
        let rate = |name: &str| match serde_json::from_value(json!({ "do": "stream", "rate": name })) {
            Ok(Ask::Stream { rate }) => Some(rate),
            _ => None,
        };
        assert_eq!(rate("off"), Some(Pace::Off));
        assert_eq!(rate("calm"), Some(Pace::On(Rate::Calm)));
        assert_eq!(rate("busy"), Some(Pace::On(Rate::Busy)));
        assert_eq!(rate("flood"), Some(Pace::On(Rate::Flood)));
        assert_eq!(rate("fast"), None);
    }

    #[test]
    fn sizes_are_kept_as_long_as_they_are_not_too_large() {
        assert_eq!(fit([350.0, 600.0], Some(1.5)), Some(([350, 600], 1.5)));
        assert_eq!(fit([437.4, 750.6], None), Some(([437, 751], 1.0)));
        assert_eq!(fit([3.0, 700.0], None), Some(([16, 700], 1.0)));
        // Too large: the same proportions, and the letters shrink with it.
        let ([w, h], scale) = fit([7680.0, 4320.0], Some(2.0)).unwrap();
        assert!(w <= 4096 && w * h <= 2560 * 2560, "{w} x {h}");
        assert!((w as f32 / h as f32 - 16.0 / 9.0).abs() < 0.01);
        assert!((scale / 2.0 - w as f32 / 7680.0).abs() < 0.001, "{scale}");
        // Very long ones as well, and nothing gets lost in between.
        let ([w, h], _) = fit([1e9, 20.0], None).unwrap();
        assert_eq!([w, h], [4096, 16]);
    }

    #[test]
    fn sizes_that_make_no_sense_are_refused() {
        for size in [[0.0, 600.0], [350.0, -5.0], [f64::NAN, 1.0], [f64::INFINITY, 1.0]] {
            assert_eq!(fit(size, None), None, "{size:?}");
        }
        assert_eq!(fit([350.0, 600.0], Some(0.0)), None);
        assert_eq!(fit([350.0, 600.0], Some(-1.0)), None);
        // Only strange: made to fit.
        assert_eq!(fit([350.0, 600.0], Some(1e9)), Some(([350, 600], 10.0)));
    }

    #[test]
    fn owners_and_parts_go_there_and_back() {
        for (name, known) in PARTS {
            assert_eq!((part(name), part_name(known)), (Some(known), name));
        }
        assert_eq!(part("Name"), None);
        for known in [Owner::Message(12), Owner::Combo(3), Owner::Spot, Owner::Layer(0), Owner::Panel] {
            assert_eq!(owner(&owner_name(known).unwrap()), Some(known));
        }
        assert_eq!(owner_name(Owner::Nobody), None);
        for name in ["", "m", "m-1", "mx", "combo", "layer", "12", "nobody"] {
            assert_eq!(owner(name), None, "{name}");
        }
    }
}
