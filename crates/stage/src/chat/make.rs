//! From a message as the platforms send it to a [`Line`]: what is to be seen of it, if anything.

use std::sync::Arc;

use streamchat_core::model::{Badge as Mark, EventInfo, Message, Part, Platform};
use streamchat_rules::cleaner::{Clean, CleanPicture, Cleaned};

use super::filters::Filters;
use super::text::{Flagged, calm, flag_url, is_command, is_invisible, is_mark, name_key, split_flags};
use super::{Badge, Event, Line, Now, Options, Partners, Picture, Piece, Show, Size, Via, color, picture};
use crate::design::{EventClass, Role};

/// More of them would push the name away.
const BADGES: usize = 2;
/// The most important first; kinds that are not here come last.
const BADGE_ORDER: [&str; 12] = [
    "broadcaster",
    "moderator",
    "staff",
    "vip",
    "member",
    "subscriber",
    "founder",
    "verified",
    "og",
    "gifter",
    "sub_gifter",
    "bot",
];
/// Shorter messages are not called loud: "OK" and "LOL" are just words.
const LOUD_FROM: u32 = 5;

/// Everything that decides how a message is seen.
pub(super) struct View {
    pub(super) options: Options,
    pub(super) filters: Filters,
    /// Minutes the local time is ahead of UTC.
    pub(super) zone: i32,
}

/// What the filters found out about a message.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Verdict {
    /// It holds a swear word and such messages are to be hidden.
    hide: bool,
    /// It is a command that a replacement turns into something to show.
    command: bool,
}

impl Verdict {
    pub(super) fn of(cleaned: &Cleaned) -> Verdict {
        Verdict { hide: cleaned.hide, command: cleaned.command }
    }
}

impl View {
    pub(super) fn clean(&self, m: &Message) -> Cleaned {
        self.filters.cleaner.clean(&m.parts)
    }

    /// What happens to an event; nothing for an ordinary message.
    fn show(&self, m: &Message) -> Option<Show> {
        let event = m.event.as_ref()?;
        Some(match class(event) {
            EventClass::Paid => self.options.paid,
            EventClass::Subs | EventClass::Gifts => self.options.subs,
            EventClass::Raids => self.options.raids,
            EventClass::Rewards | EventClass::Notices => self.options.others,
        })
    }

    /// Whether viewers may see it.
    pub(super) fn allows(&self, m: &Message, verdict: Verdict) -> bool {
        self.wants(m) && !(self.options.hide_commands && !verdict.command && says_command(m)) && {
            // A donation keeps its label, without the text.
            !verdict.hide || self.show(m) == Some(Show::Special)
        }
    }

    /// Everything that does not depend on the words in it.
    fn wants(&self, m: &Message) -> bool {
        if !self.options.platforms.contains(&m.platform) || self.is_hidden_person(m) || m.cmd {
            return false;
        }
        if m.via.is_some() && self.options.partners == Partners::Hide {
            return false;
        }
        if m.spam.is_some() && self.filters.no_spam {
            return false;
        }
        match self.show(m) {
            Some(Show::Hide) => false,
            Some(Show::Plain) => !m.parts.is_empty(),
            Some(Show::Special) => true,
            None => has_something_to_see(m),
        }
    }

    fn is_hidden_person(&self, m: &Message) -> bool {
        let people = &self.options.hidden_people;
        // Who hides bots by name wants to see none; Kick marks them itself.
        !people.is_empty()
            && (people.contains(&name_key(&m.user.name)) || m.user.badges.iter().any(|b| b.kind == "bot"))
    }

    /// `spot`: for the message shown on screen. The streamer chose it, so it shows its text even if
    /// messages with swear words are hidden, with the words covered.
    pub(super) fn line(&self, m: &Message, cleaned: &Cleaned, spot: bool) -> Line {
        let event = m.event.as_ref().filter(|_| self.show(m) == Some(Show::Special));
        let silent = cleaned.hide && (event.is_some() || !spot);
        let pieces = if silent { Vec::new() } else { pieces(m.platform, &cleaned.parts) };
        let words = Words::of(&pieces);
        let (color, color_on_light) = color::readable(&m.user.color);
        Line {
            id: m.id.clone(),
            platform: m.platform,
            name: self.name(m),
            person: person(m),
            color,
            color_on_light,
            roles: roles(&m.user.badges),
            badges: badges(&m.user.badges),
            avatar: picture::of_writer(m),
            reply: m.reply.as_deref().map(|r| self.tidy(r.trim_start_matches('@'))).filter(|r| !r.is_empty()),
            via: self.via(m),
            event: event.map(|e| self.event(e)),
            action: m.action == Some(true),
            time: self.time(m.ts),
            mention: self.filters.mention(m),
            emotes_only: only_emotes(&pieces),
            loud: words.loud(),
            letters: words.letters,
            low: words.low,
            pieces,
        }
    }

    fn tidy(&self, name: &str) -> String {
        self.filters.cleaner.name(&calm(name))
    }

    fn name(&self, m: &Message) -> String {
        match m.user.name.strip_prefix('@') {
            Some(rest) if m.platform == Platform::Youtube => {
                let name = self.tidy(rest);
                if self.options.at { format!("@{name}") } else { name }
            }
            _ => self.tidy(&m.user.name),
        }
    }

    fn via(&self, m: &Message) -> Option<Via> {
        let via = m.via.as_ref().filter(|_| self.options.partners == Partners::Mark)?;
        Some(Via { name: self.tidy(via.name.as_deref().unwrap_or("")), picture: picture::clean(via.avatar.as_deref()) })
    }

    fn event(&self, e: &EventInfo) -> Event {
        Event { class: class(e), label: self.tidy(&e.label), color: e.color.as_deref().and_then(color::parse) }
    }

    fn time(&self, ts: u64) -> String {
        let minutes = (ts / 60_000) as i64 + i64::from(self.zone);
        let of_day = minutes.rem_euclid(24 * 60);
        format!("{:02}:{:02}", of_day / 60, of_day % 60)
    }
}

fn class(event: &EventInfo) -> EventClass {
    match event.kind.as_str() {
        _ if event.gift => EventClass::Gifts,
        "superchat" | "bits" => EventClass::Paid,
        "sub" | "member" => EventClass::Subs,
        "raid" => EventClass::Raids,
        "reward" => EventClass::Rewards,
        _ => EventClass::Notices,
    }
}

fn says_command(m: &Message) -> bool {
    m.event.is_none() && matches!(m.parts.first(), Some(Part::Text { v }) if is_command(v))
}

/// Messages of nothing but invisible characters would take an empty line.
fn has_something_to_see(m: &Message) -> bool {
    m.parts.iter().any(|p| match p {
        Part::Text { v } => !v.chars().all(is_invisible),
        Part::Emote(_) => true,
    })
}

/// The same number for the same person, also after a restart.
fn person(m: &Message) -> u64 {
    let id = m.user.id.as_deref().filter(|id| !id.is_empty());
    let who = id.map_or_else(|| format!("@{}", name_key(&m.user.name)), str::to_string);
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in m.platform.as_str().bytes().chain(*b":").chain(who.bytes()) {
        hash = (hash ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn roles(badges: &[Mark]) -> Vec<Role> {
    let mut roles = Vec::new();
    for b in badges {
        let role = match b.kind.as_str() {
            "broadcaster" => Role::Streamer,
            "moderator" => Role::Moderator,
            "vip" => Role::Vip,
            "subscriber" | "member" | "founder" => Role::Subscriber,
            "artist" => Role::Artist,
            "bot" => Role::Bot,
            _ => continue,
        };
        if !roles.contains(&role) {
            roles.push(role);
        }
    }
    if roles.is_empty() {
        roles.push(Role::Viewer);
    }
    roles
}

fn badges(all: &[Mark]) -> Vec<Badge> {
    let rank = |b: &&Mark| BADGE_ORDER.iter().position(|kind| *kind == b.kind).unwrap_or(BADGE_ORDER.len());
    let mut sorted: Vec<&Mark> = all.iter().collect();
    sorted.sort_by_key(rank);
    sorted
        .into_iter()
        .take(BADGES)
        .map(|b| Badge { kind: b.kind.clone(), picture: picture::clean(b.url.as_deref()) })
        .collect()
}

fn pieces(platform: Platform, parts: &[Clean]) -> Vec<Piece> {
    let mut out = Vec::with_capacity(parts.len());
    for part in parts {
        match part {
            // YouTube sends flags as pictures already.
            Clean::Text(text) if platform != Platform::Youtube => {
                out.extend(split_flags(text).into_iter().filter_map(|f| match f {
                    Flagged::Text(t) => written(t),
                    Flagged::Flag(f) => Some(Piece::Picture(flag(f))),
                }));
            }
            Clean::Text(text) => out.extend(written(text)),
            Clean::Stars { shown, .. } => out.push(Piece::Stars(shown.clone())),
            Clean::Picture(p) => out.extend(pictured(platform, p)),
        }
    }
    out
}

fn written(text: &str) -> Option<Piece> {
    (!text.is_empty()).then(|| Piece::Text(calm(text)))
}

fn flag(flag: &str) -> Picture {
    Picture { url: flag_url(flag).into(), name: flag.to_string(), char: Some(flag.to_string()), size: Size::Emoji }
}

/// The picture, or what is written instead of one that cannot be loaded from anywhere.
fn pictured(platform: Platform, p: &CleanPicture) -> Option<Piece> {
    let own = p.instead_of.is_none() && !p.covers;
    let char = p.char.as_deref().filter(|c| own && !c.is_empty());
    let size = size(platform, p, own);
    // A sticker has no name anybody would want to read.
    let name = if size == Size::Sticker { "" } else { char.unwrap_or(&p.name) };
    if !picture::is_https(&p.url) && !picture::is_file(&p.url) {
        return written(name);
    }
    Some(Piece::Picture(Picture {
        url: p.url.clone(),
        name: name.to_string(),
        char: char.filter(|_| p.emoji == Some(true)).map(str::to_string),
        size,
    }))
}

/// YouTube draws ordinary emoji as pictures, too, and does not always say so. Emotes of the
/// channel (`:_name:`) and of 7TV and the like are not emoji.
fn size(platform: Platform, p: &CleanPicture, own: bool) -> Size {
    if p.big {
        return Size::Sticker;
    }
    let looks_like_one = platform == Platform::Youtube
        && own
        && p.emoji.is_none()
        && !p.name.starts_with(":_")
        && picture::from_google(&p.url);
    if p.emoji == Some(true) || looks_like_one { Size::Emoji } else { Size::Emote }
}

/// The emotes and emoji of a message, for effects. Not what covers a swear word.
pub(super) fn emotes(platform: Platform, cleaned: &Cleaned) -> impl Iterator<Item = Picture> + '_ {
    let shown = if cleaned.hide { &[][..] } else { &cleaned.parts[..] };
    shown.iter().filter_map(move |part| match part {
        Clean::Picture(p) if !p.covers && !p.big => match pictured(platform, p) {
            Some(Piece::Picture(picture)) => Some(picture),
            _ => None,
        },
        _ => None,
    })
}

fn only_emotes(pieces: &[Piece]) -> bool {
    let mut seen = pieces.iter().filter(|p| !matches!(p, Piece::Text(t) if t.trim().is_empty())).peekable();
    seen.peek().is_some() && seen.all(|p| matches!(p, Piece::Picture(p) if p.size != Size::Emoji))
}

/// What the rules for special messages ask about a text.
#[derive(Default)]
struct Words {
    low: String,
    letters: u32,
    capitals: u32,
    small: u32,
}

impl Words {
    fn of(pieces: &[Piece]) -> Words {
        let mut words = Words::default();
        for piece in pieces {
            match piece {
                Piece::Text(text) => words.read(text),
                // It separates the words around it.
                Piece::Stars(_) | Piece::Picture(_) => words.low.push(' '),
            }
        }
        words
    }

    fn read(&mut self, text: &str) {
        self.low.push_str(&text.to_lowercase());
        for c in text.chars() {
            self.letters += u32::from(!is_invisible(c) && !is_mark(c));
            self.capitals += u32::from(c.is_uppercase());
            self.small += u32::from(c.is_lowercase());
        }
    }

    /// At least seven letters of ten are capitals.
    fn loud(&self) -> bool {
        let both = self.capitals + self.small;
        both >= LOUD_FROM && self.capitals * 10 >= both * 7
    }
}

/// Fills in what a sample may leave out, and makes sure that nobody takes it for a real message.
pub(super) fn sample(mut m: Message, number: usize, now: Now) -> Arc<Message> {
    if m.id.is_empty() {
        m.id = format!("sample:{number}");
    }
    if m.ts == 0 {
        m.ts = now.max(0.0) as u64;
    }
    m.test = true;
    Arc::new(m)
}
