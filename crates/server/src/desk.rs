//! The chat over the game: a window for streamers with one screen (`streamchat-overlay`), and what
//! pages can ask of it.
//!
//! * `GET /api/desk` → `{available, running, edit, zoom, style, hidden, canHide}`.
//!   `available`: there is such a window on this system. `edit`: it can be dragged and resized now.
//!   `zoom`: the size of its text in percent, 50..300. `style`: the style of its own, empty: the one
//!   in use. `hidden`: it is left out of recordings of the screen, where `canHide` says that Windows
//!   can do so.
//! * `POST /api/desk` with some of `{show, edit, zoom, style, hidden}`. Answers like `GET`.
//! * Every change is sent to pages as the `desk` event with the same keys, also what is done in the
//!   window itself: the wheel changes `zoom` there, and "Done" ends `edit`.
//!
//! The last three are kept with the preferences of the dock, as `deskZoom`, `deskStyle` and
//! `deskHidden`. When the window is opened for the first time it can be arranged at once: whoever
//! has no messages yet would see nothing at all.

use std::io;
use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::response::Response;
use axum::routing::get;
use parking_lot::Mutex;
use serde_json::{Value, json};
use streamchat_core::host::clamp_zoom;
use streamchat_core::{i18n, t};
use streamchat_overlay::{AVAILABLE, Options, Overlay, Told, can_hide};

use crate::app::Shared;
use crate::http::{body_object, fail, ok};
use crate::styles::style_view;

const ZOOM_KEY: &str = "deskZoom";
const STYLE_KEY: &str = "deskStyle";
const HIDDEN_KEY: &str = "deskHidden";
/// The file, in the data folder, where the window remembers its place and size.
const PLACE_FILE: &str = "overlay-window.json";
/// What the browser of earlier versions, which showed a page in the window, has left there.
const OLD_CACHE: &str = "overlay-web";

#[derive(Default)]
pub struct Desk {
    /// Never held for long: the window's own thread looks in here too.
    window: Mutex<Option<Overlay>>,
    /// Held while the window is opened or closed, which takes a moment. True once the engine ends:
    /// no window is opened any more.
    door: Mutex<bool>,
}

impl Desk {
    /// Does something with the window if there is one.
    fn with<T>(&self, deed: impl FnOnce(&Overlay) -> T) -> Option<T> {
        self.window.lock().as_ref().filter(|w| w.is_open()).map(deed)
    }

    fn put(&self, window: Option<Overlay>) {
        let before = std::mem::replace(&mut *self.window.lock(), window);
        // Waits for the thread of the window, which may be telling us something right now.
        drop(before);
    }

    fn close(&self) {
        let _door = self.door.lock();
        self.put(None);
    }

    /// The engine ends.
    pub fn stop(&self) {
        let mut over = self.door.lock();
        *over = true;
        self.put(None);
    }
}

/// How the window is to be, as its owner has chosen.
#[derive(Debug, PartialEq, Eq)]
struct Wishes {
    zoom: u32,
    style: String,
    hidden: bool,
}

impl Wishes {
    fn of(shared: &Shared) -> Wishes {
        shared.config.read(|c| Wishes {
            zoom: clamp_zoom(c.dock.get(ZOOM_KEY).and_then(Value::as_i64).unwrap_or(0)),
            style: c.dock.get(STYLE_KEY).and_then(Value::as_str).unwrap_or_default().to_string(),
            hidden: c.dock.get(HIDDEN_KEY).and_then(Value::as_bool).unwrap_or(true),
        })
    }
}

fn view(style: &str) -> Option<String> {
    (!style.is_empty()).then(|| style_view(style))
}

/// Opens the window unless it is open. Takes a moment.
fn open(shared: &Arc<Shared>) -> io::Result<()> {
    let desk = &shared.desk;
    let over = desk.door.lock();
    if *over || desk.with(|_| ()).is_some() {
        return Ok(());
    }
    let _ = std::fs::remove_dir_all(shared.paths.root.join(OLD_CACHE));
    let place = shared.paths.root.join(PLACE_FILE);
    let first = !place.exists();
    let Wishes { zoom, style, hidden } = Wishes::of(shared);
    let engine = Arc::downgrade(shared);
    let options = Options {
        place,
        view: view(&style),
        zoom,
        hidden,
        samples: Box::new(|| crate::samples::messages("chat", i18n::lang())),
        told: Box::new(move |what| {
            if let Some(shared) = engine.upgrade() {
                hear(&shared, what);
            }
        }),
    };
    let window = streamchat_overlay::open(&shared.world, options)?;
    if first {
        window.arrange(true);
    }
    desk.put(Some(window));
    Ok(())
}

/// Something was done in the window. On its thread.
fn hear(shared: &Shared, what: Told) {
    match what {
        Told::Zoom(zoom) => remember(shared, ZOOM_KEY, json!(zoom)),
        Told::Arranged => {}
        Told::Closed => log::warn!(target: "app", "the chat over the game has closed by itself"),
    }
    publish(shared);
}

fn remember(shared: &Shared, key: &str, value: Value) {
    shared.config.update(|c| c.dock.insert(key.to_string(), value));
}

fn state(shared: &Shared) -> Value {
    let Wishes { zoom, style, hidden } = Wishes::of(shared);
    let edit = shared.desk.with(Overlay::is_arranged);
    json!({
        "available": AVAILABLE,
        "running": edit.is_some(),
        "edit": edit.unwrap_or(false),
        "zoom": zoom,
        "style": style,
        "hidden": hidden,
        "canHide": can_hide(),
    })
}

fn publish(shared: &Shared) -> Value {
    let now = state(shared);
    shared.hub.notify("desk", &now);
    now
}

/// The settings were replaced as a whole: the open window becomes what they say.
pub fn settings_replaced(shared: &Shared) {
    let Wishes { zoom, style, hidden } = Wishes::of(shared);
    shared.desk.with(|w| {
        w.set_zoom(zoom);
        w.set_view(view(&style));
        w.set_hidden(hidden);
    });
    publish(shared);
}

pub fn routes() -> Router<Arc<Shared>> {
    Router::new().route("/api/desk", get(desk_get).post(desk_post))
}

async fn desk_get(State(shared): State<Arc<Shared>>) -> Response {
    ok(state(&shared))
}

async fn desk_post(State(shared): State<Arc<Shared>>, bytes: Bytes) -> Response {
    let body = body_object(&bytes);
    let desk = &shared.desk;
    if let Some(zoom) = body.get("zoom").and_then(Value::as_f64).filter(|n| n.is_finite()) {
        let zoom = clamp_zoom(zoom.round() as i64);
        remember(&shared, ZOOM_KEY, json!(zoom));
        desk.with(|w| w.set_zoom(zoom));
    }
    if let Some(style) = body.get("style").and_then(Value::as_str) {
        let style: String = style.trim().chars().filter(|c| !c.is_control()).take(100).collect();
        desk.with(|w| w.set_view(view(&style)));
        remember(&shared, STYLE_KEY, json!(style));
    }
    if let Some(hidden) = body.get("hidden").and_then(Value::as_bool) {
        remember(&shared, HIDDEN_KEY, json!(hidden));
        desk.with(|w| w.set_hidden(hidden));
    }
    if let Some(show) = body.get("show").and_then(Value::as_bool) {
        if show && !AVAILABLE {
            return fail(t!("Desk.Err.System"));
        }
        let theirs = shared.clone();
        let work = move || {
            if show {
                open(&theirs)
            } else {
                theirs.desk.close();
                Ok(())
            }
        };
        let done = tokio::task::spawn_blocking(work).await.unwrap_or_else(|why| Err(io::Error::other(why)));
        if let Err(why) = done {
            log::warn!(target: "app", "the chat over the game does not open: {why}");
            return fail(t!("Desk.Err.Start"));
        }
        log::info!(target: "app", "the chat over the game is {}", if show { "open" } else { "closed" });
    }
    if let Some(edit) = body.get("edit").and_then(Value::as_bool) {
        desk.with(|w| w.arrange(edit));
    }
    ok(publish(&shared))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{App, AppOptions};
    use streamchat_core::host::NoHost;
    use streamchat_core::hub::{ClientInfo, ClientKind};

    /// The engine without a window: tests must not put anything on somebody's screen.
    fn engine(tag: &str) -> (App, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("streamchat-desk-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let options = AppOptions { data_dir: dir.clone(), host: Arc::new(NoHost), port: Some(0) };
        (App::start(options).unwrap(), dir)
    }

    fn ask(shared: &Arc<Shared>, body: Option<Value>) -> Value {
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        rt.block_on(async {
            let shared = State(shared.clone());
            let answer = match body {
                Some(body) => desk_post(shared, body.to_string().into()).await,
                None => desk_get(shared).await,
            };
            serde_json::from_slice(&axum::body::to_bytes(answer.into_body(), 1 << 20).await.unwrap()).unwrap()
        })
    }

    #[test]
    fn what_was_chosen_is_kept_and_told() {
        let (app, dir) = engine("kept");
        let shared = app.shared();
        let first = ask(shared, None);
        let is = |state: &Value, key: &str, value: Value| assert_eq!(state[key], value, "{key}: {state}");
        for (key, value) in [("running", json!(false)), ("edit", json!(false)), ("zoom", json!(100))] {
            is(&first, key, value);
        }
        is(&first, "available", json!(cfg!(windows)));
        is(&first, "style", json!(""));
        // Viewers do not see the chat twice unless somebody wants that.
        is(&first, "hidden", json!(true));

        let mut page = shared.hub.subscribe(ClientInfo { kind: ClientKind::Panel, ..ClientInfo::default() });
        let after = ask(shared, Some(json!({ "zoom": 130.4, "style": " minimal ", "hidden": false, "edit": true })));
        for (key, value) in [("zoom", json!(130)), ("style", json!("minimal")), ("hidden", json!(false))] {
            is(&after, key, value);
        }
        is(&after, "edit", json!(false));
        let event = std::iter::from_fn(|| page.try_recv()).find(|f| f.event() == "desk").expect("the event");
        assert_eq!(serde_json::from_str::<Value>(event.json()).unwrap()["zoom"], 130);
        let kept = shared.config.read(|c| c.dock.clone());
        assert_eq!(
            (&kept["deskZoom"], &kept["deskStyle"], &kept["deskHidden"]),
            (&json!(130), &json!("minimal"), &json!(false))
        );

        // Nonsense changes nothing, too much is cut off.
        let same = ask(shared, Some(json!({ "zoom": "big", "style": 5, "hidden": "yes" })));
        assert_eq!((&same["zoom"], &same["style"], &same["hidden"]), (&json!(130), &json!("minimal"), &json!(false)));
        is(&ask(shared, Some(json!({ "zoom": 9000 }))), "zoom", json!(300));
        is(&ask(shared, Some(json!({ "zoom": 1 }))), "zoom", json!(50));
        is(&ask(shared, Some(json!({ "style": "" }))), "style", json!(""));

        // What was done in the window itself.
        hear(shared, Told::Zoom(145));
        is(&ask(shared, None), "zoom", json!(145));
        is(&ask(shared, Some(json!({ "show": false }))), "running", json!(false));
        // Whoever still asks for it while the engine ends does not get it.
        shared.desk.stop();
        open(shared).unwrap();
        is(&ask(shared, None), "running", json!(false));
        drop(page);
        drop(app);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn it_follows_its_own_style_or_the_one_in_use() {
        assert_eq!(view(""), None);
        assert_eq!(view("frost/cards"), Some("style:frost/cards".into()));
    }
}
