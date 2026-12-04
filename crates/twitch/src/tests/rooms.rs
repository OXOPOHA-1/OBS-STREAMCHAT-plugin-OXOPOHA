//! The room directory against a fake HTTP client and a manual clock, on tokio's paused time.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::{Value, json};
use streamchat_core::clock::ManualClock;
use streamchat_core::net::{BoxFuture, Http, NetError, NoRoute, Request, Response};
use streamchat_core::services::{NoEmotes, NoPrefetch, NoRawLog};
use streamchat_core::store::{MemStore, Store};
use streamchat_core::{Hub, Services};

use crate::rooms::{FAILURE_FOR_MS, FRESH_FOR_MS, MISS_FOR_MS, RoomDirectory, RoomInfo, STORE_DOC};

pub const FFZ: &str = "https://api.frankerfacez.com/v1/_room/id/";
pub const BTTV: &str = "https://api.betterttv.net/3/cached/users/twitch/";
pub const AVATAR: &str = "https://static-cdn.jtvnw.net/jtv_user_pictures/abc-profile_image-300x300.png";

/// `None`: the request never gets an answer.
type Answer = Option<Result<(u16, String), NetError>>;

/// Answers by URL; counts requests. An unknown URL is a 404, a `None` answer never arrives.
#[derive(Default)]
pub struct FakeHttp {
    answers: Mutex<HashMap<String, Answer>>,
    pub hits: Mutex<Vec<String>>,
}

impl FakeHttp {
    pub fn answer(&self, url: &str, status: u16, body: Value) {
        self.answers.lock().insert(url.to_string(), Some(Ok((status, body.to_string()))));
    }
    pub fn fail(&self, url: &str) {
        self.answers.lock().insert(url.to_string(), Some(Err(NetError::Connect("down".into()))));
    }
    pub fn hang(&self, url: &str) {
        self.answers.lock().insert(url.to_string(), None);
    }
    pub fn count(&self) -> usize {
        self.hits.lock().len()
    }
    /// Serves a room the way the live services do.
    pub fn room(&self, id: &str, login: &str, display: &str, avatar: &str) {
        self.answer(
            &format!("{FFZ}{id}"),
            200,
            json!({"room": {"id": login, "display_name": display, "twitch_id": 1}}),
        );
        self.answer(&format!("{BTTV}{id}"), 200, json!({"id": "x", "avatar": avatar, "channelEmotes": []}));
    }
}

impl Http for FakeHttp {
    fn send(&self, req: Request) -> BoxFuture<'_, Result<Response, NetError>> {
        Box::pin(async move {
            self.hits.lock().push(req.url.clone());
            let answer = self.answers.lock().get(&req.url).cloned();
            match answer {
                None => {
                    Ok(Response { status: 404, body: br#"{"message":"not found"}"#.to_vec(), ..Default::default() })
                }
                Some(None) => std::future::pending().await,
                Some(Some(Err(e))) => Err(e),
                Some(Some(Ok((status, body)))) => {
                    Ok(Response { status, body: body.into_bytes(), ..Default::default() })
                }
            }
        })
    }
}

pub struct Setup {
    pub http: Arc<FakeHttp>,
    pub store: Arc<MemStore>,
    pub clock: Arc<ManualClock>,
    pub services: Services,
}

pub fn setup() -> Setup {
    let clock = ManualClock::new(10_000_000_000);
    let http = Arc::new(FakeHttp::default());
    let store = Arc::new(MemStore::new());
    let rt = tokio::runtime::Handle::current();
    let services = Services {
        hub: Hub::new(rt.clone(), clock.clone()),
        http: http.clone(),
        ws: Arc::new(NoWs),
        emotes: Arc::new(NoEmotes),
        pics: Arc::new(NoPrefetch),
        store: store.clone(),
        clock: clock.clone(),
        route: Arc::new(NoRoute),
        rawlog: Arc::new(NoRawLog),
        rt,
    };
    Setup { http, store, clock, services }
}

struct NoWs;

impl streamchat_core::net::WsDial for NoWs {
    fn connect<'a>(
        &'a self,
        _: &'a str,
        _: &'a [(String, String)],
        _: Duration,
    ) -> BoxFuture<'a, Result<streamchat_core::net::WsConn, NetError>> {
        Box::pin(async { Err(NetError::Connect("no sockets in this test".into())) })
    }
}

pub async fn settle() {
    for _ in 0..32 {
        tokio::task::yield_now().await;
    }
}

fn info(name: &str) -> RoomInfo {
    RoomInfo { name: Some(name.into()), avatar: Some(AVATAR.into()) }
}

#[tokio::test(start_paused = true)]
async fn first_lookup_answers_nothing_then_the_cache_answers_without_requests() {
    let s = setup();
    s.http.room("42", "partner", "Partner", AVATAR);
    let dir = RoomDirectory::new(&s.services);

    assert_eq!(dir.lookup("42"), None, "a lookup never waits");
    assert_eq!(dir.lookup("42"), None, "still in flight");
    settle().await;
    assert_eq!(*s.http.hits.lock(), [format!("{FFZ}42"), format!("{BTTV}42")], "one lookup, two services");

    assert_eq!(dir.lookup("42"), Some(info("Partner")));
    assert_eq!(dir.lookup("42"), Some(info("Partner")));
    assert_eq!(s.http.count(), 2);
}

#[tokio::test(start_paused = true)]
async fn the_login_stands_in_for_a_missing_display_name() {
    let s = setup();
    s.http.answer(&format!("{FFZ}7"), 200, json!({"room": {"id": "login_only", "display_name": " "}}));
    let dir = RoomDirectory::new(&s.services);
    dir.lookup("7");
    settle().await;
    assert_eq!(dir.lookup("7"), Some(RoomInfo { name: Some("login_only".into()), avatar: None }));
}

#[tokio::test(start_paused = true)]
async fn unknown_rooms_are_remembered_for_an_hour() {
    let s = setup();
    let dir = RoomDirectory::new(&s.services);
    assert_eq!(dir.lookup("99"), None);
    settle().await;
    assert_eq!(s.http.count(), 2);

    s.clock.advance(MISS_FOR_MS - 1);
    assert_eq!(dir.lookup("99"), None);
    settle().await;
    assert_eq!(s.http.count(), 2, "the miss is remembered");

    s.clock.advance(2);
    assert_eq!(dir.lookup("99"), None);
    settle().await;
    assert_eq!(s.http.count(), 4, "after an hour it is asked again");
    // The channel appeared in the meantime.
    s.http.room("99", "late", "Late", AVATAR);
    s.clock.advance(MISS_FOR_MS + 1);
    dir.lookup("99");
    settle().await;
    assert_eq!(dir.lookup("99").and_then(|i| i.name).as_deref(), Some("Late"));
    assert!(s.store.load(STORE_DOC).is_some());
}

#[tokio::test(start_paused = true)]
async fn a_result_expires_after_a_week_and_is_served_while_it_refreshes() {
    let s = setup();
    s.http.room("42", "partner", "Old Name", AVATAR);
    let dir = RoomDirectory::new(&s.services);
    dir.lookup("42");
    settle().await;
    assert_eq!(s.http.count(), 2);

    s.clock.advance(FRESH_FOR_MS - 1);
    assert_eq!(dir.lookup("42"), Some(info("Old Name")));
    settle().await;
    assert_eq!(s.http.count(), 2, "still fresh");

    s.http.room("42", "partner", "New Name", AVATAR);
    s.clock.advance(2);
    assert_eq!(dir.lookup("42"), Some(info("Old Name")), "the stale answer is better than none");
    settle().await;
    assert_eq!(s.http.count(), 4);
    assert_eq!(dir.lookup("42"), Some(info("New Name")));
}

#[tokio::test(start_paused = true)]
async fn a_failed_refresh_keeps_the_old_answer_and_retries_soon() {
    let s = setup();
    s.http.room("42", "partner", "Partner", AVATAR);
    let dir = RoomDirectory::new(&s.services);
    dir.lookup("42");
    settle().await;
    s.clock.advance(FRESH_FOR_MS + 1);
    s.http.fail(&format!("{FFZ}42"));
    s.http.fail(&format!("{BTTV}42"));
    dir.lookup("42");
    settle().await;
    assert_eq!(s.http.count(), 4);
    assert_eq!(dir.lookup("42"), Some(info("Partner")));
    settle().await;
    assert_eq!(s.http.count(), 4, "not again at once");
    s.clock.advance(FAILURE_FOR_MS + 1);
    dir.lookup("42");
    settle().await;
    assert_eq!(s.http.count(), 6);
}

#[tokio::test(start_paused = true)]
async fn only_twitch_image_addresses_are_accepted() {
    let s = setup();
    let cases = [
        ("1", "https://evil.example/a.png", None),
        ("2", "http://static-cdn.jtvnw.net/a.png", None),
        ("3", "https://static-cdn.jtvnw.net.evil.example/a.png", None),
        ("4", "https://static-cdn.jtvnw.net/", None),
        ("5", "https://static-cdn.jtvnw.net/a b.png", None),
        ("6", AVATAR, Some(AVATAR)),
    ];
    let dir = RoomDirectory::new(&s.services);
    for (id, avatar, _) in cases {
        s.http.room(id, "x", "Name", avatar);
        dir.lookup(id);
    }
    settle().await;
    for (id, _, want) in cases {
        let got = dir.lookup(id).expect("the name is still known");
        assert_eq!(got.avatar.as_deref(), want, "room {id}");
        assert_eq!(got.name.as_deref(), Some("Name"));
    }
}

#[tokio::test(start_paused = true)]
async fn store_round_trip_and_distrust_of_the_file() {
    let s = setup();
    s.http.room("42", "partner", "Partner", AVATAR);
    let dir = RoomDirectory::new(&s.services);
    dir.lookup("42");
    settle().await;
    let doc = s.store.load(STORE_DOC).expect("saved");
    assert_eq!(doc["rooms"]["42"]["name"], "Partner");
    assert_eq!(doc["rooms"]["42"]["avatar"], AVATAR);
    assert_eq!(doc["rooms"]["42"]["at"], 10_000_000_000u64);

    // A second directory (after a restart) answers from the store without asking.
    let again = RoomDirectory::new(&s.services);
    assert_eq!(again.lookup("42"), Some(info("Partner")));
    settle().await;
    assert_eq!(s.http.count(), 2);

    // A document edited by hand: bad avatar host, junk entries, a room id that is not a number.
    s.store.save(
        STORE_DOC,
        &json!({"rooms": {
            "5": {"name": "Five", "avatar": "https://evil.example/x.png", "at": 10_000_000_000u64},
            "6": {"name": "Six"},
            "x/../y": {"name": "Bad", "at": 1},
            "7": "junk"}}),
    );
    let loaded = RoomDirectory::new(&s.services);
    assert_eq!(loaded.lookup("5"), Some(RoomInfo { name: Some("Five".into()), avatar: None }));
    assert_eq!(loaded.lookup("6"), None);
    assert_eq!(loaded.lookup("x/../y"), None);
    settle().await;
    assert!(s.http.hits.lock().iter().all(|u| !u.contains("../")), "{:?}", s.http.hits.lock());
}

#[tokio::test(start_paused = true)]
async fn two_directories_do_not_overwrite_each_others_rooms() {
    let s = setup();
    s.http.room("1", "a", "Alpha", AVATAR);
    s.http.room("2", "b", "Beta", AVATAR);
    let (a, b) = (RoomDirectory::new(&s.services), RoomDirectory::new(&s.services));
    a.lookup("1");
    settle().await;
    b.lookup("2");
    settle().await;
    let doc = s.store.load(STORE_DOC).unwrap();
    assert_eq!((doc["rooms"]["1"]["name"].as_str(), doc["rooms"]["2"]["name"].as_str()), (Some("Alpha"), Some("Beta")));
}

#[tokio::test(start_paused = true)]
async fn a_service_that_never_answers_ends_by_timeout_and_is_retried_later() {
    let s = setup();
    s.http.hang(&format!("{FFZ}42"));
    s.http.hang(&format!("{BTTV}42"));
    let dir = RoomDirectory::new(&s.services);
    assert_eq!(dir.lookup("42"), None);
    settle().await;
    tokio::time::advance(Duration::from_secs(5)).await;
    settle().await;
    assert_eq!(dir.lookup("42"), None, "still waiting at 5 s");
    assert_eq!(s.http.count(), 2, "and no second lookup meanwhile");
    tokio::time::advance(Duration::from_secs(2)).await;
    settle().await;
    assert_eq!(dir.lookup("42"), None);
    assert_eq!(s.http.count(), 2, "a failure is remembered for a while");
    s.clock.advance(FAILURE_FOR_MS + 1);
    dir.lookup("42");
    settle().await;
    assert_eq!(s.http.count(), 4);
}

#[tokio::test(start_paused = true)]
async fn one_service_answering_is_enough_and_ids_that_are_not_numbers_are_never_requested() {
    let s = setup();
    s.http.fail(&format!("{FFZ}42"));
    s.http.answer(&format!("{BTTV}42"), 200, json!({"avatar": AVATAR}));
    let dir = RoomDirectory::new(&s.services);
    for bad in ["", "abc", "1/2", "4 2", "123456789012345678901"] {
        assert_eq!(dir.lookup(bad), None);
    }
    dir.lookup("42");
    settle().await;
    assert_eq!(s.http.count(), 2);
    assert_eq!(dir.lookup("42"), Some(RoomInfo { name: None, avatar: Some(AVATAR.into()) }));
    // Incomplete answers are not written to the store.
    assert!(s.store.load(STORE_DOC).is_none());
}

#[tokio::test(start_paused = true)]
async fn shutdown_ends_lookups_in_progress() {
    let s = setup();
    s.http.hang(&format!("{FFZ}42"));
    s.http.hang(&format!("{BTTV}42"));
    let dir = RoomDirectory::new(&s.services);
    dir.lookup("42");
    settle().await;
    dir.shutdown();
    tokio::time::advance(Duration::from_secs(60)).await;
    settle().await;
    // The aborted lookup left nothing behind: the next lookup starts afresh.
    assert_eq!(dir.lookup("42"), None);
    settle().await;
    assert_eq!(s.http.count(), 4);
}
