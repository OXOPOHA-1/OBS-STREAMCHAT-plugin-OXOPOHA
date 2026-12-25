//! The messages of a preview, and their pictures.
//!
//! Who looks for a style wants to see a chat in it, so the plugin brings one along: twelve people who watch
//! a game. What they say is in `samples/ru.json`, `en.json` and `uk.json`, written for each language and not
//! translated. The pictures next to these files were drawn for the plugin; `samples/drawings` has the
//! drawings and the tools that make the pictures from them.
//!
//! Everything is as the platforms send it. A Super Chat comes from YouTube and a reward from Kick, labels
//! have the words of the connectors, and people answer only somebody on their own platform. A word that is
//! the name of an emote becomes its picture.

use std::sync::{Arc, LazyLock};
use std::time::Duration;

use axum::Router;
use axum::extract::Path;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS};
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use serde::Deserialize;
use serde_json::{Value, json};
use streamchat_core::clock::{Clock, SystemClock};
use streamchat_core::i18n::Lang;
use streamchat_core::model::{Badge, EventInfo, Message, Part, Platform, User, Via, normalize_parts};
use streamchat_core::t;
use streamchat_core::util::name_color;
use streamchat_draw::chance;

use crate::app::Shared;

/// How long a message that is put on screen stays there, in milliseconds.
const ON_SCREEN: u64 = 15_000;
/// How many messages come when everybody writes at once.
const STORM: u32 = 20;
/// How many people repeat a message with every click, and after how many clicks they repeat another one. The
/// card that counts them reaches its largest size before that.
const REPEATS: u32 = 5;
const CLICKS: u32 = 6;

// ---- people and pictures

struct Person {
    name: &'static str,
    platform: Platform,
    /// The colour this person has chosen. Nobody can on YouTube, the plugin chooses one there.
    color: Option<&'static str>,
    badge: Option<&'static str>,
    picture: &'static str,
}

impl Person {
    const fn new(name: &'static str, platform: Platform, picture: &'static str) -> Person {
        Person { name, platform, color: None, badge: None, picture }
    }

    const fn color(mut self, color: &'static str) -> Person {
        self.color = Some(color);
        self
    }

    const fn badge(mut self, kind: &'static str) -> Person {
        self.badge = Some(kind);
        self
    }

    fn picture(&self) -> String {
        format!("/sample/{}", self.picture)
    }

    fn message(&self, id: String, parts: Vec<Part>) -> Message {
        let user = User {
            id: None,
            name: self.name.into(),
            color: self.color.map_or_else(|| name_color(self.name), String::from),
            // Only panels show the title of a badge, and of the samples only the test messages get there.
            badges: self.badge.map(|kind| Badge::new(kind, "")).into_iter().collect(),
            avatar: Some(self.picture()),
        };
        let mut m = Message::new(id, self.platform, "sample", user, parts);
        m.action = (self.platform == Platform::Twitch).then_some(false);
        m.test = true;
        m
    }
}

static PEOPLE: [Person; 11] = [
    Person::new("OXOPOHA", Platform::Twitch, "oxopoha.webp").color("#daa520").badge("moderator"),
    Person::new("Kaktoos_", Platform::Twitch, "kaktoos.webp").color("#9acd32"),
    Person::new("ileacoool", Platform::Twitch, "ileacoool.webp").color("#ff69b4"),
    Person::new("Ice_Finger", Platform::Twitch, "ice-finger.webp").color("#1e90ff").badge("vip"),
    Person::new("Macksos", Platform::Kick, "macksos.webp").color("#ff9d00").badge("og"),
    Person::new("SoyGameMaestro", Platform::Kick, "soygamemaestro.webp").color("#ff5d5d"),
    Person::new("Va0ne", Platform::Kick, "va0ne.webp").color("#bc66ff"),
    Person::new("Jebochka", Platform::Kick, "jebochka.webp").color("#93ebe0").badge("subscriber"),
    Person::new("Валя в Астрале", Platform::Youtube, "valya.webp").badge("member"),
    Person::new("СЕРЁЖА МИЧУРИН", Platform::Youtube, "michurin.webp"),
    Person::new("Ярослав", Platform::Youtube, "yaroslav.webp"),
];

/// Files from `samples` that are part of the program.
macro_rules! files {
    ($($name:literal)+) => { [$(($name, include_bytes!(concat!("../samples/", $name)).as_slice())),+] };
}

type File = (&'static str, &'static [u8]);

static FACES: [File; 11] = files![
    "oxopoha.webp" "kaktoos.webp" "ileacoool.webp" "ice-finger.webp" "macksos.webp"
    "soygamemaestro.webp" "va0ne.webp" "jebochka.webp" "valya.webp" "michurin.webp" "yaroslav.webp"
];

/// Each has the name that is written in the messages.
static EMOTES: [File; 8] = files![
    "murLol.webp" "murCry.webp" "murWow.webp" "murLove.webp" "murOk.webp" "murSleep.webp" "murDance.webp"
    "murType.webp"
];

static BACKGROUNDS: [File; 4] = files!["day.webp" "night.webp" "forest.webp" "arena.webp"];

/// A picture to put behind the chat of a preview: `day`, `night`, `forest`, `arena`.
pub fn background(name: &str) -> Option<&'static [u8]> {
    named(&BACKGROUNDS, name).map(|(_, bytes)| *bytes)
}

/// A picture of the sample messages: `/sample/<name>`.
pub fn file(name: &str) -> Option<&'static [u8]> {
    FACES.iter().chain(&EMOTES).find(|(file, _)| *file == name).map(|(_, bytes)| *bytes)
}

/// The addresses of all emotes in the sample messages.
pub fn emotes() -> impl Iterator<Item = Arc<str>> + Clone {
    EMOTES.iter().map(|(file, _)| format!("/sample/{file}").into())
}

fn named(files: &'static [File], name: &str) -> Option<&'static File> {
    files.iter().find(|(file, _)| file.strip_suffix(".webp") == Some(name))
}

fn emote(name: &str) -> Option<Part> {
    named(&EMOTES, name).map(|(file, _)| Part::emote(name, format!("/sample/{file}")))
}

// ---- what they say

/// Everything that is said in one language. The newest message of a list is the last one.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Script {
    // These stand together in a preview.
    chat: Vec<Line>,
    events: Vec<Line>,
    long: Vec<Line>,
    /// Very little, for the small pictures of the gallery.
    thumb: Vec<Line>,
    // From these comes one more with every click.
    message: Vec<Line>,
    emotes: Vec<Line>,
    reply: Vec<Line>,
    subscription: Vec<Line>,
    donation: Vec<Line>,
    raid: Vec<Line>,
    reward: Vec<Line>,
    spotlight: Vec<Line>,
    storm: Vec<Line>,
    /// What many people write at the same time.
    combo: Vec<String>,
}

impl Script {
    /// By the code of a language. English for those that have no messages of their own.
    fn of(language: &str) -> &'static Script {
        static RU: LazyLock<Script> = LazyLock::new(|| read(include_str!("../samples/ru.json")));
        static UK: LazyLock<Script> = LazyLock::new(|| read(include_str!("../samples/uk.json")));
        static EN: LazyLock<Script> = LazyLock::new(|| read(include_str!("../samples/en.json")));
        match language {
            "ru" => &RU,
            "uk" => &UK,
            _ => &EN,
        }
    }
}

/// A preview without messages is better than none at all.
fn read(script: &str) -> Script {
    serde_json::from_str(script).unwrap_or_else(|e| {
        log::error!("the sample messages cannot be read: {e}");
        Script::default()
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Line {
    who: Who,
    #[serde(default)]
    says: String,
    /// Whom it answers.
    answers: Option<Who>,
    /// A partner in whose chat it was written, while Twitch shows both chats as one.
    from: Option<Who>,
    /// Written with `/me`.
    #[serde(default)]
    me: bool,
    event: Option<EventInfo>,
    /// A Super Sticker: the name of an emote, which is shown large.
    sticker: Option<String>,
}

/// One of [`PEOPLE`], by name.
#[derive(Clone, Copy, Deserialize)]
#[serde(try_from = "String")]
struct Who(&'static Person);

impl TryFrom<String> for Who {
    type Error = String;

    fn try_from(name: String) -> Result<Who, String> {
        PEOPLE.iter().find(|p| p.name == name).map(Who).ok_or_else(|| format!("nobody is called {name}"))
    }
}

impl Line {
    fn message(&self, id: String) -> Message {
        let mut parts = parts(&self.says);
        parts.extend(self.sticker.as_deref().and_then(sticker));
        let mut m = self.who.0.message(id, parts);
        m.event = self.event.clone();
        m.reply = self.answers.map(|Who(person)| person.name.into());
        m.via = self.from.map(|Who(partner)| Via {
            room: partner.name.into(),
            name: Some(partner.name.into()),
            avatar: Some(partner.picture()),
        });
        if self.me {
            m.action = Some(true);
        }
        m
    }

    fn is_only_emotes(&self) -> bool {
        !self.says.is_empty() && self.says.split(' ').all(|word| emote(word).is_some())
    }
}

fn parts(text: &str) -> Vec<Part> {
    let words = text.split_inclusive(' ').flat_map(|word| {
        let (word, space) = word.strip_suffix(' ').map_or((word, ""), |word| (word, " "));
        [emote(word).unwrap_or_else(|| Part::text(word)), Part::text(space)]
    });
    normalize_parts(words.collect())
}

fn sticker(name: &str) -> Option<Part> {
    let Part::Emote(mut emote) = emote(name)? else { return None };
    emote.name = "sticker".into();
    emote.big = true;
    Some(Part::Emote(emote))
}

// ---- for previews

/// Messages that stand together, the newest last: `chat`, `events`, `long`, `thumb`, or `none`.
pub fn messages(set: &str, lang: Lang) -> Vec<Message> {
    Script::of(lang.code()).messages(set)
}

/// What the hub would send if this happened in the chat now: `message`, `emotes`, `emoteWords` (only those among
/// words), `emoteAlone` (nothing but emotes), `reply`, `subscription`, `donation`, `raid`, `reward`, `combo`,
/// `spotlight`, `storm`.
///
/// `n` counts the clicks. Every one gives another message, so that somebody can go on clicking. Where there
/// are several events, they are meant to come one after another with a short pause between them.
pub fn one(what: &str, lang: Lang, n: u32) -> Vec<Event> {
    Script::of(lang.code()).one(what, n)
}

/// What the button "Test messages" sends to every chat, the stream included: the chat of the samples, and a raid.
/// The ids carry `now`, so every press makes new messages.
pub fn test(lang: Lang, now: u64) -> Vec<Message> {
    let script = Script::of(lang.code());
    let raid = script.events.iter().filter(|line| line.event.as_ref().is_some_and(|e| e.kind == "raid"));
    let mut list: Vec<Message> =
        script.chat.iter().chain(raid.take(1)).map(|line| line.message(String::new())).collect();
    for (i, m) in list.iter_mut().enumerate() {
        m.id = format!("test:{now}:{i}");
        m.channel = "test".into();
        for badge in &mut m.user.badges {
            badge.title = badge_title(&badge.kind);
        }
    }
    list
}

fn badge_title(kind: &str) -> String {
    match kind {
        "moderator" => t!("Rules.Demo.Badge.Moderator"),
        "subscriber" => t!("Rules.Demo.Badge.Subscriber"),
        "member" => t!("Rules.Demo.Badge.Member"),
        other => other.to_uppercase(),
    }
}

type Event = (&'static str, Value);

impl Script {
    fn messages(&self, set: &str) -> Vec<Message> {
        let (set, lines) = match set {
            "none" => return Vec::new(),
            "events" => ("events", &self.events),
            "long" => ("long", &self.long),
            "thumb" => ("thumb", &self.thumb),
            _ => ("chat", &self.chat),
        };
        lines.iter().enumerate().map(|(i, line)| line.message(format!("sample:{set}:{i}"))).collect()
    }

    /// Messages of nothing but emotes, or those with emotes among words.
    fn with_emotes(&self, alone: bool) -> Vec<&Line> {
        let more = if alone { &self.storm[..] } else { &[] };
        self.emotes.iter().chain(more).filter(|line| line.is_only_emotes() == alone).collect()
    }

    fn one(&self, what: &str, n: u32) -> Vec<Event> {
        let lines = match what {
            "storm" => return storm(&self.storm, n),
            "combo" => return combo(&self.combo, n),
            "emoteWords" | "emoteAlone" => {
                let line = turn(&self.with_emotes(what == "emoteAlone"), n).copied();
                return line.map(|line| said(&line.message(format!("sample:{what}:{n}")))).into_iter().collect();
            }
            "emotes" => &self.emotes,
            "reply" => &self.reply,
            "subscription" => &self.subscription,
            "donation" => &self.donation,
            "raid" => &self.raid,
            "reward" => &self.reward,
            "spotlight" => &self.spotlight,
            _ => &self.message,
        };
        let Some(line) = turn(lines, n) else { return Vec::new() };
        let message = line.message(format!("sample:{what}:{n}"));
        if what == "spotlight" {
            let until = SystemClock.now_ms() + ON_SCREEN;
            return vec![("feature", json!({ "current": message, "queue": 0, "until": until }))];
        }
        vec![said(&message)]
    }
}

fn said(message: &Message) -> Event {
    ("msg", json!(message))
}

/// The one whose turn it is, again and again from the beginning.
fn turn<T>(list: &[T], n: u32) -> Option<&T> {
    list.get(n as usize % list.len().max(1))
}

/// Everybody writes at once. The next click goes on where this one has ended.
fn storm(lines: &[Line], n: u32) -> Vec<Event> {
    let first = n.wrapping_mul(STORM);
    let next = |i: u32| Some(turn(lines, first.wrapping_add(i))?.message(format!("sample:storm:{n}:{i}")));
    (0..STORM).filter_map(next).map(|m| said(&m)).collect()
}

/// Several people write the same. Repeats are counted only where the streamer has asked for that, so the
/// rule comes first. Whoever has other rules as well adds this one to them.
fn combo(texts: &[String], n: u32) -> Vec<Event> {
    let Some(text) = turn(texts, n / CLICKS) else { return Vec::new() };
    let first = n.wrapping_mul(REPEATS);
    let repeat = |i: u32| {
        let person = turn(&PEOPLE, first.wrapping_add(i))?;
        Some(said(&repeated(person, format!("sample:combo:{n}:{i}"), text)))
    };
    let rule = ("filters", json!({ "filters": { "antispam": { "combo": "count" } } }));
    std::iter::once(rule).chain((0..REPEATS).filter_map(repeat)).collect()
}

/// Something that several people write, so that it can be counted. Test messages have no key and never are.
fn repeated(person: &Person, id: String, text: &str) -> Message {
    let mut m = person.message(id, parts(text));
    m.test = false;
    m.rk = streamchat_rules::repeat_key(&m);
    m
}

// ---- a chat that never ends

/// How quickly people write in a chat that never ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Rate {
    Calm,
    Busy,
    /// Everybody at once, and many of them the same.
    Flood,
}

/// What somebody may write next.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Next {
    Message,
    /// Emotes among words.
    Emotes,
    /// Nothing but emotes.
    Alone,
    Reply,
    Shout,
    Event,
    /// What others write right now as well.
    Repeat,
}

impl Rate {
    /// How often each of them comes, in percent.
    fn mix(self) -> [(Next, u32); 7] {
        let [message, emotes, alone, reply, shout, event, repeat] = match self {
            Rate::Calm => [55, 12, 10, 12, 0, 11, 0],
            Rate::Busy => [40, 10, 11, 9, 20, 6, 4],
            Rate::Flood => [4, 5, 14, 2, 38, 2, 35],
        };
        [
            (Next::Message, message),
            (Next::Emotes, emotes),
            (Next::Alone, alone),
            (Next::Reply, reply),
            (Next::Shout, shout),
            (Next::Event, event),
            (Next::Repeat, repeat),
        ]
    }

    /// The shortest and the longest pause between two messages, in seconds.
    fn pauses(self) -> [f32; 2] {
        match self {
            Rate::Calm => [0.9, 4.5],
            Rate::Busy => [0.2, 1.1],
            Rate::Flood => [0.04, 0.16],
        }
    }
}

/// The people of the samples, writing without end. It never says the same id twice, whatever rate it was told in
/// between.
#[derive(Default)]
pub struct Crowd {
    /// How many messages there were.
    said: u32,
    /// How far it is in each list.
    turns: [u32; 7],
    /// Who wrote last.
    last: Option<&'static str>,
    /// What several people write right now, and how many of them still will.
    chorus: Option<(&'static str, u32)>,
}

impl Crowd {
    /// How long after the last message the next one comes. People do not write like a clock: most of them soon after
    /// one another, and then nobody for a while.
    pub fn pause(&self, rate: Rate) -> Duration {
        let [from, to] = rate.pauses();
        Duration::from_secs_f32(from + (to - from) * chance(self.said, 31).powi(2))
    }

    pub fn next(&mut self, rate: Rate, lang: Lang) -> Option<Event> {
        self.next_of(Script::of(lang.code()), rate)
    }

    fn next_of(&mut self, script: &'static Script, rate: Rate) -> Option<Event> {
        self.said = self.said.wrapping_add(1);
        let next = if self.chorus.is_some() && rate != Rate::Calm && chance(self.said, 33) < 0.75 {
            Next::Repeat
        } else {
            let mut left = chance(self.said, 32) * 100.0;
            let mix = rate.mix();
            let found = mix.iter().find(|(_, part)| {
                left -= *part as f32;
                left < 0.0
            });
            found.map_or(Next::Message, |(next, _)| *next)
        };
        let id = format!("sample:stream:{}", self.said);
        let message = match next {
            Next::Repeat => self.repeat(&script.combo, id),
            _ => self.line(script, next).map(|line| line.message(id)),
        }?;
        Some(said(&message))
    }

    /// How far it is in this list now.
    fn turn(&mut self, next: Next) -> u32 {
        let turn = &mut self.turns[next as usize];
        *turn = turn.wrapping_add(1);
        *turn
    }

    /// The next line of its kind that is not by whoever wrote last.
    fn line(&mut self, script: &'static Script, next: Next) -> Option<&'static Line> {
        let list: Vec<&Line> = match next {
            Next::Message | Next::Repeat => script.message.iter().collect(),
            Next::Emotes => script.with_emotes(false),
            Next::Alone => script.with_emotes(true),
            Next::Reply => script.reply.iter().collect(),
            Next::Shout => script.storm.iter().filter(|line| !line.is_only_emotes()).collect(),
            Next::Event => {
                let kinds = [&script.subscription, &script.donation, &script.reward, &script.raid];
                let longest = kinds.iter().map(|list| list.len()).max().unwrap_or(0);
                (0..longest).flat_map(|n| kinds.into_iter().filter_map(move |list| list.get(n))).collect()
            }
        };
        let line = (0..list.len()).find_map(|_| {
            let line = *turn(&list, self.turn(next))?;
            (Some(line.who.0.name) != self.last).then_some(line)
        })?;
        self.last = Some(line.who.0.name);
        Some(line)
    }

    /// Several people write the same, each of them once.
    fn repeat(&mut self, texts: &'static [String], id: String) -> Option<Message> {
        let (text, left) = match self.chorus.take() {
            Some(chorus) => chorus,
            None => (turn(texts, self.turn(Next::Repeat))?.as_str(), 3 + (chance(self.said, 34) * 6.0) as u32),
        };
        self.chorus = (left > 1).then(|| (text, left - 1));
        let first = (chance(self.said, 35) * PEOPLE.len() as f32) as usize;
        let person = PEOPLE.iter().cycle().skip(first).find(|person| Some(person.name) != self.last)?;
        self.last = Some(person.name);
        Some(repeated(person, id, text))
    }
}

// ---- for pages

pub fn routes() -> Router<Arc<Shared>> {
    Router::new().route("/sample/{name}", get(picture))
}

/// A picture keeps its name when it is drawn anew, so nobody may keep it for ever. A week is long enough.
async fn picture(Path(name): Path<String>) -> Response {
    let Some(bytes) = file(&name) else { return StatusCode::NOT_FOUND.into_response() };
    let mut res = bytes.into_response();
    let headers = res.headers_mut();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("image/webp"));
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("public, max-age=604800"));
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    res
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeSet, HashMap, HashSet};
    use std::fs;

    use streamchat_core::i18n;
    use streamchat_pics::film::{Fit, Limits, film, size};
    use streamchat_stage::chat::{Chat, Line as Seen, Now, Piece, Size};

    use super::*;

    /// The file of every language and the money of its donations.
    const LANGUAGES: [(&str, &str, &str); 3] = [
        ("ru", include_str!("../samples/ru.json"), "₽"),
        ("en", include_str!("../samples/en.json"), "$"),
        ("uk", include_str!("../samples/uk.json"), "₴"),
    ];
    const SETS: [&str; 4] = ["chat", "events", "long", "thumb"];
    const KINDS: [&str; 10] =
        ["message", "emotes", "reply", "subscription", "donation", "raid", "reward", "combo", "spotlight", "storm"];
    const NAMES: [&str; 11] = [
        "OXOPOHA",
        "Macksos",
        "Ice_Finger",
        "Kaktoos_",
        "Jebochka",
        "ileacoool",
        "SoyGameMaestro",
        "Va0ne",
        "Валя в Астрале",
        "СЕРЁЖА МИЧУРИН",
        "Ярослав",
    ];

    /// Every line of a script. One list more does not compile until it is here as well.
    fn lines(script: &Script) -> impl Iterator<Item = &Line> {
        let Script {
            chat,
            events,
            long,
            thumb,
            message,
            emotes,
            reply,
            subscription,
            donation,
            raid,
            reward,
            spotlight,
            storm,
            combo: _,
        } = script;
        let standing = [chat, events, long, thumb];
        let clicked = [message, emotes, reply, subscription, donation, raid, reward, spotlight, storm];
        standing.into_iter().chain(clicked).flatten()
    }

    fn kind(m: &Message) -> &str {
        m.event.as_ref().map_or("", |e| &e.kind)
    }

    fn label(m: &Message) -> &str {
        m.event.as_ref().map_or("", |e| &e.label)
    }

    /// The messages among some events.
    fn said_in(events: &[Event]) -> Vec<Message> {
        let message = |(name, data): &Event| match *name {
            "msg" => Some(serde_json::from_value(data.clone()).unwrap()),
            "feature" => Some(serde_json::from_value(data["current"].clone()).unwrap()),
            _ => None,
        };
        events.iter().filter_map(message).collect()
    }

    fn chat() -> (Chat, Now) {
        (Chat::new(), SystemClock.now_ms() as Now)
    }

    fn pictures(line: &Seen) -> impl Iterator<Item = &str> {
        let written = line.pieces.iter().filter_map(|p| if let Piece::Picture(p) = p { Some(&*p.url) } else { None });
        written.chain(line.avatar.as_deref()).chain(line.via.iter().filter_map(|v| v.picture.as_deref()))
    }

    /// Nothing got lost between the message and what is seen of it, and nothing is fetched from elsewhere.
    fn check(m: &Message, line: &Seen, language: &str) {
        let who = format!("{language}: {} ({})", m.user.name, m.id);
        assert_eq!(line.name, m.user.name, "{who}");
        assert_eq!(line.reply, m.reply, "{who}");
        assert_eq!(line.event.as_ref().map_or("", |e| &e.label), label(m), "{who}");
        assert_eq!(line.badges.len(), m.user.badges.len(), "{who}");
        assert_eq!(line.via.is_some(), m.via.is_some(), "{who}");
        assert_eq!(line.pieces.len(), m.parts.len(), "{who}");
        assert!(line.avatar.is_some(), "{who}");
        for address in pictures(line) {
            assert!(address.strip_prefix("/sample/").and_then(file).is_some(), "{who}: no picture {address}");
        }
    }

    #[test]
    fn every_script_can_be_read() {
        for (language, text, _) in LANGUAGES {
            if let Err(e) = serde_json::from_str::<Script>(text) {
                panic!("samples/{language}.json: {e}");
            }
        }
        let (ru, en, uk) = (Script::of("ru"), Script::of("en"), Script::of("uk"));
        assert!(!std::ptr::eq(ru, en) && !std::ptr::eq(uk, en) && !std::ptr::eq(ru, uk));
        assert!(std::ptr::eq(Script::of("de"), en), "somebody is spoken to in English");
    }

    #[test]
    fn a_script_that_cannot_be_read_is_an_empty_chat() {
        let empty = read("{");
        assert!(SETS.iter().all(|set| empty.messages(set).is_empty()));
        assert!(KINDS.iter().all(|what| empty.one(what, 1).is_empty()));
    }

    #[test]
    fn the_first_set_has_a_bit_of_everything() {
        for (language, _, money) in LANGUAGES {
            let all = Script::of(language).messages("chat");
            assert!((8..=10).contains(&all.len()), "{language}");
            assert_eq!(all.iter().map(|m| m.platform).collect::<HashSet<_>>().len(), 3, "{language}");

            let emotes = |m: &Message| m.parts.iter().any(|p| matches!(p, Part::Emote(_)));
            let words = |m: &Message| m.parts.iter().any(|p| matches!(p, Part::Text { v } if !v.trim().is_empty()));
            let paid = |m: &Message| kind(m) == "superchat" && label(m).contains(money);
            let some = |what: &str, among: &[Message], is: &dyn Fn(&Message) -> bool| {
                assert!(among.iter().any(is), "{language}: {what}");
            };
            some("emotes in a text", &all, &|m| emotes(m) && words(m));
            some("a long message", &all, &|m| m.plain_text().chars().count() > 90);
            some("an answer", &all, &|m| m.reply.is_some());
            some("a subscription", &all, &|m| kind(m) == "sub");
            some("an ordinary emoji", &all, &|m| m.plain_text().chars().any(|c| c >= '\u{1f300}'));
            // Often there is room for the last ones only.
            let last = &all[all.len() - 4..];
            some("a donation", last, &paid);
            some("a moderator", last, &Message::is_mod);
            some("nothing but emotes", last, &|m| emotes(m) && !words(m));
        }
    }

    #[test]
    fn everybody_is_there_and_nobody_else() {
        assert_eq!(PEOPLE.iter().map(|p| p.name).collect::<HashSet<_>>(), NAMES.into());
        for (language, ..) in LANGUAGES {
            let script = Script::of(language);
            assert_eq!(lines(script).map(|l| l.who.0.name).collect::<HashSet<_>>(), NAMES.into(), "{language}");
            for line in lines(script) {
                let m = line.message("x".into());
                let who = format!("{language}: {} says \"{}\"", m.user.name, line.says);
                if let Some((_, name)) = label(&m).split_once(" → ") {
                    assert!(NAMES.contains(&name), "{who}");
                }
                assert!(m.test && m.user.color.starts_with('#'), "{who}");
                assert!(!line.says.contains(['@', '#', '<', ':']) && !line.says.contains("http"), "{who}");
                assert_eq!(line.says.trim(), line.says, "{who}");
            }
        }
    }

    #[test]
    fn everything_happens_where_it_can_happen() {
        for (language, ..) in LANGUAGES {
            for line in lines(Script::of(language)) {
                let m = line.message("x".into());
                let who = format!("{language}: {} says \"{}\"", m.user.name, line.says);
                if let Some(Who(other)) = line.answers {
                    assert!(other.platform == m.platform && other.name != m.user.name, "{who}");
                    assert_ne!(m.platform, Platform::Youtube, "{who}: there are no answers there");
                }
                if line.me || line.from.is_some() {
                    assert_eq!(m.platform, Platform::Twitch, "{who}");
                }
                let colored = m.event.as_ref().is_some_and(|e| e.color.is_some());
                let expected = matches!((m.platform, kind(&m)), (Platform::Youtube, "superchat") | (_, "reward"));
                assert_eq!(colored, expected, "{who}: the platform gives a colour with these only");
                assert_eq!(line.sticker.is_some(), label(&m).starts_with("Super Sticker"), "{who}");
                // An event may go without a word, a message may not.
                assert!(m.event.is_some() || !m.parts.is_empty(), "{who}");
            }
        }
    }

    /// The texts from which a connector makes the label of such an event.
    fn sources(m: &Message) -> &'static [&'static str] {
        match (m.platform, kind(m)) {
            (Platform::Twitch, "bits") => &["Twitch.Event.Bits"],
            (Platform::Twitch, "notice") => &["Twitch.Event.WatchStreak"],
            (Platform::Twitch, "raid") => &["Twitch.Event.Raid"],
            (Platform::Twitch, "sub") => {
                &["Twitch.Event.Sub", "Twitch.Event.Resub", "Twitch.Event.GiftSub", "Twitch.Event.GiftSubs"]
            }
            (Platform::Kick, "raid") => &["Kick.Event.Raid"],
            (Platform::Kick, "reward") => &["Kick.Event.Reward"],
            (Platform::Kick, "sub") => &["Kick.Event.Sub", "Kick.Event.SubMonths", "Kick.Event.GiftSubs"],
            (Platform::Youtube, "member") => &["YouTube.Event.NewMember"],
            (Platform::Youtube, "superchat") => &["YouTube.Event.SuperChat", "YouTube.Event.SuperSticker"],
            _ => &[],
        }
    }

    /// Whether this label can be made from that text.
    fn fits(text: &str, label: &str) -> bool {
        let number: String = label.chars().filter(char::is_ascii_digit).collect();
        let text = text.replace("{n}", &number).replace("{months}", &number);
        text.split_once('{').map_or(text == label, |(start, _)| label.len() > start.len() && label.starts_with(start))
    }

    fn form(language: &str, label: &str) -> &'static str {
        let number: String = label.chars().filter(char::is_ascii_digit).collect();
        let n: u64 = number.parse().unwrap_or(0);
        match (language, n % 10, n % 100) {
            ("en", ..) => ["other", "one"][usize::from(n == 1)],
            (_, 1, rest) if rest != 11 => "one",
            (_, 2..=4, rest) if !(12..=14).contains(&rest) => "few",
            _ => "many",
        }
    }

    #[test]
    fn labels_have_the_words_of_the_connectors() {
        streamchat_twitch::register_locales();
        streamchat_youtube::register_locales();
        streamchat_kick::register_locales();
        for lang in Lang::ALL {
            let words: HashMap<String, String> = i18n::dictionary(lang);
            let kicks = format!("{} · ", words["Kick.Event.Kicks"]);
            for m in lines(Script::of(lang.code())).map(|line| line.message("x".into())).filter(|m| m.event.is_some()) {
                let label = label(&m);
                let made = |key: &&str| {
                    let counted = words.get(&format!("{key}.{}", form(lang.code(), label)));
                    counted.or_else(|| words.get(*key)).is_some_and(|text| fits(text, label))
                };
                let kicks = m.platform == Platform::Kick && kind(&m) == "superchat" && label.starts_with(&kicks);
                assert!(kicks || sources(&m).iter().any(made), "{}: \"{label}\" from {}", lang.code(), m.platform);
            }
        }
    }

    #[test]
    fn test_messages_are_new_with_every_press() {
        for lang in Lang::ALL {
            let list = test(lang, 5);
            assert!(list.len() >= 9);
            assert!(
                list.iter().enumerate().all(|(i, m)| m.id == format!("test:5:{i}") && m.channel == "test" && m.test)
            );
            assert!(list.iter().flat_map(|m| &m.user.badges).all(|b| !b.title.is_empty()));
            let kinds: Vec<&str> = list.iter().map(kind).collect();
            assert!(["superchat", "sub", "raid"].iter().all(|k| kinds.contains(k)), "{kinds:?}");
            assert!(
                [Platform::Twitch, Platform::Youtube, Platform::Kick]
                    .iter()
                    .all(|p| list.iter().any(|m| m.platform == *p))
            );
        }
    }

    #[test]
    fn a_chat_shows_all_of_it() {
        for (language, ..) in LANGUAGES {
            let script = Script::of(language);
            for set in SETS {
                let (mut chat, now) = chat();
                let all = script.messages(set);
                chat.set_samples(all.clone(), now);
                assert_eq!(chat.standing().len(), all.len(), "{language}: {set}");
                all.iter().zip(chat.standing()).for_each(|(m, standing)| check(m, &standing.line, language));
            }
            let (mut chat, now) = chat();
            for what in KINDS.into_iter().filter(|what| !["combo", "spotlight"].contains(what)) {
                for n in 1..=25 {
                    let events = script.one(what, n);
                    for (event, m) in events.iter().zip(said_in(&events)) {
                        chat.event(event.0, &event.1, now);
                        check(&m, &chat.standing().last().unwrap().line, language);
                    }
                }
            }
        }
    }

    #[test]
    fn emotes_and_stickers_have_their_size() {
        let (mut chat, now) = chat();
        let sizes = |chat: &Chat| -> Vec<Size> {
            let line = &chat.standing().last().unwrap().line;
            line.pieces.iter().filter_map(|p| if let Piece::Picture(p) = p { Some(p.size) } else { None }).collect()
        };
        let script = Script::of("en");
        let sticker = lines(script).find(|line| line.sticker.is_some()).unwrap();
        for (line, expected) in [(&script.emotes[0], vec![Size::Emote; 3]), (sticker, vec![Size::Sticker])] {
            chat.event("msg", &json!(line.message(line.who.0.name.into())), now);
            assert_eq!(sizes(&chat), expected);
        }
        let text = |text: &str| Part::text(text);
        let lol = || Part::emote("murLol", "/sample/murLol.webp");
        assert_eq!(parts("no murLol murLol"), [text("no "), lol(), text(" "), lol()]);
        assert_eq!(parts("murLols, murlol and murLol!"), [text("murLols, murlol and murLol!")]);
        assert_eq!(parts(""), []);
    }

    #[test]
    fn every_click_brings_something_new() {
        let told = |events: &[Event]| -> Vec<(String, String, String)> {
            said_in(events).iter().map(|m| (m.user.name.clone(), m.plain_text(), label(m).to_string())).collect()
        };
        for (language, ..) in LANGUAGES {
            let script = Script::of(language);
            let mut ids = HashSet::new();
            for what in KINDS {
                for n in 0..50 {
                    let events = script.one(what, n);
                    assert!(said_in(&events).into_iter().all(|m| ids.insert(m.id)), "{language}: {what} {n}");
                    // The same button again and again, two in turn, or all of them.
                    for later in [1, 2, KINDS.len() as u32] {
                        assert_ne!(told(&events), told(&script.one(what, n + later)), "{language}: {what} {n}");
                    }
                }
            }
            for far in [u32::MAX - 1, u32::MAX] {
                assert!(KINDS.iter().all(|what| !script.one(what, far).is_empty()), "{language}");
            }
        }
    }

    #[test]
    fn emotes_come_alone_or_among_words() {
        for (language, ..) in LANGUAGES {
            let script = Script::of(language);
            for (what, alone) in [("emoteWords", false), ("emoteAlone", true)] {
                for n in 0..12 {
                    let [m] = &said_in(&script.one(what, n))[..] else { panic!("{language}: {what} {n}") };
                    let emotes = m.parts.iter().filter(|p| matches!(p, Part::Emote(_))).count();
                    let words = m.parts.iter().any(|p| matches!(p, Part::Text { v } if !v.trim().is_empty()));
                    assert!(emotes > 0 && words != alone, "{language}: {what} {n}: {:?}", m.parts);
                    assert_ne!(script.one(what, n), script.one(what, n + 1));
                }
            }
        }
    }

    #[test]
    fn those_who_write_the_same_are_counted() {
        for (language, ..) in LANGUAGES {
            let script = Script::of(language);
            let (mut chat, mut now) = chat();
            let mut tiers = Vec::new();
            for n in 1..CLICKS {
                for (name, data) in script.one("combo", n) {
                    now += 90.0;
                    chat.event(name, &data, now);
                }
                let [combo] = chat.combos() else { panic!("{language}: {} cards", chat.combos().len()) };
                assert_eq!(combo.count, n * REPEATS, "{language}");
                tiers.push(combo.tier);
            }
            assert_eq!(tiers.last(), Some(&4), "{language}: {tiers:?}");
            script.one("combo", CLICKS).iter().for_each(|(name, data)| chat.event(name, data, now));
            assert_eq!(chat.combos().len(), 2, "{language}: something else now");
        }
    }

    #[test]
    fn a_message_is_on_screen_for_a_while() {
        for (language, ..) in LANGUAGES {
            for n in 0..7 {
                let (mut chat, now) = chat();
                let events = Script::of(language).one("spotlight", n);
                let [(name, data)] = &events[..] else { panic!("{language}") };
                chat.event(name, data, now);
                check(&said_in(&events)[0], &chat.spot().unwrap().line, language);
                chat.tick(now + ON_SCREEN as Now - 1000.0);
                assert!(chat.spot().is_some());
                chat.tick(now + ON_SCREEN as Now + 5000.0);
                assert!(chat.spot().is_none());
            }
        }
    }

    #[test]
    fn a_storm_is_twenty_messages() {
        for (language, ..) in LANGUAGES {
            let all = said_in(&Script::of(language).one("storm", 1));
            assert_eq!(all.len(), 20);
            assert!(all.iter().map(|m| &m.user.name).collect::<HashSet<_>>().len() > 9, "{language}");
        }
    }

    #[test]
    fn sets_and_kinds_by_their_names() {
        assert!(messages("none", Lang::Ru).is_empty());
        assert_eq!(messages("something else", Lang::Ru), messages("chat", Lang::Ru));
        assert_ne!(messages("chat", Lang::Ru), messages("chat", Lang::En));
        assert_eq!(said_in(&one("raid", Lang::En, 0))[0].event.as_ref().unwrap().kind, "raid");
        assert_eq!(one("something else", Lang::En, 3).len(), 1);
    }

    #[test]
    fn every_file_is_used_and_none_is_missing() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("samples");
        let entries = fs::read_dir(folder).unwrap().map(Result::unwrap).filter(|e| e.file_type().unwrap().is_file());
        let there: BTreeSet<String> = entries.map(|e| e.file_name().into_string().unwrap()).collect();
        let pictures = BACKGROUNDS.iter().chain(&FACES).chain(&EMOTES).map(|(name, _)| name.to_string());
        let scripts = LANGUAGES.iter().map(|(language, ..)| format!("{language}.json"));
        assert_eq!(there, pictures.chain(scripts).collect());

        let faces: HashSet<&str> = PEOPLE.iter().map(|p| p.picture).collect();
        assert_eq!(faces, FACES.iter().map(|(name, _)| *name).collect());
        for (language, ..) in LANGUAGES {
            let all: Vec<Message> = lines(Script::of(language)).map(|line| line.message("x".into())).collect();
            let used: HashSet<&str> = all
                .iter()
                .flat_map(|m| &m.parts)
                .filter_map(|p| if let Part::Emote(e) = p { e.url.strip_prefix("/sample/") } else { None })
                .collect();
            assert_eq!(used, EMOTES.iter().map(|(name, _)| *name).collect(), "{language}");
        }
        for name in ["day", "night", "forest", "arena"] {
            assert!(background(name).is_some());
        }
        assert!(background("day.webp").is_none() && background("").is_none());
        assert!(file("day.webp").is_none() && file("ru.json").is_none() && file("../samples.rs").is_none());
    }

    #[test]
    fn pictures_are_small_and_can_be_shown() {
        let show = |bytes: &[u8]| film(bytes, Fit::Inside(size(bytes).unwrap()), Limits::default()).unwrap();
        for (name, bytes) in &FACES {
            let face = show(bytes);
            assert_eq!((face.size, face.frames.len()), ([160, 160], 1), "{name}");
        }
        for (name, bytes) in &BACKGROUNDS {
            assert!(size(bytes).is_some_and(|[w, h]| w >= 800 && h >= 450), "{name}: {:?}", size(bytes));
        }
        for (name, bytes) in &EMOTES {
            let film = show(bytes);
            let [w, h] = film.size.map(|side| side as usize);
            assert!(h == 128 && (90..=180).contains(&w), "{name}: {w}x{h}");
            let moves = ["murDance.webp", "murType.webp"].contains(name);
            assert!(if moves { (12..=20).contains(&film.frames.len()) } else { film.frames.len() == 1 }, "{name}");
            assert!(!moves || film.ends[0] == 50, "{name}: {:?}", film.ends);
            for frame in &film.frames {
                let clear = |x: usize, y: usize| frame[(y * w + x) * 4 + 3] == 0;
                assert!([(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)].iter().all(|&(x, y)| clear(x, y)), "{name}");
                assert!(frame.iter().skip(3).step_by(4).filter(|a| **a == 255).count() > w * h / 5, "{name}");
            }
        }
        let texts: usize = LANGUAGES.iter().map(|(_, text, _)| text.len()).sum();
        let pictures: usize = FACES.iter().chain(&EMOTES).map(|(_, bytes)| bytes.len()).sum();
        assert!(texts + pictures < 400 * 1024, "{} bytes", texts + pictures);
    }

    #[tokio::test]
    async fn pictures_for_pages() {
        let res = picture(Path("murLol.webp".into())).await;
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()[CONTENT_TYPE], "image/webp");
        assert!(res.headers()[CACHE_CONTROL].to_str().unwrap().contains("max-age"));
        for nothing in ["", "murLol", "day.webp", "en.json", "../../Cargo.toml"] {
            assert_eq!(picture(Path(nothing.into())).await.status(), StatusCode::NOT_FOUND, "{nothing}");
        }
    }

    #[test]
    fn a_chat_that_never_ends_looks_like_people() {
        for (code, ..) in LANGUAGES {
            let script = Script::of(code);
            for rate in [Rate::Calm, Rate::Busy, Rate::Flood] {
                let mut crowd = Crowd::default();
                let (mut ids, mut last) = (HashSet::new(), String::new());
                let (mut events, mut alone, mut time) = (0, 0, 0.0);
                let mut texts: HashMap<String, u32> = HashMap::new();
                const MANY: u32 = 400;
                for n in 0..MANY {
                    time += crowd.pause(rate).as_secs_f32();
                    let (name, data) = crowd.next_of(script, rate).unwrap();
                    assert_eq!(name, "msg");
                    let m: Message = serde_json::from_value(data).unwrap();
                    assert!(ids.insert(m.id.clone()), "{} comes twice", m.id);
                    assert_ne!(m.user.name, last, "{code} {rate:?} {n}: the same person twice in a row");
                    last = m.user.name.clone();
                    events += u32::from(m.event.is_some());
                    let emotes = |p: &Part| matches!(p, Part::Emote { .. });
                    let blank = |p: &Part| matches!(p, Part::Text { v } if v.trim().is_empty());
                    let only = m.parts.iter().any(emotes) && m.parts.iter().all(|p| emotes(p) || blank(p));
                    alone += u32::from(only && m.event.is_none());
                    *texts.entry(json!(m.parts).to_string()).or_default() += 1;
                }
                assert!((1..MANY / 5).contains(&events), "{code} {rate:?}: {events} events");
                assert!((MANY / 20..MANY / 2).contains(&alone), "{code} {rate:?}: {alone} times only emotes");
                let each = time / MANY as f32;
                let [least, most] = match rate {
                    Rate::Calm => [1.5, 3.0],
                    Rate::Busy => [0.3, 0.7],
                    Rate::Flood => [0.05, 0.12],
                };
                assert!((least..most).contains(&each), "{rate:?}: one every {each} seconds");
            }
        }
    }

    #[test]
    fn in_a_flood_several_people_write_the_same() {
        let mut crowd = Crowd::default();
        let script = Script::of("en");
        let keys: Vec<Option<String>> = (0..200)
            .filter_map(|_| crowd.next_of(script, Rate::Flood))
            .map(|(_, data)| data["rk"].as_str().map(str::to_string))
            .collect();
        let repeats = keys.windows(2).filter(|w| w[0].is_some() && w[0] == w[1]).count();
        assert!(repeats > 20, "{repeats}");
    }
}
