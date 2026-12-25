//! How the hub's events travel to a page: `GET /events`.
//!
//! * As a WebSocket, which our own pages use: one text message per event, `{"e": name, "d": data}`.
//!   A browser allows only six ordinary connections to one address, shared by all of its pages, so
//!   with event streams the seventh open chat would never load. WebSockets have a far larger limit
//!   of their own.
//! * As an event stream (Server-Sent Events) for a request that does not ask for an upgrade: easy
//!   to read with any tool, and the way back for a page whose WebSocket does not get through.

use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::{Query, Request, State};
use axum::http::header::{
    CACHE_CONTROL, CONNECTION, CONTENT_TYPE, SEC_WEBSOCKET_ACCEPT, SEC_WEBSOCKET_KEY, SEC_WEBSOCKET_VERSION, UPGRADE,
    USER_AGENT,
};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use futures_util::{SinkExt, StreamExt, stream};
use hyper_util::rt::TokioIo;
use serde_json::{Map, Value};
use streamchat_core::hub::{ClientInfo, ClientKind, Frame, Subscription};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::time::{Instant, Interval, MissedTickBehavior, interval, timeout};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};

use crate::app::Shared;

const PING_EVERY: Duration = Duration::from_secs(15);
/// A page that answers no ping, or takes nothing, for this long is gone.
const SILENCE_LIMIT: Duration = Duration::from_secs(45);
/// Time given to the closing handshake.
const CLOSE_WAIT: Duration = Duration::from_secs(1);
/// Pages have nothing to say here; anything longer is not one of ours.
const MAX_INCOMING: usize = 4096;

pub async fn events(
    State(shared): State<Arc<Shared>>,
    Query(q): Query<Map<String, Value>>,
    mut req: Request,
) -> Response {
    let info = client_info(&q, req.headers());
    if *req.method() != Method::GET || !wants_websocket(req.headers()) {
        return event_stream(shared.hub.subscribe(info));
    }
    let accept = match accept_key(req.headers()) {
        Ok(key) => key,
        Err(refusal) => return refusal,
    };
    let upgrade = hyper::upgrade::on(&mut req);
    let hub = shared.hub.clone();
    tokio::spawn(async move {
        match upgrade.await {
            Ok(io) => serve_socket(TokioIo::new(io), hub.subscribe(info)).await,
            Err(e) => log::debug!(target: "app", "a page left during the WebSocket handshake: {e}"),
        }
    });
    let mut res = StatusCode::SWITCHING_PROTOCOLS.into_response();
    let h = res.headers_mut();
    h.insert(CONNECTION, HeaderValue::from_static("Upgrade"));
    h.insert(UPGRADE, HeaderValue::from_static("websocket"));
    h.insert(SEC_WEBSOCKET_ACCEPT, accept);
    res
}

/// How the page introduces itself in the address.
fn client_info(q: &Map<String, Value>, headers: &HeaderMap) -> ClientInfo {
    let param = |k: &str| q.get(k).and_then(Value::as_str).filter(|s| !s.is_empty());
    let kind = match param("kind") {
        Some(k) => ClientKind::parse(k),
        None if param("preview") == Some("1") => ClientKind::Preview,
        None => ClientKind::Legacy,
    };
    ClientInfo {
        kind,
        pid: param("pid").map(str::to_string),
        // A page may name an OBS source ("view") or a style; a style has a view of its own.
        view: param("view").map(str::to_string).or_else(|| param("style").map(|style| format!("style:{style}"))),
        history: param("history") != Some("0"),
        user_agent: headers.get(USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or("").to_string(),
    }
}

fn keep_alive() -> Interval {
    let mut tick = interval(PING_EVERY);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    // The first tick is immediate, and a page that just connected needs no ping.
    tick.reset();
    tick
}

// ---- event stream

fn sse_text(f: &Frame) -> String {
    format!("event: {}\ndata: {}\n\n", f.event(), f.json())
}

fn event_stream(sub: Subscription) -> Response {
    // `retry` makes the browser reconnect after two seconds.
    let hello = stream::iter([Bytes::from_static(b"retry: 2000\n\n")]);
    let events = stream::unfold((sub, keep_alive()), |(mut sub, mut tick)| async {
        let bytes = tokio::select! {
            f = sub.recv() => Bytes::from(sse_text(&f?)),
            _ = tick.tick() => Bytes::from_static(b": ping\n\n"),
        };
        Some((bytes, (sub, tick)))
    });
    let mut res = Body::from_stream(hello.chain(events).map(Ok::<_, Infallible>)).into_response();
    let h = res.headers_mut();
    h.insert(CONTENT_TYPE, HeaderValue::from_static("text/event-stream; charset=utf-8"));
    h.insert(CACHE_CONTROL, HeaderValue::from_static("no-cache, no-transform"));
    res
}

// ---- WebSocket

/// Whether a comma-separated header lists `token`.
fn lists(headers: &HeaderMap, name: HeaderName, token: &str) -> bool {
    headers
        .get_all(name)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .any(|t| t.trim().eq_ignore_ascii_case(token))
}

fn wants_websocket(headers: &HeaderMap) -> bool {
    lists(headers, CONNECTION, "upgrade") && lists(headers, UPGRADE, "websocket")
}

fn accept_key(headers: &HeaderMap) -> Result<HeaderValue, Response> {
    if headers.get(SEC_WEBSOCKET_VERSION).is_none_or(|v| v != "13") {
        let version = [(SEC_WEBSOCKET_VERSION, "13")];
        return Err((StatusCode::UPGRADE_REQUIRED, version, "Unsupported WebSocket version").into_response());
    }
    headers
        .get(SEC_WEBSOCKET_KEY)
        .and_then(|key| HeaderValue::from_str(&derive_accept_key(key.as_bytes())).ok())
        .ok_or_else(|| (StatusCode::BAD_REQUEST, "Bad request").into_response())
}

fn socket_text(f: &Frame) -> String {
    let name = Value::from(f.event());
    format!("{{\"e\":{name},\"d\":{}}}", f.json())
}

/// Sends events until the page leaves, falls silent, or is cut off by the hub. Dropping the
/// subscription at the end disconnects the page.
async fn serve_socket<S: AsyncRead + AsyncWrite + Unpin>(io: S, mut sub: Subscription) {
    let config = WebSocketConfig::default()
        .read_buffer_size(MAX_INCOMING)
        .max_message_size(Some(MAX_INCOMING))
        .max_frame_size(Some(MAX_INCOMING));
    let mut ws = WebSocketStream::from_raw_socket(io, Role::Server, Some(config)).await;
    let mut tick = keep_alive();
    let mut heard = Instant::now();
    loop {
        let out = tokio::select! {
            // What the page said comes first: after a slow send its answer may already be here,
            // and it must count before the silence is measured.
            biased;
            said = ws.next() => match said {
                // Reading a ping queues the answer; `flush` sends it.
                Some(Ok(Message::Ping(_))) => {
                    heard = Instant::now();
                    if !matches!(timeout(SILENCE_LIMIT, ws.flush()).await, Ok(Ok(()))) {
                        break;
                    }
                    continue;
                }
                Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                Some(Ok(_)) => {
                    heard = Instant::now();
                    continue;
                }
            },
            _ = tick.tick() => {
                if heard.elapsed() >= SILENCE_LIMIT {
                    break;
                }
                Message::Ping(Bytes::new())
            }
            f = sub.recv() => match f {
                Some(f) => Message::text(socket_text(&f)),
                None => break,
            },
        };
        // While this waits, new events pile up in the hub, which cuts the page off at its limit.
        if !matches!(timeout(SILENCE_LIMIT, ws.send(out)).await, Ok(Ok(()))) {
            break;
        }
    }
    drop(sub);
    let _ = timeout(CLOSE_WAIT, ws.close(None)).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use streamchat_core::clock::ManualClock;
    use streamchat_core::hub::Hub;
    use tokio::io::DuplexStream;
    use tokio::task::JoinHandle;

    fn hub() -> Arc<Hub> {
        Hub::new(tokio::runtime::Handle::current(), ManualClock::new(1))
    }

    /// A page connected through a pipe that holds `room` bytes.
    async fn page(hub: &Arc<Hub>, room: usize) -> (WebSocketStream<DuplexStream>, JoinHandle<()>) {
        let (server, client) = tokio::io::duplex(room);
        let sub = hub.subscribe(ClientInfo { kind: ClientKind::Dock, ..Default::default() });
        let task = tokio::spawn(serve_socket(server, sub));
        (WebSocketStream::from_raw_socket(client, Role::Client, None).await, task)
    }

    async fn next_event(ws: &mut WebSocketStream<DuplexStream>) -> Value {
        loop {
            if let Message::Text(text) = ws.next().await.unwrap().unwrap() {
                return serde_json::from_str(text.as_str()).unwrap();
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_page_that_answers_pings_stays() {
        let hub = hub();
        let (mut ws, task) = page(&hub, 65536).await;
        assert_eq!(next_event(&mut ws).await["e"], "init");
        assert_eq!(next_event(&mut ws).await, json!({ "e": "clients", "d": hub.counts() }));
        // Reading is what answers the pings.
        let mut pings = 0;
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(200) {
            pings += u32::from(ws.next().await.unwrap().unwrap().is_ping());
        }
        assert!(pings >= 13, "{pings}");
        assert_eq!(hub.counts().dock, 1);
        hub.notify("note", &json!({ "text": "a\n\"b\"" }));
        assert_eq!(next_event(&mut ws).await, json!({ "e": "note", "d": { "text": "a\n\"b\"" } }));

        ws.close(None).await.unwrap();
        while ws.next().await.is_some_and(|m| m.is_ok()) {}
        task.await.unwrap();
        assert_eq!(hub.counts().dock, 0);
    }

    #[tokio::test(start_paused = true)]
    async fn a_silent_page_is_disconnected() {
        let hub = hub();
        let (ws, task) = page(&hub, 65536).await;
        let started = Instant::now();
        task.await.unwrap();
        let waited = started.elapsed();
        assert!(waited >= SILENCE_LIMIT && waited < SILENCE_LIMIT * 2, "{waited:?}");
        assert_eq!(hub.counts().dock, 0);
        drop(ws);
    }

    #[tokio::test(start_paused = true)]
    async fn a_page_that_takes_nothing_is_disconnected() {
        let hub = hub();
        // Too small a pipe for the first event: the send never finishes.
        let (ws, task) = page(&hub, 64).await;
        task.await.unwrap();
        assert_eq!(hub.counts().dock, 0);
        drop(ws);
    }

    #[tokio::test(start_paused = true)]
    async fn the_event_stream_carries_the_same_events() {
        let hub = hub();
        let sub = hub.subscribe(ClientInfo::default());
        let mut body = event_stream(sub).into_body().into_data_stream();
        let mut text = String::new();
        while !text.contains(": ping\n\n") {
            text.push_str(std::str::from_utf8(&body.next().await.unwrap().unwrap()).unwrap());
        }
        assert!(text.starts_with("retry: 2000\n\nevent: init\ndata: {"), "{text}");
        assert!(text.contains("\n\nevent: clients\ndata: {"), "{text}");
        drop(body);
        assert_eq!(hub.counts().legacy, 0);
    }

    #[test]
    fn only_a_complete_handshake_is_accepted() {
        let headers = |list: &[(&'static str, &'static str)]| -> HeaderMap {
            list.iter().map(|(k, v)| (HeaderName::from_static(k), HeaderValue::from_static(v))).collect()
        };
        assert!(wants_websocket(&headers(&[("connection", "keep-alive, Upgrade"), ("upgrade", "WebSocket")])));
        assert!(!wants_websocket(&headers(&[("connection", "keep-alive"), ("upgrade", "websocket")])));
        assert!(!wants_websocket(&headers(&[("connection", "Upgrade"), ("upgrade", "h2c")])));

        let key = ("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==");
        let accepted = accept_key(&headers(&[("sec-websocket-version", "13"), key])).unwrap();
        assert_eq!(accepted, "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
        assert_eq!(accept_key(&headers(&[key])).unwrap_err().status(), StatusCode::UPGRADE_REQUIRED);
        let no_key = accept_key(&headers(&[("sec-websocket-version", "13")]));
        assert_eq!(no_key.unwrap_err().status(), StatusCode::BAD_REQUEST);
    }
}
