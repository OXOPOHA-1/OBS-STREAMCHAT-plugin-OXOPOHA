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

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::Value;
use streamchat_core::net::{Http, HttpExt, NetError, Request};
use tokio::runtime::Handle;
use tokio::sync::{Notify, Semaphore};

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

#[derive(Default)]
struct State {
    known: HashMap<String, Option<String>>,
    order: VecDeque<String>,
    /// Asked for and not answered yet.
    asked: HashSet<String>,
    /// Twitch user ids waiting for the next batch.
    twitch_queue: Vec<String>,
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
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            let done = self.done.notified();
            tokio::pin!(done);
            done.as_mut().enable();
            {
                let mut st = self.state.lock();
                if let Some(known) = st.known.get(key) {
                    return known.clone();
                }
                if st.asked.insert(key.to_string()) {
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

    fn remember(&self, entries: impl IntoIterator<Item = (String, Option<String>)>) {
        let mut st = self.state.lock();
        for (key, url) in entries {
            st.asked.remove(&key);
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
            let found = self.twitch(&batch).await;
            let entries = batch.iter().map(|id| {
                let key = format!("t:{id}");
                match &found {
                    // Not in the answer: a deleted or banned account.
                    Ok(map) => (key, map.get(id).cloned()),
                    // The service failed: remember nothing, so a later page asks again.
                    Err(()) => (key, None),
                }
            });
            if found.is_ok() {
                self.remember(entries);
            } else {
                let keys: Vec<String> = entries.map(|(k, _)| k).collect();
                let mut st = self.state.lock();
                for k in &keys {
                    st.asked.remove(k);
                }
                drop(st);
                // The waiting pages give up (no picture this time).
                self.done.notify_waiters();
            }
        }
    }

    async fn twitch(&self, ids: &[String]) -> Result<HashMap<String, String>, ()> {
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
            Err(()) => {
                self.state.lock().asked.remove(&key);
                self.done.notify_waiters();
            }
        }
    }

    /// `Ok(Null)` for "no such person" (404), `Err` when the service could not be used.
    async fn fetch(&self, url: String) -> Result<Value, ()> {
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
                Err(())
            }
            Err(_) => Err(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
