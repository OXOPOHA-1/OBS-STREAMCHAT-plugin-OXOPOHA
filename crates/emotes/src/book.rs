//! The emote book: third-party and channel emote sets, applied to message text.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde::Serialize;
use streamchat_core::Part;
use streamchat_core::clock::Clock;
use streamchat_core::net::{Http, WsDial};
use streamchat_core::services::{EmoteBook, Prefetch};
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::disk::{Disk, read_youtube, write_youtube};
use crate::loader::RETRY;
use crate::replace::{replace_shortcodes, replace_words};
use crate::sources::{Got, Service, SetSpec, is_plain_id, merge};
use crate::state::{Inner, Pending, State};

/// How often learned YouTube emoji are written to disk (when there is something new).
const YOUTUBE_SAVE: Duration = Duration::from_secs(30);
/// Learned YouTube emoji kept at most. Past this the oldest go, a few hundred at a time.
const YOUTUBE_MAX: usize = 5000;
const YOUTUBE_DROP: usize = 250;

/// Where the book keeps its files.
#[derive(Clone, Debug, Default)]
pub struct EmoteFiles {
    /// Folder of the cached lists (`<key>__<service>.json`). `None`: no disk cache.
    pub sets_dir: Option<PathBuf>,
    /// File of the learned YouTube custom emoji. `None`: not remembered between runs.
    pub youtube_file: Option<PathBuf>,
}

impl EmoteFiles {
    /// The usual layout inside the data folder: `emotes/` and `youtube-emoji.json`.
    pub fn in_data_dir(data: &Path) -> EmoteFiles {
        EmoteFiles { sets_dir: Some(data.join("emotes")), youtube_file: Some(data.join("youtube-emoji.json")) }
    }
}

/// An emote found by exact name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct EmoteRef {
    pub name: String,
    pub url: String,
}

/// One row of the settings page's emote search.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct EmoteHit {
    pub url: String,
    pub name: String,
    /// Always `"emote"`: tells the page this came from a set, not from the 7TV catalogue.
    pub source: &'static str,
}

/// Third-party emote sets (FrankerFaceZ, BetterTTV, 7TV), per-channel sets for Twitch and Kick,
/// the 7TV set named in the settings, and the custom emoji learned from YouTube.
///
/// Sets load in the background and stay on disk, so emotes work from the last known list at
/// start-up and while a provider is unreachable. Dropping the book stops its timers and abandons
/// any download in flight (call [`Emotes::flush`] first to keep the learned YouTube emoji).
pub struct Emotes {
    inner: Arc<Inner>,
    timers: Vec<JoinHandle<()>>,
    /// The live-update connections, once [`Emotes::set_live`] started them.
    live: Mutex<Vec<JoinHandle<()>>>,
}

impl Emotes {
    /// Creates the book and starts its timers on `rt`. Reads the disk cache of the global sets
    /// and the learned YouTube emoji right away; nothing is downloaded until a set is needed.
    pub fn new(http: Arc<dyn Http>, files: EmoteFiles, rt: Handle, clock: Arc<dyn Clock>) -> Arc<Emotes> {
        let disk = files.sets_dir.map(|dir| Arc::new(Disk::new(dir)));
        let mut state = State { youtube_on: true, ..State::default() };
        if let Some(map) = files.youtube_file.as_deref().and_then(read_youtube) {
            state.youtube = Arc::new(map);
        }
        if let Some(disk) = &disk {
            preload_global(disk, &mut state);
        }
        let (running, _) = watch::channel(0usize);
        let (closing, _) = watch::channel(false);
        let (live_wake, _) = watch::channel(0u64);
        let inner = Arc::new(Inner {
            http,
            clock,
            rt: rt.clone(),
            disk,
            youtube_file: files.youtube_file,
            state: Mutex::new(state),
            running,
            closing,
            live_wake,
            live_disk: tokio::sync::Mutex::new(()),
        });
        let timers =
            vec![rt.spawn(minute_tick(Arc::downgrade(&inner))), rt.spawn(youtube_saver(Arc::downgrade(&inner)))];
        Arc::new(Emotes { inner, timers, live: Mutex::new(Vec::new()) })
    }

    /// Sends new image URLs to the image cache as soon as a set loads.
    pub fn set_prefetch(&self, prefetch: Arc<dyn Prefetch>) {
        self.inner.state.lock().prefetch = Some(prefetch);
    }

    /// Follows changes to the channel sets and the linked set as they happen: one 7TV EventAPI
    /// connection for all 7TV sets in use and one BetterTTV socket for the Twitch channels, both
    /// opened through `ws` while there is something to follow. Without this, sets are only
    /// re-read every ten minutes (which stays on as a safety net). Calling it again replaces
    /// the connections; dropping the book closes them.
    pub fn set_live(&self, ws: Arc<dyn WsDial>) {
        let started = crate::live::start(&self.inner, ws);
        let old = std::mem::replace(&mut *self.live.lock(), started);
        for task in old {
            task.abort();
        }
    }

    /// Applies the settings: `link` is a 7TV emote set link or id, or a 7TV profile link (its
    /// bound set is used); `youtube_on` lets that set and the Kick channel set work in YouTube
    /// chat too. Returns text for the settings page when `link` is not recognised.
    pub fn configure(&self, link: &str, youtube_on: bool) -> Option<String> {
        let warning = self.inner.configure(link, youtube_on);
        self.inner.wake_live();
        warning
    }

    /// Loads the global sets unless they are fresh. Needed once by every connector that applies
    /// emotes; the channel loaders call it themselves.
    pub fn ensure_global(&self) -> Pending {
        self.inner.ensure_global()
    }

    /// Tells whether any channel is watched. With none, nobody needs the emotes: nothing is
    /// loaded, refreshed or followed, and all of it is made up for when the first channel appears.
    pub fn set_in_use(&self, in_use: bool) {
        let was_idle = std::mem::replace(&mut self.inner.state.lock().idle, !in_use);
        if in_use {
            self.inner.ensure_global();
            if was_idle {
                self.inner.load_linked();
                self.inner.resolve_profile(false);
            }
        }
        self.inner.wake_live();
    }

    /// Resolves when no background load or save is in flight. Timers keep running.
    pub async fn wait_idle(&self) {
        self.inner.wait_idle().await;
    }

    /// Writes learned YouTube emoji now (call before the program exits).
    pub async fn flush(&self) {
        self.inner.save_youtube().await;
    }

    /// Whether any emote set has content. For status pages.
    pub fn has_emotes(&self) -> bool {
        let st = self.inner.state.lock();
        !st.global.is_empty() || st.sets.iter().any(|(_, m)| !m.is_empty())
    }

    /// Number of emotes in the global sets.
    pub fn global_len(&self) -> usize {
        self.inner.state.lock().global.len()
    }

    /// An emote with exactly this name: channel sets first, then global, then YouTube emoji.
    pub fn find(&self, name: &str) -> Option<EmoteRef> {
        if name.is_empty() {
            return None;
        }
        let st = self.inner.state.lock();
        let hit = |url: &str| Some(EmoteRef { name: name.to_string(), url: url.to_string() });
        st.sets
            .iter()
            .find_map(|(_, m)| m.get(name))
            .or_else(|| st.global.get(name))
            .or_else(|| st.youtube.get(name))
            .and_then(hit)
    }

    /// Search over everything loaded: exact name first, then names starting with the query, then
    /// names containing it (case-insensitive). An empty query lists emotes in load order.
    pub fn search(&self, query: &str, limit: usize) -> Vec<EmoteHit> {
        let (sets, global, youtube) = {
            let st = self.inner.state.lock();
            (st.sets.iter().map(|(_, m)| m.clone()).collect::<Vec<_>>(), st.global.clone(), st.youtube.clone())
        };
        let needle = query.trim().to_lowercase();
        let mut tiers: [Vec<EmoteHit>; 3] = [Vec::new(), Vec::new(), Vec::new()];
        let mut seen = std::collections::HashSet::new();
        let all = sets.iter().flat_map(|m| m.iter()).chain(global.iter()).chain(youtube.iter());
        for (name, url) in all {
            if !url.starts_with("https://") {
                continue;
            }
            let low = name.to_lowercase();
            let tier = if needle.is_empty() {
                2
            } else if low == needle {
                0
            } else if low.starts_with(&needle) {
                1
            } else if low.contains(&needle) {
                2
            } else {
                continue;
            };
            if !seen.insert((name, url)) {
                continue;
            }
            if let Some(list) = tiers.get_mut(tier) {
                list.push(EmoteHit { url: url.to_string(), name: name.to_string(), source: "emote" });
            }
            if needle.is_empty() && tiers[2].len() >= limit {
                break;
            }
        }
        tiers.into_iter().flatten().take(limit).collect()
    }

    fn load_channel(&self, spec: SetSpec) -> String {
        let key = spec.key.clone();
        let now = self.inner.now();
        self.inner.state.lock().touch(&key, now);
        self.inner.ensure_global();
        self.inner.load_set(Arc::new(spec));
        self.inner.wake_live();
        key
    }
}

impl Drop for Emotes {
    fn drop(&mut self) {
        self.inner.close();
        for timer in self.timers.iter().chain(self.live.lock().iter()) {
            timer.abort();
        }
    }
}

impl EmoteBook for Emotes {
    fn apply(&self, parts: Vec<Part>, channel: Option<&str>) -> Vec<Part> {
        let now = self.inner.now();
        let (set, link, global) = {
            let mut st = self.inner.state.lock();
            let set = channel.and_then(|key| st.set(key).cloned());
            if set.is_some()
                && let Some(key) = channel
            {
                st.touch(key, now);
            }
            (set, st.linked_set(now), st.global.clone())
        };
        replace_words(parts, &[set, link, Some(global)])
    }

    fn apply_youtube(&self, parts: Vec<Part>) -> Vec<Part> {
        let now = self.inner.now();
        let (link, kick) = {
            let mut st = self.inner.state.lock();
            if !st.youtube_on {
                drop(st);
                return parts;
            }
            let kick = st
                .kick_keys
                .clone()
                .into_iter()
                .find_map(|key| st.set(&key).filter(|m| !m.is_empty()).cloned().map(|m| (key, m)));
            if let Some((key, _)) = &kick {
                st.touch(key, now);
            }
            (st.linked_set(now), kick.map(|(_, m)| m))
        };
        replace_words(parts, &[link, kick])
    }

    fn apply_youtube_shortcodes(&self, parts: Vec<Part>) -> Vec<Part> {
        if !parts.iter().any(|p| matches!(p, Part::Text { v } if v.contains(':'))) {
            return parts;
        }
        let known = self.inner.state.lock().youtube.clone();
        replace_shortcodes(parts, &known)
    }

    fn learn_youtube(&self, shortcode: &str, url: &str) {
        if shortcode.is_empty() || url.is_empty() {
            return;
        }
        let mut st = self.inner.state.lock();
        if st.youtube.get(shortcode) == Some(url) {
            return;
        }
        let known = Arc::make_mut(&mut st.youtube);
        if known.len() >= YOUTUBE_MAX && !known.contains(shortcode) {
            known.drop_oldest(known.len() - YOUTUBE_MAX + YOUTUBE_DROP);
        }
        known.insert(shortcode.to_string(), url.to_string());
        st.youtube_dirty = true;
    }

    fn load_twitch_channel(&self, room_id: &str) -> String {
        if !is_plain_id(room_id) {
            log::warn!(target: "emotes", "ignoring a Twitch room id that is not an identifier");
            return format!("twitch:{room_id}");
        }
        self.load_channel(SetSpec::twitch(room_id))
    }

    fn load_kick_channel(&self, user_id: &str) -> String {
        if !is_plain_id(user_id) {
            log::warn!(target: "emotes", "ignoring a Kick user id that is not an identifier");
            return format!("kick:{user_id}");
        }
        let key = format!("kick:{user_id}");
        {
            let mut st = self.inner.state.lock();
            if !st.kick_keys.contains(&key) {
                st.kick_keys.push(key);
            }
        }
        self.load_channel(SetSpec::kick(user_id))
    }

    fn drop_kick_channel(&self, user_id: &str) {
        let key = format!("kick:{user_id}");
        {
            let mut st = self.inner.state.lock();
            st.kick_keys.retain(|k| *k != key);
            // Nobody shows this channel any more: stop refreshing and following it.
            st.set_used.remove(&key);
        }
        self.inner.wake_live();
    }
}

/// The global lists left on disk by an earlier run, used until fresh ones arrive.
fn preload_global(disk: &Disk, state: &mut State) {
    for service in [Service::Ffz, Service::Bttv, Service::Stv] {
        if let Some(map) = disk.read_set("global", service) {
            state.global_got.insert(service, Arc::new(map));
            state.stale.insert(("global".to_string(), service));
        }
    }
    let got: &Got = &state.global_got;
    if !got.is_empty() {
        let map = merge(got);
        log::info!(target: "emotes", "global emotes from the saved copy: {}", map.len());
        state.global = Arc::new(map);
    }
}

/// Once a minute: global sets, retries after failures, ten-minute refreshes, profile re-check;
/// none of it while no channel is watched.
async fn minute_tick(inner: std::sync::Weak<Inner>) {
    loop {
        tokio::time::sleep(RETRY).await;
        let Some(inner) = inner.upgrade() else { return };
        if !inner.state.lock().idle {
            inner.ensure_global();
            inner.retry_sets();
            inner.refresh_sets();
            inner.resolve_profile(false);
        }
        // Sets unused for an hour stop being followed live.
        inner.wake_live();
    }
}

async fn youtube_saver(inner: std::sync::Weak<Inner>) {
    loop {
        tokio::time::sleep(YOUTUBE_SAVE).await;
        let Some(inner) = inner.upgrade() else { return };
        inner.save_youtube().await;
    }
}

impl Inner {
    async fn save_youtube(self: &Arc<Self>) {
        let Some(path) = self.youtube_file.clone() else { return };
        let map = {
            let mut st = self.state.lock();
            if !std::mem::take(&mut st.youtube_dirty) {
                return;
            }
            st.youtube.clone()
        };
        self.blocking(move || write_youtube(&path, &map)).await;
    }
}
