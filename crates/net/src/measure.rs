//! Raw measurements of a route, for the route supervisor.
//!
//! A measurement is a hand-written HTTP/1.1 GET with `Connection: close` over a chosen route,
//! whichever route is active. Nothing is decoded and nothing is pooled: what counts is the status
//! line and how many bytes (headers included) arrive in how much time, connection setup included,
//! so that results stay comparable between routes.

use std::time::Duration;

use streamchat_core::net::{NetError, USER_AGENT};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::time::{Instant, timeout};

use crate::client::{NetClient, Target, parse_url};
use crate::route::Route;

/// Limits of one measurement.
#[derive(Clone, Debug)]
pub struct MeasureLimits {
    /// Time for everything: connect, tunnel, TLS, request and reading.
    pub timeout: Duration,
    /// Stop reading after this many bytes.
    pub max_bytes: usize,
    /// Extra request headers. `Host` and `Connection: close` are always sent and `User-Agent`
    /// unless given here; no `Accept-Encoding` is added.
    pub headers: Vec<(String, String)>,
}

impl Default for MeasureLimits {
    fn default() -> MeasureLimits {
        MeasureLimits { timeout: Duration::from_secs(8), max_bytes: 256 * 1024, headers: Vec::new() }
    }
}

/// What a measurement saw. A timeout with bytes received is a slow result rather than a dead one:
/// `error` is then `Timeout { received: true }` and `bytes` says how far it got.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Measure {
    /// The status code, once the status line arrived.
    pub status: Option<u16>,
    /// Bytes received, response headers included.
    pub bytes: usize,
    /// Time from the start, connection setup included.
    pub elapsed: Duration,
    /// The server closed the connection (the whole response arrived).
    pub closed: bool,
    pub error: Option<NetError>,
}

impl NetClient {
    /// GETs `url` along `route`, whether or not it is the active route, and whatever the class
    /// of the host: the route itself is what is being measured.
    pub async fn measure(&self, route: &Route, url: &str, limits: MeasureLimits) -> Measure {
        let started = Instant::now();
        let mut m = Measure { status: None, bytes: 0, elapsed: Duration::ZERO, closed: false, error: None };
        let outcome = timeout(limits.timeout, self.measure_inner(route, url, &limits, &mut m)).await;
        m.error = match outcome {
            Ok(Ok(())) => None,
            Ok(Err(e)) => Some(e),
            Err(_) => Some(NetError::Timeout { received: m.bytes > 0 }),
        };
        m.elapsed = started.elapsed();
        m
    }

    async fn measure_inner(
        &self,
        route: &Route,
        url: &str,
        limits: &MeasureLimits,
        m: &mut Measure,
    ) -> Result<(), NetError> {
        let target = Target::parse(&parse_url(url)?, false)?;
        let mut opened = self.inner.dialer.open(&route.forced_path(), &target.host, target.port, target.tls).await?;
        let request = raw_request(&target, &limits.headers);
        let write_error = |e: std::io::Error| NetError::Connect(e.to_string());
        opened.io.write_all(request.as_bytes()).await.map_err(write_error)?;
        opened.io.flush().await.map_err(write_error)?;
        let mut head = Vec::new();
        let mut chunk = vec![0u8; 16 * 1024];
        while m.bytes < limits.max_bytes {
            let n = opened.io.read(&mut chunk).await.map_err(|e| NetError::Connect(e.to_string()))?;
            if n == 0 {
                m.closed = true;
                break;
            }
            m.bytes += n;
            if m.status.is_none() {
                head.extend_from_slice(&chunk[..n.min(256)]);
                if let Some(line_end) = head.windows(2).position(|w| w == b"\r\n") {
                    let line = &head[..line_end];
                    m.status = Some(parse_status(line).ok_or_else(|| {
                        NetError::Protocol(format!("not an HTTP answer: {}", String::from_utf8_lossy(line)))
                    })?);
                } else if head.len() >= 256 {
                    return Err(NetError::Protocol("no HTTP status line".into()));
                }
            }
        }
        if m.status.is_none() && m.bytes > 0 {
            return Err(NetError::Protocol("incomplete HTTP status line".into()));
        }
        Ok(())
    }
}

fn raw_request(target: &Target, headers: &[(String, String)]) -> String {
    let mut request = format!("GET {} HTTP/1.1\r\nHost: {}\r\n", target.path_and_query, target.authority);
    if !headers.iter().any(|(n, _)| n.eq_ignore_ascii_case("user-agent")) {
        request.push_str(&format!("User-Agent: {USER_AGENT}\r\n"));
    }
    // a line break inside a header would let it write a second request
    let safe = |s: &str| !s.contains(['\r', '\n']);
    for (name, value) in headers.iter().filter(|(n, v)| safe(n) && safe(v)) {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    request.push_str("Connection: close\r\n\r\n");
    request
}

/// `HTTP/1.x NNN ...` gives `NNN`.
fn parse_status(line: &[u8]) -> Option<u16> {
    let rest = line.strip_prefix(b"HTTP/1.")?;
    let code = rest.get(2..5)?;
    if rest.get(1) != Some(&b' ') || !code.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(code).ok()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_lines() {
        assert_eq!(parse_status(b"HTTP/1.1 204 No Content"), Some(204));
        assert_eq!(parse_status(b"HTTP/1.0 200"), Some(200));
        assert_eq!(parse_status(b"HTTP/2 200"), None);
        assert_eq!(parse_status(b"SSH-2.0"), None);
        assert_eq!(parse_status(b"HTTP/1.1 2x0"), None);
    }
}
