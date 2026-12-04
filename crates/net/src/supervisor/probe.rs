//! Probing a route: the quick `204` check, the page download that tells throttled from fast, the
//! scan for local proxy ports and the Windows system proxy.
//!
//! A `204` says nothing about speed: a throttled YouTube answers tiny requests at once and only
//! slows down real pages. So a route counts as good only after a 256 KiB download of the main page.

use std::sync::Arc;
use std::time::Duration;

use streamchat_core::net::BoxFuture;
use tokio::net::TcpStream;
use tokio::time::timeout;

use crate::client::NetClient;
use crate::measure::{Measure, MeasureLimits};
use crate::route::{ProxySpec, Route};

/// Time allowed for one probe during a search.
pub(crate) const CHECK_TIMEOUT: Duration = Duration::from_secs(8);
/// Time allowed for the quick check of the route in use: longer than during a search, since a
/// slow VPN is no reason to switch.
pub(crate) const LIGHT_CHECK_TIMEOUT: Duration = Duration::from_secs(15);
/// The quick re-check of direct after a bypass won while direct did not open at all.
pub(crate) const DIRECT_RECHECK_TIMEOUT: Duration = Duration::from_secs(4);
/// How much of the page the speed measurement downloads, and in how much time at most.
const SPEED_BYTES: usize = 256 * 1024;
const SPEED_BUDGET: Duration = Duration::from_secs(8);
/// Bytes per second from which a route is not throttled.
pub(crate) const GOOD_RATE: u64 = 64 * 1024;
/// A bypass is taken even below [`GOOD_RATE`] from this rate on: it still beats throttled direct.
pub(crate) const BYPASS_MIN_RATE: u64 = 16 * 1024;
/// Time allowed for a TCP connect to a local port during the scan.
const PORT_SCAN_TIMEOUT: Duration = Duration::from_millis(700);

/// Ports that VPN programs open on `127.0.0.1` by default (HTTP, SOCKS5 or both on one port),
/// in the order they are tried.
pub const COMMON_PORTS: [u16; 19] = [
    10809, 10808, // v2rayN (HTTP / SOCKS5)
    2080, 2081, // Nekoray / NekoBox / Throne / sing-box (mixed)
    7890, 7891, 7897, // Clash / Clash Verge / Mihomo
    12334, 12335, 2334, // Hiddify
    20171, 20170, 20172, // v2rayA
    1080, 1081, // Shadowsocks and others (SOCKS5)
    8889, 8118, 3128, 8080,
];

/// The page whose `204` answer proves that a route reaches YouTube.
pub const CHECK_URL: &str = "https://www.youtube.com/generate_204";
/// The page downloaded to tell a throttled route from a fast one.
pub const SPEED_URL: &str = "https://www.youtube.com/";

/// The primitives a route search is built from. [`NetProbe`] is the real one; tests replace it to
/// run the supervisor without a network.
pub trait Probe: Send + Sync + 'static {
    /// GETs `url` along `route` (see [`NetClient::measure`]).
    fn measure<'a>(&'a self, route: &'a Route, url: &'a str, limits: MeasureLimits) -> BoxFuture<'a, Measure>;
    /// Which of `ports` on `host` accept a TCP connection.
    fn open_ports<'a>(&'a self, host: &'a str, ports: &'a [u16]) -> BoxFuture<'a, Vec<u16>>;
    /// The proxies the operating system is set to use (empty when none, or not on Windows).
    fn system_proxies(&self) -> BoxFuture<'_, Vec<ProxySpec>>;
}

/// The real [`Probe`]: measurements through a [`NetClient`], real port scans and the Windows
/// proxy setting.
pub struct NetProbe {
    client: NetClient,
}

impl NetProbe {
    pub fn new(client: NetClient) -> NetProbe {
        NetProbe { client }
    }
}

impl Probe for NetProbe {
    fn measure<'a>(&'a self, route: &'a Route, url: &'a str, limits: MeasureLimits) -> BoxFuture<'a, Measure> {
        Box::pin(self.client.measure(route, url, limits))
    }

    fn open_ports<'a>(&'a self, host: &'a str, ports: &'a [u16]) -> BoxFuture<'a, Vec<u16>> {
        Box::pin(async move {
            let tries = ports.iter().map(|&port| async move {
                let open = matches!(timeout(PORT_SCAN_TIMEOUT, TcpStream::connect((host, port))).await, Ok(Ok(_)));
                open.then_some(port)
            });
            futures_util::future::join_all(tries).await.into_iter().flatten().collect()
        })
    }

    fn system_proxies(&self) -> BoxFuture<'_, Vec<ProxySpec>> {
        Box::pin(system::proxies())
    }
}

/// How fast a page came along a route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Speed {
    pub(crate) bytes: usize,
    /// Milliseconds from the start, connection setup included (at least 1).
    pub(crate) ms: u64,
    /// Bytes per second.
    pub(crate) rate: u64,
    /// The whole page arrived.
    pub(crate) closed: bool,
}

impl Speed {
    fn of(m: &Measure) -> Speed {
        let ms = u64::try_from(m.elapsed.as_millis()).unwrap_or(u64::MAX).max(1);
        let bytes = m.bytes as u64;
        Speed { bytes: m.bytes, ms, rate: bytes.saturating_mul(1000) / ms, closed: m.closed }
    }

    /// Fast enough not to look for anything better: the download reached [`GOOD_RATE`], or a
    /// small page arrived complete and quickly (the rate of a short download understates it).
    pub(crate) fn fast_enough(&self) -> bool {
        self.rate >= GOOD_RATE || (self.closed && self.bytes > 20_000 && self.ms < 3_000)
    }
}

impl std::fmt::Display for Speed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let seconds = Duration::from_millis(self.ms).as_secs_f64();
        write!(f, "{} KiB in {seconds:.1} s ({} KiB/s)", self.bytes / 1024, self.rate / 1024)
    }
}

/// The probe with the targets it is pointed at.
pub(crate) struct Prober {
    pub(crate) probe: Arc<dyn Probe>,
    pub(crate) check_url: String,
    pub(crate) speed_url: String,
    /// Makes direct and bypass routes fail, as if the network blocked them (tests).
    pub(crate) block_direct: bool,
}

impl Prober {
    fn blocked(&self, route: &Route) -> Result<(), String> {
        let direct = matches!(route, Route::Direct | Route::Bypass { .. });
        if self.block_direct && direct { Err("direct connections are blocked (test)".into()) } else { Ok(()) }
    }

    /// The quick check: does `route` get a `204` from the check URL within `wait`?
    pub(crate) async fn check(&self, route: &Route, wait: Duration) -> Result<Duration, String> {
        self.blocked(route)?;
        let limits = MeasureLimits {
            timeout: wait,
            // the status line is all that is needed; the answer has no body
            max_bytes: 64,
            headers: vec![("User-Agent".into(), "Mozilla/5.0".into())],
        };
        let m = self.probe.measure(route, &self.check_url, limits).await;
        match (m.status, m.error) {
            (Some(204), _) => Ok(m.elapsed),
            (Some(status), _) => Err(format!("answered HTTP {status}")),
            (None, Some(e)) => Err(e.to_string()),
            (None, None) => Err("the connection closed without an answer".into()),
        }
    }

    /// The speed measurement: up to 256 KiB of the uncompressed main page within 8 s. Running out
    /// of time after some bytes is a (slow) result; without a single byte it is a failure.
    pub(crate) async fn speed(&self, route: &Route) -> Result<Speed, String> {
        self.blocked(route)?;
        let limits = MeasureLimits { timeout: SPEED_BUDGET, max_bytes: SPEED_BYTES, headers: speed_headers() };
        let m = self.probe.measure(route, &self.speed_url, limits).await;
        if let Some(status) = m.status.filter(|&s| s != 200) {
            return Err(format!("answered HTTP {status}"));
        }
        match &m.error {
            None => Ok(Speed::of(&m)),
            Some(e) if e.is_slow() => Ok(Speed::of(&m)),
            Some(e) => Err(e.to_string()),
        }
    }
}

/// What a browser sends for the page, so the measurement sees the real page: no consent
/// interstitial, no compression (the byte count is the point).
fn speed_headers() -> Vec<(String, String)> {
    [
        ("Accept", "text/html"),
        ("Accept-Encoding", "identity"),
        ("Accept-Language", "ru-RU,ru;q=0.9"),
        ("Cookie", "SOCS=CAI; CONSENT=YES+1"),
    ]
    .into_iter()
    .map(|(n, v)| (n.to_string(), v.to_string()))
    .collect()
}

/// The proxy configured in Windows ("Use a proxy server", which VPN programs switch on in their
/// "system proxy" mode). PAC scripts and exceptions are not considered.
mod system {
    use super::*;

    #[cfg(windows)]
    pub(super) async fn proxies() -> Vec<ProxySpec> {
        use std::os::windows::process::CommandExt;
        const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings";
        // a console program started from a GUI process would flash a window without this
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let reg = match std::env::var_os("SystemRoot") {
            Some(root) => std::path::PathBuf::from(root).join("System32").join("reg.exe"),
            None => std::path::PathBuf::from("reg.exe"),
        };
        let query = tokio::task::spawn_blocking(move || {
            std::process::Command::new(reg).args(["query", KEY]).creation_flags(CREATE_NO_WINDOW).output()
        });
        match timeout(Duration::from_secs(5), query).await {
            Ok(Ok(Ok(out))) if out.status.success() => parse_reg_query(&String::from_utf8_lossy(&out.stdout)),
            _ => Vec::new(),
        }
    }

    #[cfg(not(windows))]
    pub(super) async fn proxies() -> Vec<ProxySpec> {
        Vec::new()
    }

    /// Reads the output of `reg query` on the Internet Settings key. The proxy counts only when
    /// `ProxyEnable` is 1; `ProxyServer` is either `host:port` or `http=h:p;https=h:p;socks=h:p`.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) fn parse_reg_query(text: &str) -> Vec<ProxySpec> {
        use crate::route::{ProxyKind, parse_proxy};
        let value = |name: &str| {
            text.lines().find_map(|line| {
                let rest = line.trim_start().strip_prefix(name)?;
                let rest = rest.strip_prefix(char::is_whitespace)?.trim_start();
                let (kind, value) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
                kind.starts_with("REG_").then(|| value.trim().to_string())
            })
        };
        if value("ProxyEnable").as_deref() != Some("0x1") {
            return Vec::new();
        }
        let mut list: Vec<ProxySpec> = Vec::new();
        for part in value("ProxyServer").unwrap_or_default().split(';').map(str::trim).filter(|p| !p.is_empty()) {
            let (kind, addr) = match part.split_once('=') {
                Some((scheme, addr)) if scheme.eq_ignore_ascii_case("socks") => (Some(ProxyKind::Socks5), addr),
                Some((scheme, addr)) if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") => {
                    (Some(ProxyKind::HttpConnect), addr)
                }
                _ => (None, part),
            };
            let Ok(Some(mut spec)) = parse_proxy(addr) else { continue };
            if kind.is_some() {
                spec.kind = kind;
            }
            if !list.contains(&spec) {
                list.push(spec);
            }
        }
        list
    }
}

#[cfg(test)]
mod tests {
    use super::system::parse_reg_query;
    use super::*;
    use crate::route::{HostPort, ProxyKind};

    #[test]
    fn reads_the_windows_proxy_setting() {
        let out = "\r\nHKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings\r\n    \
                   ProxyEnable    REG_DWORD    0x1\r\n    ProxyServer    REG_SZ    127.0.0.1:10809\r\n";
        let list = parse_reg_query(out);
        assert_eq!(list, vec![ProxySpec { kind: None, addr: HostPort::new("127.0.0.1", 10809), auth: None }]);

        let out = "    ProxyServer    REG_SZ    http=127.0.0.1:1;https=127.0.0.1:1;socks=127.0.0.1:2;ftp=x:3\r\n    \
                   ProxyEnable    REG_DWORD    0x1\r\n";
        let kinds: Vec<_> = parse_reg_query(out).into_iter().map(|p| (p.kind, p.addr.port)).collect();
        assert_eq!(kinds, vec![(Some(ProxyKind::HttpConnect), 1), (Some(ProxyKind::Socks5), 2)]);

        let off = "    ProxyEnable    REG_DWORD    0x0\r\n    ProxyServer    REG_SZ    127.0.0.1:10809\r\n";
        assert!(parse_reg_query(off).is_empty());
        assert!(parse_reg_query("").is_empty());
        // "ProxyEnableX" is another value, not ProxyEnable
        assert!(parse_reg_query("    ProxyEnableX    REG_DWORD    0x1\r\n    ProxyServer    REG_SZ    h:1").is_empty());
    }

    #[test]
    fn speed_rules() {
        let speed = |bytes: usize, ms: u64, closed: bool| {
            Speed::of(&Measure { status: Some(200), bytes, elapsed: Duration::from_millis(ms), closed, error: None })
        };
        assert_eq!(speed(262_144, 1000, false).rate, 262_144);
        assert!(speed(262_144, 4000, false).fast_enough());
        assert!(!speed(262_144, 4100, false).fast_enough());
        // a small page that arrived complete and quickly
        assert!(speed(30_000, 2000, true).fast_enough());
        assert!(!speed(30_000, 3000, true).fast_enough());
        assert!(!speed(30_000, 2000, false).fast_enough());
        assert_eq!(speed(10, 0, true).ms, 1);
    }
}
