//! Stream Chat networking: HTTPS and WebSocket clients, proxies and the route to throttled services.
//!
//! [`NetClient`] implements the core [`Http`](streamchat_core::net::Http) and
//! [`WsDial`](streamchat_core::net::WsDial) traits. Every connection goes through one pipeline:
//!
//! ```text
//! DNS + TCP (TCP_NODELAY) -> [HTTP CONNECT or SOCKS5 tunnel] -> [ClientHello splitter] -> TLS
//!     -> HTTP/1.1 (hyper) or WebSocket (tungstenite)
//! ```
//!
//! Which optional stages a connection uses is decided per host from the active [`Route`]
//! (see [`route`]), which can be switched at any time with [`NetClient::set_route`].
//! Russia throttles YouTube by reading the server name of the TLS ClientHello; the splitter
//! ([`hello`]) cuts that name across TLS records and TCP segments so it cannot be read.
//!
//! TLS is the operating system's on Windows (some services reject other fingerprints) and
//! rustls elsewhere. Only HTTP/1.1 is spoken.

mod client;
mod connect;
mod decode;
pub mod hello;
mod measure;
pub mod route;
mod split;
mod stream;
pub mod supervisor;
mod tls;
mod ws;

pub use client::{NetClient, NetOptions, Observer};
pub use measure::{Measure, MeasureLimits};
pub use route::{
    BadProxy, HostClass, HostPort, ProxyAuth, ProxyKind, ProxySpec, Route, Strategy, host_class, parse_proxy,
};
pub use supervisor::{
    NetProbe, Probe, Probing, ProxyOrigin, RouteSource, RouteState, RouteSupervisor, SupervisorOptions,
};

use streamchat_core::i18n::{self, Lang};

/// Registers this crate's translations.
pub fn register_locales() {
    i18n::register(Lang::En, include_str!("../locale/en-US.ini"));
    i18n::register(Lang::Ru, include_str!("../locale/ru-RU.ini"));
    i18n::register(Lang::Uk, include_str!("../locale/uk-UA.ini"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_labels_are_translated() {
        register_locales();
        i18n::set_lang(Lang::Ru);
        assert_eq!(Route::Direct.label(), "напрямую");
        assert_eq!(Route::Bypass { strategy: Strategy::Split }.label(), "обход замедления (split)");
        i18n::set_lang(Lang::En);
        assert_eq!(Route::Bypass { strategy: Strategy::Multi }.label(), "throttling bypass (multi)");
        let proxy = ProxySpec {
            kind: Some(ProxyKind::Socks5),
            addr: HostPort::new("127.0.0.1", 1080),
            auth: Some(ProxyAuth { user: "u".into(), pass: "secret".into() }),
        };
        assert_eq!(proxy.route(ProxyKind::Socks5).label(), "socks5://***@127.0.0.1:1080");
    }
}
