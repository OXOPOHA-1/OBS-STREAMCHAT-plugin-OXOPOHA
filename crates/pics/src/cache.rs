//! The image cache: memory, disk and a download scheduler behind one `get`.
//!
//! Pages never load emote, badge or emoji images from the internet directly: they ask the local
//! server (`/pic`), which answers from memory or disk, or downloads the image once and keeps it.
//! An answer is never held long, because a browser opens only six connections per host and one
//! slow image must not hold up the others: when the image is not ready in time the page gets
//! "pending" and a [`PicEvent`] later, when it is.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use parking_lot::Mutex;
use serde::Serialize;
use streamchat_core::clock::Clock;
use streamchat_core::net::Http;
use streamchat_core::services::Prefetch;
use tokio::runtime::Handle;
use tokio::sync::{oneshot, watch};
use tokio::task::JoinSet;
use tokio::time::{Instant, sleep, timeout_at};

use crate::disk::{self, DiskEntry, LITE, key_of};
use crate::fetch::{Cause, FetchError, Fetched, MAX_FILE, TOTAL, TRIES};
use crate::hosts::{self, host_of};
use crate::kind::{Kind, intact, sniff};
use crate::recent::Recent;
use crate::variants::{Variant, variants};

/// How long `/pic` waits for an image before answering "pending".
pub const HOLD: Duration = Duration::from_secs(3);
/// The same for panel pages, which do not listen to [`PicEvent`]s.
pub const HOLD_PANEL: Duration = Duration::from_secs(30);

const MEM_MAX: usize = 40 * 1024 * 1024;
const DISK_MAX: u64 = 300 * 1024 * 1024;
const DISK_KEEP: u64 = 240 * 1024 * 1024;
const HIGH_SLOTS: usize = 8;
const LOW_SLOTS: usize = 2;
/// Downloads from one host at once: one dead host must not take every slot.
const PER_HOST: usize = 4;
/// Background downloads per session.
const LOW_MAX: usize = 3000;
/// Background downloads wait this long after start, so they do not disturb the first checks of
/// the connection to YouTube.
const LOW_DELAY: Duration = Duration::from_secs(60);
const FAILED_NET: Duration = Duration::from_secs(10);
const FAILED_FATAL: Duration = Duration::from_secs(30 * 60);
const FAILED_REMEMBERED: usize = 2000;
/// A stand-in shown for this long is replaced by the real image the next time it is used.
const DEGRADED_FOR: Duration = Duration::from_secs(15 * 60);
/// A host that recently cut large files short is treated as such for this long.
const CAPPED_FOR: Duration = Duration::from_secs(10 * 60);
/// A real image at least this big passing again means large files get through once more.
const UNCAPPING_SIZE: usize = 32 * 1024;
const UPGRADE_SLOTS: usize = 2;
/// A file's "last used" time is written to disk at most this often.
const TOUCH_EVERY_MS: u64 = 60 * 60 * 1000;
/// "Could not load" is sent at most this often per image (later ones are delayed, not dropped).
const FAIL_NOTICE_GAP: Duration = Duration::from_secs(2);
const FAIL_NOTICES_REMEMBERED: usize = 1000;
const STATS_EVERY: Duration = Duration::from_secs(10 * 60);

/// A ready image.
#[derive(Clone, Debug)]
pub struct Pic {
    pub bytes: Arc<[u8]>,
    pub kind: Kind,
    /// A smaller or motionless stand-in; the real image will follow with [`PicEvent::Upgraded`].
    pub degraded: bool,
}

impl Pic {
    pub fn mime(&self) -> &'static str {
        self.kind.mime()
    }

    /// The `Cache-Control` value to serve it with: stand-ins must not stick in the browser cache.
    pub fn cache_control(&self) -> &'static str {
        if self.degraded { "no-store" } else { "max-age=604800" }
    }
}

/// The answer to a `/pic` request.
#[derive(Clone, Debug)]
pub enum PicReply {
    /// `200` with the image (`X-Content-Type-Options: nosniff`, [`Pic::cache_control`]).
    Ready(Pic),
    /// `503`, `Cache-Control: no-store`, `Retry-After: 5`: still downloading; a [`PicEvent`] follows.
    Pending,
    /// `502`, `Cache-Control: no-store`. `fatal`: the image does not exist, do not ask again soon.
    Failed { fatal: bool },
    /// `400`: not an `https:` URL on an allowed host.
    NotAllowed,
}

impl PicReply {
    /// The HTTP status for this answer.
    pub fn status(&self) -> u16 {
        match self {
            PicReply::Ready(_) => 200,
            PicReply::Pending => 503,
            PicReply::Failed { .. } => 502,
            PicReply::NotAllowed => 400,
        }
    }
}

/// News for open pages, sent as the SSE event `pic`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PicEvent {
    /// `{u, ok: true}`: an image that was pending is ready.
    Ready { u: String },
    /// `{u, ok: true, upgraded: true}`: the real image replaced a stand-in; reload it.
    Upgraded { u: String },
    /// `{u, ok: false, fatal}`: it did not download; `fatal` means it does not exist.
    Failed { u: String, fatal: bool },
}

impl PicEvent {
    pub fn url(&self) -> &str {
        match self {
            PicEvent::Ready { u } | PicEvent::Upgraded { u } | PicEvent::Failed { u, .. } => u,
        }
    }
}

impl Serialize for PicEvent {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Wire<'a> {
            u: &'a str,
            ok: bool,
            #[serde(skip_serializing_if = "Option::is_none")]
            upgraded: Option<bool>,
            #[serde(skip_serializing_if = "Option::is_none")]
            fatal: Option<bool>,
        }
        let wire = match self {
            PicEvent::Ready { u } => Wire { u, ok: true, upgraded: None, fatal: None },
            PicEvent::Upgraded { u } => Wire { u, ok: true, upgraded: Some(true), fatal: None },
            PicEvent::Failed { u, fatal } => Wire { u, ok: false, upgraded: None, fatal: Some(*fatal) },
        };
        wire.serialize(s)
    }
}

/// Download counts since the last periodic log line.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct PicCounters {
    pub got: u64,
    pub slow: u64,
    pub failed: u64,
    pub degraded: u64,
}

/// The cache's state for the diagnostic report.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PicStats {
    pub last10min: PicCounters,
    pub disk: usize,
    #[serde(rename = "diskMB")]
    pub disk_mb: u64,
    pub memory: usize,
    #[serde(rename = "memoryMB")]
    pub memory_mb: u64,
    pub loading: usize,
    pub queued: usize,
    pub upgrades: usize,
    /// Host → images from it that recently failed and are not retried yet.
    pub failed_now: BTreeMap<String, u32>,
    /// Hosts currently known to cut large files short.
    pub capped: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Priority {
    /// Needed now: a message on screen or about to be.
    High,
    /// Ahead of time, when nothing else is waiting.
    Low,
}

/// Why a download failed, as far as pages care.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Failure {
    fatal: bool,
}

type Outcome = Result<Pic, Failure>;

struct Job {
    priority: Priority,
    started: bool,
    host: String,
    done: watch::Sender<Option<Outcome>>,
}

struct MemEntry {
    bytes: Arc<[u8]>,
    kind: Kind,
    degraded: Option<Instant>,
    tick: u64,
}

impl MemEntry {
    fn pic(&self) -> Pic {
        Pic { bytes: Arc::clone(&self.bytes), kind: self.kind, degraded: self.degraded.is_some() }
    }
}

#[derive(Clone, Copy)]
struct FailedUntil {
    until: Instant,
    fatal: bool,
}

/// Sizes that tests shrink.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits {
    pub mem_max: usize,
    pub disk_max: u64,
    pub disk_keep: u64,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { mem_max: MEM_MAX, disk_max: DISK_MAX, disk_keep: DISK_KEEP }
    }
}

struct State {
    mem: HashMap<String, MemEntry>,
    /// Use order of `mem`: tick → key.
    mem_order: BTreeMap<u64, String>,
    mem_tick: u64,
    mem_bytes: usize,
    disk: HashMap<String, DiskEntry>,
    disk_bytes: u64,
    jobs: HashMap<String, Job>,
    queue: VecDeque<String>,
    active_high: usize,
    active_low: usize,
    per_host: HashMap<String, usize>,
    failed: Recent<String, FailedUntil>,
    low_count: usize,
    low_from: Instant,
    capped: HashMap<String, Instant>,
    no_ranges: HashSet<String>,
    up_queue: VecDeque<String>,
    upgrading: HashSet<String>,
    up_tries: Recent<String, u32>,
    counters: PicCounters,
    /// Pending answers whose outcome will be announced.
    waiting: HashSet<String>,
    fail_sent: Recent<String, Instant>,
    fail_later: HashSet<String>,
}

impl State {
    fn new(low_from: Instant) -> State {
        State {
            mem: HashMap::new(),
            mem_order: BTreeMap::new(),
            mem_tick: 0,
            mem_bytes: 0,
            disk: HashMap::new(),
            disk_bytes: 0,
            jobs: HashMap::new(),
            queue: VecDeque::new(),
            active_high: 0,
            active_low: 0,
            per_host: HashMap::new(),
            failed: Recent::new(FAILED_REMEMBERED),
            low_count: 0,
            low_from,
            capped: HashMap::new(),
            no_ranges: HashSet::new(),
            up_queue: VecDeque::new(),
            upgrading: HashSet::new(),
            up_tries: Recent::new(FAILED_REMEMBERED),
            counters: PicCounters::default(),
            waiting: HashSet::new(),
            fail_sent: Recent::new(FAIL_NOTICES_REMEMBERED),
            fail_later: HashSet::new(),
        }
    }
}

pub(crate) struct Inner {
    dir: PathBuf,
    pub(crate) http: Arc<dyn Http>,
    pub(crate) rt: Handle,
    clock: Arc<dyn Clock>,
    notify: Box<dyn Fn(PicEvent) + Send + Sync>,
    limits: Limits,
    state: Mutex<State>,
    tasks: Mutex<JoinSet<()>>,
    stopped: AtomicBool,
    scanned: watch::Sender<bool>,
    /// File writes and deletions not finished yet.
    file_ops: AtomicUsize,
}

/// Counts a file operation as running until it is dropped: when it ends, is aborted, or its task
/// is never started because the cache stopped.
struct FileOp(Arc<Inner>);

impl FileOp {
    fn start(inner: &Arc<Inner>) -> FileOp {
        inner.file_ops.fetch_add(1, Ordering::SeqCst);
        FileOp(Arc::clone(inner))
    }
}

impl Drop for FileOp {
    fn drop(&mut self) {
        self.0.file_ops.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The image cache. Dropping it stops every download and timer it started.
pub struct Pics {
    inner: Arc<Inner>,
}

impl Pics {
    /// Opens the cache in `dir` (created when the first image is saved) and lists what is already
    /// there in the background. `notify` receives the `pic` events for open pages.
    pub fn new(
        dir: impl Into<PathBuf>,
        http: Arc<dyn Http>,
        rt: Handle,
        clock: Arc<dyn Clock>,
        notify: impl Fn(PicEvent) + Send + Sync + 'static,
    ) -> Pics {
        Pics::with_limits(dir.into(), http, rt, clock, Box::new(notify), Limits::default())
    }

    pub(crate) fn with_limits(
        dir: PathBuf,
        http: Arc<dyn Http>,
        rt: Handle,
        clock: Arc<dyn Clock>,
        notify: Box<dyn Fn(PicEvent) + Send + Sync>,
        limits: Limits,
    ) -> Pics {
        let low_from = {
            let _runtime = rt.enter();
            Instant::now() + LOW_DELAY
        };
        let inner = Arc::new(Inner {
            dir,
            http,
            rt,
            clock,
            notify,
            limits,
            state: Mutex::new(State::new(low_from)),
            tasks: Mutex::new(JoinSet::new()),
            stopped: AtomicBool::new(false),
            scanned: watch::Sender::new(false),
            file_ops: AtomicUsize::new(0),
        });
        inner.start_background();
        Pics { inner }
    }

    /// `true` when `url` is an `https:` URL on an allowed image host.
    pub fn allowed(&self, url: &str) -> bool {
        hosts::allowed(url)
    }

    /// `true` while large files do not get through from the server of `url`.
    pub fn is_slow(&self, url: &str) -> bool {
        self.inner.is_capped(&host_of(url))
    }

    /// The image for a `/pic` request: from memory, from disk, or downloaded, waiting at most
    /// `hold` ([`HOLD`] or [`HOLD_PANEL`]) for a download. After `Pending` or `Failed`, a
    /// [`PicEvent`] tells pages how it ended.
    pub async fn get(&self, url: &str, hold: Duration) -> PicReply {
        let Some(url) = hosts::normalize(url) else { return PicReply::NotAllowed };
        let inner = &self.inner;
        let deadline = Instant::now() + hold;
        // The lookup itself may wait for the start-up scan or a slow disk: it runs as its own task
        // so that the hold covers it too, and it still ends with an event when it outlasts the hold.
        let me = Arc::clone(inner);
        let key_url = url.clone();
        let mut lookup = inner.spawn_with_result(async move { me.lookup(&key_url, Priority::High).await });
        let rx = match timeout_at(deadline, &mut lookup).await {
            Ok(Ok(Lookup::Ready(pic))) => return PicReply::Ready(pic),
            Ok(Ok(Lookup::Failed(failure))) => {
                inner.announce_failure(&url, failure.fatal);
                return PicReply::Failed { fatal: failure.fatal };
            }
            Ok(Ok(Lookup::Job(rx))) => rx,
            // The cache has stopped.
            Ok(Err(_)) => return PicReply::Pending,
            Err(_) => {
                inner.announce_when_done(url, async move {
                    match lookup.await {
                        Ok(Lookup::Ready(pic)) => Ok(pic),
                        Ok(Lookup::Failed(failure)) => Err(failure),
                        Ok(Lookup::Job(rx)) => outcome_of(rx).await,
                        Err(_) => Err(Failure { fatal: false }),
                    }
                });
                return PicReply::Pending;
            }
        };
        match timeout_at(deadline, outcome_of(rx.clone())).await {
            Ok(Ok(pic)) => PicReply::Ready(pic),
            Ok(Err(failure)) => {
                inner.announce_failure(&url, failure.fatal);
                PicReply::Failed { fatal: failure.fatal }
            }
            Err(_) => {
                inner.announce_when_done(url, outcome_of(rx));
                PicReply::Pending
            }
        }
    }

    /// The cache's state for the diagnostic report.
    pub fn stats(&self) -> PicStats {
        self.inner.stats()
    }

    /// Stops every download and timer. Also done on drop.
    pub fn stop(&self) {
        {
            // Under the lock, so that no task can be added between the flag and the abort.
            let mut tasks = self.inner.tasks.lock();
            self.inner.stopped.store(true, Ordering::SeqCst);
            tasks.abort_all();
        }
        // Nobody may wait for a directory scan that will never finish.
        self.inner.scanned.send_replace(true);
    }

    #[cfg(test)]
    pub(crate) fn inner(&self) -> &Arc<Inner> {
        &self.inner
    }
}

impl Drop for Pics {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Prefetch for Pics {
    /// Downloads images ahead of time: `urgent` ones (a message about to be shown, filter
    /// replacements) right away, the others (whole emote sets) in the background.
    fn prefetch(&self, urls: Vec<String>, urgent: bool) {
        let priority = if urgent { Priority::High } else { Priority::Low };
        let inner = &self.inner;
        if *inner.scanned.borrow() {
            inner.prefetch(urls, priority);
            return;
        }
        let mut scanned = inner.scanned.subscribe();
        let me = Arc::clone(inner);
        inner.spawn(async move {
            if scanned.wait_for(|done| *done).await.is_ok() {
                me.prefetch(urls, priority);
            }
        });
    }
}

/// Where an image will come from.
enum Lookup {
    Ready(Pic),
    Failed(Failure),
    Job(watch::Receiver<Option<Outcome>>),
}

/// One step of a lookup, decided under the lock.
enum Step {
    /// In memory; `true`: start fetching the real image behind this stand-in.
    Ready(Pic, bool),
    /// On disk under this key (the key itself or its `-lite` form).
    Disk(String, DiskEntry),
    Failed(Failure),
    /// Downloading; `true`: the queue needs a pump.
    Job(watch::Receiver<Option<Outcome>>, bool),
}

/// Waits for a download's outcome. A download that vanished (the cache stopped) counts as a
/// network failure.
async fn outcome_of(mut rx: watch::Receiver<Option<Outcome>>) -> Outcome {
    match rx.wait_for(Option::is_some).await {
        Ok(done) => done.clone().unwrap_or(Err(Failure { fatal: false })),
        Err(_) => Err(Failure { fatal: false }),
    }
}

impl Inner {
    /// Runs `task` until it ends or the cache stops. After [`Pics::stop`] nothing new starts.
    fn spawn(self: &Arc<Self>, task: impl Future<Output = ()> + Send + 'static) {
        let mut tasks = self.tasks.lock();
        if self.stopped.load(Ordering::SeqCst) {
            return;
        }
        while tasks.try_join_next().is_some() {}
        tasks.spawn_on(task, &self.rt);
    }

    /// Runs `task` as a tracked task and hands its result over a channel.
    fn spawn_with_result<T: Send + 'static>(
        self: &Arc<Self>,
        task: impl Future<Output = T> + Send + 'static,
    ) -> oneshot::Receiver<T> {
        let (tx, rx) = oneshot::channel();
        self.spawn(async move {
            let _ = tx.send(task.await);
        });
        rx
    }

    fn emit(&self, event: PicEvent) {
        if catch_unwind(AssertUnwindSafe(|| (self.notify)(event))).is_err() {
            log::warn!(target: "pics", "the pic event handler panicked");
        }
    }

    fn start_background(self: &Arc<Self>) {
        let me = Arc::clone(self);
        self.spawn(async move {
            let dir = me.dir.clone();
            let found = tokio::task::spawn_blocking(move || disk::scan(&dir, MAX_FILE)).await.unwrap_or_default();
            let doomed = {
                let mut st = me.state.lock();
                for (key, entry) in found {
                    st.disk_bytes += entry.size;
                    st.disk.insert(key, entry);
                }
                me.prune_if_needed(&mut st)
            };
            me.delete_files(doomed);
            me.scanned.send_replace(true);
        });
        let me = Arc::clone(self);
        self.spawn(async move {
            sleep(LOW_DELAY + Duration::from_millis(50)).await;
            me.pump();
        });
        let me = Arc::clone(self);
        self.spawn(async move {
            loop {
                sleep(STATS_EVERY).await;
                me.log_counters();
            }
        });
    }

    /// One line per ten minutes about how downloads went, for "emotes do not load" reports.
    fn log_counters(&self) {
        let (c, files, bytes) = {
            let mut st = self.state.lock();
            (std::mem::take(&mut st.counters), st.disk.len(), st.disk_bytes)
        };
        if c.got > 0 || c.failed > 0 {
            log::info!(
                target: "pics",
                "images: {} downloaded ({} slowly, {} as stand-ins), {} failed; {} on disk ({} MB)",
                c.got,
                c.slow,
                c.degraded,
                c.failed,
                files,
                mb(bytes)
            );
        }
    }

    fn stats(&self) -> PicStats {
        let now = Instant::now();
        let st = self.state.lock();
        let mut failed_now = BTreeMap::new();
        for (url, f) in st.failed.iter() {
            if f.until > now {
                *failed_now.entry(host_of(url)).or_insert(0) += 1;
            }
        }
        let mut capped: Vec<String> = st.capped.iter().filter(|(_, t)| **t > now).map(|(h, _)| h.clone()).collect();
        capped.sort();
        PicStats {
            last10min: st.counters.clone(),
            disk: st.disk.len(),
            disk_mb: mb(st.disk_bytes),
            memory: st.mem.len(),
            memory_mb: mb(st.mem_bytes as u64),
            loading: st.jobs.len(),
            queued: st.queue.len(),
            upgrades: st.up_queue.len(),
            failed_now,
            capped,
        }
    }

    async fn wait_scanned(&self) {
        let mut rx = self.scanned.subscribe();
        let _ = rx.wait_for(|done| *done).await;
    }

    /// Memory, then disk (the real image, then a stand-in), then a running or new download.
    async fn lookup(self: &Arc<Self>, url: &str, priority: Priority) -> Lookup {
        self.wait_scanned().await;
        let key = key_of(url);
        loop {
            match self.lookup_step(url, &key, priority) {
                Step::Ready(pic, upgrade) => {
                    if upgrade {
                        self.queue_upgrade(url);
                    }
                    return Lookup::Ready(pic);
                }
                Step::Failed(failure) => return Lookup::Failed(failure),
                Step::Job(rx, pump) => {
                    if pump {
                        self.pump();
                    }
                    return Lookup::Job(rx);
                }
                Step::Disk(disk_key, entry) => {
                    if let Some(pic) = self.load_from_disk(url, &key, &disk_key, &entry, priority).await {
                        return Lookup::Ready(pic);
                    }
                }
            }
        }
    }

    fn lookup_step(&self, url: &str, key: &str, priority: Priority) -> Step {
        let now = Instant::now();
        let mut st = self.state.lock();
        if let Some(pic) = st.touch_mem(key) {
            // A stand-in on screen (or shown for a while) gets the real image in the background;
            // meanwhile it is still better than an empty space.
            let expired = st.mem.get(key).and_then(|m| m.degraded).is_some_and(|until| now > until);
            let upgrade = pic.degraded && (priority == Priority::High || expired);
            return Step::Ready(pic, upgrade);
        }
        for disk_key in [key.to_string(), format!("{key}{LITE}")] {
            if let Some(entry) = st.disk.get(&disk_key) {
                return Step::Disk(disk_key, entry.clone());
            }
        }
        if !st.jobs.contains_key(url)
            && let Some(f) = st.failed.get(&url.to_string()).filter(|f| f.until > now)
        {
            return Step::Failed(Failure { fatal: f.fatal });
        }
        let (rx, pump) = st.ensure_job(url, priority);
        Step::Job(rx, pump)
    }

    /// Reads a cached file. A file that is missing, foreign or damaged is forgotten (and deleted),
    /// and the lookup goes on as if it had never been there.
    async fn load_from_disk(
        self: &Arc<Self>,
        url: &str,
        key: &str,
        disk_key: &str,
        entry: &DiskEntry,
        priority: Priority,
    ) -> Option<Pic> {
        let path = self.dir.join(&entry.file);
        let now_ms = self.clock.now_ms();
        let touch = now_ms.saturating_sub(entry.used_ms) > TOUCH_EVERY_MS;
        let kind = entry.kind;
        let read = tokio::task::spawn_blocking(move || {
            let bytes = disk::read(&path, MAX_FILE).ok()?;
            if sniff(&bytes) != Some(kind) || !intact(&bytes, kind) {
                disk::remove(&path);
                return None;
            }
            if touch {
                disk::touch(&path, now_ms);
            }
            Some(bytes)
        })
        .await
        .ok()
        .flatten();
        let mut st = self.state.lock();
        let Some(bytes) = read else {
            log::debug!(target: "pics", "dropping unreadable cache file {}", entry.file);
            st.forget_disk(disk_key);
            return None;
        };
        if touch && let Some(e) = st.disk.get_mut(disk_key) {
            e.used_ms = now_ms;
        }
        let lite = disk_key != key;
        let degraded = lite.then(|| Instant::now() + DEGRADED_FOR);
        let pic = st.remember(key, Arc::from(bytes), kind, degraded, self.limits.mem_max);
        drop(st);
        // A stand-in from last time: show it now, fetch the real image in the background.
        if lite && priority == Priority::High {
            self.queue_upgrade(url);
        }
        Some(pic)
    }

    fn prefetch(self: &Arc<Self>, urls: Vec<String>, priority: Priority) {
        let now = Instant::now();
        let mut pump = false;
        {
            let mut st = self.state.lock();
            for url in urls {
                let Some(url) = hosts::normalize(&url) else { continue };
                let recently_failed = st.failed.get(&url).is_some_and(|f| f.until > now);
                if st.has(&url) || recently_failed {
                    continue;
                }
                if priority == Priority::Low {
                    st.low_count += 1;
                    if st.low_count > LOW_MAX {
                        break;
                    }
                }
                pump |= st.ensure_job(&url, priority).1;
            }
        }
        if pump {
            self.pump();
        }
    }

    /// Starts queued downloads while slots are free: urgent ones first, background ones only
    /// when nothing urgent waits and the start-up delay is over.
    fn pump(self: &Arc<Self>) {
        let mut start = Vec::new();
        {
            let mut st = self.state.lock();
            while let Some(url) = st.next_to_start() {
                let Some(job) = st.jobs.get_mut(&url) else { continue };
                job.started = true;
                let (priority, host) = (job.priority, job.host.clone());
                match priority {
                    Priority::High => st.active_high += 1,
                    Priority::Low => st.active_low += 1,
                }
                *st.per_host.entry(host.clone()).or_insert(0) += 1;
                start.push((url, priority, host));
            }
        }
        for (url, priority, host) in start {
            let me = Arc::clone(self);
            self.spawn(async move { me.run_job(url, priority, host).await });
        }
    }

    async fn run_job(self: Arc<Self>, url: String, priority: Priority, host: String) {
        let key = key_of(&url);
        let outcome = match self.download_any(&url, priority).await {
            Ok(fetched) => {
                let was_degraded = self.state.lock().mem.get(&key).is_some_and(|m| m.degraded.is_some());
                let pic = self.save(&key, fetched);
                // A stand-in was on screen and the real image arrived: pages should reload it.
                if was_degraded && !pic.degraded {
                    self.emit(PicEvent::Upgraded { u: url.clone() });
                }
                Ok(pic)
            }
            Err(e) => {
                log::debug!(target: "pics", "{url}: {e}");
                let fatal = e.fatal();
                let until = Instant::now() + if fatal { FAILED_FATAL } else { FAILED_NET };
                let mut st = self.state.lock();
                st.counters.failed += 1;
                st.failed.insert(url.clone(), FailedUntil { until, fatal });
                Err(Failure { fatal })
            }
        };
        {
            let mut st = self.state.lock();
            if let Some(job) = st.jobs.remove(&url) {
                job.done.send_replace(Some(outcome));
            }
            match priority {
                Priority::High => st.active_high = st.active_high.saturating_sub(1),
                Priority::Low => st.active_low = st.active_low.saturating_sub(1),
            }
            if let Some(n) = st.per_host.get_mut(&host) {
                *n = n.saturating_sub(1);
                if *n == 0 {
                    st.per_host.remove(&host);
                }
            }
        }
        self.pump();
    }

    /// Downloads the image, or failing that a stand-in (see [`variants`]).
    ///
    /// On a host that recently cut large files short, light variants go first, and the real
    /// file (which may be small enough to pass) is raced against a still frame.
    async fn download_any(self: &Arc<Self>, url: &str, priority: Priority) -> Result<Fetched, FetchError> {
        let list = variants(url);
        let host = host_of(url);
        let several = list.len() > 1;
        let short = several && self.is_capped(&host);
        let mut main_err = if short {
            match self.race_main_and_still(url, &list, priority).await {
                Ok(done) => return Ok(done),
                Err(e) if e.gone() => return Err(e),
                Err(e) => e,
            }
        } else {
            let (budget, tries) = if several { (Duration::from_secs(15), 1) } else { (TOTAL, TRIES) };
            match self.download(url, budget, tries).await {
                Ok(done) => return Ok(done),
                Err(e) if e.gone() || !several => return Err(e),
                Err(e) => {
                    self.note_cut(&host, &e);
                    e
                }
            }
        };
        let rest = stand_in_order(&list, short, self.is_capped(&host));
        for (i, v) in rest.iter().enumerate() {
            let last = i + 1 == rest.len();
            let budget = if last {
                Duration::from_secs(30)
            } else if self.is_capped(&host) {
                Duration::from_secs(8)
            } else {
                Duration::from_secs(15)
            };
            match self.download(&v.url, budget, if last { 3 } else { 1 }).await {
                Ok(done) if v.degraded => return Ok(self.light(url, done, priority)),
                Ok(done) => return Ok(done),
                // A missing stand-in only means that stand-in does not exist.
                Err(e) if !e.gone() => self.note_cut(&host, &e),
                Err(_) => {}
            }
        }
        // The real file only had a short try: one last, longer one.
        if short {
            match self.download(url, Duration::from_secs(15), 1).await {
                Ok(done) => return Ok(done),
                Err(e) if e.gone() => return Err(e),
                Err(e) => main_err = e,
            }
        }
        // Report the real file's error: a missing stand-in says nothing about the image.
        Err(main_err)
    }

    /// The real file with a short budget against the still frames; the first image wins. If the
    /// still wins and the real file arrives a moment later, it is saved and announced.
    async fn race_main_and_still(
        self: &Arc<Self>,
        url: &str,
        list: &[Variant],
        priority: Priority,
    ) -> Result<Fetched, FetchError> {
        let me = Arc::clone(self);
        let main_url = url.to_string();
        let mut main =
            self.spawn_with_result(async move { me.download(&main_url, Duration::from_millis(1500), 1).await });
        let me = Arc::clone(self);
        let stills: Vec<String> = list.iter().filter(|v| v.still).map(|v| v.url.clone()).collect();
        let mut still = self.spawn_with_result(async move {
            for u in stills {
                if let Ok(done) = me.download(&u, Duration::from_secs(8), 2).await {
                    return Some(done);
                }
            }
            None
        });
        let vanished = || FetchError::from(Cause::OutOfTime);
        tokio::select! {
            r = &mut main => match r.unwrap_or_else(|_| Err(vanished())) {
                Ok(done) => Ok(done),
                Err(e) => match still.await.ok().flatten() {
                    Some(done) => Ok(self.light(url, done, priority)),
                    None => Err(e),
                },
            },
            r = &mut still => match r.ok().flatten() {
                Some(done) => {
                    let me = Arc::clone(self);
                    let late_url = url.to_string();
                    self.spawn(async move {
                        if let Ok(Ok(real)) = main.await {
                            me.save(&key_of(&late_url), real);
                            me.emit(PicEvent::Upgraded { u: late_url });
                        }
                    });
                    Ok(self.light(url, done, priority))
                }
                None => main.await.unwrap_or_else(|_| Err(vanished())),
            },
        }
    }

    /// Marks a stand-in as such and, if it is needed now, starts fetching the real image.
    fn light(self: &Arc<Self>, url: &str, mut done: Fetched, priority: Priority) -> Fetched {
        done.degraded = Some(Instant::now() + DEGRADED_FOR);
        self.state.lock().counters.degraded += 1;
        if priority == Priority::High {
            self.queue_upgrade(url);
        }
        done
    }

    fn is_capped(&self, host: &str) -> bool {
        self.state.lock().capped.get(host).is_some_and(|t| *t > Instant::now())
    }

    fn note_cut(&self, host: &str, e: &FetchError) {
        if e.cut_short() {
            self.state.lock().capped.insert(host.to_string(), Instant::now() + CAPPED_FOR);
        }
    }

    pub(crate) fn no_ranges(&self, host: &str) -> bool {
        self.state.lock().no_ranges.contains(host)
    }

    pub(crate) fn mark_no_ranges(&self, host: &str) {
        self.state.lock().no_ranges.insert(host.to_string());
    }

    pub(crate) fn count_download(&self, slow: bool) {
        let mut st = self.state.lock();
        st.counters.got += 1;
        if slow {
            st.counters.slow += 1;
        }
    }

    fn queue_upgrade(self: &Arc<Self>, url: &str) {
        {
            let mut st = self.state.lock();
            if !st.upgrading.contains(url) && !st.up_queue.iter().any(|u| u == url) {
                st.up_queue.push_back(url.to_string());
            }
        }
        self.pump_upgrades();
    }

    fn pump_upgrades(self: &Arc<Self>) {
        let mut start = Vec::new();
        {
            let mut st = self.state.lock();
            while st.upgrading.len() < UPGRADE_SLOTS {
                let Some(url) = st.up_queue.pop_front() else { break };
                st.upgrading.insert(url.clone());
                start.push(url);
            }
        }
        for url in start {
            let me = Arc::clone(self);
            self.spawn(async move {
                me.upgrade(&url).await;
                me.state.lock().upgrading.remove(&url);
                me.pump_upgrades();
            });
        }
    }

    /// Replaces a stand-in with the real image. If that fails, tries again after 2 and 4
    /// minutes, then every 5 minutes, as long as the stand-in is what is cached.
    async fn upgrade(self: &Arc<Self>, url: &str) {
        let key = key_of(url);
        if self.state.lock().mem.get(&key).is_some_and(|m| m.degraded.is_none()) {
            self.emit(PicEvent::Upgraded { u: url.to_string() });
            return;
        }
        for v in variants(url).into_iter().filter(|v| !v.degraded) {
            if let Ok(done) = self.download(&v.url, Duration::from_secs(30), 1).await {
                let big = done.bytes.len() > UNCAPPING_SIZE;
                self.save(&key, done);
                {
                    let mut st = self.state.lock();
                    st.up_tries.remove(&url.to_string());
                    if big {
                        st.capped.remove(&host_of(url));
                    }
                }
                self.emit(PicEvent::Upgraded { u: url.to_string() });
                return;
            }
        }
        let tries = {
            let mut st = self.state.lock();
            let n = st.up_tries.get(&url.to_string()).copied().unwrap_or(0) + 1;
            st.up_tries.insert(url.to_string(), n);
            n
        };
        let wait = Duration::from_secs(120 * u64::from(tries)).min(Duration::from_secs(300));
        let me = Arc::clone(self);
        let url = url.to_string();
        self.spawn(async move {
            sleep(wait).await;
            let still_degraded = me.state.lock().mem.get(&key).is_some_and(|m| m.degraded.is_some());
            if still_degraded {
                me.queue_upgrade(&url);
            }
        });
    }

    /// Keeps a downloaded image in memory and writes it to disk; returns what is now cached.
    /// A stand-in is stored as `<key>-lite` so that it shows at once after a restart; the real
    /// image replaces it.
    fn save(self: &Arc<Self>, key: &str, done: Fetched) -> Pic {
        let bytes: Arc<[u8]> = Arc::from(done.bytes);
        let mut st = self.state.lock();
        if done.degraded.is_some() {
            // The real image got here first: the stand-in is not needed.
            if let Some(real) = st.mem.get(key).filter(|m| m.degraded.is_none()) {
                return real.pic();
            }
            if st.disk.contains_key(key) {
                return Pic { bytes, kind: done.kind, degraded: true };
            }
        }
        let pic = st.remember(key, Arc::clone(&bytes), done.kind, done.degraded, self.limits.mem_max);
        let disk_key = if done.degraded.is_some() {
            format!("{key}{LITE}")
        } else {
            if let Some(lite) = st.forget_disk(&format!("{key}{LITE}")) {
                self.delete_files(vec![self.dir.join(lite.file)]);
            }
            key.to_string()
        };
        let file = disk::file_name(&disk_key, done.kind);
        if st.disk.get(&disk_key).is_some_and(|d| d.file == file) {
            return pic;
        }
        drop(st);
        self.write(disk_key, file, done.kind, bytes);
        pic
    }

    fn write(self: &Arc<Self>, disk_key: String, file: String, kind: Kind, bytes: Arc<[u8]>) {
        let op = FileOp::start(self);
        self.spawn(async move {
            let me = &op.0;
            let dir = me.dir.clone();
            let name = file.clone();
            let data = Arc::clone(&bytes);
            let written = tokio::task::spawn_blocking(move || disk::write_atomic(&dir, &name, &data)).await;
            match written {
                Ok(Ok(())) => {
                    let mut doomed = Vec::new();
                    {
                        let mut st = me.state.lock();
                        if let Some(prev) = st.forget_disk(&disk_key)
                            && prev.file != file
                        {
                            doomed.push(me.dir.join(prev.file));
                        }
                        let entry = DiskEntry { file, size: bytes.len() as u64, kind, used_ms: me.clock.now_ms() };
                        st.disk_bytes += entry.size;
                        st.disk.insert(disk_key, entry);
                        doomed.extend(me.prune_if_needed(&mut st));
                    }
                    me.delete_files(doomed);
                }
                Ok(Err(e)) => log::warn!(target: "pics", "cannot save {file} in {}: {e}", me.dir.display()),
                Err(_) => {}
            }
        });
    }

    /// Above the disk limit: forgets the longest-unused files down to the lower mark and
    /// returns their paths for deletion.
    fn prune_if_needed(&self, st: &mut State) -> Vec<PathBuf> {
        if st.disk_bytes <= self.limits.disk_max {
            return Vec::new();
        }
        let mut by_use: Vec<(u64, String)> = st.disk.iter().map(|(k, d)| (d.used_ms, k.clone())).collect();
        by_use.sort();
        let mut doomed = Vec::new();
        for (_, key) in by_use {
            if st.disk_bytes <= self.limits.disk_keep {
                break;
            }
            if let Some(entry) = st.forget_disk(&key) {
                doomed.push(self.dir.join(entry.file));
            }
        }
        doomed
    }

    fn delete_files(self: &Arc<Self>, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let op = FileOp::start(self);
        self.spawn(async move {
            let _ = tokio::task::spawn_blocking(move || paths.iter().for_each(|p| disk::remove(p))).await;
            drop(op);
        });
    }

    /// Tells pages about a pending image once its download ends (once per image at a time).
    fn announce_when_done(self: &Arc<Self>, url: String, outcome: impl Future<Output = Outcome> + Send + 'static) {
        if !self.state.lock().waiting.insert(url.clone()) {
            return;
        }
        let me = Arc::clone(self);
        self.spawn(async move {
            let outcome = outcome.await;
            me.state.lock().waiting.remove(&url);
            match outcome {
                Ok(_) => me.emit(PicEvent::Ready { u: url }),
                Err(failure) => me.announce_failure(&url, failure.fatal),
            }
        });
    }

    /// "Did not load", at most once per image every two seconds: a later notice is delayed, not
    /// dropped, so the page does not wait forever.
    fn announce_failure(self: &Arc<Self>, url: &str, fatal: bool) {
        let now = Instant::now();
        let wait = {
            let mut st = self.state.lock();
            let since = st.fail_sent.get(&url.to_string()).map(|t| now.saturating_duration_since(*t));
            let wait = since.map_or(Duration::ZERO, |s| FAIL_NOTICE_GAP.saturating_sub(s));
            if wait.is_zero() {
                st.fail_sent.insert(url.to_string(), now);
            } else if !st.fail_later.insert(url.to_string()) {
                return;
            }
            wait
        };
        let event = PicEvent::Failed { u: url.to_string(), fatal };
        if wait.is_zero() {
            self.emit(event);
            return;
        }
        let me = Arc::clone(self);
        let url = url.to_string();
        self.spawn(async move {
            sleep(wait).await;
            {
                let mut st = me.state.lock();
                st.fail_later.remove(&url);
                st.fail_sent.insert(url, Instant::now());
            }
            me.emit(event);
        });
    }
}

/// The stand-ins to try after the real file failed: when the host cuts files, the light ones
/// first (and none of the stills if they were already raced); otherwise in ladder order.
fn stand_in_order(list: &[Variant], stills_tried: bool, capped: bool) -> Vec<Variant> {
    let rest = list.iter().skip(1);
    if stills_tried {
        rest.filter(|v| !v.still).cloned().collect()
    } else if capped {
        let stills = list.iter().filter(|v| v.still);
        stills.chain(rest.filter(|v| !v.still)).cloned().collect()
    } else {
        rest.cloned().collect()
    }
}

impl State {
    /// The queued download to start next, removed from the queue, if a slot is free for it.
    fn next_to_start(&mut self) -> Option<String> {
        let job_of = |url: &String| self.jobs.get(url);
        let busy = |url: &String| {
            let host = job_of(url).map_or("", |j| j.host.as_str());
            self.per_host.get(host).copied().unwrap_or(0) >= PER_HOST
        };
        let high = |url: &String| job_of(url).is_some_and(|j| j.priority == Priority::High);
        let urgent = self.queue.iter().position(|u| high(u) && !busy(u));
        let index = match urgent {
            Some(i) if self.active_high < HIGH_SLOTS => Some(i),
            _ if !self.queue.iter().any(high) && self.active_low < LOW_SLOTS && Instant::now() >= self.low_from => {
                self.queue.iter().position(|u| !busy(u))
            }
            _ => None,
        };
        index.and_then(|i| self.queue.remove(i))
    }

    /// The image in memory, marked as just used.
    fn touch_mem(&mut self, key: &str) -> Option<Pic> {
        let tick = self.next_tick();
        let entry = self.mem.get_mut(key)?;
        self.mem_order.remove(&entry.tick);
        entry.tick = tick;
        self.mem_order.insert(tick, key.to_string());
        Some(entry.pic())
    }

    fn next_tick(&mut self) -> u64 {
        self.mem_tick += 1;
        self.mem_tick
    }

    /// Puts an image in memory, dropping the least recently used ones above `max` bytes.
    fn remember(&mut self, key: &str, bytes: Arc<[u8]>, kind: Kind, degraded: Option<Instant>, max: usize) -> Pic {
        if let Some(old) = self.mem.remove(key) {
            self.mem_order.remove(&old.tick);
            self.mem_bytes -= old.bytes.len();
        }
        let tick = self.next_tick();
        self.mem_bytes += bytes.len();
        let entry = MemEntry { bytes, kind, degraded, tick };
        let pic = entry.pic();
        self.mem.insert(key.to_string(), entry);
        self.mem_order.insert(tick, key.to_string());
        while self.mem_bytes > max {
            let Some((_, oldest)) = self.mem_order.pop_first() else { break };
            if let Some(gone) = self.mem.remove(&oldest) {
                self.mem_bytes -= gone.bytes.len();
            }
        }
        pic
    }

    fn forget_disk(&mut self, key: &str) -> Option<DiskEntry> {
        let entry = self.disk.remove(key)?;
        self.disk_bytes = self.disk_bytes.saturating_sub(entry.size);
        Some(entry)
    }

    /// Known in any form, or on its way.
    fn has(&self, url: &str) -> bool {
        let key = key_of(url);
        self.mem.contains_key(&key)
            || self.disk.contains_key(&key)
            || self.disk.contains_key(&format!("{key}{LITE}"))
            || self.jobs.contains_key(url)
    }

    /// The download of `url`, created and queued if there is none. An urgent request promotes a
    /// queued background download. Returns its outcome channel and whether to pump the queue.
    fn ensure_job(&mut self, url: &str, priority: Priority) -> (watch::Receiver<Option<Outcome>>, bool) {
        if let Some(job) = self.jobs.get_mut(url) {
            let promote = priority == Priority::High && job.priority == Priority::Low && !job.started;
            if promote {
                job.priority = Priority::High;
            }
            return (job.done.subscribe(), promote);
        }
        let (done, rx) = watch::channel(None);
        self.jobs.insert(url.to_string(), Job { priority, started: false, host: host_of(url), done });
        self.queue.push_back(url.to_string());
        (rx, true)
    }
}

fn mb(bytes: u64) -> u64 {
    (bytes + 512 * 1024) / (1024 * 1024)
}

/// Helpers for the tests of this crate.
#[cfg(test)]
impl Inner {
    /// Waits until the start-up scan is done and no download, upgrade, file write or deletion is
    /// in progress.
    pub(crate) async fn settle(&self) {
        self.wait_scanned().await;
        loop {
            let busy = {
                let st = self.state.lock();
                !st.jobs.is_empty() || !st.upgrading.is_empty() || !st.up_queue.is_empty()
            } || self.file_ops.load(Ordering::SeqCst) > 0;
            if !busy {
                return;
            }
            sleep(Duration::from_millis(5)).await;
        }
    }

    pub(crate) fn disk_files(&self) -> Vec<String> {
        let mut files: Vec<String> = self.state.lock().disk.values().map(|d| d.file.clone()).collect();
        files.sort();
        files
    }

    /// `Some(degraded)` when the image is in memory.
    pub(crate) fn in_memory(&self, url: &str) -> Option<bool> {
        self.state.lock().mem.get(&key_of(url)).map(|m| m.degraded.is_some())
    }

    /// Makes lookups wait as if the start-up scan had not finished (`true`), or lets them go.
    pub(crate) fn scan_pending(&self, pending: bool) {
        self.scanned.send_replace(!pending);
    }

    pub(crate) fn running(&self) -> usize {
        let st = self.state.lock();
        st.active_high + st.active_low
    }
}
