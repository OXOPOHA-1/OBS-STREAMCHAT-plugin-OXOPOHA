//! Twitch's identity service (`id.twitch.tv`): the device-code sign-in, refreshing, validating
//! and revoking tokens.
//!
//! The application is a *public* client: it has an id but no secret, because a secret shipped
//! inside a downloadable program is not a secret. Twitch allows the device-code grant and token
//! refresh for public clients without one. Their refresh tokens are single-use and last 30 days.

use std::time::Duration;

use serde::Deserialize;
use streamchat_core::net::{Http, NetError, Request, Response};

use crate::form;

const ID_BASE: &str = "https://id.twitch.tv/oauth2";
const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";
const TIMEOUT: Duration = Duration::from_secs(20);

/// The answer to "start a device sign-in".
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    #[serde(default = "default_interval")]
    pub interval: u64,
}

fn default_interval() -> u64 {
    5
}

/// A new access token with its refresh token.
#[derive(Clone, Deserialize)]
pub(crate) struct TokenSet {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in: u64,
}

/// One poll of a device sign-in.
pub(crate) enum Poll {
    Granted(TokenSet),
    /// The person has not answered yet.
    Pending,
    /// Polling too fast: wait longer between polls.
    SlowDown,
    /// Denied, expired or otherwise over; the text is Twitch's reason, for the log.
    Ended(String),
}

/// Who a token belongs to and how long it still lives.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Validation {
    pub login: String,
    pub user_id: String,
    /// Seconds the token still lives, when Twitch says.
    #[serde(default)]
    pub expires_in: Option<u64>,
}

#[derive(Debug)]
pub(crate) enum OAuthError {
    Net(NetError),
    /// Twitch refused the token or code (HTTP 400/401).
    Rejected(String),
    /// Anything else: a server error or an answer we cannot read. Worth retrying later.
    Unexpected(String),
}

impl From<NetError> for OAuthError {
    fn from(e: NetError) -> OAuthError {
        OAuthError::Net(e)
    }
}

/// The `message` of a Twitch error body, or the start of the raw text.
pub(crate) fn error_message(resp: &Response) -> String {
    #[derive(Deserialize)]
    struct Body {
        message: Option<String>,
    }
    match serde_json::from_slice::<Body>(&resp.body) {
        Ok(Body { message: Some(m) }) => m,
        _ => resp.text().chars().take(200).collect(),
    }
}

fn parse<T: serde::de::DeserializeOwned>(resp: &Response) -> Result<T, OAuthError> {
    if matches!(resp.status, 400 | 401) {
        return Err(OAuthError::Rejected(error_message(resp)));
    }
    if !resp.ok() {
        return Err(OAuthError::Unexpected(format!("HTTP {}: {}", resp.status, error_message(resp))));
    }
    serde_json::from_slice(&resp.body).map_err(|e| OAuthError::Unexpected(format!("bad JSON: {e}")))
}

async fn post(http: &dyn Http, path: &str, pairs: &[(&str, &str)]) -> Result<Response, NetError> {
    http.send(form::post(&format!("{ID_BASE}/{path}"), pairs).timeout(TIMEOUT)).await
}

pub(crate) async fn start_device(http: &dyn Http, client_id: &str, scopes: &str) -> Result<DeviceCode, OAuthError> {
    parse(&post(http, "device", &[("client_id", client_id), ("scopes", scopes)]).await?)
}

pub(crate) async fn poll_device(
    http: &dyn Http,
    client_id: &str,
    scopes: &str,
    device_code: &str,
) -> Result<Poll, NetError> {
    let resp = post(
        http,
        "token",
        &[("client_id", client_id), ("scopes", scopes), ("device_code", device_code), ("grant_type", DEVICE_GRANT)],
    )
    .await?;
    if resp.ok() {
        return Ok(match serde_json::from_slice(&resp.body) {
            Ok(tokens) => Poll::Granted(tokens),
            Err(e) => Poll::Ended(format!("unreadable token answer: {e}")),
        });
    }
    let message = error_message(&resp);
    Ok(match message.as_str() {
        "authorization_pending" => Poll::Pending,
        "slow_down" => Poll::SlowDown,
        _ if resp.status >= 500 => Poll::Pending,
        _ => Poll::Ended(format!("HTTP {}: {message}", resp.status)),
    })
}

pub(crate) async fn refresh(http: &dyn Http, client_id: &str, refresh_token: &str) -> Result<TokenSet, OAuthError> {
    parse(
        &post(
            http,
            "token",
            &[("client_id", client_id), ("grant_type", "refresh_token"), ("refresh_token", refresh_token)],
        )
        .await?,
    )
}

pub(crate) async fn validate(http: &dyn Http, access_token: &str) -> Result<Validation, OAuthError> {
    let req = Request::get(format!("{ID_BASE}/validate"))
        .header("Authorization", format!("OAuth {access_token}"))
        .timeout(TIMEOUT);
    parse(&http.send(req).await?)
}

pub(crate) async fn revoke(http: &dyn Http, client_id: &str, access_token: &str) -> Result<(), OAuthError> {
    let resp = post(http, "revoke", &[("client_id", client_id), ("token", access_token)]).await?;
    if resp.ok() { Ok(()) } else { Err(OAuthError::Rejected(error_message(&resp))) }
}
