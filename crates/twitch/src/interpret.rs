//! What one IRC line means: chat messages, subscription events, deletions and bans, and the
//! protocol lines the connection has to react to.
//!
//! Everything here is a pure function of the line (and of the emote book for third-party
//! emotes), so the whole vocabulary can be tested with plain strings and no network. The
//! connection in [`crate::connection`] only carries the results out.

use streamchat_core::model::normalize_parts;
use streamchat_core::services::EmoteBook;
use streamchat_core::util::name_color;
use streamchat_core::{EventInfo, Message, Part, Platform, Reason, Selector, User, Via, t, tn};

use crate::badges::badges;
use crate::emotes::split_text;
use crate::irc::{IrcLine, Tags};

/// What the line needs from the connection.
#[derive(Debug, PartialEq)]
pub enum Event {
    /// The server asked for a reply; the text is the token to echo back.
    Ping(String),
    /// The server is about to restart and wants clients to come back.
    Reconnect,
    /// The channel was joined.
    Joined,
    /// The channel's numeric id is known (so are its third-party emotes).
    RoomState { room_id: String },
    /// Twitch says the channel does not exist or is banned.
    ChannelRefused,
    /// A chat message or an event to show.
    Chat(Box<Message>),
    /// Remove messages (a deletion, a ban or a timeout).
    Remove { selector: Selector, reason: Reason },
    /// The channel's chat was cleared.
    Clear,
}

/// What building a message needs to know about the channel.
pub struct Context<'a> {
    /// The channel login.
    pub channel: &'a str,
    pub emotes: &'a dyn EmoteBook,
    /// The key of the channel's third-party emote sets, once `ROOMSTATE` gave the room id.
    pub emote_key: Option<&'a str>,
}

/// Interprets a line; `None` for everything the program does not care about.
pub fn interpret(line: &IrcLine, cx: &Context<'_>) -> Option<Event> {
    let tags = &line.tags;
    match line.command.as_str() {
        "PING" => {
            Some(Event::Ping(line.trailing.clone().filter(|t| !t.is_empty()).unwrap_or_else(|| "tmi.twitch.tv".into())))
        }
        "RECONNECT" => Some(Event::Reconnect),
        "JOIN" => Some(Event::Joined),
        "ROOMSTATE" => tags.non_empty("room-id").map(|id| Event::RoomState { room_id: id.to_string() }),
        "NOTICE" => refuses_channel(tags).then_some(Event::ChannelRefused),
        "PRIVMSG" => privmsg(line, cx).map(|m| Event::Chat(Box::new(m))),
        "USERNOTICE" => usernotice(line, cx).map(|m| Event::Chat(Box::new(m))),
        "CLEARMSG" => clear_message(tags),
        "CLEARCHAT" => Some(clear_chat(tags, cx.channel)),
        _ => None,
    }
}

/// `NOTICE` ids such as `msg_channel_suspended`; the wording is Twitch's and not documented as
/// stable, hence the substring match.
fn refuses_channel(tags: &Tags) -> bool {
    let id = tags.get("msg-id").unwrap_or("").to_ascii_lowercase();
    ["suspended", "does not exist", "banned"].iter().any(|w| id.contains(w))
}

fn clear_message(tags: &Tags) -> Option<Event> {
    let id = tags.non_empty("target-msg-id")?;
    Some(Event::Remove { selector: Selector::Id { id: format!("tw:{id}") }, reason: Reason::DELETED })
}

/// A ban or timeout of one user (`ban-duration` seconds make it a timeout), or, with nobody
/// named, a cleared chat.
fn clear_chat(tags: &Tags, channel: &str) -> Event {
    let Some(user_id) = tags.non_empty("target-user-id") else { return Event::Clear };
    let seconds = tags.get("ban-duration").and_then(|v| v.trim().parse::<f64>().ok()).unwrap_or(0.0);
    let reason = if seconds > 0.0 { Reason::timeout(seconds / 60.0) } else { Reason::BAN };
    let selector =
        Selector::User { platform: Platform::Twitch, channel: Some(channel.to_string()), user_id: user_id.to_string() };
    Event::Remove { selector, reason }
}

// ---- chat messages

/// The message id the program uses for a line: `tw:` plus the id of the original message.
///
/// In a shared chat session `id` is this room's copy of the message and `source-id` the id of the
/// original, which every combined room agrees on, so the same message arriving through two
/// rooms is recognised as one. Without a session the two are equal or `source-id` is absent.
/// `None` when the line has no `id` at all: there is nothing to dedupe or delete by.
pub fn message_id(tags: &Tags) -> Option<String> {
    let copy = tags.non_empty("id")?;
    Some(format!("tw:{}", tags.non_empty("source-id").unwrap_or(copy)))
}

/// The channel a shared-chat line was written in, when it is not this one. Only the room id is
/// known here; the name and picture are looked up by the connection.
fn via(tags: &Tags) -> Option<Via> {
    let source = tags.non_empty("source-room-id")?;
    let ours = tags.non_empty("room-id")?;
    (source != ours).then(|| Via { room: source.to_string(), name: None, avatar: None })
}

/// What a `USERNOTICE` announces. In a shared chat session an event from a partner's channel
/// arrives as `msg-id=sharedchatnotice` with the real kind in `source-msg-id` (the other tags are
/// the original's).
pub fn notice_kind(tags: &Tags) -> &str {
    match tags.get("msg-id").unwrap_or("") {
        "sharedchatnotice" => tags.get("source-msg-id").unwrap_or(""),
        kind => kind,
    }
}

/// A chat message. Without an `id` tag there is nothing to dedupe or delete by, so it is dropped.
pub fn privmsg(line: &IrcLine, cx: &Context<'_>) -> Option<Message> {
    let tags = &line.tags;
    let id = message_id(tags)?;
    let text = line.trailing.as_deref().unwrap_or("");
    let (text, action) = match text.strip_prefix("\u{1}ACTION ").and_then(|t| t.strip_suffix('\u{1}')) {
        Some(inner) => (inner, true),
        None => (text, false),
    };
    let reply = tags.non_empty("reply-parent-display-name");
    let mut parts = message_parts(text, tags, cx);
    if let (Some(name), Some(Part::Text { v })) = (reply, parts.first_mut()) {
        *v = strip_mention(v, name).to_string();
        parts = normalize_parts(parts);
    }
    let mut msg = Message::new(id, Platform::Twitch, cx.channel, user(line), parts);
    msg.via = via(tags);
    msg.action = Some(action);
    msg.reply = reply.map(str::to_string);
    if let Some(bits) = tags.non_empty("bits").and_then(|b| b.trim().parse::<u64>().ok()) {
        msg.event = Some(event("bits", tn!("Twitch.Event.Bits", bits)));
    }
    Some(msg)
}

/// Subscriptions, gifts, raids, announcements and anything else Twitch announces with a system
/// message. Unknown kinds show Twitch's own wording as a plain `notice`; with none, they are
/// skipped. An event from a partner's channel in a shared chat session is shown like the same
/// event in its own channel (see [`notice_kind`]).
pub fn usernotice(line: &IrcLine, cx: &Context<'_>) -> Option<Message> {
    let tags = &line.tags;
    let id = message_id(tags)?;
    let param = |key: &str| tags.get(&format!("msg-param-{key}")).unwrap_or("");
    let count = |key: &str| tags.count(&format!("msg-param-{key}"));
    let mut user = user(line);
    let (label, event_kind) = match notice_kind(tags) {
        "sub" => (t!("Twitch.Event.Sub"), "sub"),
        "resub" => (t!("Twitch.Event.Resub", months = count("cumulative-months")), "sub"),
        "subgift" => (gift_label(param("recipient-display-name")), "sub"),
        "submysterygift" => (tn!("Twitch.Event.GiftSubs", count("mass-gift-count")), "sub"),
        "giftpaidupgrade" | "primepaidupgrade" => (t!("Twitch.Event.Renew"), "sub"),
        "raid" => {
            if let Some(name) = tags.non_empty("msg-param-displayName") {
                user.name = name.to_string();
            }
            (tn!("Twitch.Event.Raid", count("viewerCount")), "raid")
        }
        "announcement" => (t!("Twitch.Event.Announcement"), "announce"),
        // Several streams in a row watched. Twitch's own sentence repeats the viewer's name.
        "viewermilestone" if param("category") == "watch-streak" && count("value") > 0 => {
            (tn!("Twitch.Event.WatchStreak", count("value")), "notice")
        }
        _ => (tags.non_empty("system-msg")?.to_string(), "notice"),
    };
    let text = line.trailing.as_deref().unwrap_or("");
    let parts = if text.is_empty() { Vec::new() } else { message_parts(text, tags, cx) };
    let mut msg = Message::new(id, Platform::Twitch, cx.channel, user, parts);
    msg.via = via(tags);
    let gift = matches!(notice_kind(tags), "subgift" | "submysterygift");
    msg.event = Some(EventInfo { gift, ..event(event_kind, label) });
    Some(msg)
}

fn gift_label(recipient: &str) -> String {
    if recipient.is_empty() {
        t!("Twitch.Event.GiftSubUnnamed")
    } else {
        t!("Twitch.Event.GiftSub", recipient = recipient)
    }
}

fn event(kind: &str, label: String) -> EventInfo {
    EventInfo { kind: kind.to_string(), label, ..Default::default() }
}

fn user(line: &IrcLine) -> User {
    let tags = &line.tags;
    let login = line.login();
    let name = tags.non_empty("display-name").unwrap_or(login);
    let color = match tags.non_empty("color") {
        Some(color) => color.to_string(),
        None => name_color(if login.is_empty() { name } else { login }),
    };
    User {
        id: tags.non_empty("user-id").map(str::to_string),
        name: name.to_string(),
        color,
        badges: badges(tags),
        avatar: None,
    }
}

/// Text as parts: Twitch emotes cut out and cleaned of invisible characters, then third-party
/// emotes, then adjacent text merged. A viewer can pay Bits to have the last emote shown giant.
fn message_parts(text: &str, tags: &Tags, cx: &Context<'_>) -> Vec<Part> {
    let mut parts = split_text(text, tags.get("emotes").unwrap_or(""));
    if tags.get("msg-id") == Some("gigantified-emote-message")
        && let Some(Part::Emote(emote)) = parts.iter_mut().rfind(|p| matches!(p, Part::Emote(_)))
    {
        emote.big = true;
    }
    normalize_parts(cx.emotes.apply(parts, cx.emote_key))
}

/// Removes the `@name ` Twitch puts in front of a reply's text; the name is shown as the reply
/// header instead. Compares names without regard to case.
fn strip_mention<'a>(text: &'a str, name: &str) -> &'a str {
    let Some(rest) = text.strip_prefix('@') else { return text };
    let mut chars = rest.char_indices();
    for expected in name.chars() {
        match chars.next() {
            Some((_, got)) if got == expected || got.to_lowercase().eq(expected.to_lowercase()) => {}
            _ => return text,
        }
    }
    let after = chars.next().map_or(rest.len(), |(i, _)| i);
    rest[after..].trim_start()
}
