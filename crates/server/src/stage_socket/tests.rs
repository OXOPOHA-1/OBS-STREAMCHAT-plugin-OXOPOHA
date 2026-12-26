//! The whole way: a program that runs, and pages that are connected to it.

use std::net::TcpStream;
use std::path::PathBuf;
use std::time::Instant;

use streamchat_core::host::{Backend, NoHost};
use streamchat_core::model::{Message as ChatMessage, State, Status};
use tokio::runtime::Runtime;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{Error, HandshakeError, WebSocket};

use super::*;
use crate::app::{App, AppOptions};

pub const LONG: Duration = Duration::from_secs(20);

/// A program that runs, in a folder of its own.
pub struct Bench {
    app: Option<App>,
    dir: PathBuf,
}

impl Bench {
    pub fn new(tag: &str) -> Bench {
        let dir = std::env::temp_dir().join(format!("streamchat-stage-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let options = AppOptions { data_dir: dir.clone(), host: Arc::new(NoHost), port: Some(0) };
        Bench { app: Some(App::start(options).unwrap()), dir }
    }

    fn app(&self) -> &App {
        self.app.as_ref().unwrap()
    }

    pub fn shared(&self) -> Arc<Shared> {
        self.app().shared().clone()
    }

    /// Somebody who is not connected through the network.
    pub(super) fn guest(&self) -> Guest {
        let stages = Stages { seats: Arc::new(Semaphore::new(CHATS)), silence: Silence::default() };
        Guest { shared: self.shared(), stages: Arc::new(stages), user_agent: "a test".into() }
    }

    pub fn write(&self, id: &str, text: &str) {
        self.shared().hub.push(message(id, text));
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        if let Some(app) = self.app.take() {
            app.shutdown();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub fn runtime() -> Runtime {
    tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap()
}

fn message(id: &str, text: &str) -> ChatMessage {
    let user = json!({ "id": id, "name": "Kaktoos_", "color": "#ff7a45", "badges": [] });
    let parts = json!([{ "t": "text", "v": text }]);
    let all = json!({ "id": id, "platform": "twitch", "channel": "c", "ts": 0, "user": user, "parts": parts });
    serde_json::from_value(all).unwrap()
}

/// Only names and texts, without a box, and everything at once.
pub fn quick() -> Value {
    json!({ "card": { "parts": ["name"], "frame": { "on": false } }, "special": [],
            "motion": { "arrive": { "ms": 0 }, "leave": { "ms": 0 }, "shift": 0 } })
}

/// Waits until it is so.
fn soon(what: &str, mut is_so: impl FnMut() -> bool) {
    let end = Instant::now() + LONG;
    while !is_so() {
        assert!(Instant::now() < end, "never: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// What `web/js/stage-view.js` does, in short.
struct Page {
    ws: WebSocket<TcpStream>,
    size: [usize; 2],
    pixels: Vec<u8>,
    /// The flags of the last picture, and its length.
    flags: u8,
    bytes: usize,
}

impl Page {
    fn connect(bench: &Bench) -> Page {
        let port = bench.app().port();
        let req = format!("ws://127.0.0.1:{port}/stage").into_client_request().unwrap();
        let tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
        tcp.set_read_timeout(Some(LONG)).unwrap();
        // Browsers take messages of any length.
        let config = WebSocketConfig::default().max_message_size(None).max_frame_size(None);
        let (ws, _) = tungstenite::client::client_with_config(req, tcp, Some(config)).unwrap();
        Page { ws, size: [0; 2], pixels: Vec::new(), flags: 0, bytes: 0 }
    }

    /// A chat with a simple design on black, 400 by 300.
    fn open(bench: &Bench, wishes: Value) -> Page {
        let mut page = Page::connect(bench);
        assert_eq!(page.told("hello")["build"], bench.shared().build);
        let mut all = json!({ "do": "open", "size": [400, 300], "behind": { "color": "#000000" } });
        all.as_object_mut().unwrap().extend(wishes.as_object().unwrap().clone());
        page.say(all);
        page.say(json!({ "do": "draft", "design": quick() }));
        page
    }

    fn say(&mut self, what: Value) {
        self.ws.send(Message::text(what.to_string())).unwrap();
    }

    /// The next thing the page is told under this name. Pictures that come before it are painted.
    fn told(&mut self, name: &str) -> Value {
        loop {
            match self.ws.read().unwrap() {
                Message::Text(text) => {
                    let mut all: Value = serde_json::from_str(text.as_str()).unwrap();
                    if all.get(name).is_some() {
                        return all[name].take();
                    }
                }
                Message::Binary(bytes) => self.paint(&bytes),
                _ => {}
            }
        }
    }

    /// The answer to a question.
    fn ask(&mut self, mut question: Value) -> Value {
        question["n"] = json!(77);
        self.say(question);
        self.told("hit")
    }

    fn paint(&mut self, bytes: &[u8]) {
        let number = |at: usize| usize::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]));
        assert_eq!(bytes[0], 1);
        (self.flags, self.bytes) = (bytes[1], bytes.len());
        let size = [number(4), number(6)];
        assert!(size == self.size || self.flags & 1 != 0, "a new size needs a whole picture");
        if self.flags & 1 != 0 {
            (self.size, self.pixels) = (size, vec![0; size[0] * size[1] * 4]);
        }
        let mut at = 8;
        for _ in 0..number(2) {
            let [x, y, w, h] = [at, at + 2, at + 4, at + 6].map(number);
            at += 8;
            for row in y..y + h {
                let to = (row * size[0] + x) * 4;
                self.pixels[to..to + w * 4].copy_from_slice(&bytes[at..at + w * 4]);
                at += w * 4;
            }
        }
        assert_eq!(at, bytes.len());
    }

    /// Waits for the picture the page has asked for.
    fn wait(&mut self) {
        loop {
            if let Message::Binary(bytes) = self.ws.read().unwrap() {
                return self.paint(&bytes);
            }
        }
    }

    fn picture(&mut self) {
        self.say(json!({ "do": "next" }));
        self.wait();
    }

    /// How many pixels are not black.
    fn ink(&self) -> usize {
        self.pixels.as_chunks::<4>().0.iter().filter(|px| px[..3] != [0; 3]).count()
    }

    /// Whether nothing comes for this long.
    fn is_left_alone(&mut self, time: Duration) -> bool {
        self.ws.get_ref().set_read_timeout(Some(time)).unwrap();
        let quiet = matches!(self.ws.read(), Err(Error::Io(_)));
        self.ws.get_ref().set_read_timeout(Some(LONG)).unwrap();
        quiet
    }

    /// Leaves as a browser does.
    fn leave(mut self) {
        let _ = self.ws.close(None);
        while self.ws.read().is_ok() {}
    }
}

#[test]
fn a_page_sees_the_chat_and_is_sent_only_what_changes() {
    let bench = Bench::new("chat");
    bench.write("before", "I was here first");
    let mut page = Page::open(&bench, json!({}));
    page.picture();
    assert_eq!((page.size, page.flags), ([400, 300], 1));
    let first = page.ink();
    assert!(first > 200, "{first}");

    // The first picture was the right one already: nothing follows.
    page.say(json!({ "do": "next" }));
    assert!(page.is_left_alone(Duration::from_millis(400)));

    bench.write("now", "and I came later");
    page.wait();
    assert!(page.ink() > first + 200, "{} after {first}", page.ink());
    assert!(page.flags == 0 && page.bytes < 400 * 300 * 4 / 2, "{} bytes", page.bytes);
}

#[test]
fn a_page_that_does_not_ask_gets_nothing() {
    let bench = Bench::new("silent");
    let mut page = Page::open(&bench, json!({}));
    page.picture();
    let empty = page.ink();
    for n in 0..30 {
        bench.write(&n.to_string(), &format!("one after another, number {n}"));
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(page.is_left_alone(Duration::from_millis(1200)));
    // One picture, with everything that has happened in the meantime.
    page.picture();
    assert!(page.ink() > empty + 2000, "{}", page.ink());
    page.say(json!({ "do": "next" }));
    assert!(page.is_left_alone(Duration::from_millis(400)));
}

#[test]
fn changes_of_the_view_and_of_the_page_come_together() {
    let bench = Bench::new("view");
    let hub = bench.shared().hub.clone();
    let design = |size: u32| {
        let mut design = quick();
        design["card"]["text"] = json!({ "face": { "size": size } });
        design["card"]["name"] = json!({ "face": { "size": size } });
        json!({ "design": design })
    };
    hub.set_view("source", design(20));
    bench.write("a", "hello");
    let mut page = Page::open(&bench, json!({ "view": "source" }));
    page.say(json!({ "do": "draft", "design": null }));
    page.picture();
    let small = page.ink();

    hub.set_view("source", design(40));
    page.picture();
    let large = page.ink();
    assert!(large > small * 2, "{large} after {small}");

    // The page's own size of the text stays when the view changes.
    page.say(json!({ "do": "zoom", "zoom": 200 }));
    page.picture();
    assert!(page.ink() > large * 2, "{} after {large}", page.ink());
    hub.set_view("source", design(20));
    page.picture();
    assert!(page.ink() > small * 2 && page.ink() < large * 2, "{} after {large}", page.ink());

    // Settings for this page alone: nobody from Twitch.
    page.say(json!({ "do": "options", "options": { "p": "kick" } }));
    page.picture();
    assert_eq!(page.ink(), 0);
    page.say(json!({ "do": "options", "options": {} }));
    page.picture();
    assert!(page.ink() > 0);

    // The sources in OBS notice nothing of all that.
    let mut source =
        hub.subscribe(streamchat_core::hub::ClientInfo { view: Some("source".into()), ..Default::default() });
    let init: Value = serde_json::from_str(source.try_recv().unwrap().json()).unwrap();
    assert_eq!(init["settings"], design(20));
}

#[test]
fn another_size_does_not_change_the_scale() {
    let bench = Bench::new("scale");
    bench.write("a", "hello");
    let mut page = Page::open(&bench, json!({ "scale": 2 }));
    page.picture();
    let ink = page.ink();
    let mut resized = |size: [usize; 2]| {
        page.say(json!({ "do": "size", "size": size }));
        page.picture();
        (page.size, page.ink())
    };
    assert_eq!(resized([500, 300]), ([500, 300], ink));
    // Too large for a while: the picture is made smaller as a whole, and only that one.
    let (size, smaller) = resized([4000, 2400]);
    assert!(size[0] < 4000 && smaller < ink, "{size:?}, {smaller} after {ink}");
    assert_eq!(resized([500, 300]), ([500, 300], ink));
}

#[test]
fn only_samples_when_the_page_wants_it_so() {
    let bench = Bench::new("quiet");
    bench.write("before", "hello");
    let mut page = Page::open(&bench, json!({ "live": false }));
    page.picture();
    assert!(page.ink() > 0);
    page.say(json!({ "do": "samples", "set": "none" }));
    page.picture();
    assert_eq!(page.ink(), 0);
    bench.write("now", "is anybody here?");
    page.say(json!({ "do": "next" }));
    assert!(page.is_left_alone(Duration::from_millis(400)));
    page.say(json!({ "do": "say", "what": "message" }));
    page.wait();
    assert!(page.ink() > 0);
}

/// The samples show the mark of the platform when the messages of the real chat would.
#[test]
fn samples_have_the_mark_of_the_platform_with_several_only() {
    let bench = Bench::new("marks");
    let hub = bench.shared().hub.clone();
    let connect = |name: &str| hub.set_status(name, Status::new(name, "c", State::Ok, ""));
    connect("twitch");
    let mut page = Page::open(&bench, json!({ "live": false }));
    let mut design = quick();
    design["card"]["parts"] = json!(["icon", "name"]);
    page.say(json!({ "do": "draft", "design": design }));
    page.say(json!({ "do": "mark", "on": true }));
    let icon = json!({ "do": "find", "part": "icon" });
    soon("the samples", || {
        page.picture();
        !page.ask(json!({ "do": "find", "part": "name" })).is_null()
    });
    std::thread::sleep(Duration::from_millis(500));
    page.picture();
    assert_eq!(page.ask(icon.clone()), Value::Null);
    connect("kick");
    soon("the marks", || {
        page.picture();
        !page.ask(icon.clone()).is_null()
    });
    hub.drop_status("kick");
    soon("no marks", || {
        page.picture();
        page.ask(icon.clone()).is_null()
    });
}

#[test]
fn a_style_with_css_is_for_another_page() {
    let bench = Bench::new("css");
    let hub = bench.shared().hub.clone();
    hub.set_view("source", json!({ "size": 20, "css": ".msg { color: red }" }));
    let mut page = Page::open(&bench, json!({ "view": "source" }));
    page.say(json!({ "do": "draft", "design": null }));
    // What is not true any more when it could be said is not said.
    while page.told("page") != true {}
    // A draft has none.
    page.say(json!({ "do": "draft", "design": quick() }));
    assert_eq!(page.told("page"), false);
    page.say(json!({ "do": "draft", "design": null }));
    assert_eq!(page.told("page"), true);
    hub.set_view("source", json!({ "size": 20, "css": "" }));
    assert_eq!(page.told("page"), false);
}

#[test]
fn a_page_finds_out_what_is_where() {
    let bench = Bench::new("where");
    let mut page = Page::open(&bench, json!({}));
    page.say(json!({ "do": "mark", "on": true }));
    page.say(json!({ "do": "follow", "part": "name" }));
    page.picture();
    assert_eq!(page.ask(json!({ "do": "find", "part": "name" })), Value::Null);
    assert_eq!(page.ask(json!({ "do": "hit", "at": [20, 280] })), Value::Null);

    bench.write("a", "hello");
    page.say(json!({ "do": "next" }));
    // It comes with the picture.
    let place = page.told("follow");
    page.wait();
    assert_eq!(place["part"], "name");
    let around: Vec<f32> = serde_json::from_value(place["around"].clone()).unwrap();
    let middle = [(around[0] + around[2]) / 2.0, (around[1] + around[3]) / 2.0];
    assert!(around[2] - around[0] > 40.0 && middle[1] > 200.0, "{around:?}");

    let hit = page.ask(json!({ "do": "hit", "at": middle }));
    assert_eq!((&hit["part"], &hit["owner"]), (&json!("name"), &place["owner"]));
    let text = page.ask(json!({ "do": "find", "part": "text", "owner": place["owner"] }));
    assert_eq!((&text["part"], &text["owner"]), (&json!("text"), &place["owner"]));
    // Somebody who has left: the newest one instead.
    let other = page.ask(json!({ "do": "find", "part": "name", "owner": "m999999" }));
    assert_eq!(other["owner"], place["owner"]);
    for wrong in [json!({ "do": "find", "part": "nose" }), json!({ "do": "hit", "at": [-5, 1e30] })] {
        assert_eq!(page.ask(wrong.clone()), Value::Null, "{wrong}");
    }

    // No longer.
    page.say(json!({ "do": "follow" }));
    page.say(json!({ "do": "next" }));
    bench.write("b", "hello again");
    match page.ws.read().unwrap() {
        Message::Binary(bytes) => page.paint(&bytes),
        other => panic!("{other}"),
    }
}

#[test]
fn a_page_may_put_the_chat_on_something_of_its_own() {
    let bench = Bench::new("clear");
    bench.write("a", "hello");
    let mut page = Page::open(&bench, json!({ "behind": { "clear": true } }));
    page.picture();
    assert_eq!(page.flags, 3);
    let pixels = page.pixels.as_chunks::<4>().0;
    assert!(pixels.iter().filter(|px| px[3] == 0).count() > pixels.len() / 2);
    // Letters are in one colour from their middle to their soft edges.
    let edges = pixels.iter().filter(|px| (40..200).contains(&px[3]));
    let orange = edges.filter(|px| px[0] > 240 && (100..145).contains(&px[1]) && px[2] < 90).count();
    assert!(orange > 20, "{orange}");

    page.say(json!({ "do": "behind", "behind": { "picture": "day" } }));
    page.picture();
    assert_eq!(page.flags, 1);
    assert!(page.pixels.as_chunks::<4>().0.iter().all(|px| px[3] == 255));
    assert!(page.ink() > 400 * 300 * 9 / 10);
}

#[test]
fn whatever_makes_no_sense_is_answered_and_forgotten() {
    let bench = Bench::new("wrong");
    let mut page = Page::connect(&bench);
    for early in
        ["{}", "nothing", r#"{"do":"next"}"#, r#"{"do":"open","size":[0,-1]}"#, r#"{"do":"open","size":"big"}"#]
    {
        page.ws.send(Message::text(early)).unwrap();
        assert!(!page.told("sorry").as_str().unwrap().is_empty(), "{early}");
    }
    page.say(json!({ "do": "open", "size": [300, 200], "behind": { "picture": "nowhere" }, "later": [1] }));
    assert!(page.told("sorry").is_string());
    page.picture();
    assert_eq!((page.size, page.flags), ([300, 200], 3));
    for wrong in [
        json!({ "do": "size", "size": [1e300, 0] }),
        json!({ "do": "behind", "behind": { "color": "blue" } }),
        json!({ "do": "say" }),
        json!({ "do": "dance" }),
    ] {
        page.say(wrong.clone());
        assert!(page.told("sorry").is_string(), "{wrong}");
    }
    page.ws.send(Message::binary(vec![1, 2, 3])).unwrap();
    // Too large is made smaller.
    page.say(json!({ "do": "size", "size": [100_000, 100_000] }));
    page.picture();
    assert_eq!((page.size, page.flags & 1), ([2560, 2560], 1));
    page.leave();

    // Not a WebSocket at all, and one from the page of somebody else.
    let port = bench.app().port();
    let shake = |origin: Option<&str>, key: Option<&str>| {
        let mut req = format!("ws://127.0.0.1:{port}/stage").into_client_request().unwrap();
        if let Some(origin) = origin {
            req.headers_mut().insert("Origin", origin.parse().unwrap());
        }
        if let Some(key) = key {
            req.headers_mut().insert("Sec-WebSocket-Version", key.parse().unwrap());
        }
        match tungstenite::client(req, TcpStream::connect(("127.0.0.1", port)).unwrap()) {
            Ok(_) => 101,
            Err(HandshakeError::Failure(Error::Http(res))) => res.status().as_u16(),
            Err(e) => panic!("{e}"),
        }
    };
    assert_eq!(shake(Some(&format!("http://127.0.0.1:{port}")), None), 101);
    assert_eq!(shake(Some("https://example.com"), None), 403);
    assert_eq!(shake(None, Some("8")), 400);
}

#[test]
fn a_page_may_begin_anew_with_another_chat() {
    let bench = Bench::new("again");
    bench.shared().hub.set_view("other", json!({ "design": quick(), "p": "kick" }));
    bench.write("a", "hello");
    let mut page = Page::open(&bench, json!({}));
    page.picture();
    assert!(page.ink() > 0);
    for _ in 0..20 {
        page.say(json!({ "do": "open", "size": [200, 100], "view": "other", "behind": { "color": "#000" } }));
    }
    page.picture();
    assert_eq!((page.size, page.flags, page.ink()), ([200, 100], 1, 0));
    assert_eq!(bench.shared().world.reports().len(), 1, "the ones before have ended");
}

#[test]
fn there_is_room_for_so_many_and_then_for_the_next() {
    let bench = Bench::new("many");
    let mut pages: Vec<Page> = (0..CHATS).map(|_| Page::connect(&bench)).collect();
    // Every one of them has its place when it is told anything.
    pages.iter_mut().for_each(|page| drop(page.told("hello")));

    let mut one_more = Page::connect(&bench);
    // It has said already what it wants to see, as pages do.
    one_more.say(json!({ "do": "open" }));
    one_more.say(json!({ "do": "next" }));
    assert!(!one_more.told("sorry").as_str().unwrap().is_empty());
    match one_more.ws.read() {
        Ok(Message::Close(Some(frame))) => assert_eq!(frame.code, CloseCode::Again),
        other => panic!("{other:?}"),
    }

    pages.pop().unwrap().leave();
    let mut page = Page::open(&bench, json!({}));
    page.picture();
}

#[test]
fn a_hundred_visits_leave_nothing_behind() {
    let bench = Bench::new("visits");
    let hub = bench.shared().hub.clone();
    let before = hub.clients().len();
    for n in 0..100 {
        let mut page = Page::open(&bench, json!({ "live": n % 4 != 0, "samples": true }));
        page.say(json!({ "do": "next" }));
        match n % 3 {
            // As when a tab is closed, as when a computer is switched off, and before anything has come.
            0 => {
                page.wait();
                page.leave();
            }
            1 => page.wait(),
            _ => {}
        }
    }
    let world = bench.shared().world.clone();
    soon("all chats have ended", || world.reports().is_empty());
    soon("nobody is connected", || hub.clients().len() == before);
    // Everybody's place is free again.
    let pages: Vec<Page> = (0..CHATS).map(|_| Page::open(&bench, json!({ "samples": true }))).collect();
    for mut page in pages {
        page.picture();
        assert!(page.ink() > 0);
    }
}

#[test]
fn nothing_keeps_the_program_from_ending() {
    let mut bench = Bench::new("end");
    let mut pages: Vec<Page> =
        (0..6).map(|n| Page::open(&bench, json!({ "live": n % 2 == 0, "samples": true }))).collect();
    pages.iter_mut().for_each(Page::picture);
    let world = Arc::downgrade(&bench.shared().world);
    let app = bench.app.take().unwrap();
    let begin = Instant::now();
    app.shutdown();
    assert!(begin.elapsed() < Duration::from_secs(3), "{:?}", begin.elapsed());
    drop((app, bench));
    soon("nobody holds the world any more", || world.strong_count() == 0);
}

#[test]
fn a_page_that_says_nothing_has_to_leave() {
    let bench = Bench::new("nothing");
    let guest = bench.guest();
    let rt = tokio::runtime::Builder::new_current_thread().enable_time().start_paused(true).build().unwrap();
    rt.block_on(async {
        let (ours, theirs) = tokio::io::duplex(65536);
        let begin = tokio::time::Instant::now();
        serve(ours, &guest).await;
        let waited = begin.elapsed();
        assert!(waited >= PING_EVERY && waited < PING_EVERY * 2, "{waited:?}");
        assert_eq!(guest.stages.seats.available_permits(), CHATS);
        drop(theirs);
    });
}

/// The same, and messages with a box, so that the text can be larger than the picture.
fn popups(size: f32) -> Value {
    json!({ "flow": { "kind": "free", "life": 2 }, "special": [],
            "card": { "parts": ["name"], "text": { "face": { "size": size } } },
            "motion": { "arrive": { "ms": 0 }, "leave": { "ms": 0 }, "shift": 0 } })
}

#[test]
fn a_page_can_have_people_write_all_the_time() {
    let bench = Bench::new("stream");
    let mut page = Page::open(&bench, json!({ "live": false }));
    page.say(json!({ "do": "samples", "set": "none" }));
    page.picture();
    assert_eq!(page.ink(), 0);
    let start = Instant::now();
    page.say(json!({ "do": "stream", "rate": "flood" }));
    page.picture();
    assert!(page.ink() > 0 && start.elapsed() < Duration::from_secs(2), "it begins at once: {:?}", start.elapsed());
    for _ in 0..5 {
        page.picture();
    }
    page.say(json!({ "do": "stream", "rate": "off" }));
    // What was on its way still comes, and then nobody writes any more.
    let quiet = (0..4).any(|_| {
        page.say(json!({ "do": "next" }));
        page.is_left_alone(Duration::from_millis(700))
    });
    assert!(quiet, "it stops at once");
}

#[test]
fn a_chat_that_a_page_holds_waits_for_it() {
    let bench = Bench::new("hold");
    let mut page = Page::open(&bench, json!({}));
    page.say(json!({ "do": "draft", "design": popups(20.0) }));
    page.say(json!({ "do": "mark", "on": true }));
    page.picture();
    page.say(json!({ "do": "follow", "part": "frame" }));
    bench.write("a", "a short life");
    page.say(json!({ "do": "next" }));
    let first = page.told("follow");
    page.wait();
    page.say(json!({ "do": "follow", "part": "frame", "owner": first["owner"] }));
    page.say(json!({ "do": "hold", "on": true }));
    let around = |place: &Value| -> [f32; 4] { serde_json::from_value(place["around"].clone()).unwrap() };
    let before = around(&page.ask(json!({ "do": "find", "part": "frame", "owner": first["owner"] })));
    // Longer than it lives, and somebody else writes.
    bench.write("b", "who is there?");
    std::thread::sleep(Duration::from_millis(2600));
    for size in [30.0, 44.0, 60.0] {
        page.say(json!({ "do": "draft", "design": popups(size) }));
        page.say(json!({ "do": "next" }));
        let place = page.told("follow");
        page.wait();
        assert_eq!(place["owner"], first["owner"], "{size}");
        let now = around(&place);
        let still = |a: usize| (now[a] - before[a]).abs() < 2.0;
        assert!((still(0) || still(2)) && (still(1) || still(3)), "{size}: {before:?} {now:?}");
        assert!(now[2] - now[0] > before[2] - before[0], "{size}: the change is to be seen: {before:?} {now:?}");
    }
    page.say(json!({ "do": "hold", "on": false }));
    // It has had its time; now the other one is there, and then nobody.
    soon("somebody else", || {
        let found = page.ask(json!({ "do": "find", "part": "frame" }));
        found.is_null() || found["owner"] != first["owner"]
    });
}

#[test]
fn emotes_on_their_own_are_told_from_those_among_words() {
    let bench = Bench::new("alone");
    let mut page = Page::open(&bench, json!({ "live": false }));
    page.say(json!({ "do": "samples", "set": "none" }));
    page.say(json!({ "do": "mark", "on": true }));
    page.picture();
    let emote = json!({ "do": "find", "part": "emote" });
    assert_eq!(page.ask(emote.clone()), Value::Null);
    let find = |page: &mut Page, alone: bool| {
        let mut question = emote.clone();
        question["alone"] = json!(alone);
        page.ask(question)
    };
    page.say(json!({ "do": "stream", "rate": "flood" }));
    let (mut lone, mut among) = (Value::Null, Value::Null);
    soon("both kinds of emotes", || {
        page.picture();
        lone = find(&mut page, true);
        among = find(&mut page, false);
        !lone.is_null() && !among.is_null()
    });
    assert_eq!(lone["alone"], true);
    assert_eq!(among.get("alone"), None);
    assert_ne!(lone["owner"], among["owner"]);
}
