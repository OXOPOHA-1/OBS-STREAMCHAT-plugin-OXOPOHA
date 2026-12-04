//! Live updates of emote sets: moderators add, remove, rename or replace emotes during a stream
//! and chat shows the change within a second or two instead of at the next ten-minute refresh.
//!
//! - [`stv`]: one 7TV EventAPI connection for every 7TV set in use (Twitch and Kick channels,
//!   the set linked in the settings), plus the 7TV users behind them so that a switch of the
//!   active set is followed.
//! - [`bttv`]: one BetterTTV socket for the BetterTTV emotes of the Twitch channels in use.
//!
//! FrankerFaceZ has no live feed; its lists rely on the periodic refresh, which also stays on
//! for the other providers as a safety net. A connection is open only while there is something
//! to follow, and its changes are applied to the in-memory set, saved to the disk cache and
//! sent to the image cache before chat needs them.

pub(crate) mod bttv;
pub(crate) mod stv;

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use streamchat_core::net::WsDial;
use tokio::task::JoinHandle;

use crate::map::{EmoteMap, emote_id_of_url};
use crate::sources::{Service, merge};
use crate::state::Inner;

/// Time allowed for the WebSocket handshake.
pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Larger messages are not read: nothing in either protocol needs that much.
pub(crate) const MAX_MESSAGE: usize = 1 << 20;
/// After being disconnected this long, followed sets are reloaded in full on reconnect.
pub(crate) const LONG_GAP: Duration = Duration::from_secs(60);
/// A connection that lasted this long resets the reconnect back-off.
pub(crate) const STABLE: Duration = Duration::from_secs(30);

const FIRST_RETRY: Duration = Duration::from_secs(1);
const MAX_RETRY: Duration = Duration::from_secs(60);

/// Starts both live connections. They run until aborted or until the book is dropped.
pub(crate) fn start(inner: &Arc<Inner>, ws: Arc<dyn WsDial>) -> Vec<JoinHandle<()>> {
    let weak = Arc::downgrade(inner);
    vec![
        inner.rt.spawn(stv::run(weak.clone(), ws.clone(), stv::URL.to_string())),
        inner.rt.spawn(bttv::run(weak, ws, bttv::URL.to_string())),
    ]
}

/// Reconnect delays: 1 s doubling to 60 s, each shortened by up to a quarter at random so that
/// many clients cut off together do not come back together.
#[derive(Debug)]
pub(crate) struct Backoff {
    next: Duration,
}

impl Default for Backoff {
    fn default() -> Backoff {
        Backoff { next: FIRST_RETRY }
    }
}

impl Backoff {
    pub(crate) fn delay(&mut self) -> Duration {
        let base = self.next;
        self.next = (base * 2).min(MAX_RETRY);
        base - random_up_to(base / 4)
    }

    pub(crate) fn reset(&mut self) {
        self.next = FIRST_RETRY;
    }
}

/// A random duration in `0..=limit`. Uses the standard library's randomly keyed hasher, which
/// is plenty for spreading reconnects.
pub(crate) fn random_up_to(limit: Duration) -> Duration {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let millis = u64::try_from(limit.as_millis()).unwrap_or(u64::MAX);
    if millis == 0 {
        return Duration::ZERO;
    }
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
    Duration::from_millis(hasher.finish() % (millis + 1))
}

/// One change to a provider's list of a set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Edit {
    /// `name` leaves the set, unless it already shows an emote other than `id` (a newer change
    /// gave the name to another emote).
    Remove { name: String, id: Option<String> },
    /// Every name showing emote `id` leaves the set.
    RemoveId { id: String },
    /// `name` shows `url`.
    Put { name: String, url: String },
    /// `from` (showing emote `from_id`) is now `to` (showing `to_id`): a rename, a new image
    /// under the same name, or both. Without a `url` the image of `from` is kept when the emote
    /// is the same, else the default image of `to_id` is used.
    Rename { from: String, from_id: Option<String>, to: String, to_id: Option<String>, url: Option<String> },
}

/// Whether `url` shows an emote other than `id`. Unknown ids never count as different.
fn other_emote(url: &str, id: Option<&str>) -> bool {
    match (emote_id_of_url(url), id) {
        (Some(current), Some(id)) => !current.eq_ignore_ascii_case(id),
        _ => false,
    }
}

/// Applies edits in order. Returns the new list and the image URLs it did not show before, or
/// `None` when nothing changed.
pub(crate) fn apply_edits(old: &EmoteMap, edits: &[Edit]) -> Option<(EmoteMap, Vec<String>)> {
    let mut map = old.clone();
    let mut fresh = Vec::new();
    let mut put = |map: &mut EmoteMap, name: String, url: String| {
        if map.get(&name) != Some(url.as_str()) {
            if !old.iter().any(|(_, u)| u == url) && !fresh.contains(&url) {
                fresh.push(url.clone());
            }
            map.insert(name, url);
        }
    };
    for edit in edits {
        match edit {
            Edit::Remove { name, id } => {
                if map.get(name).is_some_and(|url| !other_emote(url, id.as_deref())) {
                    map.remove(name);
                }
            }
            Edit::RemoveId { id } => {
                let names: Vec<String> = map
                    .iter()
                    .filter(|(_, url)| emote_id_of_url(url).is_some_and(|e| e.eq_ignore_ascii_case(id)))
                    .map(|(name, _)| name.to_string())
                    .collect();
                for name in names {
                    map.remove(&name);
                }
            }
            Edit::Put { name, url } => put(&mut map, name.clone(), url.clone()),
            Edit::Rename { from, from_id, to, to_id, url } => {
                let current = map.get(from).filter(|u| !other_emote(u, from_id.as_deref())).map(str::to_string);
                if current.is_some() {
                    map.remove(from);
                }
                let same_emote = from_id.is_some() && from_id == to_id;
                let url = url
                    .clone()
                    .or_else(|| current.filter(|_| same_emote))
                    .or_else(|| to_id.as_deref().and_then(crate::map::stv_cdn_url));
                if let Some(url) = url {
                    put(&mut map, to.clone(), url);
                }
            }
        }
    }
    (map != *old).then_some((map, fresh))
}

impl Inner {
    /// Applies a live change to one provider's list of the given sets: memory first (chat uses
    /// it at once), then the image cache and the disk copy.
    pub(crate) fn apply_live(self: &Arc<Self>, service: Service, keys: &[String], edits: &[Edit]) {
        let mut fresh: Vec<String> = Vec::new();
        let mut changed = Vec::new();
        {
            let mut guard = self.state.lock();
            let st = &mut *guard;
            for key in keys {
                let Some(got) = st.set_got.get_mut(key) else { continue };
                let Some(old) = got.get(&service) else { continue };
                let Some((map, urls)) = apply_edits(old, edits) else { continue };
                got.insert(service, Arc::new(map));
                let merged = Arc::new(merge(got));
                st.put_set(key, merged);
                *st.live_gen.entry((key.clone(), service)).or_default() += 1;
                for url in urls {
                    if !fresh.contains(&url) {
                        fresh.push(url);
                    }
                }
                changed.push(key.clone());
            }
        }
        self.prefetch(fresh);
        for key in changed {
            self.persist_live(&key, service);
        }
    }

    /// Writes the current list of `(key, service)` to disk. Writes happen one at a time and
    /// each takes the list as it is when its turn comes, so the newest list is the one kept.
    pub(crate) fn persist_live(self: &Arc<Self>, key: &str, service: Service) {
        let Some(disk) = self.disk.clone() else { return };
        let this = self.clone();
        let key = key.to_string();
        self.spawn(async move {
            let _turn = this.live_disk.lock().await;
            let map = this.state.lock().set_got.get(&key).and_then(|g| g.get(&service)).cloned();
            if let Some(map) = map {
                this.blocking(move || disk.write_set(&key, service, &map)).await;
            }
        });
    }
}

/// Text safe for a log line: no control characters, at most 64 characters.
pub(crate) fn printable(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(64).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pairs: &[(&str, &str)]) -> EmoteMap {
        let mut m = EmoteMap::new();
        for (name, id) in pairs {
            m.insert(name.to_string(), format!("https://cdn.7tv.app/emote/{id}/2x.webp"));
        }
        m
    }

    fn url(id: &str) -> String {
        format!("https://cdn.7tv.app/emote/{id}/2x.webp")
    }

    fn s(v: &str) -> Option<String> {
        Some(v.to_string())
    }

    #[test]
    fn the_same_name_with_a_new_image_replaces_the_url_in_either_order() {
        let old = map(&[("13", "A"), ("Keep", "K")]);
        let swap = [Edit::Remove { name: "13".into(), id: s("A") }, Edit::Put { name: "13".into(), url: url("B") }];
        let (m, fresh) = apply_edits(&old, &swap).unwrap();
        assert_eq!(m.get("13"), Some(url("B").as_str()));
        assert_eq!(fresh, [url("B")]);
        // The removal of the old emote arriving after the new one must not remove the new one.
        let late = [Edit::Put { name: "13".into(), url: url("B") }, Edit::Remove { name: "13".into(), id: s("A") }];
        assert_eq!(apply_edits(&old, &late).unwrap().0.get("13"), Some(url("B").as_str()));
        // One "updated" field doing the same.
        let update = [Edit::Rename { from: "13".into(), from_id: s("A"), to: "13".into(), to_id: s("B"), url: None }];
        assert_eq!(apply_edits(&old, &update).unwrap().0.get("13"), Some(url("B").as_str()));
    }

    #[test]
    fn a_rename_keeps_the_image_and_the_order_of_the_others() {
        let old = map(&[("a", "A"), ("b", "B"), ("c", "C")]);
        let edit = [Edit::Rename { from: "b".into(), from_id: s("B"), to: "bee".into(), to_id: s("B"), url: None }];
        let (m, fresh) = apply_edits(&old, &edit).unwrap();
        assert_eq!(m.iter().map(|(k, _)| k).collect::<Vec<_>>(), ["a", "c", "bee"]);
        assert_eq!(m.get("bee"), Some(url("B").as_str()));
        assert!(fresh.is_empty(), "the image is already known");
        assert!(apply_edits(&old, &[Edit::Remove { name: "zzz".into(), id: None }]).is_none());
    }

    #[test]
    fn remove_by_id_drops_every_name_of_that_emote() {
        let mut old = EmoteMap::new();
        old.insert("x".into(), "https://cdn.betterttv.net/emote/5a/2x".into());
        old.insert("y".into(), "https://cdn.betterttv.net/emote/6b/2x".into());
        let (m, _) = apply_edits(&old, &[Edit::RemoveId { id: "5a".into() }]).unwrap();
        assert_eq!(m.iter().map(|(k, _)| k).collect::<Vec<_>>(), ["y"]);
    }

    #[test]
    fn backoff_doubles_to_a_minute_with_jitter() {
        let mut b = Backoff::default();
        let delays: Vec<Duration> = (0..9).map(|_| b.delay()).collect();
        let bases = [1, 2, 4, 8, 16, 32, 60, 60, 60];
        for (d, base) in delays.iter().zip(bases) {
            let base = Duration::from_secs(base);
            assert!(*d <= base && *d >= base * 3 / 4, "{d:?} for {base:?}");
        }
        b.reset();
        assert!(b.delay() <= FIRST_RETRY);
    }
}
