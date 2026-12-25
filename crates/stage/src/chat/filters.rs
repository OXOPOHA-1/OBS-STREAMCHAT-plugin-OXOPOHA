//! The `filters` settings as far as the chat on stream follows them.

use std::collections::HashSet;

use serde_json::Value;
use streamchat_core::model::{Message, Part};
use streamchat_rules::cleaner::{Cleaner, Mentions};

use super::color::{self, Rgb};
use super::repeats::Mode;
use super::text::name_key;

const MENTION_COLOR: Rgb = [0xff, 0xb0, 0x20];
/// The streamer's own names that are looked for.
const NAMES: usize = 50;

pub(super) struct Filters {
    pub(super) source: Value,
    /// The streamer's own names.
    pub(super) me: Vec<String>,
    pub(super) cleaner: Cleaner,
    /// Messages marked as spam are not shown.
    pub(super) no_spam: bool,
    pub(super) repeats: Mode,
    /// How long after the last one a message still counts as a repeat, ms.
    pub(super) window: f64,
    mentions: Option<Marker>,
}

/// Finds the messages to be marked as mentions.
struct Marker {
    words: Mentions,
    people: HashSet<String>,
    color: Rgb,
}

fn strings(list: Option<&Value>) -> Vec<String> {
    list.and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
}

impl Marker {
    /// Whether mentions are to be marked on stream too.
    fn wanted(settings: &Value) -> bool {
        settings["enabled"] != Value::Bool(false) && settings["overlay"] == Value::Bool(true)
    }

    fn new(settings: &Value, me: &[String]) -> Option<Marker> {
        if !Marker::wanted(settings) {
            return None;
        }
        let people = strings(settings.get("users")).iter().map(|n| name_key(n)).filter(|n| !n.is_empty()).collect();
        let color = settings.get("color").and_then(Value::as_str).and_then(color::parse).unwrap_or(MENTION_COLOR);
        Some(Marker { words: Mentions::new(&strings(settings.get("words")), me), people, color })
    }

    fn marks(&self, m: &Message) -> bool {
        // The streamer talks about themselves all the time.
        if m.is_owner() {
            return false;
        }
        if self.people.contains(&name_key(&m.user.name)) {
            return true;
        }
        let texts: Vec<&str> = m
            .parts
            .iter()
            .filter_map(|p| match p {
                Part::Text { v } => Some(v.as_str()),
                Part::Emote(_) => None,
            })
            .collect();
        let mut text = texts.join(" ");
        if let Some(whom) = &m.reply {
            text.push_str(" @");
            text.push_str(whom);
        }
        self.words.found_in(&text)
    }
}

impl Filters {
    pub(super) fn new(source: Value, me: Vec<String>) -> Filters {
        let spam = &source["antispam"];
        let window = spam["comboWindow"].as_f64().unwrap_or(30.0).clamp(5.0, 600.0);
        Filters {
            cleaner: Cleaner::new(&source),
            no_spam: spam["enabled"].as_bool().unwrap_or(false),
            repeats: spam["combo"].as_str().map_or(Mode::Show, Mode::parse),
            window: window * 1000.0,
            mentions: Marker::new(&source["highlight"], &me),
            source,
            me,
        }
    }

    /// Whether the chat looks the same with these: the names of commands and the limits of the
    /// spam filter are settings, too, and change nothing here.
    pub(super) fn same_as(&self, source: &Value, me: &[String]) -> bool {
        let old = &self.source;
        let marks = self.mentions.is_some() || Marker::wanted(&source["highlight"]);
        ["censor", "rules"].iter().all(|k| old[*k] == source[*k])
            && ["enabled", "combo", "comboWindow"].iter().all(|k| old["antispam"][*k] == source["antispam"][*k])
            && (!marks || (old["highlight"] == source["highlight"] && self.me == me))
    }

    /// The colour to mark a message with that mentions the streamer.
    pub(super) fn mention(&self, m: &Message) -> Option<Rgb> {
        self.mentions.as_ref().filter(|marker| marker.marks(m)).map(|marker| marker.color)
    }
}

/// The streamer's names as the event `me` and `init` bring them.
pub(super) fn names(list: &Value) -> Vec<String> {
    let mut names = strings(Some(list));
    names.truncate(NAMES);
    names
}
