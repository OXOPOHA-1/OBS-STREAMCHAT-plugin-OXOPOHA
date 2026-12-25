//! The route supervisor against a scripted network (paused time) and, for the real probes,
//! against local servers and proxies.

mod common;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::json;
use streamchat_core::clock::ManualClock;
use streamchat_core::i18n::{self, Lang};
use streamchat_core::model::State;
use streamchat_core::net::{BoxFuture, NetError, RouteWatch};
use streamchat_core::store::{MemStore, Store};
use streamchat_net::supervisor::COMMON_PORTS;
use streamchat_net::{
    HostPort, Measure, MeasureLimits, NetClient, NetOptions, Probe, Probing, ProxyAuth, ProxyKind, ProxyOrigin,
    ProxySpec, Route, RouteSource, RouteState, RouteSupervisor, Strategy, SupervisorOptions,
};
use tokio::time::{Instant, sleep, timeout};

use common::{FakeProxy, Reply, Server, client_for, response};

const CHECK: &str = "https://check.test/generate_204";
const PAGE: &str = "https://check.test/";
const CHAT: &str = "https://www.youtube.com/youtubei/v1/live_chat/get_live_chat?key=x";

/// How a route behaves on the scripted network.
#[derive(Clone, Copy, Debug)]
enum Net {
    /// Nothing answers.
    Dead,
    /// The `204` comes at once and the page at 256 KiB/s.
    Fast,
    /// The `204` comes at once, the page at this many bytes per second (well below the 256 KiB
    /// the measurement wants).
    Slow(u64),
    /// The first `n` quick checks fail, then it is [`Net::Fast`].
    DownFirst(usize),
}

/// A [`Probe`] that answers from a script and logs what was asked.
#[derive(Default)]
struct FakeNet {
    routes: Mutex<HashMap<Route, Net>>,
    checks: Mutex<HashMap<Route, usize>>,
    open: Mutex<Vec<u16>>,
    system: Mutex<Vec<ProxySpec>>,
    calls: Mutex<Vec<(Route, &'static str)>>,
}

impl FakeNet {
    fn new() -> Arc<FakeNet> {
        Arc::new(FakeNet::default())
    }

    fn set(&self, route: Route, net: Net) {
        self.routes.lock().insert(route, net);
    }

    fn calls(&self) -> Vec<(Route, &'static str)> {
        self.calls.lock().clone()
    }

    fn count(&self, route: &Route, what: &str) -> usize {
        self.calls.lock().iter().filter(|(r, w)| r == route && *w == what).count()
    }

    fn forget_calls(&self) {
        self.calls.lock().clear();
    }

    async fn answer(&self, route: &Route, url: &str, limits: &MeasureLimits) -> Measure {
        let check = url == CHECK;
        self.calls.lock().push((route.clone(), if check { "check" } else { "speed" }));
        let mut net = self.routes.lock().get(route).copied().unwrap_or(Net::Dead);
        if let Net::DownFirst(n) = net {
            let mut checks = self.checks.lock();
            let seen = checks.entry(route.clone()).or_default();
            if check {
                *seen += 1;
            }
            net = if *seen <= n { Net::Dead } else { Net::Fast };
        }
        let dead = Measure {
            status: None,
            bytes: 0,
            elapsed: Duration::from_millis(5),
            closed: false,
            error: Some(NetError::Connect("refused".into())),
        };
        let answer = |status, bytes, ms: u64, error: Option<NetError>| Measure {
            status: Some(status),
            bytes,
            elapsed: Duration::from_millis(ms),
            closed: error.is_none(),
            error,
        };
        let m = match (net, check) {
            (Net::Dead, _) => dead,
            (_, true) => answer(204, 300, 50, None),
            (Net::Slow(rate), false) => {
                let ms = u64::try_from(limits.timeout.as_millis()).unwrap();
                answer(200, (rate * ms / 1000) as usize, ms, Some(NetError::Timeout { received: true }))
            }
            (_, false) => answer(200, limits.max_bytes, 1000, None),
        };
        sleep(m.elapsed).await;
        m
    }
}

impl Probe for FakeNet {
    fn measure<'a>(&'a self, route: &'a Route, url: &'a str, limits: MeasureLimits) -> BoxFuture<'a, Measure> {
        Box::pin(async move { self.answer(route, url, &limits).await })
    }

    fn open_ports<'a>(&'a self, _host: &'a str, ports: &'a [u16]) -> BoxFuture<'a, Vec<u16>> {
        let open = self.open.lock().clone();
        Box::pin(async move { ports.iter().copied().filter(|p| open.contains(p)).collect() })
    }

    fn system_proxies(&self) -> BoxFuture<'_, Vec<ProxySpec>> {
        let list = self.system.lock().clone();
        Box::pin(async move { list })
    }
}

fn proxy(kind: ProxyKind, port: u16) -> Route {
    Route::Proxy { kind, addr: HostPort::new("127.0.0.1", port), auth: None }
}

fn http(port: u16) -> Route {
    proxy(ProxyKind::HttpConnect, port)
}

fn socks(port: u16) -> Route {
    proxy(ProxyKind::Socks5, port)
}

fn bypass(strategy: Strategy) -> Route {
    Route::Bypass { strategy }
}

fn spec(kind: Option<ProxyKind>, port: u16, auth: Option<(&str, &str)>) -> ProxySpec {
    ProxySpec {
        kind,
        addr: HostPort::new("127.0.0.1", port),
        auth: auth.map(|(u, p)| ProxyAuth { user: u.into(), pass: p.into() }),
    }
}

struct Rig {
    sup: Arc<RouteSupervisor>,
    client: NetClient,
    store: Arc<MemStore>,
    states: Arc<Mutex<Vec<RouteState>>>,
}

impl Rig {
    fn state(&self) -> RouteState {
        self.sup.state()
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.sup.stop();
    }
}

fn start(net: &Arc<FakeNet>, store: Arc<MemStore>, tweak: impl FnOnce(&mut SupervisorOptions)) -> Rig {
    let client = NetClient::new(NetOptions::default());
    let states = Arc::new(Mutex::new(Vec::new()));
    let seen = states.clone();
    let mut options = SupervisorOptions::new(
        client.clone(),
        store.clone(),
        tokio::runtime::Handle::current(),
        ManualClock::new(1_000),
    );
    options.on_change = Arc::new(move |s: &RouteState| seen.lock().push(s.clone()));
    options.probing =
        Probing { probe: Some(net.clone()), check_url: CHECK.into(), speed_url: PAGE.into(), ..Probing::default() };
    tweak(&mut options);
    Rig { sup: RouteSupervisor::start(options), client, store, states }
}

/// Sleeps until `secs` after `t0`.
async fn at(t0: Instant, secs: u64) {
    tokio::time::sleep_until(t0 + Duration::from_secs(secs)).await;
}

fn saved(source: &str, extra: serde_json::Value) -> Arc<MemStore> {
    let store = Arc::new(MemStore::new());
    let mut doc = json!({ "proxy": null, "source": source, "configured": "" });
    if let (Some(doc), Some(extra)) = (doc.as_object_mut(), extra.as_object()) {
        doc.extend(extra.clone());
    }
    store.save("route", &doc);
    store
}

#[tokio::test(start_paused = true)]
async fn fast_direct_is_confirmed_without_a_search() {
    let net = FakeNet::new();
    net.set(Route::Direct, Net::Fast);
    let rig = start(&net, Arc::new(MemStore::new()), |_| {});
    sleep(Duration::from_secs(1)).await;
    assert!(net.calls().is_empty(), "the first check waits 2 s");
    sleep(Duration::from_secs(3)).await;
    assert_eq!(net.calls(), vec![(Route::Direct, "check"), (Route::Direct, "speed")]);
    let state = rig.state();
    assert_eq!((state.source, state.slow, state.checked_at), (RouteSource::Direct, false, 1_000));
    assert_eq!(state.status(), None);
    assert_eq!(rig.sup.describe(), "");
    // the next minute: a light check only
    sleep(Duration::from_secs(60)).await;
    assert_eq!(net.count(&Route::Direct, "check"), 2);
    assert_eq!(net.count(&Route::Direct, "speed"), 1);
}

#[tokio::test(start_paused = true)]
async fn the_proxy_from_the_settings_wins_on_the_quick_check_and_is_saved_without_credentials() {
    let net = FakeNet::new();
    let setting = spec(Some(ProxyKind::HttpConnect), 3128, Some(("alice", "s3cret")));
    let route = setting.route(ProxyKind::HttpConnect);
    net.set(route.clone(), Net::Slow(1_000));
    net.set(Route::Direct, Net::Fast);
    let rig = start(&net, Arc::new(MemStore::new()), |o| o.configured = Some(setting.clone()));
    // the setting differs from what the (absent) saved route was found for: searched at once
    sleep(Duration::from_millis(400)).await;
    assert_eq!(net.calls(), vec![(route.clone(), "check")], "a proxy is not speed-tested");
    assert_eq!(rig.client.route(), route);
    let state = rig.state();
    assert_eq!((state.source, state.origin), (RouteSource::Proxy, Some(ProxyOrigin::Setting)));
    assert_eq!(state.label, "http://***@127.0.0.1:3128");
    assert_eq!(rig.sup.describe(), state.label);

    let doc = rig.store.load("route").unwrap();
    let text = doc.to_string();
    assert!(!text.contains("alice") && !text.contains("s3cret"), "{text}");
    assert_eq!(doc["source"], "config");
    assert_eq!(doc["proxy"], json!({ "host": "127.0.0.1", "port": 3128, "type": "http", "auth": true }));
    assert_eq!(doc["configured"], "http://***@127.0.0.1:3128");
}

#[tokio::test(start_paused = true)]
async fn a_failing_setting_is_reported_and_the_system_proxy_is_tried_after_slow_direct() {
    let net = FakeNet::new();
    let setting = spec(Some(ProxyKind::HttpConnect), 3128, None);
    net.set(Route::Direct, Net::Slow(8_000));
    net.set(socks(9000), Net::Fast);
    *net.system.lock() = vec![spec(None, 9000, None)];
    *net.open.lock() = vec![10809];
    net.set(http(10809), Net::Fast);
    let rig = start(&net, Arc::new(MemStore::new()), |o| o.configured = Some(setting.clone()));
    sleep(Duration::from_secs(20)).await;
    assert_eq!(
        net.calls(),
        vec![
            (http(3128), "check"),
            (Route::Direct, "check"),
            (Route::Direct, "speed"),
            (http(9000), "check"),
            (socks(9000), "check"),
        ]
    );
    let state = rig.state();
    assert_eq!((state.source, state.origin), (RouteSource::Proxy, Some(ProxyOrigin::System)));
    assert_eq!(rig.client.route(), socks(9000));
    assert_eq!(state.unused_proxy.as_deref(), Some("http://127.0.0.1:3128"));
    assert!(state.proxy_status().is_some());
}

#[tokio::test(start_paused = true)]
async fn local_ports_are_tried_http_before_socks_after_the_system_proxy() {
    let net = FakeNet::new();
    // the system proxy points at one of the usual ports: that port is not tried twice
    *net.system.lock() = vec![spec(Some(ProxyKind::HttpConnect), 10808, None)];
    *net.open.lock() = vec![1080, 10808, 10809];
    net.set(socks(10809), Net::Fast);
    net.set(socks(1080), Net::Fast);
    let rig = start(&net, Arc::new(MemStore::new()), |o| o.probing.ports = COMMON_PORTS.to_vec());
    sleep(Duration::from_secs(20)).await;
    let after_retry: Vec<_> = net.calls().into_iter().skip_while(|(r, _)| *r == Route::Direct).collect();
    assert_eq!(after_retry, vec![(http(10808), "check"), (http(10809), "check"), (socks(10809), "check")]);
    let state = rig.state();
    assert_eq!((state.source, state.origin), (RouteSource::Proxy, Some(ProxyOrigin::Port)));
    assert_eq!(rig.client.route(), socks(10809));
    assert_eq!(rig.store.load("route").unwrap()["source"], "port");
}

#[tokio::test(start_paused = true)]
async fn bypass_strategies_go_in_order_and_must_beat_twice_the_direct_rate() {
    let net = FakeNet::new();
    net.set(Route::Direct, Net::Slow(10_000));
    net.set(bypass(Strategy::TlsrecSplit), Net::Dead);
    net.set(bypass(Strategy::Split), Net::Slow(18_000));
    net.set(bypass(Strategy::Tlsrec), Net::Slow(24_000));
    net.set(bypass(Strategy::Multi), Net::Fast);
    let rig = start(&net, Arc::new(MemStore::new()), |_| {});
    sleep(Duration::from_secs(50)).await;
    let bypasses: Vec<_> = net.calls().into_iter().filter(|(r, _)| matches!(r, Route::Bypass { .. })).collect();
    assert_eq!(
        bypasses,
        vec![
            (bypass(Strategy::TlsrecSplit), "check"),
            (bypass(Strategy::Split), "check"),
            (bypass(Strategy::Split), "speed"),
            (bypass(Strategy::Tlsrec), "check"),
            (bypass(Strategy::Tlsrec), "speed"),
        ]
    );
    let state = rig.state();
    assert_eq!((state.source, state.strategy), (RouteSource::Bypass, Some(Strategy::Tlsrec)));
    assert_eq!(rig.client.route(), bypass(Strategy::Tlsrec));
    assert_eq!(rig.store.load("route").unwrap()["bypass"], "tlsrec");
}

#[tokio::test(start_paused = true)]
async fn a_bypass_found_while_direct_was_down_is_dropped_when_direct_is_back() {
    // first search: direct misses twice (light check, quick retry), and also during the search
    let net = FakeNet::new();
    net.set(Route::Direct, Net::DownFirst(3));
    net.set(bypass(Strategy::TlsrecSplit), Net::Fast);
    let rig = start(&net, Arc::new(MemStore::new()), |_| {});
    sleep(Duration::from_secs(30)).await;
    let tail: Vec<_> = net.calls().into_iter().rev().take(4).collect();
    assert_eq!(tail[0], (Route::Direct, "speed"));
    assert_eq!(tail[1], (Route::Direct, "check"));
    assert_eq!(rig.state().source, RouteSource::Direct);

    // direct stays down: the bypass is taken
    let net = FakeNet::new();
    net.set(bypass(Strategy::TlsrecSplit), Net::Fast);
    let rig = start(&net, Arc::new(MemStore::new()), |_| {});
    sleep(Duration::from_secs(30)).await;
    assert_eq!(rig.client.route(), bypass(Strategy::TlsrecSplit));
    assert_eq!(rig.sup.describe(), rig.state().label);
}

#[tokio::test(start_paused = true)]
async fn slow_direct_or_nothing_and_how_often_they_are_searched_again() {
    let net = FakeNet::new();
    net.set(Route::Direct, Net::Slow(5_000));
    let rig = start(&net, Arc::new(MemStore::new()), |_| {});
    let t0 = Instant::now();
    at(t0, 30).await;
    let state = rig.state();
    assert_eq!((state.source, state.slow), (RouteSource::Direct, true));
    assert_eq!(rig.store.load("route").unwrap()["slow"], true);
    // a slow direct route gets light checks every minute and a new search every 5 minutes
    // the last full check started at 10 s (the search after the slow first check)
    let speeds = net.count(&Route::Direct, "speed");
    at(t0, 350).await;
    assert_eq!(net.count(&Route::Direct, "speed"), speeds);
    at(t0, 375).await;
    assert_eq!(net.count(&Route::Direct, "speed"), speeds + 1);

    // nothing at all (direct blocked, a dead proxy on a usual port): searched every minute
    let net = FakeNet::new();
    *net.open.lock() = vec![10809];
    let rig = start(&net, Arc::new(MemStore::new()), |o| o.probing.block_direct = true);
    let t0 = Instant::now();
    at(t0, 30).await;
    assert_eq!(rig.state().source, RouteSource::None);
    assert_eq!(rig.client.route(), Route::Direct);
    let searches = |net: &FakeNet| net.count(&http(10809), "check");
    assert_eq!(searches(&net), 1);
    let states = rig.states.lock().len();
    at(t0, 59).await;
    assert_eq!(searches(&net), 1);
    at(t0, 61).await;
    assert_eq!(searches(&net), 2);
    at(t0, 121).await;
    assert_eq!(searches(&net), 3);
    assert_eq!(rig.state().source, RouteSource::None);
    assert_eq!(rig.states.lock().len(), states, "no change, no callback");
}

#[tokio::test(start_paused = true)]
async fn a_route_that_misses_once_gets_a_second_chance_15_s_later() {
    let net = FakeNet::new();
    net.set(http(10809), Net::Fast);
    net.set(Route::Direct, Net::Fast);
    let store = saved("port", json!({ "proxy": { "host": "127.0.0.1", "port": 10809, "type": "http" } }));
    let rig = start(&net, store, |_| {});
    let t0 = Instant::now();
    assert_eq!(rig.client.route(), http(10809), "the saved route is used at once");
    at(t0, 4).await;
    assert_eq!(rig.state().checked_at, 1_000);
    net.set(http(10809), Net::Dead);
    at(t0, 74).await;
    assert_eq!(net.count(&Route::Direct, "check"), 0, "one miss starts no search");
    assert_eq!(rig.client.route(), http(10809));
    at(t0, 77).await;
    assert_eq!(rig.client.route(), Route::Direct, "the second miss does");
}

#[tokio::test(start_paused = true)]
async fn a_dead_vpn_is_kept_rather_than_nothing_but_replaced_by_slow_direct() {
    let store = || saved("port", json!({ "proxy": { "host": "127.0.0.1", "port": 10809, "type": "http" } }));
    let net = FakeNet::new();
    let rig = start(&net, store(), |_| {});
    sleep(Duration::from_secs(30)).await;
    let state = rig.state();
    assert_eq!((state.source, state.warned, state.weak), (RouteSource::Proxy, true, false));
    assert_eq!(rig.client.route(), http(10809));
    assert_eq!(state.status().map(|s| s.state), Some(State::Error));
    // it comes back: the next check clears the warning
    net.set(http(10809), Net::Fast);
    sleep(Duration::from_secs(60)).await;
    assert!(!rig.state().warned);
    assert_eq!(rig.state().status().map(|s| s.state), Some(State::Ok));

    let net = FakeNet::new();
    net.set(Route::Direct, Net::Slow(2_000));
    let rig = start(&net, store(), |_| {});
    sleep(Duration::from_secs(30)).await;
    let state = rig.state();
    assert_eq!((state.source, state.slow, state.warned), (RouteSource::Direct, true, false));
    assert_eq!(rig.client.route(), Route::Direct);
}

#[tokio::test(start_paused = true)]
async fn a_slow_bypass_is_kept_and_weak_until_direct_is_twice_as_fast() {
    let net = FakeNet::new();
    for s in Strategy::ALL {
        net.set(bypass(s), Net::Slow(12_000));
    }
    net.set(Route::Direct, Net::Slow(20_000));
    let rig = start(&net, saved("bypass", json!({ "bypass": "split" })), |_| {});
    let t0 = Instant::now();
    // the full check (8 s), then a search: direct and four strategies, 8 s each
    at(t0, 55).await;
    let state = rig.state();
    assert_eq!((state.source, state.weak, state.warned), (RouteSource::Bypass, true, true));
    assert_eq!(rig.client.route(), bypass(Strategy::Split));
    let status = state.status().unwrap();
    assert_eq!(status.state, State::Wait);
    assert_eq!(net.count(&Route::Direct, "speed"), 1);

    // weak: light checks keep the warning, complaints are ignored for 5 minutes
    at(t0, 100).await;
    for _ in 0..3 {
        rig.sup.report(CHAT, Err((&NetError::Timeout { received: false }, Duration::from_secs(25))));
    }
    at(t0, 301).await;
    assert!(rig.state().weak);
    assert_eq!(net.count(&Route::Direct, "speed"), 1);
    assert_eq!(net.count(&bypass(Strategy::Split), "speed"), 2, "the first check and the search");
    // more than 5 minutes after the last full one (10 s): a full check at 360 s, a new search,
    // still nothing better
    at(t0, 420).await;
    assert_eq!(net.count(&Route::Direct, "speed"), 2);
    assert!(rig.state().weak);
    // direct becomes twice as fast as the bypass: taken at the next full check (720 s)
    net.set(Route::Direct, Net::Slow(30_000));
    at(t0, 775).await;
    let state = rig.state();
    assert_eq!((state.source, state.slow, state.weak, state.warned), (RouteSource::Direct, true, false, false));
    assert_eq!(rig.client.route(), Route::Direct);
}

#[tokio::test(start_paused = true)]
async fn failing_youtube_triggers_a_full_check_no_sooner_than_30_s_after_the_last() {
    let net = FakeNet::new();
    net.set(bypass(Strategy::Split), Net::Fast);
    let rig = start(&net, saved("bypass", json!({ "bypass": "split" })), |_| {});
    let t0 = Instant::now();
    at(t0, 10).await;
    assert_eq!(net.count(&bypass(Strategy::Split), "speed"), 1);
    // other hosts and a single slow answer say nothing
    rig.sup.report("https://cdn.7tv.app/emote", Err((&NetError::Timeout { received: false }, Duration::ZERO)));
    rig.sup.report(CHAT, Ok(Duration::from_secs(9)));
    at(t0, 12).await;
    assert_eq!(net.count(&bypass(Strategy::Split), "speed"), 1);
    // a failure weighs two: dead. The last full check was at 2 s, so this one waits until 32 s
    let failed = NetError::Connect("reset".into());
    rig.sup.report(CHAT, Err((&failed, Duration::from_secs(1))));
    at(t0, 31).await;
    assert_eq!(net.count(&bypass(Strategy::Split), "speed"), 1);
    at(t0, 34).await;
    assert_eq!(net.count(&bypass(Strategy::Split), "speed"), 2, "a full check, out of turn");

    // a lagging chat (median above 3 s over more than 45 s) is the "slow" signal
    at(t0, 200).await;
    let t1 = Instant::now();
    for i in 0..8 {
        tokio::time::sleep_until(t1 + Duration::from_secs(7 * i)).await;
        rig.sup.report(CHAT, Ok(Duration::from_millis(3_500)));
    }
    sleep(Duration::from_secs(2)).await;
    assert_eq!(net.count(&bypass(Strategy::Split), "speed"), 3);
}

#[tokio::test(start_paused = true)]
async fn an_urgent_report_skips_the_second_chance() {
    let net = FakeNet::new();
    net.set(bypass(Strategy::Split), Net::Fast);
    net.set(Route::Direct, Net::Fast);
    let rig = start(&net, saved("bypass", json!({ "bypass": "split" })), |_| {});
    let t0 = Instant::now();
    at(t0, 40).await;
    net.set(bypass(Strategy::Split), Net::Dead);
    rig.sup.report(CHAT, Err((&NetError::Timeout { received: false }, Duration::from_secs(20))));
    sleep(Duration::from_secs(2)).await;
    assert_eq!(rig.client.route(), Route::Direct);
}

#[tokio::test(start_paused = true)]
async fn the_saved_route_is_used_at_once_and_needs_its_credentials() {
    let net = FakeNet::new();
    net.set(bypass(Strategy::Multi), Net::Fast);
    let rig = start(&net, saved("bypass", json!({ "bypass": "multi" })), |_| {});
    assert_eq!(rig.client.route(), bypass(Strategy::Multi));
    assert_eq!(rig.state().source, RouteSource::Bypass);
    assert_eq!(rig.states.lock().len(), 1, "the starting state is published");
    assert!(net.calls().is_empty());

    // a saved proxy with credentials, and the setting still names it: its credentials are used
    let setting = spec(None, 2080, Some(("bob", "pw")));
    let doc = json!({
        "proxy": { "host": "127.0.0.1", "port": 2080, "type": "socks", "auth": true },
        "configured": "***@127.0.0.1:2080",
    });
    let net = FakeNet::new();
    let rig = start(&net, saved("config", doc.clone()), |o| o.configured = Some(setting.clone()));
    assert_eq!(rig.client.route(), setting.route(ProxyKind::Socks5));
    assert_eq!(rig.state().origin, Some(ProxyOrigin::Setting));

    // without them the saved route is unusable: start direct and search soon
    let net = FakeNet::new();
    net.set(Route::Direct, Net::Fast);
    let rig = start(&net, saved("config", doc), |_| {});
    assert_eq!(rig.client.route(), Route::Direct);
    sleep(Duration::from_millis(2500)).await;
    assert_eq!(net.calls().first(), Some(&(Route::Direct, "check")));

    // garbage is ignored
    for bad in [json!({ "source": "bypass", "bypass": "nope" }), json!({ "source": "port", "proxy": null })] {
        let store = Arc::new(MemStore::new());
        store.save("route", &bad);
        let rig = start(&FakeNet::new(), store, |_| {});
        assert_eq!(rig.client.route(), Route::Direct);
    }
}

#[tokio::test(start_paused = true)]
async fn without_youtube_everything_goes_direct_and_nothing_is_probed() {
    let net = FakeNet::new();
    net.set(bypass(Strategy::Split), Net::Fast);
    let rig = start(&net, saved("bypass", json!({ "bypass": "split" })), |o| o.needed = false);
    let t0 = Instant::now();
    assert_eq!(rig.client.route(), Route::Direct);
    rig.sup.report(CHAT, Err((&NetError::Connect("x".into()), Duration::ZERO)));
    at(t0, 200).await;
    assert!(net.calls().is_empty());
    assert_eq!(rig.state().status(), None);

    // needed again: the saved route at once, then checked
    let changed = rig.sup.changed();
    rig.sup.set_needed(true);
    timeout(Duration::from_millis(1), changed).await.expect("the route changed");
    assert_eq!(rig.client.route(), bypass(Strategy::Split));
    sleep(Duration::from_secs(1)).await;
    assert_eq!(net.count(&bypass(Strategy::Split), "speed"), 1, "the first check is a full one");

    rig.sup.set_needed(false);
    assert_eq!(rig.client.route(), Route::Direct);
    assert_eq!(rig.state().source, RouteSource::Direct);
}

#[tokio::test(start_paused = true)]
async fn a_changed_proxy_setting_forces_a_search() {
    let net = FakeNet::new();
    net.set(Route::Direct, Net::Fast);
    let rig = start(&net, Arc::new(MemStore::new()), |_| {});
    sleep(Duration::from_secs(5)).await;
    net.forget_calls();
    let setting = spec(None, 7890, None);
    net.set(socks(7890), Net::Fast);
    let changed = rig.sup.changed();
    rig.sup.set_configured_proxy(Some(setting));
    timeout(Duration::from_secs(1), changed).await.expect("the route changed");
    assert_eq!(net.calls(), vec![(http(7890), "check"), (socks(7890), "check")]);
    let state = rig.state();
    assert_eq!((state.source, state.origin, state.configured), (RouteSource::Proxy, Some(ProxyOrigin::Setting), true));

    // removing it searches again even though the proxy still works
    net.forget_calls();
    rig.sup.set_configured_proxy(None);
    sleep(Duration::from_secs(2)).await;
    assert_eq!(net.calls().first(), Some(&(Route::Direct, "check")));
    assert_eq!(rig.client.route(), Route::Direct);
}

#[tokio::test(start_paused = true)]
async fn recheck_now_runs_a_full_check_at_once_and_stop_ends_everything() {
    let net = FakeNet::new();
    net.set(Route::Direct, Net::Fast);
    let rig = start(&net, Arc::new(MemStore::new()), |_| {});
    sleep(Duration::from_secs(10)).await;
    rig.sup.recheck_now();
    sleep(Duration::from_millis(1100)).await;
    assert_eq!(net.count(&Route::Direct, "speed"), 2);
    rig.sup.stop();
    net.forget_calls();
    sleep(Duration::from_secs(600)).await;
    assert!(net.calls().is_empty());
}

#[test]
fn status_texts() {
    streamchat_net::register_locales();
    let state = RouteState {
        source: RouteSource::Direct,
        label: String::new(),
        strategy: None,
        origin: None,
        slow: false,
        weak: false,
        warned: false,
        checked_at: 0,
        configured: false,
        unused_proxy: None,
    };
    let proxy = RouteState {
        source: RouteSource::Proxy,
        label: "http://127.0.0.1:10809".into(),
        origin: Some(ProxyOrigin::Port),
        ..state.clone()
    };
    let bypass = RouteState { source: RouteSource::Bypass, strategy: Some(Strategy::Split), ..state.clone() };
    let row =
        |s: &RouteState| s.status().map(|s| (s.platform, s.channel, s.state, s.text, s.detail.unwrap_or_default()));

    i18n::set_lang(Lang::Ru);
    let ext = "VPN-расширение в браузере программе не поможет: оно работает только для сайтов в браузере";
    assert_eq!(row(&state), None);
    assert_eq!(
        row(&RouteState { slow: true, ..state.clone() }),
        Some((
            "app".into(),
            "YouTube".into(),
            State::Wait,
            "YouTube замедлен".into(),
            format!(
                "YouTube открывается медленно, и обойти замедление не получилось. Чат работает, но может запаздывать \
                 на несколько секунд. Программа продолжает искать путь сама. Если чат встанет — поможет VPN-программа \
                 (v2rayN, Hiddify, Happ, Amnezia и др.). {ext}"
            )
        ))
    );
    assert_eq!(
        row(&bypass),
        Some((
            "youtube".into(),
            "Путь до YouTube".into(),
            State::Ok,
            "Обход замедления".into(),
            "YouTube в этой сети замедлен — программа обходит замедление сама, VPN не нужен".into()
        ))
    );
    assert_eq!(
        row(&proxy),
        Some((
            "youtube".into(),
            "Путь до YouTube".into(),
            State::Ok,
            "Через VPN".into(),
            "YouTube идёт через http://127.0.0.1:10809 (VPN-программа)".into()
        ))
    );
    let none = RouteState { source: RouteSource::None, ..state.clone() };
    assert_eq!(
        row(&none).map(|r| (r.2, r.3, r.4)),
        Some((
            State::Error,
            "YouTube не открывается".into(),
            format!(
                "Ни напрямую, ни с обходом замедления, ни через VPN. Программа продолжает искать путь сама (раз в \
                 минуту). Включите VPN-программу (v2rayN, Hiddify, Happ, Amnezia и др.) — программа найдёт её сама. {ext}"
            )
        ))
    );
    let weak = |s: &RouteState| RouteState { weak: true, warned: true, ..s.clone() };
    assert_eq!(row(&weak(&bypass)).map(|r| (r.2, r.3)), Some((State::Wait, "Обход замедления помогает слабо".into())));
    assert_eq!(row(&weak(&proxy)).map(|r| (r.2, r.3)), Some((State::Wait, "VPN работает медленно".into())));
    assert_eq!(
        row(&weak(&proxy)).map(|r| r.4),
        Some(format!(
            "YouTube грузится медленно, а лучшего пути программа не нашла. Чат работает, но может запаздывать. \
             Программа проверяет снова раз в 5 минут. Помогает VPN-программа (v2rayN, Hiddify, Happ, Amnezia и др.). {ext}"
        ))
    );
    let warned = |s: &RouteState| RouteState { warned: true, ..s.clone() };
    assert_eq!(
        row(&warned(&bypass)).map(|r| (r.2, r.3, r.4)),
        Some((
            State::Error,
            "Обход замедления не помогает".into(),
            format!(
                "YouTube перестал открываться и с обходом замедления. Программа продолжает искать путь сама. Если не \
                 заработает — включите VPN-программу (v2rayN, Hiddify, Happ, Amnezia и др.). {ext}"
            )
        ))
    );
    assert_eq!(
        row(&warned(&proxy)).map(|r| (r.2, r.3, r.4)),
        Some((
            State::Error,
            "VPN не отвечает".into(),
            "YouTube идёт через http://127.0.0.1:10809, но он сейчас не отвечает. Проверьте, что VPN включён. Если \
             VPN теперь на другом порту — программа найдёт его сама в течение минуты"
                .into()
        ))
    );
    assert_eq!(state.proxy_status(), None);
    let unused = RouteState { unused_proxy: Some("http://127.0.0.1:3128".into()), ..state.clone() };
    let row = unused.proxy_status().unwrap();
    assert_eq!((row.text.as_str(), row.state), ("Прокси не используется", State::Error));
    assert_eq!(row.detail.as_deref(), Some("Указанный прокси http://127.0.0.1:3128 не работает — ищу другой путь"));

    i18n::set_lang(Lang::En);
    assert_eq!(row_text(&bypass), "Throttling bypass");
    assert_eq!(row_text(&weak(&proxy)), "VPN is slow");
    assert_eq!(row_text(&warned(&proxy)), "VPN is not answering");
    assert_eq!(row_text(&none), "YouTube does not open");
    let detail = proxy.status().and_then(|s| s.detail).unwrap();
    assert_eq!(detail, "YouTube goes through http://127.0.0.1:10809 (VPN program)");
}

fn row_text(state: &RouteState) -> String {
    state.status().map(|s| s.text).unwrap_or_default()
}

/// Real probes: a local server stands in for YouTube, a local HTTP proxy on a "usual" port for
/// a VPN program.
#[tokio::test]
async fn real_probes_find_a_proxy_on_a_scanned_port() {
    let server = page_server().await;
    let proxy = FakeProxy::http(server.addr, None).await;
    let client = client_for(&server);
    // a saved "nothing works" is searched again at the first check, without a second chance
    let mut options = SupervisorOptions::new(
        client.clone(),
        saved("none", json!({})),
        tokio::runtime::Handle::current(),
        ManualClock::new(1),
    );
    options.probing = Probing {
        probe: None,
        check_url: server.url("/generate_204"),
        speed_url: server.url("/"),
        ports: vec![closed_port().await, proxy.addr.port()],
        block_direct: true,
    };
    let sup = RouteSupervisor::start(options);
    let changed = sup.changed();
    sup.recheck_now();
    timeout(Duration::from_secs(20), changed).await.expect("a route was found");
    assert_eq!(client.route(), http(proxy.addr.port()));
    assert_eq!(sup.state().origin, Some(ProxyOrigin::Port));
    assert!(proxy.log.lock().targets.iter().any(|t| t.starts_with(common::HOST)));
    sup.stop();
}

#[tokio::test]
async fn real_probes_measure_direct_and_report_a_dead_proxy_setting() {
    let server = page_server().await;
    let client = client_for(&server);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let mut options = SupervisorOptions::new(
        client.clone(),
        Arc::new(MemStore::new()),
        tokio::runtime::Handle::current(),
        ManualClock::new(1),
    );
    options.on_change = Arc::new(move |s: &RouteState| {
        let _ = tx.send(s.clone());
    });
    options.configured = Some(spec(Some(ProxyKind::HttpConnect), closed_port().await, None));
    options.probing = Probing {
        probe: None,
        check_url: server.url("/generate_204"),
        speed_url: server.url("/"),
        ports: Vec::new(),
        block_direct: false,
    };
    let sup = RouteSupervisor::start(options);
    let found = timeout(Duration::from_secs(20), async {
        loop {
            match rx.recv().await {
                Some(state) if state.unused_proxy.is_some() => return state,
                Some(_) => continue,
                None => panic!("the supervisor went away"),
            }
        }
    })
    .await
    .expect("searched");
    assert_eq!((found.source, found.slow), (RouteSource::Direct, false));
    assert_eq!(client.route(), Route::Direct);
    let paths: Vec<_> = server.requests().into_iter().map(|s| s.path).collect();
    assert_eq!(paths, vec!["/generate_204", "/"]);
    let page = server.requests().into_iter().find(|s| s.path == "/").unwrap();
    assert_eq!(page.header("accept-encoding"), Some("identity"));
    sup.stop();
}

/// Answers `/generate_204` with 204 and everything else with a 300 KB page.
async fn page_server() -> Server {
    let page = vec![b'y'; 300_000];
    Server::start(move |seen| match seen.path.as_str() {
        "/generate_204" => Reply::Close(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\n\r\n".to_vec()),
        _ => Reply::Close(response(200, &[], &page)),
    })
    .await
}

/// A local port nothing listens on.
async fn closed_port() -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    listener.local_addr().unwrap().port()
}
