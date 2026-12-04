//! One connection per chat room.
//!
//! The same channel can be entered twice under different spellings (`some-streamer` and
//! `kick.com/Some_streamer`): both resolve to one chat room. Only the first connects; the others wait
//! and take over, in order, when it stops. The channel's emote set stays loaded across such a
//! hand-over and is dropped only when nobody watches the room any more.
//!
//! Rooms are scoped by hub, so independent engines in one process (tests) never see each other.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use streamchat_core::services::EmoteBook;
use tokio::sync::Notify;

#[derive(Debug)]
struct Room {
    owner: u64,
    waiting: Vec<u64>,
    /// The broadcaster whose emote set was loaded for this room.
    emote_user: Option<String>,
}

/// (hub address, chat room id)
pub type RoomKey = (usize, u64);

static ROOMS: Mutex<Option<HashMap<RoomKey, Room>>> = Mutex::new(None);

fn rooms() -> MutexGuard<'static, Option<HashMap<RoomKey, Room>>> {
    ROOMS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Signalled whenever a room changes hands or is left.
pub fn changed() -> &'static Notify {
    static CHANGED: Notify = Notify::const_new();
    &CHANGED
}

/// Who holds a room when someone asks.
#[derive(Debug, PartialEq, Eq)]
pub enum Claim {
    Mine,
    /// Held by another connector; the caller waits in line.
    Taken,
}

/// Takes the room or joins the queue for it.
pub fn try_claim(key: RoomKey, me: u64) -> Claim {
    let mut g = rooms();
    let map = g.get_or_insert_with(HashMap::new);
    let room = map.entry(key).or_insert_with(|| Room { owner: me, waiting: Vec::new(), emote_user: None });
    if room.owner == me {
        return Claim::Mine;
    }
    if !room.waiting.contains(&me) {
        room.waiting.push(me);
    }
    Claim::Taken
}

/// Notes which broadcaster's emote set belongs to the room.
pub fn set_emote_user(key: RoomKey, me: u64, user: &str) {
    if let Some(room) = rooms().as_mut().and_then(|m| m.get_mut(&key)).filter(|r| r.owner == me) {
        room.emote_user = Some(user.to_string());
    }
}

/// Leaves the room (or the queue). The next in line takes over; when nobody is left, the room's
/// emote set is dropped.
pub fn release(key: RoomKey, me: u64, emotes: &Arc<dyn EmoteBook>) {
    let mut drop_user = None;
    {
        let mut g = rooms();
        let Some(map) = g.as_mut() else { return };
        let Some(room) = map.get_mut(&key) else { return };
        if room.owner == me {
            if room.waiting.is_empty() {
                drop_user = map.remove(&key).and_then(|r| r.emote_user);
            } else {
                room.owner = room.waiting.remove(0);
            }
        } else {
            room.waiting.retain(|&w| w != me);
        }
    }
    changed().notify_waiters();
    if let Some(user) = drop_user {
        emotes.drop_kick_channel(&user);
    }
}

#[cfg(test)]
pub fn owner(key: RoomKey) -> Option<u64> {
    rooms().as_ref().and_then(|m| m.get(&key)).map(|r| r.owner)
}
