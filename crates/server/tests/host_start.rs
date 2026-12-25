//! What a host relies on while the engine and its pages are only starting.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use serde_json::Value;
use streamchat_core::host::{Backend, NoHost};
use streamchat_server::{App, AppOptions};
use tokio_tungstenite::tungstenite::{self, Message, WebSocket};

fn options(tag: &str) -> (AppOptions, PathBuf) {
    let dir = std::env::temp_dir().join(format!("streamchat-start-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    (AppOptions { data_dir: dir.clone(), host: Arc::new(NoHost), port: Some(0) }, dir)
}

#[test]
fn a_page_opened_during_the_start_waits_for_it() {
    let (options, dir) = options("early");
    let (sent_tx, sent_rx) = mpsc::channel();
    let (page_tx, page_rx) = mpsc::channel();
    let app = App::start_with(options, move |port| {
        thread::spawn(move || {
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
            write!(s, "GET /dock HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n").unwrap();
            sent_tx.send(port).unwrap();
            let mut answer = Vec::new();
            s.read_to_end(&mut answer).unwrap();
            page_tx.send(String::from_utf8_lossy(&answer).into_owned()).unwrap();
        });
        // The request is out before the start goes on: nothing can have answered it yet.
        sent_rx.recv_timeout(Duration::from_secs(60)).unwrap();
        assert!(page_rx.recv_timeout(Duration::from_millis(100)).is_err());
        PAGE.lock().unwrap().replace(page_rx);
    })
    .unwrap();
    let page = PAGE.lock().unwrap().take().unwrap().recv_timeout(Duration::from_secs(60)).unwrap();
    assert!(page.starts_with("HTTP/1.1 200"), "{page}");
    app.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

static PAGE: std::sync::Mutex<Option<mpsc::Receiver<String>>> = std::sync::Mutex::new(None);

fn open_dock(port: u16) -> WebSocket<TcpStream> {
    let tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
    tcp.set_read_timeout(Some(Duration::from_millis(1500))).unwrap();
    tungstenite::client(format!("ws://127.0.0.1:{port}/events?kind=dock"), tcp).unwrap().0
}

/// The events that reach a page until nothing comes for a while.
fn events(ws: &mut WebSocket<TcpStream>) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    while let Ok(message) = ws.read() {
        if let Message::Text(text) = message {
            let mut frame: Value = serde_json::from_str(text.as_str()).unwrap();
            out.push((frame["e"].as_str().unwrap_or_default().to_string(), frame["d"].take()));
        }
    }
    out
}

#[test]
fn a_dock_that_is_only_being_opened_still_goes_to_the_styles() {
    let (options, dir) = options("nav");
    let app = App::start(options).unwrap();
    let port = app.port();
    let nav = |events: Vec<(String, Value)>| -> Vec<Value> {
        assert!(events.first().is_none_or(|(name, _)| name != "nav"), "a page is told what is before where to go");
        events.into_iter().filter(|(name, _)| name == "nav").map(|(_, data)| data["to"].clone()).collect()
    };
    // Asked for twice by an impatient user, before the dock has a page.
    app.action("open-styles");
    app.action("open-styles");
    let mut dock = open_dock(port);
    assert_eq!(nav(events(&mut dock)), ["settings#styles"]);
    // Only once: a page that connects later opens the chat.
    let mut second = open_dock(port);
    assert!(nav(events(&mut second)).is_empty());
    // With a page there, it is told at once.
    app.action("open-styles");
    assert_eq!(nav(events(&mut dock)), ["settings#styles"]);
    app.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}
