//! Opening connections: TCP, proxy tunnels, the hello splitter and TLS, in that order.

use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::Duration;

use base64::Engine;
use futures_util::StreamExt;
use futures_util::stream::FuturesUnordered;
use socket2::{SockRef, TcpKeepalive};
use streamchat_core::net::NetError;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;

use crate::route::{HostPort, Path, ProxyAuth, ProxyKind};
use crate::split::SplitHello;
use crate::stream::{BoxIo, Counted, Io, Prefixed};
use crate::tls::TlsConnect;

/// The longest proxy answer header accepted.
const MAX_PROXY_HEADER: usize = 16 * 1024;
/// How long one address of a host is tried alone before the next one joins in (RFC 8305).
const NEXT_ADDRESS_AFTER: Duration = Duration::from_millis(250);
/// An idle connection is probed after this long, then this often until the probes are given up.
/// Without it a connection that died silently (sleep, a router restart) looks open forever to a
/// socket that only listens.
const KEEPALIVE_AFTER: Duration = Duration::from_secs(45);
const KEEPALIVE_EVERY: Duration = Duration::from_secs(10);

pub(crate) struct Dialer {
    /// Fixed addresses for host names, checked before DNS.
    pub(crate) resolve: Vec<(String, SocketAddr)>,
    pub(crate) connect_timeout: Duration,
    pub(crate) proxy_timeout: Duration,
    pub(crate) tls: Arc<dyn TlsConnect>,
}

/// A connection ready for HTTP or WebSocket traffic, with a counter of the bytes read from it.
pub(crate) struct Opened {
    pub(crate) io: BoxIo,
    pub(crate) read: Arc<AtomicU64>,
}

impl Dialer {
    /// TCP to `host:port`, `TCP_NODELAY` on (the hello splitter depends on it). The addresses of
    /// the host race each other, so one that never answers (a broken IPv6 route, say) costs a
    /// quarter of a second and not the whole time allowed.
    async fn tcp(&self, host: &str, port: u16) -> Result<TcpStream, NetError> {
        let fixed: Vec<SocketAddr> =
            self.resolve.iter().filter(|(name, _)| name.eq_ignore_ascii_case(host)).map(|(_, addr)| *addr).collect();
        let connecting = async {
            let addrs = if fixed.is_empty() {
                alternate_families(tokio::net::lookup_host((host, port)).await?)
            } else {
                alternate_families(fixed.into_iter())
            };
            first_to_connect(addrs, TcpStream::connect).await
        };
        let tcp = match timeout(self.connect_timeout, connecting).await {
            Ok(Ok(tcp)) => tcp,
            Ok(Err(e)) => return Err(NetError::Connect(format!("{host}:{port}: {e}"))),
            Err(_) => {
                let secs = self.connect_timeout.as_secs();
                return Err(NetError::Connect(format!("{host}:{port}: no connection within {secs} s")));
            }
        };
        tcp.set_nodelay(true).map_err(|e| NetError::Connect(e.to_string()))?;
        let keepalive = TcpKeepalive::new().with_time(KEEPALIVE_AFTER).with_interval(KEEPALIVE_EVERY);
        if let Err(e) = SockRef::from(&tcp).set_tcp_keepalive(&keepalive) {
            log::debug!(target: "net", "{host}: keep-alive not set: {e}");
        }
        Ok(tcp)
    }

    /// A byte stream to `host:port` along `path`, before TLS.
    pub(crate) async fn raw(&self, path: &Path, host: &str, port: u16) -> Result<BoxIo, NetError> {
        match path {
            Path::Direct => Ok(Box::new(self.tcp(host, port).await?)),
            Path::Split(strategy) => Ok(Box::new(SplitHello::new(self.tcp(host, port).await?, *strategy))),
            Path::Proxy { kind, addr, auth } => {
                let target = HostPort::new(host, port);
                let tunnel = async {
                    let tcp = self.tcp(&addr.host, addr.port).await?;
                    match kind {
                        ProxyKind::HttpConnect => http_connect(tcp, &target, auth.as_ref()).await,
                        ProxyKind::Socks5 => Ok(Box::new(socks5(tcp, &target, auth.as_ref()).await?) as BoxIo),
                    }
                };
                match timeout(self.proxy_timeout, tunnel).await {
                    Ok(result) => result,
                    Err(_) => Err(NetError::Connect(format!(
                        "the proxy did not open a tunnel within {} s",
                        self.proxy_timeout.as_secs()
                    ))),
                }
            }
        }
    }

    /// A stream to `host:port` along `path`, with TLS when `tls` is set.
    pub(crate) async fn open(&self, path: &Path, host: &str, port: u16, tls: bool) -> Result<Opened, NetError> {
        let mut io = self.raw(path, host, port).await?;
        if tls {
            io = self.tls.connect(host, io).await?;
        }
        let (io, read) = Counted::new(io);
        Ok(Opened { io: Box::new(io), read })
    }
}

/// The addresses in the order they are tried: the system's first choice, then the other family,
/// and so on in turns. The order within a family stays.
fn alternate_families(found: impl Iterator<Item = SocketAddr>) -> Vec<SocketAddr> {
    let found: Vec<SocketAddr> = found.collect();
    let Some(v6_first) = found.first().map(SocketAddr::is_ipv6) else { return found };
    let (first, second): (Vec<_>, Vec<_>) = found.iter().partition(|a| a.is_ipv6() == v6_first);
    let mut out = Vec::with_capacity(found.len());
    for i in 0..first.len().max(second.len()) {
        out.extend(first.get(i));
        out.extend(second.get(i));
    }
    out
}

/// Tries the addresses with a head start for the earlier ones: the next joins in when nothing has
/// connected for [`NEXT_ADDRESS_AFTER`], or at once when an attempt fails. The first connection
/// wins and the other attempts are dropped; with none, the last error is returned.
async fn first_to_connect<T, F>(addrs: Vec<SocketAddr>, connect: impl Fn(SocketAddr) -> F) -> io::Result<T>
where
    F: Future<Output = io::Result<T>>,
{
    let mut waiting = addrs.into_iter();
    let mut trying = FuturesUnordered::new();
    let mut error = None;
    loop {
        if let Some(addr) = waiting.next() {
            trying.push(connect(addr));
        } else if trying.is_empty() {
            return Err(error.unwrap_or_else(|| io::Error::other("no addresses found")));
        }
        let more = waiting.len() > 0;
        tokio::select! {
            Some(result) = trying.next() => match result {
                Ok(connected) => return Ok(connected),
                Err(e) => error = Some(e),
            },
            () = tokio::time::sleep(NEXT_ADDRESS_AFTER), if more => {}
        }
    }
}

fn tunnel_error(what: impl std::fmt::Display) -> NetError {
    NetError::Connect(format!("proxy: {what}"))
}

/// Asks an HTTP proxy for a tunnel (`CONNECT`). Anything the proxy sent after its answer is kept.
pub(crate) async fn http_connect<S: Io>(
    mut s: S,
    target: &HostPort,
    auth: Option<&ProxyAuth>,
) -> Result<BoxIo, NetError> {
    let mut head = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n");
    if let Some(a) = auth {
        let token = base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", a.user, a.pass));
        head.push_str(&format!("Proxy-Authorization: Basic {token}\r\n"));
    }
    head.push_str("\r\n");
    s.write_all(head.as_bytes()).await.map_err(tunnel_error)?;
    s.flush().await.map_err(tunnel_error)?;
    let mut buf = Vec::new();
    let end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        if buf.len() > MAX_PROXY_HEADER {
            return Err(tunnel_error("answer header too long"));
        }
        let mut chunk = [0u8; 1024];
        let n = s.read(&mut chunk).await.map_err(tunnel_error)?;
        if n == 0 {
            return Err(tunnel_error("closed the connection"));
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    if !(buf.starts_with(b"HTTP/1.1 200") || buf.starts_with(b"HTTP/1.0 200")) {
        let text = String::from_utf8_lossy(&buf[..end]);
        let line: String = text.lines().next().unwrap_or_default().chars().take(100).collect();
        return Err(tunnel_error(format!("answered {line}")));
    }
    let rest = buf.split_off(end);
    Ok(if rest.is_empty() { Box::new(s) } else { Box::new(Prefixed::new(rest, s)) })
}

/// Opens a SOCKS5 tunnel, with user name and password when given. The target is always sent as
/// a name (address type 3), so the proxy does the DNS lookup and can route by domain.
pub(crate) async fn socks5<S: AsyncRead + AsyncWrite + Unpin>(
    mut s: S,
    target: &HostPort,
    auth: Option<&ProxyAuth>,
) -> Result<S, NetError> {
    let greeting: &[u8] = if auth.is_some() { &[5, 2, 0, 2] } else { &[5, 1, 0] };
    s.write_all(greeting).await.map_err(tunnel_error)?;
    let mut answer = [0u8; 2];
    s.read_exact(&mut answer).await.map_err(tunnel_error)?;
    if answer[0] != 5 {
        return Err(tunnel_error("not a SOCKS5 proxy"));
    }
    match (answer[1], auth) {
        (0, _) => {}
        (2, Some(a)) => {
            let (user, pass) = (a.user.as_bytes(), a.pass.as_bytes());
            let (Ok(ulen), Ok(plen)) = (u8::try_from(user.len()), u8::try_from(pass.len())) else {
                return Err(tunnel_error("SOCKS5 user name or password longer than 255 bytes"));
            };
            let mut msg = vec![1, ulen];
            msg.extend_from_slice(user);
            msg.push(plen);
            msg.extend_from_slice(pass);
            s.write_all(&msg).await.map_err(tunnel_error)?;
            s.read_exact(&mut answer).await.map_err(tunnel_error)?;
            if answer[1] != 0 {
                return Err(tunnel_error("SOCKS5 rejected the user name or password"));
            }
        }
        _ => return Err(tunnel_error("SOCKS5 requires a user name and password")),
    }
    let host = target.host.as_bytes();
    let Ok(hlen) = u8::try_from(host.len()) else { return Err(tunnel_error("host name too long for SOCKS5")) };
    let mut msg = vec![5, 1, 0, 3, hlen];
    msg.extend_from_slice(host);
    msg.extend_from_slice(&target.port.to_be_bytes());
    s.write_all(&msg).await.map_err(tunnel_error)?;
    let mut reply = [0u8; 5];
    s.read_exact(&mut reply).await.map_err(tunnel_error)?;
    if reply[1] != 0 {
        return Err(tunnel_error(format!("SOCKS5 refused the connection (code {})", reply[1])));
    }
    // reply: ver, rep, rsv, atyp, then the bound address and port; 5 bytes are already read
    let total = match reply[3] {
        1 => 10,
        4 => 22,
        _ => 7 + usize::from(reply[4]),
    };
    let mut rest = vec![0u8; total - reply.len()];
    s.read_exact(&mut rest).await.map_err(tunnel_error)?;
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addrs(list: &[&str]) -> Vec<SocketAddr> {
        list.iter().map(|a| a.parse().unwrap()).collect()
    }

    #[test]
    fn address_families_take_turns() {
        let order = |list: &[&str]| alternate_families(addrs(list).into_iter());
        assert_eq!(
            order(&["[2001:db8::1]:1", "[2001:db8::2]:1", "[2001:db8::3]:1", "192.0.2.1:1", "192.0.2.2:1"]),
            addrs(&["[2001:db8::1]:1", "192.0.2.1:1", "[2001:db8::2]:1", "192.0.2.2:1", "[2001:db8::3]:1"])
        );
        assert_eq!(order(&["192.0.2.1:1", "192.0.2.2:1"]), addrs(&["192.0.2.1:1", "192.0.2.2:1"]));
        assert!(order(&[]).is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn an_address_that_never_answers_does_not_hold_up_the_next() {
        let list = addrs(&["[2001:db8::1]:1", "192.0.2.1:1", "192.0.2.2:1"]);
        let started = tokio::time::Instant::now();
        // The first drops packets, the second needs 100 ms: the third is never asked.
        let asked = std::cell::RefCell::new(Vec::new());
        let won = first_to_connect(list.clone(), |addr| {
            asked.borrow_mut().push(addr);
            async move {
                if addr.is_ipv6() {
                    std::future::pending::<()>().await;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
                Ok(addr)
            }
        })
        .await
        .unwrap();
        assert_eq!(won, list[1]);
        assert_eq!(started.elapsed(), Duration::from_millis(350));
        assert_eq!(*asked.borrow(), list[..2]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_address_is_followed_by_the_next_at_once() {
        let list = addrs(&["192.0.2.1:1", "192.0.2.2:1", "192.0.2.3:1"]);
        let started = tokio::time::Instant::now();
        let won = first_to_connect(list.clone(), |addr| async move {
            if addr == "192.0.2.3:1".parse().unwrap() { Ok(addr) } else { Err(io::Error::other("refused")) }
        });
        assert_eq!(won.await.unwrap(), list[2]);
        assert_eq!(started.elapsed(), Duration::ZERO);

        let none = first_to_connect(list, |addr| async move { Err::<(), _>(io::Error::other(addr.to_string())) });
        assert_eq!(none.await.unwrap_err().to_string(), "192.0.2.3:1", "the last error is the one reported");
        assert!(first_to_connect(Vec::new(), |_| async { Ok(()) }).await.is_err());
    }

    #[tokio::test]
    async fn a_real_connection_wins_over_an_address_that_does_not_answer() {
        // A closed local port takes Windows two seconds to refuse; the listener must not wait for it.
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let open = listener.local_addr().unwrap();
        let started = std::time::Instant::now();
        let tcp = first_to_connect(vec![closed, open], TcpStream::connect).await.unwrap();
        assert_eq!(tcp.peer_addr().unwrap(), open);
        assert!(started.elapsed() < Duration::from_millis(1500), "{:?}", started.elapsed());
    }

    #[tokio::test]
    async fn connections_are_probed_while_idle() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let dialer = Dialer {
            resolve: Vec::new(),
            connect_timeout: Duration::from_secs(10),
            proxy_timeout: Duration::from_secs(15),
            tls: crate::tls::system(),
        };
        let tcp = dialer.tcp("127.0.0.1", listener.local_addr().unwrap().port()).await.unwrap();
        assert!(tcp.nodelay().unwrap());
        assert!(SockRef::from(&tcp).keepalive().unwrap());
    }

    #[tokio::test]
    async fn all_fixed_addresses_of_a_host_are_tried() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let open = listener.local_addr().unwrap();
        let closed = {
            let gone = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            gone.local_addr().unwrap()
        };
        let dialer = Dialer {
            resolve: vec![("other.test".into(), closed), ("a.test".into(), closed), ("A.test".into(), open)],
            connect_timeout: Duration::from_secs(10),
            proxy_timeout: Duration::from_secs(15),
            tls: crate::tls::system(),
        };
        assert_eq!(dialer.tcp("a.test", 443).await.unwrap().peer_addr().unwrap(), open);
        assert!(dialer.tcp("other.test", 443).await.is_err());
    }

    #[tokio::test]
    async fn http_connect_keeps_bytes_after_the_answer() {
        let (client, mut proxy) = tokio::io::duplex(4096);
        let target = HostPort::new("::1", 443);
        let auth = ProxyAuth { user: "u".into(), pass: "p:w".into() };
        let server = tokio::spawn(async move {
            let mut buf = vec![0u8; 512];
            let n = proxy.read(&mut buf).await.unwrap();
            proxy.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\nearly").await.unwrap();
            String::from_utf8(buf[..n].to_vec()).unwrap()
        });
        let mut tunnel = http_connect(client, &target, Some(&auth)).await.unwrap();
        let request = server.await.unwrap();
        assert_eq!(
            request,
            "CONNECT [::1]:443 HTTP/1.1\r\nHost: [::1]:443\r\nProxy-Authorization: Basic dTpwOnc=\r\n\r\n"
        );
        let mut early = [0u8; 5];
        tunnel.read_exact(&mut early).await.unwrap();
        assert_eq!(&early, b"early");
    }

    #[tokio::test]
    async fn http_connect_reports_refusal() {
        let (client, mut proxy) = tokio::io::duplex(4096);
        tokio::spawn(async move {
            let mut buf = vec![0u8; 512];
            let _ = proxy.read(&mut buf).await;
            let _ = proxy.write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n").await;
        });
        let err = http_connect(client, &HostPort::new("a", 1), None).await.err().unwrap();
        assert_eq!(err, NetError::Connect("proxy: answered HTTP/1.1 407 Proxy Authentication Required".into()));
    }

    #[tokio::test]
    async fn socks5_with_password_and_domain_address() {
        let (client, mut proxy) = tokio::io::duplex(4096);
        let server = tokio::spawn(async move {
            let mut seen = Vec::new();
            let mut b = [0u8; 4];
            proxy.read_exact(&mut b).await.unwrap();
            seen.extend_from_slice(&b);
            proxy.write_all(&[5, 2]).await.unwrap();
            let mut auth = [0u8; 1 + 1 + 4 + 1 + 6];
            proxy.read_exact(&mut auth).await.unwrap();
            seen.extend_from_slice(&auth);
            proxy.write_all(&[1, 0]).await.unwrap();
            let mut req = [0u8; 5 + 15 + 2];
            proxy.read_exact(&mut req).await.unwrap();
            seen.extend_from_slice(&req);
            // bound address: a 3-byte name and a port, then the first tunnelled byte
            proxy.write_all(&[5, 0, 0, 3, 3, b'a', b'b', b'c', 0, 80, b'!']).await.unwrap();
            seen
        });
        let auth = ProxyAuth { user: "user".into(), pass: "secret".into() };
        let mut s = socks5(client, &HostPort::new("www.youtube.com", 443), Some(&auth)).await.unwrap();
        let seen = server.await.unwrap();
        let mut expected = vec![5, 2, 0, 2, 1, 4];
        expected.extend_from_slice(b"user");
        expected.push(6);
        expected.extend_from_slice(b"secret");
        expected.extend_from_slice(&[5, 1, 0, 3, 15]);
        expected.extend_from_slice(b"www.youtube.com");
        expected.extend_from_slice(&[1, 187]);
        assert_eq!(seen, expected);
        let mut after = [0u8; 1];
        s.read_exact(&mut after).await.unwrap();
        assert_eq!(&after, b"!", "the reply is consumed exactly");
    }

    #[tokio::test]
    async fn socks5_errors() {
        async fn run(answers: &'static [u8], auth: Option<ProxyAuth>) -> NetError {
            let (client, mut proxy) = tokio::io::duplex(4096);
            tokio::spawn(async move {
                let mut b = [0u8; 64];
                let _ = proxy.read(&mut b).await;
                let _ = proxy.write_all(answers).await;
                let _ = proxy.read(&mut b).await;
            });
            socks5(client, &HostPort::new("h", 1), auth.as_ref()).await.err().unwrap()
        }
        assert_eq!(run(&[4, 0], None).await, tunnel_error("not a SOCKS5 proxy"));
        assert_eq!(run(&[5, 2], None).await, tunnel_error("SOCKS5 requires a user name and password"));
        assert_eq!(run(&[5, 0, 5, 5, 0, 1, 0], None).await, tunnel_error("SOCKS5 refused the connection (code 5)"));
    }
}
