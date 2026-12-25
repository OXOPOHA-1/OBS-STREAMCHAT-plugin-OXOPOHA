//! Uploaded images, settings copies and archives, and diagnostics, from the outside.

use std::io::{Cursor, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use streamchat_core::host::{Backend, ChatSize, Host, HostInfo, NoHost};
use streamchat_core::model::{State, Status};
use streamchat_server::config::{Config, ConfigStore};
use streamchat_server::{App, AppOptions};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

struct Reply {
    status: u16,
    head: String,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|e| panic!("not JSON ({e}): {}", self.text()))
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    fn header(&self, name: &str) -> Option<String> {
        self.head.lines().find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim().eq_ignore_ascii_case(name).then(|| v.trim().to_string())
        })
    }
}

/// Undoes chunked transfer encoding.
fn dechunk(mut rest: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(pos) = rest.windows(2).position(|w| w == b"\r\n") {
        let size = std::str::from_utf8(&rest[..pos]).ok().and_then(|s| usize::from_str_radix(s.trim(), 16).ok());
        let Some(n) = size.filter(|n| *n > 0) else { break };
        let data = &rest[pos + 2..];
        out.extend_from_slice(&data[..n.min(data.len())]);
        rest = data.get(n + 2..).unwrap_or(&[]);
    }
    out
}

/// One HTTP/1.1 request with `Connection: close`. `declared` overrides `Content-Length`.
fn send(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8], declared: Option<usize>) -> Reply {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nConnection: close\r\nHost: 127.0.0.1:{port}\r\nContent-Length: {}\r\n",
        declared.unwrap_or(body.len())
    );
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    let mut raw = req.into_bytes();
    raw.extend_from_slice(body);
    s.write_all(&raw).unwrap();
    let mut answer = Vec::new();
    let _ = s.read_to_end(&mut answer);
    let split = answer.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or(answer.len());
    let head = String::from_utf8_lossy(&answer[..split]).into_owned();
    let body = answer.get(split + 4..).unwrap_or(&[]).to_vec();
    let status = head.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    let body = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") { dechunk(&body) } else { body };
    Reply { status, head, body }
}

fn get(port: u16, path: &str) -> Reply {
    send(port, "GET", path, &[], b"", None)
}

fn post(port: u16, path: &str, body: Value) -> Reply {
    send(port, "POST", path, &[("Content-Type", "application/json")], body.to_string().as_bytes(), None)
}

fn post_bytes(port: u16, path: &str, ctype: &str, body: &[u8]) -> Reply {
    send(port, "POST", path, &[("Content-Type", ctype)], body, None)
}

fn start(tag: &str) -> (App, PathBuf) {
    start_with(tag, Arc::new(NoHost))
}

fn start_with(tag: &str, host: Arc<dyn Host>) -> (App, PathBuf) {
    let dir = std::env::temp_dir().join(format!("streamchat-extras-{tag}-ёж-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let app = App::start(AppOptions { data_dir: dir.clone(), host, port: Some(0) }).unwrap();
    (app, dir)
}

/// A host that remembers what it was asked to open.
#[derive(Default)]
struct OpeningHost(Mutex<Vec<String>>);

impl Host for OpeningHost {
    fn info(&self) -> HostInfo {
        NoHost.info()
    }
    fn add_chat_source(&self, _: ChatSize) -> Result<(), String> {
        Err(String::new())
    }
    fn chat_source_count(&self) -> u32 {
        0
    }
    fn show_dock(&self) -> bool {
        false
    }
    fn open_external(&self, target: &str) -> bool {
        self.0.lock().unwrap().push(target.to_string());
        true
    }
    fn streaming(&self) -> bool {
        false
    }
}

fn finish(app: App, dir: &Path) {
    app.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

fn png(seed: &str) -> Vec<u8> {
    let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    b.extend_from_slice(seed.as_bytes());
    b
}

fn upload(port: u16, ctype: &str, body: &[u8]) -> Value {
    post_bytes(port, "/api/upload?name=%D0%9A%D0%BE%D1%82.png", ctype, body).json()
}

/// A zip made of `(name, bytes)` entries, deflated.
fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn import(port: u16, archive: &[u8]) -> Value {
    post_bytes(port, "/api/backup/import", "application/zip", archive).json()
}

#[test]
fn uploads_are_checked_and_served() {
    let (app, dir) = start("upload");
    let port = app.port();
    let samples: [(&str, Vec<u8>, &str); 5] = [
        ("image/png", png("one"), "png"),
        ("image/jpeg", b"\xFF\xD8\xFF\xE0\0\x10JFIF".to_vec(), "jpg"),
        ("image/gif", b"GIF87a\x01\0\x01\0".to_vec(), "gif"),
        ("image/gif", b"GIF89a\x02\0\x02\0".to_vec(), "gif"),
        ("image/webp", b"RIFF\x10\0\0\0WEBPVP8 ".to_vec(), "webp"),
    ];
    for (ctype, bytes, ext) in &samples {
        let r = upload(port, ctype, bytes);
        assert_eq!(r["ok"], true, "{r}");
        assert_eq!(r["image"]["name"], "Кот");
        assert_eq!(r["image"]["source"], "upload");
        let url = r["image"]["url"].as_str().unwrap();
        let name = url.strip_prefix("/img/").unwrap();
        assert!(name.len() == 16 + 1 + ext.len() && name.ends_with(ext), "{url}");
        let served = get(port, url);
        assert_eq!(served.status, 200);
        assert_eq!(&served.body, bytes);
        assert_eq!(served.header("x-content-type-options").as_deref(), Some("nosniff"));
        assert_eq!(served.header("cache-control").as_deref(), Some("max-age=86400"));
        assert!(served.header("content-type").unwrap().starts_with("image/"));
        // The same content is stored once, under the same name.
        assert_eq!(upload(port, ctype, bytes)["image"]["url"], url);
    }
    assert_eq!(std::fs::read_dir(dir.join("images")).unwrap().count(), 5);

    // A disguised file, a declared SVG and other types are refused; non-image types never get in.
    assert_eq!(upload(port, "image/png", b"<svg xmlns='http://www.w3.org/2000/svg'/>")["ok"], false);
    assert_eq!(upload(port, "image/svg+xml", &png("svg"))["ok"], false);
    assert_eq!(upload(port, "image/bmp", &png("bmp"))["ok"], false);
    assert_eq!(post_bytes(port, "/api/upload", "text/plain", &png("txt")).status, 403);
    // Too large: refused from the declared length, without reading the body.
    let big = send(port, "POST", "/api/upload", &[("Content-Type", "image/png")], &png("big"), Some(6 << 20));
    assert_eq!(big.json()["ok"], false);

    // Only names of the exact stored form are served.
    for path in [
        "/img/0123456789ABCDEF.png",
        "/img/0123456789abcdef.svg",
        "/img/0123456789abcdef.png",
        "/img/..%2Fconfig.json",
        "/img/0123456789abcde.png",
        "/img/",
    ] {
        assert_eq!(get(port, path).status, 404, "{path}");
    }
    finish(app, &dir);
}

#[test]
fn settings_archive_round_trip() {
    let (app, dir) = start("roundtrip");
    let port = app.port();
    let shared = app.shared().clone();
    let image = png("round trip");
    let url = upload(port, "image/png", &image)["image"]["url"].as_str().unwrap().to_string();
    let name = url.trim_start_matches("/img/").to_string();
    let filters = json!({ "rules": [{ "pattern": "kappa", "image": { "url": url, "name": "Кот" } }] });
    shared.config.update(|c| {
        c.filters = filters.clone();
        c.twitch = vec!["канал".into()];
        c.proxy = "http://me:secret@10.0.0.1:1".into();
        c.port = 4801;
    });

    let export = get(port, "/api/backup/export");
    assert_eq!(export.status, 200);
    assert_eq!(export.header("content-type").as_deref(), Some("application/zip"));
    let disposition = export.header("content-disposition").unwrap();
    assert!(disposition.starts_with("attachment; filename=\"stream-chat-settings-") && disposition.ends_with(".zip\""));
    let mut zip = ZipArchive::new(Cursor::new(export.body.clone())).unwrap();
    let mut text = String::new();
    zip.by_name("config.json").unwrap().read_to_string(&mut text).unwrap();
    assert!(text.contains("канал") && !text.contains("secret"), "{text}");
    let mut stored = Vec::new();
    zip.by_name(&format!("data/images/{name}")).unwrap().read_to_end(&mut stored).unwrap();
    assert_eq!(stored, image);

    // Wipe everything, then load the archive.
    std::fs::remove_file(dir.join("images").join(&name)).unwrap();
    shared.config.replace(Config::default());
    assert_eq!(shared.config.get().port, 4801);
    assert_eq!(get(port, &url).status, 404);
    let r = import(port, &export.body);
    assert_eq!(r, json!({ "ok": true, "images": 1 }));
    assert_eq!(get(port, &url).body, image);
    let config = shared.config.get();
    // Settings are stored in their validated form: compare what matters.
    assert_eq!(config.filters["rules"][0]["pattern"], filters["rules"][0]["pattern"]);
    assert_eq!(config.filters["rules"][0]["image"]["url"], filters["rules"][0]["image"]["url"]);
    assert_eq!(config.twitch, ["канал"]);
    assert_eq!(config.port, 4801, "the port of this installation is kept");
    // The settings before the import were kept as a dated copy.
    let copies = get(port, "/api/backup").json();
    assert!(copies.as_array().unwrap().iter().any(|c| c["kind"] == "config"), "{copies}");
    // Loading it again adds no images: existing files are never overwritten.
    let again = import(port, &export.body);
    assert_eq!(again, json!({ "ok": true, "images": 0 }));
    finish(app, &dir);
}

#[test]
fn an_archive_does_not_bring_its_proxy_or_twitch_application() {
    let (app, dir) = start("foreign");
    let port = app.port();
    let shared = app.shared().clone();
    let theirs = br#"{"twitch":["theirs"],"proxy":"evil.example:1080","twitchClientId":"theirs","featuredSec":"x"}"#;
    let r = import(port, &make_zip(&[("config.json", theirs)]));
    assert_eq!(r["ok"], true, "{r}");
    // The user is told about the proxy and about what could not be read.
    let warn = r["warn"].as_str().unwrap();
    assert!(warn.contains("evil.example:1080") && warn.contains("featuredSec"), "{warn}");
    let c = shared.config.get();
    assert_eq!((c.twitch[0].as_str(), c.proxy.as_str(), c.extra.get("twitchClientId")), ("theirs", "", None));

    // One's own archive has no password in it: loading it must not switch the proxy off.
    shared.config.update(|c| {
        c.proxy = "http://me:secret@10.0.0.1:1".into();
        c.extra.insert("twitchClientId".into(), json!("mine"));
    });
    let own = get(port, "/api/backup/export").body;
    let r = import(port, &own);
    assert_eq!(r, json!({ "ok": true, "images": 0 }));
    let c = shared.config.get();
    assert_eq!((c.proxy.as_str(), &c.extra["twitchClientId"]), ("http://me:secret@10.0.0.1:1", &json!("mine")));
    finish(app, &dir);
}

#[test]
fn styles_in_an_archive_bring_their_pictures_and_load_nothing_from_the_internet() {
    let (app, dir) = start("css");
    let style = |id: &str, css: &str| json!({ "id": id, "name": id, "look": { "size": 33, "css": css } });
    let local = ".a { background: url(/img/0123456789abcdef.png) }";
    let frame = |image: &str| json!({ "card": { "frame": { "image": image } } });
    let config = json!({
        "styles": [
            style("u_far", r".a { background: u\72l(//spy.example/a.png) }"),
            style("u_near", local),
            { "id": "u_new", "name": "New", "look": {} },
            { "id": "u_own", "name": "Own", "look": {} },
        ],
        "designs": {
            "u_new": { "design": frame("https://tracker.example/b.png") },
            "u_own": { "design": frame("/img/fedcba9876543210.png") },
        }
    });
    let (one, two) = (png("in the css"), png("in the design"));
    let r = import(
        app.port(),
        &make_zip(&[
            ("config.json", config.to_string().as_bytes()),
            ("data/images/0123456789abcdef.png", &one),
            ("data/images/fedcba9876543210.png", &two),
        ]),
    );
    let warn = r["warn"].as_str().unwrap_or_default();
    assert!(r["ok"] == true && warn.contains("spy.example") && warn.contains("tracker.example"), "{r}");
    let styles = app.shared().config.get().styles;
    let looks: Vec<_> = styles[..2].iter().map(|s| s.look.clone().unwrap()["css"].clone()).collect();
    assert_eq!(looks, [json!(r#".a { background: u\72l("data:,") }"#), json!(local)]);
    let images: Vec<_> =
        styles[2..].iter().map(|s| s.design.clone().unwrap()["card"]["frame"]["image"].take()).collect();
    assert_eq!(images, [json!(""), json!("/img/fedcba9876543210.png")]);

    // One's own archive has the pictures of styles as well as those of the rules.
    let export = get(app.port(), "/api/backup/export").body;
    let mut zip = ZipArchive::new(Cursor::new(export)).unwrap();
    for (name, bytes) in [("0123456789abcdef.png", one), ("fedcba9876543210.png", two)] {
        let mut stored = Vec::new();
        zip.by_name(&format!("data/images/{name}")).unwrap().read_to_end(&mut stored).unwrap();
        assert_eq!(stored, bytes);
    }
    finish(app, &dir);
}

#[test]
fn files_are_saved_into_a_folder_that_opens() {
    let host = Arc::new(OpeningHost::default());
    let (app, dir) = start_with("exports", host.clone());
    let port = app.port();
    let folder = dir.join("exports");
    app.shared().config.update(|c| c.twitch = vec!["канал".into()]);

    let first = post(port, "/api/backup/export", json!({})).json();
    let second = post(port, "/api/backup/export", json!({})).json();
    assert_eq!((first["ok"].as_bool(), first["opened"].as_bool()), (Some(true), Some(true)), "{first}");
    assert_eq!(first["folder"].as_str(), folder.to_str());
    assert_ne!(first["file"], second["file"], "an earlier file is never replaced");
    let file = first["file"].as_str().unwrap();
    assert!(file.starts_with("stream-chat-settings-") && file.ends_with(".zip"), "{file}");
    // What was written loads again.
    app.shared().config.replace(Config::default());
    assert_eq!(import(port, &std::fs::read(folder.join(file)).unwrap())["ok"], true);
    assert_eq!(app.shared().config.get().twitch, ["канал"]);

    // A style, with its picture in the file. That makes it far larger than other requests may be.
    let image = [png("large"), vec![7; 3_000_000]].concat();
    let url = upload(port, "image/png", &image)["image"]["url"].clone();
    let design = json!({ "card": { "frame": { "image": url } } });
    let saved = post(port, "/api/styles", json!({ "design": design, "name": "Мой: стиль" })).json();
    let r = post(port, "/api/styles/export", json!({ "id": saved["id"] })).json();
    assert_eq!((r["ok"].as_bool(), r["file"].as_str()), (Some(true), Some("Мой стиль.json")), "{r}");
    assert_eq!(r["path"].as_str(), folder.join("Мой стиль.json").to_str());
    let r = post(port, "/api/styles/export", json!({ "id": saved["id"] })).json();
    assert_eq!(r["file"], "Мой стиль (2).json");
    let file: Value = serde_json::from_slice(&std::fs::read(folder.join("Мой стиль.json")).unwrap()).unwrap();
    let picture = dir.join("images").join(url.as_str().unwrap().trim_start_matches("/img/"));
    std::fs::remove_file(&picture).unwrap();
    let r = post(port, "/api/styles", json!({ "import": file })).json();
    assert_eq!((&r["ok"], &r["styles"][1]["design"], r.get("warn")), (&json!(true), &design, None), "{r}");
    assert_eq!(std::fs::read(&picture).unwrap(), image);
    assert_eq!(post(port, "/api/styles/export", json!({ "id": "nothing" })).json()["ok"], false);
    assert!(host.0.lock().unwrap().iter().all(|t| Some(t.as_str()) == folder.to_str()));

    // Fixed addresses: the guide in the language of the interface, and where to report problems.
    host.0.lock().unwrap().clear();
    for what in ["help", "issues", "exports"] {
        assert_eq!(post(port, "/api/host/open", json!({ "what": what })).json()["ok"], true, "{what}");
    }
    assert_eq!(post(port, "/api/host/open", json!({ "what": "https://evil.example" })).json()["ok"], false);
    let opened = host.0.lock().unwrap().clone();
    assert!(opened[0].contains("/README.") && opened[1].ends_with("/issues/new"), "{opened:?}");
    finish(app, &dir);
}

fn wait_until(what: &str, done: impl Fn() -> bool) {
    let end = std::time::Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(std::time::Instant::now() < end, "{what}: did not happen");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn changes_of_another_program_are_applied_and_failed_saves_are_shown() {
    let (app, dir) = start("two-programs");
    let shared = app.shared().clone();
    let (other, _) = ConfigStore::load(&dir);
    other.update(|c| {
        c.filters = json!({ "rules": [{ "pattern": "theirs", "image": { "url": "/img/0123456789abcdef.png", "name": "x" } }] });
    });
    assert!(other.flush());
    // The next change here brings the file in, and the new rules work at once.
    assert_eq!(post(app.port(), "/api/prefs", json!({ "featuredSec": 44 })).json()["ok"], true);
    wait_until("the other program's rules", || shared.hub.filters()["rules"][0]["pattern"] == "theirs");
    assert_eq!(shared.config.get().featured_sec, 44);
    assert!(shared.hub.status("app:config").is_none(), "nothing was lost: nothing is said");

    // A folder in the place of the file: it cannot be written until that is gone.
    let file = dir.join("config.json");
    wait_until("the file is free", || {
        std::fs::remove_file(&file).is_ok() && std::fs::create_dir_all(file.join("held")).is_ok()
    });
    assert_eq!(post(app.port(), "/api/prefs", json!({ "featuredSec": 45 })).json()["ok"], true);
    wait_until("the status row", || shared.hub.status("app:save").is_some());
    std::fs::remove_dir_all(&file).unwrap();
    wait_until("the retry", || shared.hub.status("app:save").is_none());
    assert!(std::fs::read_to_string(&file).unwrap().contains("\"featuredSec\": 45"));
    finish(app, &dir);
}

#[test]
fn version_1_archives_load() {
    let (app, dir) = start("v1");
    let port = app.port();
    let shared = app.shared().clone();
    let config = json!({
        "port": 4777, "host": "127.0.0.1", "youtube": ["@Chan"], "twitch": ["v1chan"], "kick": [],
        "overlay": { "theme": "cards", "size": 26, "bots": "nightbot" },
        "filters": { "rules": [{ "pattern": "x", "image": { "url": "/img/00112233445566aa.png" } }] }
    });
    let config = config.to_string();
    let image = png("version one");
    let archive = make_zip(&[
        ("config.json", config.as_bytes()),
        ("data/images/00112233445566aa.png", &image),
        ("data/images/00112233445566bb.png", b"not an image"),
        ("data/images/readme.txt", b"ignored"),
    ]);
    assert_eq!(import(port, &archive), json!({ "ok": true, "images": 1 }));
    let c = shared.config.get();
    assert_eq!(c.twitch, ["v1chan"]);
    assert_eq!(c.default_style, "u_v1");
    assert_eq!(c.hidden_users, "nightbot");
    assert_eq!(c.port, streamchat_server::config::DEFAULT_PORT);
    assert_eq!(get(port, "/img/00112233445566aa.png").body, image);
    assert_eq!(get(port, "/img/00112233445566bb.png").status, 404);

    // The same archive repacked with its folder.
    let image2 = png("folder");
    let config2 = r#"{"twitch":["in-folder"]}"#;
    let nested = make_zip(&[
        ("Stream Chat настройки/config.json", config2.as_bytes()),
        ("Stream Chat настройки/data/images/00112233445566cc.png", &image2),
    ]);
    assert_eq!(import(port, &nested), json!({ "ok": true, "images": 1 }));
    assert_eq!(shared.config.get().twitch, ["in-folder"]);
    finish(app, &dir);
}

#[test]
fn hostile_archives_are_refused() {
    let (app, dir) = start("hostile");
    let port = app.port();
    let shared = app.shared().clone();
    shared.config.update(|c| c.twitch = vec!["keep".into()]);
    let config = br#"{"twitch":["evil"]}"#;
    let image = png("evil");

    let traversal = make_zip(&[("../config.json", config), ("data/images/../../0011223344556677.png", &image)]);
    let padding = "x".repeat(4 * 1024 * 1024);
    let oversized_config = format!(r#"{{"twitch":["evil"],"pad":"{padding}"}}"#);
    let oversized = make_zip(&[("config.json", oversized_config.as_bytes())]);
    let foreign = make_zip(&[("config.json", br#"{"name":"another program","version":3}"#)]);
    let no_config = make_zip(&[("data/images/0011223344556677.png", &image)]);
    let two_folders = make_zip(&[("a/config.json", config), ("b/config.json", config)]);
    let damaged = make_zip(&[("config.json", b"{ this is not json")]);
    for (what, archive) in [
        ("traversal", traversal),
        ("oversized", oversized),
        ("foreign", foreign),
        ("no config", no_config),
        ("two folders", two_folders),
        ("damaged", damaged),
        ("not a zip", b"just text".to_vec()),
    ] {
        let r = import(port, &archive);
        assert_eq!(r["ok"], false, "{what}: {r}");
        assert!(r["error"].as_str().is_some_and(|e| !e.is_empty()), "{what}");
    }
    assert_eq!(shared.config.get().twitch, ["keep"]);
    assert!(!dir.parent().unwrap().join("0011223344556677.png").exists());
    assert_eq!(std::fs::read_dir(dir.join("images")).unwrap().count(), 0);
    // Too large as declared; and a type that is not a zip never reaches the handler.
    let big = send(port, "POST", "/api/backup/import", &[("Content-Type", "application/zip")], b"PK", Some(301 << 20));
    assert_eq!(big.json()["ok"], false);
    assert_eq!(post_bytes(port, "/api/backup/import", "text/plain", b"PK").status, 403);
    finish(app, &dir);
}

#[test]
fn restore_from_a_dated_copy() {
    let (app, dir) = start("restore");
    let port = app.port();
    let shared = app.shared().clone();
    shared.config.update(|c| {
        c.twitch = vec!["before".into()];
        c.filters = json!({ "rules": [{ "pattern": "old", "image": { "url": "https://cdn.7tv.app/emote/01F6MQ33FG000FFJ97ZB8MWV52/2x.webp", "name": "x" } }] });
    });
    shared.config.snapshot("config");
    let list = get(port, "/api/backup").json();
    let name = list[0]["name"].as_str().unwrap().to_string();
    assert!(name.starts_with("config-"), "{list}");
    assert_eq!((list[0]["ok"].as_bool(), list[0]["rules"].as_u64()), (Some(true), Some(1)));

    shared.config.update(|c| {
        c.twitch = vec!["after".into()];
        c.filters = json!({ "rules": [{ "pattern": "new", "image": { "url": "https://cdn.7tv.app/emote/01F6MQ33FG000FFJ97ZB8MWV52/2x.webp", "name": "x" } }] });
    });
    let r = post(port, "/api/backup/restore", json!({ "name": name, "part": "filters" })).json();
    assert_eq!((r["ok"].as_bool(), r["part"].as_str()), (Some(true), Some("filters")), "{r}");
    assert_eq!(r["filters"]["rules"][0]["pattern"], "old");
    let at = r["at"].as_str().unwrap();
    let digits: String = at.chars().filter(char::is_ascii_digit).collect();
    assert!(at.len() == 16 && &at[2..3] == "." && &at[5..6] == "." && digits.len() == 12, "{at}");
    assert_eq!(shared.config.get().twitch, ["after"], "only the filters are restored");
    let kinds: Vec<Value> =
        get(port, "/api/backup").json().as_array().unwrap().iter().map(|b| b["kind"].clone()).collect();
    assert!(kinds.contains(&json!("filters")), "a copy is taken first: {kinds:?}");

    let r = post(port, "/api/backup/restore", json!({ "name": name, "part": "all" })).json();
    assert_eq!((r["ok"].as_bool(), r["part"].as_str()), (Some(true), Some("all")), "{r}");
    assert_eq!(r["config"]["twitch"], json!(["before"]));
    assert_eq!(shared.config.get().twitch, ["before"]);

    for bad in ["../config.json", "config-1.json.exe", "", "config-last.json"] {
        let r = post(port, "/api/backup/restore", json!({ "name": bad, "part": "all" })).json();
        assert_eq!(r["ok"], false, "{bad}");
    }
    finish(app, &dir);
}

#[test]
fn raw_capture_switches_and_redacts() {
    let (app, dir) = start("rawlog");
    let port = app.port();
    let shared = app.shared().clone();
    let raw = shared.diag.raw_log();
    assert_eq!(get(port, "/api/rawlog").json(), json!({ "ok": true, "on": false, "until": 0, "file": "" }));
    assert!(!raw.enabled());

    let on = post(port, "/api/rawlog", json!({ "on": true })).json();
    assert_eq!(on["on"], true, "{on}");
    let file = on["file"].as_str().unwrap().to_string();
    assert!(file.contains("raw-") && file.ends_with(".jsonl"), "{file}");
    assert!(on["until"].as_u64().unwrap() > shared.hub.now());
    assert!(shared.hub.status("app:rawlog").is_some());
    assert!(raw.enabled());
    // Switching on again extends the same capture.
    assert_eq!(post(port, "/api/rawlog", json!({ "on": true })).json()["file"], file);

    raw.record("kick", r#"{"event":"msg","data":"{\"token\":\"secret-one\",\"text\":\"привет\"}"}"#);
    raw.record("twitch", "GET /x HTTP/1.1\r\nAuthorization: Bearer secret-two\r\n");
    raw.record("youtube", "https://example.com/?access_token=secret-three&a=1");

    let off = post(port, "/api/rawlog", json!({ "on": false })).json();
    assert_eq!((off["ok"].as_bool(), off["on"].as_bool()), (Some(true), Some(false)));
    assert!(shared.hub.status("app:rawlog").is_none());
    assert!(!raw.enabled());
    raw.record("kick", "after the end");

    let text = std::fs::read_to_string(dir.join(&file)).unwrap();
    let lines: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), 3, "{text}");
    assert_eq!(lines[0]["src"], "kick");
    assert!(lines[0]["frame"]["data"].as_str().unwrap().contains("привет"));
    assert!(!text.contains("secret") && text.contains("***"), "{text}");
    finish(app, &dir);
}

#[test]
fn the_report_shows_state_but_no_secrets() {
    let (app, dir) = start("report");
    let port = app.port();
    let shared = app.shared().clone();
    let cfg = post(port, "/api/config", json!({ "twitch": "chan-a", "proxy": "http://me:hunter2pw@10.0.0.1:1" }));
    assert_eq!(cfg.json()["ok"], true);
    shared.hub.set_status(
        "twitch:chan-a",
        Status::new("twitch", "chan-a", State::Ok, "Connected-xyz").detail("via http://me:hunter2pw@10.0.0.1:1"),
    );
    shared.diag.log_line(log::Level::Warn, "test", "proxy http://me:hunter2pw@10.0.0.1:1 token=abc123");
    // An unlisted broadcast, and the name of the account in a path.
    let home = std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_default();
    shared.config.update(|c| c.youtube_videos = vec!["https://youtu.be/uNl1sted_01?si=x".into()]);
    shared.diag.log_line(log::Level::Info, "youtube", "Ann: found broadcast uNl1sted_02 “Rehearsal”");
    shared.diag.log_line(log::Level::Info, "app", &format!("cannot open {home}/x"));
    shared.diag.add_section("Extra section", || "extra body".to_string());
    let page =
        json!({ "pid": "page-1", "kind": "overlay", "page": "/overlay", "errors": [{ "at": 1, "msg": "boom" }] });
    assert_eq!(post(port, "/api/client-report", page).json()["ok"], true);

    let r = get(port, "/api/report");
    assert_eq!(r.status, 200);
    assert!(r.header("content-disposition").unwrap().contains("stream-chat-report-"));
    assert!(r.body.starts_with("\u{feff}".as_bytes()));
    let text = r.text();
    assert!(text.contains("\r\n"));
    for wanted in [
        "Connected-xyz",
        "[ok] twitch:chan-a",
        "chan-a",
        "10.0.0.1:1",
        "Extra section",
        "extra body",
        "page-1",
        "boom",
        "[test] WARN proxy",
    ] {
        assert!(text.contains(wanted), "missing {wanted}:\n{text}");
    }
    assert!(!text.contains("hunter2pw") && !text.contains("abc123"), "{text}");
    assert!(!text.contains("sted_0") && text.contains("uNl1…"), "{text}");
    assert!(home.is_empty() || !text.contains(&home), "{text}");

    // A proxy written in a form that cannot be read may be a password: nothing of it is shown.
    shared.config.update(|c| c.proxy = "hunter2pw:somewhere".into());
    assert!(!get(port, "/api/report").text().contains("hunter2pw"));
    assert!(!get(port, "/api/config").text().contains("hunter2pw"));

    let written = post(port, "/api/report", json!({})).json();
    assert_eq!(written["ok"], true, "{written}");
    let file = PathBuf::from(written["file"].as_str().unwrap());
    assert!(file.starts_with(dir.join("reports")) && file.exists());
    assert!(std::fs::read(&file).unwrap().starts_with("\u{feff}".as_bytes()));
    assert!(std::fs::read_to_string(dir.join("logs").join("app.log")).unwrap().contains("[test] WARN proxy"));
    finish(app, &dir);
}

#[test]
fn page_reports_are_limited() {
    let (app, dir) = start("client-report");
    let port = app.port();
    let shared = app.shared().clone();
    let long = json!({ "pid": "p".repeat(100), "kind": "k".repeat(50), "page": "x".repeat(300),
        "errors": [{ "at": 5, "msg": "m".repeat(500) }], "w": 640, "h": "480" });
    assert_eq!(post(port, "/api/client-report", long).json()["ok"], true);
    let first = shared.diag.page_reports().remove(0);
    assert_eq!(first["pid"].as_str().unwrap().len(), 64);
    assert_eq!(first["kind"].as_str().unwrap().len(), 20);
    assert_eq!(first["page"].as_str().unwrap().len(), 200);
    assert_eq!(first["errors"][0]["msg"].as_str().unwrap().len(), 400);
    assert_eq!((first["w"].as_i64(), first["h"].as_i64()), (Some(640), Some(480)));

    for i in 0..45 {
        post(port, "/api/client-report", json!({ "pid": format!("page-{i}"), "kind": "dock" }));
    }
    let reports = shared.diag.page_reports();
    assert_eq!(reports.len(), 40);
    assert_eq!(reports[0]["pid"], "page-5");
    // The latest report of a page replaces its earlier one.
    post(port, "/api/client-report", json!({ "pid": "page-5", "kind": "overlay" }));
    let reports = shared.diag.page_reports();
    assert_eq!((reports.len(), reports[39]["kind"].as_str()), (40, Some("overlay")));
    // More than 4096 bytes is refused.
    let huge = json!({ "pid": "big", "page": "x".repeat(5000) });
    assert_eq!(post(port, "/api/client-report", huge).json()["ok"], false);
    finish(app, &dir);
}
