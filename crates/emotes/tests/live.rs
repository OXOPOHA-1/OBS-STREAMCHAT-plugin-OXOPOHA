//! Live emote-set updates: the 7TV EventAPI and the BetterTTV socket, against a fake server.

mod common;

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use common::ws::{FakeWs, Listener, Peer};
use common::*;
use parking_lot::Mutex;
use serde_json::{Value, json};
use streamchat_core::Part;
use streamchat_core::clock::ManualClock;
use streamchat_core::services::{EmoteBook, Prefetch};
use streamchat_emotes::{EmoteFiles, Emotes};
use tempfile::TempDir;
use tokio::runtime::Handle;
use tokio::time::Instant;

const STV_EVENTS: &str = "wss://events.7tv.io/v3";
const BTTV_SOCKET: &str = "wss://sockets.betterttv.net/ws";
const START_MS: u64 = 1_800_000_000_000;
const SET1: &str = "01SET1AAAAAAAAAAAAAAAAAAAA";
const SET2: &str = "01SET2BBBBBBBBBBBBBBBBBBBB";
const SET_L: &str = "01SETLCCCCCCCCCCCCCCCCCCCC";
const USER1: &str = "01USER1DDDDDDDDDDDDDDDDDDD";
const PROFILE: &str = "01PROFILEEEEEEEEEEEEEEEEEE";

#[derive(Default)]
struct Spy(Mutex<Vec<String>>);

impl Prefetch for Spy {
    fn prefetch(&self, urls: Vec<String>, _urgent: bool) {
        self.0.lock().extend(urls);
    }
}

struct World {
    emotes: Arc<Emotes>,
    http: Arc<FakeHttp>,
    ws: Arc<FakeWs>,
    stv: Listener,
    bttv: Listener,
    spy: Arc<Spy>,
    clock: Arc<ManualClock>,
    dir: TempDir,
}

fn world() -> World {
    let dir = tempfile::Builder::new().prefix("live-").tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let http = FakeHttp::new();
    for url in [FFZ_GLOBAL, BTTV_GLOBAL, STV_GLOBAL] {
        http.route(url, Reply::Status(404));
    }
    let clock = ManualClock::new(START_MS);
    let emotes = Emotes::new(http.clone(), EmoteFiles::in_data_dir(dir.path()), Handle::current(), clock.clone());
    let spy = Arc::new(Spy::default());
    emotes.set_prefetch(spy.clone());
    let ws = FakeWs::new();
    let stv = ws.listen(STV_EVENTS);
    let bttv = ws.listen(BTTV_SOCKET);
    emotes.set_live(ws.clone());
    World { emotes, http, ws, stv, bttv, spy, clock, dir }
}

impl World {
    fn url(&self, name: &str, channel: &str) -> Option<String> {
        let parts = self.emotes.apply(vec![Part::text(name)], Some(channel));
        match parts.first() {
            Some(Part::Emote(e)) => Some(e.url.clone()),
            _ => None,
        }
    }

    fn saved(&self, file: &str) -> String {
        std::fs::read_to_string(self.dir.path().join("emotes").join(file)).unwrap_or_default()
    }

    /// A Kick channel whose 7TV set is `SET1` of `USER1`.
    async fn kick_channel(&self, emotes: &[(&str, &str)]) {
        self.http.route(&kick_stv("1"), stv_user_with(SET1, USER1, "Main set", emotes));
        self.emotes.load_kick_channel("1");
        self.emotes.wait_idle().await;
    }
}

/// Waits (in paused time) until `done` holds.
async fn until(what: &str, done: impl Fn() -> bool) {
    for _ in 0..2000 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    panic!("never happened: {what}");
}

fn hello(session: &str, heartbeat_ms: u64) -> Value {
    json!({ "op": 1, "t": 0, "d": { "heartbeat_interval": heartbeat_ms, "session_id": session, "subscription_limit": 500 } })
}

fn sub(op: u64, kind: &str, id: &str) -> Value {
    json!({ "op": op, "d": { "type": kind, "condition": { "object_id": id } } })
}

fn emote(name: &str, id: &str) -> Value {
    serde_json::from_str(&stv_emote_json(name, id)).unwrap()
}

fn dispatch(kind: &str, body: Value) -> Value {
    json!({ "op": 0, "t": 0, "d": { "type": kind, "body": body } })
}

fn resume_ack(success: bool) -> Value {
    json!({ "op": 5, "d": { "command": "RESUME", "data": { "success": success, "dispatches_replayed": 0, "subscriptions_restored": 2 } } })
}

/// The next `n` client messages, as a set (their order does not matter).
async fn next_n(peer: &mut Peer, n: usize) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for _ in 0..n {
        out.insert(peer.expect().await.to_string());
    }
    out
}

fn set_of(values: &[Value]) -> BTreeSet<String> {
    values.iter().map(Value::to_string).collect()
}

/// Connects and subscribes the Kick channel of [`World::kick_channel`].
async fn connected(w: &mut World, session: &str) -> Peer {
    let mut peer = w.stv.accept().await;
    tokio::task::yield_now().await;
    assert!(peer.pending().is_empty(), "nothing is sent before the hello");
    peer.send(hello(session, 45_000)).await;
    assert_eq!(next_n(&mut peer, 2).await, set_of(&[sub(35, "emote_set.update", SET1), sub(35, "user.update", USER1)]));
    peer
}

#[tokio::test(start_paused = true)]
async fn changes_to_a_7tv_set_apply_at_once() {
    let mut w = world();
    w.kick_channel(&[("Old", "01OLD"), ("13", "01A"), ("Ren", "01R"), ("Keep", "01K")]).await;
    assert_eq!(w.url("13", "kick:1"), Some(stv_url("01A")));
    let peer = connected(&mut w, "S1").await;

    peer.send(dispatch(
        "emote_set.update",
        json!({
            "id": SET1, "kind": 3, "actor": { "id": "01MOD", "display_name": "mod" },
            "pushed": [{ "key": "emotes", "index": 4, "value": emote("New", "01NEW") }],
            "pulled": [{ "key": "emotes", "index": 0, "old_value": { "id": "01OLD", "name": "Old" } }],
            "updated": [
                { "key": "emotes", "index": 1, "old_value": { "id": "01A", "name": "13" }, "value": emote("13", "01B") },
                { "key": "emotes", "index": 2, "old_value": { "id": "01R", "name": "Ren" }, "value": { "id": "01R", "name": "Renamed" } }
            ]
        }),
    ))
    .await;
    until("the new emote", || w.url("New", "kick:1").is_some()).await;
    assert_eq!(w.url("New", "kick:1"), Some(stv_url("01NEW")));
    assert_eq!(w.url("13", "kick:1"), Some(stv_url("01B")), "same name, new image");
    assert_eq!(w.url("Renamed", "kick:1"), Some(stv_url("01R")), "a rename keeps the image");
    assert_eq!(w.url("Ren", "kick:1"), None);
    assert_eq!(w.url("Old", "kick:1"), None);
    assert_eq!(w.url("Keep", "kick:1"), Some(stv_url("01K")));

    // The new images went to the image cache, the disk copy follows, nothing was downloaded.
    let fetched = w.spy.0.lock().clone();
    assert!(fetched.contains(&stv_url("01NEW")) && fetched.contains(&stv_url("01B")), "{fetched:?}");
    w.emotes.wait_idle().await;
    let saved = w.saved("kick_1__stv.json");
    assert!(saved.contains("Renamed") && saved.contains("01B") && !saved.contains("01OLD"), "{saved}");
    assert_eq!(w.http.count(&kick_stv("1")), 1);

    // Changes to sets nobody follows, other event types and junk change nothing.
    let other = json!({ "id": SET2, "pushed": [{ "key": "emotes", "value": emote("Keep", "01X") }] });
    peer.send(dispatch("emote_set.update", other)).await;
    peer.send(dispatch("cosmetic.create", json!({ "id": "x" }))).await;
    peer.send_raw("{not json".into()).await;
    peer.send(json!({ "op": 2, "d": { "count": 1 } })).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(w.url("Keep", "kick:1"), Some(stv_url("01K")));

    // Dropping the book closes the connection.
    let mut peer = peer;
    drop(w.emotes);
    assert!(peer.closed().await.is_empty());
}

#[tokio::test(start_paused = true)]
async fn switching_the_active_set_moves_the_subscription() {
    let mut w = world();
    w.kick_channel(&[("Old", "01OLD")]).await;
    let mut peer = connected(&mut w, "S1").await;

    w.http.route(&kick_stv("1"), stv_user_with(SET2, USER1, "Second set", &[("Fresh", "01F")]));
    // A user change that is not a set switch is ignored.
    let avatar = json!({ "id": USER1, "updated": [{ "key": "avatar_url", "old_value": "a", "value": "b" }] });
    peer.send(dispatch("user.update", avatar)).await;
    let switch = json!({ "id": USER1, "kind": 1, "updated": [{ "key": "connections", "index": 1, "nested": true,
        "value": [{ "key": "emote_set", "old_value": { "id": SET1 }, "value": { "id": SET2 } }] }] });
    peer.send(dispatch("user.update", switch)).await;

    assert_eq!(peer.expect().await, sub(36, "emote_set.update", SET1));
    assert_eq!(peer.expect().await, sub(35, "emote_set.update", SET2));
    until("the new set", || w.url("Fresh", "kick:1").is_some()).await;
    assert_eq!(w.http.count(&kick_stv("1")), 2);
    assert_eq!(w.url("Fresh", "kick:1"), Some(stv_url("01F")));
    assert_eq!(w.url("Old", "kick:1"), None);
}

#[tokio::test(start_paused = true)]
async fn a_profile_link_follows_its_active_set_live() {
    let mut w = world();
    w.http.route(&profile_url(PROFILE), stv_profile(&[("KICK", SET1)]));
    w.http.route(&set_url(SET1), stv_set_with(SET1, &[("One", "01ONE")]));
    w.http.route(&set_url(SET2), stv_set_with(SET2, &[("Two", "01TWO")]));
    w.emotes.configure(&format!("https://7tv.app/users/{PROFILE}"), true);
    w.emotes.wait_idle().await;
    let mut peer = w.stv.accept().await;
    peer.send(hello("S1", 45_000)).await;
    assert_eq!(
        next_n(&mut peer, 2).await,
        set_of(&[sub(35, "emote_set.update", SET1), sub(35, "user.update", PROFILE)])
    );

    w.http.route(&profile_url(PROFILE), stv_profile(&[("KICK", SET2)]));
    let switch = json!({ "id": PROFILE, "updated": [{ "key": "connections", "index": 0, "nested": true,
        "value": [{ "key": "emote_set", "old_value": { "id": SET1 }, "value": { "id": SET2 } }] }] });
    peer.send(dispatch("user.update", switch)).await;
    assert_eq!(peer.expect().await, sub(36, "emote_set.update", SET1));
    assert_eq!(peer.expect().await, sub(35, "emote_set.update", SET2));
    until("the new set", || w.emotes.find("Two").is_some()).await;
    assert!(w.emotes.find("One").is_none());
}

#[tokio::test(start_paused = true)]
async fn sets_no_longer_used_are_unsubscribed() {
    let mut w = world();
    w.http.route(&set_url(SET_L), stv_set_with(SET_L, &[("Linked", "01L")]));
    w.emotes.configure(SET_L, true);
    w.kick_channel(&[("Old", "01OLD")]).await;
    let mut peer = w.stv.accept().await;
    peer.send(hello("S1", 45_000)).await;
    assert_eq!(
        next_n(&mut peer, 3).await,
        set_of(&[sub(35, "emote_set.update", SET1), sub(35, "user.update", USER1), sub(35, "emote_set.update", SET_L)])
    );

    // The Kick channel is dropped.
    w.emotes.drop_kick_channel("1");
    assert_eq!(next_n(&mut peer, 2).await, set_of(&[sub(36, "emote_set.update", SET1), sub(36, "user.update", USER1)]));
    // The linked set is removed from the settings: nothing is left, the connection closes.
    w.emotes.configure("", true);
    assert_eq!(peer.closed().await, [sub(36, "emote_set.update", SET_L)]);
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert!(w.stv.try_accept().is_none(), "no connection while nothing is followed");

    // Something to follow again: a new connection and a fresh session.
    w.emotes.configure(SET_L, true);
    let mut peer = w.stv.accept().await;
    peer.send(hello("S2", 45_000)).await;
    assert_eq!(peer.expect().await, sub(35, "emote_set.update", SET_L));
}

#[tokio::test(start_paused = true)]
async fn a_dropped_connection_is_resumed() {
    let mut w = world();
    w.kick_channel(&[("Old", "01OLD")]).await;
    let peer = connected(&mut w, "S1").await;
    let lost = Instant::now();
    peer.hang_up().await;

    let mut peer = w.stv.accept().await;
    assert!(lost.elapsed() <= Duration::from_secs(1), "first retry within a second");
    peer.send(hello("S2", 45_000)).await;
    assert_eq!(peer.expect().await, json!({ "op": 34, "d": { "session_id": "S1" } }));
    peer.send(resume_ack(true)).await;
    // The subscriptions were restored: the next thing the client says is about a change.
    peer.send(dispatch(
        "emote_set.update",
        json!({ "id": SET1, "pushed": [{ "key": "emotes", "value": emote("Back", "01BACK") }] }),
    ))
    .await;
    until("the replayed change", || w.url("Back", "kick:1").is_some()).await;
    w.emotes.drop_kick_channel("1");
    assert_eq!(peer.expect().await, sub(36, "emote_set.update", SET1));
    assert_eq!(w.http.count(&kick_stv("1")), 1, "a short gap with a resumed session needs no reload");
}

#[tokio::test(start_paused = true)]
async fn a_failed_resume_or_a_long_gap_reloads_the_sets() {
    let mut w = world();
    w.kick_channel(&[("Old", "01OLD")]).await;
    let peer = connected(&mut w, "S1").await;
    peer.hang_up().await;

    // Short gap, resume refused: subscribe again and reload what may have been missed.
    let mut peer = w.stv.accept().await;
    peer.send(hello("S2", 45_000)).await;
    assert_eq!(peer.expect().await, json!({ "op": 34, "d": { "session_id": "S1" } }));
    w.http.route(&kick_stv("1"), stv_user_with(SET1, USER1, "Main set", &[("Missed", "01M")]));
    peer.send(resume_ack(false)).await;
    assert_eq!(next_n(&mut peer, 2).await, set_of(&[sub(35, "emote_set.update", SET1), sub(35, "user.update", USER1)]));
    until("the reload", || w.url("Missed", "kick:1").is_some()).await;
    assert_eq!(w.http.count(&kick_stv("1")), 2);

    // Long gap: the server is unreachable for over a minute. Even a resumed session reloads.
    let lost = Instant::now();
    w.ws.refuse(8);
    peer.hang_up().await;
    let mut peer = w.stv.accept().await;
    assert!(lost.elapsed() > Duration::from_secs(60), "{:?}", lost.elapsed());
    peer.send(hello("S3", 45_000)).await;
    assert_eq!(peer.expect().await, json!({ "op": 34, "d": { "session_id": "S2" } }));
    peer.send(resume_ack(true)).await;
    until("the reload after the gap", || w.http.count(&kick_stv("1")) == 3).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(peer.pending().is_empty(), "restored subscriptions are not repeated");
}

#[tokio::test(start_paused = true)]
async fn silence_and_reconnect_requests_end_the_connection() {
    let mut w = world();
    w.kick_channel(&[("Old", "01OLD")]).await;
    let mut peer = w.stv.accept().await;
    peer.send(hello("S1", 2_000)).await;
    next_n(&mut peer, 2).await;
    // Heartbeats keep it open.
    for count in 1..=5 {
        tokio::time::sleep(Duration::from_secs(2)).await;
        peer.send(json!({ "op": 2, "d": { "count": count } })).await;
    }
    // Three intervals of silence: the client gives up and comes back to resume.
    let silent = Instant::now();
    tokio::time::sleep(Duration::from_millis(10)).await;
    assert!(w.stv.try_accept().is_none());
    assert!(peer.closed().await.is_empty());
    let waited = silent.elapsed();
    assert!(waited >= Duration::from_secs(6) && waited < Duration::from_secs(7), "{waited:?}");
    let mut peer = w.stv.accept().await;
    peer.send(hello("S2", 2_000)).await;
    assert_eq!(peer.expect().await, json!({ "op": 34, "d": { "session_id": "S1" } }));
    peer.send(resume_ack(true)).await;

    // The server asks for a reconnect: the client comes back and resumes.
    peer.send(json!({ "op": 4, "d": {} })).await;
    assert!(peer.closed().await.is_empty());
    let mut peer = w.stv.accept().await;
    peer.send(hello("S3", 45_000)).await;
    assert_eq!(peer.expect().await, json!({ "op": 34, "d": { "session_id": "S2" } }));

    // No hello at all: given up after a while too.
    let mut quiet = w.stv.accept().await;
    drop(peer);
    let start = Instant::now();
    assert!(quiet.closed().await.is_empty());
    assert!(start.elapsed() >= Duration::from_secs(14), "{:?}", start.elapsed());
}

#[tokio::test(start_paused = true)]
async fn end_of_stream_starts_a_new_session_after_the_right_pause() {
    let mut w = world();
    w.kick_channel(&[("Old", "01OLD")]).await;
    let mut peer = connected(&mut w, "S1").await;

    // A restart: back soon, without resuming (the session is over), and reloaded.
    peer.send(json!({ "op": 7, "d": { "code": 4006, "message": "restart" } })).await;
    assert!(peer.closed().await.is_empty());
    let ended = Instant::now();
    let mut peer = connected(&mut w, "S2").await;
    assert!(ended.elapsed() <= Duration::from_secs(1));
    until("the reload", || w.http.count(&kick_stv("1")) == 2).await;

    // Maintenance: not before five minutes.
    peer.send(json!({ "op": 7, "d": { "code": 4007, "message": "maintenance" } })).await;
    assert!(peer.closed().await.is_empty());
    let ended = Instant::now();
    let _peer = connected(&mut w, "S3").await;
    let waited = ended.elapsed();
    assert!(waited >= Duration::from_secs(300) && waited <= Duration::from_secs(361), "{waited:?}");
}

#[tokio::test(start_paused = true)]
async fn betterttv_channel_emotes_change_live() {
    let mut w = world();
    w.http.route(&twitch_ffz("100"), Reply::Status(404));
    w.http.route(&twitch_stv("100"), Reply::Status(404));
    w.http.route(&twitch_bttv("100"), bttv_channel(&[("Own", "5a")], &[("Shared", "7c")]));
    w.emotes.load_twitch_channel("100");
    w.emotes.wait_idle().await;
    let mut peer = w.bttv.accept().await;
    assert_eq!(peer.expect().await, json!({ "name": "join_channel", "data": { "name": "twitch:100" } }));
    // Without a 7TV account there is nothing to follow on 7TV.
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(w.stv.try_accept().is_none());

    let event = |name: &str, data: Value| json!({ "name": name, "data": data });
    peer.send(event(
        "emote_create",
        json!({ "channel": "twitch:100", "emote": { "id": "6b", "code": "Hype", "imageType": "png" } }),
    ))
    .await;
    peer.send(event("emote_update", json!({ "channel": "twitch:100", "emote": { "id": "5a", "code": "Owned" } })))
        .await;
    peer.send(event("emote_delete", json!({ "channel": "twitch:100", "emoteId": "7c" }))).await;
    peer.send(event("emote_create", json!({ "channel": "twitch:999", "emote": { "id": "8d", "code": "Elsewhere" } })))
        .await;
    until("the deletion", || w.url("Shared", "twitch:100").is_none()).await;
    assert_eq!(w.url("Hype", "twitch:100"), Some(bttv_url("6b")));
    assert_eq!(w.url("Owned", "twitch:100"), Some(bttv_url("5a")));
    assert_eq!(w.url("Own", "twitch:100"), None);
    assert_eq!(w.url("Elsewhere", "twitch:100"), None);
    w.emotes.wait_idle().await;
    assert!(w.saved("twitch_100__bttv.json").contains("Owned"));

    // No resume on this socket: after a reconnect the channel is joined again and reloaded.
    peer.hang_up().await;
    let mut peer = w.bttv.accept().await;
    assert_eq!(peer.expect().await, json!({ "name": "join_channel", "data": { "name": "twitch:100" } }));
    until("the reload", || w.http.count(&twitch_bttv("100")) == 2).await;
}

#[tokio::test(start_paused = true)]
async fn a_download_started_before_a_live_change_does_not_undo_it() {
    let mut w = world();
    w.kick_channel(&[("Old", "01OLD")]).await;
    let peer = connected(&mut w, "S1").await;
    // A reload starts (the user touched their connections) and answers slowly with the list as
    // it was before the change below.
    let before = stv_user_with(SET1, USER1, "Main set", &[("Old", "01OLD")]);
    w.http.route(&kick_stv("1"), Reply::After(Duration::from_secs(5), Box::new(before)));
    let touch = json!({ "id": USER1, "updated": [{ "key": "connections", "index": 0, "nested": true,
        "value": [{ "key": "emote_set", "old_value": { "id": SET1 }, "value": { "id": SET1 } }] }] });
    peer.send(dispatch("user.update", touch)).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    peer.send(dispatch(
        "emote_set.update",
        json!({ "id": SET1, "pushed": [{ "key": "emotes", "value": emote("New", "01NEW") }] }),
    ))
    .await;
    until("the live change", || w.url("New", "kick:1").is_some()).await;
    tokio::time::sleep(Duration::from_secs(10)).await;
    w.emotes.wait_idle().await;
    assert_eq!(w.http.count(&kick_stv("1")), 2);
    assert_eq!(w.url("New", "kick:1"), Some(stv_url("01NEW")), "the slow answer predates the change");
    assert!(w.saved("kick_1__stv.json").contains("01NEW"));
}

#[tokio::test(start_paused = true)]
async fn a_set_unused_for_an_hour_is_unsubscribed() {
    let mut w = world();
    w.kick_channel(&[("Old", "01OLD")]).await;
    let mut peer = connected(&mut w, "S1").await;
    for _ in 0..62 {
        w.clock.advance(60_000);
        // Heartbeats keep the connection alive meanwhile.
        peer.send(json!({ "op": 2, "d": { "count": 1 } })).await;
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
    assert_eq!(
        peer.closed().await.into_iter().map(|v| v.to_string()).collect::<BTreeSet<_>>(),
        set_of(&[sub(36, "emote_set.update", SET1), sub(36, "user.update", USER1)])
    );
    // A message for the channel brings it back within a minute.
    assert_eq!(w.url("Old", "kick:1"), Some(stv_url("01OLD")));
    let mut peer = w.stv.accept().await;
    peer.send(hello("S2", 45_000)).await;
    assert_eq!(next_n(&mut peer, 2).await.len(), 2);
}

/// Connects to the real EventAPI and subscribes to a busy channel's set.
/// `cargo test -p streamchat-emotes --test live -- --ignored`
#[tokio::test]
#[ignore]
async fn live_7tv_events() {
    use streamchat_core::clock::SystemClock;
    use streamchat_core::net::{BoxFuture, NetError, WsConn, WsDial, WsEvent};
    use streamchat_net::{NetClient, NetOptions};

    /// Passes everything through and keeps a copy of what the server says.
    struct Tap(Arc<NetClient>, Arc<Mutex<Vec<String>>>);
    impl WsDial for Tap {
        fn connect<'a>(
            &'a self,
            url: &'a str,
            headers: &'a [(String, String)],
            timeout: Duration,
        ) -> BoxFuture<'a, Result<WsConn, NetError>> {
            Box::pin(async move {
                let WsConn { mut incoming, outgoing } = self.0.connect(url, headers, timeout).await?;
                let (tx, rx) = tokio::sync::mpsc::channel(64);
                let seen = self.1.clone();
                let watched = url.contains("7tv");
                tokio::spawn(async move {
                    loop {
                        let event = incoming.recv().await.unwrap_or_else(|| WsEvent::Closed(String::new()));
                        if let (WsEvent::Text(t), true) = (&event, watched) {
                            seen.lock().push(t.clone());
                        }
                        let last = matches!(event, WsEvent::Closed(_));
                        if tx.send(event).await.is_err() || last {
                            return;
                        }
                    }
                });
                Ok(WsConn { incoming: rx, outgoing })
            })
        }
    }

    let net = Arc::new(NetClient::new(NetOptions::default()));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let emotes = Emotes::new(net.clone(), EmoteFiles::default(), Handle::current(), Arc::new(SystemClock));
    emotes.set_live(Arc::new(Tap(net, seen.clone())));
    emotes.load_twitch_channel("71092938");
    let deadline = Instant::now() + Duration::from_secs(15);
    let ops = |op: u64| seen.lock().iter().filter(|t| t.contains(&format!("\"op\":{op}"))).count();
    while Instant::now() < deadline && ops(5) < 2 {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let said = seen.lock().clone();
    assert!(ops(1) >= 1, "no hello: {said:?}");
    let hello: Value = serde_json::from_str(said.iter().find(|t| t.contains("\"op\":1")).unwrap()).unwrap();
    assert!(hello["d"]["heartbeat_interval"].as_u64().unwrap() > 0);
    assert!(said.iter().any(|t| t.contains("SUBSCRIBE") && t.contains("emote_set.update")), "{said:?}");
}
