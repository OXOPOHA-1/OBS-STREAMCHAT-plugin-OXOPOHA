//! WebSockets against a local server: messages both ways, pings, size limit, closing.

mod common;

use std::net::SocketAddr;
use std::time::Duration;

use common::HOST;
use futures_util::{SinkExt, StreamExt};
use streamchat_core::net::{NetError, WsConn, WsDial, WsEvent};
use streamchat_net::{NetClient, NetOptions, ProxyKind, parse_proxy};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

/// What the test server should do once a client is connected.
#[derive(Clone, Copy)]
enum Script {
    /// Echo text back; on "ping-me" send a protocol ping first; on "big" send 2 MiB.
    Echo,
    /// Close at once with a reason.
    CloseNow,
}

/// Starts a server; every frame it receives is reported on the channel.
async fn ws_server(script: Script) -> (SocketAddr, mpsc::UnboundedReceiver<Message>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Ok((sock, _)) = listener.accept().await {
            let tx = tx.clone();
            tokio::spawn(async move {
                let Ok(mut ws) = tokio_tungstenite::accept_async(sock).await else { return };
                if let Script::CloseNow = script {
                    let frame = CloseFrame { code: CloseCode::Away, reason: "bye".into() };
                    let _ = ws.close(Some(frame)).await;
                }
                while let Some(Ok(msg)) = ws.next().await {
                    let _ = tx.send(msg.clone());
                    if let Message::Text(text) = msg {
                        if text.as_str() == "ping-me" {
                            let _ = ws.send(Message::Ping(b"hi".to_vec().into())).await;
                        }
                        let reply = if text.as_str() == "big" { "x".repeat(2 << 20) } else { format!("echo {text}") };
                        if ws.send(Message::text(reply)).await.is_err() {
                            return;
                        }
                    }
                }
            });
        }
    });
    (addr, rx)
}

fn client(addr: SocketAddr) -> NetClient {
    NetClient::new(NetOptions { resolve: vec![(HOST.into(), addr)], ..NetOptions::default() })
}

async fn next(conn: &mut streamchat_core::net::WsConn) -> WsEvent {
    tokio::time::timeout(Duration::from_secs(5), conn.next()).await.expect("an event in time")
}

#[tokio::test]
async fn messages_pings_and_closing() {
    let (addr, mut frames) = ws_server(Script::Echo).await;
    let client = client(addr);
    let url = format!("ws://{HOST}:{}/chat", addr.port());
    let mut conn =
        client.connect(&url, &[("Origin".into(), "https://example.com".into())], Duration::from_secs(5)).await.unwrap();
    assert!(conn.send("hello").await);
    assert_eq!(next(&mut conn).await, WsEvent::Text("echo hello".into()));
    assert!(conn.send("ping-me").await);
    assert_eq!(next(&mut conn).await, WsEvent::Text("echo ping-me".into()));
    let mut got_pong = false;
    for _ in 0..3 {
        if let Ok(Some(Message::Pong(data))) = tokio::time::timeout(Duration::from_secs(2), frames.recv()).await {
            assert_eq!(&data[..], b"hi");
            got_pong = true;
            break;
        }
    }
    assert!(got_pong, "the server's ping was answered");
    drop(conn);
    let closed = tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(msg) = frames.recv().await {
            if matches!(msg, Message::Close(_)) {
                return true;
            }
        }
        false
    });
    assert!(closed.await.unwrap(), "dropping the connection closes it");
}

#[tokio::test]
async fn oversized_messages_end_the_connection() {
    let (addr, _frames) = ws_server(Script::Echo).await;
    let mut conn =
        client(addr).connect(&format!("ws://{HOST}:{}/", addr.port()), &[], Duration::from_secs(5)).await.unwrap();
    assert!(conn.send("big").await);
    match next(&mut conn).await {
        WsEvent::Closed(reason) => assert!(reason.contains("too long"), "{reason}"),
        other => panic!("expected Closed, got {other:?}"),
    }
    assert!(matches!(next(&mut conn).await, WsEvent::Closed(_)));
}

#[tokio::test]
async fn server_close_is_reported_last() {
    let (addr, _frames) = ws_server(Script::CloseNow).await;
    let mut conn =
        client(addr).connect(&format!("ws://{HOST}:{}/", addr.port()), &[], Duration::from_secs(5)).await.unwrap();
    assert_eq!(next(&mut conn).await, WsEvent::Closed("closed by the server (1001 bye)".into()));
}

#[tokio::test]
async fn handshake_failures_and_timeouts() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            tokio::spawn(async move {
                use tokio::io::{AsyncReadExt, AsyncWriteExt};
                let mut buf = [0u8; 2048];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                if String::from_utf8_lossy(&buf[..n]).contains("GET /silent") {
                    tokio::time::sleep(Duration::from_secs(10)).await;
                } else {
                    let _ = sock.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n").await;
                }
            });
        }
    });
    let client = client(addr);
    let err = client.connect(&format!("ws://{HOST}:{}/", addr.port()), &[], Duration::from_secs(5)).await.err();
    assert_eq!(err, Some(NetError::Protocol("WebSocket handshake answered HTTP 403".into())));
    let err =
        client.connect(&format!("ws://{HOST}:{}/silent", addr.port()), &[], Duration::from_millis(300)).await.err();
    assert_eq!(err, Some(NetError::Timeout { received: false }));
    assert!(matches!(client.connect("https://x/", &[], Duration::from_secs(1)).await, Err(NetError::BadUrl(_))));
}

#[tokio::test]
async fn a_route_change_closes_sockets_on_the_old_path() {
    let (addr, _frames) = ws_server(Script::Echo).await;
    let client = client(addr);
    let mut conn = client.connect(&format!("ws://{HOST}:{}/", addr.port()), &[], Duration::from_secs(5)).await.unwrap();
    client.set_route(parse_proxy("127.0.0.1:9").unwrap().unwrap().route(ProxyKind::HttpConnect));
    assert_eq!(next(&mut conn).await, WsEvent::Closed("the route changed".into()));
}

#[tokio::test]
async fn dropping_only_the_sender_keeps_the_socket_open() {
    let (addr, mut frames) = ws_server(Script::Echo).await;
    let conn =
        client(addr).connect(&format!("ws://{HOST}:{}/", addr.port()), &[], Duration::from_secs(5)).await.unwrap();
    let WsConn { mut incoming, outgoing } = conn;
    assert!(outgoing.send("last words".into()).await.is_ok());
    drop(outgoing);
    let event = tokio::time::timeout(Duration::from_secs(5), incoming.recv()).await.unwrap();
    assert_eq!(event, Some(WsEvent::Text("echo last words".into())));
    assert_eq!(frames.recv().await, Some(Message::text("last words")));
    let quiet = tokio::time::timeout(Duration::from_millis(300), frames.recv()).await;
    assert!(quiet.is_err(), "no close while the reader is still there: {quiet:?}");
    drop(incoming);
    let closed = tokio::time::timeout(Duration::from_secs(5), frames.recv()).await.unwrap();
    assert!(matches!(closed, Some(Message::Close(_))), "{closed:?}");
}
