//! Pictures of the people who write in chat, for the "avatars" chat setting (off by default).
//!
//! YouTube sends the picture with each message. Twitch and Kick do not: the page asks
//! `/avatar?p=twitch&id=<user id>` or `/avatar?p=kick&n=<name>`, and this finds the picture once
//! per person and remembers it for the session (also "has none"). Nothing is looked up while the
//! setting is off, because only pages that show avatars ask.
//!
//! * Twitch: api.ivr.fi (a public mirror of Twitch's user data), up to 50 people per request.
//!   Requests that arrive close together are collected for a moment and sent as one.
//! * Kick: the channel page data (`kick.com/api/v2/channels/<slug>`), one person per request,
//!   at most two at a time.
//!
//! A lookup that fails is not repeated for a while, and a service that refuses is left alone
//! altogether: kick.com also serves the chat itself, which matters more than pictures.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::Value;
use streamchat_core::net::{Http, HttpExt, NetError, Request};
use tokio::runtime::Handle;
use tokio::sync::{Notify, Semaphore};
use tokio::time::Instant;

const IVR_USERS: &str = "https://api.ivr.fi/v2/twitch/user?id=";
const KICK_CHANNEL: &str = "https://kick.com/api/v2/channels/";
/// People remembered (with or without a picture); the oldest are forgotten first.
const KEEP: usize = 5000;
const TWITCH_BATCH: usize = 50;
/// How long the first request waits for others to join its batch.
const GATHER: Duration = Duration::from_millis(250);
/// How long a page's request waits for an answer before it gives up (the page shows no picture).
const WAIT: Duration = Duration::from_secs(6);
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_BODY: usize = 2 * 1024 * 1024;
/// How long a person whose lookup failed is not asked about again.
const RETRY_AFTER: Duration = Duration::from_secs(60);
/// How long a service gets no requests at all after it refused one.
const PAUSE: Duration = Duration::from_secs(60);
/// Failed lookups remembered at once.
const KEEP_FAILED: usize = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Service {
    Twitch,
    Kick,
}

impl Service {
    /// The service that knows the person behind a [`key`].
    fn of(key: &str) -> Service {
        if key.starts_with("t:") { Service::Twitch } else { Service::Kick }
    }
}

/// Why a lookup brought no answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Failure {
    /// The service itself said no (403, 429, 5xx): asking about somebody else will not help.
    Refused,
    /// This request did not get through.
    Failed,
}

#[derive(Default)]
struct State {
    known: HashMap<String, Option<String>>,
    order: VecDeque<String>,
    /// Asked for and not answered yet.
    asked: HashSet<String>,
    /// Lookups that failed, and when that is forgotten.
    failed: HashMap<String, Instant>,
    /// Services that refused, and when they may be asked again.
    twitch_paused: Option<Instant>,
    kick_paused: Option<Instant>,
    /// Twitch user ids waiting for the next batch.
    twitch_queue: Vec<String>,
}

impl State {
    fn paused(&self, service: Service) -> bool {
        let until = match service {
            Service::Twitch => self.twitch_paused,
            Service::Kick => self.kick_paused,
        };
        until.is_some_and(|t| Instant::now() < t)
    }

    /// Whether a lookup for `key` would only repeat what just failed.
    fn hopeless(&self, key: &str) -> bool {
        self.failed.get(key).is_some_and(|t| Instant::now() < *t) || self.paused(Service::of(key))
    }

    fn fail(&mut self, service: Service, keys: Vec<String>, why: Failure) {
        let now = Instant::now();
        if why == Failure::Refused {
            let until = Some(now + PAUSE);
            match service {
                Service::Twitch => self.twitch_paused = until,
                Service::Kick => self.kick_paused = until,
            }
        }
        if self.failed.len() + keys.len() > KEEP_FAILED {
            self.failed.retain(|_, t| now < *t);
            if self.failed.len() + keys.len() > KEEP_FAILED {
                self.failed.clear();
            }
        }
        for key in keys {
            self.asked.remove(&key);
            self.failed.insert(key, now + RETRY_AFTER);
        }
    }
}

pub struct Avatars {
    http: Arc<dyn Http>,
    rt: Handle,
    state: Mutex<State>,
    /// Wakes the Twitch batcher.
    wake: Notify,
    /// Something became known.
    done: Notify,
    kick_slots: Semaphore,
}

/// A person as the page names them; `None` for anything malformed.
pub fn key(platform: &str, id: &str, name: &str) -> Option<String> {
    match platform {
        "twitch" => {
            let id = id.trim();
            (!id.is_empty() && id.len() <= 20 && id.bytes().all(|b| b.is_ascii_digit())).then(|| format!("t:{id}"))
        }
        "kick" => kick_slug(name).map(|s| format!("k:{s}")),
        _ => None,
    }
}

/// Kick's address name of a user name: lower case, "_" written as "-".
fn kick_slug(name: &str) -> Option<String> {
    let slug: String = name.trim().to_lowercase().replace('_', "-");
    let ok = (1..=40).contains(&slug.len()) && slug.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    ok.then_some(slug)
}

/// A Twitch picture URL at 70 px (IVR lists the 600 px one; chat shows about 24 px).
fn twitch_small(url: &str) -> Option<String> {
    url.starts_with("https://static-cdn.jtvnw.net/").then(|| url.replace("-600x600.", "-70x70."))
}

impl Avatars {
    pub fn new(http: Arc<dyn Http>, rt: Handle) -> Arc<Avatars> {
        let me = Arc::new(Avatars {
            http,
            rt: rt.clone(),
            state: Mutex::new(State::default()),
            wake: Notify::new(),
            done: Notify::new(),
            kick_slots: Semaphore::new(2),
        });
        // The batcher lives as long as the engine's runtime (stopped with it at shutdown).
        let worker = me.clone();
        rt.spawn(async move {
            loop {
                worker.wake.notified().await;
                tokio::time::sleep(GATHER).await;
                worker.twitch_batches().await;
            }
        });
        me
    }

    /// The picture of a person (`key` from [`key`]), looking it up if needed. `None`: the person
    /// has none, the lookup failed, or it took too long.
    pub async fn get(self: &Arc<Self>, key: &str) -> Option<String> {
        let deadline = Instant::now() + WAIT;
        loop {
            let done = self.done.notified();
            tokio::pin!(done);
            done.as_mut().enable();
            {
                let mut st = self.state.lock();
                if let Some(known) = st.known.get(key) {
                    return known.clone();
                }
                // A lookup under way is waited for even while the service is paused: it may succeed.
                if !st.asked.contains(key) {
                    if st.hopeless(key) {
                        return None;
                    }
                    st.asked.insert(key.to_string());
                    if let Some(id) = key.strip_prefix("t:") {
                        st.twitch_queue.push(id.to_string());
                        self.wake.notify_one();
                    } else if let Some(slug) = key.strip_prefix("k:") {
                        let me = self.clone();
                        let slug = slug.to_string();
                        self.rt.spawn(async move { me.kick(slug).await });
                    }
                }
            }
            if tokio::time::timeout_at(deadline, done).await.is_err() {
                return None;
            }
        }
    }

    /// The person was found and has no picture, or there is no such person.
    pub fn has_none(&self, key: &str) -> bool {
        self.state.lock().known.get(key) == Some(&None)
    }

    fn remember(&self, entries: impl IntoIterator<Item = (String, Option<String>)>) {
        let mut st = self.state.lock();
        for (key, url) in entries {
            st.asked.remove(&key);
            st.failed.remove(&key);
            if st.known.insert(key.clone(), url).is_none() {
                st.order.push_back(key);
            }
        }
        while st.order.len() > KEEP {
            if let Some(old) = st.order.pop_front() {
                st.known.remove(&old);
            }
        }
        drop(st);
        self.done.notify_waiters();
    }

    /// The people asked about get no picture this time. Their waiting pages wake up and see the
    /// failure, so none of them starts the same lookup again.
    fn give_up(&self, service: Service, keys: Vec<String>, why: Failure) {
        self.state.lock().fail(service, keys, why);
        self.done.notify_waiters();
    }

    /// Answers every waiting Twitch request, 50 people per lookup.
    async fn twitch_batches(&self) {
        loop {
            let batch: Vec<String> = {
                let mut st = self.state.lock();
                let n = st.twitch_queue.len().min(TWITCH_BATCH);
                st.twitch_queue.drain(..n).collect()
            };
            if batch.is_empty() {
                return;
            }
            let key = |id: &String| format!("t:{id}");
            if self.state.lock().paused(Service::Twitch) {
                self.give_up(Service::Twitch, batch.iter().map(key).collect(), Failure::Failed);
                continue;
            }
            match self.twitch(&batch).await {
                // Not in the answer: a deleted or banned account.
                Ok(found) => self.remember(batch.iter().map(|id| (key(id), found.get(id).cloned()))),
                Err(why) => self.give_up(Service::Twitch, batch.iter().map(key).collect(), why),
            }
        }
    }

    async fn twitch(&self, ids: &[String]) -> Result<HashMap<String, String>, Failure> {
        let url = format!("{IVR_USERS}{}", ids.join(","));
        let json = self.fetch(url).await?;
        let mut out = HashMap::new();
        for user in json.as_array().into_iter().flatten() {
            let id = user.get("id").and_then(Value::as_str);
            let logo = user.get("logo").and_then(Value::as_str).and_then(twitch_small);
            if let (Some(id), Some(logo)) = (id, logo) {
                out.insert(id.to_string(), logo);
            }
        }
        Ok(out)
    }

    async fn kick(&self, slug: String) {
        let key = format!("k:{slug}");
        let Ok(_slot) = self.kick_slots.acquire().await else { return };
        // The refusal may have come while this one waited for its turn.
        if self.state.lock().paused(Service::Kick) {
            return self.give_up(Service::Kick, vec![key], Failure::Failed);
        }
        match self.fetch(format!("{KICK_CHANNEL}{slug}")).await {
            Ok(json) => {
                let pic = json
                    .get("user")
                    .and_then(|u| u.get("profile_pic"))
                    .and_then(Value::as_str)
                    .filter(|u| u.starts_with("https://files.kick.com/"))
                    .map(str::to_string);
                self.remember([(key, pic)]);
            }
            Err(why) => self.give_up(Service::Kick, vec![key], why),
        }
    }

    /// `Ok(Null)` for "no such person" (404), `Err` when the service could not be used.
    async fn fetch(&self, url: String) -> Result<Value, Failure> {
        let request = Request::get(url.clone())
            .header("Accept", "application/json")
            .timeout(LOOKUP_TIMEOUT)
            .max_body(MAX_BODY)
            .redirects(2);
        match tokio::time::timeout(LOOKUP_TIMEOUT, self.http.get_json::<Value>(request)).await {
            Ok(Ok(json)) => Ok(json),
            Ok(Err(NetError::Status(404))) => Ok(Value::Null),
            Ok(Err(e)) => {
                log::debug!(target: "avatars", "{url}: {e}");
                Err(match e {
                    NetError::Status(403 | 429 | 500..) => Failure::Refused,
                    _ => Failure::Failed,
                })
            }
            Err(_) => Err(Failure::Failed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use streamchat_core::net::{BoxFuture, Response};

    /// Answers after 50 ms: every request the same way.
    struct FakeHttp {
        answer: Mutex<Result<(u16, &'static str), NetError>>,
        asked: Mutex<Vec<String>>,
    }

    impl Http for FakeHttp {
        fn send(&self, req: Request) -> BoxFuture<'_, Result<Response, NetError>> {
            self.asked.lock().push(req.url.clone());
            let answer = self.answer.lock().clone();
            Box::pin(async move {
                tokio::time::sleep(Duration::from_millis(50)).await;
                let (status, body) = answer?;
                Ok(Response { status, headers: vec![], body: body.as_bytes().to_vec(), url: req.url })
            })
        }
    }

    fn setup(answer: Result<(u16, &'static str), NetError>) -> (Arc<FakeHttp>, Arc<Avatars>) {
        let http = Arc::new(FakeHttp { answer: Mutex::new(answer), asked: Mutex::new(Vec::new()) });
        (http.clone(), Avatars::new(http, Handle::current()))
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_lookup_is_not_repeated_at_once() {
        for person in ["t:1", "k:ann"] {
            let (http, avatars) = setup(Err(NetError::Connect("down".into())));
            let started = Instant::now();
            assert_eq!(avatars.get(person).await, None);
            assert!(started.elapsed() < Duration::from_secs(1), "the page gets its answer early");
            assert_eq!(avatars.get(person).await, None);
            assert_eq!(http.asked.lock().len(), 1, "{person}");
            // Only that person is affected, and only for a while.
            avatars.get(if person == "t:1" { "t:2" } else { "k:bob" }).await;
            assert_eq!(http.asked.lock().len(), 2, "{person}");
            tokio::time::sleep(RETRY_AFTER).await;
            avatars.get(person).await;
            assert_eq!(http.asked.lock().len(), 3, "{person}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_service_that_refuses_is_left_alone() {
        for status in [403, 429, 503] {
            let (http, avatars) = setup(Ok((status, "")));
            // Ten new people at once: two lookups are under way when the first refusal comes.
            let people: Vec<String> = (0..10).map(|i| format!("k:p{i}")).collect();
            let all = people.iter().map(|p| avatars.get(p));
            assert!(futures_util::future::join_all(all).await.iter().all(Option::is_none));
            assert_eq!(http.asked.lock().len(), 2, "{status}");
            assert_eq!(avatars.get("k:late").await, None);
            assert_eq!(http.asked.lock().len(), 2, "{status}");
            // The other service is not affected.
            avatars.get("t:7").await;
            assert_eq!(http.asked.lock().len(), 3, "{status}");

            tokio::time::sleep(PAUSE).await;
            *http.answer.lock() = Ok((200, r#"{"user":{"profile_pic":"https://files.kick.com/a.webp"}}"#));
            assert_eq!(avatars.get("k:p0").await.as_deref(), Some("https://files.kick.com/a.webp"));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn people_without_a_picture_are_remembered() {
        let (http, avatars) = setup(Ok((404, "")));
        assert_eq!(avatars.get("k:ann").await, None);
        tokio::time::sleep(RETRY_AFTER * 2).await;
        assert_eq!(avatars.get("k:ann").await, None);
        assert_eq!(http.asked.lock().len(), 1);
    }

    #[test]
    fn failures_do_not_pile_up() {
        let mut st = State::default();
        for i in 0..KEEP_FAILED * 3 {
            st.fail(Service::Kick, vec![format!("k:{i}")], Failure::Failed);
            assert!(st.hopeless(&format!("k:{i}")));
        }
        assert!(st.failed.len() <= KEEP_FAILED);
    }

    #[test]
    fn people_are_named_strictly() {
        assert_eq!(key("twitch", "12826", ""), Some("t:12826".into()));
        assert_eq!(key("twitch", "12a", ""), None);
        assert_eq!(key("twitch", "", "x"), None);
        assert_eq!(key("kick", "", "Some_User"), Some("k:some-user".into()));
        assert_eq!(key("kick", "", "bad/name"), None);
        assert_eq!(key("youtube", "1", "x"), None);
    }

    #[test]
    fn twitch_pictures_are_taken_small() {
        assert_eq!(
            twitch_small("https://static-cdn.jtvnw.net/jtv_user_pictures/a-profile_image-600x600.png").as_deref(),
            Some("https://static-cdn.jtvnw.net/jtv_user_pictures/a-profile_image-70x70.png")
        );
        assert_eq!(twitch_small("https://evil.example/x.png"), None);
    }
}
