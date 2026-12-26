//! The host's chat sources, as the settings pages list and change them.
//!
//! The list lives in the host (in OBS: every Stream Chat source with its scenes, size, style and
//! selection). The engine keeps a copy, publishes it to pages as the `sources` event (and as
//! `chatSources` in `init`), and re-reads it:
//! * soon after the host says it may have changed (`Backend::chat_sources_changed`, also implied
//!   by every `set_view` and `drop_view`), bursts folded into one read;
//! * every [`POLL`] while a settings page is open, as a safety net for changes the host does not
//!   signal;
//! * on every request to this API.
//!
//! `POST /api/chat-sources` changes one source (`{id, style?, width?, height?}`) or puts every
//! source on one style (`{all: true, style}`: that style becomes the plugin's style and every
//! source follows it; empty: they follow the one it has). `{id, fit: [width, height]}` gives a source
//! that size as far as the canvas allows and keeps it on the canvas; `{id, fit: null}` takes it back.
//! `{id, split: ""}` makes copies of a source in one scene sources of their own, `{id, split: "<scene>"}` the one in
//! that scene.
//!
//! Scenes write some styles in another way than pages do (see `styles`). Here they are as pages
//! write them, and a style that is gone is an empty one: such a source follows the plugin's style.

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::response::Response;
use axum::routing::get;
use serde_json::{Map, Value, json};
use streamchat_core::host::{ChatSize, ChatSourceInfo, ChatSourceUpdate};
use streamchat_core::t;

use crate::app::Shared;
use crate::http::{body_object, fail, ok};
use crate::styles::{self, Styles};

/// How often the list is re-read while a settings page is open.
const POLL: Duration = Duration::from_secs(3);
/// How long to wait after a "may have changed" before reading, so a burst reads once.
const SETTLE: Duration = Duration::from_millis(120);
/// The longest source id accepted (OBS uuids are 36 characters).
const MAX_ID: usize = 64;

pub fn routes() -> Router<Arc<Shared>> {
    Router::new().route("/api/chat-sources", get(list_get).post(list_post))
}

/// Keeps the published list current. Runs for the life of the runtime.
pub async fn watch(shared: Arc<Shared>) {
    loop {
        let poked = tokio::select! {
            () = shared.sources_poke.notified() => true,
            () = tokio::time::sleep(POLL) => false,
        };
        if poked {
            tokio::time::sleep(SETTLE).await;
        } else if shared.hub.counts().panel == 0 {
            continue;
        }
        let _ = refresh(&shared).await;
    }
}

/// Reads the list from the host and publishes it when it changed. `Err` carries a translated
/// explanation; the published list is then left as it was (a busy host is not "no sources").
pub async fn refresh(shared: &Arc<Shared>) -> Result<Vec<ChatSourceInfo>, String> {
    let host = shared.host.clone();
    let mut list =
        tokio::task::spawn_blocking(move || host.chat_sources()).await.map_err(|_| t!("Api.Err.NoHost"))??;
    shared.config.read(|config| {
        for source in &mut list {
            source.style = styles::from_scene(config, &source.style);
            if !Styles::exists(config, &source.style) {
                source.style.clear();
            }
        }
    });
    publish(shared, &list);
    Ok(list)
}

fn publish(shared: &Shared, list: &[ChatSourceInfo]) {
    let mut known = shared.chat_sources.lock();
    if known.as_slice() == list {
        return;
    }
    *known = list.to_vec();
    drop(known);
    shared.hub.set_extra("chatSources", json!(list));
    shared.hub.notify("sources", &json!({ "sources": list }));
}

fn reply(shared: &Shared, list: &[ChatSourceInfo]) -> Response {
    ok(json!({ "sources": list, "defaultStyle": shared.config.read(Styles::in_use) }))
}

async fn list_get(State(shared): State<Arc<Shared>>) -> Response {
    match refresh(&shared).await {
        Ok(list) => reply(&shared, &list),
        Err(e) => fail(e),
    }
}

/// What a `POST /api/chat-sources` asks for.
#[derive(Debug, PartialEq)]
enum Request {
    /// Every source follows `style`, which becomes the plugin's style. Empty: the one it has.
    All {
        style: String,
    },
    One {
        id: String,
        update: ChatSourceUpdate,
    },
    /// A size that is kept on the canvas; `None`: as it was before.
    Fit {
        id: String,
        size: Option<ChatSize>,
    },
    /// Copies become sources of their own, see `Host::split_chat_source`.
    Split {
        id: String,
        scene: String,
    },
}

/// Reads a request; `None` when it is malformed or changes nothing. Sizes are clamped to the
/// limits of the source's own fields; whether a style exists is checked by the caller.
fn parse(body: &Map<String, Value>) -> Option<Request> {
    let style = match body.get("style") {
        None => None,
        Some(v) => Some(v.as_str()?.trim().chars().take(MAX_ID).collect::<String>()),
    };
    if body.get("all") == Some(&Value::Bool(true)) {
        return style.map(|style| Request::All { style });
    }
    let id = body.get("id")?.as_str()?.trim();
    if id.is_empty() || id.len() > MAX_ID {
        return None;
    }
    let px = |v: &Value| -> Option<u32> {
        let n = v.as_f64().filter(|n| n.is_finite() && *n >= 1.0)?;
        Some(n.round().clamp(100.0, 8192.0) as u32)
    };
    if let Some(fit) = body.get("fit") {
        let size = match fit.as_array().map(Vec::as_slice) {
            Some([width, height]) => Some(ChatSize::new(px(width)?, px(height)?)),
            None if fit.is_null() => None,
            _ => return None,
        };
        return Some(Request::Fit { id: id.to_string(), size });
    }
    if let Some(scene) = body.get("split") {
        return Some(Request::Split { id: id.to_string(), scene: scene.as_str()?.to_string() });
    }
    let side = |key: &str| -> Option<Option<u32>> {
        match body.get(key) {
            None => Some(None),
            Some(v) => px(v).map(Some),
        }
    };
    let zoom = match body.get("zoom") {
        None => None,
        Some(v) => Some(streamchat_core::clamp_zoom(v.as_f64().filter(|n| n.is_finite())?.round() as i64)),
    };
    let parts = match body.get("parts") {
        None => None,
        Some(v) => {
            let p = v.as_str()?.trim();
            Some(streamchat_core::PARTS.contains(&p).then(|| p.to_string())?)
        }
    };
    let update = ChatSourceUpdate { style, width: side("width")?, height: side("height")?, zoom, parts };
    if update == ChatSourceUpdate::default() {
        return None;
    }
    Some(Request::One { id: id.to_string(), update })
}

async fn list_post(State(shared): State<Arc<Shared>>, bytes: Bytes) -> Response {
    let Some(request) = parse(&body_object(&bytes)) else { return fail(t!("Api.Err.BadRequest")) };
    let wanted_style = match &request {
        Request::All { style } => style.as_str(),
        Request::One { update, .. } => update.style.as_deref().unwrap_or_default(),
        Request::Fit { .. } | Request::Split { .. } => "",
    };
    if !wanted_style.is_empty() && !shared.config.read(|c| Styles::exists(c, wanted_style)) {
        return fail(t!("Style.Err.Unknown"));
    }
    let result = match request {
        Request::All { style } => all_follow(&shared, &style).await,
        Request::One { id, mut update } => {
            update.style = update.style.map(|style| shared.config.read(|c| styles::for_scene(c, &style)));
            let host = shared.host.clone();
            tokio::task::spawn_blocking(move || host.update_chat_source(&id, update))
                .await
                .unwrap_or_else(|_| Err(String::new()))
        }
        Request::Fit { id, size } => {
            let host = shared.host.clone();
            tokio::task::spawn_blocking(move || host.fit_chat_source(&id, size))
                .await
                .unwrap_or_else(|_| Err(String::new()))
        }
        Request::Split { id, scene } => {
            let host = shared.host.clone();
            tokio::task::spawn_blocking(move || host.split_chat_source(&id, &scene))
                .await
                .unwrap_or_else(|_| Err(String::new()))
        }
    };
    if let Err(e) = result {
        // A source that vanished meanwhile: the page gets the fresh list with the error.
        let _ = refresh(&shared).await;
        return fail(if e.is_empty() { t!("Api.Err.NoHost") } else { e });
    }
    match refresh(&shared).await {
        Ok(list) => reply(&shared, &list),
        Err(e) => fail(e),
    }
}

/// Makes `style` the plugin's style, unless it is empty, and lets every source follow it.
async fn all_follow(shared: &Arc<Shared>, style: &str) -> Result<(), String> {
    if !style.is_empty() {
        Styles::set_in_use(&shared.config, style).map_err(|e| e.0)?;
        shared.publish_styles(None);
    }
    let list = refresh(shared).await?;
    let host = shared.host.clone();
    tokio::task::spawn_blocking(move || {
        // Every source, not only those listed with a style of their own: the list can be a
        // moment old (a style chosen a second ago may not be in it yet).
        for source in &list {
            let update = ChatSourceUpdate { style: Some(String::new()), ..ChatSourceUpdate::default() };
            host.update_chat_source(&source.id, update)?;
        }
        Ok(())
    })
    .await
    .unwrap_or_else(|_| Err(String::new()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(body: Value) -> Option<Request> {
        parse(body.as_object().unwrap())
    }

    #[test]
    fn requests_are_read_strictly() {
        assert_eq!(parsed(json!({ "all": true, "style": "neon" })), Some(Request::All { style: "neon".into() }));
        assert_eq!(parsed(json!({ "all": true, "style": "" })), Some(Request::All { style: String::new() }));
        assert_eq!(parsed(json!({ "all": true })), None);
        assert_eq!(
            parsed(json!({ "id": "abc", "style": "" })),
            Some(Request::One {
                id: "abc".into(),
                update: ChatSourceUpdate { style: Some(String::new()), ..Default::default() }
            })
        );
        assert_eq!(
            parsed(json!({ "id": "abc", "width": 50, "height": 99999.4 })),
            Some(Request::One {
                id: "abc".into(),
                update: ChatSourceUpdate { style: None, width: Some(100), height: Some(8192), zoom: None, parts: None }
            })
        );
        assert_eq!(
            parsed(json!({ "id": "abc", "zoom": 1000 })),
            Some(Request::One { id: "abc".into(), update: ChatSourceUpdate { zoom: Some(300), ..Default::default() } })
        );
        assert_eq!(parsed(json!({ "id": "abc", "zoom": "big" })), None);
        assert_eq!(
            parsed(json!({ "id": "abc", "parts": "cards" })),
            Some(Request::One {
                id: "abc".into(),
                update: ChatSourceUpdate { parts: Some("cards".into()), ..Default::default() }
            })
        );
        assert_eq!(parsed(json!({ "id": "abc", "parts": "everything" })), None);
        let fit = |size| Some(Request::Fit { id: "abc".into(), size });
        assert_eq!(parsed(json!({ "id": "abc", "fit": [1280, 460.4] })), fit(Some(ChatSize::new(1280, 460))));
        assert_eq!(parsed(json!({ "id": "abc", "fit": null })), fit(None));
        assert_eq!(parsed(json!({ "id": "abc", "fit": [1280] })), None);
        assert_eq!(parsed(json!({ "id": "abc", "fit": true })), None);
        let split = |scene: &str| Some(Request::Split { id: "abc".into(), scene: scene.into() });
        assert_eq!(parsed(json!({ "id": "abc", "split": "" })), split(""));
        assert_eq!(parsed(json!({ "id": "abc", "split": "Main" })), split("Main"));
        assert_eq!(parsed(json!({ "id": "abc", "split": true })), None);
        assert_eq!(parsed(json!({ "id": "abc" })), None, "nothing to change");
        assert_eq!(parsed(json!({ "id": "", "style": "x" })), None);
        assert_eq!(parsed(json!({ "id": "abc", "width": "wide" })), None);
        assert_eq!(parsed(json!({ "id": "abc", "style": 5 })), None);
        assert_eq!(parsed(json!({ "style": "x" })), None);
    }
}
