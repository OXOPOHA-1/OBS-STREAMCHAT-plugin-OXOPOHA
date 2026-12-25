//! Shared state of the emote book and the plumbing that keeps its background work accounted for.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;

use parking_lot::Mutex;
use streamchat_core::clock::Clock;
use streamchat_core::net::Http;
use streamchat_core::services::Prefetch;
use tokio::runtime::Handle;
use tokio::sync::watch;

use crate::disk::Disk;
use crate::live::stv::StvIds;
use crate::loader::UNUSED_MS;
use crate::map::EmoteMap;
use crate::sources::{Got, Service, SetSpec};

/// A background load that can be waited for. Cheap to clone.
#[derive(Clone, Debug)]
pub struct Pending(Option<watch::Receiver<()>>);

impl Pending {
    /// Nothing to wait for.
    pub fn done() -> Pending {
        Pending(None)
    }

    pub(crate) fn channel() -> (Pending, watch::Sender<()>) {
        let (tx, rx) = watch::channel(());
        (Pending(Some(rx)), tx)
    }

    /// Resolves when the load has finished (successfully or not).
    pub async fn wait(self) {
        if let Some(mut rx) = self.0 {
            // The sender is dropped when the load ends; nothing is ever sent.
            while rx.changed().await.is_ok() {}
        }
    }
}

/// What is currently loading a set; cleared when the load ends, whichever way it ends.
pub(crate) enum Slot {
    Global,
    Set(String),
}

pub(crate) struct SlotGuard {
    pub inner: Arc<Inner>,
    pub slot: Slot,
    /// Dropped after the slot is cleared, which releases everyone waiting on the [`Pending`].
    pub _done: watch::Sender<()>,
}

impl Drop for SlotGuard {
    fn drop(&mut self) {
        let mut st = self.inner.state.lock();
        match &self.slot {
            Slot::Global => st.global_job = None,
            Slot::Set(key) => {
                st.set_jobs.remove(key);
            }
        }
    }
}

/// Counts a running background task; see [`Inner::spawn`].
struct Running(Arc<Inner>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.running.send_modify(|n| *n = n.saturating_sub(1));
    }
}

#[derive(Default)]
pub(crate) struct State {
    pub global: Arc<EmoteMap>,
    pub global_got: Got,
    pub global_job: Option<Pending>,
    /// When the global sets were last loaded completely.
    pub global_loaded_at: Option<u64>,
    pub global_tried_at: Option<u64>,
    pub global_failed: bool,

    /// Channel and linked sets in the order they first appeared (the settings search lists them so).
    pub sets: Vec<(String, Arc<EmoteMap>)>,
    pub set_got: HashMap<String, Got>,
    pub set_jobs: HashMap<String, Pending>,
    /// Sets whose last load was incomplete; the minute tick tries them again.
    pub retry: HashSet<String>,
    /// When a set was last loaded completely.
    pub set_at: HashMap<String, u64>,
    /// How to reload a set; its presence also means "still wanted".
    pub set_spec: HashMap<String, Arc<SetSpec>>,
    /// When a set last mattered to a message; sets unused for an hour stop refreshing.
    pub set_used: HashMap<String, u64>,
    /// `(set key, service)` entries that came from disk and have not been refreshed yet.
    pub stale: HashSet<(String, Service)>,
    /// The 7TV emote set and user behind each 7TV channel or linked set, for live updates.
    pub stv_ids: HashMap<String, StvIds>,
    /// Bumped whenever a live update changes a `(set key, service)` list, so that a download
    /// started before the change does not put the old list back.
    pub live_gen: HashMap<(String, Service), u64>,

    /// The 7TV emote set named in the settings (`""` for none).
    pub link_id: String,
    /// The 7TV profile named in the settings; its bound set is the linked set.
    pub profile: Option<String>,
    pub profile_job: Option<(u64, String)>,
    pub profile_serial: u64,
    pub profile_at: Option<u64>,
    /// The profile answered last time, so the next check can wait ten minutes.
    pub profile_ok: bool,
    /// The profile has answered, or its trouble has been logged: further trouble is silent.
    pub profile_quiet: bool,
    /// The set last found for the profile.
    pub profile_set: String,
    pub bad_link: String,

    pub youtube_on: bool,
    /// Kick channels in the order they were first watched; YouTube uses the first with emotes.
    /// Re-watching a channel never reorders it.
    pub kick_keys: Vec<String>,
    /// `:shortcode:` -> image, learned from YouTube messages.
    pub youtube: Arc<EmoteMap>,
    pub youtube_dirty: bool,
    /// No channel is watched: nothing is refreshed meanwhile.
    pub idle: bool,

    pub prefetch: Option<Arc<dyn Prefetch>>,
}

impl State {
    pub(crate) fn set(&self, key: &str) -> Option<&Arc<EmoteMap>> {
        self.sets.iter().find(|(k, _)| k == key).map(|(_, m)| m)
    }

    pub(crate) fn put_set(&mut self, key: &str, map: Arc<EmoteMap>) {
        match self.sets.iter_mut().find(|(k, _)| k == key) {
            Some(slot) => slot.1 = map,
            None => self.sets.push((key.to_string(), map)),
        }
    }

    pub(crate) fn live_gen_of(&self, key: &str, service: Service) -> u64 {
        self.live_gen.get(&(key.to_string(), service)).copied().unwrap_or(0)
    }

    pub(crate) fn touch(&mut self, key: &str, now: u64) {
        self.set_used.insert(key.to_string(), now);
    }

    /// Whether a set is still wanted and was used within the hour: such sets are refreshed and
    /// followed live.
    pub(crate) fn followed(&self, key: &str, now: u64) -> bool {
        !self.idle
            && self.set_spec.contains_key(key)
            && self.set_used.get(key).is_some_and(|t| now.saturating_sub(*t) <= UNUSED_MS)
    }

    /// The set named in the settings, if any and loaded. Counts as use.
    pub(crate) fn linked_set(&mut self, now: u64) -> Option<Arc<EmoteMap>> {
        if self.link_id.is_empty() {
            return None;
        }
        let key = crate::sources::linked_key(&self.link_id);
        let set = self.set(&key).cloned();
        if set.is_some() {
            self.touch(&key, now);
        }
        set
    }

    /// A set is no longer wanted: its emotes stop turning into images.
    pub(crate) fn forget(&mut self, key: &str) {
        self.sets.retain(|(k, _)| k != key);
        self.set_got.remove(key);
        self.retry.remove(key);
        self.set_at.remove(key);
        self.set_spec.remove(key);
        self.set_used.remove(key);
        self.stv_ids.remove(key);
        self.live_gen.retain(|(k, _), _| k != key);
    }
}

pub(crate) struct Inner {
    pub http: Arc<dyn Http>,
    pub clock: Arc<dyn Clock>,
    pub rt: Handle,
    pub disk: Option<Arc<Disk>>,
    pub youtube_file: Option<PathBuf>,
    pub state: Mutex<State>,
    /// Number of background tasks in flight, for [`Inner::wait_idle`].
    pub running: watch::Sender<usize>,
    /// Set when the book is dropped: every background task ends at its next await.
    pub closing: watch::Sender<bool>,
    /// Bumped when the sets to follow live may have changed; the live connections re-check.
    pub live_wake: watch::Sender<u64>,
    /// Keeps the disk writes of live updates in order.
    pub live_disk: tokio::sync::Mutex<()>,
}

impl Inner {
    pub(crate) fn now(&self) -> u64 {
        self.clock.now_ms()
    }

    /// Runs `work` on the runtime and counts it until it ends (or is dropped unfinished).
    /// The work is abandoned when the book closes.
    pub(crate) fn spawn<F>(self: &Arc<Self>, work: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        self.running.send_modify(|n| *n += 1);
        let counted = Running(self.clone());
        let mut closing = self.closing.subscribe();
        self.rt.spawn(async move {
            let _counted = counted;
            tokio::select! {
                () = work => {}
                _ = closing.wait_for(|closed| *closed) => {}
            }
        });
    }

    /// Tells the live connections to re-check what they follow.
    pub(crate) fn wake_live(&self) {
        self.live_wake.send_modify(|n| *n = n.wrapping_add(1));
    }

    /// Ends every background task (see [`Inner::spawn`]).
    pub(crate) fn close(&self) {
        self.closing.send_replace(true);
    }

    /// Runs blocking work (file access) off the async threads. `None` if the task was lost.
    pub(crate) async fn blocking<T, F>(&self, work: F) -> Option<T>
    where
        F: FnOnce() -> T + Send + 'static,
        T: Send + 'static,
    {
        self.rt.spawn_blocking(work).await.ok()
    }

    pub(crate) async fn wait_idle(&self) {
        let mut rx = self.running.subscribe();
        let _ = rx.wait_for(|n| *n == 0).await;
    }

    /// Hands freshly loaded image URLs to the image cache so they are ready before they are shown.
    pub(crate) fn prefetch(&self, urls: Vec<String>) {
        let prefetch = self.state.lock().prefetch.clone();
        if let (Some(p), false) = (prefetch, urls.is_empty()) {
            p.prefetch(urls, false);
        }
    }
}
