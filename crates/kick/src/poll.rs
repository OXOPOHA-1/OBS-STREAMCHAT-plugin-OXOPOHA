//! The fallback reader: Kick's public list of the latest chat messages, read every few seconds
//! while the live Pusher connection cannot be made.
//!
//! `/api/v2/channels/<channel id>/messages` returns the latest ~25 chat messages, newest first,
//! cached by Kick's CDN for up to 10 seconds, so the chat shows up a few seconds late. The list
//! holds chat messages only (with replies and shared subscription renewals): deletions, bans, chat
//! clears, gifted subscriptions, Kicks, raids and rewards are not in it. A message that drops out
//! of the list is not a deletion: the list is a moving window, and Kick marks nothing in it as
//! deleted.
//!
//! One request at a time: every 2 s, every 5 s after a quiet minute. A 429 waits as long as Kick
//! asks; other failures back off from 2 to 30 s. The reader runs until the live connection is
//! back (the connector aborts it) or the connector stops.

use std::time::Duration;

use serde_json::Value;
use streamchat_core::model::State;
use streamchat_core::t;
use tokio::time::Instant;

use crate::api::{self, ApiError};
use crate::chat::KickChat;
use crate::js;

/// Time between reads while the chat is active…
pub(crate) const POLL_FAST: Duration = Duration::from_secs(2);
/// …and after [`QUIET`] without a new message.
pub(crate) const POLL_SLOW: Duration = Duration::from_secs(5);
pub(crate) const QUIET: Duration = Duration::from_secs(60);
/// Back-off after a failed read: doubles from the first to the last value.
const ERROR_FIRST: Duration = Duration::from_secs(2);
const ERROR_MAX: Duration = Duration::from_secs(30);
/// Back-off after a 429 that does not say how long to wait.
const LIMIT_FIRST: Duration = Duration::from_secs(10);
const LIMIT_MAX: Duration = Duration::from_secs(120);
/// Failed reads in a row before the status turns red.
const FAILS_ERR: u32 = 3;
const FAIL_LOG_EVERY: Duration = Duration::from_secs(5 * 60);
const NOT_FOUND_RETRY: Duration = Duration::from_secs(5 * 60);
/// Kick's message list holds at most this many messages.
pub(crate) const HISTORY_SIZE: usize = 25;

/// What the reader remembers about Kick's message list between reads.
#[derive(Default)]
pub(crate) struct Window {
    /// The first list was read. Without a known starting time it is the starting point: those
    /// messages were in the chat before and are not shown.
    primed: bool,
    /// The oldest `created_at` (ms) of the lists read so far, never going back. An unseen message
    /// older than this slid into the list from before the window (a deletion made room): not new.
    floor: Option<i64>,
    /// The newest `created_at` (ms) seen.
    newest: Option<i64>,
}

impl Window {
    /// A window that shows everything written since `since` (ms, Kick's clock): the chat was
    /// followed until then. The second of slack matches Kick's whole-second timestamps.
    pub fn since(since: i64) -> Window {
        Window { primed: true, floor: Some(since - 1000), newest: Some(since) }
    }
}

/// Health of the reader.
struct Reader {
    window: Window,
    /// When a new message last arrived (or reading started).
    last_new: Instant,
    /// Failed reads in a row (429 not counted).
    fails: u32,
    fail_log_at: Option<Instant>,
    /// 429 answers in a row.
    limited: u32,
}

impl Reader {
    /// The pause before the next read after a successful one.
    fn interval(&self) -> Duration {
        if self.last_new.elapsed() >= QUIET { POLL_SLOW } else { POLL_FAST }
    }
}

/// `first`, doubled for every repeat (`n` counts from 1), capped at `max`.
fn doubled(first: Duration, n: u32, max: Duration) -> Duration {
    first.saturating_mul(1u32 << n.saturating_sub(1).min(16)).min(max)
}

/// Kick's `created_at` of a message, in ms since the epoch.
pub(crate) fn created_at(m: &Value) -> Option<i64> {
    js::str_of(m.get("created_at")).and_then(js::parse_date_ms)
}

impl KickChat {
    /// Reads the chat from the message list until aborted.
    pub(crate) async fn read_loop(&self, channel_id: u64, window: Window) {
        let mut r = Reader { window, last_new: Instant::now(), fails: 0, fail_log_at: None, limited: 0 };
        log::info!(target: "kick", "{}: live chat unavailable, reading the latest messages every few seconds", self.slug());
        while !self.is_stopped() {
            let started = Instant::now();
            let result = api::recent_messages(&*self.services.http, channel_id).await;
            if self.is_stopped() {
                break;
            }
            match result {
                Ok(list) => {
                    self.read_ok(&mut r);
                    if self.absorb(&mut r.window, list) > 0 {
                        r.last_new = Instant::now();
                    }
                    self.pause_until(started + r.interval()).await;
                }
                Err(e) if e.not_found => {
                    log::warn!(target: "kick", "{}: the channel's message list is gone (404)", self.slug());
                    self.fallback_status(
                        State::Error,
                        t!("Kick.Status.NotFound"),
                        Some(t!("Kick.Status.NotFound.Detail")),
                    );
                    self.pause(NOT_FOUND_RETRY).await;
                }
                // Not cut short by `refresh`: Kick asked for this pause.
                Err(e) if e.rate_limited => tokio::time::sleep(self.rate_limited(&mut r, &e)).await,
                Err(e) => {
                    let wait = self.read_failed(&mut r, &e);
                    self.pause(wait).await;
                }
            }
        }
    }

    fn read_ok(&self, r: &mut Reader) {
        if r.fails > 0 {
            log::info!(target: "kick", "{}: message list readable again after {} failed attempts", self.slug(), r.fails);
        }
        r.fails = 0;
        r.fail_log_at = None;
        r.limited = 0;
        let detail = t!("Kick.Status.Delayed.Detail", slug = self.slug());
        self.fallback_status(State::Ok, t!("Kick.Status.Delayed"), Some(detail));
    }

    /// A 429: waits as long as Kick asks, or a back-off of its own when Kick does not say.
    fn rate_limited(&self, r: &mut Reader, e: &ApiError) -> Duration {
        r.limited += 1;
        let wait = e.retry_after.unwrap_or_else(|| doubled(LIMIT_FIRST, r.limited, LIMIT_MAX)).max(POLL_FAST);
        self.warn(&format!("Kick asks to read less often (429), next read in {} s", wait.as_secs()));
        let detail = t!("Kick.Status.Slow.Detail", secs = wait.as_secs());
        self.fallback_status(State::Wait, t!("Kick.Status.Slow"), Some(detail));
        wait
    }

    /// A failed read: logged for the first three in a row, then every 5 minutes; red from the
    /// third (the live connection has been failing for a while already). Returns the back-off.
    fn read_failed(&self, r: &mut Reader, e: &ApiError) -> Duration {
        let now = Instant::now();
        r.fails += 1;
        if r.fails <= FAILS_ERR || r.fail_log_at.is_some_and(|t| now.duration_since(t) >= FAIL_LOG_EVERY) {
            r.fail_log_at = Some(now);
            log::warn!(target: "kick", "{}: cannot read the message list either: {e} (attempt {})", self.slug(), r.fails);
        }
        let wait = doubled(ERROR_FIRST, r.fails, ERROR_MAX);
        if r.fails < FAILS_ERR {
            self.fallback_status(State::Wait, t!("Kick.Status.Retrying"), None);
        } else if e.blocked {
            let detail = t!("Kick.Status.Refused.Detail", secs = wait.as_secs());
            self.fallback_status(State::Error, t!("Kick.Status.Blocked"), Some(detail));
        } else {
            let detail =
                t!("Kick.Status.Down.Detail", secs = crate::chat::MAX_DELAY.as_secs(), host = self.pusher_host());
            self.fallback_status(State::Error, t!("Kick.Status.Down"), Some(detail));
        }
        wait
    }

    /// Shows the messages of `list` (newest first, as Kick sends it) that were not seen before,
    /// oldest first. Returns how many were shown.
    pub(crate) fn absorb(&self, window: &mut Window, list: Vec<Value>) -> usize {
        let full = list.len() >= HISTORY_SIZE;
        // Reversed first, so messages of the same second keep Kick's order after the stable sort.
        let mut items: Vec<(Option<i64>, String, Value)> =
            list.into_iter().rev().filter_map(|m| Some((created_at(&m), js::truthy_text(m.get("id"))?, m))).collect();
        items.sort_by_key(|(at, _, _)| at.unwrap_or(i64::MAX));
        let oldest = items.iter().filter_map(|(at, _, _)| *at).min();
        let newest = items.iter().filter_map(|(at, _, _)| *at).max();
        let (floor, newest_seen) = (window.floor, window.newest);
        window.floor = window.floor.max(oldest);
        window.newest = window.newest.max(newest);
        if !window.primed {
            window.primed = true;
            let mut st = self.state();
            for (_, id, _) in &items {
                st.seen.insert(id);
            }
            return 0;
        }
        // Everything in a full list is newer than anything seen: more was written between two
        // reads than the list holds. Nothing can fetch it back.
        if full
            && let (Some(oldest), Some(seen)) = (oldest, newest_seen)
            && oldest > seen
        {
            log::debug!(
                target: "kick",
                "{}: possible gap: {} s between the newest message seen and the oldest in the list",
                self.slug(),
                (oldest - seen) / 1000
            );
        }
        let fresh: Vec<Value> = {
            let st = self.state();
            items
                .into_iter()
                .filter(|(at, id, _)| !st.seen.contains(id) && at.zip(floor).is_none_or(|(at, floor)| at >= floor))
                .map(|(_, _, m)| m)
                .collect()
        };
        let count = fresh.len();
        for mut m in fresh {
            self.services.raw("kick", || m.to_string());
            normalize_metadata(&mut m);
            self.on_chat(&m);
        }
        count
    }
}

/// The message list sends `metadata` as JSON text; the live feed sends it as an object.
pub(crate) fn normalize_metadata(m: &mut Value) {
    if let Some(meta) = m.get_mut("metadata")
        && let Value::String(text) = meta
    {
        *meta = serde_json::from_str(text).unwrap_or(Value::Null);
    }
}
