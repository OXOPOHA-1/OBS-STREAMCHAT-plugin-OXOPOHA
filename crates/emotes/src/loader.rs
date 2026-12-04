//! Downloading, caching and refreshing emote sets.
//!
//! Rules, shared by the global and the per-channel sets:
//! - the providers of one set are asked in parallel and each keeps its own list, so one provider
//!   failing never erases what another delivered;
//! - "404" means the provider has no emotes for the channel: an empty list, not a failure;
//! - any other failure keeps the old data and the set is tried again by the one-minute tick;
//! - every list that arrives is written to disk and, after a restart, used until a fresh copy
//!   arrives.

use std::sync::Arc;
use std::time::Duration;

use tokio::task::JoinSet;

use crate::fetch::{FetchError, get_json};
use crate::live::stv::StvIds;
use crate::map::EmoteMap;
use crate::sources::{Service, SetSpec, Source, global_sources, merge};
use crate::state::{Inner, Pending, Slot, SlotGuard};

pub(crate) const GLOBAL_TTL_MS: u64 = 60 * 60 * 1000;
/// Channel sets and the linked set are reloaded this often, so new emotes show up without a restart.
pub(crate) const SET_TTL_MS: u64 = 10 * 60 * 1000;
/// A set nobody asked for within this time (its channel left the settings) is not refreshed.
pub(crate) const UNUSED_MS: u64 = 60 * 60 * 1000;
pub(crate) const RETRY: Duration = Duration::from_secs(60);
const RETRY_MS: u64 = 60 * 1000;
const FETCH_TIMEOUT: Duration = Duration::from_secs(20);

type Fetched = Vec<(Service, Option<Arc<EmoteMap>>)>;

impl Inner {
    /// Downloads one provider's list (`None`: failed), updating the disk copy.
    async fn fetch_source(self: Arc<Self>, key: String, src: Source) -> (Service, Option<Arc<EmoteMap>>) {
        let service = src.service;
        match get_json(&*self.http, &src.url, FETCH_TIMEOUT).await {
            Ok(json) => match (src.parse)(&json) {
                Some(map) => {
                    if let Some(ids) = src.ids {
                        self.set_stv_ids(&key, Some(ids(&json)));
                    }
                    self.state.lock().stale.remove(&(key.clone(), service));
                    let map = Arc::new(map);
                    if let Some(disk) = self.disk.clone() {
                        let (key, map) = (key.clone(), map.clone());
                        self.blocking(move || disk.write_set(&key, service, &map)).await;
                    }
                    (service, Some(map))
                }
                None => {
                    log::warn!(target: "emotes", "{key}: unexpected answer from {}", src.url);
                    (service, None)
                }
            },
            Err(FetchError::NotFound) => {
                if src.ids.is_some() {
                    self.set_stv_ids(&key, None);
                }
                self.state.lock().stale.remove(&(key.clone(), service));
                if let Some(disk) = self.disk.clone() {
                    self.blocking(move || disk.remove_set(&key, service)).await;
                }
                (service, Some(Arc::new(EmoteMap::new())))
            }
            Err(e) => {
                log::debug!(target: "emotes", "{key}: {}: {e}", src.url);
                (service, None)
            }
        }
    }

    /// Records which 7TV set and user a set key follows; wakes the live connection on a change.
    fn set_stv_ids(&self, key: &str, ids: Option<StvIds>) {
        let changed = {
            let mut st = self.state.lock();
            if !st.set_spec.contains_key(key) {
                return;
            }
            match ids {
                Some(ids) => st.stv_ids.insert(key.to_string(), ids.clone()).as_ref() != Some(&ids),
                None => st.stv_ids.remove(key).is_some(),
            }
        };
        if changed {
            self.wake_live();
        }
    }

    /// Downloads several lists in parallel. A provider that did not answer is `None`.
    async fn fetch_all(self: &Arc<Self>, key: &str, want: Vec<Source>) -> Fetched {
        let mut tasks = JoinSet::new();
        for src in want {
            tasks.spawn_on(self.clone().fetch_source(key.to_string(), src), &self.rt);
        }
        let mut out = Vec::new();
        while let Some(done) = tasks.join_next().await {
            if let Ok(result) = done {
                out.push(result);
            }
        }
        out
    }

    // ---- global sets ----------------------------------------------------------------------

    /// Loads the global sets (FrankerFaceZ, BetterTTV, 7TV) if they are older than an hour.
    /// Attempts are at least half a minute apart; while one runs, a second call joins it.
    pub(crate) fn ensure_global(self: &Arc<Self>) -> Pending {
        let now = self.now();
        let mut st = self.state.lock();
        if let Some(job) = &st.global_job {
            return job.clone();
        }
        let fresh = st.global_loaded_at.is_some_and(|t| now.saturating_sub(t) < GLOBAL_TTL_MS);
        let just_tried = st.global_tried_at.is_some_and(|t| now.saturating_sub(t) < RETRY_MS / 2);
        if fresh || just_tried {
            return Pending::done();
        }
        st.global_tried_at = Some(now);
        // Until the first complete load only what is missing (or only on disk) is downloaded;
        // after it, everything is refreshed.
        let complete_once = st.global_loaded_at.is_some();
        let want: Vec<Source> = global_sources()
            .into_iter()
            .filter(|s| {
                complete_once
                    || !st.global_got.contains_key(&s.service)
                    || st.stale.contains(&("global".to_string(), s.service))
            })
            .collect();
        let (pending, done) = Pending::channel();
        st.global_job = Some(pending.clone());
        drop(st);
        let guard = SlotGuard { inner: self.clone(), slot: Slot::Global, _done: done };
        let this = self.clone();
        self.spawn(async move {
            let _guard = guard;
            this.run_global(want).await;
        });
        pending
    }

    async fn run_global(self: Arc<Self>, want: Vec<Source>) {
        let asked = want.len();
        let results = self.fetch_all("global", want).await;
        let failed = results.len() < asked || results.iter().any(|(_, m)| m.is_none());
        let now = self.now();
        let (urls, count, log_it) = {
            let mut st = self.state.lock();
            for (service, map) in results {
                if let Some(map) = map {
                    st.global_got.insert(service, map);
                }
            }
            let map = Arc::new(merge(&st.global_got));
            let count = map.len();
            let urls: Vec<String> = map.iter().map(|(_, u)| u.to_string()).collect();
            if !map.is_empty() {
                st.global = map;
            }
            if !failed {
                st.global_loaded_at = Some(now);
            }
            let log_it = !failed || !st.global_failed;
            st.global_failed = failed;
            (urls, count, log_it)
        };
        self.prefetch(urls);
        if log_it {
            let note = if failed { " (incomplete, retrying every minute)" } else { "" };
            log::info!(target: "emotes", "global emotes: {count}{note}");
        }
    }

    // ---- channel and linked sets ----------------------------------------------------------

    /// Starts (or joins) loading a set. A set that is complete and younger than ten minutes is
    /// left alone; one that is complete but older is reloaded in full, keeping the old copy of
    /// any provider that does not answer.
    pub(crate) fn load_set(self: &Arc<Self>, spec: Arc<SetSpec>) -> Pending {
        let key = spec.key.clone();
        let now = self.now();
        let mut st = self.state.lock();
        st.set_spec.insert(key.clone(), spec.clone());
        if let Some(job) = st.set_jobs.get(&key) {
            return job.clone();
        }
        let has_map = st.set(&key).is_some();
        let had = has_map && !st.retry.contains(&key);
        if had && st.set_at.get(&key).is_some_and(|t| now.saturating_sub(*t) < SET_TTL_MS) {
            return Pending::done();
        }
        st.set_got.entry(key.clone()).or_default();
        let (pending, done) = Pending::channel();
        st.set_jobs.insert(key.clone(), pending.clone());
        drop(st);
        let guard = SlotGuard { inner: self.clone(), slot: Slot::Set(key), _done: done };
        let this = self.clone();
        self.spawn(async move {
            let _guard = guard;
            this.run_set(spec, has_map, had).await;
        });
        pending
    }

    /// The stale copy on disk for the providers of a set that has nothing in memory yet.
    async fn restore_from_disk(self: &Arc<Self>, spec: &SetSpec) {
        let Some(disk) = self.disk.clone() else { return };
        let missing: Vec<Service> = {
            let st = self.state.lock();
            let got = st.set_got.get(&spec.key);
            spec.sources.iter().map(|s| s.service).filter(|s| !got.is_some_and(|g| g.contains_key(s))).collect()
        };
        let key = spec.key.clone();
        let found = self
            .blocking(move || {
                missing.into_iter().filter_map(|s| disk.read_set(&key, s).map(|m| (s, Arc::new(m)))).collect::<Vec<_>>()
            })
            .await
            .unwrap_or_default();
        if found.is_empty() {
            return;
        }
        let mut guard = self.state.lock();
        let st = &mut *guard;
        if !st.set_spec.contains_key(&spec.key) {
            return;
        }
        let got = st.set_got.entry(spec.key.clone()).or_default();
        let mut any = false;
        for (service, map) in found {
            if let std::collections::hash_map::Entry::Vacant(slot) = got.entry(service) {
                slot.insert(map);
                st.stale.insert((spec.key.clone(), service));
                any = true;
            }
        }
        if any && st.set(&spec.key).is_none() {
            let merged = Arc::new(st.set_got.get(&spec.key).map(merge).unwrap_or_default());
            st.put_set(&spec.key, merged);
        }
    }

    async fn run_set(self: Arc<Self>, spec: Arc<SetSpec>, has_map: bool, had: bool) {
        let key = spec.key.clone();
        if !has_map {
            self.restore_from_disk(&spec).await;
        }
        let (want, before, gens) = {
            let st = self.state.lock();
            let gens: Vec<(Service, u64)> =
                spec.sources.iter().map(|s| (s.service, st.live_gen_of(&key, s.service))).collect();
            let got = st.set_got.get(&key);
            let want: Vec<Source> = spec
                .sources
                .iter()
                .filter(|s| {
                    had || !got.is_some_and(|g| g.contains_key(&s.service))
                        || st.stale.contains(&(key.clone(), s.service))
                })
                .cloned()
                .collect();
            (want, if had { st.set(&key).cloned() } else { None }, gens)
        };
        let asked = want.len();
        let results = self.fetch_all(&key, want).await;
        let failed = results.len() < asked || results.iter().any(|(_, m)| m.is_none());
        let now = self.now();

        let mut kept_live = Vec::new();
        let fresh_urls = {
            let mut guard = self.state.lock();
            let st = &mut *guard;
            if !st.set_spec.contains_key(&key) {
                return; // dropped while loading (the link in the settings changed)
            }
            for (service, map) in results {
                // A live update arrived while downloading: the download may predate it.
                if gens.iter().any(|(s, g)| *s == service && *g != st.live_gen_of(&key, service)) {
                    kept_live.push(service);
                    continue;
                }
                if let Some(map) = map {
                    st.set_got.entry(key.clone()).or_default().insert(service, map);
                }
            }
            let got = st.set_got.entry(key.clone()).or_default();
            let map = Arc::new(merge(got));
            st.put_set(&key, map.clone());
            let fresh: Vec<String> = map
                .iter()
                .filter(|(name, url)| before.as_ref().is_none_or(|b| b.get(name) != Some(*url)))
                .map(|(_, url)| url.to_string())
                .collect();
            if failed && had {
                // The refresh failed: keep working with the old set, try again in ten minutes.
                st.set_at.insert(key.clone(), now);
            } else if failed {
                if st.retry.insert(key.clone()) {
                    log::info!(target: "emotes", "{} {} (incomplete, retrying every minute)", spec.label, map.len());
                }
            } else {
                st.retry.remove(&key);
                st.set_at.insert(key.clone(), now);
                if !had || before.as_ref().map(|b| b.len()) != Some(map.len()) {
                    log::info!(target: "emotes", "{} {}", spec.label, map.len());
                }
            }
            fresh
        };
        self.prefetch(fresh_urls);
        for service in kept_live {
            self.persist_live(&key, service);
        }
    }

    /// Reloads a set in full now, whatever its age (its 7TV user switched sets, or live updates
    /// may have been missed). A load already running is waited for, then loading starts again.
    pub(crate) fn reload_set(self: &Arc<Self>, key: &str) {
        let (spec, running) = {
            let mut st = self.state.lock();
            let Some(spec) = st.set_spec.get(key).cloned() else { return };
            st.set_at.remove(key);
            (spec, st.set_jobs.get(key).cloned())
        };
        match running {
            None => {
                self.load_set(spec);
            }
            Some(job) => {
                let this = self.clone();
                self.spawn(async move {
                    job.wait().await;
                    this.state.lock().set_at.remove(&spec.key);
                    this.load_set(spec);
                });
            }
        }
    }

    /// Sets that are due: every ten minutes, while someone used them in the last hour.
    pub(crate) fn refresh_sets(self: &Arc<Self>) {
        let now = self.now();
        let due: Vec<Arc<SetSpec>> = {
            let st = self.state.lock();
            st.set_spec
                .iter()
                .filter(|(key, _)| !st.set_jobs.contains_key(*key) && !st.retry.contains(*key))
                .filter(|(key, _)| !st.set_at.get(*key).is_some_and(|t| now.saturating_sub(*t) < SET_TTL_MS))
                .filter(|(key, _)| st.set_used.get(*key).is_some_and(|t| now.saturating_sub(*t) <= UNUSED_MS))
                .map(|(_, spec)| spec.clone())
                .collect()
        };
        for spec in due {
            self.load_set(spec);
        }
    }

    /// Reloads every set whose last load was incomplete.
    pub(crate) fn retry_sets(self: &Arc<Self>) {
        let specs: Vec<Arc<SetSpec>> = {
            let st = self.state.lock();
            st.retry.iter().filter_map(|key| st.set_spec.get(key).cloned()).collect()
        };
        for spec in specs {
            self.load_set(spec);
        }
    }
}
