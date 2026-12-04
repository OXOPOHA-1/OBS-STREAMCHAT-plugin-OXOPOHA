//! The seam between the OBS module and the chat engine: the only place that knows which engine runs.

use std::path::PathBuf;
use std::sync::Arc;

use streamchat_core::{Backend, Host};
use streamchat_server::{App, AppOptions};

/// Starts the engine with `host` as its host and `data_dir` for its files. `None` if it could
/// not start; chat sources then explain that in their properties.
pub fn start(host: Arc<dyn Host>, data_dir: PathBuf) -> Option<Arc<dyn Backend>> {
    match App::start(AppOptions { data_dir, host, port: None }) {
        Ok(app) => {
            let app = Arc::new(app);
            let for_log = Arc::downgrade(&app);
            crate::logging::set_file_sink(move |level, target, message| {
                if let Some(app) = for_log.upgrade() {
                    app.log_line(level, target, message);
                }
            });
            Some(app)
        }
        Err(e) => {
            log::error!(target: "engine", "the chat engine did not start: {e}");
            None
        }
    }
}
