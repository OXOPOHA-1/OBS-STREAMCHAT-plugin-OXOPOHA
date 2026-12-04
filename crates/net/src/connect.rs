//! Opening connections: TCP, proxy tunnels, the hello splitter and TLS, in that order.

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::Duration;

use base64::Engine;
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
    /// TCP to `host:port`, `TCP_NODELAY` on (the hello splitter depends on it).
    async fn tcp(&self, host: &str, port: u16) -> Result<TcpStream, NetError> {
        let fixed = self.resolve.iter().find(|(name, _)| name.eq_ignore_ascii_case(host)).map(|(_, addr)| *addr);
        let connecting = async {
            match fixed {
                Some(addr) => TcpStream::connect(addr).await,
                None => TcpStream::connect((host, port)).await,
            }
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
