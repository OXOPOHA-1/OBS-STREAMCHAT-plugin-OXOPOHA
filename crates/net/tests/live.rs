//! Checks against the real services. They need the internet and are ignored by default:
//! `cargo test -p streamchat-net --test live -- --ignored`.

use std::time::Duration;

use streamchat_core::net::{Http, Request, WsDial, WsEvent};
use streamchat_net::{MeasureLimits, NetClient, NetOptions, Route, Strategy};

fn client() -> NetClient {
    NetClient::new(NetOptions::default())
}

/// Kick rejects TLS fingerprints it does not like with 403; the system TLS must pass.
#[tokio::test]
#[ignore]
async fn live_kick_channel() {
    let req = Request::get("https://kick.com/api/v2/channels/xqc").header("Accept", "application/json");
    let r = client().send(req).await.unwrap();
    assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body[..r.body.len().min(300)]));
    let channel: serde_json::Value = r.json().unwrap();
    assert!(channel["chatroom"]["id"].is_u64());
}

#[tokio::test]
#[ignore]
async fn live_youtube_generate_204() {
    let r = client().send(Request::get("https://www.youtube.com/generate_204")).await.unwrap();
    assert_eq!(r.status, 204);
}

/// Google must accept every way of cutting the ClientHello.
#[tokio::test]
#[ignore]
async fn live_youtube_through_every_bypass_strategy() {
    let client = client();
    for strategy in Strategy::ALL {
        let route = Route::Bypass { strategy };
        let m = client.measure(&route, "https://www.youtube.com/generate_204", MeasureLimits::default()).await;
        assert_eq!((m.status, m.error.clone()), (Some(204), None), "{strategy}");
        client.set_route(route);
        let r = client.send(Request::get("https://www.youtube.com/generate_204")).await.unwrap();
        assert_eq!(r.status, 204, "{strategy}");
    }
}

#[tokio::test]
#[ignore]
async fn live_7tv_global_set() {
    let r = client().send(Request::get("https://7tv.io/v3/emote-sets/global")).await.unwrap();
    assert_eq!(r.status, 200);
    let set: serde_json::Value = r.json().unwrap();
    assert!(set["emotes"].as_array().is_some_and(|e| !e.is_empty()));
}

#[tokio::test]
#[ignore]
async fn live_twitch_irc_websocket() {
    let client = client();
    let mut conn = client.connect("wss://irc-ws.chat.twitch.tv:443", &[], Duration::from_secs(15)).await.unwrap();
    assert!(conn.send("NICK justinfan12345").await);
    assert!(conn.send("JOIN #bratishkinoff").await);
    let mut lines = String::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    while !lines.contains("JOIN #bratishkinoff") {
        match tokio::time::timeout_at(deadline, conn.next()).await {
            Ok(WsEvent::Text(text)) => lines.push_str(&text),
            other => panic!("no JOIN confirmation: {other:?}; got {lines}"),
        }
    }
    assert!(lines.contains(":tmi.twitch.tv 001 justinfan12345"));
}
