//! API routes that need the engine: filters, demo messages, emote lookups, the image cache,
//! accounts and acting in chat.

use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Query, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, RETRY_AFTER, X_CONTENT_TYPE_OPTIONS};
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde_json::{Map, Value, json};
use streamchat_accounts::{ModAction, Moderation};
use streamchat_core::model::Platform;
use streamchat_core::t;
use streamchat_pics::{HOLD, HOLD_PANEL, PicReply};
use streamchat_rules::filters;

use crate::app::Shared;
use crate::http::{body_object, fail, ok};

type App = State<Arc<Shared>>;

/// The filters page sends whole rule lists with images: allow more than the default.
const FILTERS_LIMIT: usize = 2_000_000;

pub fn routes() -> Router<Arc<Shared>> {
    Router::new()
        .route("/api/filters", get(filters_get).post(filters_post).layer(DefaultBodyLimit::max(FILTERS_LIMIT)))
        .route("/api/test", post(test))
        .route("/api/refresh", post(refresh))
        .route("/api/7tv/emote", get(seventv_emote))
        .route("/api/7tv/search", get(seventv_search))
        .route("/api/emotes", get(emotes_search))
        .route("/pic", get(pic))
        .route("/avatar", get(avatar))
        .route("/api/accounts", get(accounts_get))
        .route("/api/accounts/twitch/login", post(twitch_login))
        .route("/api/accounts/twitch/logout", post(twitch_logout))
        .route("/api/chat/send", post(chat_send))
        .route("/api/chat/mod", post(chat_mod))
}

fn text<'a>(o: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    o.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn query<'a>(q: &'a Map<String, Value>, key: &str) -> &'a str {
    q.get(key).and_then(Value::as_str).unwrap_or("")
}

fn limit(q: &Map<String, Value>, default: usize, max: usize) -> usize {
    query(q, "limit").parse::<usize>().unwrap_or(default).clamp(1, max)
}

// ---- filters

async fn filters_get(State(shared): App) -> Response {
    axum::Json(json!({ "filters": &*shared.hub.filters(), "defaults": filters::defaults() })).into_response()
}

async fn filters_post(State(shared): App, bytes: Bytes) -> Response {
    let body = body_object(&bytes);
    let origin = body.get("origin").and_then(Value::as_str).map(|s| s.chars().take(64).collect::<String>());
    let patch = body.get("filters").cloned().unwrap_or(Value::Null);
    let ops = body.get("ruleOps").cloned().unwrap_or(Value::Null);
    let rules = shared.engine.rules();
    let pictures = rules.patch(&patch, &ops, origin.as_deref());
    let warn = rules.pictures_warning(&pictures).await;
    // Read now: a picture that came meanwhile has changed its rule.
    let mut reply = json!({ "filters": &*shared.hub.filters() });
    if let Some(warn) = warn {
        reply["warn"] = json!(warn);
    }
    ok(reply)
}

// ---- demo messages and reconnect

async fn test(State(shared): App, bytes: Bytes) -> Response {
    let body = body_object(&bytes);
    if body.get("preview") == Some(&json!(true)) {
        let pid = text(&body, "pid").map(|s| s.chars().take(64).collect::<String>());
        let previews = shared.engine.send_test(true, pid);
        return ok(json!({ "previews": previews }));
    }
    shared.engine.send_test(false, None);
    ok(json!({}))
}

async fn refresh(State(shared): App) -> Response {
    shared.engine.refresh();
    ok(json!({}))
}

// ---- emote lookups for the settings page

async fn seventv_emote(State(shared): App, Query(q): Query<Map<String, Value>>) -> Response {
    match shared.engine.seventv.get_emote(query(&q, "q")).await {
        Ok(found) => ok(json!({ "image": found.image, "animated": found.animated })),
        Err(e) => fail(e.message()),
    }
}

async fn seventv_search(State(shared): App, Query(q): Query<Map<String, Value>>) -> Response {
    let text: String = query(&q, "q").trim().chars().take(100).collect();
    match shared.engine.seventv.search(&text, limit(&q, 24, 48)).await {
        Ok(items) => ok(json!({ "items": items })),
        Err(e) => fail(e.message()),
    }
}

async fn emotes_search(State(shared): App, Query(q): Query<Map<String, Value>>) -> Response {
    let items = shared.engine.emotes.search(query(&q, "q"), limit(&q, 60, 120));
    ok(json!({ "items": items }))
}

// ---- the image cache

async fn pic(State(shared): App, Query(q): Query<Map<String, Value>>) -> Response {
    // Pages that can wait (settings, previews) ask to be held longer than a live overlay.
    let hold = if query(&q, "hold") == "1" { HOLD_PANEL } else { HOLD };
    pic_reply(&shared, query(&q, "u"), hold).await
}

/// A person's picture for the "avatars" chat setting: `?p=twitch&id=<user id>` or
/// `?p=kick&n=<name>`, looked up once (crate::avatars) and then served like `/pic`.
async fn avatar(State(shared): App, Query(q): Query<Map<String, Value>>) -> Response {
    let Some(key) = crate::avatars::key(query(&q, "p"), query(&q, "id"), query(&q, "n")) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    match shared.engine.avatars.get(&key).await {
        Some(url) => pic_reply(&shared, &url, HOLD_PANEL).await,
        None => {
            let mut res = StatusCode::NOT_FOUND.into_response();
            res.headers_mut().insert(CACHE_CONTROL, HeaderValue::from_static("private, max-age=600"));
            res
        }
    }
}

async fn pic_reply(shared: &Shared, url: &str, hold: std::time::Duration) -> Response {
    let reply = shared.engine.pics.get(url, hold).await;
    let status = StatusCode::from_u16(reply.status()).unwrap_or(StatusCode::BAD_GATEWAY);
    match reply {
        PicReply::Ready(pic) => {
            let mut res = pic.bytes.to_vec().into_response();
            let h = res.headers_mut();
            h.insert(CONTENT_TYPE, HeaderValue::from_static(pic.mime()));
            h.insert(CACHE_CONTROL, HeaderValue::from_static(pic.cache_control()));
            h.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
            res
        }
        PicReply::Pending => {
            let mut res = status.into_response();
            res.headers_mut().insert(RETRY_AFTER, HeaderValue::from_static("5"));
            res
        }
        PicReply::Failed { .. } | PicReply::NotAllowed => status.into_response(),
    }
}

// ---- accounts

async fn accounts_get(State(shared): App) -> Response {
    axum::Json(shared.engine.accounts.snapshot()).into_response()
}

async fn twitch_login(State(shared): App) -> Response {
    match shared.engine.accounts.twitch_login().await {
        Ok(pending) => ok(json!({ "pending": pending })),
        Err(e) => fail(e),
    }
}

async fn twitch_logout(State(shared): App) -> Response {
    match shared.engine.accounts.twitch_logout().await {
        Ok(()) => ok(json!({})),
        Err(e) => fail(e),
    }
}

// ---- acting in chat

fn platform_of(body: &Map<String, Value>) -> Option<Platform> {
    text(body, "platform").and_then(Platform::parse)
}

async fn chat_send(State(shared): App, bytes: Bytes) -> Response {
    let body = body_object(&bytes);
    let (Some(platform), Some(channel), Some(message)) =
        (platform_of(&body), text(&body, "channel"), text(&body, "text"))
    else {
        return fail(t!("Api.Err.BadRequest"));
    };
    match shared.engine.accounts.send(platform, channel, message, text(&body, "replyTo")).await {
        Ok(()) => ok(json!({})),
        Err(e) => fail(e),
    }
}

async fn chat_mod(State(shared): App, bytes: Bytes) -> Response {
    let body = body_object(&bytes);
    let action = match text(&body, "action") {
        Some("delete") => ModAction::Delete,
        Some("timeout") => ModAction::Timeout,
        Some("ban") => ModAction::Ban,
        Some("unban") => ModAction::Unban,
        _ => return fail(t!("Api.Err.BadRequest")),
    };
    let (Some(platform), Some(channel)) = (platform_of(&body), text(&body, "channel")) else {
        return fail(t!("Api.Err.BadRequest"));
    };
    let owned = |key: &str| text(&body, key).map(str::to_string);
    let request = Moderation {
        action,
        platform,
        channel: channel.to_string(),
        message_id: owned("id"),
        user_id: owned("userId"),
        user_name: owned("userName"),
        seconds: body.get("seconds").and_then(Value::as_u64).map(|s| s.min(u64::from(u32::MAX)) as u32),
        reason: owned("reason").map(|r| r.chars().take(500).collect()),
    };
    match shared.engine.accounts.moderate(request).await {
        Ok(()) => ok(json!({})),
        Err(e) => fail(e),
    }
}
