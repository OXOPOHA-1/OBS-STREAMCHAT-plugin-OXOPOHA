//! The `filters` settings: censor, replacement rules, moderator commands, anti-spam, highlight.
//!
//! The settings travel as JSON between pages, the config file and the server, and pages send
//! partial or even hostile documents, so everything here works on [`serde_json::Value`] and
//! [`sanitize`] turns anything at all into a complete, valid set. The limits and defaults are part
//! of the stored format: changing one changes what an
//! existing config file means.

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Map, Value, json};
use streamchat_core::clock::{Clock, SystemClock};

use crate::unicode::{collapse_spaces, is_js_space, is_letter, is_number, trim};

pub const RULES_MAX: usize = 300;
pub const EXTRA_MAX: usize = 200;
pub const PATTERN_MAX: usize = 60;
/// How many rule operations one patch may carry.
pub const RULE_OPS_MAX: usize = 1000;
const GROUPS_MAX: usize = 40;
const WHITELIST_MAX: usize = 2000;
const HIGHLIGHT_MAX: usize = 100;
const SECTIONS: [&str; 5] = ["censor", "rules", "commands", "antispam", "highlight"];
const SOURCES: [&str; 4] = ["7tv", "url", "upload", "emote"];
const KINDS: [&str; 4] = ["word", "phrase", "text", "command"];

const DEFAULT_COMMAND_ADD: &str = "!замена";
const DEFAULT_COMMAND_REMOVE: &str = "!убрать";
const DEFAULT_HIGHLIGHT_COLOR: &str = "#FFB020";

/// The complete default settings.
pub fn defaults() -> Value {
    json!({
        "censor": {
            "enabled": false,
            "mode": "image",
            "image": null,
            "groups": {},
            "extra": [],
            "whitelist": "",
        },
        "rules": [],
        "commands": {
            "enabled": true,
            "add": DEFAULT_COMMAND_ADD,
            "remove": DEFAULT_COMMAND_REMOVE,
            "who": "mods",
        },
        "antispam": {
            "enabled": false,
            "repeats": 2,
            "window": 60,
            "flood": 0,
            "exemptMods": true,
            "dock": "dim",
            "combo": "count",
            "comboWindow": 30,
            "comboDock": false,
        },
        "highlight": {
            "enabled": true,
            "words": [],
            "users": [],
            "overlay": false,
            "color": DEFAULT_HIGHLIGHT_COLOR,
        },
    })
}

/// Profanity groups that are on until the streamer touches them (the word lists live in the pages).
fn group_default_on(id: &str) -> bool {
    !matches!(id, "shluha" | "govno" | "english")
}

// ---- JavaScript-flavoured value helpers: the pages send whatever `JSON.parse` produced

/// A boolean setting: absent means `default`; otherwise only `true`, `1`, `"1"` and `"true"` are true.
fn flag(v: Option<&Value>, default: bool) -> bool {
    match v {
        None => default,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64() == Some(1.0),
        Some(Value::String(s)) => s == "1" || s == "true",
        Some(_) => false,
    }
}

/// `Number(v)` for JSON values.
fn js_number(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Null => 0.0,
        Value::String(s) => parse_js_number(s),
        // `Number([])` is 0 and `Number([7])` is 7; longer arrays and objects are NaN.
        Value::Array(a) => match a.as_slice() {
            [] => 0.0,
            [one] => js_number(one),
            _ => f64::NAN,
        },
        Value::Object(_) => f64::NAN,
    }
}

fn parse_js_number(s: &str) -> f64 {
    let s = trim(s);
    if s.is_empty() {
        return 0.0;
    }
    let radix = |digits: &str, radix| u64::from_str_radix(digits, radix).map_or(f64::NAN, |n| n as f64);
    match s.get(..2) {
        Some("0x" | "0X") => return radix(&s[2..], 16),
        Some("0o" | "0O") => return radix(&s[2..], 8),
        Some("0b" | "0B") => return radix(&s[2..], 2),
        _ => {}
    }
    // Rust also reads "inf" and "nan"; JavaScript only spells out "Infinity". Both end up non-finite.
    s.parse::<f64>().unwrap_or(f64::NAN)
}

/// An integer setting: anything not a finite number becomes `default`, the rest is clamped and rounded.
fn num(v: Option<&Value>, min: i64, max: i64, default: i64) -> i64 {
    let Some(v) = v else { return default };
    let n = match v {
        Value::Null => return default,
        Value::String(s) if s.is_empty() => return default,
        other => js_number(other),
    };
    if !n.is_finite() {
        return default;
    }
    (n.clamp(min as f64, max as f64) + 0.5).floor() as i64
}

/// `String(v)` for the values a text setting may hold; `None` for anything else.
fn text_of(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(number_to_string(n)),
        _ => None,
    }
}

fn number_to_string(n: &serde_json::Number) -> String {
    if let Some(i) = n.as_i64() {
        return i.to_string();
    }
    if let Some(u) = n.as_u64() {
        return u.to_string();
    }
    let f = n.as_f64().unwrap_or(0.0);
    let abs = f.abs();
    if abs >= 1e21 || (abs != 0.0 && abs < 1e-6) {
        let s = format!("{f:e}");
        return if s.contains("e-") { s } else { s.replace('e', "e+") };
    }
    format!("{f}")
}

/// JavaScript truthiness of a JSON value (absent is falsy).
pub(crate) fn js_truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

fn as_map(v: Option<&Value>) -> Option<&Map<String, Value>> {
    v.and_then(Value::as_object)
}

fn str_field<'a>(m: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    m.get(key).and_then(Value::as_str)
}

fn cut(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

fn is_control(c: char) -> bool {
    c <= '\u{1f}' || c == '\u{7f}'
}

// ---- text cleaning

/// A one-line text: control characters become spaces, white space is collapsed, at most `max`
/// code points (not bytes, not UTF-16 units).
pub fn clean_text(s: &str, max: usize) -> String {
    let spaced: String = s.chars().map(|c| if is_control(c) { ' ' } else { c }).collect();
    trim(&cut(&collapse_spaces(&spaced), max)).to_string()
}

/// The text of a rule or a word: one line, white space collapsed, at most [`PATTERN_MAX`] characters.
pub fn clean_pattern(s: &str) -> String {
    clean_text(s, PATTERN_MAX)
}

/// [`clean_text`] for a JSON value: only strings and numbers are text, anything else is empty.
fn clean_value(v: Option<&Value>, max: usize) -> String {
    v.and_then(text_of).map(|s| clean_text(&s, max)).unwrap_or_default()
}

// ---- rule text helpers shared with the pages' matching engine

/// The kind of a rule, decided from its text.
///
/// `command` starts with `!`; `phrase` contains white space; `text` has no letters and is not just a
/// number (`<3`, `)))))`), so it matches as a substring; everything else is a `word`.
pub fn detect_kind(pattern: &str) -> &'static str {
    let s = trim(pattern);
    if s.starts_with('!') {
        "command"
    } else if s.chars().any(is_js_space) {
        "phrase"
    } else if !s.chars().any(is_letter) && !(!s.is_empty() && s.chars().all(is_number)) {
        "text"
    } else {
        "word"
    }
}

/// A rule text prepared for comparison: emoji without the invisible variation selectors
/// (`🏳️‍🌈` equals `🏳‍🌈`), `ё` equals `е`, and with `any_case` also without case.
pub fn pattern_key(s: &str, any_case: bool) -> String {
    let t: String = s
        .chars()
        .filter(|&c| c != '\u{fe0e}' && c != '\u{fe0f}')
        .map(|c| match c {
            'ё' => 'е',
            'Ё' => 'Е',
            other => other,
        })
        .collect();
    if any_case { t.to_lowercase() } else { t }
}

fn rule_key(rule: &Map<String, Value>, any_case: bool) -> String {
    pattern_key(&rule.get("pattern").and_then(text_of).unwrap_or_default(), any_case)
}

/// Finds the rule that already does what a new replacement of `pattern` would do.
///
/// "Any case" matches the same text ignoring case, "exact" the identical text; the rule found may
/// have the other case mode, in which case callers change it instead of adding a second rule.
/// Preference: same mode and identical text, then any-case rules ignoring case, then identical
/// text in any mode, then (for any-case requests) the same text ignoring case.
pub fn find_same_rule(rules: &[Value], pattern: &str, any_case: bool) -> Option<usize> {
    let exact = pattern_key(pattern, false);
    let loose = pattern_key(pattern, true);
    let find = |test: &dyn Fn(&Map<String, Value>) -> bool| rules.iter().position(|r| r.as_object().is_some_and(test));
    let is_any = |r: &Map<String, Value>| js_truthy(r.get("anyCase"));
    find(&|r| is_any(r) == any_case && rule_key(r, false) == exact)
        .or_else(|| if any_case { find(&|r| is_any(r) && rule_key(r, true) == loose) } else { None })
        .or_else(|| find(&|r| rule_key(r, false) == exact))
        .or_else(|| if any_case { find(&|r| rule_key(r, true) == loose) } else { None })
}

/// A fresh random id: the prefix and 12 lower-case hex digits. Not for secrets.
pub fn new_id(prefix: &str) -> String {
    use std::hash::{BuildHasher, Hasher};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
    format!("{prefix}{:012x}", h.finish() & 0xffff_ffff_ffff)
}

// ---- images

fn is_local_image(s: &str) -> bool {
    let Some(name) = s.strip_prefix("/img/") else { return false };
    let Some((stem, ext)) = name.split_once('.') else { return false };
    stem.len() == 16
        && stem.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && matches!(ext, "png" | "jpg" | "gif" | "webp")
}

/// An image address: one of our own uploads (`/img/<16 hex>.<ext>`) or a plain `https://` URL
/// that is safe to put into an `src` attribute. Returns the normalized form.
fn clean_url(v: Option<&Value>) -> Option<String> {
    let s = trim(v?.as_str()?);
    if is_local_image(s) {
        return Some(s.to_string());
    }
    let has_https = s.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("https://"));
    if s.encode_utf16().count() > 1000 || !has_https {
        return None;
    }
    let url = url::Url::parse(s).ok()?;
    if url.scheme() != "https" || url.host_str().is_none_or(str::is_empty) {
        return None;
    }
    if !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    let href = url.as_str();
    // The address ends up in an attribute: quotes, white space and angle brackets stay out.
    let unsafe_char = |c: char| is_js_space(c) || matches!(c, '"' | '\'' | '<' | '>' | '\\' | '`');
    if href.encode_utf16().count() > 1000 || href.chars().any(unsafe_char) {
        return None;
    }
    Some(href.to_string())
}

fn is_image_id(s: &str) -> bool {
    (1..=40).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Validates a replacement image: `{url, name, source, id?}` or `None` when it cannot be used.
pub fn sanitize_image(v: &Value) -> Option<Value> {
    let m = v.as_object()?;
    let url = clean_url(m.get("url"))?;
    let mut source = str_field(m, "source").filter(|s| SOURCES.contains(s)).unwrap_or("url");
    if url.starts_with("/img/") {
        source = "upload";
    } else if source == "upload" {
        source = "url";
    }
    let mut out = Map::new();
    out.insert("name".into(), clean_value(m.get("name"), 60).into());
    out.insert("source".into(), source.into());
    out.insert("url".into(), url.into());
    if let Some(id) = str_field(m, "id").filter(|s| is_image_id(s)) {
        out.insert("id".into(), id.into());
    }
    Some(Value::Object(out))
}

fn image_or_null(v: Option<&Value>) -> Value {
    v.and_then(sanitize_image).unwrap_or(Value::Null)
}

// ---- sections

fn is_item_id(s: &str) -> bool {
    (1..=24).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// The id offered by the sender if it is well-formed and unused, otherwise a new one.
fn pick_id(offered: Option<&str>, used: &mut HashSet<String>, prefix: &str) -> String {
    let id = match offered {
        Some(id) if is_item_id(id) && !used.contains(id) => id.to_string(),
        _ => new_id(prefix),
    };
    used.insert(id.clone());
    id
}

fn sanitize_rule(v: &Value, used: &mut HashSet<String>, now: u64) -> Option<Value> {
    let r = v.as_object()?;
    let pattern = clean_value(r.get("pattern"), PATTERN_MAX);
    let image = r.get("image").and_then(sanitize_image);
    if pattern.is_empty() {
        return None;
    }
    let image = image?;
    let auto = detect_kind(&pattern);
    // The kind follows from the text; the only manual choice is "match anywhere".
    let kind = str_field(r, "kind").filter(|k| KINDS.contains(k) && (*k == auto || *k == "text")).unwrap_or(auto);
    let id = pick_id(str_field(r, "id"), used, "r_");
    let at = r.get("at").map_or(f64::NAN, js_number);
    let at = if at.is_finite() && at > 0.0 { (at + 0.5).floor() as u64 } else { now };
    let by = match clean_value(r.get("by"), 60) {
        s if s.is_empty() => streamchat_core::t!("Rules.By.Panel"),
        s => s,
    };
    Some(json!({
        "id": id,
        "kind": kind,
        "pattern": pattern,
        "anyCase": flag(r.get("anyCase"), false),
        "forms": kind == "word" && flag(r.get("forms"), false),
        "image": image,
        "enabled": flag(r.get("enabled"), true),
        "by": by,
        "at": at,
    }))
}

fn is_group_id(s: &str) -> bool {
    let b = s.as_bytes();
    (1..=24).contains(&b.len())
        && b[0].is_ascii_lowercase()
        && b[1..].iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
}

fn sanitize_censor(src: Option<&Value>) -> Value {
    let empty = Map::new();
    let c = as_map(src).unwrap_or(&empty);
    let mut groups = Map::new();
    if let Some(list) = as_map(c.get("groups")) {
        for (id, g) in list {
            if groups.len() >= GROUPS_MAX {
                break;
            }
            if !is_group_id(id) || !(g.is_object() || g.is_array()) {
                continue;
            }
            let enabled = flag(g.get("enabled"), group_default_on(id));
            groups.insert(id.clone(), json!({ "enabled": enabled, "image": image_or_null(g.get("image")) }));
        }
    }
    let mut extra = Vec::new();
    let mut used = HashSet::new();
    for w in c.get("extra").and_then(Value::as_array).into_iter().flatten() {
        if extra.len() >= EXTRA_MAX {
            break;
        }
        let Some(w) = w.as_object() else { continue };
        let word = clean_value(w.get("word"), PATTERN_MAX);
        if word.is_empty() {
            continue;
        }
        let id = pick_id(str_field(w, "id"), &mut used, "w_");
        extra.push(json!({ "id": id, "word": word, "image": image_or_null(w.get("image")) }));
    }
    let mode = str_field(c, "mode").filter(|m| ["image", "stars", "hide"].contains(m)).unwrap_or("image");
    json!({
        "enabled": flag(c.get("enabled"), false),
        "mode": mode,
        "image": image_or_null(c.get("image")),
        "groups": groups,
        "extra": extra,
        "whitelist": clean_whitelist(c.get("whitelist")),
    })
}

fn clean_whitelist(v: Option<&Value>) -> String {
    let Some(s) = v.and_then(Value::as_str) else { return String::new() };
    let unified = s.replace("\r\n", "\n").replace('\r', "\n");
    let spaced: String = unified.chars().map(|c| if c != '\n' && is_control(c) { ' ' } else { c }).collect();
    cut(&spaced, WHITELIST_MAX)
}

fn clean_command(v: Option<&Value>, default: &str) -> String {
    let Some(s) = v.and_then(Value::as_str) else { return default.to_string() };
    let s: String = s.chars().filter(|&c| !is_control(c)).collect();
    let s = trim(&s);
    let len = s.chars().count();
    let well_formed = s.strip_prefix('!').is_some_and(|rest| !rest.is_empty() && !rest.chars().any(is_js_space));
    if well_formed && (2..=30).contains(&len) { s.to_string() } else { default.to_string() }
}

fn sanitize_commands(src: Option<&Value>) -> Value {
    let empty = Map::new();
    let c = as_map(src).unwrap_or(&empty);
    let add = clean_command(c.get("add"), DEFAULT_COMMAND_ADD);
    let mut remove = clean_command(c.get("remove"), DEFAULT_COMMAND_REMOVE);
    let mut add = add;
    // Two commands with one name would be a trap: fall back to the standard names.
    if add.to_lowercase() == remove.to_lowercase() {
        remove = DEFAULT_COMMAND_REMOVE.to_string();
    }
    if add.to_lowercase() == remove.to_lowercase() {
        add = DEFAULT_COMMAND_ADD.to_string();
    }
    let who = str_field(c, "who").filter(|w| ["mods", "owner"].contains(w)).unwrap_or("mods");
    json!({ "enabled": flag(c.get("enabled"), true), "add": add, "remove": remove, "who": who })
}

pub(crate) fn sanitize_antispam(src: Option<&Value>) -> Value {
    let empty = Map::new();
    let a = as_map(src).unwrap_or(&empty);
    let mut flood = num(a.get("flood"), 0, 50, 0);
    if flood > 0 && flood < 2 {
        flood = 2;
    }
    let pick = |key: &str, allowed: &[&'static str]| -> &'static str {
        str_field(a, key).and_then(|v| allowed.iter().copied().find(|x| *x == v)).unwrap_or(allowed[0])
    };
    json!({
        "enabled": flag(a.get("enabled"), false),
        "repeats": num(a.get("repeats"), 1, 20, 2),
        "window": num(a.get("window"), 5, 3600, 60),
        "flood": flood,
        "exemptMods": flag(a.get("exemptMods"), true),
        "dock": pick("dock", &["dim", "hide"]),
        "combo": pick("combo", &["count", "off", "hide", "row"]),
        "comboWindow": num(a.get("comboWindow"), 5, 600, 30),
        "comboDock": flag(a.get("comboDock"), false),
    })
}

/// A list of words or nicknames: an array, or a string split at commas and line breaks;
/// cleaned, without case-insensitive duplicates, at most [`HIGHLIGHT_MAX`] long.
fn clean_list(v: Option<&Value>, max: usize) -> Vec<String> {
    let items: Vec<Option<String>> = match v {
        Some(Value::Array(a)) => a.iter().map(|x| text_of(x).map(|s| clean_text(&s, max))).collect(),
        Some(Value::String(s)) => s.split(['\n', ',']).map(|x| Some(clean_text(x, max))).collect(),
        _ => Vec::new(),
    };
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for s in items.into_iter().flatten() {
        if out.len() >= HIGHLIGHT_MAX {
            break;
        }
        if !s.is_empty() && seen.insert(s.to_lowercase()) {
            out.push(s);
        }
    }
    out
}

fn is_hex_color(s: &str) -> bool {
    s.strip_prefix('#').is_some_and(|h| matches!(h.len(), 3 | 6) && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn sanitize_highlight(src: Option<&Value>) -> Value {
    let empty = Map::new();
    let h = as_map(src).unwrap_or(&empty);
    // A nickname is stored without the leading "@" (the highlighter looks for both forms).
    let users: Vec<String> = clean_list(h.get("users"), 60)
        .into_iter()
        .map(|s| s.trim_start_matches('@').to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let color = str_field(h, "color").map(trim).filter(|c| is_hex_color(c)).unwrap_or(DEFAULT_HIGHLIGHT_COLOR);
    json!({
        "enabled": flag(h.get("enabled"), true),
        "words": clean_list(h.get("words"), PATTERN_MAX),
        "users": users,
        "overlay": flag(h.get("overlay"), false),
        "color": color,
    })
}

/// Turns anything into a complete, valid set of filters. A rule without a time gets the clock's now.
pub fn sanitize(input: &Value) -> Value {
    sanitize_at(input, SystemClock.now_ms())
}

/// [`sanitize`] with the current time given (stamped on rules that have no valid `at`).
pub fn sanitize_at(input: &Value, now: u64) -> Value {
    let empty = Map::new();
    let src = as_map(Some(input)).unwrap_or(&empty);
    let mut used = HashSet::new();
    let mut rules = Vec::new();
    for r in src.get("rules").and_then(Value::as_array).into_iter().flatten() {
        if rules.len() >= RULES_MAX {
            break;
        }
        if let Some(rule) = sanitize_rule(r, &mut used, now) {
            rules.push(rule);
        }
    }
    json!({
        "censor": sanitize_censor(src.get("censor")),
        "rules": rules,
        "commands": sanitize_commands(src.get("commands")),
        "antispam": sanitize_antispam(src.get("antispam")),
        "highlight": sanitize_highlight(src.get("highlight")),
    })
}

// ---- patches

/// Applies single-rule edits in order to `rules`.
///
/// `{op: "upsert", rule}` replaces the rule with the same id in place or appends (while there is
/// room); `{op: "remove", id}` deletes it. Invalid operations are skipped. Because edits apply to
/// the list as it is *now*, a rule a moderator added by chat command meanwhile is not lost.
pub fn apply_rule_ops(rules: &[Value], ops: &Value, now: u64) -> Vec<Value> {
    let mut out: Vec<Value> = rules.iter().filter(|r| r.is_object()).cloned().collect();
    let Some(ops) = ops.as_array() else { return out };
    let id_of = |r: &Value| r.get("id").and_then(Value::as_str).map(str::to_string);
    for op in ops.iter().take(RULE_OPS_MAX) {
        match op.get("op").and_then(Value::as_str) {
            Some("remove") => {
                let Some(id) = op.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) else { continue };
                if let Some(i) = out.iter().position(|r| id_of(r).as_deref() == Some(id)) {
                    out.remove(i);
                }
            }
            Some("upsert") => {
                let Some(rule) = op.get("rule").filter(|r| r.is_object()) else { continue };
                let at = rule
                    .get("id")
                    .and_then(Value::as_str)
                    .and_then(|id| out.iter().position(|r| id_of(r).as_deref() == Some(id)));
                let mut used: HashSet<String> =
                    out.iter().enumerate().filter(|(j, _)| Some(*j) != at).filter_map(|(_, r)| id_of(r)).collect();
                let Some(clean) = sanitize_rule(rule, &mut used, now) else { continue };
                match at {
                    Some(i) => out[i] = clean,
                    None if out.len() < RULES_MAX => out.push(clean),
                    None => {}
                }
            }
            _ => {}
        }
    }
    out
}

/// Applies a change sent by a page to the current filters.
///
/// `censor`, `commands`, `antispam` and `highlight` are merged field by field over the current
/// section; `rules`, when an array, replaces the whole list (older panels); then `rule_ops` are
/// applied to the resulting list. The result is fully sanitized. Pass `&Value::Null` for no ops.
pub fn merge(current: &Value, patch: &Value, rule_ops: &Value) -> Value {
    merge_at(current, patch, rule_ops, SystemClock.now_ms())
}

/// [`merge`] with the current time given.
pub fn merge_at(current: &Value, patch: &Value, rule_ops: &Value, now: u64) -> Value {
    let cur = sanitize_at(current, now);
    let mut next = cur.as_object().cloned().unwrap_or_default();
    if let Some(p) = patch.as_object() {
        for key in SECTIONS {
            let Some(v) = p.get(key) else { continue };
            if key == "rules" {
                if v.is_array() {
                    next.insert(key.into(), v.clone());
                }
            } else if let Some(fields) = v.as_object() {
                let mut section = cur.get(key).and_then(Value::as_object).cloned().unwrap_or_default();
                section.extend(fields.iter().map(|(k, v)| (k.clone(), v.clone())));
                next.insert(key.into(), Value::Object(section));
            }
        }
    }
    let merged = sanitize_at(&Value::Object(next), now);
    if rule_ops.as_array().is_none_or(Vec::is_empty) {
        return merged;
    }
    let mut with_ops = merged.as_object().cloned().unwrap_or_default();
    let rules: Vec<Value> = merged.get("rules").and_then(Value::as_array).cloned().unwrap_or_default();
    with_ops.insert("rules".into(), Value::Array(apply_rule_ops(&rules, rule_ops, now)));
    sanitize_at(&Value::Object(with_ops), now)
}

/// Makes every image with the address `from` one of the uploaded images, `/img/<name>`. Works on
/// filters as they are stored, sanitized or not. Tells whether there was any.
pub fn replace_image(filters: &mut Value, from: &str, to: &str) -> bool {
    fn swap(holder: Option<&mut Value>, from: &str, to: &str) -> bool {
        let Some(image) = holder.and_then(|h| h.get_mut("image")) else { return false };
        let Some(mut clean) = sanitize_image(image).filter(|clean| clean["url"] == from) else { return false };
        clean["url"] = to.into();
        let Some(local) = sanitize_image(&clean) else { return false };
        *image = local;
        true
    }
    let mut found = false;
    for rule in filters.get_mut("rules").and_then(Value::as_array_mut).into_iter().flatten() {
        found |= swap(Some(rule), from, to);
    }
    let mut censor = filters.get_mut("censor");
    found |= swap(censor.as_deref_mut(), from, to);
    let Some(censor) = censor else { return found };
    for group in censor.get_mut("groups").and_then(Value::as_object_mut).into_iter().flat_map(Map::values_mut) {
        found |= swap(Some(group), from, to);
    }
    for word in censor.get_mut("extra").and_then(Value::as_array_mut).into_iter().flatten() {
        found |= swap(Some(word), from, to);
    }
    found
}

/// Every image address the filters can show, so they can be fetched before they are needed:
/// rule images, the censor image, group images and extra-word images (no duplicates).
pub fn image_urls(filters: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |image: Option<&Value>| {
        if let Some(url) = image.and_then(|i| i.get("url")).and_then(Value::as_str).filter(|u| !u.is_empty())
            && !out.iter().any(|u| u == url)
        {
            out.push(url.to_string());
        }
    };
    for r in filters.get("rules").and_then(Value::as_array).into_iter().flatten() {
        add(r.get("image"));
    }
    let censor = filters.get("censor");
    add(censor.and_then(|c| c.get("image")));
    for g in censor.and_then(|c| c.get("groups")).and_then(Value::as_object).into_iter().flat_map(Map::values) {
        add(g.get("image"));
    }
    for w in censor.and_then(|c| c.get("extra")).and_then(Value::as_array).into_iter().flatten() {
        add(w.get("image"));
    }
    out
}
