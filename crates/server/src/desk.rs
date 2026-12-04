//! "Chat on top of the screen": the chat in a transparent window over the game, for a streamer
//! with one monitor.
//!
//! The window is a small program of its own (`crates/overlay`): the engine cannot draw over other
//! programs from inside its host. The host says where that program is
//! ([`Host::overlay_program`](streamchat_core::host::Host::overlay_program)); this module starts
//! and stops it and keeps the one thing pages share about it: whether the window is being
//! arranged ("edit": it takes the mouse and shows a frame) or lets every click through.
//!
//! * `GET /api/desk` → `{available, running, edit, zoom}` (`zoom`: the window's text size in
//!   percent, 50..300, kept with the dock preferences as `deskZoom`)
//! * `POST /api/desk` `{show: bool}` starts or stops the window; `{edit: bool}` switches arranging;
//!   `{zoom: n}` sets the text size. Answers like `GET`.
//! * Every change is sent to pages as the `desk` event (the same three keys). The window's own
//!   page (`overlay.html?desk=1`) follows `edit`; the settings page follows all three.
//!
//! The window leaves by itself when this process ends (it is given our process id), and
//! [`Desk::stop`] ends it at shutdown.

use std::path::Path;
use std::process::{Child, Command};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::response::Response;
use axum::routing::get;
use parking_lot::Mutex;
use serde_json::{Value, json};
use streamchat_core::host::clamp_zoom;
use streamchat_core::t;

use crate::app::Shared;
use crate::http::{body_object, fail, ok};

/// The dock preference that holds the window's text size, in percent.
const ZOOM_KEY: &str = "deskZoom";
/// The file, in the data folder, where the window remembers its place and size.
const PLACE_FILE: &str = "overlay-window.json";

#[derive(Default)]
pub struct Desk {
    child: Mutex<Option<Child>>,
    edit: AtomicBool,
}

impl Desk {
    /// Whether the window's program is running now (one that ended by itself is noticed here).
    pub fn running(&self) -> bool {
        let mut slot = self.child.lock();
        let alive = match slot.as_mut() {
            Some(child) => matches!(child.try_wait(), Ok(None)),
            None => false,
        };
        if !alive {
            *slot = None;
        }
        alive
    }

    pub fn editing(&self) -> bool {
        self.edit.load(Ordering::Acquire)
    }

    /// Starts the window unless it is running. `Err` carries what went wrong, for the log.
    fn start(&self, program: &Path, url: &str, data: &Path) -> std::io::Result<()> {
        if self.running() {
            return Ok(());
        }
        let child = Command::new(program)
            .arg("--url")
            .arg(url)
            .arg("--state")
            .arg(data.join(PLACE_FILE))
            .arg("--parent")
            .arg(std::process::id().to_string())
            .spawn()?;
        *self.child.lock() = Some(child);
        Ok(())
    }

    /// Ends the window, if any. Also at shutdown.
    pub fn stop(&self) {
        self.edit.store(false, Ordering::Release);
        if let Some(mut child) = self.child.lock().take() {
            let _ = child.kill();
            // Reaped on a thread: `wait` may take a moment and this runs on request threads too.
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
    }
}

fn state(shared: &Shared) -> Value {
    let running = shared.desk.running();
    json!({
        "available": shared.host.overlay_program().is_some(),
        "running": running,
        "edit": running && shared.desk.editing(),
        "zoom": shared.config.read(|c| clamp_zoom(c.dock.get(ZOOM_KEY).and_then(Value::as_i64).unwrap_or(0))),
    })
}

fn publish(shared: &Shared) -> Value {
    let now = state(shared);
    shared.hub.notify("desk", &now);
    now
}

pub fn routes() -> Router<Arc<Shared>> {
    Router::new().route("/api/desk", get(desk_get).post(desk_post))
}

async fn desk_get(State(shared): State<Arc<Shared>>) -> Response {
    ok(state(&shared))
}

async fn desk_post(State(shared): State<Arc<Shared>>, bytes: Bytes) -> Response {
    let body = body_object(&bytes);
    if let Some(show) = body.get("show").and_then(Value::as_bool) {
        if show {
            let Some(program) = shared.host.overlay_program() else { return fail(t!("Desk.Err.Missing")) };
            let url = format!("http://127.0.0.1:{}/overlay.html?desk=1", shared.port);
            if let Err(e) = shared.desk.start(&program, &url, &shared.paths.root) {
                log::warn!(target: "app", "the on-screen chat window did not start ({}): {e}", program.display());
                return fail(t!("Desk.Err.Start"));
            }
            log::info!(target: "app", "the on-screen chat window is shown");
        } else {
            shared.desk.stop();
            log::info!(target: "app", "the on-screen chat window is closed");
        }
    }
    if let Some(zoom) = body.get("zoom").and_then(Value::as_f64).filter(|n| n.is_finite()) {
        let zoom = clamp_zoom(zoom.round() as i64);
        shared.config.update(|c| c.dock.insert(ZOOM_KEY.to_string(), json!(zoom)));
    }
    if let Some(edit) = body.get("edit").and_then(Value::as_bool) {
        shared.desk.edit.store(edit && shared.desk.running(), Ordering::Release);
    }
    ok(publish(&shared))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_runs_until_started_and_stop_is_harmless() {
        let desk = Desk::default();
        assert!(!desk.running());
        desk.stop();
        assert!(!desk.running() && !desk.editing());
    }

    #[test]
    fn a_program_that_is_not_there_is_an_error_not_a_running_window() {
        let desk = Desk::default();
        let missing = std::env::temp_dir().join("no-such-stream-chat-overlay.exe");
        assert!(desk.start(&missing, "http://127.0.0.1:1/overlay.html?desk=1", &std::env::temp_dir()).is_err());
        assert!(!desk.running());
    }
}
