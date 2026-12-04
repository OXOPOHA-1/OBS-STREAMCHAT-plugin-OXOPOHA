//! Asking Kick which Pusher app its chat runs on: what is sent, which answers count, the store
//! cache, the 10-minute limit and the lookup after repeated key rejections. In paused time.

use std::time::Duration;

use serde_json::{Value, json};
use streamchat_core::Connector;
use streamchat_core::net::Method;
use streamchat_core::store::Store;

use super::connection::{API, LONG, cache, has_text, is_ok, known};
use super::*;
use crate::realtime::{DISCOVERY_URL, PusherApp, STORE_DOC};

const NEW_KEY: &str = "0123456789abcdef0123";

fn answer(connections: Value) -> Value {
    json!({ "data": { "connections": connections, "mode": "websocket" }, "message": "success" })
}

fn pusher(key: &str, cluster: &str) -> Value {
    json!({ "credentials": { "app_key": key, "cluster": cluster }, "provider": "pusher" })
}

fn url_of(key: &str, cluster: &str) -> String {
    format!("wss://ws-{cluster}.pusher.com/app/{key}?protocol=7&client=js&version=8.4.0&flash=false")
}

fn builtin_url() -> String {
    PusherApp::builtin().url()
}

/// Starts channel "k" and waits for its first connection attempt.
async fn start(ctx: &Ctx) -> std::sync::Arc<crate::chat::KickChat> {
    cache(ctx, json!({ "kick:k": known(1, 2, 3) }));
    ctx.http.route(&format!("{API}/channels/2/messages"), 200, json!({ "data": { "messages": [] } }));
    let chat = ctx.chat("k", None);
    chat.clone().start();
    assert!(wait_for(LONG, || !ctx.pusher.urls().is_empty()).await);
    chat
}

#[tokio::test(start_paused = true)]
async fn a_good_answer_is_used_and_stored() {
    let _l = ru();
    let ctx = Ctx::new();
    ctx.http.route(DISCOVERY_URL, 200, answer(json!([pusher(NEW_KEY, "eu")])));
    let chat = start(&ctx).await;
    assert!(wait_for(LONG, || is_ok(&ctx, "k")).await);
    assert_eq!(ctx.pusher.urls(), [url_of(NEW_KEY, "eu")]);
    let doc = ctx.store.load(STORE_DOC).unwrap();
    assert_eq!(
        (doc["appKey"].as_str(), doc["cluster"].as_str(), doc["at"].as_u64()),
        (Some(NEW_KEY), Some("eu"), Some(NOW))
    );

    // What was asked: Pusher only, as a web client with a fresh id, JSON both ways.
    let req = ctx.http.requests.lock().unwrap().iter().find(|r| r.url == DISCOVERY_URL).cloned().unwrap();
    assert_eq!(req.method, Method::Post);
    let header = |name: &str| req.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str());
    assert_eq!((header("Content-Type"), header("Accept")), (Some("application/json"), Some("application/json")));
    let body: Value = serde_json::from_slice(req.body.as_deref().unwrap()).unwrap();
    assert_eq!(body["capabilities"], json!({ "accepted_providers": [{ "provider": "pusher" }] }));
    assert_eq!(body["client"]["type"], "web");
    assert_eq!(body["client"]["id"].as_str().map(str::len), Some(36));
    assert!(!ctx.http.requests.lock().unwrap().iter().any(|r| r.url.contains("/realtime/auth")));
    chat.stop();
}

#[tokio::test(start_paused = true)]
async fn other_providers_garbage_and_errors_fall_back_to_the_stored_key_then_the_built_in_one() {
    let _l = ru();
    let bad_answers = [
        (200, answer(json!([{ "credentials": { "token": "x" }, "provider": "centrifugo" }])).to_string()),
        (200, answer(json!([pusher("not-hex-key-at-all!", "us2")])).to_string()),
        (200, answer(json!([pusher(NEW_KEY, "us2.evil.example/")])).to_string()),
        (200, "<html>Just a moment…</html>".to_string()),
        (200, json!({ "data": null }).to_string()),
        (403, "{}".to_string()),
        (429, "{}".to_string()),
        (503, "{}".to_string()),
    ];
    for (status, body) in bad_answers {
        // Nothing stored: the built-in key.
        let ctx = Ctx::new();
        ctx.http.route_text(DISCOVERY_URL, status, body.clone());
        let chat = start(&ctx).await;
        assert_eq!(ctx.pusher.urls()[0], builtin_url(), "{status} {body}");
        assert!(ctx.store.load(STORE_DOC).unwrap().get("appKey").is_none());
        chat.stop();

        // A key from before: kept and used.
        let ctx = Ctx::new();
        ctx.store.save(STORE_DOC, &json!({ "appKey": NEW_KEY, "cluster": "eu", "at": 1 }));
        ctx.http.route_text(DISCOVERY_URL, status, body.clone());
        let chat = start(&ctx).await;
        assert_eq!(ctx.pusher.urls()[0], url_of(NEW_KEY, "eu"), "{status} {body}");
        assert_eq!(ctx.store.load(STORE_DOC).unwrap()["appKey"], NEW_KEY);
        chat.stop();
    }
    // No connection at all, and a broken store document.
    let ctx = Ctx::new();
    ctx.http.fail(DISCOVERY_URL);
    ctx.store.save(STORE_DOC, &json!({ "appKey": "x", "cluster": 5 }));
    let chat = start(&ctx).await;
    assert_eq!(ctx.pusher.urls()[0], builtin_url());
    chat.stop();
}

#[tokio::test(start_paused = true)]
async fn asked_at_most_once_per_ten_minutes() {
    let _l = ru();
    let ctx = Ctx::new();
    ctx.http.route(DISCOVERY_URL, 503, json!({}));
    cache(&ctx, json!({ "kick:a": known(1, 2, 3), "kick:b": known(4, 5, 6) }));
    let a = ctx.chat("a", None);
    a.clone().start();
    assert!(wait_for(LONG, || is_ok(&ctx, "a")).await);
    // A second channel, and the first one restarted: no new question within 10 minutes.
    let b = ctx.chat("b", None);
    b.clone().start();
    assert!(wait_for(LONG, || is_ok(&ctx, "b")).await);
    a.stop();
    let a = ctx.chat("a", None);
    a.clone().start();
    assert!(wait_for(LONG, || is_ok(&ctx, "a")).await);
    assert_eq!(ctx.http.hits(DISCOVERY_URL), 1);
    // Ten minutes later it asks again.
    ctx.clock.advance(10 * 60 * 1000);
    a.stop();
    let a = ctx.chat("a", None);
    a.clone().start();
    assert!(wait_for(LONG, || is_ok(&ctx, "a")).await);
    assert_eq!(ctx.http.hits(DISCOVERY_URL), 2);
    a.stop();
    b.stop();
}

#[tokio::test(start_paused = true)]
async fn a_rejected_key_is_looked_up_again_and_the_new_one_connects() {
    let _l = ru();
    let ctx = Ctx::new();
    // Kick moved to a new key; its answer at start still names the old one.
    ctx.pusher.accept_key.lock().unwrap().replace(NEW_KEY.into());
    ctx.http.route(DISCOVERY_URL, 200, answer(json!([pusher(&PusherApp::builtin().key, "us2")])));
    let chat = start(&ctx).await;
    // Rejected again and again: the chat is read from the message list meanwhile; the key is not
    // asked for again within 10 minutes.
    assert!(wait_for(LONG, || has_text(&ctx, "k", "Подключено, с задержкой в несколько секунд")).await);
    assert!(ctx.pusher.count() >= 4);
    assert_eq!(ctx.http.hits(DISCOVERY_URL), 1);

    // Later Kick names the new key: after the next two rejections it is asked and used.
    ctx.http.route(DISCOVERY_URL, 200, answer(json!([pusher(NEW_KEY, "us2")])));
    ctx.clock.advance(10 * 60 * 1000);
    assert!(wait_for(LONG, || has_text(&ctx, "k", "Подключено")).await);
    assert_eq!(ctx.http.hits(DISCOVERY_URL), 2);
    assert_eq!(ctx.pusher.urls().last().cloned(), Some(url_of(NEW_KEY, "us2")));
    assert_eq!(ctx.store.load(STORE_DOC).unwrap()["appKey"], NEW_KEY);
    // A good connection: no more questions.
    let asked = ctx.http.hits(DISCOVERY_URL);
    ctx.clock.advance(20 * 60 * 1000);
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(ctx.http.hits(DISCOVERY_URL), asked);
    assert!(is_ok(&ctx, "k"));
    chat.stop();
}

#[test]
fn pusher_error_codes_in_both_shapes() {
    use crate::chat::pusher_error_code;
    assert_eq!(pusher_error_code(Some(&json!({ "code": 4001, "message": "x" }))), Some(4001));
    assert_eq!(pusher_error_code(Some(&json!(r#"{"code":4001}"#))), Some(4001));
    assert_eq!(pusher_error_code(Some(&json!("not json"))), None);
    assert_eq!(pusher_error_code(Some(&json!({ "code": null }))), None);
    assert_eq!(pusher_error_code(None), None);
}

#[test]
fn answers_with_several_providers() {
    let both = answer(json!([{ "provider": "centrifugo", "credentials": {} }, pusher(NEW_KEY, "mt1")]));
    assert_eq!(crate::realtime::parse_answer(&both), PusherApp::new(NEW_KEY, "mt1"));
    assert_eq!(crate::realtime::parse_answer(&answer(json!([pusher(NEW_KEY, "")]))), None);
    assert_eq!(crate::realtime::parse_answer(&json!([])), None);
}
