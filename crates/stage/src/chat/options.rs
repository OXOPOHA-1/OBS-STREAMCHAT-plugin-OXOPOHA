//! What the streamer wants to have on stream at all.

use std::collections::HashSet;

use serde_json::Value;
use streamchat_core::look;
use streamchat_core::model::Platform;

use super::text::name_key;

/// What happens to a kind of event: donations, subscriptions, raids…
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Show {
    /// With its label.
    Special,
    /// Like any other message.
    Plain,
    Hide,
}

/// What happens to messages from a partner's channel in a shared chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Partners {
    /// Shown with a mark of that channel.
    Mark,
    Plain,
    Hide,
}

/// The settings of "Chat on stream".
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    pub platforms: Vec<Platform>,
    pub hide_commands: bool,
    pub partners: Partners,
    pub paid: Show,
    pub subs: Show,
    pub raids: Show,
    pub others: Show,
    /// YouTube names keep their `@`.
    pub at: bool,
    /// People (bots, mostly) who are never on stream, as [`name_key`] writes them.
    pub hidden_people: HashSet<String>,
    /// Messages can be shown on screen.
    pub spot: bool,
    /// How many seconds one stays there; 0: until it is taken off. The engine keeps the time.
    pub spot_secs: f32,
}

impl Default for Options {
    fn default() -> Options {
        Options::read(&Value::Null)
    }
}

impl Options {
    /// From the settings as the pages get them; what is missing or wrong is as in a new
    /// installation.
    pub fn read(settings: &Value) -> Options {
        let known = look::sanitize(settings, None);
        let text = |key: &str| known.get(key).and_then(Value::as_str).unwrap_or("");
        let on = |key: &str| known.get(key).and_then(Value::as_bool).unwrap_or(false);
        let show = |key: &str| match text(key) {
            "hide" => Show::Hide,
            "plain" => Show::Plain,
            _ => Show::Special,
        };
        let people = settings.get("bots").and_then(Value::as_str).unwrap_or("");
        Options {
            platforms: text("p").split(',').filter_map(Platform::parse).collect(),
            hide_commands: on("nocmd"),
            partners: match text("via") {
                "hide" => Partners::Hide,
                "plain" => Partners::Plain,
                _ => Partners::Mark,
            },
            paid: show("evPaid"),
            subs: show("evSubs"),
            raids: show("evRaids"),
            others: show("evOther"),
            at: on("at"),
            hidden_people: people.split(',').map(name_key).filter(|n| !n.is_empty()).collect(),
            spot: settings.get("featuredOn").and_then(Value::as_bool).unwrap_or(true),
            spot_secs: settings.get("featuredSec").and_then(Value::as_f64).unwrap_or(15.0).clamp(0.0, 86_400.0) as f32,
        }
    }
}
