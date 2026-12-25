//! The normalized chat message every platform connector produces and every page consumes.
//!
//! The JSON shape is a wire contract with the pages in `web/`:
//! optional fields are omitted rather than sent as `null`, exactly like the pages expect.

use serde::{Deserialize, Serialize};

fn is_false(v: &bool) -> bool {
    !*v
}

/// A chat platform.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Youtube,
    Twitch,
    Kick,
}

impl Platform {
    pub const ALL: [Platform; 3] = [Platform::Youtube, Platform::Twitch, Platform::Kick];

    pub fn as_str(self) -> &'static str {
        match self {
            Platform::Youtube => "youtube",
            Platform::Twitch => "twitch",
            Platform::Kick => "kick",
        }
    }

    pub fn parse(s: &str) -> Option<Platform> {
        Platform::ALL.into_iter().find(|p| p.as_str() == s)
    }
}

impl std::fmt::Display for Platform {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One chat item: a message or a special event (donation, subscription, raid…).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Message {
    /// Unique id with a platform prefix (`yt:`, `tw:`, `kk:`, `test:`). The dedupe key everywhere.
    pub id: String,
    pub platform: Platform,
    /// YouTube: channel title; Twitch: login; Kick: slug. Used by delete/clear selectors.
    pub channel: String,
    pub user: User,
    pub parts: Vec<Part>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<EventInfo>,
    /// Display name of the user being replied to, without `@`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply: Option<String>,
    /// Twitch `/me` flag; present on every Twitch chat message, absent elsewhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<bool>,
    /// Receive time, ms since the Unix epoch. `0` means "not set yet": the hub stamps it.
    #[serde(default)]
    pub ts: u64,
    /// Hidden from the stream by the streamer ("remove from OBS"); docks still get it, dimmed.
    #[serde(default, skip_serializing_if = "is_false")]
    pub hidden: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spam: Option<Spam>,
    /// Set when the message was written in another channel's chat and arrived through a shared
    /// chat session (Twitch "Stream Together"). Pages mark such messages with that channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<Via>,
    /// Repeat key: equal for messages that say the same thing. Pages use it to fold repeats into
    /// one row with a counter. Absent for events, commands and test messages.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rk: Option<String>,
    /// A moderator command (`!замена …`): overlays hide it, docks label it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub cmd: bool,
    /// Demo message from the "Test" button: never deduped, never kept in history.
    #[serde(default, skip_serializing_if = "is_false")]
    pub test: bool,
    /// Which watched channel it was read in: `twitch:<login>`, `kick:<slug>`,
    /// `youtube:<channel id>`. `channel` cannot tell, on YouTube it is a title that others may
    /// carry too. Pages do not get it.
    #[serde(skip)]
    pub source: String,
}

impl Message {
    /// A plain message with no optional fields set.
    pub fn new(
        id: impl Into<String>,
        platform: Platform,
        channel: impl Into<String>,
        user: User,
        parts: Vec<Part>,
    ) -> Self {
        Message {
            id: id.into(),
            platform,
            channel: channel.into(),
            user,
            parts,
            event: None,
            reply: None,
            action: None,
            ts: 0,
            hidden: false,
            spam: None,
            via: None,
            rk: None,
            cmd: false,
            test: false,
            source: String::new(),
        }
    }

    /// The message text with emotes written as their names (what a moderator command sees).
    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        for p in &self.parts {
            match p {
                Part::Text { v } => out.push_str(v),
                Part::Emote(e) => out.push_str(e.char.as_deref().unwrap_or(&e.name)),
            }
        }
        out
    }

    pub fn is_mod(&self) -> bool {
        self.user.badges.iter().any(|b| b.kind == "moderator" || b.kind == "broadcaster")
    }

    pub fn is_owner(&self) -> bool {
        self.user.badges.iter().any(|b| b.kind == "broadcaster")
    }
}

/// The channel a shared-chat message was written in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Via {
    /// The platform's id of that channel (Twitch room id). Always present.
    pub room: String,
    /// Its display name, once known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Its picture (an `https://` URL), once known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Spam {
    Repeat,
    Flood,
}

/// A piece of message content, in order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum Part {
    Text { v: String },
    Emote(Emote),
}

impl Part {
    pub fn text(v: impl Into<String>) -> Part {
        Part::Text { v: v.into() }
    }

    pub fn emote(name: impl Into<String>, url: impl Into<String>) -> Part {
        Part::Emote(Emote { name: name.into(), url: url.into(), emoji: None, char: None, big: false })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Emote {
    /// The emote code (`Kappa`, `:_laugh:`); `sticker` for YouTube Super Stickers.
    pub name: String,
    /// Absolute `https://` URL on the original CDN. Pages route it through the image proxy.
    pub url: String,
    /// YouTube only: `true` for a standard Unicode emoji drawn as an image, `false` for a custom one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emoji: Option<bool>,
    /// The literal Unicode character(s) of a standard emoji (fallback text, rule matching).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub char: Option<String>,
    /// Stickers and gifts: drawn large.
    #[serde(default, skip_serializing_if = "is_false")]
    pub big: bool,
}

/// Merges adjacent text parts and drops empty ones.
pub fn normalize_parts(parts: Vec<Part>) -> Vec<Part> {
    let mut out: Vec<Part> = Vec::with_capacity(parts.len());
    for p in parts {
        match p {
            Part::Text { v } if v.is_empty() => {}
            Part::Text { v } => match out.last_mut() {
                Some(Part::Text { v: prev }) => prev.push_str(&v),
                _ => out.push(Part::Text { v }),
            },
            other => out.push(other),
        }
    }
    out
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct User {
    /// Platform user id; absent when the platform did not send one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
    /// A CSS colour.
    pub color: String,
    #[serde(default)]
    pub badges: Vec<Badge>,
    /// The person's picture (an `https://` URL), when the platform sends it with the message
    /// (YouTube). Twitch and Kick pictures are looked up on demand (`/avatar`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Badge {
    /// `broadcaster`, `moderator`, `vip`, `subscriber`, `member`, `verified`, `founder`, `staff`,
    /// `og`, `gifter`, `bot`.
    #[serde(rename = "type")]
    pub kind: String,
    /// Tooltip, already translated.
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

impl Badge {
    pub fn new(kind: impl Into<String>, title: impl Into<String>) -> Badge {
        Badge { kind: kind.into(), title: title.into(), url: None }
    }
}

/// Marks a message as a special event. `label` is ready to show.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EventInfo {
    /// `superchat`, `member`, `bits`, `sub`, `raid`, `announce`, `reward`, `follow`, `notice`
    /// (anything else the platform announces).
    #[serde(rename = "type")]
    pub kind: String,
    pub label: String,
    /// `#rrggbb` accent, when the platform provides one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Somebody gives this to others: subscriptions and memberships.
    #[serde(default, skip_serializing_if = "is_false")]
    pub gift: bool,
}

/// Why a message disappeared (shown in docks next to the struck-through text).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reason {
    #[serde(rename = "type")]
    pub kind: ReasonKind,
    /// Timeout length, only for `timeout`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minutes: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReasonKind {
    Deleted,
    Ban,
    Timeout,
    Ai,
    Clear,
}

impl Reason {
    pub const DELETED: Reason = Reason { kind: ReasonKind::Deleted, minutes: None };
    pub const BAN: Reason = Reason { kind: ReasonKind::Ban, minutes: None };
    pub const AI: Reason = Reason { kind: ReasonKind::Ai, minutes: None };
    pub const CLEAR: Reason = Reason { kind: ReasonKind::Clear, minutes: None };

    /// A timeout of `minutes` (fractions round, at least one minute, at most a year).
    pub fn timeout(minutes: f64) -> Reason {
        let minutes = (minutes.is_finite() && minutes > 0.0).then(|| minutes.min(525_600.0).round().max(1.0) as u32);
        Reason { kind: ReasonKind::Timeout, minutes }
    }
}

/// Which messages a moderation event removes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Selector {
    /// One message.
    Id { id: String },
    /// Everything a user wrote (ban, timeout), optionally limited to one channel.
    User {
        platform: Platform,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        channel: Option<String>,
        #[serde(rename = "userId")]
        user_id: String,
    },
}

impl Selector {
    pub fn matches(&self, m: &Message) -> bool {
        match self {
            Selector::Id { id } => m.id == *id,
            Selector::User { platform, channel, user_id } => {
                m.platform == *platform
                    && channel.as_ref().is_none_or(|c| m.channel == *c)
                    && m.user.id.as_deref() == Some(user_id.as_str())
            }
        }
    }
}

/// Connection state of one channel (or a notice from the program itself), shown in docks.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub key: String,
    /// `youtube`, `twitch`, `kick` or `app`.
    pub platform: String,
    pub channel: String,
    pub state: State,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// YouTube channels: the broadcasts found.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub streams: Option<Vec<StreamInfo>>,
    /// Set by the hub.
    #[serde(default)]
    pub updated: u64,
}

impl Status {
    pub fn new(platform: &str, channel: impl Into<String>, state: State, text: impl Into<String>) -> Status {
        Status {
            key: String::new(),
            platform: platform.to_string(),
            channel: channel.into(),
            state,
            text: text.into(),
            detail: None,
            streams: None,
            updated: 0,
        }
    }

    pub fn detail(mut self, detail: impl Into<String>) -> Status {
        let d = detail.into();
        self.detail = (!d.is_empty()).then_some(d);
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Ok,
    Wait,
    Connecting,
    Error,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StreamInfo {
    pub id: String,
    pub title: String,
    pub url: String,
    pub state: State,
    pub text: String,
    #[serde(default)]
    pub upcoming: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_shape_omits_unset_fields() {
        let m = Message::new(
            "tw:1",
            Platform::Twitch,
            "chan",
            User { id: Some("7".into()), name: "Ann".into(), color: "#fff".into(), badges: vec![], avatar: None },
            vec![Part::text("hi "), Part::emote("Kappa", "https://x/k.png")],
        );
        let json = serde_json::to_string(&m).unwrap();
        assert_eq!(
            json,
            r##"{"id":"tw:1","platform":"twitch","channel":"chan","user":{"id":"7","name":"Ann","color":"#fff","badges":[]},"parts":[{"t":"text","v":"hi "},{"t":"emote","name":"Kappa","url":"https://x/k.png"}],"ts":0}"##
        );
        let back: Message = serde_json::from_str(&json).unwrap();
        assert_eq!(back, m);
    }

    #[test]
    fn parts_are_merged() {
        let parts = normalize_parts(vec![
            Part::text("a"),
            Part::text(""),
            Part::text("b"),
            Part::emote("e", "u"),
            Part::text("c"),
        ]);
        assert_eq!(parts, vec![Part::text("ab"), Part::emote("e", "u"), Part::text("c")]);
    }

    #[test]
    fn selectors() {
        let m =
            Message::new("kk:1", Platform::Kick, "slug", User { id: Some("5".into()), ..Default::default() }, vec![]);
        assert!(Selector::Id { id: "kk:1".into() }.matches(&m));
        assert!(Selector::User { platform: Platform::Kick, channel: None, user_id: "5".into() }.matches(&m));
        assert!(
            !Selector::User { platform: Platform::Kick, channel: Some("other".into()), user_id: "5".into() }
                .matches(&m)
        );
        assert_eq!(serde_json::to_string(&Reason::timeout(0.4)).unwrap(), r#"{"type":"timeout","minutes":1}"#);
    }
}
