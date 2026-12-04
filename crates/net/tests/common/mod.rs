//! Local stand-ins for the internet: a scriptable HTTP/1.1 server and fake HTTP CONNECT and
//! SOCKS5 proxies. Everything listens on `127.0.0.1:0`.

#![allow(dead_code)]

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use parking_lot::Mutex;
use streamchat_net::{NetClient, NetOptions};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, copy_bidirectional};
use tokio::net::{TcpListener, TcpStream};

/// The made-up host name tests use: it is not loopback by name, so it follows the route.
pub const HOST: &str = "app.test";

/// A request the server saw.
#[derive(Clone, Debug)]
pub struct Seen {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// Which connection (1, 2, ...) carried it.
    pub conn: usize,
}

impl Seen {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

pub enum Reply {
    /// A complete response; the connection stays open for the next request.
    Bytes(Vec<u8>),
    /// A complete response, then the connection is closed.
    Close(Vec<u8>),
    /// No answer at all.
    Hang,
    /// The head at once, then one body byte per interval, forever.
    Trickle(Vec<u8>, Duration),
}

pub fn response(status: u16, headers: &[(&str, &str)], body: &[u8]) -> Vec<u8> {
    let mut out = format!("HTTP/1.1 {status} Test\r\nContent-Length: {}\r\n", body.len());
    for (k, v) in headers {
        out.push_str(&format!("{k}: {v}\r\n"));
    }
    out.push_str("\r\n");
    let mut out = out.into_bytes();
    out.extend_from_slice(body);
    out
}

type Handler = Arc<dyn Fn(&Seen) -> Reply + Send + Sync>;

pub struct Server {
    pub addr: SocketAddr,
    pub seen: Arc<Mutex<Vec<Seen>>>,
    pub connections: Arc<AtomicUsize>,
}

impl Server {
    pub async fn start(handler: impl Fn(&Seen) -> Reply + Send + Sync + 'static) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let connections = Arc::new(AtomicUsize::new(0));
        let handler: Handler = Arc::new(handler);
        let (s, c) = (seen.clone(), connections.clone());
        tokio::spawn(async move {
            while let Ok((sock, _)) = listener.accept().await {
                let id = c.fetch_add(1, Ordering::SeqCst) + 1;
                tokio::spawn(serve(sock, id, handler.clone(), s.clone()));
            }
        });
        Server { addr, seen, connections }
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://{HOST}:{}{path}", self.addr.port())
    }

    pub fn requests(&self) -> Vec<Seen> {
        self.seen.lock().clone()
    }

    pub fn connections(&self) -> usize {
        self.connections.load(Ordering::SeqCst)
    }
}

/// A client that reaches [`HOST`] at the server's address.
pub fn client_for(server: &Server) -> NetClient {
    NetClient::new(NetOptions { resolve: vec![(HOST.into(), server.addr)], ..NetOptions::default() })
}

async fn serve(mut sock: TcpStream, conn: usize, handler: Handler, seen: Arc<Mutex<Vec<Seen>>>) {
    let mut buf = Vec::new();
    loop {
        let Some(request) = read_request(&mut sock, &mut buf, conn).await else { return };
        seen.lock().push(request.clone());
        match handler(&request) {
            Reply::Bytes(b) => {
                if sock.write_all(&b).await.is_err() {
                    return;
                }
            }
            Reply::Close(b) => {
                let _ = sock.write_all(&b).await;
                return;
            }
            Reply::Hang => {
                let mut sink = [0u8; 64];
                while matches!(sock.read(&mut sink).await, Ok(n) if n > 0) {}
                return;
            }
            Reply::Trickle(head, gap) => {
                if sock.write_all(&head).await.is_err() {
                    return;
                }
                loop {
                    tokio::time::sleep(gap).await;
                    if sock.write_all(b"x").await.is_err() {
                        return;
                    }
                }
            }
        }
    }
}

async fn read_request(sock: &mut TcpStream, buf: &mut Vec<u8>, conn: usize) -> Option<Seen> {
    let end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        let mut chunk = [0u8; 4096];
        let n = sock.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let (method, path) = (first.next()?.to_string(), first.next()?.to_string());
    let headers: Vec<(String, String)> =
        lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).collect();
    let len = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.parse::<usize>().ok())
        .unwrap_or(0);
    while buf.len() < end + len {
        let mut chunk = [0u8; 4096];
        let n = sock.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let body = buf[end..end + len].to_vec();
    buf.drain(..end + len);
    Some(Seen { method, path, headers, body, conn })
}

/// What a fake proxy was asked for.
#[derive(Clone, Debug, Default)]
pub struct ProxyLog {
    /// `host:port` targets as the client sent them.
    pub targets: Vec<String>,
    /// Credentials the client presented (`user:pass`).
    pub credentials: Vec<String>,
}

pub struct FakeProxy {
    pub addr: SocketAddr,
    pub log: Arc<Mutex<ProxyLog>>,
}

/// Where a fake proxy connects for a requested `host`: [`HOST`] goes to `to`.
fn upstream(host: &str, port: u16, to: SocketAddr) -> SocketAddr {
    if host == HOST { to } else { SocketAddr::from(([127, 0, 0, 1], port)) }
}

impl FakeProxy {
    /// An HTTP CONNECT proxy. With `auth` set, requests without matching Basic credentials get 407.
    pub async fn http(to: SocketAddr, auth: Option<&'static str>) -> FakeProxy {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let log = Arc::new(Mutex::new(ProxyLog::default()));
        let l = log.clone();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let log = l.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let Some(req) = read_request(&mut sock, &mut buf, 0).await else { return };
                    log.lock().targets.push(req.path.clone());
                    let given =
                        req.header("proxy-authorization").and_then(|v| v.strip_prefix("Basic ")).map(decode_b64);
                    if let Some(c) = &given {
                        log.lock().credentials.push(c.clone());
                    }
                    if auth.is_some() && given.as_deref() != auth {
                        let _ = sock.write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n").await;
                        return;
                    }
                    let Some((host, port)) = req.path.rsplit_once(':') else { return };
                    let port: u16 = port.parse().unwrap_or(0);
                    let Ok(mut up) = TcpStream::connect(upstream(host, port, to)).await else {
                        let _ = sock.write_all(b"HTTP/1.1 502 Bad Gateway\r\n\r\n").await;
                        return;
                    };
                    let _ = sock.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n").await;
                    let _ = copy_bidirectional(&mut sock, &mut up).await;
                });
            }
        });
        FakeProxy { addr, log }
    }

    /// A SOCKS5 proxy. With `auth` (`user:pass`) set, only that user/password login is offered.
    pub async fn socks5(to: SocketAddr, auth: Option<&'static str>) -> FakeProxy {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let log = Arc::new(Mutex::new(ProxyLog::default()));
        let l = log.clone();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let log = l.clone();
                tokio::spawn(async move {
                    if let Some(mut up) = socks_handshake(&mut sock, auth, &log, to).await {
                        let _ = copy_bidirectional(&mut sock, &mut up).await;
                    }
                });
            }
        });
        FakeProxy { addr, log }
    }
}

async fn socks_handshake<S: AsyncRead + AsyncWrite + Unpin>(
    sock: &mut S,
    auth: Option<&str>,
    log: &Mutex<ProxyLog>,
    to: SocketAddr,
) -> Option<TcpStream> {
    let mut head = [0u8; 2];
    sock.read_exact(&mut head).await.ok()?;
    let mut methods = vec![0u8; usize::from(head[1])];
    sock.read_exact(&mut methods).await.ok()?;
    if let Some(expected) = auth {
        if !methods.contains(&2) {
            sock.write_all(&[5, 0xff]).await.ok()?;
            return None;
        }
        sock.write_all(&[5, 2]).await.ok()?;
        let mut v = [0u8; 2];
        sock.read_exact(&mut v).await.ok()?;
        let mut user = vec![0u8; usize::from(v[1])];
        sock.read_exact(&mut user).await.ok()?;
        let mut plen = [0u8; 1];
        sock.read_exact(&mut plen).await.ok()?;
        let mut pass = vec![0u8; usize::from(plen[0])];
        sock.read_exact(&mut pass).await.ok()?;
        let given = format!("{}:{}", String::from_utf8_lossy(&user), String::from_utf8_lossy(&pass));
        log.lock().credentials.push(given.clone());
        let ok = given == expected;
        sock.write_all(&[1, if ok { 0 } else { 1 }]).await.ok()?;
        if !ok {
            return None;
        }
    } else {
        sock.write_all(&[5, 0]).await.ok()?;
    }
    let mut req = [0u8; 4];
    sock.read_exact(&mut req).await.ok()?;
    if req[3] != 3 {
        log.lock().targets.push(format!("address type {}", req[3]));
        return None;
    }
    let mut len = [0u8; 1];
    sock.read_exact(&mut len).await.ok()?;
    let mut host = vec![0u8; usize::from(len[0])];
    sock.read_exact(&mut host).await.ok()?;
    let mut port = [0u8; 2];
    sock.read_exact(&mut port).await.ok()?;
    let host = String::from_utf8_lossy(&host).into_owned();
    let port = u16::from_be_bytes(port);
    log.lock().targets.push(format!("{host}:{port}"));
    let up = TcpStream::connect(upstream(&host, port, to)).await.ok()?;
    sock.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0]).await.ok()?;
    Some(up)
}

fn decode_b64(text: &str) -> String {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD.decode(text).unwrap_or_default();
    String::from_utf8_lossy(&bytes).into_owned()
}
