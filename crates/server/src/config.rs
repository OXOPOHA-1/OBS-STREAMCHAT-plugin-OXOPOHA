//! Settings: one `config.json`, written atomically, with dated copies and self-repair.
//!
//! The file is the user's property: unknown keys survive a round trip, a hand-edited file with
//! comments or trailing commas is still read, and a damaged file is replaced by the newest good
//! copy instead of silently starting from scratch.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use streamchat_core::look::{self, Style};
use streamchat_core::store::write_atomic;
use tokio::runtime::Handle;
use tokio::sync::Notify;

/// The port tried first. Deliberately not 4777, which version 1 uses and may still be running.
pub const DEFAULT_PORT: u16 = 4790;
const MAX_CHANNELS: usize = 30;
const MAX_STYLES: usize = 50;
const KEEP_CONFIG_COPIES: usize = 14;
const KEEP_FILTER_COPIES: usize = 20;
const SAVE_DELAY: Duration = Duration::from_millis(500);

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
    /// The settings every chat on stream shares (`look::chat_keys`: which messages, names'
    /// marks, events, avatars). Empty in configs of older versions: filled from the style in use.
    pub chat: Map<String, Value>,
    /// Dock preferences, owned by the dock page.
    pub dock: Map<String, Value>,
    /// Styles saved by the user.
    pub styles: Vec<Style>,
    /// The style for new chat sources and for the plain overlay address.
    pub default_style: String,
    /// Profanity filter, replacements, moderator commands, anti-spam, mentions.
    pub filters: Value,
    pub first_run_done: bool,
    /// Anything this version does not know is kept as is.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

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
            filters: Value::Null,
            first_run_done: false,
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

fn clean_line(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control()).collect::<String>().trim().chars().take(max).collect()
}

/// A dock preference key: a short identifier.
fn dock_key_ok(k: &str) -> bool {
    let mut chars = k.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase()) && k.len() <= 24 && chars.all(|c| c.is_ascii_alphanumeric())
}

/// The one structured dock preference: which messages the engine shows on screen by itself.
pub const AUTO_FEATURE: &str = "autoFeature";

/// Keeps booleans, finite numbers and short strings under valid keys; at most 40 entries.
/// `autoFeature` is the exception: `{ mods: bool, vips: bool, users: "names, …" }` (≤ 1000 chars).
pub fn clean_dock(input: &Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::new();
    for (k, v) in input {
        if out.len() >= 40 || !dock_key_ok(k) {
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

/// A saved style from untrusted input, or `None` if it has no usable name.
pub fn clean_style(id: &str, name: &str, look_in: &Value, base: Option<&Value>) -> Option<Style> {
    let name = clean_line(name, 40);
    let id_ok = id.starts_with("u_") && id.len() <= 32 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    (id_ok && !name.is_empty()).then(|| Style {
        id: id.to_string(),
        name,
        look: look::sanitize(look_in, base),
        builtin: false,
    })
}

impl Config {
    /// Brings every field into its valid range. Idempotent.
    pub fn sanitize(mut self) -> Config {
        if self.port == 0 {
            self.port = DEFAULT_PORT;
        }
        if !matches!(self.lang.as_str(), "auto" | "ru" | "en") {
            self.lang = "auto".into();
        }
        self.youtube = clean_channels(self.youtube);
        self.youtube_videos = clean_channels(self.youtube_videos);
        self.twitch = clean_channels(self.twitch);
        self.kick = clean_channels(self.kick);
        self.proxy = clean_line(&self.proxy, 300);
        self.seventv_set = clean_line(&self.seventv_set, 300);
        self.hidden_users = clean_line(&self.hidden_users, 1000);
        self.featured_sec = self.featured_sec.min(600);
        self.dock = clean_dock(&self.dock);
        let mut styles: Vec<Style> = Vec::new();
        for s in std::mem::take(&mut self.styles) {
            if styles.len() < MAX_STYLES
                && !styles.iter().any(|x| x.id == s.id)
                && let Some(clean) = clean_style(&s.id, &s.name, &s.look, None)
            {
                styles.push(clean);
            }
        }
        self.styles = styles;
        let known =
            |id: &str| look::builtin_styles().iter().any(|s| s.id == id) || self.styles.iter().any(|s| s.id == id);
        if !known(&self.default_style) {
            self.default_style = look::DEFAULT_STYLE.into();
        }
        self.chat = if self.chat.is_empty() {
            // Older versions kept these in each style: start from the style in use.
            let style_look = self
                .styles
                .iter()
                .find(|s| s.id == self.default_style)
                .map(|s| s.look.clone())
                .or_else(|| look::builtin_styles().into_iter().find(|s| s.id == self.default_style).map(|s| s.look))
                .unwrap_or_else(look::defaults);
            look::chat_settings(&style_look, None)
        } else {
            look::chat_settings(&Value::Object(std::mem::take(&mut self.chat)), None)
        };
        self
    }

    /// What a settings archive may contain: everything except machine-specific and secret values.
    pub fn for_export(&self) -> Config {
        let mut c = self.clone();
        c.port = DEFAULT_PORT;
        if c.proxy.contains('@') {
            c.proxy.clear();
        }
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

/// Decodes a settings file: UTF-8 or UTF-16LE, with or without a byte-order mark, strict JSON
/// first and a forgiving pass second. The root must be an object.
pub fn parse(bytes: &[u8]) -> Option<Config> {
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

/// Reads a config from JSON written by this version or by version 1.
pub fn from_value(mut value: Value) -> Config {
    let v1_look = value.as_object_mut().and_then(|o| o.remove("overlay"));
    // Version 1 stored lists as arrays, but tolerate text too.
    if let Some(o) = value.as_object_mut() {
        for key in ["youtube", "youtubeVideos", "twitch", "kick"] {
            if let Some(v) = o.get(key).filter(|v| !v.is_array()).cloned() {
                o.insert(key.into(), Value::from(channel_list(&v)));
            }
        }
        // A version 1 file carries the port of the old program; this one has its own.
        if v1_look.is_some() || !o.contains_key("defaultStyle") {
            o.remove("port");
        }
        o.remove("host");
        o.remove("portAlso");
    }
    let mut config: Config = serde_json::from_value(value).unwrap_or_default();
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
            config.styles.insert(
                0,
                Style { id: "u_v1".into(), name: streamchat_core::t!("Style.FromV1"), look, builtin: false },
            );
            config.default_style = "u_v1".into();
        }
    }
    config.sanitize()
}

/// What happened while loading, for a status line the user sees.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadNote {
    /// Read normally (or created: first start).
    Ok,
    /// The file was damaged; settings were restored from this copy.
    Restored(String),
    /// The file was damaged and no copy could be read: defaults are in use.
    Reset,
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
}

/// The live settings and their file.
pub struct ConfigStore {
    path: PathBuf,
    backup_dir: PathBuf,
    inner: Mutex<Inner>,
    /// Held while the file is written, so two saves never interleave.
    saving: Mutex<()>,
    wake: Notify,
}

fn stamp() -> String {
    crate::when::local_stamp()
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
        let (config, note) = match fs::read(&path) {
            Ok(bytes) => match parse(&bytes) {
                Some(c) => (c, LoadNote::Ok),
                None => {
                    // Keep the damaged file for the curious; never overwrite an earlier one.
                    let broken = dir.join("config.json.broken.bak");
                    if !broken.exists() {
                        let _ = fs::copy(&path, &broken);
                    }
                    match Self::newest_good(&backup_dir) {
                        Some((name, c)) => (c, LoadNote::Restored(name)),
                        None => (Config::default(), LoadNote::Reset),
                    }
                }
            },
            Err(_) => (Config::default(), LoadNote::Ok),
        };
        let store = Arc::new(ConfigStore {
            path,
            backup_dir,
            inner: Mutex::new(Inner { config, dirty: false }),
            saving: Mutex::new(()),
            wake: Notify::new(),
        });
        if note != LoadNote::Ok || !store.path.exists() {
            store.save_now();
        } else {
            // This file was just read successfully: it is the copy to fall back to next time.
            let _ = fs::create_dir_all(&store.backup_dir);
            let _ = fs::copy(&store.path, store.backup_dir.join("config-last.json"));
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
        names.into_iter().find_map(|(_, n)| fs::read(backup_dir.join(&n)).ok().and_then(|b| parse(&b)).map(|c| (n, c)))
    }

    /// Starts the background writer: changes are saved shortly after they are made.
    pub fn spawn_saver(self: &Arc<Self>, rt: &Handle) {
        let store = self.clone();
        rt.spawn(async move {
            loop {
                store.wake.notified().await;
                tokio::time::sleep(SAVE_DELAY).await;
                let job = store.clone();
                let _ = tokio::task::spawn_blocking(move || job.save_now()).await;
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
        drop(g);
        self.wake.notify_one();
    }

    /// Writes pending changes now. Returns `false` if the file could not be written.
    pub fn save_now(&self) -> bool {
        let _writing = self.saving.lock();
        let config = {
            let mut g = self.inner.lock();
            g.dirty = false;
            g.config.clone()
        };
        let mut text = serde_json::to_string_pretty(&config).unwrap_or_default();
        text.push('\n');
        match write_atomic(&self.path, text.as_bytes()) {
            Ok(()) => true,
            Err(e) => {
                log::error!(target: "config", "could not save {}: {e}", self.path.display());
                self.inner.lock().dirty = true;
                false
            }
        }
    }

    pub fn flush(&self) {
        if self.inner.lock().dirty {
            self.save_now();
        }
    }

    /// Keeps a dated copy of the current settings. `kind` is `config` or `filters`.
    pub fn snapshot(&self, kind: &'static str) {
        let config = self.get();
        let name = format!("{kind}-{}.json", stamp());
        let Ok(text) = serde_json::to_string_pretty(&config) else { return };
        if write_atomic(&self.backup_dir.join(&name), text.as_bytes()).is_ok() {
            self.prune(kind, if kind == "filters" { KEEP_FILTER_COPIES } else { KEEP_CONFIG_COPIES });
        }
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
                let parsed = fs::read(self.backup_dir.join(&name)).ok().and_then(|b| parse(&b));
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
        Some((parse(&fs::read(&path).ok()?)?, mtime_ms(&path)))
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
        let c = parse(text.as_bytes()).unwrap();
        assert_eq!(c.twitch, ["a", "b"]);
        assert_eq!(c.kick, ["x", "y", "z"]);
        assert_eq!(c.extra["mystery"]["keep"], "me // not a comment");
        let utf16: Vec<u8> =
            [0xFF, 0xFE].into_iter().chain("{\"twitch\":[\"я\"]}".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        assert_eq!(parse(&utf16).unwrap().twitch, ["я"]);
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
        let c = from_value(v1);
        assert_eq!(c.port, DEFAULT_PORT);
        assert_eq!(c.youtube, ["@Chan"]);
        assert!(!c.seventv_youtube);
        assert_eq!(c.hidden_users, "nightbot,spammer");
        assert_eq!(c.featured_sec, 30);
        assert_eq!(c.default_style, "u_v1");
        assert_eq!(c.styles[0].look["theme"], "cards");
        assert_eq!(c.styles[0].look["anim"], "none");
        assert!(c.extra.get("overlay").is_none() && c.extra.get("host").is_none());
        // Reading its own output changes nothing.
        let again = from_value(serde_json::to_value(&c).unwrap());
        assert_eq!(again, c);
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
        assert!(matches!(note, LoadNote::Restored(_)), "{note:?}");
        assert_eq!(store.get().twitch, ["chan"]);
        assert!(dir.join("config.json.broken.bak").exists());
        assert_eq!(store.backups().len(), 1);
        assert!(store.read_backup("..\\config.json").is_none());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sanitize_limits() {
        let c = Config {
            lang: "xx".into(),
            twitch: (0..40).map(|i| format!(" ch{i} ")).collect(),
            featured_sec: 9999,
            default_style: "gone".into(),
            styles: vec![Style { id: "bad id".into(), name: "x".into(), look: json!({}), builtin: true }],
            ..Config::default()
        }
        .sanitize();
        assert_eq!(c.lang, "auto");
        assert_eq!(c.twitch.len(), 30);
        assert_eq!(c.twitch[0], "ch0");
        assert_eq!(c.featured_sec, 600);
        assert_eq!(c.default_style, look::DEFAULT_STYLE);
        assert!(c.styles.is_empty());
        let mut dock = Map::new();
        dock.insert("size".into(), json!(15));
        dock.insert("Bad-Key".into(), json!(1));
        dock.insert("obj".into(), json!({}));
        assert_eq!(clean_dock(&dock).len(), 1);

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
