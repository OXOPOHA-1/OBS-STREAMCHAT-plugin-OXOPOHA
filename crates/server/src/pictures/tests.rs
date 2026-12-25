//! Downloads from a small web server on this computer.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpStream;

use serde_json::{Value, json};
use streamchat_core::host::Backend;
use streamchat_core::hub::{ClientInfo, ClientKind};

use super::*;
use crate::{App, AppOptions};

/// The smallest thing that passes for a whole PNG of this size.
fn png(width: u32, height: u32) -> Vec<u8> {
    let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    b.extend(width.to_be_bytes());
    b.extend(height.to_be_bytes());
    b.extend(b"\x08\x06\0\0\0\0\0\0\0\0\0\0\0IEND\xaeB`\x82");
    b
}

#[derive(Clone, Default)]
struct Answer {
    head: String,
    body: Vec<u8>,
    wait: Duration,
}

fn picture(body: Vec<u8>) -> Answer {
    Answer { head: "200 OK".into(), body, wait: Duration::ZERO }
}

fn redirect(to: &str) -> Answer {
    Answer { head: format!("302 Found\r\nLocation: {to}"), ..Answer::default() }
}

/// Answers by path and counts what it was asked for.
struct Site {
    port: u16,
    pages: Arc<Mutex<HashMap<String, Answer>>>,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Site {
    fn new() -> Site {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let pages: Arc<Mutex<HashMap<String, Answer>>> = Arc::default();
        let asked: Arc<Mutex<Vec<String>>> = Arc::default();
        let (all, log) = (pages.clone(), asked.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let (all, log) = (all.clone(), log.clone());
                std::thread::spawn(move || {
                    let mut head = Vec::new();
                    let mut byte = [0];
                    while !head.ends_with(b"\r\n\r\n") {
                        if !matches!(stream.read(&mut byte), Ok(1)) {
                            return;
                        }
                        head.push(byte[0]);
                    }
                    let head = String::from_utf8_lossy(&head).into_owned();
                    let path = head.split(' ').nth(1).unwrap_or_default().to_string();
                    log.lock().push(path.clone());
                    let answer = all.lock().get(&path).cloned();
                    let answer = answer.unwrap_or(Answer { head: "404 Not Found".into(), ..Answer::default() });
                    std::thread::sleep(answer.wait);
                    let (head, length) = (&answer.head, answer.body.len());
                    let head = format!("HTTP/1.1 {head}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n");
                    let _ = stream.write_all(head.as_bytes());
                    let _ = stream.write_all(&answer.body);
                });
            }
        });
        Site { port, pages, asked }
    }

    fn on(&self, path: &str, answer: Answer) -> String {
        self.pages.lock().insert(path.to_string(), answer);
        self.url(path)
    }

    fn url(&self, path: &str) -> String {
        format!("http://localhost:{}{path}", self.port)
    }

    fn asked(&self, path: &str) -> usize {
        self.asked.lock().iter().filter(|p| *p == path).count()
    }
}

fn folder(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("streamchat-pictures-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn pictures(dir: &std::path::Path) -> Arc<Pictures> {
    let net = NetClient::new(NetOptions::default());
    let pictures = Pictures::new(dir.to_path_buf(), net, Handle::current(), Box::new(|_, _| {}));
    pictures.allow_local.store(true, Ordering::Relaxed);
    pictures
}

#[tokio::test]
async fn a_picture_is_downloaded_checked_and_stored() {
    let dir = folder("fetch");
    let (site, pictures) = (Site::new(), pictures(&dir));
    let good = site.on("/good.png", picture(png(64, 64)));
    let name = pictures.attempt(&good).await.unwrap();
    assert!(crate::uploads::is_image_name(&name), "{name}");
    assert_eq!(std::fs::read(dir.join(&name)).unwrap(), png(64, 64));
    // The same picture under another address is one file.
    site.on("/hop2", redirect("good.png"));
    site.on("/hop1", redirect(&site.url("/hop2")));
    assert_eq!(pictures.attempt(&site.on("/hop0", redirect("/hop1"))).await, Ok(name));
    assert_eq!(pictures.attempt(&site.on("/one-more", redirect("/hop0"))).await, Err(Problem::NoAnswer));
    assert_eq!(pictures.attempt(&site.on("/loop", redirect("/loop"))).await, Err(Problem::NoAnswer));

    let mut cut_off = png(64, 64);
    cut_off.truncate(30);
    let mut avif = b"\0\0\0\x20ftypavif".to_vec();
    avif.resize(64, 0);
    let mut too_large = png(64, 64);
    too_large.splice(33..33, vec![0; UPLOAD_MAX]);
    let refused = [b"<svg xmlns='http://www.w3.org/2000/svg'/>".to_vec(), cut_off, avif, png(5000, 10), too_large];
    for (n, body) in refused.into_iter().enumerate() {
        let address = site.on(&format!("/bad{n}"), picture(body));
        assert_eq!(pictures.attempt(&address).await, Err(Problem::NotAPicture), "{n}");
    }
    assert_eq!(pictures.attempt(&site.url("/missing")).await, Err(Problem::NoAnswer));
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn nothing_is_asked_of_a_home_network() {
    let dir = folder("private");
    let (site, pictures) = (Site::new(), pictures(&dir));
    pictures.allow_local.store(false, Ordering::Relaxed);
    let port = site.port;
    for host in ["localhost", "127.0.0.1", "[::1]", "2130706433", "0x7f.1", "[::ffff:127.0.0.1]"] {
        let address = format!("https://{host}:{port}/a.png");
        assert_eq!(pictures.attempt(&address).await, Err(Problem::Private), "{address}");
    }
    // Without TLS nothing is asked at all, wherever it is.
    assert_eq!(pictures.attempt("http://192.0.2.1/a.png").await, Err(Problem::NoAnswer));
    assert_eq!(pictures.attempt("https://me:secret@localhost/a.png").await, Err(Problem::NoAnswer));
    assert!(site.asked.lock().is_empty());
    assert!(!dir.exists());
}

#[test]
fn special_networks_are_not_the_internet() {
    let public =
        ["8.8.8.8", "172.32.0.1", "100.128.0.1", "198.18.0.7", "2606:4700::1111", "64:ff9b::808:808", "::ffff:1.1.1.1"];
    let special = [
        "0.0.0.0",
        "10.1.2.3",
        "100.64.0.1",
        "127.0.0.1",
        "169.254.169.254",
        "172.16.0.1",
        "192.0.0.8",
        "192.168.1.1",
        "192.0.2.1",
        "224.0.0.1",
        "240.0.0.1",
        "255.255.255.255",
        "::",
        "::1",
        "::ffff:192.168.0.1",
        "::7f00:1",
        "fe80::1",
        "fc00::1",
        "fd12::1",
        "ff02::1",
        "2001::1",
        "2001:db8::1",
        "2002:7f00:1::",
        "64:ff9b::7f00:1",
    ];
    for ip in public {
        assert!(is_public(ip.parse().unwrap()), "{ip}");
    }
    for ip in special {
        assert!(!is_public(ip.parse().unwrap()), "{ip}");
    }
}

#[tokio::test]
async fn a_failed_picture_is_tried_again_until_nobody_wants_it() {
    let dir = folder("retry");
    let site = Site::new();
    let ready: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
    let log = ready.clone();
    let net = NetClient::new(NetOptions::default());
    let on_ready = move |from: &str, to: &str| log.lock().push((from.into(), to.into()));
    let pictures = Pictures::new(dir.clone(), net, Handle::current(), Box::new(on_ready));
    pictures.allow_local.store(true, Ordering::Relaxed);
    let (late, never) = (site.url("/late.png"), site.url("/never.png"));
    let both = [late.clone(), never.clone()];
    pictures.want(&both);
    let wait = Duration::from_secs(20);
    let missing = pictures.settle(&both, wait).await;
    assert_eq!(missing, [(late.clone(), Problem::NoAnswer), (never.clone(), Problem::NoAnswer)]);

    site.on("/late.png", picture(png(8, 8)));
    // The next pauses pass at once.
    tokio::time::pause();
    tokio::time::sleep(RETRY[0] + Duration::from_secs(1)).await;
    tokio::time::resume();
    for _ in 0..1000 {
        if pictures.local_name(&late).is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let local = pictures.local_name(&late).unwrap();
    assert_eq!(*ready.lock(), [(late.clone(), local)]);
    assert_eq!(pictures.settle(&both, wait).await, [(never.clone(), Problem::NoAnswer)]);

    pictures.want(&[]);
    assert!(pictures.settle(&both, wait).await.is_empty());
    pictures.stop();
    pictures.want(&both);
    assert!(pictures.settle(&both, wait).await.is_empty(), "nothing starts after stop");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn one_sentence_for_each_kind_of_problem() {
    crate::register_locales();
    let missing = |host: &str, problem| (format!("https://{host}/a.png"), problem);
    assert_eq!(warning(&[]), None);
    let list = [
        missing("b.example", Problem::NotAPicture),
        missing("a.example", Problem::NoAnswer),
        missing("a.example", Problem::NoAnswer),
        missing("c.example", Problem::NoAnswer),
    ];
    let text = warning(&list).unwrap();
    assert!(text.contains("a.example, c.example") && text.contains("b.example"), "{text}");
    assert_eq!(text.matches("a.example").count(), 1);
    let many: Vec<_> = (0..9).map(|n| missing(&format!("h{n}.example"), Problem::Slow)).collect();
    assert!(warning(&many).unwrap().contains("h2.example, …"));
}

// ---- in the whole program

fn post(port: u16, path: &str, ctype: &str, body: &[u8]) -> Value {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(90))).unwrap();
    let head = format!(
        "POST {path} HTTP/1.1\r\nConnection: close\r\nHost: 127.0.0.1:{port}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    s.write_all(head.as_bytes()).unwrap();
    s.write_all(body).unwrap();
    let mut answer = Vec::new();
    let _ = s.read_to_end(&mut answer);
    let split = answer.windows(4).position(|w| w == b"\r\n\r\n").expect("an answer");
    serde_json::from_slice(&answer[split + 4..]).unwrap()
}

fn save(port: u16, rules: &[Value]) -> Value {
    let ops: Vec<Value> = rules.iter().map(|rule| json!({ "op": "upsert", "rule": rule })).collect();
    post(port, "/api/filters", "application/json", json!({ "ruleOps": ops, "origin": "p1" }).to_string().as_bytes())
}

fn rule(id: &str, url: &str) -> Value {
    json!({ "id": id, "kind": "word", "pattern": id, "image": { "url": url, "name": id, "source": "url" } })
}

fn images(filters: &Value) -> Vec<String> {
    streamchat_rules::filters::image_urls(filters)
}

/// The settings accept only `https`, the site speaks only `http`: the rules name a made-up host, and
/// the program asks the site instead.
fn start(tag: &str, site: &Site) -> (App, PathBuf) {
    let dir = folder(tag);
    let host = Arc::new(streamchat_core::host::NoHost);
    let app = App::start(AppOptions { data_dir: dir.clone(), host, port: Some(0) }).unwrap();
    allow(&app, site);
    (app, dir)
}

fn allow(app: &App, site: &Site) {
    let pictures = app.shared().engine.rules().pictures();
    pictures.stand_in.store(site.port, Ordering::Relaxed);
    pictures.allow_local.store(true, Ordering::Relaxed);
}

#[test]
fn a_saved_rule_gets_its_picture_and_is_told_when_it_does_not() {
    let site = Site::new();
    site.on("/cat.png", picture(png(32, 32)));
    let (app, dir) = start("save", &site);
    let hub = app.shared().hub.clone();
    let mut dock = hub.subscribe(ClientInfo { kind: ClientKind::Dock, ..ClientInfo::default() });

    let r = save(app.port(), &[rule("cat", "https://pictures.example/cat.png")]);
    let local = images(&r["filters"]).remove(0);
    assert!(local.starts_with("/img/") && r.get("warn").is_none(), "{r}");
    assert_eq!(r["filters"]["rules"][0]["image"], json!({ "url": local, "name": "cat", "source": "upload" }));
    assert_eq!(images(&app.shared().config.get().filters), std::slice::from_ref(&local));
    // The page that saved it hears of the change like the others (it skips echoes of its own).
    let mut last = Value::Null;
    while let Some(f) = dock.try_recv() {
        if f.event() == "filters" {
            last = serde_json::from_str(f.json()).unwrap();
        }
    }
    assert_eq!((images(&last["filters"]), &last["origin"]), (vec![local.clone()], &Value::Null));

    // A page that still has the address sends it again: no second download.
    let r = save(app.port(), &[rule("cat", "https://pictures.example/cat.png")]);
    assert_eq!(images(&r["filters"]), std::slice::from_ref(&local));
    assert_eq!(site.asked("/cat.png"), 1);

    // Known picture servers stay with the picture cache.
    let known = "https://cdn.7tv.app/emote/AAA/2x.webp";
    let missing = "https://pictures.example/gone.png";
    let r = save(app.port(), &[rule("known", known), rule("gone", missing)]);
    let warn = r["warn"].as_str().unwrap();
    assert!(warn.contains("pictures.example") && !warn.contains("7tv"), "{warn}");
    let mut left = images(&r["filters"]);
    left.sort_unstable();
    assert_eq!(left, [local.as_str(), known, missing], "the rule stays");
    // Saving something else does not repeat the message.
    assert!(save(app.port(), &[rule("known", known)]).get("warn").is_none());

    app.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pictures_come_with_a_loaded_archive_and_go_into_the_next_one() {
    let site = Site::new();
    site.on("/cat.png", picture(png(16, 16)));
    let (app, dir) = start("archive", &site);
    let filters = json!({ "rules": [rule("cat", "https://pictures.example/cat.png")],
                          "censor": { "image": { "url": "https://pictures.example/none.png", "name": "none" } } });
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file("config.json", zip::write::SimpleFileOptions::default()).unwrap();
    zip.write_all(json!({ "defaultStyle": "neon", "filters": filters }).to_string().as_bytes()).unwrap();
    let archive = zip.finish().unwrap().into_inner();
    let r = post(app.port(), "/api/backup/import", "application/zip", &archive);
    assert!(r["ok"] == true && r["warn"].as_str().is_some_and(|w| w.contains("pictures.example")), "{r}");
    let config = app.shared().config.get();
    let local = config.filters["rules"][0]["image"]["url"].as_str().unwrap().to_string();
    assert_eq!(config.default_style, "neon");
    assert!(local.starts_with("/img/"), "{local} {r}");

    let r = post(app.port(), "/api/backup/export", "application/json", b"{}");
    let file = std::path::Path::new(r["folder"].as_str().unwrap()).join(r["file"].as_str().unwrap());
    let mut exported = zip::ZipArchive::new(std::io::Cursor::new(std::fs::read(file).unwrap())).unwrap();
    let mut copy = Vec::new();
    let name = format!("data/images/{}", local.trim_start_matches("/img/"));
    exported.by_name(&name).unwrap().read_to_end(&mut copy).unwrap();
    assert_eq!(copy, png(16, 16));
    app.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}
