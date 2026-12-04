//! The local web server: pages, the event stream and the JSON API (see the design notes ("api-v2", kept outside this repository)).
//!
//! It listens on the loopback interface only. Every request must name this server in its `Host`
//! header (which defeats DNS rebinding), and requests that change something must look like they
//! come from our own pages (which defeats cross-site form posts): a JSON content type, and an
//! `Origin`, when present, that is this server.

use std::convert::Infallible;
use std::sync::Arc;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Query, Request, State};
use axum::http::header::{
    CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_TYPE, ETAG, HOST, IF_NONE_MATCH, ORIGIN, USER_AGENT,
    X_CONTENT_TYPE_OPTIONS,
};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde_json::{Map, Value, json};
use streamchat_core::ChatSize;
use streamchat_core::hub::{ClientInfo, ClientKind, FeatureError, HideSel};
use streamchat_core::i18n::{self, Lang};
use streamchat_core::look;
use streamchat_core::{t, tn};

use crate::app::Shared;
use crate::assets;
use crate::config::{channel_list, clean_dock};
use crate::styles::{Styles, style_view};

type App = State<Arc<Shared>>;

/// Body limit of ordinary JSON requests.
const SMALL: usize = 200_000;

pub fn router(shared: Arc<Shared>) -> Router {
    Router::new()
        .route("/events", get(events))
        .route("/api/app", get(app_get).post(app_post))
        .route("/api/prefs", get(prefs_get).post(prefs_post))
        .route("/api/styles", get(styles_get).post(styles_post))
        .route("/api/overlay", get(overlay_get))
        .route("/api/config", get(config_get).post(config_post))
        .route("/api/clear", post(clear))
        .route("/api/hide", post(hide))
        .route("/api/feature", post(feature))
        .route("/api/host/add-source", post(host_add_source))
        .route("/api/host/show-dock", post(host_show_dock))
        .route("/api/host/open", post(host_open))
        .merge(crate::http_engine::routes())
        .merge(crate::chat_sources::routes())
        .merge(crate::desk::routes())
        .merge(crate::uploads::routes())
        .merge(crate::backup::routes())
        .merge(crate::diag::routes())
        .fallback(static_file)
        .layer(DefaultBodyLimit::max(SMALL))
        .layer(middleware::from_fn_with_state(shared.clone(), guard))
        .with_state(shared)
}

// ---- guards

fn is_this_server(authority: &str, port: u16) -> bool {
    let Some((host, p)) = authority.rsplit_once(':') else { return false };
    p.parse() == Ok(port) && matches!(host, "127.0.0.1" | "localhost" | "[::1]")
}

async fn guard(State(shared): App, req: Request, next: Next) -> Response {
    let headers = req.headers();
    let host_ok = headers.get(HOST).and_then(|v| v.to_str().ok()).is_some_and(|h| is_this_server(h, shared.port));
    if !host_ok {
        return (StatusCode::FORBIDDEN, "Forbidden").into_response();
    }
    match *req.method() {
        Method::GET | Method::HEAD => {}
        Method::POST => {
            let origin_ok = match headers.get(ORIGIN).and_then(|v| v.to_str().ok()) {
                None => true,
                Some(o) => o.strip_prefix("http://").is_some_and(|rest| is_this_server(rest, shared.port)),
            };
            // A content type that browsers cannot send cross-site without asking first.
            let ctype = headers.get(CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase();
            let type_ok = ctype.starts_with("application/json")
                || ctype.starts_with("application/zip")
                || ctype.starts_with("application/x-zip-compressed")
                || ctype.starts_with("image/");
            if !origin_ok || !type_ok {
                return (StatusCode::FORBIDDEN, "Forbidden").into_response();
            }
        }
        _ => return (StatusCode::METHOD_NOT_ALLOWED, "Method not allowed").into_response(),
    }
    next.run(req).await
}

// ---- replies

pub(crate) fn ok(mut body: Value) -> Response {
    if let Some(o) = body.as_object_mut() {
        o.insert("ok".into(), json!(true));
    }
    axum::Json(body).into_response()
}

pub(crate) fn fail(error: impl Into<String>) -> Response {
    axum::Json(json!({ "ok": false, "error": error.into() })).into_response()
}

/// Parses a JSON request body; anything that is not an object counts as an empty one.
pub(crate) fn body_object(bytes: &Bytes) -> Map<String, Value> {
    match serde_json::from_slice::<Value>(bytes) {
        Ok(Value::Object(o)) => o,
        _ => Map::new(),
    }
}

fn origin_of(body: &Map<String, Value>) -> Option<String> {
    body.get("origin").and_then(Value::as_str).map(|s| s.chars().take(64).collect())
}

// ---- pages

async fn static_file(State(shared): App, req: Request) -> Response {
    if !matches!(*req.method(), Method::GET | Method::HEAD) {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    }
    let Some(file) = assets::resolve(req.uri().path()) else {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    };
    let lang = i18n::lang().code();
    let Some(asset) = assets::load(&file, &shared.build, lang) else {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    };
    let etag = format!("\"{}\"", asset.tag);
    // Always revalidate (pages must never be stale after an update), but answer 304 when unchanged.
    let fresh = req.headers().get(IF_NONE_MATCH).and_then(|v| v.to_str().ok()) == Some(etag.as_str());
    let mut res = if fresh { StatusCode::NOT_MODIFIED.into_response() } else { asset.bytes.into_response() };
    let h = res.headers_mut();
    h.insert(CONTENT_TYPE, HeaderValue::from_static(asset.mime));
    h.insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    h.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    if let Ok(v) = HeaderValue::from_str(&etag) {
        h.insert(ETAG, v);
    }
    res
}

// ---- event stream

async fn events(State(shared): App, Query(q): Query<Map<String, Value>>, headers: HeaderMap) -> Response {
    let param = |k: &str| q.get(k).and_then(Value::as_str).filter(|s| !s.is_empty());
    let kind = match param("kind") {
        Some(k) => ClientKind::parse(k),
        None if param("preview") == Some("1") => ClientKind::Preview,
        None => ClientKind::Legacy,
    };
    // A page may name an OBS source ("view") or a style; a style is published as its own view.
    let view = param("view").map(str::to_string).or_else(|| param("style").map(style_view));
    let info = ClientInfo {
        kind,
        pid: param("pid").map(str::to_string),
        view,
        history: param("history") != Some("0"),
        user_agent: headers.get(USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or("").to_string(),
    };
    let mut sub = shared.hub.subscribe(info);
    let stream = futures_util::stream::poll_fn(move |cx| {
        sub.poll_recv(cx).map(|frame| frame.map(|f| Ok::<_, Infallible>(Bytes::copy_from_slice(f.as_bytes()))))
    });
    let mut res = Body::from_stream(stream).into_response();
    let h = res.headers_mut();
    h.insert(CONTENT_TYPE, HeaderValue::from_static("text/event-stream; charset=utf-8"));
    h.insert(CACHE_CONTROL, HeaderValue::from_static("no-cache, no-transform"));
    res
}

// ---- app

async fn app_get(State(shared): App) -> Response {
    let mut info = shared.app_info();
    info["build"] = json!(shared.build);
    info["port"] = json!(shared.port);
    info["langSetting"] = json!(shared.config.read(|c| c.lang.clone()));
    info["counts"] = json!(shared.hub.counts());
    axum::Json(info).into_response()
}

async fn app_post(State(shared): App, bytes: Bytes) -> Response {
    let body = body_object(&bytes);
    let mut changed = Map::new();
    if let Some(lang) = body.get("lang").and_then(Value::as_str).filter(|l| matches!(*l, "auto" | "ru" | "en")) {
        shared.config.update(|c| c.lang = lang.to_string());
        shared.apply_language();
        changed.insert("lang".into(), json!(i18n::lang().code()));
    }
    if body.get("firstRunDone") == Some(&json!(true)) {
        shared.config.update(|c| c.first_run_done = true);
        changed.insert("firstRun".into(), json!(false));
    }
    if !changed.is_empty() {
        shared.refresh_app_info(Some(Value::Object(changed)));
        // Names of built-in styles and statuses are translated on this side.
        shared.publish_styles(None);
    }
    ok(json!({ "lang": i18n::lang().code() }))
}

// ---- preferences

fn prefs_of(shared: &Shared) -> Value {
    shared.config.read(|c| {
        json!({
            "hiddenUsers": c.hidden_users,
            "featuredSec": c.featured_sec,
            "featuredOn": c.featured_on,
            "chat": c.chat,
            "dock": c.dock,
        })
    })
}

async fn prefs_get(State(shared): App) -> Response {
    axum::Json(prefs_of(&shared)).into_response()
}

async fn prefs_post(State(shared): App, bytes: Bytes) -> Response {
    let body = body_object(&bytes);
    let origin = origin_of(&body);
    let (mut look_changed, mut dock_changed) = (false, false);
    shared.config.update(|c| {
        if let Some(s) = body.get("hiddenUsers").and_then(Value::as_str) {
            let s: String = s.chars().filter(|ch| !ch.is_control()).take(1000).collect();
            look_changed |= c.hidden_users != s;
            c.hidden_users = s;
        }
        if let Some(n) = body.get("featuredSec").and_then(Value::as_f64).filter(|n| n.is_finite()) {
            let n = n.clamp(0.0, 600.0).round() as u32;
            look_changed |= c.featured_sec != n;
            c.featured_sec = n;
        }
        if let Some(on) = body.get("featuredOn").and_then(Value::as_bool) {
            look_changed |= c.featured_on != on;
            c.featured_on = on;
        }
        // Chat settings: only the keys sent change; invalid values keep the current ones.
        if let Some(Value::Object(patch)) = body.get("chat") {
            let current = Value::Object(c.chat.clone());
            let mut wanted = c.chat.clone();
            wanted.extend(patch.iter().map(|(k, v)| (k.clone(), v.clone())));
            let next = look::chat_settings(&Value::Object(wanted), Some(&current));
            look_changed |= next != c.chat;
            c.chat = next;
        }
        if let Some(Value::Object(patch)) = body.get("dock") {
            let mut merged = c.dock.clone();
            merged.extend(patch.iter().map(|(k, v)| (k.clone(), v.clone())));
            let merged = clean_dock(&merged);
            dock_changed = merged != c.dock;
            c.dock = merged;
        }
    });
    if look_changed {
        shared.publish_styles(None);
    }
    if dock_changed {
        let dock = shared.config.read(|c| Value::Object(c.dock.clone()));
        shared.hub.set_extra("dock", dock.clone());
        shared.hub.notify("dock", &json!({ "dock": dock, "origin": origin }));
    }
    // The preferences both at the top level and as `prefs` (the settings page reads `prefs`).
    let prefs = prefs_of(&shared);
    let mut out = prefs.clone();
    out["prefs"] = prefs;
    ok(out)
}

// ---- styles

async fn styles_get(State(shared): App) -> Response {
    let mut listing = shared.config.read(Styles::listing);
    listing["schema"] = look::schema();
    axum::Json(listing).into_response()
}

async fn styles_post(State(shared): App, bytes: Bytes) -> Response {
    let body = body_object(&bytes);
    let origin = origin_of(&body);
    let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    let result = if let Some(save) = body.get("save").filter(|v| v.is_object()) {
        let name = text(save, "name").unwrap_or_default();
        let look_in = save.get("look").cloned().unwrap_or_else(|| json!({}));
        Styles::save(&shared.config, text(save, "id").as_deref(), &name, &look_in)
            .map(|style| json!({ "style": style }))
    } else if let Some(id) = body.get("remove").and_then(Value::as_str) {
        Styles::remove(&shared.config, id).map(|()| json!({}))
    } else if let Some(id) = body.get("defaultStyle").and_then(Value::as_str) {
        Styles::set_default(&shared.config, id).map(|()| json!({}))
    } else {
        return fail(t!("Api.Err.BadRequest"));
    };
    match result {
        Ok(reply) => {
            shared.publish_styles(origin.as_deref());
            ok(reply)
        }
        Err(e) => fail(e.0),
    }
}

async fn overlay_get(State(shared): App) -> Response {
    axum::Json(json!({ "settings": &*shared.hub.settings() })).into_response()
}

// ---- channels

fn mask_proxy(proxy: &str) -> String {
    match proxy.rsplit_once('@') {
        Some((creds, host)) => {
            let (scheme, creds) = creds.split_once("://").map_or(("", creds), |(s, c)| (s, c));
            let user = creds.split(':').next().unwrap_or("");
            let scheme = if scheme.is_empty() { String::new() } else { format!("{scheme}://") };
            format!("{scheme}{user}:***@{host}")
        }
        None => proxy.to_string(),
    }
}

fn public_config(shared: &Shared) -> Value {
    shared.config.read(|c| {
        json!({
            "youtube": c.youtube, "youtubeVideos": c.youtube_videos, "twitch": c.twitch, "kick": c.kick,
            "proxy": mask_proxy(&c.proxy), "seventvSet": c.seventv_set, "seventvYoutube": c.seventv_youtube,
        })
    })
}

async fn config_get(State(shared): App) -> Response {
    axum::Json(public_config(&shared)).into_response()
}

/// How long a channels save waits for the settings file before it answers the page.
const SAVE_WAIT: std::time::Duration = std::time::Duration::from_millis(120);

async fn config_post(State(shared): App, bytes: Bytes) -> Response {
    let body = body_object(&bytes);
    shared.config.update(|c| {
        // Only the lists that were sent change: a page that saves one setting (with an older
        // copy of the channels, or none) must never wipe the channels.
        for (key, list) in [
            ("youtube", &mut c.youtube),
            ("youtubeVideos", &mut c.youtube_videos),
            ("twitch", &mut c.twitch),
            ("kick", &mut c.kick),
        ] {
            if let Some(v) = body.get(key) {
                *list = channel_list(v);
            }
        }
        if let Some(p) = body.get("proxy").and_then(Value::as_str) {
            let p: String = p.trim().chars().filter(|ch| !ch.is_control()).take(300).collect();
            // The page shows credentials masked; sending the mask back means "unchanged".
            if p != mask_proxy(&c.proxy) {
                c.proxy = p;
            }
        }
        if let Some(s) = body.get("seventvSet").and_then(Value::as_str) {
            c.seventv_set = s.trim().chars().filter(|ch| !ch.is_control()).take(300).collect();
        }
        if let Some(v) = body.get("seventvYoutube") {
            c.seventv_youtube =
                !matches!(v, Value::Bool(false)) && v != &json!(0) && v != &json!("0") && v != &json!("false");
        }
    });
    // Channels are the one thing saved at once: losing them to a crash would silence the chat.
    // The write waits for the disk, which takes a second on a slow or busy one; the page is not
    // kept waiting for that. A failure that shows quickly is reported; a late one is logged and
    // the change stays pending for the next save.
    let config = shared.config.clone();
    let write = tokio::task::spawn_blocking(move || config.save_now());
    let saved = match tokio::time::timeout(SAVE_WAIT, write).await {
        Ok(done) => done.unwrap_or(false),
        Err(_still_writing) => true,
    };
    if !saved {
        return fail(t!("Api.Err.Save"));
    }
    shared.engine.apply_proxy(&shared.config.read(|c| c.proxy.clone()));
    let warn = shared.channels_changed();
    ok(json!({ "config": public_config(&shared), "warn": warn }))
}

// ---- chat actions that need no account

async fn clear(State(shared): App) -> Response {
    shared.hub.clear_all();
    ok(json!({}))
}

async fn hide(State(shared): App, bytes: Bytes) -> Response {
    let body = Value::Object(body_object(&bytes));
    let Some(sel) = HideSel::from_json(&body) else { return fail(t!("Api.Err.BadRequest")) };
    let undo = body.get("undo") == Some(&json!(true));
    let outcome = if undo { shared.hub.unhide(&sel) } else { shared.hub.hide(&sel) };
    // "Always" also puts the name on the list of users never shown on stream.
    if let HideSel::User { name: Some(name), forever: true, .. } = &sel {
        let name = name.trim().trim_start_matches('@').to_lowercase();
        let changed = shared.config.update(|c| {
            let mut names: Vec<String> =
                c.hidden_users.split(',').map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()).collect();
            let had = names.contains(&name);
            if undo {
                names.retain(|n| *n != name);
            } else if !had {
                names.push(name.clone());
            }
            let joined = names.join(",");
            let fits = joined.chars().count() <= 1000;
            if fits && joined != c.hidden_users {
                c.hidden_users = joined;
                true
            } else {
                false
            }
        });
        if changed {
            shared.publish_styles(None);
        }
    }
    let mut reply = outcome.event;
    reply["count"] = json!(outcome.count);
    ok(reply)
}

async fn feature(State(shared): App, bytes: Bytes) -> Response {
    let body = body_object(&bytes);
    if body.get("clear") == Some(&json!(true)) {
        shared.hub.feature_clear();
    } else if body.get("next") == Some(&json!(true)) {
        shared.hub.feature_next();
    } else if let Some(id) = body.get("id").and_then(Value::as_str) {
        if !shared.config.read(|c| c.featured_on) {
            return fail(t!("Feature.Err.Off"));
        }
        let queue = body.get("queue") == Some(&json!(true));
        // This message's own time on screen (0 = until removed); the setting when absent.
        let secs = body
            .get("sec")
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite())
            .map(|n| n.clamp(0.0, 600.0).round() as u32);
        return match shared.hub.feature_for(id, queue, secs) {
            Ok((state, queued)) => ok(json!({ "featured": state, "queued": queued })),
            Err(e) => {
                let text = match e {
                    FeatureError::NotFound => t!("Feature.Err.NotFound"),
                    FeatureError::QueueFull => tn!("Feature.Err.QueueFull", streamchat_core::hub::FEATURE_QUEUE_MAX),
                };
                axum::Json(json!({ "ok": false, "error": text, "featured": shared.hub.feature_state() }))
                    .into_response()
            }
        };
    } else {
        return fail(t!("Api.Err.BadRequest"));
    }
    ok(json!({ "featured": shared.hub.feature_state() }))
}

// ---- host actions

/// The size of an add-source request: `{width, height}` in pixels of a 1080p canvas; missing
/// means the standard size. Anything that is not a pair of positive numbers is refused.
fn source_size(body: &Map<String, Value>) -> Option<ChatSize> {
    match (body.get("width"), body.get("height")) {
        (None, None) => Some(ChatSize::default()),
        (Some(w), Some(h)) => {
            let side =
                |v: &Value| v.as_f64().filter(|n| n.is_finite() && *n >= 1.0).map(|n| n.round().min(8192.0) as u32);
            Some(ChatSize::new(side(w)?, side(h)?))
        }
        _ => None,
    }
}

async fn host_add_source(State(shared): App, bytes: Bytes) -> Response {
    let Some(size) = source_size(&body_object(&bytes)) else { return fail(t!("Api.Err.BadRequest")) };
    let host = shared.host.clone();
    if !host.info().can_add_source {
        return fail(t!("Api.Err.NoHost"));
    }
    match tokio::task::spawn_blocking(move || host.add_chat_source(size)).await {
        Ok(Ok(())) => ok(json!({})),
        Ok(Err(e)) if !e.is_empty() => fail(e),
        _ => fail(t!("Api.Err.NoHost")),
    }
}

async fn host_show_dock(State(shared): App) -> Response {
    if shared.host.show_dock() { ok(json!({})) } else { fail(t!("Api.Err.NoHost")) }
}

async fn host_open(State(shared): App, bytes: Bytes) -> Response {
    let body = body_object(&bytes);
    // A fixed list: a page can never make the host open an arbitrary address.
    let target = match body.get("what").and_then(Value::as_str) {
        Some("data") => shared.paths.root.display().to_string(),
        Some("logs") => shared.paths.logs.display().to_string(),
        Some("reports") => shared.paths.reports.display().to_string(),
        Some("help") => crate::app::HELP_URL.to_string(),
        Some("releases") => crate::app::RELEASES_URL.to_string(),
        // The plain page, never an address with the code in it: the default browser is not always
        // the one the person uses for Twitch, and the code would be shown there.
        Some("twitch-activate") => "https://www.twitch.tv/activate".to_string(),
        _ => return fail(t!("Api.Err.BadRequest")),
    };
    if shared.host.open_external(&target) { ok(json!({})) } else { fail(t!("Api.Err.NoHost")) }
}

/// A download reply with a file name.
pub(crate) fn download(bytes: Vec<u8>, mime: &'static str, file_name: &str) -> Response {
    let mut res = bytes.into_response();
    let h = res.headers_mut();
    h.insert(CONTENT_TYPE, HeaderValue::from_static(mime));
    if let Ok(v) = HeaderValue::from_str(&format!("attachment; filename=\"{file_name}\"")) {
        h.insert(CONTENT_DISPOSITION, v);
    }
    res
}

/// Picks the interface language from the setting and the host locale.
pub(crate) fn resolve_lang(setting: &str, host_locale: &str) -> Lang {
    Lang::parse(setting).unwrap_or_else(|| Lang::from_locale(host_locale))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_and_proxy_helpers() {
        assert!(is_this_server("127.0.0.1:4790", 4790));
        assert!(is_this_server("localhost:4790", 4790));
        assert!(!is_this_server("127.0.0.1:4791", 4790));
        assert!(!is_this_server("evil.example:4790", 4790));
        assert!(!is_this_server("127.0.0.1", 4790));
        assert_eq!(mask_proxy("http://bob:secret@10.0.0.1:8080"), "http://bob:***@10.0.0.1:8080");
        assert_eq!(mask_proxy("bob:secret@host:1"), "bob:***@host:1");
        assert_eq!(mask_proxy("127.0.0.1:1080"), "127.0.0.1:1080");
        assert_eq!(resolve_lang("auto", "ru-RU"), Lang::Ru);
        assert_eq!(resolve_lang("en", "ru-RU"), Lang::En);
    }

    #[test]
    fn add_source_size() {
        let size = |body: Value| source_size(body.as_object().unwrap());
        assert_eq!(size(json!({})), Some(ChatSize::default()));
        assert_eq!(size(json!({ "width": 400, "height": 600 })), Some(ChatSize::new(400, 600)));
        assert_eq!(size(json!({ "width": 10, "height": 99999 })), Some(ChatSize::new(100, 8192)));
        assert_eq!(size(json!({ "width": "x", "height": 600 })), None);
        assert_eq!(size(json!({ "width": 400 })), None);
    }
}
