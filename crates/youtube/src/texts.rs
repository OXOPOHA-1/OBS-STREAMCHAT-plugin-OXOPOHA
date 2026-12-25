//! Status texts shared by the channel and video watchers.

use streamchat_core::net::NetError;
use streamchat_core::t;

use crate::context::RouteKind;

/// Why a request to YouTube produced nothing useful.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Problem {
    /// YouTube answered with an error status.
    Status(u16),
    /// No answer, or a broken one.
    Net(NetError),
    /// The request has been running for a suspiciously long time (this is what throttling looks like).
    Hang,
    /// YouTube answered, but not with what a working page or API reply contains.
    Bad(String),
}

impl Problem {
    pub fn is_timeout(&self) -> bool {
        matches!(self, Problem::Net(NetError::Timeout { .. }))
    }
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Problem::Status(s) => write!(f, "YouTube HTTP {s}"),
            Problem::Net(e) if matches!(e, NetError::Timeout { .. }) => {
                write!(f, "no answer in time (throttling or no connection): {e}")
            }
            Problem::Net(e) => write!(f, "{e}"),
            Problem::Hang => f.write_str("YouTube is slow to answer"),
            Problem::Bad(e) => f.write_str(e),
        }
    }
}

/// A status line: text and an optional explanation.
pub(crate) struct Line {
    pub text: String,
    pub detail: Option<String>,
}

/// "YouTube is not responding" in words that fit the route in use. With `retrying` the text says
/// that a reconnect is under way.
pub(crate) fn net_problem(problem: &Problem, route: RouteKind, retrying: bool) -> Line {
    let youtube = if retrying { t!("YouTube.Net.NoAnswerRetrying") } else { t!("YouTube.Net.NoAnswer") };
    if let Problem::Status(status) = problem {
        return Line { text: youtube, detail: Some(t!("YouTube.Net.HttpError", status = status)) };
    }
    let (text, detail) = match route {
        RouteKind::Bypass => (youtube, t!("YouTube.Net.BypassHint")),
        RouteKind::Proxy => (
            if retrying { t!("YouTube.Net.ProxyNoAnswerRetrying") } else { t!("YouTube.Net.ProxyNoAnswer") },
            t!("YouTube.Net.ProxyHint"),
        ),
        RouteKind::Direct => (youtube, t!("YouTube.Net.DirectHint")),
    };
    Line { text, detail: Some(detail) }
}

/// YouTube tells nothing about the broadcast without signing in; `youtube_text` is its reason.
pub(crate) fn refused(youtube_text: &str) -> Line {
    Line { text: t!("YouTube.Status.Refused"), detail: Some(t!("YouTube.Status.RefusedHint", text = youtube_text)) }
}

/// The stream is live but its chat is off (the streamer turned it off, or YouTube does not give it).
pub(crate) fn chat_off(youtube_text: &str) -> Line {
    Line { text: t!("YouTube.Status.ChatOff"), detail: Some(t!("YouTube.Status.ChatOffHint", text = youtube_text)) }
}
