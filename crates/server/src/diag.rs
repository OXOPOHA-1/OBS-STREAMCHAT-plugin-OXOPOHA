//! Diagnostics: the log file, page error reports, raw event capture and the report a user can send.
//!
//! Everything here exists so that a streamer who says "the chat does not work" can hand over one
//! text file that answers most questions: what is connected, what the pages saw, and the recent
//! log. Secrets never reach that file: proxy credentials and tokens are removed on the way. People
//! attach it to public pages, so links to broadcasts are shortened and the name of the Windows
//! account is taken out too.

use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::HeaderMap;
use axum::http::header::USER_AGENT;
use axum::response::Response;
use axum::routing::{get, post};
use parking_lot::Mutex;
use serde_json::{Map, Value, json};
use streamchat_core::hub::Hub;
use streamchat_core::model::{State as LineState, Status};
use streamchat_core::services::RawLog;
use streamchat_core::t;

use crate::app::{Paths, Shared};
use crate::http::{body_object, download, fail, ok};
use crate::proxy;

/// `app.log` is renamed to `app.old.log` when it grows past this size.
const LOG_MAX: u64 = 2 * 1024 * 1024;
/// How often (in lines) the log writer checks that its file still exists.
const LOG_CHECK_EVERY: u32 = 64;
/// Body limit of `POST /api/client-report`.
const CLIENT_REPORT_MAX: usize = 4096;
/// Pages whose latest report is kept.
const PAGE_REPORTS: usize = 40;
/// Raw capture: how long one switch-on lasts, the size cap and how many older files are kept.
const RAW_DURATION_MS: u64 = 30 * 60 * 1000;
const RAW_MAX: u64 = 20 * 1024 * 1024;
const RAW_KEEP: usize = 4;
/// Lines waiting for the raw capture writer; beyond this, events are dropped rather than block.
const RAW_QUEUE: usize = 4096;
const RAW_STATUS_KEY: &str = "app:rawlog";
/// Lines of the log included in the report.
const REPORT_LOG_LINES: usize = 300;
/// The report is cut to about this size (the middle of the log goes first).
const REPORT_MAX: usize = 2_000_000;

type Section = Arc<dyn Fn() -> String + Send + Sync>;

/// Diagnostic state shared by the routes below and the rest of the application.
pub struct Diag {
    reports: PathBuf,
    log: Mutex<LogFile>,
    pages: Mutex<VecDeque<(String, Value)>>,
    raw: Arc<RawCapture>,
    sections: Mutex<Vec<(String, Section)>>,
    started: Instant,
}

impl Diag {
    pub fn new(paths: &Paths) -> Diag {
        Diag {
            reports: paths.reports.clone(),
            log: Mutex::new(LogFile::new(&paths.logs)),
            pages: Mutex::new(VecDeque::new()),
            raw: Arc::new(RawCapture::new(&paths.logs, &paths.root)),
            sections: Mutex::new(Vec::new()),
            started: Instant::now(),
        }
    }

    /// Appends one line to `app.log` (a line break is added when missing). Never fails loudly:
    /// a log that cannot be written must not take anything else down.
    pub fn append(&self, line: &str) {
        self.log.lock().write(line);
    }

    /// Formats a log record as `YYYY-MM-DD HH:MM:SS [target] message` (local time; warnings and
    /// errors carry `WARN` / `ERROR` before the message) and appends it to `app.log`.
    pub fn log_line(&self, level: log::Level, target: &str, message: &str) {
        let marker = match level {
            log::Level::Error => "ERROR ",
            log::Level::Warn => "WARN ",
            _ => "",
        };
        self.append(&format!("{} [{target}] {marker}{message}", local_time::LocalTime::now().text()));
    }

    /// Adds a section to the diagnostic report; `f` is called each time a report is made.
    /// A section with the same title replaces the earlier one.
    pub fn add_section(&self, title: &str, f: impl Fn() -> String + Send + Sync + 'static) {
        let mut sections = self.sections.lock();
        sections.retain(|(t, _)| t != title);
        sections.push((title.to_string(), Arc::new(f)));
    }

    /// The raw event capture, for connectors (`Services::rawlog`).
    pub fn raw_log(&self) -> Arc<dyn RawLog> {
        self.raw.clone()
    }

    /// The latest report of each page, oldest first (as kept for the diagnostic report).
    pub fn page_reports(&self) -> Vec<Value> {
        self.pages.lock().iter().map(|(_, r)| r.clone()).collect()
    }

    /// Keeps the latest report of a page, with every field cut to size.
    fn page_report(&self, body: &Map<String, Value>, user_agent: &str, now: u64) {
        let report = clean_page_report(body, user_agent, now);
        let key = match report["pid"].as_str() {
            Some(pid) if !pid.is_empty() => pid.to_string(),
            _ => format!("{}|{}", report["kind"].as_str().unwrap_or(""), report["ua"].as_str().unwrap_or("")),
        };
        let mut pages = self.pages.lock();
        pages.retain(|(k, _)| *k != key);
        pages.push_back((key, report));
        while pages.len() > PAGE_REPORTS {
            pages.pop_front();
        }
    }
}

// ---- local time

/// Local calendar time for file names, log lines and the report, without a time-zone database.
pub(crate) mod local_time {
    use std::time::{SystemTime, UNIX_EPOCH};

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) struct LocalTime {
        pub year: i32,
        pub month: u32,
        pub day: u32,
        pub hour: u32,
        pub minute: u32,
        pub second: u32,
    }

    fn unix_now() -> i64 {
        SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
    }

    /// Days since 1970-01-01 of a proleptic Gregorian date.
    fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
        let y = i64::from(year) - i64::from(month <= 2);
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let mp = (i64::from(month) + 9) % 12;
        let doy = (153 * mp + 2) / 5 + i64::from(day) - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }

    impl LocalTime {
        /// Calendar fields of a moment in UTC.
        pub(crate) fn utc(unix_secs: i64) -> LocalTime {
            let days = unix_secs.div_euclid(86_400);
            let secs = unix_secs.rem_euclid(86_400) as u32;
            let z = days + 719_468;
            let era = z.div_euclid(146_097);
            let doe = z.rem_euclid(146_097);
            let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
            let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
            let mp = (5 * doy + 2) / 153;
            let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
            let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
            let year = (yoe + era * 400 + i64::from(month <= 2)) as i32;
            LocalTime { year, month, day, hour: secs / 3600, minute: secs % 3600 / 60, second: secs % 60 }
        }

        /// The current local time (UTC where the local zone cannot be read).
        pub(crate) fn now() -> LocalTime {
            #[cfg(windows)]
            {
                let mut st = windows_sys::Win32::Foundation::SYSTEMTIME {
                    wYear: 0,
                    wMonth: 0,
                    wDayOfWeek: 0,
                    wDay: 0,
                    wHour: 0,
                    wMinute: 0,
                    wSecond: 0,
                    wMilliseconds: 0,
                };
                // SAFETY: GetLocalTime only writes the structure it is given.
                unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut st) };
                LocalTime {
                    year: i32::from(st.wYear),
                    month: u32::from(st.wMonth),
                    day: u32::from(st.wDay),
                    hour: u32::from(st.wHour),
                    minute: u32::from(st.wMinute),
                    second: u32::from(st.wSecond),
                }
            }
            #[cfg(not(windows))]
            {
                LocalTime::utc(unix_now())
            }
        }

        /// The local time of a moment given in Unix milliseconds, using today's UTC offset.
        pub(crate) fn at_ms(ms: u64) -> LocalTime {
            let now = LocalTime::now();
            let local_secs = days_from_civil(now.year, now.month, now.day) * 86_400
                + i64::from(now.hour * 3600 + now.minute * 60 + now.second);
            // Offsets are whole minutes; rounding absorbs the second that may pass between reads.
            let offset = (local_secs - unix_now() + 30).div_euclid(60) * 60;
            LocalTime::utc((ms / 1000) as i64 + offset)
        }

        /// `YYYYMMDD-HHMM`, for file names.
        pub(crate) fn stamp(&self) -> String {
            format!("{:04}{:02}{:02}-{:02}{:02}", self.year, self.month, self.day, self.hour, self.minute)
        }

        /// `YYYY-MM-DD HH:MM:SS`, for logs and reports.
        pub(crate) fn text(&self) -> String {
            format!(
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                self.year, self.month, self.day, self.hour, self.minute, self.second
            )
        }

        /// `HH:MM:SS`.
        pub(crate) fn clock(&self) -> String {
            format!("{:02}:{:02}:{:02}", self.hour, self.minute, self.second)
        }

        /// `DD.MM.YYYY HH:MM`, as people read dates in the interface.
        pub(crate) fn date_minutes(&self) -> String {
            format!("{:02}.{:02}.{:04} {:02}:{:02}", self.day, self.month, self.year, self.hour, self.minute)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn conversions() {
            let t = LocalTime::utc(1_796_378_400);
            assert_eq!((t.year, t.month, t.day, t.hour), (2026, 12, 4, 10));
            assert_eq!(LocalTime::utc(951_782_399).text(), "2000-02-28 23:59:59");
            assert_eq!(LocalTime::utc(0).date_minutes(), "01.01.1970 00:00");
            for secs in [0, 951_782_399, 1_796_378_400, -86_400] {
                let c = LocalTime::utc(secs);
                let back = days_from_civil(c.year, c.month, c.day) * 86_400
                    + i64::from(c.hour * 3600 + c.minute * 60 + c.second);
                assert_eq!(back, secs);
            }
            assert_eq!(LocalTime::now().stamp().len(), 13);
        }
    }
}

/// `HH:MM:SS` of a moment in Unix milliseconds, or `?` when unknown.
fn time_of(ms: u64) -> String {
    if ms == 0 { "?".into() } else { local_time::LocalTime::at_ms(ms).clock() }
}

// ---- secrets in text

fn starts_with_ignore_case(hay: &[u8], needle: &[u8]) -> bool {
    hay.len() >= needle.len() && hay.iter().zip(needle).all(|(a, b)| a.eq_ignore_ascii_case(b))
}

/// Skips `\\*["']` (any backslashes, then a quote) at `i`; returns `i` unchanged when absent.
fn skip_quote(s: &[u8], i: usize) -> usize {
    let mut j = i;
    while s.get(j) == Some(&b'\\') {
        j += 1;
    }
    if matches!(s.get(j), Some(b'"' | b'\'')) { j + 1 } else { i }
}

/// Where the value of `keyword` starts if `keyword` at `at` is followed by `= value` or `: value`
/// (quotes, escaped quotes and spaces around the separator allowed).
fn value_start(s: &[u8], at: usize, keyword: &[u8]) -> Option<usize> {
    let mut i = skip_quote(s, at + keyword.len());
    while s.get(i).is_some_and(u8::is_ascii_whitespace) {
        i += 1;
    }
    if !matches!(s.get(i), Some(b'=' | b':')) {
        return None;
    }
    i += 1;
    while s.get(i).is_some_and(u8::is_ascii_whitespace) {
        i += 1;
    }
    Some(skip_quote(s, i))
}

/// Replaces the values of `token…` and `Authorization` fields with `***`, whether they appear as
/// `token=…` in a query, `"token":"…"` in JSON or JSON inside a JSON string (escaped quotes).
pub(crate) fn redact(text: &str) -> String {
    let s = text.as_bytes();
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        // A token ends at the next separator or space; an Authorization value may contain spaces.
        let keyword: Option<(&[u8], bool)> = if starts_with_ignore_case(&s[i..], b"token") {
            Some((b"token", false))
        } else if starts_with_ignore_case(&s[i..], b"authorization") {
            Some((b"authorization", true))
        } else {
            None
        };
        if let Some((keyword, spaces)) = keyword
            && let Some(start) = value_start(s, i, keyword)
        {
            let in_value = |c: u8| match c {
                b'"' | b'\'' | b'\\' | b',' | b'}' | b'\r' | b'\n' => false,
                b'&' => spaces,
                c if c.is_ascii_whitespace() => spaces,
                _ => true,
            };
            let end = start + s[start..].iter().take_while(|c| in_value(**c)).count();
            if end > start {
                out.extend_from_slice(&s[i..start]);
                out.extend_from_slice(b"***");
                i = end;
                continue;
            }
        }
        out.push(s[i]);
        i += 1;
    }
    // Only whole runs of bytes were replaced, and every boundary is an ASCII byte.
    String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

/// Hides credentials in addresses: `scheme://user:pass@host` and `user:pass@host:port`.
pub(crate) fn hide_auth(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (n, word) in text.split(' ').enumerate() {
        if n > 0 {
            out.push(' ');
        }
        out.push_str(&hide_auth_word(word));
    }
    out
}

fn hide_auth_word(word: &str) -> String {
    let Some(at) = word.rfind('@') else { return word.to_string() };
    let (before, host) = (&word[..at], &word[at + 1..]);
    // `…//credentials@host`
    if let Some(slashes) = before.rfind("//") {
        let creds = &before[slashes + 2..];
        if !creds.contains('/') {
            return format!("{}//***@{host}", &before[..slashes]);
        }
    }
    // `credentials@host:port`, possibly after a quote, `«` or `=`.
    let looks_like_host = host
        .rsplit_once(':')
        .map(|(h, port)| {
            let digits = port.chars().take_while(char::is_ascii_digit).count();
            !h.is_empty()
                && (1..=5).contains(&digits)
                && h.chars().all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ':' | '[' | ']'))
        })
        .unwrap_or(false);
    if !looks_like_host {
        return word.to_string();
    }
    let lead_len =
        before.rfind(['"', '«', '=']).map_or(0, |p| p + before[p..].chars().next().map_or(1, char::len_utf8));
    format!("{}***@{host}", &before[..lead_len])
}

/// Characters of a broadcast id left in the report: enough to tell two broadcasts apart, not enough
/// to open one that is not public.
const VIDEO_ID_SHOWN: usize = 4;

fn short_id(id: &str) -> String {
    format!("{}…", id.chars().take(VIDEO_ID_SHOWN).collect::<String>())
}

/// Shortens what looks like a YouTube video id (11 characters of `[A-Za-z0-9_-]`, not a plain
/// word) in a log line of the YouTube connector.
fn shorten_ids(line: &str) -> String {
    let id_char = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(start) = rest.find(id_char) {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let end = rest.find(|c| !id_char(c)).unwrap_or(rest.len());
        let word = &rest[..end];
        if word.len() == 11 && word.bytes().any(|b| b.is_ascii_uppercase() || b.is_ascii_digit()) {
            out.push_str(&short_id(word));
        } else {
            out.push_str(word);
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// Replaces the user's home folder, whose name is the name of the account, with `label`.
fn hide_home(text: String, home: &str, label: &str) -> String {
    let home = home.trim_end_matches(['\\', '/']);
    if home.len() < 4 {
        return text;
    }
    let mut text = text;
    // As written, with the other slashes, and inside JSON.
    for form in [home.to_string(), home.replace('\\', "/"), home.replace('\\', "\\\\")] {
        let needle = form.to_ascii_lowercase();
        let hay = text.to_ascii_lowercase();
        let mut out = String::with_capacity(text.len());
        let mut from = 0;
        for (at, _) in hay.match_indices(&needle) {
            let end = at + needle.len();
            // `C:\Users\Ann` is not a part of `C:\Users\Anna`.
            if text[end..].starts_with(|c: char| c.is_alphanumeric() || c == '_' || c == '-') {
                continue;
            }
            out.push_str(&text[from..at]);
            out.push_str(label);
            from = end;
        }
        out.push_str(&text[from..]);
        text = out;
    }
    text
}

/// The last pass over the whole report: what must not be in it wherever it came from.
fn scrub(shared: &Shared, mut text: String) -> String {
    let config = shared.config.get();
    let mut ids: Vec<String> = Vec::new();
    for input in config.youtube_videos.iter().chain(&config.youtube) {
        match streamchat_youtube::parse_input(input, true) {
            Some(streamchat_youtube::Target::Video(id)) => ids.push(id),
            Some(streamchat_youtube::Target::Channel(entry)) => ids.extend(entry.video_id),
            None => {}
        }
    }
    ids.extend(shared.hub.statuses().into_iter().flat_map(|s| s.streams.unwrap_or_default()).map(|x| x.id));
    for id in ids.iter().filter(|id| id.len() > VIDEO_ID_SHOWN) {
        text = text.replace(id.as_str(), &short_id(id));
    }
    // A proxy that cannot be read may be a password in any place.
    if config.proxy.len() > 5 && proxy::is_secret(&config.proxy) {
        text = text.replace(&config.proxy, &proxy::mask(&config.proxy));
    }
    let (var, label) = if cfg!(windows) { ("USERPROFILE", "%USERPROFILE%") } else { ("HOME", "~") };
    match std::env::var(var) {
        Ok(home) => hide_home(text, &home, label),
        Err(_) => text,
    }
}

// ---- the log file

struct LogFile {
    dir: PathBuf,
    path: PathBuf,
    file: Option<File>,
    size: u64,
    writes: u32,
}

impl LogFile {
    fn new(dir: &Path) -> LogFile {
        LogFile { dir: dir.to_path_buf(), path: dir.join("app.log"), file: None, size: 0, writes: 0 }
    }

    fn open(&mut self) -> Option<&mut File> {
        if self.file.is_none() {
            let _ = fs::create_dir_all(&self.dir);
            let file = OpenOptions::new().create(true).append(true).open(&self.path).ok()?;
            self.size = file.metadata().map(|m| m.len()).unwrap_or(0);
            self.file = Some(file);
        }
        self.file.as_mut()
    }

    fn write(&mut self, line: &str) {
        let mut bytes = line.as_bytes().to_vec();
        if !line.ends_with('\n') {
            bytes.push(b'\n');
        }
        // A folder deleted while the program runs: the open handle would write into nothing.
        self.writes = self.writes.wrapping_add(1);
        if self.writes.is_multiple_of(LOG_CHECK_EVERY) && !self.path.exists() {
            self.file = None;
        }
        let mut written = self.open().is_some_and(|f| f.write_all(&bytes).is_ok());
        if !written {
            self.file = None;
            written = self.open().is_some_and(|f| f.write_all(&bytes).is_ok());
        }
        if written {
            self.size += bytes.len() as u64;
            if self.size > LOG_MAX {
                self.file = None;
                let _ = fs::rename(&self.path, self.dir.join("app.old.log"));
                self.size = 0;
            }
        }
    }
}

/// The last `n` lines of the log, continuing into the previous file when the current one is short.
fn log_tail(logs: &Path, n: usize) -> Vec<String> {
    let read = |name: &str| -> Vec<String> {
        fs::read(logs.join(name))
            .map(|b| String::from_utf8_lossy(&b).lines().filter(|l| !l.is_empty()).map(str::to_string).collect())
            .unwrap_or_default()
    };
    let mut lines = read("app.log");
    if lines.len() < n {
        let mut older = read("app.old.log");
        older.append(&mut lines);
        lines = older;
    }
    let skip = lines.len().saturating_sub(n);
    lines.split_off(skip)
}

// ---- page reports

fn clean_text(v: Option<&Value>, max: usize) -> String {
    match v {
        Some(Value::String(s)) => s.chars().map(|c| if c.is_control() { ' ' } else { c }).take(max).collect(),
        _ => String::new(),
    }
}

/// A number from a page (numbers and numeric strings), rounded; `null` otherwise.
fn clean_number(v: Option<&Value>) -> Value {
    let n = match v {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) if !s.trim().is_empty() => s.trim().parse::<f64>().ok(),
        Some(Value::Bool(b)) => Some(f64::from(u8::from(*b))),
        _ => None,
    };
    match n.filter(|n| n.is_finite()) {
        Some(n) => json!(n.round() as i64),
        None => Value::Null,
    }
}

fn clean_page_report(body: &Map<String, Value>, user_agent: &str, now: u64) -> Value {
    let errors: Vec<Value> = match body.get("errors") {
        Some(Value::Array(list)) => {
            let skip = list.len().saturating_sub(20);
            list[skip..]
                .iter()
                .map(|e| json!({ "at": clean_number(e.get("at")), "msg": clean_text(e.get("msg"), 400) }))
                .collect()
        }
        _ => Vec::new(),
    };
    let images: Map<String, Value> = match body.get("imgErrors") {
        Some(Value::Object(o)) => o
            .iter()
            .take(30)
            .map(|(host, n)| (host.chars().filter(|c| !c.is_control()).take(100).collect(), clean_number(Some(n))))
            .collect(),
        _ => Map::new(),
    };
    let obs = match body.get("obs") {
        Some(Value::Object(o)) => json!({ "pluginVersion": clean_text(o.get("pluginVersion"), 40) }),
        _ => Value::Null,
    };
    json!({
        "at": now,
        "pid": clean_text(body.get("pid"), 64),
        "kind": clean_text(body.get("kind"), 20),
        "page": clean_text(body.get("page"), 200),
        "ua": clean_text(Some(&json!(user_agent)), 300),
        "obs": obs,
        "errors": errors,
        "imgErrors": images,
        "animated": clean_number(body.get("animated")),
        "w": clean_number(body.get("w")),
        "h": clean_number(body.get("h")),
    })
}

// ---- raw event capture

struct Capture {
    path: PathBuf,
    until: u64,
    bytes: u64,
    generation: u64,
    hub: Arc<Hub>,
    lines: SyncSender<String>,
    writer: Option<JoinHandle<()>>,
}

/// Raw platform events written to `logs/raw-<stamp>.jsonl` while switched on. Connectors hold it as
/// `Arc<dyn RawLog>`; recording never blocks them (lines go to a writer thread).
struct RawCapture {
    logs: PathBuf,
    root: PathBuf,
    on: AtomicBool,
    generation: AtomicU64,
    capture: Mutex<Option<Capture>>,
}

impl RawLog for RawCapture {
    fn enabled(&self) -> bool {
        self.on.load(Ordering::Relaxed)
    }

    fn record(&self, source: &str, payload: &str) {
        if !self.enabled() {
            return;
        }
        let stop_reason = {
            let mut guard = self.capture.lock();
            let Some(c) = guard.as_mut() else { return };
            let now = c.hub.now();
            if now >= c.until {
                Some("30 minutes passed")
            } else {
                let frame = serde_json::from_str::<Value>(payload).unwrap_or_else(|_| json!(payload));
                let mut line = redact(&json!({ "at": now, "src": source, "frame": frame }).to_string());
                line.push('\n');
                c.bytes += line.len() as u64;
                if c.bytes > RAW_MAX {
                    Some("the file reached 20 MB")
                } else {
                    match c.lines.try_send(line) {
                        Ok(()) | Err(TrySendError::Full(_)) => None,
                        Err(TrySendError::Disconnected(_)) => Some("the file cannot be written"),
                    }
                }
            }
        };
        if let Some(reason) = stop_reason {
            self.stop(reason, false);
        }
    }
}

/// What `/api/rawlog` answers.
fn raw_state_json(on: bool, until: u64, file: &str) -> Value {
    json!({ "on": on, "until": until, "file": file })
}

fn write_lines(file: File, lines: Receiver<String>) {
    let mut out = BufWriter::new(file);
    while let Ok(line) = lines.recv() {
        if out.write_all(line.as_bytes()).is_err() {
            return;
        }
        // Write out whenever the queue is drained, so a crash loses little.
        let mut failed = false;
        while let Ok(more) = lines.try_recv() {
            failed |= out.write_all(more.as_bytes()).is_err();
        }
        if failed || out.flush().is_err() {
            return;
        }
    }
    let _ = out.flush();
}

impl RawCapture {
    fn new(logs: &Path, root: &Path) -> RawCapture {
        RawCapture {
            logs: logs.to_path_buf(),
            root: root.to_path_buf(),
            on: AtomicBool::new(false),
            generation: AtomicU64::new(0),
            capture: Mutex::new(None),
        }
    }

    fn relative(&self, path: &Path) -> String {
        path.strip_prefix(&self.root).unwrap_or(path).display().to_string()
    }

    fn state(&self) -> Value {
        match &*self.capture.lock() {
            Some(c) => raw_state_json(true, c.until, &self.relative(&c.path)),
            None => raw_state_json(false, 0, ""),
        }
    }

    fn show_status(&self, hub: &Hub, until: u64, path: &Path) {
        let left = until.saturating_sub(hub.now()).div_ceil(60_000).max(1);
        hub.set_status(
            RAW_STATUS_KEY,
            Status::new("app", t!("RawLog.Status.Channel"), LineState::Wait, t!("RawLog.Status.Text", n = left))
                .detail(t!("RawLog.Status.Detail", file = self.relative(path))),
        );
    }

    /// Starts capturing for 30 minutes, or extends a running capture. Returns the generation of a
    /// newly started capture (for its timer), `None` when an existing one was extended.
    fn start(&self, hub: &Arc<Hub>) -> std::io::Result<Option<u64>> {
        let mut guard = self.capture.lock();
        if let Some(c) = guard.as_mut() {
            c.until = hub.now() + RAW_DURATION_MS;
            self.show_status(hub, c.until, &c.path);
            return Ok(None);
        }
        fs::create_dir_all(&self.logs)?;
        let mut older: Vec<String> = fs::read_dir(&self.logs)?
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.starts_with("raw-") && n.ends_with(".jsonl"))
            .collect();
        older.sort();
        let excess = older.len().saturating_sub(RAW_KEEP);
        for name in older.into_iter().take(excess) {
            let _ = fs::remove_file(self.logs.join(name));
        }
        let path = self.logs.join(format!("raw-{}.jsonl", local_time::LocalTime::now().stamp()));
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        let (tx, rx) = std::sync::mpsc::sync_channel(RAW_QUEUE);
        let writer =
            std::thread::Builder::new().name("stream-chat-rawlog".into()).spawn(move || write_lines(file, rx))?;
        let generation = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        let until = hub.now() + RAW_DURATION_MS;
        log::info!(target: "app", "raw event capture on for 30 minutes: {}", self.relative(&path));
        self.show_status(hub, until, &path);
        *guard = Some(Capture { path, until, bytes: 0, generation, hub: hub.clone(), lines: tx, writer: Some(writer) });
        self.on.store(true, Ordering::Relaxed);
        Ok(Some(generation))
    }

    /// Stops capturing. With `wait`, returns only once every recorded line is in the file.
    fn stop(&self, reason: &str, wait: bool) {
        let Some(mut c) = self.capture.lock().take() else { return };
        self.on.store(false, Ordering::Relaxed);
        let writer = c.writer.take();
        let (path, bytes, hub) = (c.path.clone(), c.bytes, c.hub.clone());
        // Dropping the sender ends the writer thread once it has written what is queued.
        drop(c);
        if wait && let Some(w) = writer {
            let _ = w.join();
        }
        hub.drop_status(RAW_STATUS_KEY);
        log::info!(target: "app", "raw event capture off ({reason}): {}, {} KiB", self.relative(&path), bytes / 1024);
    }

    /// Called every minute while capture `generation` runs: refreshes the status line and stops
    /// capturing when time is up. Returns `false` when this capture is over.
    fn tick(&self, generation: u64) -> bool {
        let expired = {
            let guard = self.capture.lock();
            match &*guard {
                Some(c) if c.generation == generation => {
                    if c.hub.now() >= c.until {
                        true
                    } else {
                        self.show_status(&c.hub, c.until, &c.path);
                        return true;
                    }
                }
                _ => return false,
            }
        };
        if expired {
            self.stop("30 minutes passed", false);
        }
        false
    }

    fn summary(&self) -> Option<(String, u64)> {
        self.capture.lock().as_ref().map(|c| (self.relative(&c.path), c.bytes))
    }
}

// ---- the report

/// The proxy for the report: its address only, never credentials.
fn proxy_summary(setting: &str) -> String {
    match proxy::place(setting) {
        Some(address) if proxy::is_secret(setting) => t!("Report.Proxy.Auth", address = address),
        Some(address) => t!("Report.Proxy.Set", address = address),
        None if proxy::is_secret(setting) => t!("Report.Proxy.Bad"),
        None => t!("Report.Proxy.None"),
    }
}

fn settings_lines(shared: &Shared) -> Vec<String> {
    let config = shared.config.get();
    let channels = |label: &str, list: &[String]| {
        if list.is_empty() {
            t!("Report.Channels.None", platform = label)
        } else {
            t!("Report.Channels", platform = label, n = list.len(), names = list.join(", "))
        }
    };
    let rules: Vec<String> = match &config.filters {
        Value::Object(o) => o
            .iter()
            .filter_map(|(k, v)| {
                v.as_array().map(|a| format!("{} {}", k.chars().take(40).collect::<String>(), a.len()))
            })
            .collect(),
        _ => Vec::new(),
    };
    let hidden = config.hidden_users.split(',').filter(|s| !s.trim().is_empty()).count();
    vec![
        channels("YouTube", &config.youtube),
        channels(&t!("Report.YoutubeVideos"), &config.youtube_videos),
        channels("Twitch", &config.twitch),
        channels("Kick", &config.kick),
        proxy_summary(&config.proxy),
        t!("Report.Styles", n = config.styles.len(), id = config.default_style),
        t!("Report.Hidden", n = hidden),
        if rules.is_empty() { t!("Report.Rules.None") } else { t!("Report.Rules", list = rules.join(", ")) },
    ]
}

fn status_lines(shared: &Shared) -> Vec<String> {
    let statuses = shared.hub.statuses();
    if statuses.is_empty() {
        return vec![t!("Report.NoStatuses")];
    }
    let mut lines = Vec::new();
    for s in statuses {
        let state = serde_json::to_value(s.state).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        lines.push(hide_auth(&format!("[{state}] {} · {}: {} ({})", s.key, s.channel, s.text, time_of(s.updated))));
        if let Some(detail) = &s.detail {
            lines.push(format!("    {}", hide_auth(detail)));
        }
        for x in s.streams.iter().flatten() {
            let state =
                serde_json::to_value(x.state).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
            lines.push(format!("    {} «{}» — {state}: {}", x.id, x.title, x.text));
        }
    }
    lines
}

fn page_lines(shared: &Shared) -> Vec<String> {
    let counts = serde_json::to_value(shared.hub.counts()).unwrap_or(Value::Null);
    let counts: Vec<String> =
        counts.as_object().into_iter().flatten().map(|(k, v)| format!("{k} {}", v.as_u64().unwrap_or(0))).collect();
    let mut lines = vec![t!("Report.Now", counts = counts.join(", "))];
    for c in shared.hub.clients() {
        let ua = if c.ua.is_empty() { t!("Report.NoUa") } else { c.ua.clone() };
        let pid = c.pid.map(|p| format!(" {p}")).unwrap_or_default();
        let view = c.view.map(|v| format!(" [{v}]")).unwrap_or_default();
        lines.push(format!("- {}{pid}{view}, {}: {ua}", c.kind, time_of(c.since)));
    }
    let reports = shared.diag.page_reports();
    if !reports.is_empty() {
        lines.push(String::new());
        lines.push(t!("Report.PageReports"));
    }
    let num = |v: &Value| v.as_i64().map_or_else(|| "?".to_string(), |n| n.to_string());
    for r in reports {
        let text = |k: &str| r[k].as_str().unwrap_or("").to_string();
        lines.push(t!(
            "Report.PageLine",
            kind = text("kind"),
            pid = text("pid"),
            time = time_of(r["at"].as_u64().unwrap_or(0)),
            page = text("page"),
            w = num(&r["w"]),
            h = num(&r["h"]),
            animated = num(&r["animated"])
        ));
        lines.push(format!("    UA: {}", text("ua")));
        let images: Vec<String> = r["imgErrors"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, n)| n.as_i64().is_some_and(|n| n != 0))
            .map(|(h, n)| format!("{h} {}", num(n)))
            .collect();
        if !images.is_empty() {
            lines.push(format!("    {}", t!("Report.ImgErrors", list = images.join(", "))));
        }
        for e in r["errors"].as_array().into_iter().flatten() {
            let at = time_of(e["at"].as_u64().unwrap_or(0));
            lines.push(format!("    {}", t!("Report.PageError", time = at, msg = e["msg"].as_str().unwrap_or(""))));
        }
    }
    lines
}

fn program_lines(shared: &Shared) -> Vec<String> {
    let host = shared.host.info();
    let host_text =
        if host.kind == "obs" { t!("Report.Host.Obs", version = host.version) } else { t!("Report.Host.Standalone") };
    vec![
        t!("Report.Version", version = env!("CARGO_PKG_VERSION"), build = shared.build),
        t!("Report.Folder", path = shared.paths.root.display()),
        t!(
            "Report.System",
            os = std::env::consts::OS,
            arch = std::env::consts::ARCH,
            host = host_text,
            locale = host.locale
        ),
        t!(
            "Report.Uptime",
            n = shared.diag.started.elapsed().as_secs() / 60,
            port = shared.port,
            lang = streamchat_core::i18n::lang().code()
        ),
    ]
}

fn state_lines(shared: &Shared) -> Vec<String> {
    let raw = match shared.diag.raw.summary() {
        Some((file, bytes)) => t!("Report.RawOn", file = file, kb = bytes / 1024),
        None => t!("Report.RawOff"),
    };
    vec![raw, t!("Report.Backups", n = shared.config.backups().len())]
}

/// Cuts `text` to about `max` bytes by dropping its middle, on character boundaries.
fn cut_middle(text: String, max: usize) -> String {
    if text.len() <= max {
        return text;
    }
    let head_len = max / 10;
    let tail_len = max - head_len;
    let mut head_end = head_len;
    while !text.is_char_boundary(head_end) {
        head_end -= 1;
    }
    let mut tail_start = text.len() - tail_len;
    while !text.is_char_boundary(tail_start) {
        tail_start += 1;
    }
    format!("{}\n…\n{}", &text[..head_end], &text[tail_start..])
}

fn log_lines(logs: &Path) -> Vec<String> {
    let clean = |line: &String| {
        let line = redact(&hide_auth(line));
        if line.contains("[youtube]") { shorten_ids(&line) } else { line }
    };
    log_tail(logs, REPORT_LOG_LINES).iter().map(clean).collect()
}

/// The plain-text diagnostic report (line ends `\n`). Reads files: call it off the async runtime.
pub fn report_text(shared: &Shared) -> String {
    let mut out: Vec<String> =
        vec![t!("Report.Title", time = local_time::LocalTime::now().text()), t!("Report.Privacy")];
    let mut part = |title: &str, lines: Vec<String>| {
        out.push(String::new());
        out.push(format!("==== {title} ===="));
        out.extend(lines);
    };
    part(&t!("Report.Program"), program_lines(shared));
    part(&t!("Report.Settings"), settings_lines(shared));
    part(&t!("Report.Statuses"), status_lines(shared));
    part(&t!("Report.Pages"), page_lines(shared));
    part(&t!("Report.State"), state_lines(shared));
    let sections: Vec<(String, Section)> = shared.diag.sections.lock().clone();
    for (title, f) in sections {
        // A section belongs to another part of the program: its failure must not lose the report.
        let text = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f()))
            .unwrap_or_else(|_| t!("Report.SectionFailed"));
        part(&title, text.lines().map(|l| hide_auth(&redact(l))).collect());
    }
    let logs = shared.paths.logs.clone();
    part(&t!("Report.Log"), log_lines(&logs));
    let mut text = out.join("\n");
    text.push('\n');
    cut_middle(scrub(shared, text), REPORT_MAX)
}

/// The report as Notepad reads it best: UTF-8 with a byte-order mark and Windows line ends.
fn report_bytes(text: &str) -> Vec<u8> {
    let mut bytes = "\u{feff}".as_bytes().to_vec();
    bytes.extend_from_slice(text.replace("\r\n", "\n").replace('\n', "\r\n").as_bytes());
    bytes
}

fn report_name() -> String {
    format!("stream-chat-report-{}.txt", local_time::LocalTime::now().stamp())
}

// ---- routes

/// The routes of this module, merged into the main router.
pub fn routes() -> Router<Arc<Shared>> {
    Router::new()
        .route("/api/client-report", post(client_report).layer(DefaultBodyLimit::max(CLIENT_REPORT_MAX)))
        .route("/api/rawlog", get(rawlog_get).post(rawlog_post))
        .route("/api/report", get(report_get).post(report_post))
}

async fn client_report(
    State(shared): State<Arc<Shared>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let Ok(bytes) = body else { return fail(t!("Api.Err.TooLarge")) };
    let ua = headers.get(USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or("");
    shared.diag.page_report(&body_object(&bytes), ua, shared.hub.now());
    ok(json!({}))
}

async fn rawlog_get(State(shared): State<Arc<Shared>>) -> Response {
    ok(shared.diag.raw.state())
}

async fn rawlog_post(State(shared): State<Arc<Shared>>, bytes: Bytes) -> Response {
    let on = body_object(&bytes).get("on") == Some(&json!(true));
    let raw = shared.diag.raw.clone();
    if !on {
        let job = raw.clone();
        let _ = tokio::task::spawn_blocking(move || job.stop("switched off", true)).await;
        return ok(raw.state());
    }
    let hub = shared.hub.clone();
    let job = raw.clone();
    match tokio::task::spawn_blocking(move || job.start(&hub)).await {
        Ok(Ok(started)) => {
            if let Some(generation) = started {
                let timer = raw.clone();
                tokio::spawn(async move {
                    loop {
                        tokio::time::sleep(Duration::from_secs(60)).await;
                        if !timer.tick(generation) {
                            break;
                        }
                    }
                });
            }
            ok(raw.state())
        }
        Ok(Err(e)) => {
            log::warn!(target: "app", "raw event capture could not start: {e}");
            fail(t!("RawLog.Err.Start"))
        }
        Err(_) => fail(t!("RawLog.Err.Start")),
    }
}

async fn report_get(State(shared): State<Arc<Shared>>) -> Response {
    match tokio::task::spawn_blocking(move || report_text(&shared)).await {
        Ok(text) => download(report_bytes(&text), "text/plain; charset=utf-8", &report_name()),
        Err(_) => fail(t!("Report.Err.Write")),
    }
}

async fn report_post(State(shared): State<Arc<Shared>>) -> Response {
    let job = shared.clone();
    let written = tokio::task::spawn_blocking(move || {
        let text = report_text(&job);
        let path = job.diag.reports.join(report_name());
        fs::create_dir_all(&job.diag.reports)?;
        fs::write(&path, report_bytes(&text))?;
        Ok::<_, std::io::Error>(path)
    })
    .await;
    match written {
        Ok(Ok(path)) => {
            log::info!(target: "app", "report written: {}", path.display());
            let folder = shared.diag.reports.display().to_string();
            let host = shared.host.clone();
            let _ = tokio::task::spawn_blocking(move || host.open_external(&folder)).await;
            ok(json!({ "file": path.display().to_string() }))
        }
        Ok(Err(e)) => {
            log::warn!(target: "app", "report not written: {e}");
            fail(t!("Report.Err.Write"))
        }
        Err(_) => fail(t!("Report.Err.Write")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_redacted() {
        assert_eq!(redact("a?token=abc&b=1"), "a?token=***&b=1");
        assert_eq!(redact(r#"{"access_token":"abc","x":1}"#), r#"{"access_token":"***","x":1}"#);
        assert_eq!(redact(r#"{"data":"{\"token\":\"abc\"}"}"#), r#"{"data":"{\"token\":\"***\"}"}"#);
        assert_eq!(redact("Authorization: Bearer xyz\nnext"), "Authorization: ***\nnext");
        assert_eq!(redact(r#""authorization":"OAuth q""#), r#""authorization":"***""#);
        assert_eq!(redact("tokens are fine; token: я-секрет ok"), "tokens are fine; token: *** ok");
        assert_eq!(redact("no secrets"), "no secrets");
    }

    #[test]
    fn credentials_are_hidden() {
        assert_eq!(hide_auth("via http://bob:pw@10.0.0.1:8080 ok"), "via http://***@10.0.0.1:8080 ok");
        assert_eq!(hide_auth("proxy=bob:pw@host.example:1080"), "proxy=***@host.example:1080");
        assert_eq!(hide_auth("mail me@example.com"), "mail me@example.com");
        assert_eq!(hide_auth("«bob:pw@[::1]:80»"), "«***@[::1]:80»");
    }

    #[test]
    fn broadcasts_and_the_account_name_are_shortened() {
        assert_eq!(
            shorten_ids("[youtube] Ann: found broadcast aB3_x-9Zq0L “Repetition” unavailable"),
            "[youtube] Ann: found broadcast aB3_… “Repetition” unavailable"
        );
        assert_eq!(shorten_ids("aB3_x-9Zq0L"), "aB3_…");
        assert_eq!(shorten_ids("нет aB3_x-9Zq0L12 тут"), "нет aB3_x-9Zq0L12 тут");
        let text = r"Folder: C:\Users\Аня\AppData; c:/users/Аня/x; {C:\\Users\\Аня\\y}; C:\Users\Аня2\z".to_string();
        assert_eq!(hide_home(text, r"C:\Users\Аня", "~"), r"Folder: ~\AppData; ~/x; {~\\y}; C:\Users\Аня2\z");
        assert_eq!(hide_home("C:\\x".into(), "C:\\", "~"), "C:\\x");
    }

    #[test]
    fn page_reports_are_cut_to_size() {
        let body = json!({
            "pid": "p".repeat(100), "kind": "overlay-long-kind-name-here", "page": "x\u{1}y",
            "errors": (0..30).map(|i| json!({ "at": i, "msg": "m".repeat(500) })).collect::<Vec<_>>(),
            "imgErrors": (0..40).map(|i| (format!("h{i}"), json!(i))).collect::<Map<String, Value>>(),
            "w": "1920", "h": 1080.4, "animated": "lots",
        });
        let r = clean_page_report(body.as_object().unwrap(), &"u".repeat(400), 5);
        assert_eq!(r["pid"].as_str().unwrap().len(), 64);
        assert_eq!(r["kind"].as_str().unwrap().len(), 20);
        assert_eq!(r["page"], "x y");
        assert_eq!(r["ua"].as_str().unwrap().len(), 300);
        assert_eq!(r["errors"].as_array().unwrap().len(), 20);
        assert_eq!(r["errors"][0]["at"], 10);
        assert_eq!(r["errors"][0]["msg"].as_str().unwrap().len(), 400);
        assert_eq!(r["imgErrors"].as_object().unwrap().len(), 30);
        assert_eq!((r["w"].as_i64(), r["h"].as_i64(), r["animated"].is_null()), (Some(1920), Some(1080), true));
    }

    #[test]
    fn the_log_rotates_and_survives_a_deleted_folder() {
        let dir = std::env::temp_dir().join(format!("streamchat-diag-log-ёж-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut log = LogFile::new(&dir);
        log.write("first");
        assert_eq!(fs::read_to_string(dir.join("app.log")).unwrap(), "first\n");
        log.file = None;
        fs::remove_dir_all(&dir).unwrap();
        log.write("second\n");
        assert_eq!(fs::read_to_string(dir.join("app.log")).unwrap(), "second\n");
        let big = "z".repeat(1024);
        for _ in 0..(LOG_MAX / 1024 + 2) {
            log.write(&big);
        }
        assert!(dir.join("app.old.log").exists());
        assert!(fs::metadata(dir.join("app.log")).map(|m| m.len()).unwrap_or(0) < LOG_MAX);
        let tail = log_tail(&dir, 3);
        assert_eq!(tail.len(), 3);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn long_reports_lose_their_middle() {
        let text = "я".repeat(1000);
        let cut = cut_middle(text, 101);
        assert!(cut.len() <= 110 && cut.contains('…'));
    }
}
