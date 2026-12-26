//! Turning failed Twitch calls into sentences a streamer can act on.
//!
//! Helix answers errors as `{"error": "...", "status": 400, "message": "..."}`. The status says
//! what kind of problem it is; for a few statuses the English `message` is the only way to tell
//! two cases apart (a ban on someone already banned versus any other refused ban), so it is
//! matched loosely, in lower case, and anything unrecognized falls back to a generic sentence
//! that quotes Twitch.

use streamchat_core::net::{NetError, Response};
use streamchat_core::t;

use super::oauth::error_message;

/// Why a call to Twitch did not succeed.
#[derive(Clone, Debug)]
pub(crate) enum CallError {
    Net(NetError),
    /// Nobody is signed in.
    SignedOut,
    /// The sign-in ran out and must be repeated.
    Expired,
    /// Twitch answered with an error status.
    Api {
        status: u16,
        message: String,
        /// When a rate limit resets, in Unix seconds (`Ratelimit-Reset`).
        retry_at: Option<u64>,
    },
}

impl CallError {
    pub fn from_response(resp: &Response) -> CallError {
        CallError::Api {
            status: resp.status,
            message: error_message(resp),
            retry_at: resp.header("ratelimit-reset").and_then(|v| v.trim().parse().ok()),
        }
    }
}

impl From<NetError> for CallError {
    fn from(e: NetError) -> CallError {
        CallError::Net(e)
    }
}

/// What was being attempted, which decides how a status reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Attempt {
    Send,
    Delete,
    Ban,
    Unban,
    /// Something written with a `/` in front.
    Command,
    /// Looking up a channel or a user.
    Lookup,
}

/// The people and places a message may name.
pub(crate) struct Subject<'a> {
    pub channel: &'a str,
    pub user: &'a str,
}

/// The sentence for `err`. `now_s` is the current Unix time, for rate-limit waits.
pub(crate) fn describe(err: &CallError, attempt: Attempt, subject: &Subject<'_>, now_s: u64) -> String {
    match err {
        CallError::Net(e) => {
            log::info!(target: "accounts", "Twitch request failed: {e}");
            t!("Accounts.Error.Network")
        }
        CallError::SignedOut => t!("Accounts.Error.NotSignedIn"),
        CallError::Expired => t!("Accounts.Error.Expired"),
        CallError::Api { status: 429, retry_at, .. } => match retry_at.and_then(|at| at.checked_sub(now_s)) {
            Some(wait) => t!("Accounts.Error.RateLimited", seconds = wait.max(1)),
            None => t!("Accounts.Error.RateLimitedSoon"),
        },
        CallError::Api { status: 401, message, .. } if lacks_scope(message) => t!("Accounts.Error.SignInAgain"),
        CallError::Api { status: 401, .. } => t!("Accounts.Error.Unauthorized"),
        CallError::Api { status, .. } if *status >= 500 => t!("Accounts.Error.TwitchDown"),
        CallError::Api { status, message, .. } => refused(*status, message, attempt, subject),
    }
}

/// Whether a refusal says that the sign-in is from a time when the app asked for less.
pub(crate) fn lacks_scope(message: &str) -> bool {
    message.to_ascii_lowercase().contains("scope")
}

fn refused(status: u16, message: &str, attempt: Attempt, subject: &Subject<'_>) -> String {
    let lower = message.to_ascii_lowercase();
    let (channel, user) = (subject.channel, subject.user);
    match (attempt, status) {
        (Attempt::Send, 403) => t!("Accounts.Error.CannotSend", channel = channel),
        (Attempt::Send, 422) => t!("Accounts.Error.TooLong", max = super::MAX_MESSAGE_CHARS),
        (Attempt::Delete | Attempt::Ban | Attempt::Unban | Attempt::Command, 403) => {
            t!("Accounts.Error.NoModRight", channel = channel)
        }
        (Attempt::Delete, 404) => t!("Accounts.Error.MessageTooOld"),
        (Attempt::Delete, 400) if lower.contains("broadcaster") || lower.contains("moderator") => {
            t!("Accounts.Error.ProtectedMessage")
        }
        (Attempt::Ban, 400) if lower.contains("already banned") => t!("Accounts.Error.AlreadyBanned", user = user),
        (Attempt::Ban, 400) if lower.contains("may not be banned") || lower.contains("cannot be banned") => {
            t!("Accounts.Error.CannotBan", user = user)
        }
        (Attempt::Unban, 400) if lower.contains("not banned") => t!("Accounts.Error.NotBanned", user = user),
        (Attempt::Ban | Attempt::Unban, 409) => t!("Accounts.Error.BanConflict"),
        _ if message.is_empty() => t!("Accounts.Error.Refused", detail = format!("HTTP {status}")),
        _ => t!("Accounts.Error.Refused", detail = message),
    }
}

/// The sentence for a message Twitch accepted but did not deliver (`drop_reason`).
pub(crate) fn dropped(code: &str, message: &str) -> String {
    let key = match code {
        "msg_duplicate" => "Accounts.Drop.Duplicate",
        "msg_slowmode" => "Accounts.Drop.SlowMode",
        "msg_followersonly" | "msg_followersonly_zero" | "msg_followersonly_followed" => "Accounts.Drop.FollowersOnly",
        "msg_subsonly" => "Accounts.Drop.SubsOnly",
        "msg_emoteonly" => "Accounts.Drop.EmoteOnly",
        "msg_r9k" => "Accounts.Drop.UniqueChat",
        "msg_banned" => "Accounts.Drop.Banned",
        "msg_timedout" => "Accounts.Drop.TimedOut",
        "msg_ratelimit" => "Accounts.Drop.TooFast",
        "msg_verified_email" | "msg_requires_verified_phone_number" => "Accounts.Drop.Verification",
        _ => {
            let reason = if message.is_empty() { code } else { message };
            return t!("Accounts.Error.Dropped", reason = reason);
        }
    };
    t!(key)
}
