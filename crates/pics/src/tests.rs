//! Behaviour of the whole cache against a scripted HTTP client, with paused time.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, UNIX_EPOCH};

use parking_lot::Mutex;
use streamchat_core::clock::ManualClock;
use streamchat_core::net::{BoxFuture, Http, NetError, Request, Response};
use streamchat_core::services::Prefetch;
use tokio::runtime::Handle;
use tokio::time::sleep;

use crate::cache::{HOLD, HOLD_PANEL, Limits, PicEvent, PicReply, Pics};
use crate::disk::{self, key_of};
use crate::kind::{Kind, samples};

// ---------------------------------------------------------------------------------------------
// A scripted HTTP client

/// What the fake server does with one request: answer after a delay.
struct Reply {
    after: Duration,
    result: Result<Response, NetError>,
}

type Handler = Arc<dyn Fn(&Request) -> Reply + Send + Sync>;

#[derive(Default)]
struct FakeHttp {
    routes: Mutex<HashMap<String, Handler>>,
    /// Every request: (url, Range header).
    calls: Mutex<Vec<(String, Option<String>)>>,
    in_flight: AtomicUsize,
}

impl FakeHttp {
    fn route(&self, url: &str, handler: impl Fn(&Request) -> Reply + Send + Sync + 'static) {
        self.routes.lock().insert(url.to_string(), Arc::new(handler));
    }

    fn calls_to(&self, url: &str) -> usize {
        self.calls.lock().iter().filter(|(u, _)| u == url).count()
    }

    fn ranges_to(&self, url: &str) -> Vec<String> {
        self.calls.lock().iter().filter(|(u, _)| u == url).filter_map(|(_, r)| r.clone()).collect()
    }

    fn total_calls(&self) -> usize {
        self.calls.lock().len()
    }
}

impl Http for FakeHttp {
    fn send(&self, req: Request) -> BoxFuture<'_, Result<Response, NetError>> {
        Box::pin(async move {
            let range = header(&req, "range");
            self.calls.lock().push((req.url.clone(), range));
            let handler = self.routes.lock().get(&req.url).cloned();
            let reply = match handler {
                Some(h) => h(&req),
                None => now(status(&req.url, 404)),
            };
            // Counted until answered or dropped (an aborted download drops its request).
            let _flight = InFlight::start(&self.in_flight);
            sleep(reply.after).await;
            reply.result
        })
    }
}

struct InFlight<'a>(&'a AtomicUsize);

impl InFlight<'_> {
    fn start(n: &AtomicUsize) -> InFlight<'_> {
        n.fetch_add(1, Ordering::SeqCst);
        InFlight(n)
    }
}

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn header(req: &Request, name: &str) -> Option<String> {
    req.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone())
}

fn now(response: Response) -> Reply {
    Reply { after: Duration::ZERO, result: Ok(response) }
}

fn after(secs: f64, result: Result<Response, NetError>) -> Reply {
    Reply { after: Duration::from_secs_f64(secs), result }
}

/// A request that never answers (the cache's own time limit ends it).
fn hang() -> Reply {
    after(3600.0, Err(NetError::Timeout { received: false }))
}

fn status(url: &str, code: u16) -> Response {
    Response { status: code, headers: Vec::new(), body: Vec::new(), url: url.to_string() }
}

/// `200` with the body, the way Kick answers: no useful `Content-Type`.
fn body(url: &str, bytes: &[u8]) -> Response {
    Response {
        status: 200,
        headers: vec![
            ("content-type".into(), "binary/octet-stream".into()),
            ("content-length".into(), bytes.len().to_string()),
        ],
        body: bytes.to_vec(),
        url: url.to_string(),
    }
}

/// Serves `bytes` whole, or the asked-for piece as `206`.
fn piece(url: &str, bytes: &[u8], range: &str) -> Response {
    let span = range.trim_start_matches("bytes=");
    let (a, b) = span.split_once('-').unwrap();
    let (a, b): (usize, usize) = (a.parse().unwrap(), b.parse().unwrap());
    let b = b.min(bytes.len() - 1);
    Response {
        status: 206,
        headers: vec![
            ("content-range".into(), format!("bytes {a}-{b}/{}", bytes.len())),
            ("content-length".into(), (b - a + 1).to_string()),
        ],
        body: bytes[a..=b].to_vec(),
        url: url.to_string(),
    }
}

// ---------------------------------------------------------------------------------------------
// Test set-up

/// A fresh cache directory with a Cyrillic name, removed afterwards.
struct TestDir(PathBuf);

impl TestDir {
    fn new() -> TestDir {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test-data/pics");
        let dir = base.join(format!("кэш картинок {}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TestDir(dir)
    }

    fn files(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.0)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Rig {
    pics: Pics,
    http: Arc<FakeHttp>,
    events: Arc<Mutex<Vec<PicEvent>>>,
}

impl Rig {
    fn new(dir: &TestDir) -> Rig {
        Rig::with(dir, Arc::new(FakeHttp::default()), Limits::default())
    }

    fn with(dir: &TestDir, http: Arc<FakeHttp>, limits: Limits) -> Rig {
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&events);
        let clock = ManualClock::new(1_800_000_000_000);
        let pics = Pics::with_limits(
            dir.0.clone(),
            Arc::clone(&http) as Arc<dyn Http>,
            Handle::current(),
            clock,
            Box::new(move |e| sink.lock().push(e)),
            limits,
        );
        Rig { pics, http, events }
    }

    fn events(&self) -> Vec<PicEvent> {
        self.events.lock().clone()
    }

    async fn settle(&self) {
        self.pics.inner().settle().await;
    }
}

fn ready(reply: PicReply) -> crate::cache::Pic {
    match reply {
        PicReply::Ready(pic) => pic,
        other => panic!("expected an image, got {other:?}"),
    }
}

const KICK: &str = "https://files.kick.com/emotes/1/fullsize";

// ---------------------------------------------------------------------------------------------
// Tests

#[tokio::test(start_paused = true)]
async fn urls_outside_the_list_are_refused_without_a_request() {
    let dir = TestDir::new();
    let rig = Rig::new(&dir);
    for u in ["http://files.kick.com/x", "https://example.com/a.png", "not a url"] {
        assert!(matches!(rig.pics.get(u, HOLD).await, PicReply::NotAllowed), "{u}");
        assert_eq!(rig.pics.get(u, HOLD).await.status(), 400);
    }
    rig.pics.prefetch(vec!["https://example.com/a.png".into()], true);
    rig.settle().await;
    assert_eq!(rig.http.total_calls(), 0);
    rig.settle().await;
}

#[tokio::test(start_paused = true)]
async fn every_format_is_sniffed_cached_and_served_from_memory() {
    let dir = TestDir::new();
    let rig = Rig::new(&dir);
    for kind in Kind::ALL {
        let url = format!("https://files.kick.com/emotes/{}/fullsize", kind.ext());
        let bytes = samples::sized(kind, 3000);
        let served = bytes.clone();
        rig.http.route(&url, move |r| now(body(&r.url, &served)));
        let pic = ready(rig.pics.get(&url, HOLD).await);
        assert_eq!(pic.kind, kind);
        assert_eq!(pic.mime(), kind.mime());
        assert!(!pic.degraded);
        assert_eq!(pic.cache_control(), "max-age=604800");
        assert_eq!(&pic.bytes[..], &bytes[..]);
        ready(rig.pics.get(&url, HOLD).await);
        assert_eq!(rig.http.calls_to(&url), 1, "{kind:?} served again from memory");
        rig.settle().await;
        let file = disk::file_name(&key_of(&url), kind);
        assert_eq!(std::fs::read(dir.0.join(&file)).unwrap(), bytes, "{file}");
    }
    assert!(rig.events().is_empty(), "nothing was pending");
    let stats = rig.pics.stats();
    assert_eq!((stats.last10min.got, stats.disk, stats.memory), (5, 5, 5));
    // The requests ask for an unencoded image on a fresh connection, and never follow redirects
    // on their own.
    let http = Arc::new(FakeHttp::default());
    let seen = Arc::new(Mutex::new(None));
    let keep = Arc::clone(&seen);
    http.route(KICK, move |r| {
        *keep.lock() = Some(r.clone());
        now(body(&r.url, &samples::png()))
    });
    let dir2 = TestDir::new();
    let rig2 = Rig::with(&dir2, http, Limits::default());
    ready(rig2.pics.get(KICK, HOLD).await);
    let req = seen.lock().clone().unwrap();
    assert_eq!(req.redirects, 0);
    assert_eq!(header(&req, "accept-encoding").as_deref(), Some("identity"));
    assert_eq!(header(&req, "connection").as_deref(), Some("close"));
    assert!(header(&req, "accept").unwrap().starts_with("image/avif,image/webp"));
    rig.settle().await;
    rig2.settle().await;
}

#[tokio::test(start_paused = true)]
async fn a_truncated_download_is_retried_and_never_cached() {
    let dir = TestDir::new();
    let rig = Rig::new(&dir);
    let full = samples::sized(Kind::Gif, 5000);
    let cut = full[..4000].to_vec();
    let n = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&n);
    rig.http.route(KICK, move |r| {
        let first = count.fetch_add(1, Ordering::SeqCst) == 0;
        now(body(&r.url, if first { &cut } else { &full }))
    });
    let pic = ready(rig.pics.get(KICK, HOLD).await);
    assert_eq!(pic.bytes.len(), 5000);
    assert_eq!(rig.http.calls_to(KICK), 2);
    assert_eq!(rig.pics.stats().last10min.slow, 1, "a retried download counts as slow");
    rig.settle().await;
}

#[tokio::test(start_paused = true)]
async fn a_non_image_fails_for_good_and_is_not_asked_again_for_30_minutes() {
    let dir = TestDir::new();
    let rig = Rig::new(&dir);
    rig.http.route(KICK, |r| now(body(&r.url, b"<html>blocked</html>")));
    assert!(matches!(rig.pics.get(KICK, HOLD).await, PicReply::Failed { fatal: true }));
    assert_eq!(rig.events(), vec![PicEvent::Failed { u: KICK.into(), fatal: true }]);
    assert!(matches!(rig.pics.get(KICK, HOLD).await, PicReply::Failed { fatal: true }));
    assert_eq!(rig.http.calls_to(KICK), 1);
    // The second notice comes, but two seconds after the first.
    assert_eq!(rig.events().len(), 1);
    sleep(Duration::from_millis(2100)).await;
    assert_eq!(rig.events().len(), 2);
    sleep(Duration::from_secs(30 * 60)).await;
    rig.http.route(KICK, |r| now(body(&r.url, &samples::png())));
    ready(rig.pics.get(KICK, HOLD).await);
    assert_eq!(rig.http.calls_to(KICK), 2);
    assert!(rig.pics.get(KICK, HOLD).await.status() == 200);
    rig.settle().await;
}

#[tokio::test(start_paused = true)]
async fn not_found_is_fatal_after_one_request() {
    let dir = TestDir::new();
    let rig = Rig::new(&dir);
    assert!(matches!(rig.pics.get(KICK, HOLD).await, PicReply::Failed { fatal: true }));
    assert_eq!(rig.http.calls_to(KICK), 1);
    for code in [429, 416, 503] {
        let url = format!("https://files.kick.com/emotes/{code}/fullsize");
        rig.http.route(&url, move |r| now(status(&r.url, code)));
        let reply = rig.pics.get(&url, HOLD_PANEL).await;
        assert!(matches!(reply, PicReply::Failed { fatal: false }), "{code}");
        assert_eq!(reply.status(), 502);
        assert_eq!(rig.http.calls_to(&url), 6, "{code}: six tries");
    }
    rig.settle().await;
}

#[tokio::test(start_paused = true)]
async fn network_failures_are_retried_then_remembered_for_10_seconds() {
    let dir = TestDir::new();
    let rig = Rig::new(&dir);
    rig.http.route(KICK, |_| now_err(NetError::Connect("refused".into())));
    let started = tokio::time::Instant::now();
    assert!(matches!(rig.pics.get(KICK, HOLD_PANEL).await, PicReply::Failed { fatal: false }));
    assert_eq!(rig.http.calls_to(KICK), 6);
    // Pauses between tries: 0.4 + 0.8 + 1.2 + 1.6 + 2.0 seconds.
    assert_eq!(started.elapsed(), Duration::from_millis(6000));
    assert_eq!(rig.events(), vec![PicEvent::Failed { u: KICK.into(), fatal: false }]);
    assert!(matches!(rig.pics.get(KICK, HOLD).await, PicReply::Failed { fatal: false }));
    assert_eq!(rig.http.calls_to(KICK), 6, "not retried within 10 s");
    assert_eq!(rig.pics.stats().failed_now.get("files.kick.com"), Some(&1));
    sleep(Duration::from_secs(10)).await;
    rig.http.route(KICK, |r| now(body(&r.url, &samples::png())));
    ready(rig.pics.get(KICK, HOLD).await);
    rig.settle().await;
}

fn now_err(e: NetError) -> Reply {
    Reply { after: Duration::ZERO, result: Err(e) }
}

#[tokio::test(start_paused = true)]
async fn hold_then_pending_then_a_ready_event() {
    let dir = TestDir::new();
    let rig = Rig::new(&dir);
    rig.http.route(KICK, |r| after(5.0, Ok(body(&r.url, &samples::png()))));
    let started = tokio::time::Instant::now();
    let reply = rig.pics.get(KICK, HOLD).await;
    assert!(matches!(reply, PicReply::Pending));
    assert_eq!(reply.status(), 503);
    assert_eq!(started.elapsed(), HOLD);
    // A second page asking meanwhile does not produce a second download or event.
    assert!(matches!(rig.pics.get(KICK, Duration::from_secs(1)).await, PicReply::Pending));
    assert!(rig.events().is_empty());
    sleep(Duration::from_millis(1100)).await;
    assert_eq!(rig.events(), vec![PicEvent::Ready { u: KICK.into() }]);
    ready(rig.pics.get(KICK, HOLD).await);
    assert_eq!(rig.http.calls_to(KICK), 1);
    // The panel waits longer and gets the image in the same request.
    let other = "https://files.kick.com/emotes/2/fullsize";
    rig.http.route(other, |r| after(10.0, Ok(body(&r.url, &samples::webp()))));
    assert_eq!(ready(rig.pics.get(other, HOLD_PANEL).await).kind, Kind::Webp);
    assert_eq!(rig.events().len(), 1);
    rig.settle().await;
}

#[tokio::test(start_paused = true)]
async fn redirects_are_followed_only_to_allowed_hosts() {
    let dir = TestDir::new();
    let rig = Rig::new(&dir);
    let moved = "https://static-cdn.jtvnw.net/emoticons/v2/25/default/dark/2.0";
    let to = |location: &'static str| {
        move |r: &Request| {
            let mut res = status(&r.url, 302);
            res.headers.push(("location".into(), location.into()));
            now(res)
        }
    };
    rig.http.route(moved, to("/emoticons/v2/25/static/dark/2.0"));
    rig.http
        .route("https://static-cdn.jtvnw.net/emoticons/v2/25/static/dark/2.0", |r| now(body(&r.url, &samples::png())));
    ready(rig.pics.get(moved, HOLD).await);
    rig.http.route(KICK, to("https://evil.example.com/x.png"));
    assert!(matches!(rig.pics.get(KICK, HOLD).await, PicReply::Failed { fatal: true }));
    assert_eq!(rig.http.calls_to("https://evil.example.com/x.png"), 0);
    let downgrade = "https://files.kick.com/emotes/3/fullsize";
    rig.http.route(downgrade, to("http://files.kick.com/emotes/3/fullsize"));
    assert!(matches!(rig.pics.get(downgrade, HOLD).await, PicReply::Failed { fatal: true }));
    rig.settle().await;
}

#[tokio::test(start_paused = true)]
async fn too_large_is_fatal() {
    let dir = TestDir::new();
    let rig = Rig::new(&dir);
    rig.http.route(KICK, |r| {
        let mut res = body(&r.url, &samples::png());
        res.headers[1].1 = (5 * 1024 * 1024).to_string();
        now(res)
    });
    assert!(matches!(rig.pics.get(KICK, HOLD).await, PicReply::Failed { fatal: true }));
    let other = "https://files.kick.com/emotes/2/fullsize";
    rig.http.route(other, |_| now_err(NetError::TooLarge));
    assert!(matches!(rig.pics.get(other, HOLD).await, PicReply::Failed { fatal: true }));
    rig.settle().await;
}

/// A throttled host: whole-file requests time out after data started arriving; pieces pass.
fn throttled(bytes: Vec<u8>, max_piece: usize) -> impl Fn(&Request) -> Reply + Send + Sync {
    move |r| match header(r, "range") {
        None => after(11.0, Err(NetError::Timeout { received: true })),
        Some(range) => {
            let res = piece(&r.url, &bytes, &range);
            if res.body.len() > max_piece {
                after(7.0, Err(NetError::Timeout { received: true }))
            } else {
                after(0.2, Ok(res))
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_stalling_host_is_resumed_in_parallel_pieces() {
    let dir = TestDir::new();
    let rig = Rig::new(&dir);
    let bytes = samples::sized(Kind::Png, 100_000);
    rig.http.route(KICK, throttled(bytes.clone(), 16 * 1024));
    let pic = ready(rig.pics.get(KICK, HOLD_PANEL).await);
    assert_eq!(&pic.bytes[..], &bytes[..]);
    let ranges = rig.http.ranges_to(KICK);
    assert_eq!(ranges.first().map(String::as_str), Some("bytes=0-16383"), "a first piece learns the size");
    // 16 KiB probe, then pieces of 90 % of that.
    assert_eq!(ranges.len(), 1 + (100_000usize - 16384).div_ceil(14745));
    assert!(ranges.contains(&"bytes=16384-31128".to_string()), "{ranges:?}");
    assert_eq!(rig.pics.stats().last10min.slow, 1);
    assert!(rig.http.in_flight.load(Ordering::SeqCst) == 0);
    rig.settle().await;
}

#[tokio::test(start_paused = true)]
async fn a_cut_transfer_resumes_from_where_it_stopped_and_splits_slow_pieces() {
    let dir = TestDir::new();
    let rig = Rig::new(&dir);
    let bytes = samples::sized(Kind::Avif, 200_000);
    let served = bytes.clone();
    rig.http.route(KICK, move |r| match header(r, "range") {
        // The whole file is announced but only the first 60 000 bytes arrive.
        None => {
            let mut res = body(&r.url, &served[..60_000]);
            res.headers[1].1 = served.len().to_string();
            now(res)
        }
        // Pieces above 30 000 bytes stall.
        Some(range) => {
            let res = piece(&r.url, &served, &range);
            if res.body.len() > 30_000 { after(7.0, Err(NetError::Timeout { received: true })) } else { now(res) }
        }
    });
    let pic = ready(rig.pics.get(KICK, HOLD_PANEL).await);
    assert_eq!(&pic.bytes[..], &bytes[..]);
    let ranges = rig.http.ranges_to(KICK);
    assert!(ranges.contains(&"bytes=60000-113999".to_string()), "{ranges:?}");
    assert!(ranges.contains(&"bytes=60000-86999".to_string()), "split in halves: {ranges:?}");
    rig.settle().await;
}

#[tokio::test(start_paused = true)]
async fn a_host_that_ignores_ranges_is_remembered() {
    let dir = TestDir::new();
    let rig = Rig::new(&dir);
    let bytes = samples::png();
    rig.http.route(KICK, move |r| match header(r, "range") {
        None => after(11.0, Err(NetError::Timeout { received: true })),
        Some(_) => now(body(&r.url, &bytes)),
    });
    assert!(matches!(rig.pics.get(KICK, HOLD).await, PicReply::Pending));
    rig.settle().await;
    assert_eq!(rig.events(), vec![PicEvent::Failed { u: KICK.into(), fatal: false }]);
    assert_eq!(rig.http.ranges_to(KICK).len(), 1, "ranges are not tried again on that host");
    assert!(rig.http.calls_to(KICK) > 2);
    rig.settle().await;
}

const SEVEN: &str = "https://cdn.7tv.app/emote/01ABC/2x.webp";
const SEVEN_AVIF: &str = "https://cdn.7tv.app/emote/01ABC/2x.avif";
const SEVEN_1X: &str = "https://cdn.7tv.app/emote/01ABC/1x.avif";
const SEVEN_STILL: &str = "https://cdn.7tv.app/emote/01ABC/2x_static.avif";

#[tokio::test(start_paused = true)]
async fn a_7tv_stand_in_is_shown_then_upgraded() {
    let dir = TestDir::new();
    let rig = Rig::new(&dir);
    rig.http.route(SEVEN, |_| hang());
    rig.http.route(SEVEN_AVIF, |r| now(status(&r.url, 500)));
    let small = samples::avif();
    let lite = small.clone();
    rig.http.route(SEVEN_1X, move |r| now(body(&r.url, &lite)));
    let pic = ready(rig.pics.get(SEVEN, HOLD_PANEL).await);
    assert!(pic.degraded);
    assert_eq!(pic.cache_control(), "no-store");
    assert_eq!(&pic.bytes[..], &small[..]);
    assert_eq!(rig.pics.stats().capped, vec!["cdn.7tv.app".to_string()], "the stall marks the host");
    rig.settle().await;
    let key = key_of(SEVEN);
    assert_eq!(dir.files(), vec![format!("{key}-lite.avif")]);
    // The upgrade tried the real file and its AVIF at once, failed, and waits two minutes.
    let tries = rig.http.calls_to(SEVEN);
    assert_eq!(tries, 2);
    assert_eq!(rig.pics.inner().in_memory(SEVEN), Some(true));
    let real = samples::sized(Kind::Webp, 40_000);
    let served = real.clone();
    rig.http.route(SEVEN, move |r| now(body(&r.url, &served)));
    sleep(Duration::from_secs(119)).await;
    assert_eq!(rig.http.calls_to(SEVEN), tries);
    sleep(Duration::from_secs(2)).await;
    rig.settle().await;
    assert_eq!(rig.events(), vec![PicEvent::Upgraded { u: SEVEN.into() }]);
    assert_eq!(rig.pics.inner().in_memory(SEVEN), Some(false));
    assert_eq!(dir.files(), vec![format!("{key}.webp")]);
    let pic = ready(rig.pics.get(SEVEN, HOLD).await);
    assert!(!pic.degraded);
    assert_eq!(&pic.bytes[..], &real[..]);
    assert!(rig.pics.stats().capped.is_empty(), "a large file passed: the host is no longer capped");
    rig.settle().await;
}

#[tokio::test(start_paused = true)]
async fn on_a_capped_host_the_real_file_races_a_still_frame() {
    let dir = TestDir::new();
    let rig = Rig::new(&dir);
    // First emote: the stall marks the host as cutting large files.
    rig.http.route("https://cdn.7tv.app/emote/FIRST/1x.webp", |_| hang());
    rig.http.route("https://cdn.7tv.app/emote/FIRST/1x.avif", |_| hang());
    rig.http.route("https://cdn.7tv.app/emote/FIRST/1x_static.avif", |r| now(body(&r.url, &samples::avif())));
    let pic = ready(rig.pics.get("https://cdn.7tv.app/emote/FIRST/1x.webp", HOLD_PANEL).await);
    assert!(pic.degraded);
    assert_eq!(rig.pics.stats().capped.len(), 1);
    // Second emote: the still arrives at once, the real file a second later.
    rig.http.route(SEVEN_STILL, |r| now(body(&r.url, &samples::avif())));
    rig.http.route(SEVEN, |r| after(1.0, Ok(body(&r.url, &samples::sized(Kind::Webp, 2000)))));
    let started = tokio::time::Instant::now();
    let pic = ready(rig.pics.get(SEVEN, HOLD).await);
    assert!(pic.degraded);
    assert!(started.elapsed() < Duration::from_millis(10), "the still is shown at once");
    sleep(Duration::from_millis(1100)).await;
    rig.settle().await;
    assert!(rig.events().contains(&PicEvent::Upgraded { u: SEVEN.into() }));
    assert!(!ready(rig.pics.get(SEVEN, HOLD).await).degraded);
    assert_eq!(rig.http.calls_to(SEVEN_AVIF), 0, "no heavier variant was needed");
    rig.settle().await;
}

#[tokio::test(start_paused = true)]
async fn an_emote_that_is_gone_gets_no_stand_in() {
    let dir = TestDir::new();
    let rig = Rig::new(&dir);
    rig.http.route(SEVEN_1X, |r| now(body(&r.url, &samples::avif())));
    assert!(matches!(rig.pics.get(SEVEN, HOLD).await, PicReply::Failed { fatal: true }));
    assert_eq!(rig.http.calls_to(SEVEN_1X), 0);
    rig.settle().await;
}

fn write_file(dir: &Path, name: &str, bytes: &[u8], mtime_ms: u64) {
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    let when = UNIX_EPOCH + Duration::from_millis(mtime_ms);
    std::fs::File::options().write(true).open(&path).unwrap().set_modified(when).unwrap();
}

#[tokio::test(start_paused = true)]
async fn above_the_limit_the_longest_unused_files_go_first() {
    let dir = TestDir::new();
    let png = samples::sized(Kind::Png, 1000);
    let keys: Vec<String> = (0..5).map(|i| key_of(&format!("https://files.kick.com/emotes/{i}/fullsize"))).collect();
    // Written out of order: file 3 is the oldest, then 1, 4, 0, 2.
    for (i, age) in [(0, 4), (1, 2), (2, 5), (3, 1), (4, 3)] {
        write_file(&dir.0, &format!("{}.png", keys[i]), &png, 1_700_000_000_000 + age * 1000);
    }
    let limits = Limits { mem_max: 1 << 20, disk_max: 3500, disk_keep: 2700 };
    let rig = Rig::with(&dir, Arc::new(FakeHttp::default()), limits);
    rig.settle().await;
    ready(rig.pics.get("https://files.kick.com/emotes/0/fullsize", HOLD).await);
    rig.settle().await;
    let left = rig.pics.inner().disk_files();
    assert_eq!(left, vec![format!("{}.png", keys[0]), format!("{}.png", keys[2])]);
    assert_eq!(dir.files(), left);
    // File 0 was just used; a new download pushes the total over again and file 2 goes.
    let new = "https://files.kick.com/emotes/new/fullsize";
    rig.http.route(new, |r| now(body(&r.url, &samples::sized(Kind::Png, 1600))));
    ready(rig.pics.get(new, HOLD).await);
    rig.settle().await;
    let mut want = vec![format!("{}.png", keys[0]), format!("{}.png", key_of(new))];
    want.sort();
    assert_eq!(dir.files(), want);
    assert_eq!(rig.pics.stats().disk, 2);
    rig.settle().await;
}

#[tokio::test(start_paused = true)]
async fn a_restart_finds_the_cache_and_ignores_foreign_or_broken_files() {
    let dir = TestDir::new();
    let real = samples::sized(Kind::Gif, 2000);
    {
        let rig = Rig::new(&dir);
        let served = real.clone();
        rig.http.route(KICK, move |r| now(body(&r.url, &served)));
        ready(rig.pics.get(KICK, HOLD).await);
        rig.http.route(SEVEN, |_| now_err(NetError::Connect("reset".into())));
        rig.http.route(SEVEN_1X, |r| now(body(&r.url, &samples::avif())));
        assert!(ready(rig.pics.get(SEVEN, HOLD_PANEL).await).degraded);
        rig.settle().await;
    }
    let broken = "https://files.kick.com/emotes/broken/fullsize";
    let broken_file = format!("{}.png", key_of(broken));
    write_file(&dir.0, &broken_file, b"\x89PNG\r\n\x1a\nnot really", 1_700_000_000_000);
    write_file(&dir.0, "notes.txt", b"hello", 1_700_000_000_000);
    write_file(&dir.0, &format!("{}.png.77-0.tmp", key_of(broken)), b"partial", 1_700_000_000_000);
    std::fs::create_dir(dir.0.join(format!("{}.gif", key_of("dir")))).unwrap();

    let http = Arc::new(FakeHttp::default());
    http.route(broken, |r| now(status(&r.url, 500)));
    http.route(SEVEN, |_| hang());
    http.route(SEVEN_AVIF, |_| hang());
    let rig = Rig::with(&dir, Arc::clone(&http), Limits::default());
    let pic = ready(rig.pics.get(KICK, HOLD).await);
    assert_eq!(&pic.bytes[..], &real[..]);
    assert_eq!(http.calls_to(KICK), 0, "read from disk");
    // Last time's stand-in shows at once, and the real image is fetched in the background.
    assert!(ready(rig.pics.get(SEVEN, HOLD).await).degraded);
    sleep(Duration::from_millis(10)).await;
    assert_eq!(http.calls_to(SEVEN), 1);
    // A broken file is dropped and the image downloaded again.
    assert!(matches!(rig.pics.get(broken, HOLD_PANEL).await, PicReply::Failed { fatal: false }));
    rig.settle().await;
    let files = dir.files();
    assert!(!files.contains(&broken_file), "{files:?}");
    assert!(!files.iter().any(|f| f.ends_with(".tmp")), "{files:?}");
    assert!(files.contains(&"notes.txt".to_string()));
    assert!(files.contains(&format!("{}.gif", key_of("dir"))));
    rig.settle().await;
}

#[tokio::test(start_paused = true)]
async fn background_downloads_wait_a_minute_and_yield_to_urgent_ones() {
    let dir = TestDir::new();
    let rig = Rig::new(&dir);
    let slow = |r: &Request| after(10.0, Ok(body(&r.url, &samples::png())));
    let low: Vec<String> = (0..5).map(|i| format!("https://cdn.betterttv.net/emote/{i}/2x")).collect();
    for u in &low {
        rig.http.route(u, slow);
    }
    rig.pics.prefetch(low.clone(), false);
    sleep(Duration::from_secs(1)).await;
    assert_eq!(rig.pics.inner().running(), 0, "background work waits");
    rig.http.route(KICK, slow);
    rig.pics.prefetch(vec![KICK.into()], true);
    sleep(Duration::from_millis(10)).await;
    assert_eq!(rig.pics.inner().running(), 1, "urgent work does not");
    // An urgent request promotes a queued background download.
    assert!(matches!(rig.pics.get(&low[4], Duration::from_millis(1)).await, PicReply::Pending));
    assert_eq!(rig.pics.inner().running(), 2);
    sleep(Duration::from_secs(60)).await;
    assert_eq!(rig.pics.inner().running(), 2, "two background slots");
    assert_eq!(rig.pics.stats().queued, 2);
    rig.settle().await;
    assert_eq!(rig.pics.stats().disk, 6);
    rig.settle().await;
}

#[tokio::test(start_paused = true)]
async fn one_host_gets_at_most_four_downloads() {
    let dir = TestDir::new();
    let rig = Rig::new(&dir);
    let urls: Vec<String> = (0..7).map(|i| format!("https://cdn.frankerfacez.com/emote/{i}/2")).collect();
    for u in &urls {
        rig.http.route(u, |r| after(5.0, Ok(body(&r.url, &samples::png()))));
    }
    rig.http.route(KICK, |r| after(5.0, Ok(body(&r.url, &samples::png()))));
    let mut all = urls.clone();
    all.push(KICK.into());
    rig.pics.prefetch(all, true);
    sleep(Duration::from_millis(10)).await;
    assert_eq!(rig.http.in_flight.load(Ordering::SeqCst), 5);
    rig.settle().await;
    assert_eq!(rig.pics.stats().disk, 8);
    rig.settle().await;
}

#[tokio::test(start_paused = true)]
async fn memory_is_bounded_and_the_disk_fills_in() {
    let dir = TestDir::new();
    let limits = Limits { mem_max: 2500, ..Limits::default() };
    let rig = Rig::with(&dir, Arc::new(FakeHttp::default()), limits);
    let a = "https://files.kick.com/emotes/a/fullsize";
    let b = "https://files.kick.com/emotes/b/fullsize";
    rig.http.route(a, |r| now(body(&r.url, &samples::sized(Kind::Png, 2000))));
    rig.http.route(b, |r| now(body(&r.url, &samples::sized(Kind::Png, 2000))));
    ready(rig.pics.get(a, HOLD).await);
    ready(rig.pics.get(b, HOLD).await);
    rig.settle().await;
    assert_eq!(rig.pics.inner().in_memory(a), None);
    ready(rig.pics.get(a, HOLD).await);
    assert_eq!(rig.http.calls_to(a), 1);
    assert_eq!(rig.pics.inner().in_memory(b), None);
    rig.settle().await;
}

#[tokio::test(start_paused = true)]
async fn stop_ends_every_download_and_timer() {
    let dir = TestDir::new();
    let rig = Rig::new(&dir);
    rig.http.route(KICK, |r| after(30.0, Ok(body(&r.url, &samples::png()))));
    assert!(matches!(rig.pics.get(KICK, HOLD).await, PicReply::Pending));
    rig.pics.prefetch(vec!["https://cdn.betterttv.net/emote/1/2x".into()], false);
    assert_eq!(rig.http.in_flight.load(Ordering::SeqCst), 1);
    rig.pics.stop();
    sleep(Duration::from_millis(1)).await;
    assert_eq!(rig.http.in_flight.load(Ordering::SeqCst), 0, "the running request was dropped");
    // Nothing starts any more: not the pending answer's event, not the background queue.
    rig.pics.prefetch(vec!["https://cdn.betterttv.net/emote/2/2x".into()], true);
    sleep(Duration::from_secs(120)).await;
    assert_eq!(rig.http.total_calls(), 1);
    assert!(rig.events().is_empty());
    assert!(matches!(rig.pics.get(KICK, HOLD).await, PicReply::Pending));
    assert!(dir.files().is_empty());
}

#[tokio::test(start_paused = true)]
async fn the_hold_also_covers_a_slow_start_up_scan() {
    let dir = TestDir::new();
    let rig = Rig::new(&dir);
    // Any answer comes after the real scan.
    let other = "https://files.kick.com/emotes/other/fullsize";
    assert!(matches!(rig.pics.get(other, HOLD_PANEL).await, PicReply::Failed { fatal: true }));
    rig.http.route(KICK, |r| now(body(&r.url, &samples::png())));
    // As if the directory scan were still running.
    rig.pics.inner().scan_pending(true);
    let started = tokio::time::Instant::now();
    let reply = rig.pics.get(KICK, HOLD).await;
    assert!(matches!(reply, PicReply::Pending), "{reply:?}");
    assert_eq!(started.elapsed(), HOLD);
    assert_eq!(rig.events().len(), 1, "only the notice about the other image");
    rig.pics.inner().scan_pending(false);
    sleep(Duration::from_millis(10)).await;
    assert_eq!(rig.events().last(), Some(&PicEvent::Ready { u: KICK.into() }));
    assert!(!ready(rig.pics.get(KICK, HOLD).await).degraded);
    assert_eq!(rig.http.calls_to(KICK), 1);
    rig.settle().await;
}

#[tokio::test(start_paused = true)]
async fn an_oversized_file_in_the_cache_is_never_loaded() {
    let dir = TestDir::new();
    // A valid image, only too large to be one the cache wrote.
    let huge = samples::sized(Kind::Png, 4 * 1024 * 1024 + 100);
    assert!(crate::kind::intact(&huge, Kind::Png) && huge.len() > 4 * 1024 * 1024);
    write_file(&dir.0, &format!("{}.png", key_of(KICK)), &huge, 1_700_000_000_000);
    let rig = Rig::new(&dir);
    rig.settle().await;
    assert_eq!(rig.pics.stats().disk, 0, "not listed");
    let small = samples::sized(Kind::Png, 1000);
    let served = small.clone();
    rig.http.route(KICK, move |r| now(body(&r.url, &served)));
    assert_eq!(&ready(rig.pics.get(KICK, HOLD).await).bytes[..], &small[..]);
    assert_eq!(rig.http.calls_to(KICK), 1, "downloaded instead");
    rig.settle().await;
    assert_eq!(std::fs::read(dir.0.join(format!("{}.png", key_of(KICK)))).unwrap(), small, "and replaced");
    // A file that grew past the limit after the scan is refused when read.
    let path = dir.0.join(format!("{}.png", key_of(KICK)));
    let rig = Rig::new(&dir);
    rig.settle().await;
    std::fs::write(&path, &huge).unwrap();
    rig.http.route(KICK, |r| now(status(&r.url, 500)));
    assert!(matches!(rig.pics.get(KICK, HOLD_PANEL).await, PicReply::Failed { fatal: false }));
    rig.settle().await;
}

#[test]
fn wire_formats() {
    let ev = |e: PicEvent| serde_json::to_string(&e).unwrap();
    assert_eq!(ev(PicEvent::Ready { u: "x".into() }), r#"{"u":"x","ok":true}"#);
    assert_eq!(ev(PicEvent::Upgraded { u: "x".into() }), r#"{"u":"x","ok":true,"upgraded":true}"#);
    assert_eq!(ev(PicEvent::Failed { u: "x".into(), fatal: false }), r#"{"u":"x","ok":false,"fatal":false}"#);
    let stats = crate::cache::PicStats {
        last10min: Default::default(),
        disk: 1,
        disk_mb: 2,
        memory: 3,
        memory_mb: 4,
        loading: 5,
        queued: 6,
        upgrades: 7,
        failed_now: [("cdn.7tv.app".to_string(), 1)].into_iter().collect(),
        capped: vec!["cdn.7tv.app".into()],
    };
    assert_eq!(
        serde_json::to_value(&stats).unwrap(),
        serde_json::json!({
            "last10min": {"got": 0, "slow": 0, "failed": 0, "degraded": 0},
            "disk": 1, "diskMB": 2, "memory": 3, "memoryMB": 4,
            "loading": 5, "queued": 6, "upgrades": 7,
            "failedNow": {"cdn.7tv.app": 1}, "capped": ["cdn.7tv.app"]
        })
    );
    crate::register_locales();
}
