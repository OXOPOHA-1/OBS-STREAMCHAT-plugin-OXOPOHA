//! Which look every overlay gets.
//!
//! Styles are named looks (built-in or saved by the user). A chat source in OBS refers to a style
//! by id; an overlay page opened by address may name a style too. This module resolves all of
//! that into the settings object each overlay receives, and keeps the hub current when a style,
//! a source or a global setting changes.

use std::collections::HashMap;

use parking_lot::Mutex;
use serde_json::{Value, json};
use streamchat_core::hub::Hub;
use streamchat_core::look::{self, Style};
use streamchat_core::t;

use crate::config::{Config, ConfigStore, clean_style};

const MAX_STYLES: usize = 50;

/// Why a style change was refused. The text is ready to show.
#[derive(Debug, PartialEq, Eq)]
pub struct StyleError(pub String);

/// The hub "view" name under which a style's look is published for pages that ask for it by id.
pub fn style_view(style_id: &str) -> String {
    format!("style:{style_id}")
}

pub struct Styles {
    /// Chat sources registered by the host: source id → its own style id, or `None` to follow
    /// the style in use (the plugin's default style).
    /// Every chat source: its own style (`None`: the one in use) and its text size in percent.
    sources: Mutex<HashMap<String, SourceView>>,
}

/// What one chat source asked for: its own style (`None`: the one in use), its text size in
/// percent and what it shows (`all`, `chat`, `cards`).
struct SourceView {
    style: Option<String>,
    zoom: u32,
    parts: &'static str,
}

impl SourceView {
    /// The look its page gets: the style's, plus the source's own keys, which the page applies
    /// on top (`zoom` scales the text, `parts` picks what is drawn).
    fn look(&self, config: &Config) -> Value {
        let mut settings = Styles::effective(config, self.style.as_deref().unwrap_or(&config.default_style));
        settings["zoom"] = json!(self.zoom);
        settings["parts"] = json!(self.parts);
        settings
    }
}

impl Default for Styles {
    fn default() -> Self {
        Styles::new()
    }
}

impl Styles {
    pub fn new() -> Styles {
        Styles { sources: Mutex::new(HashMap::new()) }
    }

    /// Built-in styles (names translated) followed by the saved ones.
    pub fn all(config: &Config) -> Vec<Style> {
        let mut out: Vec<Style> = look::builtin_styles()
            .into_iter()
            .map(|mut s| {
                s.name = streamchat_core::i18n::t(&s.name);
                s
            })
            .collect();
        out.extend(config.styles.iter().cloned());
        out
    }

    fn look_of(config: &Config, style_id: &str) -> Value {
        Styles::all(config)
            .into_iter()
            .find(|s| s.id == style_id)
            .or_else(|| Styles::all(config).into_iter().find(|s| s.id == config.default_style))
            .map(|s| s.look)
            .unwrap_or_else(look::defaults)
    }

    /// A look plus the global keys every overlay needs.
    fn effective(config: &Config, style_id: &str) -> Value {
        let mut settings = Styles::look_of(config, style_id);
        // The chat settings are the same for every chat, whatever its style says.
        for (key, value) in &config.chat {
            settings[key.as_str()] = value.clone();
        }
        settings["bots"] = json!(config.hidden_users);
        settings["featuredSec"] = json!(config.featured_sec);
        settings["featuredOn"] = json!(config.featured_on);
        settings
    }

    /// Publishes every look to the hub. Call after anything that can change what an overlay shows.
    pub fn publish(&self, config: &Config, hub: &Hub) {
        hub.set_featured_secs(config.featured_sec);
        hub.set_settings(Styles::effective(config, &config.default_style), None);
        for style in Styles::all(config) {
            hub.set_view(&style_view(&style.id), Styles::effective(config, &style.id));
        }
        for (source, view) in self.sources.lock().iter() {
            hub.set_view(source, view.look(config));
        }
    }

    /// A chat source appeared or changed its settings (`{"style": "<id>"}`; an empty or missing
    /// id follows the style in use).
    pub fn set_source(&self, source: &str, settings: &Value, config: &Config, hub: &Hub) {
        let own =
            settings.get("style").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        let view = SourceView {
            style: own,
            zoom: streamchat_core::clamp_zoom(settings.get("zoom").and_then(Value::as_i64).unwrap_or(0)),
            parts: streamchat_core::clean_parts(settings.get("parts").and_then(Value::as_str).unwrap_or_default()),
        };
        hub.set_view(source, view.look(config));
        self.sources.lock().insert(source.to_string(), view);
    }

    pub fn drop_source(&self, source: &str, hub: &Hub) {
        self.sources.lock().remove(source);
        hub.drop_view(source);
    }

    pub fn source_count(&self) -> usize {
        self.sources.lock().len()
    }

    /// The payload of the `styles` event and of `GET /api/styles` (without the schema).
    pub fn listing(config: &Config) -> Value {
        json!({ "styles": Styles::all(config), "defaultStyle": config.default_style })
    }

    /// Creates or updates a saved style. A missing or built-in `id` creates a new one.
    pub fn save(store: &ConfigStore, id: Option<&str>, name: &str, look_in: &Value) -> Result<Style, StyleError> {
        store.update(|config| {
            let existing = id.and_then(|id| config.styles.iter().position(|s| s.id == id));
            match existing {
                Some(i) => {
                    let base = config.styles[i].look.clone();
                    let style = clean_style(&config.styles[i].id, name, look_in, Some(&base))
                        .ok_or_else(|| StyleError(t!("Style.Err.Name")))?;
                    config.styles[i] = style.clone();
                    Ok(style)
                }
                None => {
                    if config.styles.len() >= MAX_STYLES {
                        return Err(StyleError(t!("Style.Err.TooMany", n = MAX_STYLES)));
                    }
                    // A new style starts from the one it was made from, when that is known.
                    let base = id.map(|id| Styles::look_of(config, id));
                    let new_id = (1u32..)
                        .map(|n| format!("u_{:x}{n:x}", std::process::id()))
                        .find(|candidate| !config.styles.iter().any(|s| s.id == *candidate))
                        .unwrap_or_default();
                    let style = clean_style(&new_id, name, look_in, base.as_ref())
                        .ok_or_else(|| StyleError(t!("Style.Err.Name")))?;
                    config.styles.push(style.clone());
                    Ok(style)
                }
            }
        })
    }

    pub fn remove(store: &ConfigStore, id: &str) -> Result<(), StyleError> {
        if look::builtin_styles().iter().any(|s| s.id == id) {
            return Err(StyleError(t!("Style.Err.Builtin")));
        }
        store.update(|config| {
            let before = config.styles.len();
            config.styles.retain(|s| s.id != id);
            if config.styles.len() == before {
                return Err(StyleError(t!("Style.Err.Unknown")));
            }
            if config.default_style == id {
                config.default_style = look::DEFAULT_STYLE.into();
            }
            Ok(())
        })
    }

    pub fn set_default(store: &ConfigStore, id: &str) -> Result<(), StyleError> {
        store.update(|config| {
            if !Styles::all(config).iter().any(|s| s.id == id) {
                return Err(StyleError(t!("Style.Err.Unknown")));
            }
            config.default_style = id.to_string();
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use streamchat_core::clock::ManualClock;
    use streamchat_core::hub::{ClientInfo, ClientKind};

    fn store(tag: &str) -> (Arc<ConfigStore>, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("streamchat-styles-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        (ConfigStore::load(&dir).0, dir)
    }

    fn first_settings(hub: &Hub, info: ClientInfo) -> Value {
        let mut sub = hub.subscribe(info);
        let frame = sub.try_recv().unwrap();
        let data = frame.split("data: ").nth(1).unwrap().trim_end();
        serde_json::from_str::<Value>(data).unwrap()["settings"].clone()
    }

    #[tokio::test]
    async fn sources_follow_their_style_and_global_keys() {
        crate::register_locales();
        let (store, dir) = store("follow");
        let hub = Hub::new(tokio::runtime::Handle::current(), ManualClock::new(1));
        let styles = Styles::new();
        styles.publish(&store.get(), &hub);
        styles.set_source("src-1", &json!({ "style": "bubbles" }), &store.get(), &hub);

        let overlay = |view: Option<&str>| ClientInfo {
            kind: ClientKind::Overlay,
            view: view.map(str::to_string),
            ..Default::default()
        };
        assert_eq!(first_settings(&hub, overlay(Some("src-1")))["theme"], "bubbles");
        assert_eq!(first_settings(&hub, overlay(Some("style:terminal")))["font"], "Consolas");
        let plain = first_settings(&hub, overlay(None));
        assert_eq!(plain["theme"], "columns");
        assert_eq!(plain["featuredSec"], 15);
        assert!(plain["bots"].as_str().unwrap().contains("nightbot"));

        // A saved style, made the default, with a global setting changed.
        let mine = Styles::save(&store, Some("bubbles"), "Mine", &json!({ "size": 33 })).unwrap();
        assert!(mine.id.starts_with("u_"));
        assert_eq!(mine.look["theme"], "bubbles", "a new style starts from the one it was made from");
        Styles::set_default(&store, &mine.id).unwrap();
        store.update(|c| c.featured_sec = 40);
        styles.publish(&store.get(), &hub);
        let plain = first_settings(&hub, overlay(None));
        assert_eq!((plain["size"].as_i64(), plain["featuredSec"].as_i64()), (Some(33), Some(40)));

        // Removing it sends everything back to the default style.
        assert!(Styles::remove(&store, "classic").is_err());
        Styles::remove(&store, &mine.id).unwrap();
        assert_eq!(store.get().default_style, look::DEFAULT_STYLE);
        assert!(Styles::save(&store, None, "  ", &json!({})).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
