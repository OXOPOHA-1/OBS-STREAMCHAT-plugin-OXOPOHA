//! The route supervisor: decides, without any user action, how YouTube and the emote services are
//! reached on a throttled network, and keeps re-evaluating.
//!
//! Three ways exist (see [`crate::route`]): direct, direct with the ClientHello cut so the server
//! name cannot be read ([`Route::Bypass`]), or through a local VPN program's proxy. The
//! supervisor finds the best one ([`search`]), switches the [`NetClient`] to it and then checks
//! it:
//!
//! * the first check runs 2 s after start (the saved route is used at once, without waiting),
//!   then one every minute; anything else that asks for a check (a changed proxy setting, a
//!   failing YouTube, [`RouteSupervisor::recheck_now`]) moves the next one earlier;
//! * a check is light (does the route still answer?) or full (also: is it fast enough?). Full
//!   checks run first, when YouTube requests fail, and every 5 minutes while the route is slow;
//! * a route that does not answer once is given a second chance 15 s later; a slow one is
//!   replaced at once if something better exists;
//! * a working VPN or bypass is kept rather than swapped for nothing, or for a direct route that
//!   is not at least twice as fast. It is then "weak": the warning stays, complaints are ignored
//!   and a new search runs every 5 minutes. A VPN that stopped answering is replaced by anything;
//! * no route at all is searched for again every minute, a slow direct route every 5 minutes.
//!
//! Requests to YouTube report how they went ([`RouteWatch::report`]; the supervisor also
//! installs itself as the client's observer). Failures or very slow chat answers trigger a full
//! check (see [`reports`]).

mod probe;
mod reports;
mod saved;
mod search;
mod status;

use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Weak};
use std::time::Duration;

use parking_lot::Mutex;
use streamchat_core::clock::Clock;
use streamchat_core::net::{BoxFuture, NetError, RouteWatch};
use streamchat_core::store::Store;
use tokio::runtime::Handle;
use tokio::sync::{Notify, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, Interval, MissedTickBehavior, interval_at, sleep_until};

use crate::client::{NetClient, Observer};
use crate::route::{ProxySpec, Route, Strategy};

pub use probe::{CHECK_URL, COMMON_PORTS, NetProbe, Probe, SPEED_URL};

use probe::{LIGHT_CHECK_TIMEOUT, Prober};
use reports::Reports;
use search::{Chosen, search};

const LOG: &str = "route";
/// The first check after start.
const FIRST_CHECK: Duration = Duration::from_secs(2);
/// The first check after start when the proxy setting changed since the saved route was found.
const FIRST_CHECK_CHANGED: Duration = Duration::from_millis(300);
const CHECK_EVERY: Duration = Duration::from_secs(60);
/// The second chance of a route that did not answer once.
const QUICK_RETRY: Duration = Duration::from_secs(15);
/// How often a slow or weak route gets a full check (and a new search).
const FULL_EVERY: Duration = Duration::from_secs(300);
/// A failing YouTube triggers a full check no sooner than this after the last one.
const REPORT_GAP: Duration = Duration::from_secs(30);
/// The delay of checks asked for from outside, and of a check asked for during another.
const SOON: Duration = Duration::from_millis(100);

/// Where the route goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RouteSource {
    Direct,
    /// Direct with the ClientHello cut ([`Route::Bypass`]).
    Bypass,
    /// Through a proxy (see [`RouteState::origin`]).
    Proxy,
    /// Nothing reaches YouTube; connections go direct anyway.
    None,
}

/// Where a proxy route came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ProxyOrigin {
    /// The proxy setting.
    Setting,
    /// The Windows system proxy.
    System,
    /// A VPN program's usual local port.
    Port,
}

/// What the supervisor knows about the route in use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RouteState {
    pub source: RouteSource,
    /// Short translated label: "direct", "throttling bypass (split)" or the proxy without
    /// credentials.
    pub label: String,
    pub strategy: Option<Strategy>,
    pub origin: Option<ProxyOrigin>,
    /// Direct works but is throttled, and nothing better was found.
    pub slow: bool,
    /// The VPN or bypass in use is slow, and nothing better was found.
    pub weak: bool,
    /// The VPN or bypass in use is in trouble and was kept for lack of a better route.
    pub warned: bool,
    /// When the route was last confirmed (clock milliseconds), 0 before the first check.
    pub checked_at: u64,
    /// A proxy is set in the settings.
    pub configured: bool,
    /// The proxy setting (credentials masked) when it was tried and did not work.
    pub unused_proxy: Option<String>,
}

impl RouteState {
    /// The same state apart from when it was last confirmed.
    fn same_as(&self, other: &RouteState) -> bool {
        RouteState { checked_at: 0, ..self.clone() } == RouteState { checked_at: 0, ..other.clone() }
    }
}

/// Called with the new state after every change.
pub type OnChange = Arc<dyn Fn(&RouteState) + Send + Sync>;

/// What the supervisor probes, replaceable so its logic can be tested without the internet.
#[derive(Clone)]
pub struct Probing {
    /// `None`: a [`NetProbe`] on the supervisor's client.
    pub probe: Option<Arc<dyn Probe>>,
    /// Must answer `204` (see [`CHECK_URL`]).
    pub check_url: String,
    /// Downloaded to measure speed (see [`SPEED_URL`]).
    pub speed_url: String,
    /// Local ports where VPN programs are looked for, in order.
    pub ports: Vec<u16>,
    /// Pretend that direct connections (and with them the bypass) do not get through.
    pub block_direct: bool,
}

impl Default for Probing {
    fn default() -> Probing {
        Probing {
            probe: None,
            check_url: CHECK_URL.into(),
            speed_url: SPEED_URL.into(),
            ports: COMMON_PORTS.to_vec(),
            block_direct: false,
        }
    }
}

/// Settings of a [`RouteSupervisor`].
pub struct SupervisorOptions {
    /// The client whose route is supervised.
    pub client: NetClient,
    /// Keeps the chosen route between runs (document `route`).
    pub store: Arc<dyn Store>,
    pub rt: Handle,
    pub clock: Arc<dyn Clock>,
    pub on_change: OnChange,
    /// The proxy setting.
    pub configured: Option<ProxySpec>,
    /// Whether a route is needed at all (some YouTube channel is configured). Without one
    /// everything goes direct.
    pub needed: bool,
    pub probing: Probing,
}

impl SupervisorOptions {
    /// Options with no proxy setting, a route needed, no change callback and real probes.
    pub fn new(client: NetClient, store: Arc<dyn Store>, rt: Handle, clock: Arc<dyn Clock>) -> SupervisorOptions {
        SupervisorOptions {
            client,
            store,
            rt,
            clock,
            on_change: Arc::new(|_| {}),
            configured: None,
            needed: true,
            probing: Probing::default(),
        }
    }
}

/// The mutable part of the supervisor.
struct Inner {
    chosen: Chosen,
    /// The proxy setting `chosen` was found for; `None` when unknown (a saved route whose
    /// setting cannot be compared), which counts as changed.
    found_for: Option<Option<ProxySpec>>,
    configured: Option<ProxySpec>,
    needed: bool,
    stopped: bool,
    checked_at: u64,
    weak: bool,
    warned: bool,
    /// Consecutive light checks without an answer.
    fails: u32,
    /// The next check measures speed.
    full_check: bool,
    last_full: Option<Instant>,
    /// YouTube requests failed: the next check is full and does not wait for a second failure.
    reported: bool,
    /// When the next check runs, if earlier than the next tick.
    soon: Option<Instant>,
    reports: Reports,
    published: Option<RouteState>,
}

/// One check, as decided when it starts.
struct Plan {
    want: Option<ProxySpec>,
    urgent: bool,
    full: bool,
    config_changed: bool,
    current: Chosen,
}

/// What is wrong with the route in use.
enum Trouble {
    /// It answers, but the page comes slowly (bytes per second).
    Slow(u64),
    /// It does not answer.
    Dead(String),
}

/// The route supervisor. Start it with [`RouteSupervisor::start`]; end it with
/// [`RouteSupervisor::stop`] (its task holds a reference until then).
pub struct RouteSupervisor {
    client: NetClient,
    store: Arc<dyn Store>,
    clock: Arc<dyn Clock>,
    on_change: OnChange,
    prober: Prober,
    ports: Vec<u16>,
    state: Mutex<Inner>,
    /// Wakes the task when `soon` changed.
    wake: Notify,
    /// Bumped whenever the client's route changes.
    epoch: watch::Sender<u64>,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl RouteSupervisor {
    /// Starts supervising: the client switches to the saved route at once (when a route is
    /// needed) and the first check follows shortly.
    pub fn start(options: SupervisorOptions) -> Arc<RouteSupervisor> {
        let SupervisorOptions { client, store, rt, clock, on_change, configured, needed, probing } = options;
        let (chosen, found_for) = match saved::load(store.as_ref(), configured.as_ref()) {
            Some((chosen, key)) => {
                let same = key == saved::setting_key(configured.as_ref());
                (chosen, same.then(|| configured.clone()))
            }
            None => (Chosen::direct(), Some(None)),
        };
        let changed = found_for.as_ref() != Some(&configured);
        let first = if needed && changed { FIRST_CHECK_CHANGED } else { FIRST_CHECK };
        let probe = probing.probe.unwrap_or_else(|| Arc::new(NetProbe::new(client.clone())));
        let supervisor = Arc::new(RouteSupervisor {
            client,
            store,
            clock,
            on_change,
            prober: Prober {
                probe,
                check_url: probing.check_url,
                speed_url: probing.speed_url,
                block_direct: probing.block_direct,
            },
            ports: probing.ports,
            state: Mutex::new(Inner {
                chosen,
                found_for,
                configured,
                needed,
                stopped: false,
                checked_at: 0,
                weak: false,
                warned: false,
                fails: 0,
                full_check: true,
                last_full: None,
                reported: false,
                soon: Some(Instant::now() + first),
                reports: Reports::default(),
                published: None,
            }),
            wake: Notify::new(),
            epoch: watch::Sender::new(0),
            task: Mutex::new(None),
        });
        let weak = Arc::downgrade(&supervisor);
        let observer: Observer = Arc::new(move |url, outcome| {
            if let Some(supervisor) = Weak::upgrade(&weak) {
                supervisor.note_request(url, outcome);
            }
        });
        supervisor.client.set_observer(Some(observer));
        supervisor.apply(false);
        let this = supervisor.clone();
        let task = rt.spawn(async move { this.run().await });
        *supervisor.task.lock() = Some(task);
        supervisor
    }

    /// The proxy setting changed: the next check skips "is the current route fine?" and
    /// searches, starting with this proxy.
    pub fn set_configured_proxy(&self, proxy: Option<ProxySpec>) {
        let mut s = self.state.lock();
        if s.configured == proxy {
            return;
        }
        s.configured = proxy;
        let needed = s.needed;
        drop(s);
        if needed {
            self.soon(SOON);
        }
        self.publish();
    }

    /// Whether a route is needed (some YouTube channel is configured). Without one everything
    /// goes direct and nothing is probed; when it is needed again the last route is used at once
    /// and checked.
    pub fn set_needed(&self, needed: bool) {
        let mut s = self.state.lock();
        if s.needed == needed {
            return;
        }
        s.needed = needed;
        if !needed {
            s.weak = false;
            s.full_check = true;
        }
        drop(s);
        self.apply(!needed);
        if needed {
            self.soon(SOON);
        }
    }

    /// Checks the route now, speed included.
    pub fn recheck_now(&self) {
        self.state.lock().full_check = true;
        self.soon(Duration::ZERO);
    }

    /// The current state.
    pub fn state(&self) -> RouteState {
        self.snapshot(&self.state.lock())
    }

    /// Stops supervising: no more checks, the client's observer is removed. The route in use
    /// stays as it is.
    pub fn stop(&self) {
        self.state.lock().stopped = true;
        if let Some(task) = self.task.lock().take() {
            task.abort();
        }
        self.client.set_observer(None);
    }

    fn snapshot(&self, s: &Inner) -> RouteState {
        let chosen = if s.needed { s.chosen.clone() } else { Chosen::direct() };
        RouteState {
            source: chosen.source,
            label: chosen.route.label(),
            strategy: match chosen.route {
                Route::Bypass { strategy } => Some(strategy),
                _ => None,
            },
            origin: chosen.origin,
            slow: chosen.slow,
            weak: s.needed && s.weak,
            warned: s.needed && s.warned,
            checked_at: s.checked_at,
            configured: s.configured.is_some(),
            unused_proxy: s
                .configured
                .as_ref()
                .filter(|_| s.needed && chosen.proxy_failed)
                .map(|p| saved::setting_key(Some(p))),
        }
    }

    /// Tells `on_change` about the state if it changed.
    fn publish(&self) {
        let state = {
            let mut s = self.state.lock();
            let state = self.snapshot(&s);
            if s.published.as_ref().is_some_and(|p| p.same_as(&state)) {
                s.published = Some(state);
                return;
            }
            s.published = Some(state.clone());
            state
        };
        // someone else's code: its failure must not end the supervisor
        if std::panic::catch_unwind(AssertUnwindSafe(|| (self.on_change)(&state))).is_err() {
            log::error!(target: LOG, "the route change callback panicked");
        }
    }

    /// Points the client at the chosen route (direct when none is needed) and publishes the
    /// state. `settle` also clears the warning: the route is confirmed or newly chosen.
    fn apply(&self, settle: bool) {
        {
            let mut s = self.state.lock();
            if settle {
                s.warned = false;
            }
            let route = if s.needed { s.chosen.route.clone() } else { Route::Direct };
            // the client's switch is synchronous and never calls back into the supervisor
            if self.client.set_route(route) {
                s.reports.clear();
                self.epoch.send_modify(|n| *n = n.wrapping_add(1));
            }
        }
        self.publish();
    }

    /// Moves the next check to `delay` from now.
    fn soon(&self, delay: Duration) {
        self.state.lock().soon = Some(Instant::now() + delay);
        self.wake.notify_one();
    }

    async fn run(self: Arc<Self>) {
        let mut ticker = interval_at(Instant::now() + CHECK_EVERY, CHECK_EVERY);
        ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            self.next_trigger(&mut ticker).await;
            // a check asked for while another runs is run right after it
            let check = self.recheck();
            tokio::pin!(check);
            let mut again = false;
            loop {
                tokio::select! {
                    biased;
                    () = &mut check => break,
                    () = self.next_trigger(&mut ticker) => again = true,
                }
            }
            if again {
                self.soon(SOON);
            }
        }
    }

    /// Resolves at the next tick or at the time set by [`RouteSupervisor::soon`]. Cancel-safe.
    async fn next_trigger(&self, ticker: &mut Interval) {
        loop {
            let soon = self.state.lock().soon;
            let at_soon = async {
                match soon {
                    Some(at) => sleep_until(at).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                _ = ticker.tick() => return,
                () = at_soon => {
                    let mut s = self.state.lock();
                    if s.soon == soon {
                        s.soon = None;
                    }
                    return;
                }
                () = self.wake.notified() => {}
            }
        }
    }

    /// The proxy setting or the need for a route changed since `want` was taken, or the
    /// supervisor stopped: a result found for `want` no longer applies.
    fn stale(&self, want: &Option<ProxySpec>) -> bool {
        let s = self.state.lock();
        s.stopped || !s.needed || s.configured != *want
    }

    async fn recheck(&self) {
        let plan = {
            let mut s = self.state.lock();
            if s.stopped {
                return;
            }
            if s.needed {
                let urgent = std::mem::take(&mut s.reported);
                let due = s.last_full.is_none_or(|t| t.elapsed() > FULL_EVERY);
                let full = s.full_check || urgent || ((s.chosen.slow || s.weak) && due);
                s.full_check = false;
                Some(Plan {
                    want: s.configured.clone(),
                    urgent,
                    full,
                    config_changed: s.found_for.as_ref() != Some(&s.configured),
                    current: s.chosen.clone(),
                })
            } else {
                s.weak = false;
                s.full_check = true;
                None
            }
        };
        let Some(plan) = plan else {
            self.apply(true);
            return;
        };
        // a route that was just needed again is used at once, warning and all
        self.apply(false);

        let mut known_direct = None;
        let mut current_slow = None;
        if !plan.config_changed && plan.current.source != RouteSource::None {
            if plan.full {
                self.state.lock().last_full = Some(Instant::now());
            }
            if plan.full && plan.current.slow {
                // maybe a VPN was switched on meanwhile
                log::info!(target: LOG, "YouTube was slow: looking for a better route");
            } else {
                let Err(trouble) = check_route(&self.prober, &plan.current, plan.full).await else {
                    self.confirmed(&plan);
                    return;
                };
                if self.stale(&plan.want) {
                    return;
                }
                let label = plan.current.route.label();
                match trouble {
                    Trouble::Slow(rate) => {
                        log::info!(target: LOG, "{label} is too slow ({} KiB/s): looking for a better route", rate / 1024);
                        if plan.current.source == RouteSource::Direct {
                            known_direct = Some(rate);
                        }
                        current_slow = Some(rate);
                    }
                    Trouble::Dead(e) => {
                        let retry = !plan.urgent && {
                            let mut s = self.state.lock();
                            s.fails += 1;
                            s.fails < 2
                        };
                        if retry {
                            // one miss is no reason (the connection may have blinked), but no
                            // reason to wait a whole minute either
                            log::info!(target: LOG, "{label} did not answer ({e}): checking again shortly");
                            self.soon(QUICK_RETRY);
                            return;
                        }
                        log::info!(target: LOG, "{label} does not answer ({e}): looking for another route");
                    }
                }
            }
        }

        self.state.lock().last_full = Some(Instant::now());
        let next = search(&self.prober, plan.want.as_ref(), known_direct, &self.ports).await;
        if self.stale(&plan.want) {
            return;
        }
        let now = self.clock.now_ms();
        {
            let mut s = self.state.lock();
            s.fails = 0;
            s.checked_at = now;
        }
        if !plan.config_changed && keeps_current(&plan.current, current_slow, &next) {
            log::info!(target: LOG, "no better route: staying on {}", plan.current.route.label());
            {
                let mut s = self.state.lock();
                // merely slow: the next search waits 5 minutes
                s.weak = current_slow.is_some();
                s.warned = true;
            }
            self.publish();
            return;
        }
        log::info!(target: LOG, "route: {} ({:?}{})", next.route.label(), next.source, if next.slow { ", slow" } else { "" });
        {
            let mut s = self.state.lock();
            s.weak = false;
            s.chosen = next.clone();
            s.found_for = Some(plan.want.clone());
        }
        saved::save(self.store.as_ref(), &next, plan.want.as_ref());
        self.apply(true);
    }

    /// The route in use passed its check.
    fn confirmed(&self, plan: &Plan) {
        let now = self.clock.now_ms();
        let quiet = {
            let mut s = self.state.lock();
            s.fails = 0;
            s.checked_at = now;
            // it answers, but only a full check can say it is no longer slow
            let quiet = s.weak && !plan.full;
            if !quiet {
                s.weak = false;
            }
            quiet
        };
        if quiet || self.stale(&plan.want) {
            self.publish();
        } else {
            self.apply(true);
        }
    }

    /// Counts a finished request towards the "YouTube is failing" signals (see [`reports`]).
    fn note_request(&self, url: &str, outcome: Result<Duration, (&NetError, Duration)>) {
        let delay = {
            let mut s = self.state.lock();
            let now = Instant::now();
            let Some(alarm) = s.reports.record(url, outcome, now) else { return };
            if s.stopped || !s.needed {
                return;
            }
            // already known to be slow with nothing better: searched again on schedule only
            let recent_full = s.last_full.is_some_and(|t| now.duration_since(t) < FULL_EVERY);
            if s.weak && recent_full {
                return;
            }
            let lag = if alarm.slow { "lags" } else { "fails" };
            log::info!(target: LOG, "YouTube {lag} ({}): checking the route", alarm.why);
            s.reported = true;
            let earliest = s.last_full.map_or(now, |t| t + REPORT_GAP);
            earliest.saturating_duration_since(now).max(SOON)
        };
        self.soon(delay);
    }
}

/// Whether to keep a VPN or bypass in use instead of the search result: rather than nothing, and
/// rather than a slow direct route that is not at least twice as fast as it (when it is slow,
/// not dead; a dead one is replaced by anything that works).
fn keeps_current(current: &Chosen, current_slow: Option<u64>, next: &Chosen) -> bool {
    if !matches!(current.source, RouteSource::Proxy | RouteSource::Bypass) {
        return false;
    }
    match (next.source, current_slow) {
        (RouteSource::None, _) => true,
        (RouteSource::Direct, Some(rate)) if next.slow => next.rate < 2 * rate.max(1),
        _ => false,
    }
}

/// Checks the route in use: light (does it answer?) or full (also: is it fast enough?).
async fn check_route(prober: &Prober, chosen: &Chosen, full: bool) -> Result<(), Trouble> {
    prober.check(&chosen.route, LIGHT_CHECK_TIMEOUT).await.map_err(Trouble::Dead)?;
    if !full {
        return Ok(());
    }
    // the small answer passed but the page does not load at all: throttling, not an outage
    let speed = prober.speed(&chosen.route).await.map_err(|_| Trouble::Slow(0))?;
    let bypass_ok = chosen.source == RouteSource::Bypass && speed.rate >= probe::BYPASS_MIN_RATE;
    if speed.fast_enough() || bypass_ok { Ok(()) } else { Err(Trouble::Slow(speed.rate)) }
}

impl RouteWatch for RouteSupervisor {
    fn report(&self, url: &str, outcome: Result<Duration, (&NetError, Duration)>) {
        self.note_request(url, outcome);
    }

    fn changed(&self) -> BoxFuture<'_, ()> {
        let mut epoch = self.epoch.subscribe();
        Box::pin(async move {
            if epoch.changed().await.is_err() {
                std::future::pending::<()>().await;
            }
        })
    }

    fn describe(&self) -> String {
        let state = self.state();
        match state.source {
            RouteSource::Bypass | RouteSource::Proxy => state.label,
            RouteSource::Direct | RouteSource::None => String::new(),
        }
    }
}
