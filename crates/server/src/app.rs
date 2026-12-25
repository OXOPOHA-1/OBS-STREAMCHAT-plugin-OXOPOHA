//! The running application: owns the async runtime, the hub, the settings and the web server.

use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::{Value, json};
use streamchat_core::clock::SystemClock;
use streamchat_core::host::{Backend, ChatSourceInfo, Host, HostEvent};
use streamchat_core::hub::Hub;
use streamchat_core::i18n::{self, Lang};
use streamchat_core::model::{State, Status};
use streamchat_core::t;
use streamchat_show::World;
use tokio::runtime::Runtime;

use crate::config::{ConfigStore, LoadNote, News, TWITCH_CLIENT_ID_KEY};
use crate::gallery::ChatPictures;
use crate::styles::Styles;

pub const RELEASES_URL: &str = "https://github.com/OXOPOHA-1/OBS-STREAMCHAT-plugin-OXOPOHA/releases";
/// Where problems are reported. Files (the diagnostic report) can be attached there.
pub const ISSUES_URL: &str = "https://github.com/OXOPOHA-1/OBS-STREAMCHAT-plugin-OXOPOHA/issues/new";

/// The guide in the language of the interface.
pub fn help_url() -> &'static str {
    match i18n::lang() {
        Lang::Ru => "https://github.com/OXOPOHA-1/OBS-STREAMCHAT-plugin-OXOPOHA/blob/main/README.ru.md",
        Lang::Uk => "https://github.com/OXOPOHA-1/OBS-STREAMCHAT-plugin-OXOPOHA/blob/main/README.uk.md",
        Lang::En => "https://github.com/OXOPOHA-1/OBS-STREAMCHAT-plugin-OXOPOHA/blob/main/README.md",
    }
}

/// The Twitch application of this project (a public client: the id is not a secret). Forks
/// should register their own at https://dev.twitch.tv/console/apps and set it here, through the
/// `STREAMCHAT_TWITCH_CLIENT_ID` build variable or `twitchClientId` in config.json.
pub const TWITCH_CLIENT_ID: &str = "0665xa8acws5bkijso6cw7s97pddl4";

/// How many ports after the preferred one are tried before taking any free port.
const PORT_ATTEMPTS: u16 = 10;

/// Where the application keeps its files.
#[derive(Clone, Debug)]
pub struct Paths {
    pub root: PathBuf,
    /// Small state files (caches, seen messages, the route).
    pub state: PathBuf,
    pub emotes: PathBuf,
    pub pics: PathBuf,
    /// Images uploaded for replacement rules.
    pub images: PathBuf,
    pub logs: PathBuf,
    pub reports: PathBuf,
    /// Settings archives and styles saved for the user.
    pub exports: PathBuf,
}

impl Paths {
    pub fn new(root: &Path) -> Paths {
        Paths {
            root: root.to_path_buf(),
            state: root.join("state"),
            emotes: root.join("emotes"),
            pics: root.join("pics"),
            images: root.join("images"),
            logs: root.join("logs"),
            reports: root.join("reports"),
            exports: root.join("exports"),
        }
    }

    fn create(&self) {
        for dir in
            [&self.root, &self.state, &self.emotes, &self.pics, &self.images, &self.logs, &self.reports, &self.exports]
        {
            if let Err(e) = std::fs::create_dir_all(dir) {
                log::error!(target: "app", "could not create {}: {e}", dir.display());
            }
        }
    }
}

pub struct AppOptions {
    /// Folder for settings and caches (created if missing).
    pub data_dir: PathBuf,
    pub host: Arc<dyn Host>,
    /// Use exactly this port instead of the configured one (tests, the standalone `--port`).
    pub port: Option<u16>,
}

/// State shared by the web server, the host bridge and (later) the connectors.
pub struct Shared {
    pub hub: Arc<Hub>,
    pub config: Arc<ConfigStore>,
    pub styles: Styles,
    pub host: Arc<dyn Host>,
    pub paths: Paths,
    pub port: u16,
    pub build: String,
    pub diag: crate::diag::Diag,
    pub engine: crate::engine::Engine,
    /// What the chats that the plugin draws itself have in common.
    pub world: Arc<World>,
    /// The host's chat sources as last published to pages (see `chat_sources`).
    pub chat_sources: Mutex<Vec<ChatSourceInfo>>,
    /// Wakes the chat source watcher: the host's list may have changed.
    pub sources_poke: tokio::sync::Notify,
    /// The chat window on top of the screen (see `desk`).
    pub desk: crate::desk::Desk,
    pub news: crate::news::News,
}

impl Shared {
    /// What pages need to know about the program around them (the `app` key of `init`).
    pub fn app_info(&self) -> Value {
        json!({
            "version": env!("CARGO_PKG_VERSION"),
            "lang": i18n::lang().code(),
            "host": self.host.info(),
            "firstRun": !self.config.read(|c| c.first_run_done),
            "sources": self.host.chat_source_count().max(self.styles.source_count() as u32),
            "update": self.update(),
            "updateNews": self.config.read(|c| c.update_news),
        })
    }

    /// The newer version that is out; `null` if there is none, or nobody wants to know.
    pub fn update(&self) -> Option<String> {
        if self.config.read(|c| c.update_news) { self.news.version() } else { None }
    }

    /// Stores the current app info for new pages and tells connected ones what changed.
    pub fn refresh_app_info(&self, changed: Option<Value>) {
        self.hub.set_extra("app", self.app_info());
        if let Some(changed) = changed {
            self.hub.notify("app", &changed);
        }
    }

    /// Applies the language setting (or the host's language when it is "auto").
    pub fn apply_language(&self) {
        let setting = self.config.read(|c| c.lang.clone());
        i18n::set_lang(crate::http::resolve_lang(&setting, &self.host.info().locale));
    }

    /// Pushes every look to its overlays and the style list to docks and the settings page.
    pub fn publish_styles(&self, origin: Option<&str>) {
        self.styles.publish(&self.config, &self.hub, origin);
    }

    /// The channel lists changed: connectors start, stop or keep running to match.
    /// Returns a warning to show next to the form, if there is one.
    pub fn channels_changed(&self) -> Option<String> {
        let config = self.config.get();
        self.hub.set_me(crate::engine::Engine::streamer_names(&config));
        self.engine.apply_channels(&config)
    }

    /// Everything was replaced at once (a copy was restored or a settings file was loaded).
    pub fn settings_replaced(&self) {
        self.apply_language();
        self.styles.keep_looks(&self.config);
        let config = self.config.get();
        self.hub.set_extra("dock", Value::Object(config.dock.clone()));
        self.hub.notify("dock", &json!({ "dock": config.dock }));
        self.engine.rules().set(streamchat_rules::filters::sanitize(&config.filters), None);
        self.engine.apply_proxy(&config.proxy);
        self.publish_styles(None);
        self.sources_poke.notify_one();
        self.channels_changed();
        crate::desk::settings_replaced(self);
        self.refresh_app_info(Some(json!({ "lang": i18n::lang().code(), "firstRun": !config.first_run_done,
            "update": self.update(), "updateNews": config.update_news })));
    }
}

/// The status row about the settings file itself, and the one about saving it.
pub const CONFIG_STATUS: &str = "app:config";
const SAVE_STATUS: &str = "app:save";

/// What the user is told about a settings file that did not load normally.
fn load_status(note: LoadNote) -> Option<Status> {
    let status = |state, text, detail| Some(Status::new("app", "", state, text).detail(detail));
    match note {
        LoadNote::Ok => None,
        LoadNote::Partly { dropped, kept } => {
            status(State::Wait, t!("Config.Partly", list = dropped.join(", ")), t!("Config.Partly.Detail", file = kept))
        }
        LoadNote::Restored { copy, kept } => {
            status(State::Wait, t!("Config.Restored", name = copy), t!("Config.Kept", file = kept))
        }
        LoadNote::Reset { kept } => status(State::Error, t!("Config.Reset"), t!("Config.Kept", file = kept)),
        LoadNote::Unread { copy } => status(
            State::Wait,
            if copy { t!("Config.Unread.Copy") } else { t!("Config.Unread.Default") },
            t!("Config.Unread.Detail"),
        ),
    }
}

/// Acts on what happens to the settings file while the program runs. `unread`: it could not be
/// read at start-up, and the user was told so.
async fn follow_settings(shared: Arc<Shared>, mut unread: bool) {
    loop {
        for news in shared.config.news().await {
            match news {
                News::Merged => {
                    if std::mem::take(&mut unread) {
                        shared.hub.drop_status(CONFIG_STATUS);
                    }
                    shared.settings_replaced();
                }
                News::Lost(copy) => shared.hub.set_status(
                    CONFIG_STATUS,
                    Status::new("app", "", State::Wait, t!("Config.Lost"))
                        .detail(t!("Config.Lost.Detail", name = copy)),
                ),
                // Until the file is read the row above says that changes wait.
                News::NotSaved if unread => {}
                News::NotSaved => shared.hub.set_status(
                    SAVE_STATUS,
                    Status::new("app", "", State::Error, t!("Config.NotSaved")).detail(t!("Config.NotSaved.Detail")),
                ),
                News::Saved => shared.hub.drop_status(SAVE_STATUS),
            }
        }
    }
}

/// The application handle held by the host.
pub struct App {
    shared: Arc<Shared>,
    runtime: Mutex<Option<Runtime>>,
    web: Mutex<Option<WebThread>>,
    /// Waits for a dock to open the page it was asked for (see [`nav_when_docked`]).
    nav: Mutex<Option<tokio::task::AbortHandle>>,
}

/// How long a dock that is only being opened is waited for, and how often it is looked for.
const DOCK_WAIT: Duration = Duration::from_secs(60);
const DOCK_LOOK: Duration = Duration::from_millis(250);

/// Sends docks to the page `to` as soon as one is connected. A dock that has been closed since OBS
/// started has no page yet, and would miss an event sent right away.
async fn nav_when_docked(hub: Arc<Hub>, to: &'static str) {
    let wait = async {
        while hub.counts().dock == 0 {
            tokio::time::sleep(DOCK_LOOK).await;
        }
        hub.notify("nav", &json!({ "to": to }));
    };
    // Later than this nobody remembers having asked.
    let _ = tokio::time::timeout(DOCK_WAIT, wait).await;
}

/// The web server runs on a thread of its own, so pages open instantly even while the engine is
/// busy (at start-up it downloads emote sets and images for every channel at once).
struct WebThread {
    stop: tokio::sync::oneshot::Sender<()>,
    done: std::sync::mpsc::Receiver<()>,
}

impl WebThread {
    fn start(listener: TcpListener, router: axum::Router) -> std::io::Result<WebThread> {
        let (stop, stop_rx) = tokio::sync::oneshot::channel::<()>();
        let (done_tx, done) = std::sync::mpsc::channel();
        let rt = tokio::runtime::Builder::new_current_thread().enable_io().enable_time().build()?;
        std::thread::Builder::new().name("stream-chat-web".into()).spawn(move || {
            rt.block_on(async move {
                let listener = match tokio::net::TcpListener::from_std(listener) {
                    Ok(l) => l,
                    Err(e) => return log::error!(target: "app", "web server did not start: {e}"),
                };
                // Event streams never end by themselves, so the server is stopped, not drained.
                tokio::select! {
                    served = axum::serve(listener, router) => {
                        if let Err(e) = served {
                            log::error!(target: "app", "web server stopped: {e}");
                        }
                    }
                    _ = stop_rx => {}
                }
            });
            rt.shutdown_timeout(Duration::from_millis(500));
            let _ = done_tx.send(());
        })?;
        Ok(WebThread { stop, done })
    }

    fn stop(self) {
        let _ = self.stop.send(());
        if self.done.recv_timeout(Duration::from_secs(2)).is_err() {
            log::warn!(target: "app", "the web server did not stop in time");
        }
    }
}

fn bind(preferred: u16, exact: bool) -> std::io::Result<TcpListener> {
    let on = |port: u16| TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, port)));
    if exact {
        return on(preferred);
    }
    for offset in 0..PORT_ATTEMPTS {
        if let Ok(l) = on(preferred.saturating_add(offset)) {
            return Ok(l);
        }
    }
    on(0)
}

impl App {
    /// Starts everything. Returns an explanation when the web server cannot listen at all.
    pub fn start(options: AppOptions) -> Result<App, String> {
        App::start_with(options, |_| {})
    }

    /// Like [`App::start`]. `on_port` is told the port as soon as it is open, before the slow part of
    /// the start: a page opened then waits in the listening socket's queue until the server runs.
    pub fn start_with(options: AppOptions, on_port: impl FnOnce(u16)) -> Result<App, String> {
        crate::register_locales();
        let paths = Paths::new(&options.data_dir);
        paths.create();

        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(3)
            .max_blocking_threads(8)
            .thread_name("stream-chat")
            .enable_io()
            .enable_time()
            .build()
            .map_err(|e| format!("could not start the runtime: {e}"))?;
        let rt = runtime.handle().clone();

        // Some things get a name while the settings are read, before their own language is known.
        i18n::set_lang(Lang::from_locale(&options.host.info().locale));
        let (config, note) = ConfigStore::load(&paths.root);
        config.spawn_saver(&rt);

        let preferred = options.port.unwrap_or_else(|| config.read(|c| c.port));
        let listener =
            bind(preferred, options.port.is_some()).map_err(|e| format!("could not listen on 127.0.0.1: {e}"))?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        on_port(port);

        let hub = Hub::new(rt.clone(), Arc::new(SystemClock));
        let build = crate::assets::build_id(env!("CARGO_PKG_VERSION"));
        hub.set_build(&build);

        let diag = crate::diag::Diag::new(&paths);
        let twitch_client_id = config
            .read(|c| c.extra.get(TWITCH_CLIENT_ID_KEY).and_then(Value::as_str).map(str::to_string))
            .or_else(|| option_env!("STREAMCHAT_TWITCH_CLIENT_ID").map(str::to_string))
            .or_else(|| Some(TWITCH_CLIENT_ID.to_string()))
            .filter(|id| !id.trim().is_empty());
        let news = crate::news::News::new(paths.state.join("news.json"));
        let engine = crate::engine::Engine::start(&hub, &config, &paths, &rt, Some(diag.raw_log()), twitch_client_id);
        let pictures = ChatPictures::new(&engine.pics, &engine.avatars, &paths.images);
        let world = World::new(hub.clone(), rt.clone(), Arc::new(pictures), crate::when::zone, crate::assets::fonts);
        let shared = Arc::new(Shared {
            hub,
            config,
            styles: Styles::new(),
            host: options.host,
            paths,
            port,
            build,
            diag,
            engine,
            world,
            chat_sources: Mutex::new(Vec::new()),
            sources_poke: tokio::sync::Notify::new(),
            desk: crate::desk::Desk::default(),
            news,
        });
        let theirs = Arc::downgrade(&shared);
        shared.hub.make_views(move |view| {
            if let Some(shared) = theirs.upgrade() {
                shared.styles.bring(&shared.config, &shared.hub, view);
            }
        });
        shared.apply_language();
        let unread = matches!(note, LoadNote::Unread { .. });
        if let Some(status) = load_status(note) {
            shared.hub.set_status(CONFIG_STATUS, status);
        }
        shared.hub.set_extra("dock", shared.config.read(|c| Value::Object(c.dock.clone())));
        shared.refresh_app_info(None);
        shared.styles.keep_looks(&shared.config);
        shared.publish_styles(None);
        shared.channels_changed();

        rt.spawn(crate::chat_sources::watch(shared.clone()));
        rt.spawn(follow_settings(shared.clone(), unread));
        rt.spawn(crate::news::watch(shared.clone()));
        shared.sources_poke.notify_one();

        let router = crate::http::router(shared.clone());
        let web = WebThread::start(listener, router).map_err(|e| format!("could not start the web server: {e}"))?;
        Ok(App { shared, runtime: Mutex::new(Some(runtime)), web: Mutex::new(Some(web)), nav: Mutex::new(None) })
    }

    pub fn shared(&self) -> &Arc<Shared> {
        &self.shared
    }

    /// Appends a line to the log file kept for diagnostic reports. The host's logger calls this.
    pub fn log_line(&self, level: log::Level, target: &str, message: &str) {
        self.shared.diag.log_line(level, target, message);
    }

    /// The address of a page, e.g. `url("/dock")`.
    pub fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.shared.port)
    }
}

impl Backend for App {
    fn port(&self) -> u16 {
        self.shared.port
    }

    fn styles(&self) -> Vec<(String, String)> {
        self.shared.styles.choices(&self.shared.config)
    }

    fn set_view(&self, view: &str, settings: Value) {
        if self.shared.styles.set_source(view, &settings, &self.shared.config, &self.shared.hub) {
            self.shared.publish_styles(None);
        }
        self.shared.refresh_app_info(Some(json!({ "sources": self.shared.app_info()["sources"] })));
        self.chat_sources_changed();
    }

    fn drop_view(&self, view: &str) {
        self.shared.styles.drop_source(view, &self.shared.hub);
        self.shared.refresh_app_info(Some(json!({ "sources": self.shared.app_info()["sources"] })));
        self.chat_sources_changed();
    }

    fn chat_sources_changed(&self) {
        // Notify keeps one permit, so a burst of calls wakes the watcher once.
        self.shared.sources_poke.notify_one();
    }

    fn event(&self, event: HostEvent) {
        match event {
            HostEvent::Theme { .. } => {
                let info = self.shared.app_info();
                self.shared.refresh_app_info(Some(json!({ "host": info["host"] })));
            }
            // Going live is the moment a missing broadcast matters: look for it right away.
            HostEvent::StreamingStarted => self.shared.engine.refresh(),
            HostEvent::StreamingStopped => {}
            HostEvent::Exit => {
                self.shared.config.flush_at_exit();
            }
        }
    }

    fn action(&self, name: &str) {
        match name {
            "clear" => self.shared.hub.clear_all(),
            "test" => {
                self.shared.engine.send_test(false, None);
            }
            "feature-clear" => self.shared.hub.feature_clear(),
            "feature-next" => self.shared.hub.feature_next(),
            "open-styles" => {
                let Some(rt) = self.runtime.lock().as_ref().map(|rt| rt.handle().clone()) else { return };
                let waiting = rt.spawn(nav_when_docked(self.shared.hub.clone(), "settings#styles"));
                if let Some(before) = self.nav.lock().replace(waiting.abort_handle()) {
                    before.abort();
                }
            }
            other => log::debug!(target: "app", "unknown action {other}"),
        }
    }

    fn dock_pages(&self) -> Option<u32> {
        Some(self.shared.hub.counts().dock)
    }

    fn view_page(&self, view: &str) -> Option<bool> {
        // What draws the chat inside this program follows the view as well, but is no browser.
        let page = |ua: &str| ua.starts_with("Mozilla/");
        Some(self.shared.hub.clients().iter().any(|c| c.view.as_deref() == Some(view) && page(&c.ua)))
    }

    fn shutdown(&self) {
        // Idempotent: the host calls it at exit, and dropping the handle calls it again.
        let Some(rt) = self.runtime.lock().take() else { return };
        if let Some(web) = self.web.lock().take() {
            web.stop();
        }
        self.shared.desk.stop();
        self.shared.engine.stop();
        self.shared.config.flush_at_exit();
        rt.shutdown_timeout(Duration::from_secs(3));
        log::info!(target: "app", "stopped");
    }
}

impl Drop for App {
    fn drop(&mut self) {
        Backend::shutdown(self);
    }
}
