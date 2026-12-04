//! The web server from the outside: guards, pages, the event stream and the settings API.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use streamchat_core::host::{Backend, NoHost};
use streamchat_server::{App, AppOptions};

struct Reply {
    status: u16,
    head: String,
    body: String,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_else(|e| panic!("not JSON ({e}): {}", self.body))
    }
}

/// One HTTP/1.1 request with `Connection: close`; `read_all = false` returns after the first chunk
/// (for the endless event stream).
fn request(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &str, read_all: bool) -> Reply {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    // Generous: the whole workspace is tested in parallel, and a busy machine answers late.
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let mut req = format!("{method} {path} HTTP/1.1\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
    if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("host")) {
        req.push_str(&format!("Host: 127.0.0.1:{port}\r\n"));
    }
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(body);
    s.write_all(req.as_bytes()).unwrap();
    let mut raw = Vec::new();
    if read_all {
        let _ = s.read_to_end(&mut raw);
    } else {
        let mut buf = [0u8; 65536];
        while !String::from_utf8_lossy(&raw).contains("event: init") {
            match s.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => raw.extend_from_slice(&buf[..n]),
            }
        }
    }
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = head.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    // Bodies are small here; undo chunked encoding when present.
    let body = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        let mut out = String::new();
        let mut rest = body;
        while let Some((size, tail)) = rest.split_once("\r\n") {
            let n = usize::from_str_radix(size.trim(), 16).unwrap_or(0);
            if n == 0 || tail.len() < n {
                out.push_str(tail.get(..n.min(tail.len())).unwrap_or(""));
                break;
            }
            out.push_str(&tail[..n]);
            rest = tail[n..].trim_start_matches("\r\n");
        }
        out
    } else {
        body.to_string()
    };
    Reply { status, head: head.to_string(), body }
}

fn get(port: u16, path: &str) -> Reply {
    request(port, "GET", path, &[], "", true)
}

fn post(port: u16, path: &str, body: Value) -> Reply {
    request(port, "POST", path, &[("Content-Type", "application/json")], &body.to_string(), true)
}

fn start(tag: &str) -> (App, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("streamchat-http-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let app = App::start(AppOptions { data_dir: dir.clone(), host: Arc::new(NoHost), port: Some(0) }).unwrap();
    (app, dir)
}

#[test]
fn guards_reject_foreign_requests() {
    let (app, dir) = start("guards");
    let port = app.port();
    assert_eq!(get(port, "/api/app").status, 200);
    // Another site's name pointed at this machine (DNS rebinding).
    assert_eq!(request(port, "GET", "/api/app", &[("Host", "evil.example")], "", true).status, 403);
    assert_eq!(request(port, "GET", "/api/app", &[("Host", "127.0.0.1:1")], "", true).status, 403);
    // A cross-site form post: wrong content type, or a foreign Origin.
    assert_eq!(request(port, "POST", "/api/clear", &[("Content-Type", "text/plain")], "{}", true).status, 403);
    let foreign = [("Content-Type", "application/json"), ("Origin", "https://evil.example")];
    assert_eq!(request(port, "POST", "/api/clear", &foreign, "{}", true).status, 403);
    let origin = format!("http://localhost:{port}");
    let own = [("Content-Type", "application/json"), ("Origin", origin.as_str())];
    assert_eq!(request(port, "POST", "/api/clear", &own, "{}", true).json()["ok"], true);
    assert_eq!(request(port, "DELETE", "/api/app", &[], "", true).status, 405);
    assert_eq!(get(port, "/../Cargo.toml").status, 404);
    assert_eq!(get(port, "/dev/mock-server.mjs").status, 404);
    app.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn styles_prefs_and_the_event_stream() {
    let (app, dir) = start("styles");
    let port = app.port();

    let styles = get(port, "/api/styles").json();
    assert_eq!(styles["defaultStyle"], "classic");
    assert!(styles["styles"].as_array().unwrap().len() >= 10);
    assert!(styles["schema"].as_array().unwrap().iter().any(|f| f["key"] == "theme"));

    // A chat source registered by the host follows its style; a page can also ask for a style by id.
    app.set_view("source-1", json!({ "style": "bubbles" }));
    let init_of = |query: &str| -> Value {
        let r = request(port, "GET", &format!("/events?{query}"), &[], "", false);
        assert!(r.head.contains("text/event-stream"), "{}", r.head);
        let data = r.body.split("event: init\ndata: ").nth(1).unwrap().split("\n\n").next().unwrap().to_string();
        serde_json::from_str(&data).unwrap()
    };
    assert_eq!(init_of("kind=overlay&pid=a&view=source-1")["settings"]["theme"], "bubbles");
    assert_eq!(init_of("kind=overlay&pid=b&style=terminal")["settings"]["font"], "Consolas");
    let dock = init_of("kind=dock&pid=c");
    assert_eq!(dock["settings"]["theme"], "columns");
    assert_eq!(dock["app"]["host"]["kind"], "standalone");
    assert_eq!(dock["app"]["firstRun"], true);
    assert_eq!(dock["app"]["sources"], 1);
    assert!(dock["styles"]["styles"].is_array());

    // Saving a style and making it the default changes what the plain overlay gets.
    let saved =
        post(port, "/api/styles", json!({ "save": { "id": "neon", "name": "Mine", "look": { "size": 31 } } })).json();
    let id = saved["style"]["id"].as_str().unwrap().to_string();
    assert!(id.starts_with("u_"), "{saved}");
    assert_eq!(post(port, "/api/styles", json!({ "defaultStyle": id })).json()["ok"], true);
    assert_eq!(init_of("kind=overlay&pid=d")["settings"]["size"], 31);
    assert_eq!(post(port, "/api/styles", json!({ "remove": "classic" })).json()["ok"], false);

    // Global preferences reach every look; dock preferences are filtered.
    let prefs = post(
        port,
        "/api/prefs",
        json!({ "featuredSec": 5000, "hiddenUsers": "a,b", "dock": { "size": 16, "bad key": 1 } }),
    )
    .json();
    assert_eq!(prefs["featuredSec"], 600);
    assert_eq!(prefs["dock"], json!({ "size": 16 }));
    // The settings page reads the answer as `prefs`.
    assert_eq!(prefs["prefs"]["featuredSec"], 600);
    // The chat settings: only what is sent changes, invalid values keep the current ones.
    let prefs = post(port, "/api/prefs", json!({ "chat": { "max": 9, "via": "nope", "avatars": true } })).json();
    assert_eq!((prefs["chat"]["max"].as_i64(), prefs["chat"]["via"].as_str()), (Some(9), Some("mark")));
    assert_eq!(prefs["chat"]["avatars"], true);
    let o = init_of("kind=overlay&pid=e2&view=source-1");
    assert_eq!((o["settings"]["max"].as_i64(), o["settings"]["avatars"].as_bool()), (Some(9), Some(true)));
    let o = init_of("kind=overlay&pid=e&view=source-1");
    assert_eq!((o["settings"]["bots"].as_str(), o["settings"]["featuredSec"].as_i64()), (Some("a,b"), Some(600)));

    // The first-run flag and the language.
    assert_eq!(post(port, "/api/app", json!({ "firstRunDone": true, "lang": "ru" })).json()["lang"], "ru");
    assert_eq!(get(port, "/api/app").json()["firstRun"], false);
    assert!(get(port, "/api/styles").json()["styles"][0]["name"].as_str().unwrap().contains("Класс"));

    // Channels are saved at once and survive a restart; proxy credentials are never sent back.
    let cfg = post(
        port,
        "/api/config",
        json!({ "twitch": "one, two", "kick": ["x"], "proxy": "http://me:secret@10.0.0.1:1" }),
    )
    .json();
    assert_eq!(cfg["config"]["twitch"], json!(["one", "two"]));
    assert_eq!(cfg["config"]["proxy"], "http://me:***@10.0.0.1:1");
    // Saving one setting never touches the channels.
    let cfg = post(port, "/api/config", json!({ "seventvYoutube": false })).json();
    assert_eq!(cfg["config"]["twitch"], json!(["one", "two"]));
    assert_eq!(cfg["config"]["kick"], json!(["x"]));
    assert_eq!(cfg["config"]["seventvYoutube"], false);
    app.shutdown();
    let text = std::fs::read_to_string(dir.join("config.json")).unwrap();
    assert!(text.contains("secret") && text.contains("\"two\""));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn messages_go_on_screen_by_themselves_as_the_dock_settings_say() {
    use streamchat_core::model::{Badge, EventInfo, Message, Part, Platform, User};
    let (app, dir) = start("autofeature");
    let port = app.port();
    let hub = app.shared().hub.clone();
    let say = |id: &str, name: &str, badge: Option<&str>, text: &str| {
        let badges = badge.map(|b| vec![Badge::new(b, b)]).unwrap_or_default();
        let user =
            User { id: Some(format!("id-{name}")), name: name.into(), color: "#fff".into(), badges, avatar: None };
        Message::new(id, Platform::Twitch, "chan", user, vec![Part::text(text)])
    };

    // Off by default: nothing is shown.
    hub.push(say("tw:0", "Mod0", Some("moderator"), "hi"));
    assert!(hub.feature_state().current.is_none());

    // The dock settings: moderators and two named people (validated, kept as written).
    let prefs = post(
        port,
        "/api/prefs",
        json!({ "dock": { "autoFeature": { "mods": true, "vips": false, "users": " Ann, @bob ", "junk": [1] } } }),
    )
    .json();
    assert_eq!(prefs["dock"]["autoFeature"], json!({ "mods": true, "vips": false, "users": "Ann, @bob" }));

    hub.push(say("tw:1", "Mod1", Some("moderator"), "first"));
    hub.push(say("tw:2", "Vip", Some("vip"), "not chosen"));
    hub.push(say("tw:3", "BOB", None, "named"));
    // Never commands, events, tests, or people hidden from the stream (a bot that moderates).
    hub.push(say("tw:4", "Mod2", Some("moderator"), "!discord"));
    let mut ev = say("tw:5", "Mod3", Some("moderator"), "thanks");
    ev.event = Some(EventInfo { kind: "bits".into(), label: "100 bits".into(), color: None });
    hub.push(ev);
    let mut test = say("test:1:0", "Ann", None, "sample");
    test.test = true;
    hub.push(test);
    hub.push(say("tw:6", "Nightbot", Some("moderator"), "follow the rules"));
    let st = hub.feature_state();
    assert_eq!(st.current.map(|m| m.id), Some("tw:1".to_string()));
    assert_eq!(st.queue, 1, "only bob waits");

    // Never more than the queue limit.
    for i in 0..40 {
        hub.push(say(&format!("tw:a{i}"), "ann", None, "again"));
    }
    assert_eq!(hub.feature_state().queue, streamchat_core::hub::FEATURE_QUEUE_MAX);

    // Turned off again: nothing more is added.
    post(port, "/api/feature", json!({ "clear": true }));
    post(port, "/api/prefs", json!({ "dock": { "autoFeature": { "mods": false, "vips": false, "users": "" } } }));
    hub.push(say("tw:7", "Mod4", Some("moderator"), "late"));
    assert!(hub.feature_state().current.is_none());

    // "Show on screen" with its own time: until removed (0), or for N seconds.
    let r = post(port, "/api/feature", json!({ "id": "tw:7", "sec": 0 })).json();
    assert_eq!((r["featured"]["current"]["id"].as_str(), r["featured"]["until"].as_u64()), (Some("tw:7"), Some(0)));
    let r = post(port, "/api/feature", json!({ "id": "tw:2", "sec": 7 })).json();
    let until = r["featured"]["until"].as_u64().unwrap();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
    assert!(until > now + 5000 && until <= now + 7500, "{until} vs {now}");
    app.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}
