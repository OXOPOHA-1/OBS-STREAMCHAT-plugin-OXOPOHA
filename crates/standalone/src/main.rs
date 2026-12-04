//! Stream Chat as a stand-alone program.
//!
//! Runs the same engine the OBS plugin runs and prints the addresses of its pages, so the chat
//! can be used in other broadcast software (as a browser source) or developed without OBS.
//!
//! ```text
//! stream-chat [--data <folder>] [--port <number>]
//! ```

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use streamchat_core::host::{Backend, NoHost};
use streamchat_server::{App, AppOptions};

struct StderrLog;

impl log::Log for StderrLog {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Info
    }

    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            eprintln!("[{}] {}: {}", record.level().as_str().to_lowercase(), record.target(), record.args());
        }
    }

    fn flush(&self) {}
}

static LOG: StderrLog = StderrLog;
static STOP: AtomicBool = AtomicBool::new(false);

fn default_data_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .or_else(|| std::env::var_os("XDG_CONFIG_HOME"))
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("stream-chat")
}

fn main() {
    let _ = log::set_logger(&LOG);
    log::set_max_level(log::LevelFilter::Info);

    let mut data_dir = default_data_dir();
    let mut port = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--data" => data_dir = args.next().map(PathBuf::from).unwrap_or(data_dir),
            "--port" => port = args.next().and_then(|p| p.parse().ok()),
            "--help" | "-h" => {
                println!("stream-chat [--data <folder>] [--port <number>]");
                return;
            }
            other => {
                eprintln!("unknown argument: {other}");
                std::process::exit(2);
            }
        }
    }

    let app = match App::start(AppOptions { data_dir, host: Arc::new(NoHost), port }) {
        Ok(app) => app,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    println!("Settings and your chat: {}", app.url("/dock"));
    println!("Chat for the stream:    {}", app.url("/overlay"));
    println!("Press Enter (or close this window) to stop.");

    // Stop on Enter. Without a console (started by a script or as a service) the input is closed
    // from the start: then run until the process is ended.
    std::thread::spawn(|| {
        let mut line = String::new();
        if matches!(std::io::stdin().read_line(&mut line), Ok(n) if n > 0) {
            STOP.store(true, Ordering::SeqCst);
        }
    });
    while !STOP.load(Ordering::SeqCst) {
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    app.shutdown();
}
