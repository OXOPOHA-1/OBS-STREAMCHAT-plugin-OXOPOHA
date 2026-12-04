//! Which way a connection goes.
//!
//! The app holds one active [`Route`]: straight to the internet, straight but with the first TLS
//! record cut so that DPI cannot read the server name ([`Route::Bypass`]), or through an upstream
//! proxy (a VPN program's local HTTP or SOCKS5 port). Hosts do not all follow it alike:
//!
//! * Twitch, Kick's API, Kick's chat socket (Pusher) and loopback never use the route: they work
//!   from everywhere, and a VPN that goes down must not take them with it;
//! * the hosts in [`SPLIT_HOSTS`] (YouTube and the emote services, all throttled in Russia)
//!   follow the route whatever it is;
//! * every other host follows it only when it is a proxy (under a bypass it goes direct, since
//!   cutting the ClientHello helps only against throttling by name).

use std::fmt;
use std::net::IpAddr;

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use streamchat_core::t;

/// How the first TLS record of a connection is cut. Tried in the order of [`Strategy::ALL`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Strategy {
    /// Two TLS records, written as two TCP segments.
    TlsrecSplit,
    /// The original record cut in two TCP segments.
    Split,
    /// Two TLS records in one TCP segment.
    Tlsrec,
    /// Four TLS records, the first byte alone, five segments in all.
    Multi,
}

impl Strategy {
    /// Every strategy, in the order a route search should try them.
    pub const ALL: [Strategy; 4] = [Strategy::TlsrecSplit, Strategy::Split, Strategy::Tlsrec, Strategy::Multi];

    /// The stable name used in settings and logs.
    pub fn as_str(self) -> &'static str {
        match self {
            Strategy::TlsrecSplit => "tlsrec-split",
            Strategy::Split => "split",
            Strategy::Tlsrec => "tlsrec",
            Strategy::Multi => "multi",
        }
    }

    /// The strategy with this [`Strategy::as_str`] name.
    pub fn parse(name: &str) -> Option<Strategy> {
        Strategy::ALL.into_iter().find(|s| s.as_str() == name)
    }
}

impl fmt::Display for Strategy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The protocol an upstream proxy speaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ProxyKind {
    /// An HTTP proxy, used through `CONNECT host:port`.
    HttpConnect,
    /// A SOCKS5 proxy; target hosts are always sent as names, so the proxy resolves them.
    Socks5,
}

impl ProxyKind {
    fn scheme(self) -> &'static str {
        match self {
            ProxyKind::HttpConnect => "http",
            ProxyKind::Socks5 => "socks5",
        }
    }
}

/// Proxy credentials. `Debug` never shows them.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct ProxyAuth {
    pub user: String,
    pub pass: String,
}

impl fmt::Debug for ProxyAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ProxyAuth(***)")
    }
}

/// A host name or IP address with a port. IPv6 addresses are kept without brackets.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct HostPort {
    pub host: String,
    pub port: u16,
}

impl HostPort {
    pub fn new(host: impl Into<String>, port: u16) -> HostPort {
        HostPort { host: host.into(), port }
    }
}

impl fmt::Display for HostPort {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.host.contains(':') {
            write!(f, "[{}]:{}", self.host, self.port)
        } else {
            write!(f, "{}:{}", self.host, self.port)
        }
    }
}

/// A proxy as written in the settings. `kind: None` means "find out": HTTP is tried before SOCKS5.
///
/// `Display` shows the type, address and port and hides credentials (`socks5://***@127.0.0.1:1080`),
/// so it is safe for logs and status lines. [`ProxySpec::to_setting`] gives the full stored form.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ProxySpec {
    pub kind: Option<ProxyKind>,
    pub addr: HostPort,
    pub auth: Option<ProxyAuth>,
}

/// The proxy setting could not be read (`host:port` with an optional scheme and `user:pass@`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BadProxy;

impl fmt::Display for BadProxy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the proxy is not written as host:port")
    }
}

impl std::error::Error for BadProxy {}

/// What `encodeURIComponent` leaves alone: letters, digits and `-_.!~*'()`.
const URI_COMPONENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'!')
    .remove(b'~')
    .remove(b'*')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')');

/// Reads the proxy setting.
///
/// Accepts `host:port`, `[ipv6]:port`, an optional scheme (`http://`, `https://`, `socks://`,
/// `socks5://`, `socks5h://`, any case) and optional percent-encoded `user[:pass]@` (split on the
/// last `@`, then on the first `:`, since passwords may contain `:`). An empty value, `auto` or
/// `авто` means "find a proxy automatically" and gives `Ok(None)`.
pub fn parse_proxy(text: &str) -> Result<Option<ProxySpec>, BadProxy> {
    let text = text.trim();
    let lower = text.to_lowercase();
    if text.is_empty() || lower == "auto" || lower == "авто" {
        return Ok(None);
    }
    let (kind, mut rest) = split_scheme(text);
    rest = rest.trim_end_matches('/');
    let mut auth = None;
    if let Some(at) = rest.rfind('@').filter(|&at| at > 0) {
        let (userinfo, host) = (&rest[..at], &rest[at + 1..]);
        let (user, pass) = userinfo.split_once(':').unwrap_or((userinfo, ""));
        auth = Some(ProxyAuth { user: uri_decode(user), pass: uri_decode(pass) });
        rest = host;
    }
    let addr = parse_host_port(rest).ok_or(BadProxy)?;
    Ok(Some(ProxySpec { kind, addr, auth }))
}

/// Removes a recognised scheme. The `://` is required: a host such as `httpbin.org` or
/// `socks.example` is a host, not a scheme followed by the rest of a name.
fn split_scheme(text: &str) -> (Option<ProxyKind>, &str) {
    let Some((scheme, rest)) = text.split_once("://") else { return (None, text) };
    match scheme.to_ascii_lowercase().as_str() {
        "http" | "https" => (Some(ProxyKind::HttpConnect), rest),
        "socks" | "socks5" | "socks5h" => (Some(ProxyKind::Socks5), rest),
        _ => (None, text),
    }
}

/// Like `decodeURIComponent`, keeping the text as written when it is not valid percent-encoding.
fn uri_decode(text: &str) -> String {
    match percent_decode_str(text).decode_utf8() {
        Ok(s) => s.into_owned(),
        Err(_) => text.to_string(),
    }
}

fn parse_host_port(text: &str) -> Option<HostPort> {
    let (host, port) = if let Some(inner) = text.strip_prefix('[') {
        let (host, port) = inner.split_once("]:")?;
        (host, port)
    } else {
        text.rsplit_once(':')?
    };
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-';
    let ipv6 = |c: char| c.is_ascii_hexdigit() || c == ':';
    let host_ok = !host.is_empty() && (host.chars().all(word) || host.chars().all(ipv6));
    let port_ok = (1..=5).contains(&port.len()) && port.bytes().all(|b| b.is_ascii_digit());
    if !host_ok || !port_ok {
        return None;
    }
    let port: u16 = port.parse().ok().filter(|&p| p > 0)?;
    Some(HostPort::new(host, port))
}

impl ProxySpec {
    /// The form stored in the settings: credentials percent-encoded so `#`, `/` or `:` in a
    /// password cannot break the address; no scheme when the type is still to be found out.
    pub fn to_setting(&self) -> String {
        let auth = match &self.auth {
            Some(a) => {
                let user = utf8_percent_encode(&a.user, URI_COMPONENT);
                if a.pass.is_empty() {
                    format!("{user}@")
                } else {
                    format!("{user}:{}@", utf8_percent_encode(&a.pass, URI_COMPONENT))
                }
            }
            None => String::new(),
        };
        match self.kind {
            Some(kind) => format!("{}://{auth}{}", kind.scheme(), self.addr),
            None => format!("{auth}{}", self.addr),
        }
    }

    /// The route through this proxy, speaking `kind` (needed when the setting left it open).
    pub fn route(&self, kind: ProxyKind) -> Route {
        Route::Proxy { kind: self.kind.unwrap_or(kind), addr: self.addr.clone(), auth: self.auth.clone() }
    }
}

impl fmt::Display for ProxySpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(kind) = self.kind {
            write!(f, "{}://", kind.scheme())?;
        }
        if self.auth.is_some() {
            f.write_str("***@")?;
        }
        write!(f, "{}", self.addr)
    }
}

/// The active way out. See the module documentation for which hosts follow it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum Route {
    #[default]
    Direct,
    /// Direct, with the first TLS record cut so the server name cannot be read on the wire.
    Bypass { strategy: Strategy },
    /// Through an upstream proxy.
    Proxy { kind: ProxyKind, addr: HostPort, auth: Option<ProxyAuth> },
}

impl Route {
    /// The proxy of a [`Route::Proxy`], as a setting value.
    pub fn proxy(&self) -> Option<ProxySpec> {
        match self {
            Route::Proxy { kind, addr, auth } => {
                Some(ProxySpec { kind: Some(*kind), addr: addr.clone(), auth: auth.clone() })
            }
            _ => None,
        }
    }

    /// A short translated label for status lines: "direct", "throttling bypass (split)", or the
    /// proxy without credentials.
    pub fn label(&self) -> String {
        match self {
            Route::Direct => t!("Net.Route.Direct"),
            Route::Bypass { strategy } => t!("Net.Route.Bypass", strategy = strategy),
            Route::Proxy { .. } => self.proxy().map(|p| p.to_string()).unwrap_or_default(),
        }
    }

    /// What a connection to `host` actually does under this route.
    pub(crate) fn path_for(&self, host: &str) -> Path {
        match (host_class(host), self) {
            (HostClass::NeverRouted, _) | (_, Route::Direct) => Path::Direct,
            (HostClass::Split, Route::Bypass { strategy }) => Path::Split(*strategy),
            (HostClass::Other, Route::Bypass { .. }) => Path::Direct,
            (_, Route::Proxy { .. }) => self.forced_path(),
        }
    }

    /// The path of this route for any host (used by measurements, which test the route itself).
    pub(crate) fn forced_path(&self) -> Path {
        match self {
            Route::Direct => Path::Direct,
            Route::Bypass { strategy } => Path::Split(*strategy),
            Route::Proxy { kind, addr, auth } => Path::Proxy { kind: *kind, addr: addr.clone(), auth: auth.clone() },
        }
    }
}

/// How one connection is made. Two connections with equal paths are interchangeable.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Path {
    Direct,
    Split(Strategy),
    Proxy { kind: ProxyKind, addr: HostPort, auth: Option<ProxyAuth> },
}

/// How a host relates to the route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostClass {
    /// Loopback, Twitch, Kick's API and Pusher: always direct.
    NeverRouted,
    /// Throttled services: follow every route, including the bypass.
    Split,
    /// Everything else: follows the route only when it is a proxy.
    Other,
}

/// Hosts (and their subdomains) whose connections follow the bypass.
pub const SPLIT_HOSTS: [&str; 12] = [
    "youtube.com",
    "youtu.be",
    "ytimg.com",
    "ggpht.com",
    "googleusercontent.com",
    "googlevideo.com",
    "youtube-nocookie.com",
    "7tv.app",
    "7tv.io",
    "betterttv.net",
    "frankerfacez.com",
    "jtvnw.net",
];

/// Classifies a host name or address (case-insensitive; brackets and a trailing dot are ignored).
pub fn host_class(host: &str) -> HostClass {
    let host = host.trim_start_matches('[').trim_end_matches(']').trim_end_matches('.').to_ascii_lowercase();
    let is_or_under = |domain: &str| host == domain || host.strip_suffix(domain).is_some_and(|p| p.ends_with('.'));
    let loopback =
        host == "localhost" || host.ends_with(".localhost") || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback());
    if loopback || is_or_under("twitch.tv") || is_or_under("pusher.com") || host == "kick.com" || host == "www.kick.com"
    {
        HostClass::NeverRouted
    } else if SPLIT_HOSTS.iter().any(|d| is_or_under(d)) {
        HostClass::Split
    } else {
        HostClass::Other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(kind: Option<ProxyKind>, host: &str, port: u16, auth: Option<(&str, &str)>) -> ProxySpec {
        ProxySpec {
            kind,
            addr: HostPort::new(host, port),
            auth: auth.map(|(u, p)| ProxyAuth { user: u.into(), pass: p.into() }),
        }
    }

    #[test]
    fn parses_proxy_settings() {
        use ProxyKind::*;
        assert_eq!(parse_proxy(""), Ok(None));
        assert_eq!(parse_proxy("  AUTO "), Ok(None));
        assert_eq!(parse_proxy("Авто"), Ok(None));
        assert_eq!(parse_proxy("127.0.0.1:10809"), Ok(Some(spec(None, "127.0.0.1", 10809, None))));
        assert_eq!(parse_proxy("http://127.0.0.1:10809/"), Ok(Some(spec(Some(HttpConnect), "127.0.0.1", 10809, None))));
        assert_eq!(
            parse_proxy("HTTPS://proxy.local:3128"),
            Ok(Some(spec(Some(HttpConnect), "proxy.local", 3128, None)))
        );
        assert_eq!(parse_proxy("socks5h://127.0.0.1:1080"), Ok(Some(spec(Some(Socks5), "127.0.0.1", 1080, None))));
        assert_eq!(parse_proxy("socks://[::1]:1080"), Ok(Some(spec(Some(Socks5), "::1", 1080, None))));
        assert_eq!(parse_proxy("::1:8080"), Ok(Some(spec(None, "::1", 8080, None))));
        assert_eq!(
            parse_proxy("socks5://us%40er:p%3Aa:ss@host:1"),
            Ok(Some(spec(Some(Socks5), "host", 1, Some(("us@er", "p:a:ss")))))
        );
        assert_eq!(parse_proxy("user@host:2"), Ok(Some(spec(None, "host", 2, Some(("user", ""))))));
        assert_eq!(parse_proxy("a@b@host:2"), Ok(Some(spec(None, "host", 2, Some(("a@b", ""))))));
        assert_eq!(parse_proxy("bad%zz:x@host:2"), Ok(Some(spec(None, "host", 2, Some(("bad%zz", "x"))))));
        assert_eq!(parse_proxy("httpbin.org:80"), Ok(Some(spec(None, "httpbin.org", 80, None))));
        for bad in ["host", "host:0", "host:65536", "host:123456", "@host:1", "ho st:1", "ftp://host:1", "[::1]"] {
            assert_eq!(parse_proxy(bad), Err(BadProxy), "{bad}");
        }
    }

    #[test]
    fn formats_proxy_settings_and_hides_credentials() {
        let p = spec(Some(ProxyKind::Socks5), "::1", 1080, Some(("u s", "p#/:")));
        assert_eq!(p.to_setting(), "socks5://u%20s:p%23%2F%3A@[::1]:1080");
        assert_eq!(p.to_string(), "socks5://***@[::1]:1080");
        assert!(!format!("{:?}", p).contains("p#/"));
        assert_eq!(parse_proxy(&p.to_setting()), Ok(Some(p)));
        let auto = spec(None, "127.0.0.1", 10809, Some(("user", "")));
        assert_eq!(auto.to_setting(), "user@127.0.0.1:10809");
        assert_eq!(auto.to_string(), "***@127.0.0.1:10809");
        assert_eq!(spec(Some(ProxyKind::HttpConnect), "h", 1, None).to_setting(), "http://h:1");
        let routed = auto.route(ProxyKind::Socks5);
        assert_eq!(routed.proxy().map(|p| p.kind), Some(Some(ProxyKind::Socks5)));
    }

    #[test]
    fn classifies_hosts() {
        use HostClass::*;
        for h in [
            "localhost",
            "127.0.0.1",
            "[::1]",
            "irc-ws.chat.twitch.tv",
            "twitch.tv",
            "kick.com",
            "WWW.KICK.COM",
            "ws-us2.pusher.com",
        ] {
            assert_eq!(host_class(h), NeverRouted, "{h}");
        }
        for h in [
            "www.youtube.com",
            "youtube.com.",
            "i.ytimg.com",
            "yt3.ggpht.com",
            "cdn.7tv.app",
            "7tv.io",
            "static-cdn.jtvnw.net",
            "youtu.be",
        ] {
            assert_eq!(host_class(h), Split, "{h}");
        }
        for h in
            ["files.kick.com", "fonts.gstatic.com", "notyoutube.com", "example.com", "evilkick.com", "api.kick.com"]
        {
            assert_eq!(host_class(h), Other, "{h}");
        }
    }

    #[test]
    fn paths_follow_the_host_class() {
        let bypass = Route::Bypass { strategy: Strategy::Multi };
        let proxy = spec(Some(ProxyKind::HttpConnect), "127.0.0.1", 10809, None).route(ProxyKind::HttpConnect);
        assert_eq!(bypass.path_for("www.youtube.com"), Path::Split(Strategy::Multi));
        assert_eq!(bypass.path_for("files.kick.com"), Path::Direct);
        assert_eq!(bypass.path_for("kick.com"), Path::Direct);
        assert!(matches!(proxy.path_for("files.kick.com"), Path::Proxy { .. }));
        assert!(matches!(proxy.path_for("www.youtube.com"), Path::Proxy { .. }));
        assert_eq!(proxy.path_for("irc-ws.chat.twitch.tv"), Path::Direct);
        assert_eq!(proxy.path_for("127.0.0.1"), Path::Direct);
        assert_eq!(Route::Direct.path_for("www.youtube.com"), Path::Direct);
        assert_eq!(bypass.forced_path(), Path::Split(Strategy::Multi));
    }

    #[test]
    fn strategies_round_trip() {
        for s in Strategy::ALL {
            assert_eq!(Strategy::parse(s.as_str()), Some(s));
        }
        assert_eq!(Strategy::parse("none"), None);
    }
}
