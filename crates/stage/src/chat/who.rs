//! Whose messages a moderator's action is about.

use serde_json::Value;
use streamchat_core::model::{Message, Platform};

use super::text::name_key;

#[derive(Debug, PartialEq)]
pub(super) enum Who<'a> {
    Message(&'a str),
    /// Everything a person wrote, in one channel or in all of them.
    Person {
        platform: Platform,
        channel: Option<&'a str>,
        id: &'a str,
    },
    /// The same when only the name is known.
    Named {
        platform: Platform,
        name: String,
    },
    Channel {
        platform: Platform,
        channel: &'a str,
    },
}

fn word<'a>(data: &'a Value, key: &str) -> Option<&'a str> {
    data.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

impl<'a> Who<'a> {
    /// Of the events `del` and `hide`.
    pub(super) fn of(data: &'a Value) -> Option<Who<'a>> {
        if let Some(id) = word(data, "id") {
            return Some(Who::Message(id));
        }
        let platform = Platform::parse(word(data, "platform")?)?;
        if let Some(id) = word(data, "userId") {
            return Some(Who::Person { platform, channel: word(data, "channel"), id });
        }
        let name = name_key(word(data, "name")?);
        (!name.is_empty()).then_some(Who::Named { platform, name })
    }

    /// Of the event `clear`.
    pub(super) fn in_channel(data: &'a Value) -> Option<Who<'a>> {
        let platform = Platform::parse(word(data, "platform")?)?;
        Some(Who::Channel { platform, channel: word(data, "channel").unwrap_or("") })
    }

    pub(super) fn wrote(&self, m: &Message) -> bool {
        match self {
            Who::Message(id) => m.id == *id,
            Who::Person { platform, channel, id } => {
                m.platform == *platform && channel.is_none_or(|c| m.channel == c) && m.user.id.as_deref() == Some(*id)
            }
            Who::Named { platform, name } => m.platform == *platform && name_key(&m.user.name) == *name,
            Who::Channel { platform, channel } => m.platform == *platform && m.channel == *channel,
        }
    }
}
