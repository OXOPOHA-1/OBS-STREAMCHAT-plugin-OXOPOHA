//! The seam between the OBS module and the chat engine: the only place that knows which engine runs.

use std::path::PathBuf;
use std::sync::Arc;

use streamchat_core::{Backend, Host};
use streamchat_server::{App, AppOptions};
use streamchat_show::World;

/// What the plugin needs of the running engine.
pub struct Engine {
    pub backend: Arc<dyn Backend>,
    /// For the chats that the plugin draws itself.
    pub world: Arc<World>,
}

/// Starts the engine with `host` as its host and `data_dir` for its files. `None` if it could
/// not start; the dock and the properties of chat sources then explain that. `on_port` is told the
/// port as soon as pages can be opened on it, before the engine is ready to answer them.
pub fn start(host: Arc<dyn Host>, data_dir: PathBuf, on_port: impl FnOnce(u16)) -> Option<Engine> {
    match App::start_with(AppOptions { data_dir, host, port: None }, on_port) {
        Ok(app) => {
            let app = Arc::new(app);
            let for_log = Arc::downgrade(&app);
            crate::logging::set_file_sink(move |level, target, message| {
                if let Some(app) = for_log.upgrade() {
                    app.log_line(level, target, message);
                }
            });
            Some(Engine { world: app.shared().world.clone(), backend: app })
        }
        Err(e) => {
            log::error!(target: "engine", "the chat engine did not start: {e}");
            None
        }
    }
}
