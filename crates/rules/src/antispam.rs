//! Anti-spam: marks repeated messages and floods from one author, and computes the key by which
//! pages fold the same message from different people into one row.
//!
//! Marking is advisory: the overlay hides marked messages, docks dim or hide them. Only messages
//! that were *not* marked enter an author's history, so a spammer cannot push their own earlier
//! messages out of the window by continuing to spam.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use serde_json::Value;
use streamchat_core::model::{Message, Part, Spam};
use streamchat_core::util::hash36;

use crate::unicode::{collapse_spaces, is_letter, is_number, is_punct_or_symbol};

/// How far back "flood" looks, ms.
const FLOOD_WINDOW: u64 = 10_000;
/// Remembered messages per author.
const PER_USER: usize = 300;
/// How often idle authors are forgotten, ms.
const SWEEP_EVERY: u64 = 30_000;

/// Invisible characters people add to dodge the repeat check.
fn is_invisible(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
        | '\u{180b}'..='\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{2064}' | '\u{206a}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}'
        | '\u{feff}' | '\u{ffa0}' | '\u{e0000}'..='\u{e007f}' | '\u{e0100}'..='\u{e01ef}')
}

/// The text of a message as a repeat comparison sees it: emotes by name, nothing else.
fn flat_text(parts: &[Part]) -> String {
    let mut s = String::new();
    for p in parts {
        match p {
            Part::Text { v } => s.push_str(v),
            Part::Emote(e) => {
                s.push(' ');
                s.push_str(&e.name);
                s.push(' ');
            }
        }
    }
    s
}

/// Collapses runs of one letter and runs of one symbol; digits are left alone.
fn collapse_runs(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev: Option<char> = None;
    for c in s.chars() {
        let squash = is_letter(c) || !(is_number(c) || c == ' ' || crate::unicode::is_js_space(c));
        if squash && prev == Some(c) {
            continue;
        }
        out.push(c);
        prev = Some(c);
    }
    out
}

fn strip_edge_marks(word: &str) -> &str {
    word.trim_matches(is_punct_or_symbol)
}

/// The comparison key of a message text.
///
/// "ПРИВЕТ  привет!!", "привет привет?" and "привет" are one key, and so are "ахаааа" and
/// "ахааааааа": stretched letters collapse (people write "кууупи слоона" to dodge repeat checks),
/// but digits never do, so "10", "100" and "1000" stay different. Runs of the same symbol or emoji
/// ("!!!", "😂😂😂") shrink to one, punctuation around words does not make a message new, and
/// consecutive duplicate words fold. A message of nothing but symbols ("???") is compared by them.
pub fn spam_key(parts: &[Part]) -> String {
    let cleaned: String = flat_text(parts).chars().filter(|&c| !is_invisible(c)).collect();
    let lowered: String = cleaned.to_lowercase().chars().map(|c| if c == 'ё' { 'е' } else { c }).collect();
    let squeezed = collapse_runs(&collapse_spaces(&lowered));
    let all: Vec<&str> = squeezed.split(' ').filter(|w| !w.is_empty()).collect();
    let mut list: Vec<&str> = all.iter().map(|w| strip_edge_marks(w)).filter(|w| !w.is_empty()).collect();
    if list.is_empty() {
        list = all;
    }
    list.dedup();
    list.join(" ")
}

/// A short stable key for "the same message": the hash of [`spam_key`].
///
/// Only ordinary chat messages have one: `None` for events, moderator commands, demo messages and
/// messages that normalize to nothing.
pub fn repeat_key(msg: &Message) -> Option<String> {
    if msg.event.is_some() || msg.cmd || msg.test {
        return None;
    }
    let key = spam_key(&msg.parts);
    (!key.is_empty()).then(|| hash36(&key))
}

/// The `filters.antispam` section in typed form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AntispamSettings {
    pub enabled: bool,
    /// How many equal messages from one author within `window` are allowed before the next is spam.
    pub repeats: u32,
    /// Seconds.
    pub window: u32,
    /// Messages per 10 seconds from one author before the next is spam; 0 = off.
    pub flood: u32,
    pub exempt_mods: bool,
}

impl Default for AntispamSettings {
    fn default() -> Self {
        AntispamSettings { enabled: false, repeats: 2, window: 60, flood: 0, exempt_mods: true }
    }
}

impl AntispamSettings {
    /// Reads the `antispam` section of (sanitized) filters; missing or invalid fields get defaults.
    pub fn from_section(section: &Value) -> AntispamSettings {
        let a = &crate::filters::sanitize_antispam(Some(section));
        let int = |key: &str| a[key].as_u64().and_then(|n| u32::try_from(n).ok()).unwrap_or(0);
        AntispamSettings {
            enabled: a["enabled"].as_bool().unwrap_or(false),
            repeats: int("repeats"),
            window: int("window"),
            flood: int("flood"),
            exempt_mods: a["exemptMods"].as_bool().unwrap_or(true),
        }
    }

    /// Reads the settings out of a whole filters document.
    pub fn from_filters(filters: &Value) -> AntispamSettings {
        AntispamSettings::from_section(&filters["antispam"])
    }
}

struct Entry {
    at: u64,
    key: String,
}

#[derive(Default)]
struct State {
    users: HashMap<String, Vec<Entry>>,
    keep: u64,
    last_sweep: u64,
}

/// Per-author memory of recently shown messages.
#[derive(Default)]
pub struct Antispam {
    state: Mutex<State>,
}

impl Antispam {
    pub fn new() -> Antispam {
        Antispam::default()
    }

    /// Marks `msg` as spam when it breaks the limits and returns the mark. Demo messages, events and
    /// commands are never marked; moderators are exempt when `exempt_mods` is set.
    pub fn check(&self, msg: &mut Message, cfg: &AntispamSettings, now: u64) -> Option<Spam> {
        if !cfg.enabled || msg.test || msg.event.is_some() || msg.cmd {
            return None;
        }
        if cfg.exempt_mods && msg.is_mod() {
            return None;
        }
        let who = format!("{}:{}", msg.platform, author(msg));
        let window = u64::from(cfg.window) * 1000;
        let key = spam_key(&msg.parts);
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        st.keep = window.max(FLOOD_WINDOW);
        if now.saturating_sub(st.last_sweep) >= SWEEP_EVERY {
            st.last_sweep = now;
            sweep_locked(&mut st, now);
        }
        let keep = st.keep;
        let mut list = st.users.remove(&who).unwrap_or_default();
        list.retain(|e| now.saturating_sub(e.at) < keep);
        let same = || list.iter().filter(|e| e.key == key && now.saturating_sub(e.at) < window).count();
        let recent = || list.iter().filter(|e| now.saturating_sub(e.at) < FLOOD_WINDOW).count();
        let spam = if !key.is_empty() && same() >= cfg.repeats as usize {
            Some(Spam::Repeat)
        } else if cfg.flood > 0 && recent() >= cfg.flood as usize {
            Some(Spam::Flood)
        } else {
            None
        };
        match spam {
            Some(s) => msg.spam = Some(s),
            None => {
                list.push(Entry { at: now, key });
                if list.len() > PER_USER {
                    list.drain(..list.len() - PER_USER);
                }
            }
        }
        if !list.is_empty() {
            st.users.insert(who, list);
        }
        spam
    }

    /// How many authors are remembered.
    pub fn size(&self) -> usize {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).users.len()
    }

    /// Forgets authors whose last message is older than the longest window in use.
    pub fn sweep(&self, now: u64) {
        sweep_locked(&mut self.state.lock().unwrap_or_else(PoisonError::into_inner), now);
    }
}

fn author(msg: &Message) -> &str {
    msg.user.id.as_deref().filter(|s| !s.is_empty()).unwrap_or(&msg.user.name)
}

fn sweep_locked(st: &mut State, now: u64) {
    let keep = st.keep;
    st.users.retain(|_, list| list.last().is_some_and(|e| now.saturating_sub(e.at) < keep));
}
