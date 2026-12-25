//! Logging into the OBS log, and the rule that no panic ever unwinds into OBS.
//!
//! Every `extern "C"` function OBS calls is wrapped in [`guard!`]: a panic is caught at the
//! boundary, reported by the panic hook (message and location) and turned into a harmless
//! default return value.

use std::ffi::{CString, c_int};
use std::sync::Mutex;

use crate::sys;

/// The prefix of every line this plugin writes to the OBS log.
pub const PREFIX: &str = "[stream-chat]";

/// Runs `$body`; if it panics, logs that and evaluates to `$default` instead.
macro_rules! guard {
    ($default:expr, $body:expr) => {
        match ::std::panic::catch_unwind(::std::panic::AssertUnwindSafe(|| $body)) {
            Ok(value) => value,
            Err(_) => {
                $crate::logging::panic_caught(concat!(module_path!(), ":", line!()));
                $default
            }
        }
    };
}
pub(crate) use guard;

/// Writes one line to the OBS log. The text is passed as an argument to `%s`, never as the
/// format string, so chat text can never be misread as format directives.
pub fn write(level: c_int, text: &str) {
    let line = CString::new(text.replace('\0', " ")).unwrap_or_default();
    // SAFETY: `%s` consumes exactly one NUL-terminated string argument.
    unsafe { sys::blog(level, c"%s".as_ptr(), line.as_ptr()) };
}

/// Called by [`guard!`] after it caught a panic. The panic hook has already logged the details.
pub fn panic_caught(place: &str) {
    write(sys::LOG_ERROR, &format!("{PREFIX} internal error caught at {place}; OBS continues"));
}

type FileSink = Box<dyn Fn(log::Level, &str, &str) + Send + Sync>;

/// A second destination for log lines: the engine's own log file, kept for diagnostic reports.
static FILE_SINK: std::sync::OnceLock<FileSink> = std::sync::OnceLock::new();

/// Lines logged before there was a file to write them to: what happened while the engine was
/// starting is what a report about a failed start needs.
static EARLY: Mutex<Early> = Mutex::new(Early { lines: Vec::new(), over: false });
const EARLY_LINES: usize = 200;

struct Early {
    lines: Vec<(log::Level, String, String)>,
    /// The lines have been handed over; nothing more is kept.
    over: bool,
}

impl Early {
    /// Keeps a line. `false` when it is too late for that.
    fn keep(&mut self, level: log::Level, target: &str, message: &str) -> bool {
        if !self.over && self.lines.len() < EARLY_LINES {
            self.lines.push((level, target.to_string(), message.to_string()));
        }
        !self.over
    }

    fn hand_over(&mut self) -> Vec<(log::Level, String, String)> {
        self.over = true;
        std::mem::take(&mut self.lines)
    }
}

fn early() -> std::sync::MutexGuard<'static, Early> {
    EARLY.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Sends every log line to `sink` as well as to the OBS log, starting with those logged so far.
/// The first call wins.
pub fn set_file_sink(sink: impl Fn(log::Level, &str, &str) + Send + Sync + 'static) {
    let _ = FILE_SINK.set(Box::new(sink));
    let lines = early().hand_over();
    for (level, target, message) in lines {
        to_file(level, &target, &message);
    }
}

fn to_file(level: log::Level, target: &str, message: &str) {
    if let Some(sink) = FILE_SINK.get() {
        sink(level, target, message);
    }
}

struct ObsLogger;

impl log::Log for ObsLogger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::max_level()
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let level = match record.level() {
            log::Level::Error => sys::LOG_ERROR,
            log::Level::Warn => sys::LOG_WARNING,
            log::Level::Info => sys::LOG_INFO,
            log::Level::Debug | log::Level::Trace => sys::LOG_DEBUG,
        };
        let message = record.args().to_string();
        write(level, &format!("{PREFIX} {}: {message}", record.target()));
        if FILE_SINK.get().is_some() || !early().keep(record.level(), record.target(), &message) {
            to_file(record.level(), record.target(), &message);
        }
    }

    fn flush(&self) {}
}

/// Routes the `log` crate and panic reports into the OBS log. Safe to call more than once.
pub fn init() {
    static LOGGER: ObsLogger = ObsLogger;
    if log::set_logger(&LOGGER).is_ok() {
        log::set_max_level(if cfg!(debug_assertions) { log::LevelFilter::Debug } else { log::LevelFilter::Info });
    }
    // The hook belongs to this library's copy of the Rust runtime only, so it cannot disturb
    // other plugins.
    std::panic::set_hook(Box::new(|info| {
        let place = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        let payload = info.payload();
        let message = payload
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
            .unwrap_or("(no message)");
        write(sys::LOG_ERROR, &format!("{PREFIX} panic at {place}: {message}"));
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn early_lines_are_kept_until_there_is_a_file() {
        let mut early = Early { lines: Vec::new(), over: false };
        for i in 0..EARLY_LINES + 5 {
            assert!(early.keep(log::Level::Info, "plugin", &i.to_string()));
        }
        let lines = early.hand_over();
        assert_eq!(lines.len(), EARLY_LINES);
        assert_eq!(lines[0], (log::Level::Info, "plugin".to_string(), "0".to_string()));
        assert!(!early.keep(log::Level::Info, "plugin", "late"), "the caller writes it to the file itself");
        assert!(early.hand_over().is_empty());
    }
}
