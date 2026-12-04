//! Logging into the OBS log, and the rule that no panic ever unwinds into OBS.
//!
//! Every `extern "C"` function OBS calls is wrapped in [`guard!`]: a panic is caught at the
//! boundary, reported by the panic hook (message and location) and turned into a harmless
//! default return value.

use std::ffi::{CString, c_int};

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

/// Sends every log line to `sink` as well as to the OBS log. The first call wins.
pub fn set_file_sink(sink: impl Fn(log::Level, &str, &str) + Send + Sync + 'static) {
    let _ = FILE_SINK.set(Box::new(sink));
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
        if let Some(sink) = FILE_SINK.get() {
            sink(record.level(), record.target(), &message);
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
