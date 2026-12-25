//! Moderator chat commands that edit the replacement rules:
//!
//! * `!замена [все|точно] <word or phrase> <emote>`: the emote is a platform emote, a 7TV link or
//!   id, or an emote name. Without a flag the rule matches every letter case, `точно` only the text
//!   as written.
//! * `!убрать [все|точно] <word or phrase>`: removes the rule.
//!
//! (The command names, and who may use them, are settings; these are the defaults.)
//!
//! [`Commands::handle`] runs in the message path and only *recognizes* a command and marks the
//! message; the lookup and the edit run on a task, because finding an emote may need the network.
//! Everything the commands depend on comes in through two small traits, [`EmoteLookup`] and
//! [`RulesSink`].

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::{Map, Value, json};
use streamchat_core::clock::Clock;
use streamchat_core::model::{Emote, Message, Part, Platform};
use streamchat_core::{t, tn};
use tokio::runtime::Handle;
use tokio::task::{AbortHandle, JoinHandle};

use crate::filters::{self, PATTERN_MAX, RULES_MAX, clean_pattern, detect_kind, find_same_rule, new_id, pattern_key};
use crate::unicode::{is_js_space, is_pictographic};

const RATE_WINDOW: u64 = 60_000;
const RATE_MAX: usize = 10;
/// A person without the right to use the commands is written into the journal this rarely: the
/// journal is short, and it is there for the changes.
const REFUSAL_EVERY: u64 = 10 * 60_000;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// An emote found in the loaded sets of the channels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmoteImage {
    pub name: String,
    pub url: String,
}

/// An emote found on 7TV.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SevenTvEmote {
    pub id: String,
    pub name: String,
    pub url: String,
}

/// Why a 7TV lookup failed. `message` is ready to show (translated by the lookup).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LookupError {
    pub message: String,
    /// The emote does not exist (as opposed to 7TV being unreachable).
    pub not_found: bool,
}

/// Where commands find emotes.
pub trait EmoteLookup: Send + Sync + 'static {
    /// An emote of the connected channels (or the global sets) with exactly this name.
    fn find_loaded(&self, name: &str) -> Option<EmoteImage>;
    /// A 7TV emote by its (normalized) id.
    fn seventv_by_id<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<SevenTvEmote, LookupError>>;
    /// A 7TV emote by its exact name (case-insensitively as a fallback).
    fn seventv_by_name<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<SevenTvEmote, LookupError>>;
}

/// Where commands read the current filters and publish their result.
pub trait RulesSink: Send + Sync + 'static {
    /// The current, sanitized filters.
    fn filters(&self) -> Arc<Value>;
    /// Stores and broadcasts new (sanitized) filters after a chat-driven edit.
    fn apply_filters(&self, filters: Value);
    /// Writes a line of the moderator-command journal.
    fn journal(&self, platform: Platform, user: &str, ok: bool, text: &str);
    /// The streamer's own channels, as [`Message::source`] values. The rules change what the
    /// streamer's viewers see, so the moderators (and the owner) of any other watched channel, a
    /// guest's say, have no say in them.
    fn own_channels(&self) -> Vec<String>;
}

// ---- 7TV ids

fn is_ulid(s: &str) -> bool {
    s.len() == 26
        && s.bytes().all(|b| {
            let u = b.to_ascii_uppercase();
            u.is_ascii_digit() || (u.is_ascii_uppercase() && !matches!(u, b'I' | b'L' | b'O' | b'U'))
        })
}

fn is_hex24(s: &str) -> bool {
    s.len() == 24 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Whether `s` is a bare 7TV emote id (a 26-character ULID or a 24-digit hex id).
pub fn is_7tv_id(s: &str) -> bool {
    is_ulid(s) || is_hex24(s)
}

fn normalize_id(s: &str) -> String {
    if is_hex24(s) { s.to_ascii_lowercase() } else { s.to_ascii_uppercase() }
}

/// An emote id from a bare id or a link (`7tv.app/emotes/ID`, `old.7tv.app/emotes/ID`,
/// `cdn.7tv.app/emote/ID/2x.webp`, with or without scheme, optionally in `<…>`).
pub fn parse_7tv_id(input: &str) -> Option<String> {
    let s = input.trim_matches(is_js_space);
    let s = s.strip_prefix('<').unwrap_or(s);
    let s = s.strip_suffix('>').unwrap_or(s);
    if s.is_empty() {
        return None;
    }
    if is_7tv_id(s) {
        return Some(normalize_id(s));
    }
    let has_scheme = s.find("://").is_some_and(|i| {
        let scheme = &s[..i];
        scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
    });
    let full = if has_scheme { s.to_string() } else { format!("https://{}", s.trim_start_matches('/')) };
    let url = url::Url::parse(&full).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    let on_7tv = |suffix: &str| host == suffix || host.ends_with(&format!(".{suffix}"));
    if !(on_7tv("7tv.app") || on_7tv("7tv.io")) {
        return None;
    }
    id_in_path(url.path())
}

/// The id after the leftmost `/emote/` or `/emotes/` that is followed by 24 to 26 letters or
/// digits ending the segment. Only that first candidate counts: when it is not a valid id the link
/// is rejected rather than searched further.
fn id_in_path(path: &str) -> Option<String> {
    for (at, marker) in path.match_indices("/emote") {
        let rest = &path[at + marker.len()..];
        let rest = rest.strip_prefix('s').unwrap_or(rest);
        let Some(rest) = rest.strip_prefix('/') else { continue };
        let len = rest.bytes().take_while(u8::is_ascii_alphanumeric).count();
        let ends = rest[len..].chars().next().is_none_or(|c| matches!(c, '/' | '.' | '?' | '#'));
        if (24..=26).contains(&len) && ends {
            let id = &rest[..len];
            return is_7tv_id(id).then(|| normalize_id(id));
        }
    }
    None
}

// ---- tokens

/// One word of a command message. An emote standing alone is remembered with its picture.
#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    /// The word as a rule would store it (a YouTube emoji is its character).
    pub text: String,
    /// The same word with `:names:` for YouTube emoji (older rules were stored that way).
    pub alt: String,
    pub emote: Option<Emote>,
}

/// Invisible characters chat clients add to messages. The joiners U+200D / U+200C are part of
/// emoji sequences (`🏳️‍🌈`, `👨‍👩‍👧`) and stay when they sit between two pictographs.
fn strip_invisible(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let is_modifier = |c: char| matches!(c, '\u{1f3fb}'..='\u{1f3ff}' | '\u{fe0e}' | '\u{fe0f}');
    let mut out = String::with_capacity(s.len());
    for (i, &c) in chars.iter().enumerate() {
        let drop = match c {
            '\u{200c}' | '\u{200d}' => {
                let before = i >= 1
                    && (is_pictographic(chars[i - 1])
                        || (is_modifier(chars[i - 1]) && i >= 2 && is_pictographic(chars[i - 2])));
                let after = chars.get(i + 1).is_some_and(|&n| is_pictographic(n));
                !(before && after)
            }
            '\u{ad}'
            | '\u{34f}'
            | '\u{61c}'
            | '\u{180e}'
            | '\u{200b}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}'
            | '\u{206a}'..='\u{206f}'
            | '\u{feff}'
            | '\u{e0000}'..='\u{e007f}' => true,
            _ => false,
        };
        if !drop {
            out.push(c);
        }
    }
    out
}

fn put(cur: &mut Option<Token>, text: &str, alt: &str, emote: Option<&Emote>) {
    match cur {
        Some(t) => {
            t.text.push_str(text);
            t.alt.push_str(alt);
            t.emote = None;
        }
        None => *cur = Some(Token { text: text.to_string(), alt: alt.to_string(), emote: emote.cloned() }),
    }
}

/// Splits a message into words. Text splits at white space; an emote joins the word it touches.
pub fn tokenize(parts: &[Part]) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut cur: Option<Token> = None;
    for part in parts {
        match part {
            Part::Emote(e) => {
                let ch = if e.emoji == Some(true) { e.char.as_deref().unwrap_or("") } else { "" };
                let text = if ch.is_empty() { e.name.as_str() } else { ch };
                let alt = if e.name.is_empty() { ch } else { e.name.as_str() };
                put(&mut cur, text, alt, Some(e));
            }
            Part::Text { v } => {
                let clean = strip_invisible(v);
                let mut rest = clean.as_str();
                while !rest.is_empty() {
                    let space = rest.starts_with(is_js_space);
                    let end = rest.find(|c: char| is_js_space(c) != space).unwrap_or(rest.len());
                    let (piece, tail) = rest.split_at(end);
                    if space {
                        tokens.extend(cur.take());
                    } else {
                        put(&mut cur, piece, piece, None);
                    }
                    rest = tail;
                }
            }
        }
    }
    tokens.extend(cur);
    tokens.retain(|t| !t.text.is_empty());
    tokens
}

// ---- settings and helpers

/// The `filters.commands` section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandSettings {
    pub enabled: bool,
    pub add: String,
    pub remove: String,
    /// `true`: only the broadcaster may use the commands; `false`: moderators too.
    pub owner_only: bool,
}

impl CommandSettings {
    pub fn from_filters(filters: &Value) -> CommandSettings {
        let c = &filters["commands"];
        let text = |key: &str, default: &str| c[key].as_str().unwrap_or(default).to_string();
        CommandSettings {
            enabled: c["enabled"].as_bool().unwrap_or(false),
            add: text("add", "!замена"),
            remove: text("remove", "!убрать"),
            owner_only: c["who"].as_str() == Some("owner"),
        }
    }
}

/// The standard names of the two commands, in Russian, English and Ukrainian. While a command
/// has one of them, it answers to all three: a moderator writes in their own language, whatever
/// language the streamer's OBS is in.
pub const ADD_NAMES: [&str; 3] = ["!замена", "!replace", "!заміна"];
pub const REMOVE_NAMES: [&str; 3] = ["!убрать", "!remove", "!прибрати"];

/// Whether `word` is one of the commands, so it cannot be a word to replace.
fn is_command_name(word: &str, cfg: &CommandSettings) -> bool {
    let w = low(word);
    w == low(&cfg.add) || w == low(&cfg.remove) || ADD_NAMES.iter().chain(&REMOVE_NAMES).any(|n| low(n) == w)
}

/// Lower case with `ё` = `е`: how command names and flags are compared.
fn low(s: &str) -> String {
    s.to_lowercase().replace('ё', "е")
}

/// The case flag of a command: `Some(true)` for "all variations", `Some(false)` for "exact".
fn flag_of(tok: Option<&Token>) -> Option<bool> {
    let word = low(&tok?.text);
    // In every language at once, like the command names.
    let any = [low("все"), low("all"), low("всі"), low("усі"), low(&t!("Rules.Cmd.FlagAll"))];
    let exact = [low("точно"), low("exact"), low(&t!("Rules.Cmd.FlagExact"))];
    if any.contains(&word) {
        Some(true)
    } else if exact.contains(&word) {
        Some(false)
    } else {
        None
    }
}

fn platform_name(p: Platform) -> &'static str {
    match p {
        Platform::Youtube => "YouTube",
        Platform::Twitch => "Twitch",
        Platform::Kick => "Kick",
    }
}

fn display_name(name: &str) -> String {
    let n = if name.is_empty() { "???" } else { name };
    if n.starts_with('@') { n.to_string() } else { format!("@{n}") }
}

fn join_text(tokens: &[Token]) -> String {
    tokens.iter().map(|t| t.text.as_str()).collect::<Vec<_>>().join(" ")
}

/// The author of a command, as far as the commands care.
struct Author {
    platform: Platform,
    /// Where it was written, see [`Message::source`].
    source: String,
    /// Name for the journal.
    name: String,
    /// `@name`.
    who: String,
    /// Rate-limit key.
    key: String,
    owner: bool,
    moderator: bool,
}

impl Author {
    fn of(msg: &Message) -> Author {
        let owner = msg.is_owner();
        let name = msg.user.name.clone();
        let id = msg.user.id.as_deref().filter(|s| !s.is_empty()).unwrap_or(&name);
        Author {
            platform: msg.platform,
            source: msg.source.clone(),
            who: display_name(&name),
            key: format!("{}:{id}", msg.platform),
            name,
            owner,
            moderator: owner || msg.is_mod(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Op {
    Add,
    Remove,
}

#[derive(Default)]
struct Recent {
    times: Vec<u64>,
    warned: u64,
}

/// Entries by author, and when the outdated ones were last dropped.
type ByAuthor<T> = Mutex<(HashMap<String, T>, u64)>;

struct Resolved {
    image: Value,
    label: String,
}

struct Inner {
    lookup: Arc<dyn EmoteLookup>,
    sink: Arc<dyn RulesSink>,
    clock: Arc<dyn Clock>,
    recent: ByAuthor<Recent>,
    /// When an author's refusal was last written down.
    refused: ByAuthor<u64>,
}

/// A recognized command, ready to run.
struct Job {
    op: Op,
    args: Vec<Token>,
    author: Author,
    cfg: CommandSettings,
}

/// Recognizes moderator commands in chat and carries them out.
///
/// [`Commands::stop`] (also run on drop) aborts the commands still waiting for a lookup; after it,
/// commands are still recognized and marked but no longer carried out.
pub struct Commands {
    inner: Arc<Inner>,
    rt: Handle,
    running: Mutex<Vec<AbortHandle>>,
    stopped: AtomicBool,
}

impl Commands {
    pub fn new(lookup: Arc<dyn EmoteLookup>, sink: Arc<dyn RulesSink>, clock: Arc<dyn Clock>, rt: Handle) -> Commands {
        Commands {
            inner: Arc::new(Inner { lookup, sink, clock, recent: Mutex::default(), refused: Mutex::default() }),
            rt,
            running: Mutex::default(),
            stopped: AtomicBool::new(false),
        }
    }

    /// Call for every incoming message before it is shown. Marks a command (`msg.cmd = true`)
    /// immediately and returns `true`; the command itself runs on a task.
    pub fn handle(&self, msg: &mut Message) -> bool {
        let Some(job) = self.recognize(msg) else { return false };
        self.spawn(job);
        true
    }

    /// [`Commands::handle`] that also hands out the task, for callers (and tests) that want to wait
    /// for it. `None` when the message is not a command, or when it is one but [`Commands::stop`]
    /// has run (the message is still marked then).
    pub fn handle_task(&self, msg: &mut Message) -> Option<JoinHandle<()>> {
        let job = self.recognize(msg)?;
        self.spawn(job)
    }

    /// Aborts the commands in progress and stops carrying out new ones.
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        let running = std::mem::take(&mut *self.running.lock().unwrap_or_else(PoisonError::into_inner));
        for task in running {
            task.abort();
        }
    }

    fn recognize(&self, msg: &mut Message) -> Option<Job> {
        if msg.test || msg.event.is_some() {
            return None;
        }
        let cfg = CommandSettings::from_filters(&self.inner.sink.filters());
        if !cfg.enabled {
            return None;
        }
        let mut tokens = tokenize(&msg.parts).into_iter();
        let first = low(&tokens.next()?.text);
        // A command that still has a standard name answers to that name in every language. One
        // the streamer renamed answers to the new name only: a way out when another bot in the
        // chat uses the same word.
        let standard = |own: &str, names: &[&str]| {
            names.iter().any(|n| low(n) == low(own)) && names.iter().any(|n| low(n) == first)
        };
        let op = if first == low(&cfg.add) {
            Op::Add
        } else if first == low(&cfg.remove) {
            Op::Remove
        } else if standard(&cfg.add, &ADD_NAMES) {
            Op::Add
        } else if standard(&cfg.remove, &REMOVE_NAMES) {
            Op::Remove
        } else {
            return None;
        };
        msg.cmd = true;
        Some(Job { op, args: tokens.collect(), author: Author::of(msg), cfg })
    }

    fn spawn(&self, job: Job) -> Option<JoinHandle<()>> {
        let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        if self.stopped.load(Ordering::SeqCst) {
            return None;
        }
        running.retain(|t| !t.is_finished());
        let inner = self.inner.clone();
        let task = self.rt.spawn(async move { inner.run(job.op, job.args, job.author, job.cfg).await });
        running.push(task.abort_handle());
        Some(task)
    }
}

impl Drop for Commands {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Inner {
    fn say(&self, who: &Author, ok: bool, text: &str) {
        self.sink.journal(who.platform, &who.name, ok, text);
    }

    async fn run(&self, op: Op, args: Vec<Token>, who: Author, cfg: CommandSettings) {
        let command = if op == Op::Add { &cfg.add } else { &cfg.remove };
        let may = if cfg.owner_only { who.owner } else { who.moderator };
        if !may || !self.sink.own_channels().contains(&who.source) {
            let scope = match (may, cfg.owner_only) {
                (true, _) => t!("Rules.Cmd.ScopeOwnChannels"),
                (false, true) => t!("Rules.Cmd.ScopeOwner"),
                (false, false) => t!("Rules.Cmd.ScopeMods"),
            };
            if self.refusal_is_news(&who) {
                let text = t!("Rules.Cmd.NoPermission", who = who.who, command = command, scope = scope);
                self.say(&who, false, &text);
            }
            return;
        }
        if !self.allow(&who) {
            return;
        }
        match op {
            Op::Add => self.add(&args, &cfg, &who).await,
            Op::Remove => self.remove(&args, &cfg, &who),
        }
    }

    async fn add(&self, args: &[Token], cfg: &CommandSettings, who: &Author) {
        let say = |ok: bool, text: String| self.say(who, ok, &text);
        let usage = t!("Rules.Cmd.AddUsage", who = who.who, command = cfg.add);
        if args.len() < 2 {
            return say(false, usage);
        }
        // A flag counts only when a word and an emote follow it.
        let flag = if args.len() >= 3 { flag_of(args.first()) } else { None };
        let any_case = flag != Some(false);
        let words = &args[usize::from(flag.is_some())..args.len() - 1];
        let raw = join_text(words);
        if raw.chars().count() > PATTERN_MAX {
            return say(false, t!("Rules.Cmd.TooLong", who = who.who, max = PATTERN_MAX));
        }
        let pattern = clean_pattern(&raw);
        if pattern.is_empty() {
            return say(false, usage);
        }
        if is_command_name(&pattern, cfg) {
            return say(false, t!("Rules.Cmd.ProtectedCommands", who = who.who, add = cfg.add, remove = cfg.remove));
        }
        let Some(last) = args.last() else { return };
        let found = match self.resolve(last).await {
            Ok(found) => found,
            Err(error) => return say(false, format!("{}: {error}", who.who)),
        };

        // The lookup took a while: work on the filters as they are now.
        let current = self.sink.filters();
        let mut rules: Vec<Value> = current["rules"].as_array().cloned().unwrap_or_default();
        let by = format!("{} ({})", who.who, platform_name(who.platform));
        let now = self.clock.now_ms();
        let same = find_same_rule(&rules, &pattern, any_case);
        let edit = |rule: &mut Map<String, Value>| {
            rule.insert("pattern".into(), pattern.clone().into());
            rule.insert("anyCase".into(), any_case.into());
            rule.insert("image".into(), found.image.clone());
            rule.insert("enabled".into(), true.into());
            rule.insert("by".into(), by.clone().into());
            rule.insert("at".into(), now.into());
        };
        match same {
            Some(i) => {
                if let Some(rule) = rules[i].as_object_mut() {
                    edit(rule);
                }
            }
            None => {
                if rules.len() >= RULES_MAX {
                    return say(false, t!("Rules.Cmd.LimitReached", who = who.who, max = RULES_MAX));
                }
                let mut rule = Map::new();
                rule.insert("id".into(), new_id("r_").into());
                rule.insert("kind".into(), detect_kind(&pattern).into());
                rule.insert("forms".into(), false.into());
                edit(&mut rule);
                rules.push(Value::Object(rule));
            }
        }
        self.publish(&current, rules, now);
        // A platform emote standing alone is replaced by name, inside a phrase it is not.
        let note = if words.len() > 1 && words.iter().any(|w| w.emote.is_some()) {
            format!(" ({})", t!("Rules.Cmd.PhraseEmoteNote"))
        } else {
            String::new()
        };
        let cased = pattern.to_lowercase() != pattern.to_uppercase();
        let mode = match (cased, any_case) {
            (false, _) => String::new(),
            (true, true) => format!(" ({})", t!("Rules.Cmd.ModeAll")),
            (true, false) => format!(" ({})", t!("Rules.Cmd.ModeExact")),
        };
        let key = if same.is_some() { "Rules.Cmd.Updated" } else { "Rules.Cmd.Added" };
        let label = found.label;
        say(true, t!(key, who = who.who, pattern = pattern, mode = mode, label = label, note = note));
    }

    fn remove(&self, args: &[Token], cfg: &CommandSettings, who: &Author) {
        let say = |ok: bool, text: String| self.say(who, ok, &text);
        if args.is_empty() {
            return say(false, t!("Rules.Cmd.RemoveUsage", who = who.who, command = cfg.remove));
        }
        let current = self.sink.filters();
        let rules: Vec<Value> = current["rules"].as_array().cloned().unwrap_or_default();
        let mut shown = clean_pattern(&join_text(args));
        let same = rule_matcher(args, true);
        let mut left: Vec<Value> = rules.iter().filter(|r| !same(r)).cloned().collect();
        // "!убрать все X" / "!убрать точно X": when no rule has that whole text, drop the flag and
        // remove the rule of that case mode.
        let flag = flag_of(args.first());
        if let (true, true, Some(flag)) = (left.len() == rules.len(), args.len() >= 2, flag) {
            let rest = &args[1..];
            shown = clean_pattern(&join_text(rest));
            let one = rule_matcher(rest, flag);
            left =
                rules.iter().filter(|r| !(filters::js_truthy(r.get("anyCase")) == flag && one(r))).cloned().collect();
        }
        let n = rules.len() - left.len();
        if n == 0 {
            return say(false, t!("Rules.Cmd.NotFound", who = who.who, pattern = shown));
        }
        self.publish(&current, left, self.clock.now_ms());
        let count = if n > 1 { format!(" ({})", tn!("Rules.Cmd.RuleCount", n)) } else { String::new() };
        say(true, t!("Rules.Cmd.Removed", who = who.who, pattern = shown, count = count));
    }

    /// Stores the filters with a new rule list.
    fn publish(&self, current: &Value, rules: Vec<Value>, now: u64) {
        let mut doc = current.as_object().cloned().unwrap_or_default();
        doc.insert("rules".into(), Value::Array(rules));
        self.sink.apply_filters(filters::sanitize_at(&Value::Object(doc), now));
    }

    /// The last word of a command: an emote of the platform, a 7TV link or id, or a name.
    async fn resolve(&self, tok: &Token) -> Result<Resolved, String> {
        let local_image = |name: &str, url: &str, source: &str| {
            filters::sanitize_image(&json!({ "url": url, "name": name, "source": source }))
        };
        if let Some(e) = &tok.emote
            && let Some(image) = local_image(&e.name, &e.url, "emote")
        {
            let label = t!("Rules.Label.Emote", name = image["name"].as_str().unwrap_or_default());
            return Ok(Resolved { image, label });
        }
        let text = tok.text.as_str();
        let link = text.trim_start_matches(['<', '(']).trim_end_matches(['>', ')', ',', '.', ';', '!', '?']);
        let local = || {
            let e = self.lookup.find_loaded(text)?;
            let image = local_image(&e.name, &e.url, "emote")?;
            let label = t!("Rules.Label.Channel", name = image["name"].as_str().unwrap_or_default());
            Some(Resolved { image, label })
        };
        if mentions_7tv(link) {
            let id = parse_7tv_id(link).ok_or_else(|| t!("Rules.Err.BadLink"))?;
            return self.seventv_result(self.lookup.seventv_by_id(&id).await);
        }
        if is_7tv_id(text) {
            let by_id = self.lookup.seventv_by_id(&normalize_id(text)).await;
            return match by_id {
                Ok(e) => self.seventv_result(Ok(e)),
                Err(e) => local().ok_or(e.message),
            };
        }
        let lower = link.to_ascii_lowercase();
        if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("www.") {
            return Err(t!("Rules.Err.NeedLink"));
        }
        if let Some(found) = local() {
            return Ok(found);
        }
        match self.lookup.seventv_by_name(text).await {
            Ok(e) => self.seventv_result(Ok(e)),
            Err(e) if e.not_found => Err(t!("Rules.Err.EmoteNotFound", name = text)),
            Err(e) => Err(e.message),
        }
    }

    fn seventv_result(&self, found: Result<SevenTvEmote, LookupError>) -> Result<Resolved, String> {
        let e = found.map_err(|e| e.message)?;
        let image = filters::sanitize_image(&json!({ "url": e.url, "name": e.name, "source": "7tv", "id": e.id }))
            .ok_or_else(|| t!("Rules.Err.BadImage"))?;
        let label = t!("Rules.Label.SevenTv", name = image["name"].as_str().unwrap_or_default());
        Ok(Resolved { image, label })
    }

    /// Whether an author's refusal goes into the journal: the first in [`REFUSAL_EVERY`] does.
    fn refusal_is_news(&self, who: &Author) -> bool {
        let now = self.clock.now_ms();
        let mut guard = self.refused.lock().unwrap_or_else(PoisonError::into_inner);
        let (map, last_sweep) = &mut *guard;
        if now.saturating_sub(*last_sweep) >= RATE_WINDOW {
            *last_sweep = now;
            map.retain(|_, at| now.saturating_sub(*at) < REFUSAL_EVERY);
        }
        match map.get(&who.key) {
            Some(at) if now.saturating_sub(*at) < REFUSAL_EVERY => false,
            _ => {
                map.insert(who.key.clone(), now);
                true
            }
        }
    }

    /// At most ten commands a minute per author; the excess is reported once a minute.
    fn allow(&self, who: &Author) -> bool {
        let now = self.clock.now_ms();
        let (allowed, warn) = {
            let mut guard = self.recent.lock().unwrap_or_else(PoisonError::into_inner);
            let (map, last_sweep) = &mut *guard;
            if now.saturating_sub(*last_sweep) >= RATE_WINDOW {
                *last_sweep = now;
                map.retain(|_, e| {
                    e.times.iter().any(|t| now.saturating_sub(*t) < RATE_WINDOW)
                        || now.saturating_sub(e.warned) < RATE_WINDOW
                });
            }
            let e = map.entry(who.key.clone()).or_default();
            e.times.retain(|t| now.saturating_sub(*t) < RATE_WINDOW);
            if e.times.len() >= RATE_MAX {
                let warn = now.saturating_sub(e.warned) >= RATE_WINDOW;
                if warn {
                    e.warned = now;
                }
                (false, warn)
            } else {
                e.times.push(now);
                (true, false)
            }
        };
        if warn {
            self.say(who, false, &t!("Rules.Cmd.TooMany", who = who.who, max = RATE_MAX));
        }
        allowed
    }
}

fn mentions_7tv(link: &str) -> bool {
    let lower = link.to_ascii_lowercase();
    ["7tv.app", "7tv.io"].iter().any(|d| lower.contains(d))
}

/// A predicate for rules whose text is the words, written with symbols or with `:names:` for
/// YouTube emoji (older rules were stored with names).
fn rule_matcher(words: &[Token], any_case: bool) -> impl Fn(&Value) -> bool {
    let by_text = pattern_key(&clean_pattern(&join_text(words)), any_case);
    let alts: Vec<&str> = words.iter().map(|t| t.alt.as_str()).collect();
    let by_alt = pattern_key(&clean_pattern(&alts.join(" ")), any_case);
    move |rule: &Value| {
        let key = pattern_key(rule.get("pattern").and_then(Value::as_str).unwrap_or(""), any_case);
        key == by_text || key == by_alt
    }
}
