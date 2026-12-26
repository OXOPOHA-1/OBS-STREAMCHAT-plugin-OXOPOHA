//! What a page has changed for itself, and how a chat with these settings is drawn.

use std::sync::Arc;

use serde_json::{Map, Value, json};
use streamchat_core::look;
use streamchat_stage::Parts;
use streamchat_stage::design::{Design, Marks, Node, Part, old};

use crate::config::Config;
use crate::styles::{self, Styles};

/// What a page has changed for itself.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Own {
    /// The size of the text in percent.
    pub zoom: Option<f64>,
    pub parts: Option<String>,
    pub options: Map<String, Value>,
    pub design: Option<Value>,
}

impl Own {
    /// The settings of a view with these changes. `look`: see [`old_look`].
    pub fn over(&self, settings: &Value, look: impl FnOnce() -> Option<Value>) -> Value {
        let mut all = settings.as_object().cloned().unwrap_or_default();
        self.restyle(&mut all, look);
        // CSS never comes from a page: it could have been opened by anybody.
        all.extend(self.options.iter().filter(|(key, _)| *key != "css").map(|(k, v)| (k.clone(), v.clone())));
        if let Some(zoom) = self.zoom {
            all.insert("zoom".into(), json!(zoom));
        }
        if let Some(parts) = &self.parts {
            all.insert("parts".into(), json!(parts));
        }
        if let Some(design) = &self.design {
            all.insert("design".into(), design.clone());
        }
        Value::Object(all)
    }

    /// The address of a page may say how its chat is to look, in the words of the first versions. A design knows
    /// only a few of them.
    fn restyle(&self, all: &mut Map<String, Value>, look: impl FnOnce() -> Option<Value>) {
        let Some(design) = all.get_mut("design") else { return };
        let is_look = |key: &String| look::field(key).is_some_and(|field| field.group != look::CHAT_GROUP);
        if self.options.keys().any(is_look)
            && let Some(Value::Object(look)) = look()
        {
            all.remove("design");
            for (key, value) in look {
                all.entry(key).or_insert(value);
            }
        } else if look::MOVED.iter().any(|key| self.options.contains_key(*key)) {
            *design = moved(design, &self.options);
        }
    }
}

/// The design with those settings that all chats had together before there were designs.
fn moved(design: &Value, options: &Map<String, Value>) -> Value {
    let mut design = Design::read(design);
    for (key, value) in look::moved_settings(&json!(options)) {
        if !options.contains_key(&key) {
            continue;
        }
        let (number, on) = (value.as_f64().unwrap_or_default() as f32, value.as_bool().unwrap_or_default());
        let parts = &mut design.card.parts;
        match key.as_str() {
            "max" => design.flow.max = number,
            "hide" => design.flow.life = number,
            "icons" => {
                switch(parts, Part::Icon, on);
                design.card.marks = if on { Marks::Always } else { Marks::Auto };
            }
            "badges" => switch(parts, Part::Badges, on),
            "avatars" => switch(parts, Part::Avatar, on),
            _ => {}
        }
    }
    design.write()
}

/// Adds something to what stands around the name, or takes it away.
fn switch(parts: &mut Vec<Part>, part: Part, on: bool) {
    if !on {
        parts.retain(|p| *p != part);
    } else if !parts.contains(&part) {
        let name = parts.iter().position(|p| *p == Part::Name).unwrap_or(parts.len());
        parts.insert(if part == Part::Avatar { 0 } else { name }, part);
    }
}

/// The look that an address changes in the words of the first versions: that of a style from their time, or the
/// ordinary one if no style is named. A newer style does not know these words.
pub fn old_look(config: &Config, view: Option<&str>) -> Option<Value> {
    let style = match view {
        Some(view) => styles::from_scene(config, view.strip_prefix("style:")?),
        None => Styles::in_use(config),
    };
    let own = config.styles.iter().find(|own| own.id == style && own.design.is_none());
    own.map(|own| own.whole_look(&config.chat))
        .or_else(|| look::builtin_look(&style))
        .or_else(|| view.is_none().then(|| json!({})))
}

/// How a chat with these settings is drawn: its design, the size of its text and the parts of it that are
/// shown. The show reads the settings of a view in the same way.
pub fn drawn(settings: &Value) -> (Arc<Design>, f32, Parts) {
    let own = &settings["design"];
    let design = if own.is_object() { Design::read(own) } else { Design::read(&old::from_look(settings)) };
    let zoom = settings["zoom"].as_f64().filter(|z| *z > 0.0).unwrap_or(100.0).clamp(50.0, 300.0) as f32 / 100.0;
    let parts = match settings["parts"].as_str() {
        Some("chat") => Parts::Chat,
        Some("cards") => Parts::Cards,
        Some("spot") => Parts::Spot,
        _ => Parts::All,
    };
    (Arc::new(design), zoom, parts)
}

/// Whether only the page of the first versions can show a chat with these settings: its style has CSS.
pub fn needs_a_page(settings: &Value) -> bool {
    !settings["design"].is_object() && old::needs_a_page(settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(options: Value) -> Own {
        Own { options: options.as_object().unwrap().clone(), ..Own::default() }
    }

    #[test]
    fn a_page_changes_only_what_it_says() {
        let settings = json!({ "design": { "v": 1 }, "p": "twitch", "zoom": 120, "bots": "a" });
        assert_eq!(Own::default().over(&settings, || None), settings);
        let mut own = Own { zoom: Some(150.0), parts: Some("chat".into()), ..with(json!({ "p": "kick" })) };
        let all = own.over(&settings, || None);
        assert_eq!(all, json!({ "design": { "v": 1 }, "p": "kick", "zoom": 150.0, "parts": "chat", "bots": "a" }));
        assert_eq!((drawn(&all).1, drawn(&all).2), (1.5, Parts::Chat));
        own.design = Some(json!({ "card": {} }));
        assert_eq!(own.over(&settings, || None)["design"], json!({ "card": {} }));
        // Whatever the view says, it is no reason to fall over.
        assert_eq!(own.over(&Value::Null, || None)["parts"], "chat");
    }

    #[test]
    fn an_address_in_the_words_of_the_first_versions_still_means_the_same() {
        let settings = json!({ "design": { "v": 1 }, "p": "twitch" });
        let own = with(json!({ "size": "30", "css": "body { display: none }" }));
        assert_eq!(own.over(&settings, || Some(json!({}))), json!({ "size": "30", "p": "twitch" }));
        // What it does not say is as in the style, and what is the same for all chats is not a matter of style.
        let bubbles = || look::builtin_look("bubbles");
        let all = own.over(&settings, bubbles);
        assert_eq!(
            (&all["theme"], &all["size"], &all["p"], all.get("design")),
            (&json!("bubbles"), &json!("30"), &json!("twitch"), None)
        );
        assert_eq!(drawn(&all).0.card.text.face.size, 30.0);
        // A design that knows nothing of such words stays as it is.
        assert_eq!(own.over(&settings, || None)["design"], json!({ "v": 1 }));
        // The page itself is not asked for its look when it says nothing about it.
        with(json!({ "p": "kick" })).over(&settings, || panic!("not needed"));
    }

    #[test]
    fn settings_that_every_design_has_for_itself_reach_it_from_an_address() {
        let settings = json!({ "design": { "flow": { "gap": 9 } } });
        let own = with(json!({ "hide": "25", "max": "7", "icons": "0", "avatars": "1" }));
        let (design, ..) = drawn(&own.over(&settings, || None));
        assert_eq!((design.flow.life, design.flow.max, design.flow.gap), (25.0, 7.0, 9.0));
        assert_eq!(design.card.parts, [Part::Avatar, Part::Badges, Part::Name]);
        let (design, ..) = drawn(&with(json!({ "badges": "0" })).over(&settings, || None));
        assert_eq!((design.flow.life, &design.card.parts[..]), (0.0, &[Part::Icon, Part::Name][..]));
        let mut parts = vec![Part::Name];
        switch(&mut parts, Part::Badges, true);
        switch(&mut parts, Part::Icon, true);
        assert_eq!(parts, [Part::Badges, Part::Icon, Part::Name]);
    }

    #[test]
    fn the_look_behind_an_address() {
        let mut config = Config::default();
        let own = |id: &str, look: Value| styles::Style { id: id.into(), look: Some(look), ..Default::default() };
        config.styles.push(own("u_old", json!({ "theme": "cards", "size": 33 })));
        config.styles.push(styles::Style { id: "u_new".into(), design: Some(json!({})), ..Default::default() });
        config.default_style = "plates".into();
        let theme = |view: Option<&str>| old_look(&config, view).map(|look| look["theme"].clone());
        assert_eq!(theme(Some("style:bubbles")), Some(json!("bubbles")));
        assert_eq!(theme(Some("style:bubbles/")), Some(json!("bubbles")));
        assert_eq!(old_look(&config, Some("style:u_old")).unwrap()["size"], 33);
        // Styles of today, a source in OBS, and nobody at all.
        for newer in ["style:u_new", "style:plates", "style:plates/rose", "1c3f9a2e", "style:nobody"] {
            assert_eq!(theme(Some(newer)), None, "{newer}");
        }
        // No style is named: the one in use, or the look everybody had at first.
        assert_eq!(old_look(&config, None), Some(json!({})));
        config.default_style = "neon".into();
        assert_eq!(old_look(&config, None), look::builtin_look("neon"));
    }
}
