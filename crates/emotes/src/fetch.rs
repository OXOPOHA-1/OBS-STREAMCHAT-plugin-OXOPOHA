//! HTTP helpers shared by the emote sets and the 7TV client.

use std::fmt;
use std::time::Duration;

use serde_json::Value;
use streamchat_core::net::{Http, NetError, Request, Response};

/// Slack added to the caller's deadline: the transport enforces the request timeout itself and
/// its error (slow versus dead) is more informative than ours; this only guards a transport
/// that never answers.
const GUARD: Duration = Duration::from_secs(2);

/// Sends a request, giving up when the transport does not honour `req.timeout`.
pub(crate) async fn send(http: &dyn Http, req: Request) -> Result<Response, NetError> {
    let limit = req.timeout + GUARD;
    match tokio::time::timeout(limit, http.send(req)).await {
        Ok(result) => result,
        Err(_) => Err(NetError::Timeout { received: false }),
    }
}

/// Why a JSON document could not be fetched.
#[derive(Debug)]
pub(crate) enum FetchError {
    /// The server says there is nothing there. For emote lists this means "no emotes", not a failure.
    NotFound,
    Status(u16),
    Net(NetError),
    /// The body is not JSON.
    Body,
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FetchError::NotFound => f.write_str("HTTP 404"),
            FetchError::Status(s) => write!(f, "HTTP {s}"),
            FetchError::Net(e) => e.fmt(f),
            FetchError::Body => f.write_str("answer is not JSON"),
        }
    }
}

/// GET a JSON document.
pub(crate) async fn get_json(http: &dyn Http, url: &str, timeout: Duration) -> Result<Value, FetchError> {
    let resp = send(http, Request::get(url).timeout(timeout)).await.map_err(FetchError::Net)?;
    match resp.status {
        404 => Err(FetchError::NotFound),
        _ if !resp.ok() => Err(FetchError::Status(resp.status)),
        _ => serde_json::from_slice(&resp.body).map_err(|_| FetchError::Body),
    }
}
