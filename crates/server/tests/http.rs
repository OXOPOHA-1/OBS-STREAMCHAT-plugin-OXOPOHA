//! The web server from the outside: guards, pages, the event stream and the settings API.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use streamchat_core::host::{Backend, ChatSize, ChatSourceInfo, ChatSourceUpdate, Host, HostInfo, NoHost};
use streamchat_server::{App, AppOptions};
use tokio_tungstenite::tungstenite::{self, Message, WebSocket, client::IntoClientRequest};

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

/// One HTTP/1.1 request with `Connection: close`; `read_all = false` returns after the first event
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
        // The first event is long and may come in pieces: up to the empty line at its end.
        while String::from_utf8_lossy(&raw).split_once("event: init").is_none_or(|(_, event)| !event.contains("\n\n")) {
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

/// The language is one for the whole process, and a starting application sets it: held by a test
/// that looks at translated text.
static LANGUAGE: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn hold_language() -> std::sync::MutexGuard<'static, ()> {
    LANGUAGE.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn start(tag: &str) -> (App, std::path::PathBuf) {
    start_with(tag, Arc::new(NoHost), None)
}

/// `settings`: what stands in the settings file.
fn start_with(tag: &str, host: Arc<dyn Host>, settings: Option<Value>) -> (App, std::path::PathBuf) {
    let _language = hold_language();
    let dir = std::env::temp_dir().join(format!("streamchat-http-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    if let Some(settings) = settings {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config.json"), settings.to_string()).unwrap();
    }
    let app = App::start(AppOptions { data_dir: dir.clone(), host, port: Some(0) }).unwrap();
    (app, dir)
}

/// What a page is told first when it opens `/events?{query}`.
fn init_of(port: u16, query: &str) -> Value {
    let r = request(port, "GET", &format!("/events?{query}"), &[], "", false);
    assert!(r.head.contains("text/event-stream"), "{}", r.head);
    let data = r.body.split("event: init\ndata: ").nth(1).unwrap().split("\n\n").next().unwrap().to_string();
    serde_json::from_str(&data).unwrap()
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
    // What a browser says about a page of another site: it may link to our pages and do nothing else.
    let from = |site: &'static str, mode: &'static str| [("Sec-Fetch-Site", site), ("Sec-Fetch-Mode", mode)];
    for (path, site, mode, status) in [
        ("/api/app", "same-origin", "cors", 200),
        ("/api/app", "none", "navigate", 200),
        ("/dock", "cross-site", "navigate", 200),
        ("/dock", "cross-site", "no-cors", 403),
        ("/api/app", "cross-site", "navigate", 403),
        ("/api/app", "same-site", "cors", 403),
        ("/api/styles/picture?style=classic&w=40&h=40", "cross-site", "no-cors", 403),
        ("/events", "cross-site", "cors", 403),
    ] {
        assert_eq!(request(port, "GET", path, &from(site, mode), "", true).status, status, "{path} {site} {mode}");
    }
    // Our pages ask for emote pictures under the other name of this computer, which is another site to a browser. The
    // address here is none of a picture: whoever may ask is told so.
    let ours = [format!("http://127.0.0.1:{port}/"), format!("http://localhost:{port}/dock")];
    let others = [
        "https://evil.example/".to_string(),
        format!("http://127.0.0.1:{}/", port - 1),
        format!("http://localhost:{port}.evil.example/"),
    ];
    for (page, path, status) in ours
        .iter()
        .map(|p| (p, "/pic", 400))
        .chain(ours.iter().map(|p| (p, "/api/app", 403)))
        .chain(others.iter().map(|p| (p, "/pic", 403)))
    {
        let said = [("Sec-Fetch-Site", "cross-site"), ("Sec-Fetch-Mode", "no-cors"), ("Referer", page.as_str())];
        assert_eq!(request(port, "GET", path, &said, "", true).status, status, "{path} from {page}");
    }
    assert_eq!(request(port, "GET", "/pic", &from("cross-site", "no-cors"), "", true).status, 403);
    let foreign = [("Origin", "https://evil.example")];
    assert_eq!(request(port, "GET", "/api/app", &foreign, "", true).status, 403);
    assert_eq!(get(port, "/../Cargo.toml").status, 404);
    assert_eq!(get(port, "/dev/mock-server.mjs").status, 404);
    app.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// Opens `/events` as a WebSocket, saying it comes from `origin`.
fn open_socket(port: u16, query: &str, origin: Option<&str>) -> Result<WebSocket<TcpStream>, u16> {
    let mut req = format!("ws://127.0.0.1:{port}/events?{query}").into_client_request().unwrap();
    if let Some(o) = origin {
        req.headers_mut().insert("Origin", o.parse().unwrap());
    }
    let tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    match tungstenite::client(req, tcp) {
        Ok((ws, _)) => Ok(ws),
        Err(tungstenite::HandshakeError::Failure(tungstenite::Error::Http(res))) => Err(res.status().as_u16()),
        Err(e) => panic!("{e}"),
    }
}

/// The data of the next event called `name`.
fn await_event(ws: &mut WebSocket<TcpStream>, name: &str) -> Value {
    loop {
        if let Message::Text(text) = ws.read().unwrap() {
            let mut frame: Value = serde_json::from_str(text.as_str()).unwrap();
            if frame["e"] == name {
                return frame["d"].take();
            }
        }
    }
}

#[test]
fn pages_get_their_events_over_a_websocket() {
    let (app, dir) = start("socket");
    let port = app.port();
    let own = format!("http://127.0.0.1:{port}");
    let mut dock = open_socket(port, "kind=dock&pid=a", Some(&own)).unwrap();
    let init = await_event(&mut dock, "init");
    assert_eq!(init["app"]["host"]["kind"], "standalone");
    // Something that is not a browser sends no Origin; many can be connected at once.
    let mut more: Vec<_> = (0..12).map(|_| open_socket(port, "kind=overlay&history=0", None).unwrap()).collect();
    for ws in &mut more {
        await_event(ws, "init");
    }
    assert_eq!(get(port, "/api/app").json()["counts"]["overlay"], 12);
    post(port, "/api/prefs", json!({ "dock": { "size": 17 } }));
    assert_eq!(await_event(&mut dock, "dock")["dock"]["size"], 17);

    // A page that leaves is no longer counted.
    drop(more);
    while await_event(&mut dock, "clients")["overlay"] != 0 {}

    // The browser lets any website open a WebSocket: the server has to say no.
    for foreign in ["https://evil.example", "http://127.0.0.1:1", "null"] {
        assert_eq!(open_socket(port, "kind=dock", Some(foreign)).err(), Some(403), "{foreign}");
    }
    app.shutdown();
    // Stopping the server ends the connection.
    while dock.read().is_ok() {}
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn no_other_site_can_frame_a_page() {
    let (app, dir) = start("frames");
    let port = app.port();
    let etag = {
        let head = get(port, "/dock").head;
        let line = head.lines().find(|l| l.to_ascii_lowercase().starts_with("etag:")).unwrap().to_string();
        line.split_once(':').unwrap().1.trim().to_string()
    };
    let replies = [
        (200, get(port, "/dock")),
        (304, request(port, "GET", "/dock", &[("If-None-Match", &etag)], "", true)),
        (200, get(port, "/api/app")),
        (404, get(port, "/nothing")),
        (403, request(port, "GET", "/settings", &[("Host", "evil.example")], "", true)),
        (405, request(port, "DELETE", "/dock", &[], "", true)),
        (200, request(port, "GET", "/events", &[], "", false)),
    ];
    for (status, r) in replies {
        let head = r.head.to_ascii_lowercase();
        assert_eq!(r.status, status, "{head}");
        assert!(head.contains("content-security-policy: frame-ancestors 'self'"), "{head}");
        assert!(head.contains("x-frame-options: sameorigin"), "{head}");
    }
    app.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn styles_prefs_and_the_event_stream() {
    let (app, dir) = start("styles");
    let port = app.port();

    // A chat source registered by the host follows its style; a page can also ask for one by name.
    app.set_view("source-1", json!({ "style": "bubbles" }));
    let init_of = |query: &str| init_of(port, query);
    let design_of = |id: &str| get(port, &format!("/api/styles/design?id={id}")).json()["design"].clone();
    assert_eq!(init_of("kind=overlay&pid=a&view=source-1")["settings"]["design"], design_of("bubbles"));
    assert_eq!(init_of("kind=overlay&pid=b&style=terminal")["settings"]["design"], design_of("terminal"));
    let dock = init_of("kind=dock&pid=c");
    assert_eq!(dock["settings"]["design"], design_of("plates"));
    assert_eq!(dock["app"]["host"]["kind"], "standalone");
    assert_eq!(dock["app"]["firstRun"], true);
    assert_eq!(dock["app"]["sources"], 1);
    assert_eq!(dock["styles"]["defaultStyle"], "plates");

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
    // The chat settings: only what is sent changes, invalid values keep the current ones. How many
    // messages there are is a matter of the style.
    let prefs = post(port, "/api/prefs", json!({ "chat": { "max": 9, "via": "nope", "nocmd": false } })).json();
    assert_eq!((&prefs["chat"]["via"], &prefs["chat"]["nocmd"]), (&json!("mark"), &json!(false)));
    assert_eq!(prefs["chat"].get("max"), None);
    let o = init_of("kind=overlay&pid=e2&view=source-1");
    assert_eq!((&o["settings"]["nocmd"], o["settings"].get("max")), (&json!(false), None));
    let o = init_of("kind=overlay&pid=e&view=source-1");
    assert_eq!((o["settings"]["bots"].as_str(), o["settings"]["featuredSec"].as_i64()), (Some("a,b"), Some(600)));

    // The first-run flag and the language.
    let language = hold_language();
    assert_eq!(post(port, "/api/app", json!({ "firstRunDone": true, "lang": "ru" })).json()["lang"], "ru");
    assert_eq!(get(port, "/api/app").json()["firstRun"], false);
    let ready = get(port, "/api/styles").json()["presets"].clone();
    let classic = ready.as_array().unwrap().iter().find(|p| p["id"] == "classic").unwrap();
    assert!(classic["name"].as_str().unwrap().contains("Класс"));
    drop(language);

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
    // A proxy is checked before anything is stored; the form sellers print is understood.
    let bad = post(port, "/api/config", json!({ "proxy": "not a proxy", "kick": ["y"] })).json();
    assert!(bad["ok"] == false && !bad["error"].as_str().unwrap().is_empty(), "{bad}");
    let cfg = post(port, "/api/config", json!({ "proxy": "10.0.0.2:80:me:secret" })).json();
    assert_eq!((&cfg["config"]["proxy"], &cfg["config"]["kick"]), (&json!("me:***@10.0.0.2:80"), &json!(["x"])));
    app.shutdown();
    let text = std::fs::read_to_string(dir.join("config.json")).unwrap();
    assert!(text.contains("secret") && text.contains("\"two\""));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn what_pages_do_with_styles() {
    let (app, dir) = start("style-api");
    let port = app.port();
    let change = |body: Value| post(port, "/api/styles", body).json();
    let mut other = open_socket(port, "kind=dock&pid=other", None).unwrap();
    await_event(&mut other, "init");

    // A ready style with a change becomes one of the user. Every page hears of it.
    let design = json!({ "flow": { "gap": 13 }, "colors": { "accent": "#ff8800" } });
    let saved = change(json!({ "id": "plates/cherry", "design": design, "origin": "me" }));
    let id = saved["id"].as_str().unwrap().to_string();
    assert!(saved["ok"] == true && id.starts_with("u_"), "{saved}");
    assert_eq!((&saved["styles"][0]["design"], &saved["styles"][0]["from"]), (&design, &json!("plates/cherry")));
    let heard = await_event(&mut other, "styles");
    assert_eq!((&heard["origin"], &heard["styles"]), (&json!("me"), &saved["styles"]));
    let list = get(port, "/api/styles").json();
    for key in ["styles", "presets", "groups", "defaultStyle"] {
        assert_eq!(list[key], saved[key], "{key}");
    }

    let used = change(json!({ "use": id }));
    assert_eq!((&used["id"], &used["defaultStyle"]), (&json!(id), &json!(id)));
    assert_eq!(init_of(port, "kind=overlay")["settings"]["design"], design);
    let copied = change(json!({ "copy": id }));
    let copy = copied["id"].as_str().unwrap();
    let renamed = change(json!({ "rename": { "id": copy, "name": "Вечер" } }));
    assert_eq!((&renamed["styles"][1]["id"], &renamed["styles"][1]["name"]), (&json!(copy), &json!("Вечер")));
    let left = change(json!({ "delete": copy }));
    assert_eq!((left["ok"].as_bool(), left["styles"].as_array().unwrap().len()), (Some(true), 1));
    for wrong in [
        json!({}),
        json!({ "design": 5 }),
        json!({ "use": "nothing" }),
        json!({ "copy": "u_1" }),
        json!({ "delete": "neon" }),
        json!({ "rename": { "id": "neon", "name": "x" } }),
        json!({ "import": { "twitch": ["x"] } }),
    ] {
        let r = change(wrong.clone());
        assert!(r["ok"] == false && r["error"].as_str().is_some_and(|e| !e.is_empty()), "{wrong}: {r}");
    }

    // One with CSS of its own.
    let page = change(json!({ "look": { "size": 30, "css": ".msg { outline: 1px solid red }" }, "name": "CSS" }));
    let page = page["id"].as_str().unwrap();
    let shown = get(port, &format!("/api/styles/design?id={page}")).json();
    assert_eq!((&shown["page"], &shown["look"]["size"], &shown["name"]), (&json!(true), &json!(30), &json!("CSS")));
    let theme = get(port, "/api/styles/design?id=plates/cherry").json();
    assert_eq!(
        (&theme["id"], &theme["from"], theme.get("look")),
        (&json!("plates/cherry"), &json!("plates/cherry"), None)
    );
    assert_eq!(get(port, "/api/styles/design?id=nothing").json()["ok"], false);

    // For those who write one by hand.
    assert!(get(port, "/api/styles/schema").json()["card"].is_object());
    let guide = get(port, "/api/styles/guide");
    assert!(guide.head.to_lowercase().contains("content-type: text/plain; charset=utf-8"), "{}", guide.head);
    assert!(guide.status == 200 && guide.body.contains("\n## Box\n"));
    let fonts = get(port, "/api/fonts").json();
    let names = |key: &str| -> Vec<String> { serde_json::from_value(fonts[key].clone()).unwrap() };
    let (all, own) = (names("fonts"), names("own"));
    assert!(!cfg!(windows) || all.iter().any(|f| f == "Segoe UI"), "{all:?}");
    assert!(own.len() == 12 && own.iter().all(|f| all.contains(f)), "{own:?}");
    assert!(own.iter().any(|f| f == "Monocraft") && own.iter().any(|f| f == "TikTok Sans"), "{own:?}");
    let looked =
        post(port, "/api/styles/check", json!({ "design": { "flow": { "gap": 5000, "gpa": 1 }, "x": 1 } })).json();
    assert_eq!((&looked["unknown"], looked["problems"].as_array().unwrap().len()), (&json!(["flow.gpa", "x"]), 3));
    assert!(looked["design"]["flow"]["gap"].as_i64().unwrap() < 5000, "{looked}");
    let texts: Vec<&str> = looked["problems"].as_array().unwrap().iter().map(|p| p["text"].as_str().unwrap()).collect();
    assert!(texts.iter().all(|t| !t.starts_with("Style.") && !t.contains('{')), "{texts:?}");

    // All of it is there after a restart.
    app.shutdown();
    let again = {
        let _language = hold_language();
        App::start(AppOptions { data_dir: dir.clone(), host: Arc::new(NoHost), port: Some(0) }).unwrap()
    };
    let list = get(again.port(), "/api/styles").json();
    assert_eq!((&list["defaultStyle"], list["styles"].as_array().unwrap().len()), (&json!(id), 2));
    assert_eq!(init_of(again.port(), "kind=overlay")["settings"]["design"], design);
    again.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

/// A host with two chat sources, which keeps their styles as scenes do.
struct Scenes(std::sync::Mutex<Vec<ChatSourceInfo>>);

impl Host for Scenes {
    fn info(&self) -> HostInfo {
        NoHost.info()
    }
    fn add_chat_source(&self, _: ChatSize) -> Result<(), String> {
        Err(String::new())
    }
    fn chat_source_count(&self) -> u32 {
        2
    }
    fn chat_sources(&self) -> Result<Vec<ChatSourceInfo>, String> {
        Ok(self.0.lock().unwrap().clone())
    }
    fn update_chat_source(&self, id: &str, update: ChatSourceUpdate) -> Result<(), String> {
        let mut list = self.0.lock().unwrap();
        list.iter_mut().find(|s| s.id == id).ok_or("gone")?.style = update.style.unwrap_or_default();
        Ok(())
    }
    fn show_dock(&self) -> bool {
        false
    }
    fn open_external(&self, _: &str) -> bool {
        false
    }
    fn streaming(&self) -> bool {
        false
    }
}

#[test]
fn styles_in_scenes_are_shown_as_pages_write_them() {
    let source = |id: &str, style: &str| ChatSourceInfo { id: id.into(), style: style.into(), ..Default::default() };
    let host = Arc::new(Scenes(std::sync::Mutex::new(vec![source("a", "neon"), source("b", "gone")])));
    // Settings of an older version, with the icons switched off for all chats.
    let settings = json!({ "defaultStyle": "cards", "chat": { "icons": false }, "styles": [] });
    let (app, dir) = start_with("scenes", host.clone(), Some(settings));
    let port = app.port();
    app.set_view("a", json!({ "style": "neon" }));
    app.set_view("b", json!({ "style": "gone" }));
    let styles = |reply: Value| -> Vec<String> {
        let list = reply["sources"].as_array().unwrap_or_else(|| panic!("{reply}")).clone();
        list.iter().map(|s| s["style"].as_str().unwrap().to_string()).collect()
    };
    let in_scenes = || host.0.lock().unwrap().iter().map(|s| s.style.clone()).collect::<Vec<_>>();
    let ask = |body: Value| post(port, "/api/chat-sources", body).json();

    let list = get(port, "/api/chat-sources").json();
    assert_eq!(list["defaultStyle"], "u_first_cards");
    // One that is gone follows the style in use, and is shown like that.
    assert_eq!(styles(list), ["u_first_neon", ""]);
    // What OBS offers in the properties of a source: there the same one is still called "neon".
    let offered: Vec<String> = app.styles().into_iter().map(|(id, _)| id).collect();
    assert!(["neon", "neon/", "cards", "plates"].iter().all(|id| offered.iter().any(|o| o == id)), "{offered:?}");

    assert_eq!(styles(ask(json!({ "id": "a", "style": "neon" }))), ["neon", ""]);
    assert_eq!(in_scenes(), ["neon/", "gone"]);
    assert_eq!(styles(ask(json!({ "id": "a", "style": "u_first_neon" }))), ["u_first_neon", ""]);
    assert_eq!(in_scenes(), ["neon", "gone"]);
    assert_eq!(styles(ask(json!({ "id": "b", "style": "plates/cherry" }))), ["u_first_neon", "plates/cherry"]);
    assert_eq!(ask(json!({ "id": "b", "style": "nothing" }))["ok"], false);

    // All of them follow: the style in use, or another one from now on.
    let all = ask(json!({ "all": true, "style": "" }));
    assert_eq!((all["defaultStyle"].as_str(), in_scenes()), (Some("u_first_cards"), vec![String::new(); 2]));
    let all = ask(json!({ "all": true, "style": "frost/light" }));
    assert_eq!((&all["defaultStyle"], styles(all.clone())), (&json!("frost/light"), vec![String::new(); 2]));

    // A style is deleted while a source has it: the pages hear that the source follows the one in use.
    let own = post(port, "/api/styles", json!({ "copy": "plates" })).json()["id"].clone();
    assert_eq!(styles(ask(json!({ "id": "b", "style": own }))), [String::new(), own.as_str().unwrap().to_string()]);
    assert_eq!(post(port, "/api/styles", json!({ "delete": own })).json()["ok"], true);
    let end = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let init = init_of(port, "kind=dock");
        if init["chatSources"].as_array().unwrap().iter().all(|s| s["style"] == "") {
            break;
        }
        assert!(std::time::Instant::now() < end, "still {}", init["chatSources"]);
        std::thread::sleep(Duration::from_millis(50));
    }
    app.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_own_chat_hears_what_the_chat_on_stream_looks_like() {
    let source = |id: &str, style: &str| ChatSourceInfo { id: id.into(), style: style.into(), ..Default::default() };
    let host = Arc::new(Scenes(std::sync::Mutex::new(vec![source("a", "neon"), source("b", "plates/cherry")])));
    let (app, dir) = start_with("on-stream", host.clone(), None);
    let port = app.port();
    let of = |chat: &str| {
        get(port, "/api/chat-sources"); // the engine looks at OBS again
        get(port, &format!("/api/styles/on-stream?chat={chat}")).json()
    };
    let told = |reply: &Value| [reply["chat"].clone(), reply["style"].clone()].map(|v| v.as_str().unwrap().to_string());

    assert_eq!(told(&of("a")), ["a", "neon"]);
    let second = of("b");
    assert_eq!(told(&second), ["b", "plates/cherry"]);
    // Every setting is there, also in its rules: the page has no defaults of its own.
    assert!(second["design"]["card"]["text"]["face"]["size"].is_number(), "{second}");
    for rule in second["design"]["special"].as_array().unwrap() {
        assert!(rule["when"]["roles"].is_array() && rule["on"].is_boolean(), "{rule}");
    }
    // One that is gone, or none at all: the first chat.
    assert_eq!(told(&of("gone")), ["a", "neon"]);
    assert_eq!(told(&get(port, "/api/styles/on-stream").json()), ["a", "neon"]);

    // A style with CSS of its own is a page, not a design.
    let page = post(port, "/api/styles", json!({ "name": "Page", "look": { "css": ".msg { color: red }" } })).json();
    let id = page["id"].as_str().unwrap_or_else(|| panic!("{page}"));
    host.0.lock().unwrap()[0].style = id.into();
    let own = of("a");
    assert_eq!((&own["page"], own.get("design")), (&json!(true), None), "{own}");

    // No chat in OBS yet: the style that the next one gets.
    host.0.lock().unwrap().clear();
    let none = of("a");
    assert!(none["chat"] == "" && none["design"].is_object(), "{none}");
    app.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn pages_know_their_colours_before_they_draw() {
    let (app, dir) = start("first-paint");
    let port = app.port();
    let page = |path: &str| get(port, path).body;
    assert!(page("/dock").contains("name=\"theme\"") && page("/settings").contains("name=\"theme\""));
    assert!(!page("/overlay").contains("name=\"theme\""));
    let prefs =
        post(port, "/api/prefs", json!({ "dock": { "theme": "blue", "bg": "#102030", "fontSize": 15 } })).json();
    assert_eq!(prefs["prefs"]["dock"]["bg"], "#102030", "{prefs}");
    for path in ["/dock", "/settings"] {
        let html = page(path);
        assert!(html.contains("#102030") && html.contains("blue") && !html.contains("fontSize"), "{path}: {html}");
    }
    // Taken back.
    post(port, "/api/prefs", json!({ "dock": { "theme": null, "bg": null } }));
    assert!(!page("/dock").contains("#102030"));
    app.shutdown();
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
    // A moderator of somebody else's channel is not the streamer's moderator.
    let mut guest = say("tw:8", "GuestMod", Some("moderator"), "hello");
    guest.source = "twitch:guest".into();
    hub.push(guest);
    // Never commands, events, tests, or people hidden from the stream (a bot that moderates).
    hub.push(say("tw:4", "Mod2", Some("moderator"), "!discord"));
    let mut ev = say("tw:5", "Mod3", Some("moderator"), "thanks");
    ev.event = Some(EventInfo { kind: "bits".into(), label: "100 bits".into(), ..Default::default() });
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

#[test]
fn channels_that_were_not_saved_are_taken_back() {
    let (app, dir) = start("rollback");
    let port = app.port();
    assert_eq!(post(port, "/api/config", json!({ "twitch": ["old"] })).json()["ok"], true);
    // The answer may come before the disk is done: wait for it, then take the file away. It cannot
    // be written now: a folder is in its place.
    assert!(app.shared().config.save_now());
    let file = dir.join("config.json");
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir_all(file.join("held")).unwrap();
    // On a slow disk the answer comes before the failure; the next attempt fails at once then.
    let twitch = || app.shared().config.get().twitch;
    let refused = (0..200).any(|i| {
        let before = twitch();
        let r = post(port, "/api/config", json!({ "twitch": [format!("new{i}")] })).json();
        let failed = r["ok"] == false;
        if failed {
            assert!(!r["error"].as_str().unwrap().is_empty());
            assert_eq!(twitch(), before, "the page was told that nothing changed");
        }
        failed
    });
    assert!(refused, "a failed save was never reported");
    std::fs::remove_dir_all(&file).unwrap();
    app.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn hiding_for_good_says_when_the_list_is_full() {
    use streamchat_server::config::HIDDEN_MAX;
    let (app, dir) = start("hidden");
    let port = app.port();
    let names: Vec<String> = (0..200).map(|i| format!("viewer_{i:04}")).collect();
    let prefs = post(port, "/api/prefs", json!({ "hiddenUsers": names.join(",") })).json();
    assert_eq!(prefs["hiddenUsers"].as_str().unwrap(), names.join(","), "two hundred names are no problem");
    let hide = |name: &str, undo: bool| {
        let body = json!({ "platform": "twitch", "name": name, "scope": "forever", "undo": undo });
        post(port, "/api/hide", body).json()
    };
    assert!(hide("Spammer", false).get("warn").is_none());
    assert!(app.shared().config.get().hidden_users.ends_with(",spammer"));

    app.shared().config.update(|c| c.hidden_users = format!("spammer,{}", "x".repeat(HIDDEN_MAX - 8)));
    let r = hide("another", false);
    assert_eq!(r["ok"], true);
    assert!(!r["warn"].as_str().unwrap().is_empty(), "{r}");
    // Somebody already on the list, and taking a name off it, need no room.
    assert!(hide("spammer", false).get("warn").is_none());
    assert!(hide("spammer", true).get("warn").is_none());
    assert!(!app.shared().config.get().hidden_users.contains("spammer"));
    app.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}
