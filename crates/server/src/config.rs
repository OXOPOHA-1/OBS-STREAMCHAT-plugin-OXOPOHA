//! Settings: one `config.json`, written atomically, with dated copies and self-repair.
//!
//! The file is the user's property: unknown keys survive a round trip, a hand-edited file with
//! comments or trailing commas is still read (a value of the wrong type costs that setting only),
//! and a damaged file is replaced by the newest good copy instead of silently starting from scratch.
//!
//! The file may also change under a running program: two copies of OBS share one folder, and people
//! edit it by hand. Every save therefore looks at the file first and merges what others changed.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha1::{Digest, Sha1};
use streamchat_core::look;
use streamchat_core::store::write_atomic;
use tokio::runtime::Handle;
use tokio::sync::Notify;

use crate::styles::{self, Style, saved};

/// The port tried first. Deliberately not 4777, which version 1 uses and may still be running.
pub const DEFAULT_PORT: u16 = 4790;
const MAX_CHANNELS: usize = 30;
const KEEP_CONFIG_COPIES: usize = 14;
const KEEP_FILTER_COPIES: usize = 20;
/// Files of another running copy that were merged without a loss (kept just in case, not listed).
const KEEP_OTHER_COPIES: usize = 5;
const SAVE_DELAY: Duration = Duration::from_millis(500);
/// A failed save is tried again after this long, then after longer and longer pauses.
const RETRY_FIRST: Duration = Duration::from_secs(1);
const RETRY_MAX: Duration = Duration::from_secs(60);
/// At start-up an antivirus or a sync program may hold the file for a moment.
const READ_ATTEMPTS: u32 = 5;
const READ_PAUSE: Duration = Duration::from_millis(100);
const EXIT_ATTEMPTS: u32 = 6;
const EXIT_PAUSE: Duration = Duration::from_millis(200);

/// The longest list of names never shown on stream, in characters (`MAX` in
/// `web/js/settings/people.js` is the same number).
pub const HIDDEN_MAX: usize = 20_000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    /// Preferred loopback port; a neighbouring one is used when it is taken.
    pub port: u16,
    /// `auto` (follow OBS), `ru` or `en`.
    pub lang: String,
    pub youtube: Vec<String>,
    /// Broadcasts given by link (for "unlisted" streams that a channel page does not show).
    pub youtube_videos: Vec<String>,
    pub twitch: Vec<String>,
    pub kick: Vec<String>,
    /// Upstream proxy for throttled services; empty = find a route automatically.
    pub proxy: String,
    /// A 7TV emote set or profile link whose emotes are also used in YouTube chat.
    pub seventv_set: String,
    pub seventv_youtube: bool,
    /// Comma-separated names never shown on stream (bots, and people hidden "always").
    pub hidden_users: String,
    /// How long "show on screen" stays, seconds; 0 = until removed.
    pub featured_sec: u32,
    /// "Show on screen" is on at all. Off: no card on stream and no such commands in the dock.
    pub featured_on: bool,
    /// The settings every chat on stream shares (`look::chat_keys`: which messages, and how events
    /// are shown). A file of an older version has some more of them here (`look::MOVED`); they stay
    /// as they were, because its styles depend on them.
    pub chat: Map<String, Value>,
    /// Dock preferences, owned by the dock page.
    pub dock: Map<String, Value>,
    /// Styles of the user: the keys `styles` and `designs` of the file.
    #[serde(flatten, with = "crate::styles::saved")]
    pub styles: Vec<Style>,
    /// The style in use, in the spelling of scenes (see `styles`).
    pub default_style: String,
    /// The oldest styles of which the user had a copy and deleted it (see `styles`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub deleted_copies: Vec<String>,
    /// Profanity filter, replacements, moderator commands, anti-spam, mentions.
    pub filters: Value,
    pub first_run_done: bool,
    /// Whether to ask once a day if there is a newer version (see `news`).
    pub update_news: bool,
    /// Anything this version does not know is kept as is.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// What a new user begins with. Settings that say nothing about the style are older, and mean the
/// standard one of their time (`look::DEFAULT_STYLE`).
pub const NEW_STYLE: &str = "plates";

pub const DEFAULT_HIDDEN_USERS: &str = "nightbot,streamelements,moobot,fossabot,wizebot,botrix,kickbot,streamlabs";

impl Default for Config {
    fn default() -> Self {
        Config {
            port: DEFAULT_PORT,
            lang: "auto".into(),
            youtube: Vec::new(),
            youtube_videos: Vec::new(),
            twitch: Vec::new(),
            kick: Vec::new(),
            proxy: String::new(),
            seventv_set: String::new(),
            seventv_youtube: true,
            hidden_users: DEFAULT_HIDDEN_USERS.into(),
            featured_sec: 15,
            featured_on: true,
            chat: Map::new(),
            dock: Map::new(),
            styles: Vec::new(),
            default_style: look::DEFAULT_STYLE.into(),
            deleted_copies: Vec::new(),
            filters: Value::Null,
            first_run_done: false,
            update_news: true,
            extra: Map::new(),
        }
    }
}

/// Splits a channels field: an array, or text separated by commas or new lines.
pub fn channel_list(v: &Value) -> Vec<String> {
    let items: Vec<String> = match v {
        Value::Array(a) => a
            .iter()
            .map(|x| match x {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => String::new(),
            })
            .collect(),
        Value::String(s) => s.split([',', '\n']).map(str::to_string).collect(),
        _ => Vec::new(),
    };
    clean_channels(items)
}

fn clean_channels(items: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in items {
        let s: String = s.trim().chars().filter(|c| !c.is_control()).take(300).collect();
        if !s.is_empty() && !out.contains(&s) && out.len() < MAX_CHANNELS {
            out.push(s);
        }
    }
    out
}

pub(crate) fn clean_line(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control()).collect::<String>().trim().chars().take(max).collect()
}

/// A dock preference key: a short identifier.
fn dock_key_ok(k: &str) -> bool {
    let mut chars = k.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase()) && k.len() <= 24 && chars.all(|c| c.is_ascii_alphanumeric())
}

/// The Twitch application id a person may set by hand. A sign-in belongs to one application, so
/// the id stays with the computer it was made on.
pub const TWITCH_CLIENT_ID_KEY: &str = "twitchClientId";

/// The one structured dock preference: which messages the engine shows on screen by itself.
pub const AUTO_FEATURE: &str = "autoFeature";

/// The dock preferences a page has to know before it draws anything: its colours (`web/js/theme.js`) and whether
/// messages look as they do on stream.
pub const FIRST_KEYS: [&str; 6] = ["theme", "bg", "ink", "accent", "look", "lookChat"];

/// The dock preferences kept at most.
const DOCK_KEYS: usize = 60;

/// Keeps booleans, finite numbers and short strings under valid keys; at most [`DOCK_KEYS`]. Anything else, such as
/// `null`, takes a preference back: the pages know what holds without it.
/// `autoFeature` is the exception: `{ mods: bool, vips: bool, users: "names, …" }` (≤ 1000 chars).
pub fn clean_dock(input: &Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::new();
    for (k, v) in input {
        if out.len() >= DOCK_KEYS || !dock_key_ok(k) {
            continue;
        }
        let v = match v {
            Value::Bool(_) => v.clone(),
            Value::Number(n) if n.as_f64().is_some_and(f64::is_finite) => v.clone(),
            Value::String(s) => Value::String(s.chars().take(200).collect()),
            Value::Object(o) if k == AUTO_FEATURE => {
                let flag = |name: &str| Value::Bool(o.get(name).and_then(Value::as_bool).unwrap_or(false));
                let users = o.get("users").and_then(Value::as_str).map(|s| clean_line(s, 1000)).unwrap_or_default();
                let mut clean = Map::new();
                clean.insert("mods".into(), flag("mods"));
                clean.insert("vips".into(), flag("vips"));
                clean.insert("users".into(), Value::String(users));
                Value::Object(clean)
            }
            _ => continue,
        };
        out.insert(k.clone(), v);
    }
    out
}

/// `dock.autoFeature`, read for the engine: whose messages go on screen without a click.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AutoFeature {
    pub mods: bool,
    pub vips: bool,
    /// Lower-case names without a leading `@`.
    pub users: Vec<String>,
}

impl AutoFeature {
    pub fn from_dock(dock: &Map<String, Value>) -> AutoFeature {
        let Some(o) = dock.get(AUTO_FEATURE).and_then(Value::as_object) else { return AutoFeature::default() };
        let flag = |name: &str| o.get(name).and_then(Value::as_bool).unwrap_or(false);
        let users = o.get("users").and_then(Value::as_str).map(name_list).unwrap_or_default();
        AutoFeature { mods: flag("mods"), vips: flag("vips"), users }
    }

    pub fn is_on(&self) -> bool {
        self.mods || self.vips || !self.users.is_empty()
    }
}

/// "Ann, @bob" (commas or new lines) → ["ann", "bob"].
pub fn name_list(s: &str) -> Vec<String> {
    s.split([',', '\n']).map(|n| n.trim().trim_start_matches('@').to_lowercase()).filter(|n| !n.is_empty()).collect()
}

impl Config {
    /// Brings every field into its valid range. Idempotent.
    pub fn sanitize(mut self) -> Config {
        if self.port == 0 {
            self.port = DEFAULT_PORT;
        }
        if self.lang != "auto" && streamchat_core::i18n::Lang::parse(&self.lang).is_none() {
            self.lang = "auto".into();
        }
        self.youtube = clean_channels(self.youtube);
        self.youtube_videos = clean_channels(self.youtube_videos);
        self.twitch = clean_channels(self.twitch);
        self.kick = clean_channels(self.kick);
        self.proxy = clean_line(&self.proxy, 300);
        if let Some(proxy) = crate::proxy::normalize(&self.proxy) {
            self.proxy = proxy;
        }
        self.seventv_set = clean_line(&self.seventv_set, 300);
        self.hidden_users = clean_line(&self.hidden_users, HIDDEN_MAX);
        self.featured_sec = self.featured_sec.min(600);
        self.dock = clean_dock(&self.dock);
        saved::tidy(&mut self.styles);
        // A style that is not known here may be one of a newer version: it stays the one that is wished for.
        self.default_style = clean_line(&self.default_style, 64);
        if self.default_style.is_empty() {
            self.default_style = look::DEFAULT_STYLE.into();
        }
        self.deleted_copies.sort();
        self.deleted_copies.dedup();
        self.deleted_copies.retain(|id| styles::is_first(id));
        let chat = Value::Object(std::mem::take(&mut self.chat));
        self.chat = look::chat_settings(&chat, None);
        if look::MOVED.iter().any(|key| chat.get(key).is_some()) {
            self.chat.extend(look::moved_settings(&chat));
        }
        self
    }

    /// What a settings archive may contain: everything except machine-specific and secret values.
    pub fn for_export(&self) -> Config {
        let mut c = self.clone();
        c.port = DEFAULT_PORT;
        if crate::proxy::is_secret(&c.proxy) {
            c.proxy.clear();
        }
        c.extra.remove(TWITCH_CLIENT_ID_KEY);
        c
    }
}

/// Removes `//` and `/* */` comments and trailing commas outside strings, for hand-edited files.
fn relax_json(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            match c {
                '\\' => {
                    if let Some(n) = chars.next() {
                        out.push(n);
                    }
                }
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => {
                in_string = true;
                out.push(c);
            }
            '/' if chars.peek() == Some(&'/') => {
                for n in chars.by_ref() {
                    if n == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut prev = ' ';
                for n in chars.by_ref() {
                    if prev == '*' && n == '/' {
                        break;
                    }
                    prev = n;
                }
            }
            ',' => {
                // A comma followed only by whitespace and a closing bracket is dropped.
                let mut rest = chars.clone();
                let next = loop {
                    match rest.next() {
                        Some(n) if n.is_whitespace() => continue,
                        other => break other,
                    }
                };
                if !matches!(next, Some('}' | ']')) {
                    out.push(c);
                }
            }
            _ => out.push(c),
        }
    }
    out
}

/// Settings read from a file, and what in it could not be used.
#[derive(Clone, Debug, PartialEq)]
pub struct Parsed {
    pub config: Config,
    /// Names of the settings that had a value of the wrong type and were left out.
    pub dropped: Vec<String>,
    /// A version from before there were designs has written the file.
    pub older: bool,
}

/// Decodes a settings file: UTF-8 or UTF-16LE, with or without a byte-order mark, strict JSON
/// first and a forgiving pass second. The root must be an object.
pub fn parse(bytes: &[u8]) -> Option<Parsed> {
    let text = if let Some(utf16) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let units: Vec<u16> = utf16.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    };
    let text = text.trim_start_matches('\u{feff}');
    let value: Value = serde_json::from_str(text).or_else(|_| serde_json::from_str(&relax_json(text))).ok()?;
    if !value.is_object() {
        return None;
    }
    Some(from_value(value))
}

/// Turns JSON into settings one key at a time, so that a value of the wrong type costs that one
/// setting and not all of them.
fn read_keys(mut map: Map<String, Value>, dropped: &mut Vec<String>) -> Config {
    let mut take = |key: &str| map.remove(key).unwrap_or(Value::Null);
    let styles = saved::read(take("styles"), take("designs"), dropped);
    Config { styles, ..read_plain_keys(map, dropped) }
}

fn read_plain_keys(mut map: Map<String, Value>, dropped: &mut Vec<String>) -> Config {
    // `filters` takes any JSON here and is checked by its own crate, which makes defaults of what
    // is not an object.
    if map.get("filters").is_some_and(|f| !f.is_object() && !f.is_null()) {
        map.remove("filters");
        dropped.push("filters".into());
    }
    if let Ok(config) = serde_json::from_value(Value::Object(map.clone())) {
        return config;
    }
    map.retain(|key, value| {
        let alone = Map::from_iter([(key.clone(), value.clone())]);
        let good = serde_json::from_value::<Config>(Value::Object(alone)).is_ok();
        // `null` holds nothing that could be lost.
        if !good && !value.is_null() {
            dropped.push(key.clone());
        }
        good
    });
    serde_json::from_value(Value::Object(map)).unwrap_or_default()
}

/// Reads a config from JSON written by this version or by version 1.
pub fn from_value(value: Value) -> Parsed {
    let mut dropped = Vec::new();
    let Value::Object(mut o) = value else {
        return Parsed { config: Config::default().sanitize(), dropped, older: false };
    };
    let older = !o.contains_key("designs");
    let chosen_style = o.remove(CHOSEN_STYLE);
    let all_hidden = o.remove(ALL_HIDDEN);
    let none_moved = o.remove(NONE_MOVED) == Some(Value::Bool(true));
    let v1_look = o.remove("overlay");
    // Version 1 stored lists as arrays, but tolerate text too.
    for key in ["youtube", "youtubeVideos", "twitch", "kick"] {
        if let Some(v) = o.get(key) {
            let readable = |v: &Value| v.is_string() || v.is_number() || v.is_null();
            if !(readable(v) || v.as_array().is_some_and(|a| a.iter().all(readable))) {
                dropped.push(key.to_string());
            }
            let list = Value::from(channel_list(v));
            o.insert(key.into(), list);
        }
    }
    // A version 1 file carries the port of the old program; this one has its own.
    if v1_look.is_some() || !o.contains_key("defaultStyle") {
        o.remove("port");
    }
    o.remove("host");
    o.remove("portAlso");
    let mut config = read_keys(o, &mut dropped);
    if let Some(v1) = v1_look.filter(Value::is_object) {
        // The single look of version 1 becomes a saved style, selected by default.
        if let Some(bots) = v1.get("bots").and_then(Value::as_str) {
            config.hidden_users = bots.to_string();
        }
        if let Some(sec) = v1.get("featuredSec").and_then(Value::as_u64) {
            config.featured_sec = sec.min(600) as u32;
        }
        let look = look::sanitize(&v1, None);
        if look != look::defaults() && !config.styles.iter().any(|s| s.id == "u_v1") {
            let name = streamchat_core::t!("Style.FromV1");
            config.styles.insert(0, Style { id: "u_v1".into(), name, look: Some(look), ..Style::default() });
            config.default_style = "u_v1".into();
        }
    }
    if older && !styles::was_known(&config) {
        config.default_style = look::DEFAULT_STYLE.into();
    }
    if config.default_style == look::DEFAULT_STYLE
        && let Some(Value::String(chosen)) = chosen_style
    {
        config.default_style = chosen;
    }
    if let Some(Value::String(all)) = all_hidden
        && all.chars().take(OLD_HIDDEN_MAX).eq(config.hidden_users.chars())
    {
        // Nobody has changed the list there.
        config.hidden_users = all;
    }
    if none_moved && look::moved_settings(&Value::Object(config.chat.clone())) == look::moved_settings(&Value::Null) {
        config.chat.retain(|key, _| !look::MOVED.contains(&key.as_str()));
    }
    if older && config.chat.is_empty() {
        // The first version kept these in the look: start from those of the style in use.
        let own = config.styles.iter().find(|s| s.id == config.default_style).and_then(|s| s.look.clone());
        let look = own.or_else(|| look::builtin_look(&config.default_style)).unwrap_or(Value::Null);
        config.chat = look::chat_settings(&look, None);
        config.chat.extend(look::moved_settings(&look));
    }
    if !dropped.is_empty() {
        log::warn!(target: "config", "settings with a value of the wrong type were left out: {}", dropped.join(", "));
    }
    Parsed { config: config.sanitize(), dropped, older }
}

impl Parsed {
    /// The settings of a file somebody changed while this program ran. What could not be read in it
    /// says nothing about the wishes of that person: such a setting counts as unchanged since
    /// `base` instead of as set back to its default.
    fn since(&self, base: &Config) -> Config {
        if self.dropped.is_empty() {
            return self.config.clone();
        }
        let (of_styles, others): (Vec<String>, Vec<String>) =
            self.dropped.iter().cloned().partition(|key| key.starts_with("styles") || key == "designs");
        let mut theirs = serde_json::to_value(&self.config).unwrap_or(Value::Null);
        let known = serde_json::to_value(base).unwrap_or(Value::Null);
        for key in &others {
            theirs[key] = known[key].clone();
        }
        let mut theirs: Config = serde_json::from_value(theirs).unwrap_or_else(|_| base.clone());
        if !of_styles.is_empty() {
            saved::restore(&mut theirs.styles, &base.styles, &of_styles);
        }
        theirs.sanitize()
    }
}

/// Merges two sets of changes made to the same settings. `mine` and `theirs` both started from
/// `base`; a value only one side changed is taken from that side, and objects are merged key by
/// key. Where both changed the same value `mine` wins, and `lost` is set when that throws away
/// something a person typed in (a list), not just the older position of a switch.
fn merge_value(
    key: &str,
    base: Option<&Value>,
    mine: Option<&Value>,
    theirs: Option<&Value>,
    lost: &mut bool,
) -> Option<Value> {
    if mine == base || mine == theirs {
        return theirs.cloned();
    }
    if theirs == base {
        return mine.cloned();
    }
    if let (Some(Value::Object(m)), Some(Value::Object(t))) = (mine, theirs) {
        let base = base.and_then(Value::as_object);
        let keys = m.keys().chain(t.keys().filter(|k| !m.contains_key(*k)));
        let merged = keys.filter_map(|k| {
            merge_value(k, base.and_then(|b| b.get(k)), m.get(k), t.get(k), lost).map(|v| (k.clone(), v))
        });
        return Some(Value::Object(merged.collect()));
    }
    *lost |= theirs.is_some_and(Value::is_array) || key == "hiddenUsers";
    mine.cloned()
}

fn merge(base: &Config, mine: &Config, theirs: &Config) -> (Config, bool) {
    let mut lost = false;
    // Styles are put together one by one: somebody has made each of them.
    let styles = saved::merge(&base.styles, &mine.styles, &theirs.styles, &mut lost);
    let others = |c: &Config| {
        let value = serde_json::to_value(Config { styles: Vec::new(), ..c.clone() });
        value.unwrap_or(Value::Null)
    };
    let (base, mine, theirs) = (others(base), others(mine), others(theirs));
    let merged = merge_value("", Some(&base), Some(&mine), Some(&theirs), &mut lost).unwrap_or(mine);
    (Config { styles, ..from_value(merged).config }.sanitize(), lost)
}

/// What happened while loading, for a status line the user sees.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadNote {
    /// Read normally (or created: first start).
    Ok,
    /// Some settings had values of the wrong type and were left out. `kept` is the file as it was.
    Partly { dropped: Vec<String>, kept: String },
    /// The file was damaged; settings were restored from this copy.
    Restored { copy: String, kept: String },
    /// The file was damaged and no copy could be read: defaults are in use.
    Reset { kept: String },
    /// The file is there but cannot be read now. Settings come from the newest copy (`true`) or are
    /// the defaults; the file is read as soon as that works, and nothing is written before.
    Unread { copy: bool },
}

/// What the store has to tell the rest of the program (see [`ConfigStore::news`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum News {
    /// The file held changes made elsewhere, and they are part of the settings now.
    Merged,
    /// Both sides changed the same list; the other version is kept in this copy.
    Lost(String),
    /// Saving failed more than once; it is tried again by itself.
    NotSaved,
    /// Saving works again.
    Saved,
}

/// One dated copy of the settings.
#[derive(Clone, Debug, Serialize)]
pub struct Backup {
    pub name: String,
    /// `config` (everything) or `filters` (taken before a moderator command changed the rules).
    pub kind: &'static str,
    /// Modification time, ms.
    pub at: u64,
    pub ok: bool,
    pub rules: usize,
    pub channels: usize,
}

struct Inner {
    config: Config,
    dirty: bool,
    /// The settings were replaced as a whole on purpose: the next save must not mix them with
    /// what the file holds.
    whole: bool,
    /// Saves that failed in a row.
    failures: u32,
}

type Fingerprint = [u8; 20];

fn fingerprint(bytes: &[u8]) -> Fingerprint {
    Sha1::digest(bytes).into()
}

/// The file as this process knows it.
struct Disk {
    /// The content last read or written; `None` when the file exists but was never read.
    seen: Option<Fingerprint>,
    /// It is as a version from before there were designs has left it (see [`Parsed::older`]).
    older: bool,
    /// The settings of that moment: what differs from them now was changed by this process.
    base: Config,
}

/// The live settings and their file.
pub struct ConfigStore {
    path: PathBuf,
    backup_dir: PathBuf,
    inner: Mutex<Inner>,
    /// Held while the file is read and written, so two saves never interleave.
    disk: Mutex<Disk>,
    /// Held while a copy gets its name.
    copies: Mutex<()>,
    wake: Notify,
    news: Mutex<Vec<News>>,
    news_wake: Notify,
}

/// The key of [`File::chosen_style`].
const CHOSEN_STYLE: &str = "chosenStyle";
/// The key of [`File::all_hidden`].
const ALL_HIDDEN: &str = "allHidden";
/// The key of [`File::none_moved`].
const NONE_MOVED: &str = "noneMoved";
/// How long the list of hidden people was allowed to be, in characters.
const OLD_HIDDEN_MAX: usize = 1000;

/// What the settings file says.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct File<'a> {
    #[serde(flatten)]
    config: &'a Config,
    /// The style in use once more, if a version from before there were designs does not know it.
    /// That one writes its standard style into `defaultStyle` with the first change, but it leaves
    /// alone what it does not know at all. So the choice is still there after a visit to it.
    #[serde(skip_serializing_if = "Option::is_none")]
    chosen_style: Option<&'a str>,
    /// The same for the list of hidden people if it is too long for that version, which cuts it off.
    #[serde(skip_serializing_if = "Option::is_none")]
    all_hidden: Option<&'a str>,
    /// The settings in [`look::MOVED`] are not in `chat`. That version writes its standard ones there.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    none_moved: bool,
}

/// What the settings file says for these settings.
pub(crate) fn to_text(config: &Config) -> String {
    let chosen_style = (!styles::was_known(config)).then_some(config.default_style.as_str());
    let all_hidden = (config.hidden_users.chars().count() > OLD_HIDDEN_MAX).then_some(config.hidden_users.as_str());
    let none_moved = !look::MOVED.iter().any(|key| config.chat.contains_key(*key));
    let mut text =
        serde_json::to_string_pretty(&File { config, chosen_style, all_hidden, none_moved }).unwrap_or_default();
    text.push('\n');
    text
}

/// Reads the settings file, waiting out a program that holds it for a moment.
fn read_patiently(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut attempt = 1;
    loop {
        match fs::read(path) {
            Err(e) if e.kind() != ErrorKind::NotFound && attempt < READ_ATTEMPTS => {
                attempt += 1;
                std::thread::sleep(READ_PAUSE);
            }
            done => return done,
        }
    }
}

/// Keeps a settings file that could not be used, under a name of its own. The same content is
/// kept once: a file nobody repairs is met again at every start.
fn keep_broken(dir: &Path, bytes: &[u8]) -> String {
    let known = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .find(|n| n.starts_with("config.json.broken") && fs::read(dir.join(n)).is_ok_and(|b| b == bytes));
    if let Some(name) = known {
        return name;
    }
    let path = crate::when::free_name(dir, "config.json.broken", ".bak");
    if let Err(e) = write_atomic(&path, bytes) {
        log::error!(target: "config", "could not keep the damaged settings file: {e}");
    }
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Makes `bytes` the copy to fall back to. A copy that already has this content only gets a new
/// date (the newest copy is the one that is used), so an ordinary start writes nothing.
fn keep_as_last(backup_dir: &Path, bytes: &[u8]) {
    let path = &backup_dir.join("config-last.json");
    let touched = fs::read(path).is_ok_and(|b| b == bytes)
        && fs::File::options().write(true).open(path).and_then(|f| f.set_modified(SystemTime::now())).is_ok();
    // Nobody waits here until it has reached the disk: the host is starting, a busy disk takes
    // seconds for that, and the file this is a copy of is there.
    let write = || {
        fs::create_dir_all(backup_dir)?;
        let new = path.with_extension(format!("new{}", std::process::id()));
        fs::write(&new, bytes).and_then(|()| fs::rename(&new, path)).inspect_err(|_| drop(fs::remove_file(&new)))
    };
    if !touched && let Err(e) = write() {
        log::warn!(target: "config", "could not keep a copy of the settings: {e}");
    }
}

fn mtime_ms(path: &Path) -> u64 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl ConfigStore {
    /// Loads `<dir>/config.json`, repairing it from `<dir>/backup` if needed.
    pub fn load(dir: &Path) -> (Arc<ConfigStore>, LoadNote) {
        let path = dir.join("config.json");
        let backup_dir = dir.join("backup");
        let mut seen = None;
        let mut from_older = false;
        let fresh = || Config::default().sanitize();
        let (config, note) = match read_patiently(&path) {
            Ok(bytes) => {
                seen = Some(fingerprint(&bytes));
                match parse(&bytes) {
                    Some(Parsed { config, dropped, older }) => {
                        from_older = older;
                        if dropped.is_empty() {
                            // This file is good: it is the copy to fall back to next time.
                            keep_as_last(&backup_dir, &bytes);
                            (config, LoadNote::Ok)
                        } else {
                            (config, LoadNote::Partly { dropped, kept: keep_broken(dir, &bytes) })
                        }
                    }
                    None => {
                        let kept = keep_broken(dir, &bytes);
                        match Self::newest_good(&backup_dir) {
                            Some((copy, c)) => (c, LoadNote::Restored { copy, kept }),
                            None => (fresh(), LoadNote::Reset { kept }),
                        }
                    }
                }
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {
                (Config { default_style: NEW_STYLE.into(), ..fresh() }, LoadNote::Ok)
            }
            Err(e) => {
                log::error!(target: "config", "could not read {}: {e}", path.display());
                let copy = Self::newest_good(&backup_dir);
                let note = LoadNote::Unread { copy: copy.is_some() };
                (copy.map_or_else(fresh, |(_, c)| c), note)
            }
        };
        let unread = matches!(note, LoadNote::Unread { .. });
        let write_now = !unread && (seen.is_none() || !matches!(note, LoadNote::Ok | LoadNote::Partly { .. }));
        let store = Arc::new(ConfigStore {
            path,
            backup_dir,
            disk: Mutex::new(Disk { seen, older: from_older, base: config.clone() }),
            // A file that was not read counts as unsaved: the background writer keeps trying it.
            inner: Mutex::new(Inner { config, dirty: unread, whole: false, failures: 0 }),
            copies: Mutex::new(()),
            wake: Notify::new(),
            news: Mutex::new(Vec::new()),
            news_wake: Notify::new(),
        });
        if write_now {
            store.save_now();
        } else if unread {
            store.wake.notify_one();
        }
        (store, note)
    }

    fn newest_good(backup_dir: &Path) -> Option<(String, Config)> {
        let mut names: Vec<(u64, String)> = fs::read_dir(backup_dir)
            .ok()?
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.starts_with("config-") && n.ends_with(".json"))
            .map(|n| (mtime_ms(&backup_dir.join(&n)), n))
            .collect();
        names.sort_by(|a, b| b.cmp(a));
        names
            .into_iter()
            .find_map(|(_, n)| fs::read(backup_dir.join(&n)).ok().and_then(|b| parse(&b)).map(|p| (n, p.config)))
    }

    /// Starts the background writer: changes are saved shortly after they are made.
    pub fn spawn_saver(self: &Arc<Self>, rt: &Handle) {
        let store = self.clone();
        rt.spawn(async move {
            loop {
                store.wake.notified().await;
                let mut pause = SAVE_DELAY;
                let mut next = RETRY_FIRST;
                loop {
                    tokio::time::sleep(pause).await;
                    let job = store.clone();
                    if tokio::task::spawn_blocking(move || job.flush()).await.unwrap_or(true) {
                        break;
                    }
                    pause = next;
                    next = (next * 3).min(RETRY_MAX);
                }
            }
        });
    }

    pub fn get(&self) -> Config {
        self.inner.lock().config.clone()
    }

    pub fn read<T>(&self, f: impl FnOnce(&Config) -> T) -> T {
        f(&self.inner.lock().config)
    }

    /// Changes the settings; they are written to disk shortly after.
    pub fn update<T>(&self, f: impl FnOnce(&mut Config) -> T) -> T {
        let mut g = self.inner.lock();
        let out = f(&mut g.config);
        g.dirty = true;
        drop(g);
        self.wake.notify_one();
        out
    }

    /// Replaces everything (restore, import). The port of this installation is kept.
    pub fn replace(&self, mut config: Config) {
        let mut g = self.inner.lock();
        config.port = g.config.port;
        g.config = config.sanitize();
        g.dirty = true;
        g.whole = true;
        drop(g);
        self.wake.notify_one();
    }

    /// Takes a [`replace`](Self::replace) back that could not be saved.
    pub fn put_back(&self, previous: Config) {
        let mut g = self.inner.lock();
        g.config = previous;
        g.dirty = true;
        g.whole = false;
        drop(g);
        self.wake.notify_one();
    }

    /// Writes the settings now. Returns `false` if that did not work; it is then tried again in
    /// the background.
    pub fn save_now(&self) -> bool {
        self.save(&mut self.disk.lock())
    }

    fn save(&self, disk: &mut Disk) -> bool {
        let (mine, whole) = {
            let mut g = self.inner.lock();
            g.dirty = false;
            (g.config.clone(), std::mem::take(&mut g.whole))
        };
        match self.write(disk, &mine, whole) {
            Ok(mut news) => {
                let failed_before = std::mem::take(&mut self.inner.lock().failures) > 1;
                if failed_before {
                    news.push(News::Saved);
                }
                self.tell(news);
                true
            }
            Err(e) => {
                log::error!(target: "config", "could not save {}: {e}", self.path.display());
                let failures = {
                    let mut g = self.inner.lock();
                    g.dirty = true;
                    g.whole |= whole;
                    g.failures = g.failures.saturating_add(1);
                    g.failures
                };
                // Once is a hiccup that the next attempt repairs.
                if failures == 2 {
                    self.tell(vec![News::NotSaved]);
                }
                self.wake.notify_one();
                false
            }
        }
    }

    /// Brings the file and the settings `mine` together: takes in what somebody else wrote since
    /// this process last looked, then writes the result.
    fn write(&self, disk: &mut Disk, mine: &Config, whole: bool) -> std::io::Result<Vec<News>> {
        let mut news = Vec::new();
        let mut next = mine.clone();
        let mut foreign = false;
        // The file as it is, if an older version would miss it.
        let mut older = None;
        match fs::read(&self.path) {
            Ok(bytes) if disk.seen != Some(fingerprint(&bytes)) => {
                foreign = true;
                let theirs = parse(&bytes);
                let mut lost = !whole;
                if let Some(theirs) = &theirs
                    && !whole
                {
                    let (merged, conflict) = merge(&disk.base, mine, &theirs.since(&disk.base));
                    next = merged;
                    lost = conflict || !theirs.dropped.is_empty();
                }
                if theirs.as_ref().is_some_and(|t| t.dropped.is_empty() && t.config == next) {
                    // Nothing of ours to add: the file stays exactly as it is.
                    if next != *mine || disk.seen.is_none() {
                        news.push(News::Merged);
                    }
                    disk.seen = Some(fingerprint(&bytes));
                    disk.older = theirs.is_some_and(|t| t.older);
                    self.adopt(disk, mine, next);
                    return Ok(news);
                }
                // A copy nobody has to look for stays out of the list, or two programs taking turns
                // would push the older copies out of it.
                let from_older = theirs.is_some_and(|t| t.older);
                let kind = if lost || whole || from_older { "config" } else { "other" };
                let copy = self.keep(kind, &bytes)?;
                log::info!(target: "config", "the settings file was changed elsewhere; merged (its copy: {copy})");
                if next != *mine || disk.seen.is_none() {
                    news.push(News::Merged);
                }
                if lost {
                    news.push(News::Lost(copy));
                }
            }
            Ok(bytes) => older = disk.older.then_some(bytes),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            // Never write over a file that could not be looked at.
            Err(e) => return Err(e),
        }
        let text = to_text(&next);
        let print = fingerprint(text.as_bytes());
        if foreign || disk.seen != Some(print) || !self.path.exists() {
            if let Some(bytes) = older {
                let copy = self.keep("config", &bytes)?;
                log::info!(target: "config", "the settings of an older version are kept as {copy}");
            }
            write_atomic(&self.path, text.as_bytes())?;
            disk.seen = Some(print);
            disk.older = false;
        }
        self.adopt(disk, mine, next);
        Ok(news)
    }

    /// Makes `next` (now in the file) the live settings, keeping what was changed since `mine` was
    /// taken from them.
    fn adopt(&self, disk: &mut Disk, mine: &Config, next: Config) {
        if next != *mine {
            let mut g = self.inner.lock();
            if g.config == *mine {
                g.config = next.clone();
            } else if !g.whole {
                g.config = merge(mine, &g.config, &next).0;
                g.dirty = true;
                self.wake.notify_one();
            }
        }
        disk.base = next;
    }

    /// Writes pending changes, if there are any. Returns `false` if that did not work.
    pub fn flush(&self) -> bool {
        // A save in progress has already taken its changes, and may still fail and give them back:
        // whether something is left to write is known only once it is over.
        let mut disk = self.disk.lock();
        let dirty = self.inner.lock().dirty;
        !dirty || self.save(&mut disk)
    }

    /// The last chance to write pending changes, before the program ends: a program that holds the
    /// file for a moment (an antivirus, a sync client) is waited out.
    pub fn flush_at_exit(&self) -> bool {
        self.flush_within(EXIT_ATTEMPTS)
    }

    fn flush_within(&self, attempts: u32) -> bool {
        let mut attempt = 1;
        while !self.flush() {
            if attempt == attempts {
                return false;
            }
            attempt += 1;
            std::thread::sleep(EXIT_PAUSE);
        }
        true
    }

    fn tell(&self, news: Vec<News>) {
        if !news.is_empty() {
            self.news.lock().extend(news);
            self.news_wake.notify_one();
        }
    }

    /// Waits for something the rest of the program must act on. For one reader.
    pub async fn news(&self) -> Vec<News> {
        loop {
            let news = std::mem::take(&mut *self.news.lock());
            if !news.is_empty() {
                return news;
            }
            self.news_wake.notified().await;
        }
    }

    /// Keeps a dated copy of the current settings. `kind` is `config` or `filters`.
    pub fn snapshot(&self, kind: &'static str) {
        let text = to_text(&self.get());
        if let Err(e) = self.keep(kind, text.as_bytes()) {
            log::warn!(target: "config", "could not keep a copy of the settings: {e}");
        }
    }

    /// Stores `bytes` as a dated copy and returns its name; content that the newest copy of this
    /// kind already has is not stored twice.
    fn keep(&self, kind: &'static str, bytes: &[u8]) -> std::io::Result<String> {
        let _naming = self.copies.lock();
        if let Some((_, newest)) = self.dated(kind).into_iter().next()
            && fs::read(self.backup_dir.join(&newest)).is_ok_and(|b| b == bytes)
        {
            return Ok(newest);
        }
        let path = crate::when::free_name(&self.backup_dir, kind, ".json");
        write_atomic(&path, bytes)?;
        self.prune(
            kind,
            match kind {
                "filters" => KEEP_FILTER_COPIES,
                "other" => KEEP_OTHER_COPIES,
                _ => KEEP_CONFIG_COPIES,
            },
        );
        Ok(path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
    }

    fn dated(&self, kind: &str) -> Vec<(u64, String)> {
        let prefix = format!("{kind}-");
        let mut names: Vec<(u64, String)> = fs::read_dir(&self.backup_dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.starts_with(&prefix) && n.ends_with(".json") && n != "config-last.json")
            .map(|n| (mtime_ms(&self.backup_dir.join(&n)), n))
            .collect();
        names.sort_by(|a, b| b.cmp(a));
        names
    }

    fn prune(&self, kind: &str, keep: usize) {
        for (_, name) in self.dated(kind).into_iter().skip(keep) {
            let _ = fs::remove_file(self.backup_dir.join(name));
        }
    }

    /// The dated copies, newest first.
    pub fn backups(&self) -> Vec<Backup> {
        let mut out = Vec::new();
        for kind in ["config", "filters"] {
            for (at, name) in self.dated(kind) {
                let parsed = fs::read(self.backup_dir.join(&name)).ok().and_then(|b| parse(&b)).map(|p| p.config);
                let (ok, rules, channels) = match &parsed {
                    Some(c) => (
                        true,
                        c.filters.get("rules").and_then(Value::as_array).map_or(0, Vec::len),
                        c.youtube.len() + c.youtube_videos.len() + c.twitch.len() + c.kick.len(),
                    ),
                    None => (false, 0, 0),
                };
                out.push(Backup { name, kind, at, ok, rules, channels });
            }
        }
        out.sort_by_key(|b| std::cmp::Reverse(b.at));
        out
    }

    /// Reads a dated copy by its file name (which must look like one).
    pub fn read_backup(&self, name: &str) -> Option<(Config, u64)> {
        let valid = (name.starts_with("config-") || name.starts_with("filters-"))
            && name.ends_with(".json")
            && name.len() <= 40
            && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.'));
        if !valid {
            return None;
        }
        let path = self.backup_dir.join(name);
        Some((parse(&fs::read(&path).ok()?)?.config, mtime_ms(&path)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("streamchat-cfg-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn hand_edited_files_are_read() {
        let text = "\u{feff}{\n  // my channels\n  \"twitch\": [\"a\", \"b\",],\n  \"kick\": \"x, y\\nz\", /* note */\n  \"mystery\": {\"keep\": \"me // not a comment\"},\n}";
        let c = parse(text.as_bytes()).unwrap().config;
        assert_eq!(c.twitch, ["a", "b"]);
        assert_eq!(c.kick, ["x", "y", "z"]);
        assert_eq!(c.extra["mystery"]["keep"], "me // not a comment");
        let utf16: Vec<u8> =
            [0xFF, 0xFE].into_iter().chain("{\"twitch\":[\"я\"]}".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        assert_eq!(parse(&utf16).unwrap().config.twitch, ["я"]);
        assert!(parse(b"[1,2]").is_none());
        assert!(parse(b"{ nope").is_none());
    }

    #[test]
    fn version_1_settings_are_adopted() {
        let v1 = json!({
            "port": 4777, "host": "127.0.0.1", "youtube": ["@Chan"], "twitch": [], "kick": ["slug"],
            "seventvSet": "", "seventvYoutube": false,
            "overlay": { "theme": "cards", "size": 26, "anim": false, "bots": "nightbot,spammer", "featuredSec": 30 },
            "filters": { "rules": [{ "pattern": "x" }] }
        });
        let c = from_value(v1).config;
        assert_eq!(c.port, DEFAULT_PORT);
        assert_eq!(c.youtube, ["@Chan"]);
        assert!(!c.seventv_youtube);
        assert_eq!(c.hidden_users, "nightbot,spammer");
        assert_eq!(c.featured_sec, 30);
        assert_eq!(c.default_style, "u_v1");
        let look = c.styles[0].look.as_ref().unwrap();
        assert_eq!((&look["theme"], &look["anim"]), (&json!("cards"), &json!("none")));
        assert!(c.extra.get("overlay").is_none() && c.extra.get("host").is_none());
        // Reading its own output changes nothing.
        let again = from_value(serde_json::to_value(&c).unwrap());
        assert_eq!(again, Parsed { config: c, dropped: Vec::new(), older: false });
    }

    #[test]
    fn a_damaged_file_is_restored_from_the_newest_copy() {
        let dir = temp_dir("restore-ёж");
        let (store, note) = ConfigStore::load(&dir);
        assert_eq!(note, LoadNote::Ok);
        store.update(|c| c.twitch = vec!["chan".into()]);
        store.save_now();
        store.snapshot("config");
        fs::write(dir.join("config.json"), b"{ broken").unwrap();
        let (store, note) = ConfigStore::load(&dir);
        let LoadNote::Restored { kept, .. } = note else { panic!("{note:?}") };
        assert_eq!(store.get().twitch, ["chan"]);
        assert_eq!(fs::read(dir.join(kept)).unwrap(), b"{ broken");
        assert_eq!(store.backups().len(), 1);
        assert!(store.read_backup("..\\config.json").is_none());
        fs::remove_dir_all(&dir).unwrap();
    }

    fn news(store: &ConfigStore) -> Vec<News> {
        std::mem::take(&mut *store.news.lock())
    }

    fn on_disk(dir: &Path) -> Config {
        parse(&fs::read(dir.join("config.json")).unwrap()).unwrap().config
    }

    #[test]
    fn a_wrong_value_costs_only_its_own_setting() {
        let dir = temp_dir("types");
        fs::create_dir_all(dir.join("backup")).unwrap();
        fs::write(dir.join("backup/config-last.json"), br#"{"twitch":["good"]}"#).unwrap();
        let text = r#"{ "defaultStyle": "neon", "port": "4795", "proxy": null, "featuredSec": 12.5, "kick": [123, "x"],
            "youtube": [{}, "@ann"], "hiddenUsers": "bob",
            "styles": [{ "id": "u_1", "name": "Mine", "look": {} }, { "id": 5 }] }"#;
        fs::write(dir.join("config.json"), text).unwrap();
        let (store, note) = ConfigStore::load(&dir);
        let LoadNote::Partly { mut dropped, kept } = note else { panic!("{note:?}") };
        dropped.sort();
        assert_eq!(dropped, ["featuredSec", "port", "styles[2]", "youtube"]);
        let c = store.get();
        assert_eq!((c.port, c.featured_sec, c.default_style.as_str()), (DEFAULT_PORT, 15, "neon"));
        assert_eq!(
            (c.kick.join(","), c.youtube.join(","), c.hidden_users.as_str()),
            ("123,x".into(), "@ann".into(), "bob")
        );
        assert_eq!(c.styles.len(), 1);
        // The file stays available, and the last good copy is not replaced by a bad one.
        assert_eq!(fs::read_to_string(dir.join(&kept)).unwrap(), text);
        assert_eq!(fs::read(dir.join("backup/config-last.json")).unwrap(), br#"{"twitch":["good"]}"#);
        // The same file met again is not kept twice; once saved, it is an ordinary file.
        assert_eq!(
            ConfigStore::load(&dir).1,
            LoadNote::Partly {
                dropped: vec!["youtube".into(), "styles[2]".into(), "featuredSec".into(), "port".into()],
                kept
            }
        );
        assert!(store.save_now());
        assert_eq!(ConfigStore::load(&dir).1, LoadNote::Ok);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_file_that_cannot_be_read_is_never_overwritten() {
        let dir = temp_dir("busy");
        fs::create_dir_all(dir.join("backup")).unwrap();
        fs::write(dir.join("backup/config-last.json"), br#"{"defaultStyle":"neon","twitch":["older"]}"#).unwrap();
        // A folder in its place cannot be read as a file, as one held by another program cannot.
        fs::create_dir_all(dir.join("config.json/held")).unwrap();
        let (store, note) = ConfigStore::load(&dir);
        assert_eq!(note, LoadNote::Unread { copy: true });
        assert_eq!(store.get().twitch, ["older"]);
        store.update(|c| c.featured_sec = 33);
        assert!(!store.flush());
        assert!(news(&store).is_empty(), "one failure is not worth a message");

        fs::remove_dir_all(dir.join("config.json")).unwrap();
        fs::write(
            dir.join("config.json"),
            br#"{"defaultStyle":"neon","twitch":["real"],"kick":["k"],"featuredSec":20}"#,
        )
        .unwrap();
        assert!(store.flush());
        assert_eq!(news(&store), [News::Merged]);
        for c in [store.get(), on_disk(&dir)] {
            assert_eq!((c.twitch[0].as_str(), c.kick[0].as_str(), c.featured_sec), ("real", "k", 33));
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn two_programs_share_one_file() {
        let dir = temp_dir("shared");
        let (a, _) = ConfigStore::load(&dir);
        let (b, _) = ConfigStore::load(&dir);
        a.update(|c| {
            c.twitch = vec!["new".into()];
            c.dock.insert("size".into(), json!(20));
        });
        assert!(a.flush());
        b.update(|c| {
            c.hidden_users = "bob".into();
            c.dock.insert("compact".into(), json!(true));
        });
        assert!(b.flush());
        // Different settings, and different keys inside one, are both kept, and nobody is told.
        for c in [b.get(), on_disk(&dir)] {
            assert_eq!((c.twitch.join(","), c.hidden_users.as_str()), ("new".to_string(), "bob"));
            assert_eq!((&c.dock["size"], &c.dock["compact"]), (&json!(20), &json!(true)));
        }
        assert_eq!(news(&b), [News::Merged]);
        assert!(b.backups().is_empty());
        // Nothing new here: the first program takes the other's changes with its next save.
        a.update(|c| c.featured_sec = 7);
        assert!(a.flush());
        assert_eq!((a.get().hidden_users.as_str(), on_disk(&dir).featured_sec), ("bob", 7));

        // The same list changed on both sides: the later one stays, the other is in the copies.
        assert!(b.save_now());
        assert_eq!(b.get().featured_sec, 7);
        news(&a);
        news(&b);
        a.update(|c| c.kick = vec!["from-a".into()]);
        assert!(a.flush());
        b.update(|c| c.kick = vec!["from-b".into()]);
        assert!(b.flush());
        assert_eq!(on_disk(&dir).kick, ["from-b"]);
        let [News::Lost(copy)] = &news(&b)[..] else { panic!("the loss was not reported") };
        assert_eq!(b.backups()[0].name, *copy);
        assert_eq!(b.read_backup(copy).unwrap().0.kick, ["from-a"]);

        // Settings replaced as a whole are not mixed with the file.
        a.replace(Config { twitch: vec!["only".into()], ..Config::default() });
        assert!(a.flush());
        assert_eq!((on_disk(&dir).twitch.join(","), on_disk(&dir).kick.len()), ("only".to_string(), 0));
        assert!(news(&a).is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_wrong_value_in_a_file_changed_elsewhere_costs_nothing_here() {
        let dir = temp_dir("foreign-types");
        let (store, _) = ConfigStore::load(&dir);
        let mine = |id: &str| Style { id: id.into(), name: id.into(), look: Some(json!({})), ..Style::default() };
        store.update(|c| {
            c.twitch = vec!["mine".into()];
            c.hidden_users = "bob".into();
            c.featured_sec = 30;
            c.dock.insert("size".into(), json!(20));
            c.styles = vec![mine("u_1"), mine("u_2")];
            c.default_style = "u_1".into();
            c.filters = json!({ "rules": [{ "pattern": "x" }] });
        });
        assert!(store.flush());
        let before = store.get();
        let mut file: Value = serde_json::from_slice(&fs::read(dir.join("config.json")).unwrap()).unwrap();
        file["twitch"] = json!([{}]);
        file["hiddenUsers"] = json!(["bob", "ann"]);
        file["featuredSec"] = json!("40");
        file["dock"] = json!("big");
        file["styles"][0]["name"] = json!(5);
        file["filters"] = json!("none");
        file["kick"] = json!(["theirs"]);
        fs::write(dir.join("config.json"), file.to_string()).unwrap();
        store.update(|c| c.seventv_youtube = false);
        assert!(store.flush());
        let expected = Config { kick: vec!["theirs".into()], seventv_youtube: false, ..before }.sanitize();
        assert_eq!(store.get(), expected);
        assert_eq!(on_disk(&dir), expected);
        // The file as that person wrote it is kept, and they are told.
        let [News::Merged, News::Lost(copy)] = &news(&store)[..] else { panic!("the loss was not reported") };
        assert_eq!(fs::read_to_string(dir.join("backup").join(copy)).unwrap(), file.to_string());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_flush_waits_for_a_save_in_progress() {
        let dir = temp_dir("flush-waits");
        let (store, _) = ConfigStore::load(&dir);
        store.update(|c| c.kick = vec!["last".into()]);
        // A save has taken the changes and is about to fail.
        let disk = store.disk.lock();
        store.inner.lock().dirty = false;
        let other = store.clone();
        let flushed = std::thread::spawn(move || other.flush());
        std::thread::sleep(Duration::from_millis(50));
        assert!(!flushed.is_finished());
        store.inner.lock().dirty = true;
        drop(disk);
        assert!(flushed.join().unwrap());
        assert_eq!(on_disk(&dir).kick, ["last"]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_last_flush_waits_out_a_program_that_holds_the_file() {
        let dir = temp_dir("exit");
        let (store, _) = ConfigStore::load(&dir);
        store.update(|c| c.kick = vec!["last".into()]);
        let file = dir.join("config.json");
        fs::remove_file(&file).unwrap();
        fs::create_dir_all(file.join("held")).unwrap();
        let other = store.clone();
        let flushed = std::thread::spawn(move || other.flush_within(100));
        std::thread::sleep(Duration::from_millis(30));
        fs::remove_dir_all(&file).unwrap();
        assert!(flushed.join().unwrap());
        assert_eq!(on_disk(&dir).kick, ["last"]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_unchanged_copy_only_gets_a_new_date() {
        let dir = temp_dir("last");
        ConfigStore::load(&dir).0.save_now();
        ConfigStore::load(&dir);
        let copy = dir.join("backup/config-last.json");
        let old = SystemTime::now() - Duration::from_secs(5000);
        fs::File::options().write(true).open(&copy).unwrap().set_modified(old).unwrap();
        // A second name of that very file shows whether it was replaced by another one.
        let same = dir.join("same.json");
        fs::hard_link(&copy, &same).unwrap();
        ConfigStore::load(&dir);
        let date = |p: &Path| fs::metadata(p).unwrap().modified().unwrap();
        assert!(date(&copy) > old + Duration::from_secs(4000));
        assert_eq!(date(&same), date(&copy));
        // Other content replaces it.
        fs::write(dir.join("config.json"), br#"{"defaultStyle":"neon"}"#).unwrap();
        ConfigStore::load(&dir);
        assert_eq!(fs::read(&copy).unwrap(), br#"{"defaultStyle":"neon"}"#);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn copies_never_replace_each_other() {
        let dir = temp_dir("copies");
        let (store, _) = ConfigStore::load(&dir);
        for n in 1..=3 {
            store.update(|c| c.featured_sec = n);
            store.snapshot("config");
            store.snapshot("config"); // nothing changed: nothing to keep
        }
        let mut kept: Vec<u32> =
            store.backups().iter().map(|b| store.read_backup(&b.name).expect(&b.name).0.featured_sec).collect();
        kept.sort_unstable();
        assert_eq!(kept, [1, 2, 3]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn a_failed_save_is_reported_and_tried_again() {
        let dir = temp_dir("retry");
        let (store, _) = ConfigStore::load(&dir);
        fs::remove_file(dir.join("config.json")).unwrap();
        fs::create_dir_all(dir.join("config.json/held")).unwrap();
        store.spawn_saver(&Handle::current());
        store.update(|c| c.kick = vec!["kept".into()]);
        assert!(!store.save_now());
        // The background writer tries next, and that is the second failure.
        assert_eq!(tokio::time::timeout(Duration::from_secs(120), store.news()).await.unwrap(), [News::NotSaved]);
        fs::remove_dir_all(dir.join("config.json")).unwrap();
        assert_eq!(tokio::time::timeout(Duration::from_secs(120), store.news()).await.unwrap(), [News::Saved]);
        assert_eq!(on_disk(&dir).kick, ["kept"]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_older_version_in_between_does_not_change_the_style_in_use() {
        let file = |style: &str| -> Value {
            let config = Config { default_style: style.into(), ..Config::default() }.sanitize();
            serde_json::from_str(&to_text(&config)).unwrap()
        };
        let read = |file: &Value| from_value(file.clone()).config;
        let mut new = file("frost/light");
        assert_eq!(read(&new).default_style, "frost/light");
        // It does not know this one, and takes its standard style instead.
        new["defaultStyle"] = json!("classic");
        assert_eq!(read(&new).default_style, "frost/light");
        assert!(read(&new).extra.is_empty());
        // Another one was chosen there.
        new["defaultStyle"] = json!("neon");
        assert_eq!(read(&new).default_style, "neon");
        // One that it knows says everything by itself.
        for style in ["classic", "neon"] {
            assert_eq!(file(style).get(CHOSEN_STYLE), None);
        }
        new[CHOSEN_STYLE] = json!(["frost/light"]);
        new["defaultStyle"] = json!("classic");
        assert_eq!(read(&new).default_style, "classic");
    }

    #[test]
    fn a_visit_to_the_older_version_neither_shortens_the_hidden_people_nor_changes_the_old_styles() {
        let names: Vec<String> = (0..200).map(|n| format!("somebody{n}")).collect();
        let config = Config { hidden_users: names.join(", "), default_style: "minimal".into(), ..Config::default() };
        let config = config.sanitize();
        let mut file: Value = serde_json::from_str(&to_text(&config)).unwrap();
        assert_eq!((&file[ALL_HIDDEN], &file[NONE_MOVED]), (&json!(config.hidden_users), &json!(true)));
        // What the older one makes of it with the first change.
        file["hiddenUsers"] = json!(config.hidden_users.chars().take(OLD_HIDDEN_MAX).collect::<String>());
        for (key, value) in look::moved_settings(&Value::Null) {
            file["chat"][key] = value;
        }
        let read = from_value(file.clone()).config;
        assert_eq!(read, config);
        // Something was chosen there.
        file["hiddenUsers"] = json!("only, these");
        file["chat"]["badges"] = json!(false);
        let read = from_value(file).config;
        assert_eq!((read.hidden_users.as_str(), read.chat.get("badges")), ("only, these", Some(&json!(false))));
        // An ordinary file says nothing of that.
        let text = to_text(&Config { chat: look::moved_settings(&Value::Null), ..Config::default() }.sanitize());
        assert!(!text.contains(ALL_HIDDEN) && !text.contains(NONE_MOVED));
    }

    #[test]
    fn the_file_of_an_older_version_is_kept_before_it_is_replaced() {
        let dir = temp_dir("older");
        let path = dir.join("config.json");
        let older = include_str!("../tests/settings/used.json");
        fs::write(&path, older).unwrap();
        let (store, note) = ConfigStore::load(&dir);
        assert_eq!(note, LoadNote::Ok);
        let read = store.get();
        assert_eq!((read.styles.len(), read.dock["deskZoom"].as_i64(), read.featured_sec), (6, Some(120), 25));
        // Whoever only has a look and goes back to the older version finds everything as it was.
        assert!(store.flush() && store.backups().is_empty());
        assert_eq!(fs::read_to_string(&path).unwrap(), older);

        for sec in [7, 8] {
            store.update(|c| c.featured_sec = sec);
            assert!(store.flush());
            let copies = store.backups();
            assert_eq!(copies.len(), 1);
            assert_eq!(fs::read_to_string(dir.join("backup").join(&copies[0].name)).unwrap(), older);
        }
        assert_eq!(on_disk(&dir), Config { featured_sec: 8, ..read });

        // The older version is started meanwhile with settings of its own.
        fs::write(&path, older.replace("Неон 2", "Неон 3")).unwrap();
        store.update(|c| c.featured_sec = 9);
        assert!(store.flush());
        assert_eq!((on_disk(&dir).featured_sec, on_disk(&dir).styles[5].name.as_str()), (9, "Неон 3"));
        assert_eq!(store.backups().len(), 2);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_archive_carries_nothing_of_this_computer() {
        let mut c = Config { proxy: "1.2.3.4:8000:bob:secret".into(), port: 5000, ..Config::default() };
        c.extra.insert(TWITCH_CLIENT_ID_KEY.into(), json!("mine"));
        c.extra.insert("other".into(), json!(1));
        let out = c.for_export();
        assert_eq!((out.proxy.as_str(), out.port, out.extra.len()), ("", DEFAULT_PORT, 1));
        // A proxy written the way sellers print it starts to work.
        assert_eq!(c.sanitize().proxy, "bob:secret@1.2.3.4:8000");
    }

    #[test]
    fn sanitize_limits() {
        let c = Config {
            lang: "xx".into(),
            twitch: (0..40).map(|i| format!(" ch{i} ")).collect(),
            featured_sec: 9999,
            default_style: "gone".into(),
            styles: vec![Style { id: "bad id".into(), name: "x".into(), design: Some(json!({})), ..Style::default() }],
            ..Config::default()
        }
        .sanitize();
        assert_eq!(c.lang, "auto");
        assert_eq!(c.twitch.len(), 30);
        assert_eq!(c.twitch[0], "ch0");
        assert_eq!(c.featured_sec, 600);
        assert_eq!(c.default_style, "gone", "a newer version may know it");
        assert_eq!((c.styles[0].name.as_str(), &c.styles[0].id[..2]), ("x", "u_"));
        let mut dock = Map::new();
        dock.insert("size".into(), json!(15));
        dock.insert("Bad-Key".into(), json!(1));
        dock.insert("obj".into(), json!({}));
        assert_eq!(clean_dock(&dock).len(), 1);
        dock.insert("theme".into(), json!("blue"));
        dock.insert("size".into(), Value::Null);
        assert_eq!(Value::Object(clean_dock(&dock)), json!({ "theme": "blue" }), "null takes a preference back");

        let mut dock = Map::new();
        dock.insert(
            AUTO_FEATURE.into(),
            json!({ "mods": true, "vips": "yes", "users": " Ann,\u{7} @Bob ", "extra": 1 }),
        );
        let clean = clean_dock(&dock);
        assert_eq!(clean[AUTO_FEATURE], json!({ "mods": true, "vips": false, "users": "Ann, @Bob" }));
        let auto = AutoFeature::from_dock(&clean);
        assert_eq!(auto, AutoFeature { mods: true, vips: false, users: vec!["ann".into(), "bob".into()] });
        assert!(auto.is_on());
        assert!(!AutoFeature::from_dock(&Map::new()).is_on());
    }
}
