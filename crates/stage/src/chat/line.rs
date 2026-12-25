//! One message as the drawing code needs it: filtered, sorted, its colours made readable.

use std::sync::Arc;

use streamchat_core::model::Platform;

use crate::design::{EventClass, Role};

/// A message ready to be drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// The id of the message on its platform.
    pub id: String,
    pub platform: Platform,
    /// The name to show; YouTube's `@` is there only when the streamer wants it.
    pub name: String,
    /// The same number for everything one person writes.
    pub person: u64,
    /// The colour of the name, readable on a dark background and on a light one.
    pub color: [u8; 3],
    pub color_on_light: [u8; 3],
    pub roles: Vec<Role>,
    pub badges: Vec<Badge>,
    /// The writer's picture, when the platform sends one with the message or knows how to find it.
    /// Then it is an `https://` address or the plugin's own `/avatar?…`.
    pub avatar: Option<Arc<str>>,
    pub pieces: Vec<Piece>,
    /// Whom it answers, without `@`.
    pub reply: Option<String>,
    /// The partner's channel it was written in (a shared chat).
    pub via: Option<Via>,
    pub event: Option<Event>,
    /// Twitch `/me`: the text takes the colour of the name.
    pub action: bool,
    /// "18:05"
    pub time: String,
    /// The streamer (or a word of theirs) is mentioned: the colour to mark it with.
    pub mention: Option<[u8; 3]>,
    /// The text in lower case without pictures, for rules that look for words.
    pub low: String,
    pub letters: u32,
    /// Nothing but emotes, at least one.
    pub emotes_only: bool,
    /// Mostly capitals.
    pub loud: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Badge {
    /// `moderator`, `vip`, `subscriber`…
    pub kind: String,
    /// The platform's or the channel's picture; without one the plugin draws its own mark for the
    /// kind, and a kind it does not know is not shown.
    pub picture: Option<Arc<str>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Via {
    pub name: String,
    pub picture: Option<Arc<str>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub class: EventClass,
    /// "Super Chat · 500 ₽"
    pub label: String,
    pub color: Option<[u8; 3]>,
}

impl Event {
    /// What happened and how much of it: "Super Chat" and "500 ₽". Either may be empty.
    pub fn halves(&self) -> (&str, &str) {
        if self.label.starts_with(|c: char| c.is_ascii_digit()) {
            return ("", &self.label);
        }
        self.label.rsplit_once(" · ").unwrap_or((&self.label, ""))
    }
}

#[test]
fn a_label_has_two_halves() {
    let halves = |label: &str| {
        let e = Event { class: EventClass::Paid, label: label.into(), color: None };
        let (kind, value) = e.halves();
        [kind.to_string(), value.to_string()]
    };
    assert_eq!(halves("Super Chat · 500 ₽"), ["Super Chat", "500 ₽"]);
    assert_eq!(halves("Kicks · Rage Quit · 500"), ["Kicks · Rage Quit", "500"]);
    assert_eq!(halves("100 битов"), ["", "100 битов"]);
    assert_eq!(halves("Дарит 5 подписок"), ["Дарит 5 подписок", ""]);
}

/// A piece of what was written.
#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Text(String),
    /// A swear word covered with stars.
    Stars(String),
    Picture(Picture),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    /// Where the plugin gets it: an `https://` address or one of its own (`/img/…`).
    pub url: Arc<str>,
    /// What is written instead when there is no picture; nothing for a sticker.
    pub name: String,
    /// The character an ordinary emoji stands for: shown until the picture is there.
    pub char: Option<String>,
    pub size: Size,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    /// An ordinary emoji: as high as the letters.
    Emoji,
    Emote,
    /// Stickers and gifts.
    Sticker,
}
