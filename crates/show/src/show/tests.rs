use std::pin::Pin;
use std::sync::OnceLock;
use std::sync::mpsc;

use serde_json::json;
use streamchat_core::clock::SystemClock;
use streamchat_core::hub::HideSel;
use streamchat_core::model::{Message, State, Status};
use streamchat_draw::soft::{Backdrop, Ground};
use streamchat_draw::{Kind, Quad};
use streamchat_stage::chat::Options;
use tokio::runtime::Runtime;

use super::*;
use crate::{Fetched, Gallery, Mailbox, Still, Wish, still};

fn rt() -> &'static Runtime {
    static RT: OnceLock<Runtime> = OnceLock::new();
    RT.get_or_init(|| tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_time().build().unwrap())
}

/// Pictures by address: each time somebody asks, the next answer; the last one stays.
#[derive(Default)]
struct Album(Mutex<Vec<(&'static str, Vec<Fetched>)>>, Mutex<Vec<String>>);

impl Gallery for Album {
    fn fetch(&self, wish: Wish) -> Pin<Box<dyn Future<Output = Fetched> + Send + '_>> {
        self.1.lock().push(wish.address.to_string());
        let mut all = self.0.lock();
        let answer = all
            .iter_mut()
            .find(|a| a.0 == &*wish.address)
            .map(|a| if a.1.len() > 1 { a.1.remove(0) } else { a.1[0].clone() });
        Box::pin(async move { answer.unwrap_or(Fetched::Never) })
    }
}

/// A small red picture, `w` by `h`, as a file.
fn file(w: u32, h: u32) -> Arc<[u8]> {
    let mut out = Vec::new();
    let mut png = png::Encoder::new(&mut out, w, h);
    png.set_color(png::ColorType::Rgb);
    png.write_header().unwrap().write_image_data(&[200u8, 30, 30].repeat((w * h) as usize)).unwrap();
    out.into()
}

struct Bench {
    hub: Arc<Hub>,
    world: Arc<World>,
    album: Arc<Album>,
}

fn bench(album: Album) -> Bench {
    let hub = Hub::new(rt().handle().clone(), Arc::new(SystemClock));
    let album = Arc::new(album);
    let world = World::new(hub.clone(), rt().handle().clone(), album.clone(), || 0, Vec::new);
    Bench { hub, world, album }
}

fn message(id: &str, parts: Value) -> Message {
    serde_json::from_value(json!({
        "id": id, "platform": "twitch", "channel": "c", "ts": 0,
        "user": { "id": id, "name": id, "color": "#ff7a45", "badges": [] }, "parts": parts
    }))
    .unwrap()
}

fn text(id: &str, text: &str) -> Message {
    message(id, json!([{ "t": "text", "v": text }]))
}

fn cat(id: &str) -> Message {
    message(id, json!([{ "t": "emote", "name": "Cat", "url": "https://cdn.7tv.app/emote/1/2x.webp" }]))
}

/// What a show did with its screen.
#[derive(Debug)]
enum Seen {
    Picture(Box<Frame>),
    Loads,
    Restart,
    Page(bool),
}

/// Asks for the next picture at once, or only when told.
struct Watcher(mpsc::Sender<Seen>, bool);

impl Screen for Watcher {
    fn show(&mut self, frame: &mut Frame) -> bool {
        let _ = self.0.send(Seen::Picture(Box::new(frame.clone())));
        self.1
    }
    fn load(&mut self, loads: &mut Vec<Load>) -> bool {
        if !loads.is_empty() {
            let _ = self.0.send(Seen::Loads);
        }
        true
    }
    fn restart(&mut self) {
        let _ = self.0.send(Seen::Restart);
    }
    fn page(&mut self, needed: bool) {
        let _ = self.0.send(Seen::Page(needed));
    }
}

const LONG: Duration = Duration::from_secs(20);

/// Only names and texts, and everything at once.
fn quick() -> Value {
    json!({ "card": { "parts": ["name"] },
            "motion": { "arrive": { "ms": 0 }, "leave": { "ms": 0 }, "shift": 0 } })
}

fn setup(b: &Bench, design: Value) -> Setup {
    b.hub.set_view("v", json!({ "design": design }));
    Setup { view: Some("v".into()), ..Setup::default() }
}

/// The next picture that is as wanted.
fn until(seen: &mpsc::Receiver<Seen>, mut good: impl FnMut(&Frame) -> bool) -> Frame {
    let end = Instant::now() + LONG;
    loop {
        let left = end.saturating_duration_since(Instant::now());
        match seen.recv_timeout(left).expect("a picture in time") {
            Seen::Picture(frame) if good(&frame) => return *frame,
            _ => {}
        }
    }
}

fn rest(seen: &mpsc::Receiver<Seen>) {
    while seen.recv_timeout(Duration::from_millis(400)).is_ok() {}
}

fn films(frame: &Frame) -> Vec<&Quad> {
    frame.quads.iter().filter(|q| q.kind == Kind::Picture).collect()
}

#[test]
fn a_message_is_seen_and_then_nothing_runs() {
    let b = bench(Album::default());
    let (tx, seen) = mpsc::channel();
    let show = Show::open(&b.world, setup(&b, quick()), Box::new(Watcher(tx, true)));
    show.want(None);
    rest(&seen);
    b.hub.push(text("a", "hello"));
    let first = until(&seen, |f| !f.quads.is_empty());
    assert!(!first.loads.is_empty());
    rest(&seen);
    let before = b.world.reports()[0].pictures;
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(b.world.reports()[0].pictures, before);
    b.hub.push(text("b", "again"));
    until(&seen, |f| f.quads.len() > first.quads.len());
    drop(show);
    assert!(b.world.reports().is_empty());
}

/// A source in OBS is there before any channel is connected.
#[test]
fn the_mark_of_the_platform_waits_for_a_second_one() {
    let b = bench(Album::default());
    let (tx, seen) = mpsc::channel();
    let mut design = quick();
    design["card"]["parts"] = json!(["icon", "name"]);
    let show = Show::open(&b.world, setup(&b, design), Box::new(Watcher(tx, true)));
    show.want(None);
    let connect = |name: &str| b.hub.set_status(name, Status::new(name, "c", State::Ok, ""));
    connect("twitch");
    b.hub.push(text("a", "hello"));
    let one = until(&seen, |f| !f.quads.is_empty()).quads.len();
    rest(&seen);
    connect("kick");
    until(&seen, |f| f.quads.len() == one + 1);
    b.hub.drop_status("kick");
    until(&seen, |f| f.quads.len() == one);
}

#[test]
fn a_new_style_and_a_draft_are_shown_at_once() {
    let b = bench(Album::default());
    let (tx, seen) = mpsc::channel();
    b.hub.push(text("a", "hello"));
    let show = Show::open(&b.world, setup(&b, quick()), Box::new(Watcher(tx, true)));
    show.want(None);
    let letters = |f: &Frame| f.quads.iter().map(|q| q.bounds()[3]).fold(0.0, f32::max);
    until(&seen, |f| !f.quads.is_empty() && letters(f) > 500.0);
    let up = json!({ "flow": { "from": "top" } });
    b.hub.set_view("v", json!({ "design": up }));
    until(&seen, |f| !f.quads.is_empty() && letters(f) < 100.0);
    show.set_draft(Some(Arc::new(Design::read(&json!({ "flow": { "from": "bottom" } })))));
    until(&seen, |f| letters(f) > 500.0);
    show.set_draft(None);
    until(&seen, |f| letters(f) < 100.0);
    show.set_size([400, 300]);
    until(&seen, |f| f.size == [400, 300]);
    // An old look works as well, and one with CSS says that it needs the page.
    b.hub.set_view("v", json!({ "theme": "cards", "bg": 60, "zoom": 200 }));
    until(&seen, |f| letters(f) > 200.0);
    b.hub.set_view("v", json!({ "theme": "cards", "css": ".msg { color: red }" }));
    let needed = std::iter::from_fn(|| seen.recv_timeout(LONG).ok()).find_map(|s| match s {
        Seen::Page(needed) => Some(needed),
        _ => None,
    });
    assert_eq!(needed, Some(true));
}

#[test]
fn an_emote_comes_a_little_later_and_the_second_time_at_once() {
    let ready = Fetched::Ready { bytes: file(28, 14), poor: false };
    let url = "https://cdn.7tv.app/emote/1/2x.webp";
    let b = bench(Album(Mutex::new(vec![(url, vec![Fetched::Later, ready])]), Mutex::default()));
    let (tx, seen) = mpsc::channel();
    let show = Show::open(&b.world, setup(&b, quick()), Box::new(Watcher(tx, true)));
    show.want(None);
    b.hub.push(cat("a"));
    let frame = until(&seen, |f| !films(f).is_empty());
    let [l, t, r, d] = films(&frame)[0].bounds();
    assert!(((r - l) / (d - t) - 2.0).abs() < 0.1);
    assert_eq!(b.album.1.lock().len(), 2);

    let (tx, seen) = mpsc::channel();
    let second = Show::open(&b.world, setup(&b, quick()), Box::new(Watcher(tx, true)));
    second.want(None);
    until(&seen, |f| !films(f).is_empty());
    assert_eq!(b.album.1.lock().len(), 2, "nobody was asked again");
}

#[test]
fn a_poor_picture_makes_way_for_the_right_one() {
    let url = "https://cdn.7tv.app/emote/1/2x.webp";
    let poor = Fetched::Ready { bytes: file(10, 10), poor: true };
    let good = Fetched::Ready { bytes: file(30, 10), poor: false };
    let b = bench(Album(Mutex::new(vec![(url, vec![poor, good])]), Mutex::default()));
    let (tx, seen) = mpsc::channel();
    let show = Show::open(&b.world, setup(&b, quick()), Box::new(Watcher(tx, true)));
    show.want(None);
    b.hub.push(cat("a"));
    let wide = |f: &Frame| films(f).first().map_or(0.0, |q| q.bounds()[2] - q.bounds()[0]);
    let first = wide(&until(&seen, |f| wide(f) > 0.0));
    let second = wide(&until(&seen, |f| wide(f) > first * 1.5));
    assert!((second / first - 3.0).abs() < 0.3, "{first} {second}");
}

#[test]
fn while_nobody_looks_the_chat_goes_on_and_then_just_stands_there() {
    let b = bench(Album::default());
    let (tx, seen) = mpsc::channel();
    let slow = json!({ "motion": { "arrive": { "ms": 4000, "alpha": 0, "x": 100 } } });
    let show = Show::open(&b.world, setup(&b, slow), Box::new(Watcher(tx, false)));
    show.want(None);
    until(&seen, |_| true);
    b.hub.push(text("a", "hello"));
    b.hub.push(text("b", "hello"));
    // One picture after a while, and nothing on it moves.
    let begin = Instant::now();
    let left = |f: &Frame| f.quads.iter().map(|q| q.bounds()[0]).fold(f32::MAX, f32::min);
    let two = until(&seen, |f| !f.quads.is_empty());
    assert!(left(&two) < 40.0 && begin.elapsed() > NAP / 2, "{} {:?}", left(&two), begin.elapsed());
    assert!(seen.recv_timeout(NAP / 2).is_err());
    b.hub.hide(&HideSel::from_json(&json!({ "id": "a" })).unwrap());
    std::thread::sleep(Duration::from_millis(200));
    show.want(None);
    let one = until(&seen, |f| !f.quads.is_empty());
    assert!(left(&one) < 40.0, "it does not come flying in: {}", left(&one));
    let high = one.quads.iter().map(|q| q.bounds()[1]).fold(f32::MAX, f32::min);
    assert!(high > 500.0, "only one of them is there: {high}");
}

#[test]
fn it_begins_anew_after_an_accident() {
    let b = bench(Album::default());
    let (tx, seen) = mpsc::channel();
    let show = Show::open(&b.world, setup(&b, quick()), Box::new(Watcher(tx, true)));
    show.want(None);
    b.hub.push(text("a", "hello"));
    let before = until(&seen, |f| !f.quads.is_empty()).quads.len();
    show.tell(|_, _| panic!("a mistake in the program (this is a test)"));
    loop {
        if matches!(seen.recv_timeout(LONG).unwrap(), Seen::Restart) {
            break;
        }
    }
    until(&seen, |f| f.quads.len() == before);
    assert_eq!(b.world.reports()[0].accidents, 1);
    // Again and again: it gives up, and nobody is hurt.
    for _ in 0..6 {
        show.tell(|_, _| panic!("a mistake in the program (this is a test)"));
        std::thread::sleep(Duration::from_millis(50));
    }
    let end = Instant::now() + LONG;
    while !b.world.reports().is_empty() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(b.world.reports().is_empty());
    show.want(None);
    b.hub.push(text("b", "again"));
}

#[test]
fn it_goes_on_when_the_clock_is_set_back() {
    let b = bench(Album::default());
    let (tx, seen) = mpsc::channel();
    let show = Show::open(&b.world, setup(&b, quick()), Box::new(Watcher(tx, true)));
    show.want(None);
    b.hub.push(text("a", "hello"));
    let one = until(&seen, |f| !f.quads.is_empty()).quads.len();
    b.world.set_back(3_600_000.0);
    b.hub.push(text("b", "hello"));
    until(&seen, |f| f.quads.len() > one);
    assert_eq!(b.world.reports()[0].accidents, 0);
}

/// As a source in OBS does it, sixty times a second.
#[test]
fn through_a_mailbox_and_after_the_graphics_device_was_lost() {
    let b = bench(Album::default());
    let mailbox = Mailbox::default();
    let show = Show::open(&b.world, setup(&b, json!({})), mailbox.screen());
    let mut frame = Frame::default();
    let mut soft = streamchat_draw::soft::Soft::new();
    let mut run = |ms: u64, soft: &mut streamchat_draw::soft::Soft| {
        let (mut fresh, end) = (0, Instant::now() + Duration::from_millis(ms));
        while Instant::now() < end {
            let taken = mailbox.take(&mut frame);
            if taken.restart {
                *soft = streamchat_draw::soft::Soft::new();
            }
            if taken.fresh {
                fresh += 1;
                soft.draw(&frame);
            } else {
                soft.load(&frame.loads);
            }
            show.want(Some(b.world.now() + 16.0));
            std::thread::sleep(Duration::from_millis(8));
        }
        fresh
    };
    run(300, &mut soft);
    b.hub.push(text("a", "hello"));
    assert!(run(1000, &mut soft) > 5, "it moves");
    let before = soft.picture().clone();
    assert!(before.pixels.iter().any(|v| *v != 0));
    assert_eq!(run(500, &mut soft), 0, "it rests");

    mailbox.lost();
    show.lost();
    soft = streamchat_draw::soft::Soft::new();
    assert!(run(500, &mut soft) > 0);
    assert!(soft.picture() == &before);
}

#[test]
fn one_picture_without_a_show() {
    let url = "https://cdn.7tv.app/emote/1/2x.webp";
    let b = bench(Album(
        Mutex::new(vec![(url, vec![Fetched::Ready { bytes: file(20, 20), poor: false }])]),
        Mutex::default(),
    ));
    let order = Still {
        design: Arc::new(Design::read(&json!({ "motion": { "arrive": { "ms": 900, "alpha": 0 } } }))),
        options: Options::default(),
        messages: vec![text("a", "hello"), cat("b")],
        emotes: Vec::new(),
        sole: false,
        size: [300, 200],
        scale: 1.0,
        patience: LONG,
    };
    let mut behind = Backdrop::new(&Ground::Colour([10, 60, 10]), order.size);
    let (picture, complete) = still(&b.world, &order, &mut behind);
    assert!(complete);
    assert_eq!(picture.len(), 300 * 200 * 4);
    assert!(picture.as_chunks::<4>().0.contains(&[200, 30, 30, 255]), "the emote is on it");
    assert!(picture.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
    assert_eq!(picture[..4], [10, 60, 10, 255]);

    // Where emotes go their own way and nothing else is to be seen, those are on it.
    for kind in ["pile", "bounce", "rise"] {
        let design = json!({ "scene": { "emotes": { "kind": kind, "alone": true, "size": 40, "secs": 9 } } });
        let emotes = vec![url.into(); 6];
        let design = Arc::new(Design::read(&design));
        let order = Still { design, messages: Vec::new(), emotes, options: Options::default(), ..order };
        let (picture, complete) = still(&b.world, &order, &mut behind);
        let red = picture.as_chunks::<4>().0.iter().filter(|p| **p == [200, 30, 30, 255]).count();
        assert!(complete && red > 1500, "{kind}: {red}");
    }
}
