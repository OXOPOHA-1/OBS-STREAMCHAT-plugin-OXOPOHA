//! Looks from before there were designs: a flat list of settings for a page in a browser
//! ([`streamchat_core::look`]). The first built-in ones and everybody's own go on living as
//! designs that look the same.

use serde_json::{Map, Value, json};
use streamchat_core::look;

/// The design for an old look. Custom CSS cannot be carried over: whoever has some keeps the page.
pub fn from_look(input: &Value) -> Value {
    let old = Old(look::sanitize(input, None));
    let (size, pad, radius) = (old.num("size"), old.num("pad"), old.num("radius"));
    let (theme, top) = (old.text("theme"), old.text("align") == "top");
    let plate = old.num("bg") > 0.0 || old.num("border") > 0.0;
    // Large corners would cut into the first and the last letters.
    let pad_x = pad.max(radius * 0.5);
    let pad_y = |part: f64| px((pad * part).max(radius * 0.2));
    // The name's letters compared with those of the text.
    let small = match theme {
        "cards" => 0.8,
        "bubbles" => 0.76,
        _ => 1.0,
    };

    let mut frame = json!({
        "on": plate, "alpha": old.num("bg"), "radius": radius,
        "border": old.num("border"), "borderPaint": old.text("borderColor"), "padX": px(pad_x),
        "padY": match theme { "cards" => pad_y(0.65), "bubbles" => pad_y(0.68), _ => pad_y(0.55) },
        "stripeWidth": old.num("accentWidth"), "stripeInset": old.text("accentShape") == "bar",
    });
    let side = old.text("accentSide");
    match old.text("accent") {
        "platform" => (frame["stripe"], frame["stripePaint"]) = (json!(side), json!("platform")),
        "user" => (frame["stripe"], frame["stripePaint"]) = (json!(side), json!("user")),
        "custom" => (frame["stripe"], frame["stripePaint"]) = (json!(side), old.get("accentColor")),
        _ => {}
    }
    if theme == "bubbles" {
        frame["fit"] = json!("hug");
        frame["sharp"] = json!([if top { "topLeft" } else { "bottomLeft" }]);
        frame["sharpRadius"] = px(radius * 0.3);
    }

    let face = json!({
        "font": old.text("font"), "size": size, "weight": old.num("weight"),
        "shadow": shadow(old.num("shadow") as u32, old.text("shadowColor"), size),
    });
    let name_size = px(size * small);
    let mut name = json!({
        "font": "", "size": name_size, "weight": old.num("weight"), "upper": old.on("upper"), "shadow": face["shadow"],
        "paint": match old.text("nameColor") { "custom" => old.text("nameCustom"), other => other },
    });
    if old.on("upper") {
        name["spacing"] = px(size * small * 0.02);
    }
    let parts: Vec<&str> = [("avatars", "avatar"), ("icons", "icon"), ("badges", "badges")]
        .into_iter()
        .filter(|(key, _)| old.on(key))
        .map(|(_, part)| part)
        .chain(["name"])
        .collect();
    let emote = old.num("emote") / 100.0;
    let mut card = json!({
        "plan": match theme { "columns" => "columns", "inline" => "line", _ => "stack" },
        "parts": parts, "nameWidth": old.num("namew"), "frame": frame,
        "partGap": px(size * small * if theme == "columns" { 0.35 } else { 0.25 }),
        "bodyGap": px(size * 0.08),
        "name": { "face": name, "after": if theme == "inline" { ":" } else { "" } },
        "text": { "face": face, "even": false },
        "title": { "face": { "size": px(size * 0.8), "weight": 800, "paint": "text", "shadow": face["shadow"] } },
        "avatar": { "size": (size * small * 1.25).round() },
        "emote": { "size": 155.0 * emote, "alone": 248.0 * emote },
    });

    // Donations, subscriptions and mentions always had a stripe, and a band of their own when the
    // others stood on nothing.
    let special = |alpha: u32| {
        let mut f = json!({ "stripe": side, "stripePaint": "event", "washAlpha": alpha });
        if !plate {
            let more =
                json!({ "on": true, "alpha": 0, "radius": px(radius.max(size * 0.35)), "padY": px(size * 0.22) });
            merge_into(&mut f, &more);
        }
        json!({ "frame": f })
    };
    let mut mention = special(24);
    mention["frame"]["wash"] = json!("event");
    let rules = json!([
        { "id": "events", "when": { "events": ["paid", "subs", "gifts", "raids", "rewards", "notices"] },
          "card": special(32) },
        { "id": "mentions", "when": { "mention": true }, "card": mention },
    ]);

    // The large cards.
    let big_radius = |em: f64| px(radius.max(size * em));
    let spot = json!({
        "on": old.text("featured") != "off", "at": if old.text("featured") == "bottom" { "bottom" } else { "top" },
        "room": old.text("featLayout"), "space": old.num("featSpace"), "size": 125,
        "card": {
            "plan": "stack", "bodyGap": px(size * 0.08),
            "name": { "face": { "size": px(size * 0.8) }, "after": "" },
            "frame": { "on": true, "alpha": old.num("bg").max(86.0), "radius": big_radius(0.4), "sharp": [], "fit": "wide",
                       "stripe": "left", "padX": px((size * 0.7).max(radius * 0.5)), "padY": px(size * 0.47) },
        },
        "motion": { "arrive": { "ms": 180, "y": px(size * -0.4), "scale": 98, "ease": "soft" },
                    "leave": { "ms": 180, "y": px(size * -0.3), "scale": 100 } },
    });
    let glow = old.on("comboGlow");
    let tiers = old.text("comboTint") == "tiers";
    let count = json!({
        "size": px(size * 1.45), "weight": 900, "paint": if tiers { "#ffd23f" } else { old.text("comboTintColor") },
        "spacing": px(size * -0.03),
        "shadow": { "y": px(size * 0.09), "blur": 0, "alpha": 70 },
        "glow": { "size": if glow { px(size * 0.35) } else { json!(0) }, "paint": "event", "power": 60 },
    });
    let combo = json!({
        "at": old.text("comboPos"), "room": old.text("comboLayout"), "space": old.num("comboSpace"),
        "secs": old.num("comboSec"), "size": old.num("comboSize"), "tiers": tiers, "count": count,
        "card": { "frame": {
            "on": true, "paint": old.text("comboBgColor"), "alpha": old.num("comboBg"), "radius": big_radius(0.45),
            "border": if glow { px(size * 0.07) } else { json!(0) }, "borderPaint": "event", "borderAlpha": 60,
            "sharp": [], "fit": "wide",
        } },
    });

    // The one style that had both a glowing edge and glowing names, and the one with hard shadows.
    match old.text("css") {
        css if css.contains("0 0 12px rgba(124, 77, 255") => {
            card["frame"]["glow"] = json!({ "size": 12, "paint": "#7c4dff", "power": 60 });
            card["name"]["face"]["glow"] = json!({ "size": 8, "power": 70 });
        }
        css if css.contains("0.1em 0.1em 0 #3f3f3f") => {
            for part in ["name", "text", "title"] {
                card[part]["face"]["shadow"] =
                    json!({ "x": px(size * 0.1), "y": px(size * 0.1), "blur": 0, "alpha": 100, "paint": "#3f3f3f" });
            }
        }
        _ => {}
    }

    json!({
        "colors": { "base": old.text("bgColor"), "text": old.text("color") },
        "flow": { "from": if top { "top" } else { "bottom" }, "gap": old.num("gap"), "max": old.num("max"),
                  "life": old.num("hide"), "whole": false },
        "card": card, "motion": motion(&old, size, top), "special": rules, "spot": spot, "combo": combo,
    })
}

/// Whether the look has CSS of the streamer's own, which only a page in a browser understands.
pub fn needs_a_page(look: &Value) -> bool {
    let css = look.get("css").and_then(Value::as_str).unwrap_or("").trim();
    !css.is_empty()
        && !look::builtin_styles().iter().any(|s| s.look.get("css").and_then(Value::as_str).map(str::trim) == Some(css))
}

struct Old(Value);

impl Old {
    fn get(&self, key: &str) -> Value {
        self.0.get(key).cloned().unwrap_or(Value::Null)
    }

    fn text(&self, key: &str) -> &str {
        self.0.get(key).and_then(Value::as_str).unwrap_or("")
    }

    fn num(&self, key: &str) -> f64 {
        self.0.get(key).and_then(Value::as_f64).unwrap_or(0.0)
    }

    fn on(&self, key: &str) -> bool {
        self.0.get(key).and_then(Value::as_bool).unwrap_or(false)
    }
}

/// Half pixels are as exact as anybody can see.
fn px(v: f64) -> Value {
    json!((v * 2.0).round() / 2.0)
}

fn merge_into(to: &mut Value, more: &Value) {
    if let (Some(to), Some(more)) = (to.as_object_mut(), more.as_object()) {
        to.extend(more.clone());
    }
}

/// Three strengths of a dark halo, made of several shadows in the page.
fn shadow(level: u32, color: &str, size: f64) -> Value {
    let k = (size / 20.0).clamp(0.5, 2.0);
    match level {
        1 => json!({ "x": 0, "y": 1, "blur": 3, "spread": px(0.5 * k), "alpha": 90, "paint": color }),
        2 => json!({ "x": 0, "y": 0, "blur": 2, "spread": px(k), "alpha": 100, "paint": color }),
        3 => json!({ "x": 0, "y": 1, "blur": 3, "spread": px(2.0 * k), "alpha": 100, "paint": color }),
        _ => json!({ "alpha": 0 }),
    }
}

fn motion(old: &Old, size: f64, top: bool) -> Value {
    let slow = match old.text("animSpeed") {
        "fast" => 0.6,
        "slow" => 1.7,
        _ => 1.0,
    };
    let ms = |v: f64| json!((v * slow / 10.0).round() * 10.0);
    let arrive = match old.text("anim") {
        "none" => {
            let at_once = json!({ "ms": 0, "y": 0 });
            return json!({ "arrive": at_once, "leave": at_once, "shift": 0 });
        }
        "fade" => json!({ "ms": ms(650.0), "y": 0, "ease": "soft" }),
        "left" => json!({ "ms": ms(560.0), "x": format!("-W-{}", size * 2.0), "y": 0, "alpha": 100, "ease": "back" }),
        "right" => json!({ "ms": ms(620.0), "x": "W", "y": 0, "alpha": 100, "ease": "back" }),
        "pop" => json!({ "ms": ms(480.0), "y": 0, "scale": 20, "ease": "back" }),
        "fly" => json!({ "ms": ms(760.0), "x": "w*0.3", "y": "-h*2.6", "turn": -11, "scale": 160, "ease": "back" }),
        "type" => json!({ "unit": "letter", "what": "text", "ms": 10, "each": ms(32.0), "y": 0, "ease": "linear" }),
        _ => json!({ "ms": ms(420.0), "y": if top { "-h*1.2" } else { "h*1.2" }, "scale": 96, "ease": "soft" }),
    };
    json!({ "arrive": arrive, "leave": { "ms": 180, "y": 0 }, "shift": ms(320.0), "shiftEase": "soft" })
}

/// The first built-in styles, by their ids: scenes refer to them for ever.
pub fn first_styles() -> Map<String, Value> {
    look::builtin_styles().into_iter().map(|s| (s.id.to_string(), from_look(&s.look))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::{Align, Design, Fit, FlowKind, Ink, Node, Paint, Part, Plan, Side, StripeSide};

    fn design(look: Value) -> Design {
        let written = from_look(&look);
        let d = Design::read(&written);
        // Nothing was misspelt or out of range: what was written is what was read.
        let full = d.write_full();
        same(&written, &full, "");
        d
    }

    /// Every value of `a` stands in `b` too.
    fn same(a: &Value, b: &Value, at: &str) {
        match (a, b) {
            (Value::Object(a), Value::Object(b)) => {
                for (k, v) in a {
                    let there = b.get(k).unwrap_or_else(|| panic!("no such setting: {at}.{k}"));
                    // Changes of a card hold only what differs from it.
                    same(v, there, &format!("{at}.{k}"));
                }
            }
            (Value::Array(a), Value::Array(b)) if a.len() == b.len() => {
                a.iter().zip(b).for_each(|(a, b)| same(a, b, at));
            }
            (Value::Number(a), Value::Number(b)) => {
                assert!((a.as_f64().unwrap() - b.as_f64().unwrap()).abs() < 0.01, "{at}: {a} {b}");
            }
            _ => assert_eq!(a, b, "{at}"),
        }
    }

    #[test]
    fn every_first_style_becomes_a_design() {
        let all = first_styles();
        assert_eq!(all.len(), 11);
        for s in look::builtin_styles() {
            design(s.look);
        }
        let of = |id: &str| Design::read(&all[id]);
        let classic = of("classic");
        assert_eq!((classic.card.plan, classic.card.name_width), (Plan::Columns, 40.0));
        assert_eq!(classic.card.parts, [Part::Icon, Part::Badges, Part::Name]);
        assert_eq!(
            (classic.flow.kind, classic.flow.from, classic.flow.align),
            (FlowKind::Column, Side::Bottom, Align::Start)
        );
        assert_eq!((classic.card.frame.alpha, classic.card.frame.radius), (60.0, 8.0));
        let inline = of("inline");
        assert!(!inline.card.frame.on && inline.card.name.after == ":" && inline.card.plan == Plan::Line);
        let bubbles = of("bubbles");
        assert_eq!((bubbles.card.frame.fit, bubbles.card.frame.sharp.len()), (Fit::Hug, 1));
        let cards = of("cards");
        assert_eq!(
            (cards.card.frame.stripe, &cards.card.frame.stripe_paint),
            (StripeSide::Left, &Paint::Plain(Ink::Platform))
        );
        assert_eq!(of("terminal").card.text.face.font, "Consolas");
        assert!(of("neon").card.frame.glow.size > 0.0);
        assert_eq!(of("pixel").card.text.face.shadow.x, 2.0);
    }

    #[test]
    fn every_setting_is_carried_over() {
        let d = design(json!({
            "align": "top", "size": 40, "hide": 25, "max": 9, "avatars": true, "icons": false, "badges": false,
            "nameColor": "custom", "nameCustom": "#aabbcc", "accent": "custom", "accentColor": "#112233",
            "accentSide": "both", "accentShape": "bar", "featured": "bottom", "comboPos": "top", "comboTint": "custom",
            "comboGlow": false, "anim": "type", "animSpeed": "slow", "upper": true, "emote": 200
        }));
        assert_eq!((d.flow.from, d.flow.life, d.flow.max), (Side::Top, 25.0, 9.0));
        assert_eq!(d.card.parts, [Part::Avatar, Part::Name]);
        assert_eq!(d.card.name.face.paint, Paint::hex("#aabbcc"));
        assert_eq!((d.card.frame.stripe, d.card.frame.stripe_inset), (StripeSide::Both, true));
        assert_eq!((d.spot.at, d.combo.at), (crate::design::Place::Bottom, crate::design::Place::Top));
        assert!(!d.combo.tiers && d.card.name.face.upper && d.card.emote.size == 310.0);
        assert_eq!(d.motion.arrive.unit, crate::design::Unit::Letter);
        for anim in ["none", "fade", "slide", "left", "right", "pop", "fly", "type"] {
            for theme in ["columns", "inline", "cards", "bubbles"] {
                design(json!({ "anim": anim, "theme": theme, "bg": 0, "shadow": 3, "radius": 32, "size": 80 }));
                design(json!({ "anim": anim, "theme": theme, "size": 8, "align": "top" }));
            }
        }
    }

    #[test]
    fn only_css_of_ones_own_needs_a_page() {
        for s in look::builtin_styles() {
            assert!(!needs_a_page(&s.look), "{}", s.id);
        }
        assert!(needs_a_page(&json!({ "css": ".msg { color: red }" })));
        assert!(!needs_a_page(&json!({ "css": "  " })) && !needs_a_page(&json!({})));
    }
}
