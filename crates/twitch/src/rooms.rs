//! Names and pictures of the channels a shared chat message came from.
//!
//! A shared chat line carries only the numeric id of the channel it was written in. The
//! [`RoomDirectory`] turns such an id into a display name and a picture without any account, using
//! services the emote loader already talks to: FrankerFaceZ knows the display name of a room,
//! BetterTTV the channel's picture.
//!
//! Nothing here may delay a message: [`RoomDirectory::lookup`] answers from memory at once and,
//! when it does not know a room, starts a background lookup whose result serves later messages.
//! Results are kept in memory and in the store (`twitch-rooms`) for a week, failures for a short
//! while, so a room is not asked about over and over.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::{Value, json};
use streamchat_core::Services;
use streamchat_core::clock::Clock;
use streamchat_core::net::{Http, HttpExt, NetError, Request};
use streamchat_core::store::Store;
use tokio::task::JoinHandle;

/// The store document holding resolved rooms.
pub const STORE_DOC: &str = "twitch-rooms";

/// A resolved room is trusted this long.
pub const FRESH_FOR_MS: u64 = 7 * 24 * 3600 * 1000;
/// A room nobody knows is not asked about again for this long.
pub const MISS_FOR_MS: u64 = 3600 * 1000;
/// A lookup that failed because the services could not be reached is repeated sooner.
pub const FAILURE_FOR_MS: u64 = 5 * 60 * 1000;

const LOOKUP_TIMEOUT: Duration = Duration::from_secs(6);
/// A channel's third-party emote lists come with the picture: allow for them.
const MAX_BODY: usize = 4 << 20;
/// Only Twitch's own image host is accepted for pictures.
const AVATAR_PREFIX: &str = "https://static-cdn.jtvnw.net/";
const MAX_STORED: usize = 500;

const FFZ_ROOM: &str = "https://api.frankerfacez.com/v1/_room/id/";
const BTTV_USER: &str = "https://api.betterttv.net/3/cached/users/twitch/";

/// What is known about a channel. Either part may be missing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoomInfo {
    pub name: Option<String>,
    pub avatar: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Entry {
    /// `at` is when the room was resolved; it is not asked again before `recheck`.
    Known { info: RoomInfo, at: u64, recheck: u64 },
    /// Nothing to be found (or the services were unreachable) before `until`.
    Missing { until: u64 },
}

impl Entry {
    fn known(info: RoomInfo, at: u64) -> Entry {
        Entry::Known { info, at, recheck: at + FRESH_FOR_MS }
    }
}

#[derive(Default)]
struct State {
    loaded: bool,
    rooms: HashMap<String, Entry>,
    in_flight: HashSet<String>,
    tasks: Vec<JoinHandle<()>>,
}

struct Inner {
    http: Arc<dyn Http>,
    store: Arc<dyn Store>,
    clock: Arc<dyn Clock>,
    rt: tokio::runtime::Handle,
    state: Mutex<State>,
}

/// Resolves Twitch room ids to names and pictures. Cheap to clone; clones share everything.
#[derive(Clone)]
pub struct RoomDirectory {
    inner: Arc<Inner>,
}

/// Saving reads the document again and merges, so connectors that each own a directory do not
/// overwrite one another's rooms. This serializes that read-modify-write.
static STORE_LOCK: Mutex<()> = Mutex::new(());

impl RoomDirectory {
    pub fn new(services: &Services) -> RoomDirectory {
        RoomDirectory {
            inner: Arc::new(Inner {
                http: services.http.clone(),
                store: services.store.clone(),
                clock: services.clock.clone(),
                rt: services.rt.clone(),
                state: Mutex::new(State::default()),
            }),
        }
    }

    /// What is known about `room_id` right now. Never waits: an unknown room starts a background
    /// lookup (at most one per room at a time) and gets `None` until it has finished. A result
    /// older than a week is still returned while it is refreshed.
    pub fn lookup(&self, room_id: &str) -> Option<RoomInfo> {
        if !is_room_id(room_id) {
            return None;
        }
        let now = self.inner.clock.now_ms();
        let mut state = self.inner.state.lock();
        self.load_store(&mut state);
        let (known, fresh) = match state.rooms.get(room_id) {
            Some(Entry::Known { info, recheck, .. }) => (Some(info.clone()), now < *recheck),
            Some(Entry::Missing { until }) => (None, now < *until),
            None => (None, false),
        };
        if !fresh && state.in_flight.insert(room_id.to_string()) {
            let inner = Arc::clone(&self.inner);
            let id = room_id.to_string();
            state.tasks.retain(|t| !t.is_finished());
            state.tasks.push(self.inner.rt.spawn(async move { inner.resolve(id).await }));
        }
        known
    }

    /// Ends every lookup in progress.
    pub fn shutdown(&self) {
        let mut state = self.inner.state.lock();
        for task in state.tasks.drain(..) {
            task.abort();
        }
        state.in_flight.clear();
    }

    fn load_store(&self, state: &mut State) {
        if state.loaded {
            return;
        }
        state.loaded = true;
        for (id, entry) in stored_rooms(self.inner.store.load(STORE_DOC)) {
            state.rooms.entry(id).or_insert(entry);
        }
    }
}

impl Inner {
    async fn resolve(self: Arc<Self>, room_id: String) {
        let (name, avatar) = tokio::join!(self.fetch_name(&room_id), self.fetch_avatar(&room_id));
        let now = self.clock.now_ms();
        let complete = name.is_ok() && avatar.is_ok();
        let info = RoomInfo { name: name.ok().flatten(), avatar: avatar.ok().flatten() };
        let has_data = info.name.is_some() || info.avatar.is_some();
        let mut state = self.state.lock();
        state.in_flight.remove(&room_id);
        let old = match state.rooms.get(&room_id) {
            Some(Entry::Known { info, at, .. }) => Some((info.clone(), *at)),
            _ => None,
        };
        let entry = match (has_data, complete, old) {
            (true, true, _) => Entry::known(info, now),
            (true, false, _) => Entry::Known { info, at: now, recheck: now + FAILURE_FOR_MS },
            // A failed refresh must not throw away what we already know.
            (false, false, Some((info, at))) => Entry::Known { info, at, recheck: now + FAILURE_FOR_MS },
            (false, false, None) => Entry::Missing { until: now + FAILURE_FOR_MS },
            (false, true, _) => Entry::Missing { until: now + MISS_FOR_MS },
        };
        let save = matches!((&entry, complete), (Entry::Known { .. }, true));
        state.rooms.insert(room_id.clone(), entry.clone());
        drop(state);
        if save {
            self.persist(&room_id, &entry);
        }
    }

    /// The display name FrankerFaceZ has for the room. `Ok(None)`: it does not know the room.
    async fn fetch_name(&self, room_id: &str) -> Result<Option<String>, ()> {
        let json = self.get(format!("{FFZ_ROOM}{room_id}")).await?;
        Ok(json.and_then(|j| room_name(&j)))
    }

    /// The picture BetterTTV has for the channel.
    async fn fetch_avatar(&self, room_id: &str) -> Result<Option<String>, ()> {
        let json = self.get(format!("{BTTV_USER}{room_id}")).await?;
        Ok(json.and_then(|j| room_avatar(&j)))
    }

    /// `Ok(None)` for "no such thing" (404 or an unreadable body), `Err` when the service could not
    /// be reached or is failing.
    async fn get(&self, url: String) -> Result<Option<Value>, ()> {
        let request = Request::get(url.clone()).timeout(LOOKUP_TIMEOUT).max_body(MAX_BODY).redirects(2);
        let sent = tokio::time::timeout(LOOKUP_TIMEOUT, self.http.get_json::<Value>(request)).await;
        match sent {
            Ok(Ok(json)) => Ok(Some(json)),
            Ok(Err(NetError::Status(404))) => Ok(None),
            Ok(Err(NetError::Protocol(_))) => Ok(None),
            Ok(Err(e)) => {
                log::debug!(target: "twitch", "room lookup {url}: {e}");
                Err(())
            }
            Err(_) => {
                log::debug!(target: "twitch", "room lookup {url}: timed out");
                Err(())
            }
        }
    }

    fn persist(&self, room_id: &str, entry: &Entry) {
        let _guard = STORE_LOCK.lock();
        let mut rooms: HashMap<String, Entry> = stored_rooms(self.store.load(STORE_DOC)).into_iter().collect();
        rooms.insert(room_id.to_string(), entry.clone());
        let mut known: Vec<(&String, &RoomInfo, u64)> = rooms
            .iter()
            .filter_map(|(id, e)| match e {
                Entry::Known { info, at, .. } => Some((id, info, *at)),
                Entry::Missing { .. } => None,
            })
            .collect();
        known.sort_by_key(|(_, _, at)| std::cmp::Reverse(*at));
        known.truncate(MAX_STORED);
        let doc: serde_json::Map<String, Value> = known
            .into_iter()
            .map(|(id, info, at)| (id.clone(), json!({ "name": info.name, "avatar": info.avatar, "at": at })))
            .collect();
        self.store.save(STORE_DOC, &json!({ "rooms": doc }));
    }
}

/// Room ids are decimal numbers; anything else must not become part of a URL.
fn is_room_id(id: &str) -> bool {
    (1..=20).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit())
}

/// `room.display_name`, falling back to the login `room.id`.
fn room_name(json: &Value) -> Option<String> {
    let room = json.get("room")?;
    ["display_name", "id"].iter().find_map(|key| clean_name(room.get(*key)?.as_str()?))
}

fn clean_name(name: &str) -> Option<String> {
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    let name = name.trim();
    (!name.is_empty() && name.chars().count() <= 64).then(|| name.to_string())
}

/// The `avatar` of a BetterTTV user, if it is on Twitch's image host.
fn room_avatar(json: &Value) -> Option<String> {
    clean_avatar(json.get("avatar")?.as_str()?)
}

fn clean_avatar(url: &str) -> Option<String> {
    let ok = url.starts_with(AVATAR_PREFIX)
        && url.len() <= 300
        && url.len() > AVATAR_PREFIX.len()
        && !url.chars().any(|c| c.is_control() || c.is_whitespace());
    ok.then(|| url.to_string())
}

/// The rooms in the store document. Entries that make no sense are skipped, and pictures are
/// checked again: the document is a file a person could have edited.
fn stored_rooms(doc: Option<Value>) -> Vec<(String, Entry)> {
    let Some(Value::Object(rooms)) = doc.as_ref().and_then(|d| d.get("rooms")).cloned() else { return Vec::new() };
    rooms
        .into_iter()
        .filter(|(id, _)| is_room_id(id))
        .filter_map(|(id, v)| {
            let at = v.get("at")?.as_u64()?;
            let name = v.get("name").and_then(Value::as_str).and_then(clean_name);
            let avatar = v.get("avatar").and_then(Value::as_str).and_then(clean_avatar);
            (name.is_some() || avatar.is_some()).then(|| (id, Entry::known(RoomInfo { name, avatar }, at)))
        })
        .collect()
}
