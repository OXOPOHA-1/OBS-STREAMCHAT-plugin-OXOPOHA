//! The route search: which way reaches YouTube right now.
//!
//! Order: the proxy from the settings; direct, if it is fast enough; the Windows system proxy and
//! then VPN programs' usual local ports; the throttling bypass strategies; finally a slow direct
//! route, or nothing at all. A working proxy beats the bypass, which beats a slow direct route.
//! Proxies are accepted on the quick check alone: a VPN that answers is what the user set up.

use crate::route::{HostPort, ProxyKind, ProxySpec, Route, Strategy};

use super::probe::{BYPASS_MIN_RATE, CHECK_TIMEOUT, DIRECT_RECHECK_TIMEOUT, Prober, Speed};
use super::{LOG, ProxyOrigin, RouteSource};

/// The host on which VPN programs listen.
const LOCAL_HOST: &str = "127.0.0.1";

/// A route and what is known about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Chosen {
    /// What connections do; [`Route::Direct`] for [`RouteSource::None`] as well.
    pub(crate) route: Route,
    pub(crate) source: RouteSource,
    pub(crate) origin: Option<ProxyOrigin>,
    /// Direct, below the good rate, and nothing better was found.
    pub(crate) slow: bool,
    /// The measured rate of a slow direct route (bytes per second), 0 when unknown.
    pub(crate) rate: u64,
    /// The proxy from the settings was tried and did not work.
    pub(crate) proxy_failed: bool,
}

impl Chosen {
    pub(crate) fn direct() -> Chosen {
        Chosen {
            route: Route::Direct,
            source: RouteSource::Direct,
            origin: None,
            slow: false,
            rate: 0,
            proxy_failed: false,
        }
    }

    fn slow_direct(rate: u64) -> Chosen {
        Chosen { slow: true, rate, ..Chosen::direct() }
    }

    fn none() -> Chosen {
        Chosen { source: RouteSource::None, ..Chosen::direct() }
    }

    pub(crate) fn bypass(strategy: Strategy) -> Chosen {
        Chosen { route: Route::Bypass { strategy }, source: RouteSource::Bypass, ..Chosen::direct() }
    }

    pub(crate) fn proxy(route: Route, origin: ProxyOrigin) -> Chosen {
        Chosen { route, source: RouteSource::Proxy, origin: Some(origin), ..Chosen::direct() }
    }
}

/// Finds the best route now. `known_direct` is the rate direct was just measured at by the caller
/// (it was slow), so it is not measured a second time.
pub(crate) async fn search(
    prober: &Prober,
    configured: Option<&ProxySpec>,
    known_direct: Option<u64>,
    ports: &[u16],
) -> Chosen {
    let mut proxy_failed = false;
    if let Some(spec) = configured {
        match probe_proxy(prober, spec).await {
            Ok(route) => return Chosen::proxy(route, ProxyOrigin::Setting),
            Err(e) => {
                log::info!(target: LOG, "the proxy from the settings ({spec}) does not work ({e}); looking for another way");
                proxy_failed = true;
            }
        }
    }
    let mut chosen = search_without_setting(prober, known_direct, ports).await;
    chosen.proxy_failed = proxy_failed;
    chosen
}

async fn search_without_setting(prober: &Prober, known_direct: Option<u64>, ports: &[u16]) -> Chosen {
    // `Some(rate)`: direct opens, but slowly
    let mut direct = None;
    if !prober.block_direct {
        if let Some(rate) = known_direct {
            log::info!(target: LOG, "direct opens but is very slow ({} KiB/s): looks like throttling", rate / 1024);
            direct = Some(rate);
        } else {
            match prober.check(&Route::Direct, CHECK_TIMEOUT).await {
                Ok(_) => match prober.speed(&Route::Direct).await {
                    Ok(speed) if speed.fast_enough() => return Chosen::direct(),
                    Ok(speed) => {
                        log::info!(target: LOG, "direct opens but is very slow ({speed}): looks like throttling");
                        direct = Some(speed.rate);
                    }
                    Err(e) => {
                        log::info!(target: LOG, "direct: the page does not load ({e})");
                        direct = Some(0);
                    }
                },
                Err(e) => log::info!(target: LOG, "direct does not open: {e}"),
            }
        }
    }

    for (spec, origin) in candidates(prober, ports).await {
        match probe_proxy(prober, &spec).await {
            Ok(route) => {
                log::info!(target: LOG, "YouTube opens through {} ({origin:?})", route.label());
                return Chosen::proxy(route, origin);
            }
            Err(e) => log::info!(target: LOG, "{spec}: not usable ({e})"),
        }
    }

    let floor = (2 * direct.unwrap_or(0)).max(BYPASS_MIN_RATE);
    for strategy in Strategy::ALL {
        let route = Route::Bypass { strategy };
        let speed = match measure_route(prober, &route).await {
            Ok(speed) => speed,
            Err(e) => {
                log::info!(target: LOG, "bypass ({strategy}) did not help ({e})");
                continue;
            }
        };
        if !speed.fast_enough() && speed.rate < floor {
            log::info!(target: LOG, "bypass ({strategy}) is still slow: {speed}");
            continue;
        }
        log::info!(target: LOG, "YouTube opens with the bypass ({strategy}): {speed}");
        // direct did not open at all: maybe that was a moment's outage, so try it once more
        // rather than stay on a bypass that is not needed
        if direct.is_none() && !prober.block_direct && direct_is_back(prober).await {
            log::info!(target: LOG, "direct opens again: no bypass needed");
            return Chosen::direct();
        }
        return Chosen::bypass(strategy);
    }

    match direct {
        Some(rate) => Chosen::slow_direct(rate),
        None => Chosen::none(),
    }
}

async fn measure_route(prober: &Prober, route: &Route) -> Result<Speed, String> {
    prober.check(route, CHECK_TIMEOUT).await?;
    prober.speed(route).await
}

async fn direct_is_back(prober: &Prober) -> bool {
    if prober.check(&Route::Direct, DIRECT_RECHECK_TIMEOUT).await.is_err() {
        return false;
    }
    prober.speed(&Route::Direct).await.is_ok_and(|s| s.fast_enough())
}

/// The system proxies, then the open usual ports not already among them.
async fn candidates(prober: &Prober, ports: &[u16]) -> Vec<(ProxySpec, ProxyOrigin)> {
    let mut list: Vec<(ProxySpec, ProxyOrigin)> =
        prober.probe.system_proxies().await.into_iter().map(|p| (p, ProxyOrigin::System)).collect();
    for port in prober.probe.open_ports(LOCAL_HOST, ports).await {
        if !list.iter().any(|(p, _)| p.addr.host == LOCAL_HOST && p.addr.port == port) {
            let spec = ProxySpec { kind: None, addr: HostPort::new(LOCAL_HOST, port), auth: None };
            list.push((spec, ProxyOrigin::Port));
        }
    }
    list
}

/// Checks a proxy with the quick check. A proxy of unknown type is tried as HTTP, then as SOCKS5
/// (many programs serve both on one port); the first that works fixes the type.
pub(crate) async fn probe_proxy(prober: &Prober, spec: &ProxySpec) -> Result<Route, String> {
    let kinds = match spec.kind {
        Some(kind) => vec![kind],
        None => vec![ProxyKind::HttpConnect, ProxyKind::Socks5],
    };
    let mut last = String::from("no proxy type to try");
    for kind in kinds {
        let route = spec.route(kind);
        match prober.check(&route, CHECK_TIMEOUT).await {
            Ok(_) => return Ok(route),
            Err(e) => last = e,
        }
    }
    Err(last)
}
