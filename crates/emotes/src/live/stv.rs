//! The 7TV EventAPI (`wss://events.7tv.io/v3`), as far as emote sets need it.
//!
//! Messages are `{ "op": <code>, "d": <data> }`. The server opens with Hello (op 1:
//! `session_id`, `heartbeat_interval` in ms, `subscription_limit`) and then sends Heartbeat
//! (op 2) every interval. The client subscribes (op 35) and unsubscribes (op 36) with
//! `{ type, condition: { object_id } }`; subscribing twice to the same condition closes the
//! connection, so the client keeps exact track of what it subscribed. Changes arrive as Dispatch
//! (op 0) `{ type, body }`, where the body is a change map: `{ id, pushed, pulled, updated }`
//! lists of `{ key, index, value, old_value }` fields. Reconnect (op 4) asks for a new
//! connection, End of Stream (op 7) `{ code, message }` says the server is closing and why.
//! After an unexpected drop the client may send Resume (op 34) `{ session_id }` with the old
//! session; Ack (op 5) `{ command: "RESUME", data: { success } }` tells whether the server
//! restored the subscriptions and replayed what was missed.
//!
//! Followed: `emote_set.update` for every 7TV set in use, and `user.update` for the 7TV users
//! behind the Twitch and Kick channels and the profile named in the settings, so that switching
//! the active set moves everything to the new set.

use std::collections::BTreeSet;
use std::sync::{Arc, Weak};
use std::time::Duration;

use serde_json::{Value, json};
use streamchat_core::net::{WsConn, WsDial, WsEvent};
use tokio::sync::watch;
use tokio::time::{Instant, sleep, sleep_until};

use super::{Backoff, CONNECT_TIMEOUT, Edit, LONG_GAP, MAX_MESSAGE, STABLE, printable, random_up_to};
use crate::map::{stv_cdn_url, stv_emote, text};
use crate::sources::{Service, is_plain_id};
use crate::state::Inner;

pub(crate) const URL: &str = "wss://events.7tv.io/v3";

/// Time allowed for the Hello after connecting.
const HELLO_TIMEOUT: Duration = Duration::from_secs(15);
/// Silence longer than this many heartbeat intervals means the connection is dead.
const MISSED_HEARTBEATS: u32 = 3;
const DEFAULT_HEARTBEAT: Duration = Duration::from_secs(45);
/// Time allowed for the answer to a Resume; without one the session starts afresh.
const RESUME_TIMEOUT: Duration = Duration::from_secs(10);
/// Planned maintenance (code 4007): wait at least this long, plus up to a minute at random.
const MAINTENANCE_WAIT: Duration = Duration::from_secs(5 * 60);
/// Codes that say the client did something wrong or too often: wait this long, start afresh.
const COOL_DOWN: Duration = Duration::from_secs(60);

const OP_DISPATCH: u64 = 0;
const OP_HELLO: u64 = 1;
const OP_HEARTBEAT: u64 = 2;
const OP_RECONNECT: u64 = 4;
const OP_ACK: u64 = 5;
const OP_ERROR: u64 = 6;
const OP_END_OF_STREAM: u64 = 7;
const OP_RESUME: u64 = 34;
const OP_SUBSCRIBE: u64 = 35;
const OP_UNSUBSCRIBE: u64 = 36;

/// What a 7TV channel or linked set belongs to on 7TV.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct StvIds {
    /// The emote set (`None`: the user has no active set).
    pub set_id: Option<String>,
    /// The set's name, for the log.
    pub set_name: String,
    /// The 7TV user whose active set this is (`None` for a set named by id).
    pub user_id: Option<String>,
}

fn plain(id: &str) -> Option<String> {
    is_plain_id(id).then(|| id.to_string())
}

/// From a channel answer (`/users/twitch/<id>`, `/users/kick/<id>`):
/// `{ emote_set_id, emote_set: { id, name }, user: { id } }`.
pub(crate) fn ids_of_user(v: &Value) -> StvIds {
    let set = v.get("emote_set").filter(|s| s.is_object());
    StvIds {
        set_id: set.and_then(|s| text(s, "id")).or_else(|| text(v, "emote_set_id")).and_then(plain),
        set_name: set.and_then(|s| text(s, "name")).map(printable).unwrap_or_default(),
        user_id: v.get("user").and_then(|u| text(u, "id")).and_then(plain),
    }
}

/// From a set answer (`/emote-sets/<id>`): `{ id, name }`.
pub(crate) fn ids_of_set(v: &Value) -> StvIds {
    StvIds {
        set_id: text(v, "id").and_then(plain),
        set_name: text(v, "name").map(printable).unwrap_or_default(),
        user_id: None,
    }
}

/// A subscription: `emote_set.update` or `user.update` for one object.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Topic {
    Set(String),
    User(String),
}

impl Topic {
    fn message(&self, op: u64) -> String {
        let (kind, id) = match self {
            Topic::Set(id) => ("emote_set.update", id),
            Topic::User(id) => ("user.update", id),
        };
        json!({ "op": op, "d": { "type": kind, "condition": { "object_id": id } } }).to_string()
    }
}

/// A server message.
#[derive(Debug, PartialEq)]
pub(crate) enum Msg {
    Hello { session: Option<String>, heartbeat: Duration, limit: Option<usize> },
    Heartbeat,
    Dispatch { kind: String, body: Value },
    Reconnect,
    Ack { command: String, data: Value },
    Error(String),
    EndOfStream { code: u64, message: String },
    Other(u64),
}

pub(crate) fn parse(raw: &str) -> Option<Msg> {
    let mut v: Value = serde_json::from_str(raw).ok()?;
    let op = v.get("op")?.as_u64()?;
    let d = v.get_mut("d").map(Value::take).unwrap_or(Value::Null);
    let string = |field: &str| text(&d, field).map(str::to_string).unwrap_or_default();
    Some(match op {
        OP_HELLO => Msg::Hello {
            session: text(&d, "session_id").and_then(plain),
            heartbeat: d
                .get("heartbeat_interval")
                .and_then(Value::as_u64)
                .map(Duration::from_millis)
                .map(|h| h.clamp(Duration::from_secs(1), Duration::from_secs(600)))
                .unwrap_or(DEFAULT_HEARTBEAT),
            limit: d
                .get("subscription_limit")
                .and_then(Value::as_i64)
                .filter(|n| *n > 0)
                .and_then(|n| usize::try_from(n).ok()),
        },
        OP_HEARTBEAT => Msg::Heartbeat,
        OP_DISPATCH => {
            let kind = string("type");
            let mut d = d;
            let body = d.get_mut("body").map(Value::take).unwrap_or(Value::Null);
            Msg::Dispatch { kind, body }
        }
        OP_RECONNECT => Msg::Reconnect,
        OP_ACK => {
            let command = string("command");
            let mut d = d;
            Msg::Ack { command, data: d.get_mut("data").map(Value::take).unwrap_or(Value::Null) }
        }
        OP_ERROR => Msg::Error(printable(&string("message"))),
        OP_END_OF_STREAM => Msg::EndOfStream {
            code: d.get("code").and_then(Value::as_u64).unwrap_or(0),
            message: printable(&string("message")),
        },
        other => Msg::Other(other),
    })
}

/// The emote changes of an `emote_set.update`.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct SetChange {
    pub set_id: String,
    /// Removals first, then renames and new images, then additions: a name freed by one
    /// change can be taken by another in the same message.
    pub edits: Vec<Edit>,
    pub added: usize,
    pub removed: usize,
    pub updated: usize,
}

/// The `emotes` fields of one list of a change map.
fn emote_fields<'a>(body: &'a Value, list: &str) -> impl Iterator<Item = &'a Value> {
    body.get(list)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
        .iter()
        .filter(|f| f.get("key").and_then(Value::as_str) == Some("emotes"))
}

fn id_of(v: Option<&Value>) -> Option<String> {
    v.and_then(|v| text(v, "id")).map(str::to_string)
}

pub(crate) fn set_change(body: &Value) -> Option<SetChange> {
    let mut change = SetChange { set_id: text(body, "id")?.to_string(), ..SetChange::default() };
    for field in emote_fields(body, "pulled") {
        let old = field.get("old_value");
        let Some(name) = old.and_then(|o| text(o, "name")) else { continue };
        change.edits.push(Edit::Remove { name: name.to_string(), id: id_of(old) });
        change.removed += 1;
    }
    for field in emote_fields(body, "updated") {
        let (old, new) = (field.get("old_value"), field.get("value"));
        let (Some(from), Some(to)) = (old.and_then(|o| text(o, "name")), new.and_then(|n| text(n, "name"))) else {
            continue;
        };
        change.edits.push(Edit::Rename {
            from: from.to_string(),
            from_id: id_of(old),
            to: to.to_string(),
            to_id: id_of(new),
            url: new.and_then(stv_emote).map(|(_, url)| url),
        });
        change.updated += 1;
    }
    for field in emote_fields(body, "pushed") {
        let Some(new) = field.get("value") else { continue };
        let found = stv_emote(new).or_else(|| {
            let name = text(new, "name")?;
            Some((name.to_string(), text(new, "id").and_then(stv_cdn_url)?))
        });
        if let Some((name, url)) = found {
            change.edits.push(Edit::Put { name, url });
            change.added += 1;
        }
    }
    Some(change)
}

/// Whether a `user.update` changes which emote set one of the user's connections uses.
pub(crate) fn switches_set(body: &Value) -> bool {
    let fields = |list: &str| body.get(list).and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
    let connections = |list: &'static str| {
        fields(list).iter().filter(|f| f.get("key").and_then(Value::as_str) == Some("connections")).collect::<Vec<_>>()
    };
    // A connection added or removed may carry a set too.
    if !connections("pushed").is_empty() || !connections("pulled").is_empty() {
        return true;
    }
    connections("updated").into_iter().any(|f| {
        let nested = f.get("value").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
        nested.iter().any(|n| matches!(n.get("key").and_then(Value::as_str), Some("emote_set" | "emote_set_id")))
    })
}

impl Inner {
    /// Everything to subscribe to: the sets and users of the followed sets, and the profile.
    pub(crate) fn stv_topics(&self) -> BTreeSet<Topic> {
        let now = self.now();
        let st = self.state.lock();
        let mut topics = BTreeSet::new();
        for (key, ids) in &st.stv_ids {
            if !st.followed(key, now) {
                continue;
            }
            if let Some(set) = &ids.set_id {
                topics.insert(Topic::Set(set.clone()));
            }
            if let Some(user) = &ids.user_id {
                topics.insert(Topic::User(user.clone()));
            }
        }
        if let Some(user) = st.profile.as_deref().filter(|u| is_plain_id(u)) {
            topics.insert(Topic::User(user.to_string()));
        }
        topics
    }

    /// Followed set keys whose 7TV ids match.
    fn stv_keys(&self, matches: impl Fn(&StvIds) -> bool) -> Vec<(String, String)> {
        let now = self.now();
        let st = self.state.lock();
        st.stv_ids
            .iter()
            .filter(|(key, ids)| st.followed(key, now) && matches(ids))
            .map(|(key, ids)| (key.clone(), ids.set_name.clone()))
            .collect()
    }

    fn stv_dispatch(self: &Arc<Self>, kind: &str, body: &Value) {
        match kind {
            "emote_set.update" => {
                if let Some(change) = set_change(body) {
                    self.stv_set_changed(&change);
                }
            }
            "user.update" => {
                if let Some(user) = text(body, "id")
                    && switches_set(body)
                {
                    self.stv_user_switched(user);
                }
            }
            other => log::debug!(target: "emotes", "7tv: ignoring a {} event", printable(other)),
        }
    }

    fn stv_set_changed(self: &Arc<Self>, change: &SetChange) {
        let same = |ids: &StvIds| ids.set_id.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(&change.set_id));
        let keys = self.stv_keys(same);
        let Some((_, name)) = keys.first() else {
            log::debug!(target: "emotes", "7tv: change to a set no longer followed");
            return;
        };
        let name = if name.is_empty() { printable(&change.set_id) } else { name.clone() };
        let keys: Vec<String> = keys.into_iter().map(|(k, _)| k).collect();
        self.apply_live(Service::Stv, &keys, &change.edits);
        log::info!(target: "emotes", "7tv: set {name}: +{} -{} ~{}", change.added, change.removed, change.updated);
    }

    /// A 7TV user switched the active set of a connection: reload what depends on it, which
    /// also moves the subscription to the new set.
    fn stv_user_switched(self: &Arc<Self>, user: &str) {
        let same = |ids: &StvIds| ids.user_id.as_deref().is_some_and(|u| u.eq_ignore_ascii_case(user));
        let keys = self.stv_keys(same);
        let profile = self.state.lock().profile.as_deref().is_some_and(|p| p.eq_ignore_ascii_case(user));
        if keys.is_empty() && !profile {
            return;
        }
        log::info!(target: "emotes", "7tv: user {}: active emote set changed", printable(user));
        for (key, _) in keys {
            self.reload_set(&key);
        }
        if profile {
            self.resolve_profile(true);
        }
    }

    /// Reloads every followed 7TV set: changes may have been missed while disconnected.
    fn stv_refresh(self: &Arc<Self>) {
        let keys = self.stv_keys(|_| true);
        log::debug!(target: "emotes", "7tv: reloading {} followed sets", keys.len());
        for (key, _) in keys {
            self.reload_set(&key);
        }
        if self.state.lock().profile.is_some() {
            self.resolve_profile(true);
        }
    }
}

/// What survives from one connection to the next.
#[derive(Default)]
struct Link {
    /// The last session, for Resume.
    session: Option<String>,
    /// What that session is subscribed to.
    subscribed: BTreeSet<Topic>,
    /// When the last working connection was lost (cleared once a new one works).
    lost_at: Option<Instant>,
}

/// Why a connection ended.
#[derive(Debug, PartialEq)]
enum End {
    /// Dropped, silent or asked to reconnect: the session may be resumed.
    Dropped,
    /// End of Stream with this code: the session is over.
    Stream(u64),
    /// Nothing is followed any more: closed on purpose.
    Idle,
    /// The book is gone.
    Gone,
}

/// Keeps one EventAPI connection open while any 7TV set is followed.
pub(crate) async fn run(inner: Weak<Inner>, dial: Arc<dyn WsDial>, url: String) {
    let Some(mut wake) = inner.upgrade().map(|i| i.live_wake.subscribe()) else { return };
    let mut backoff = Backoff::default();
    let mut link = Link::default();
    loop {
        let Some(wanted) = inner.upgrade().map(|i| i.stv_topics()) else { return };
        if wanted.is_empty() {
            // Nothing to follow: no connection. A later session starts afresh.
            link.session = None;
            link.subscribed.clear();
            if wake.changed().await.is_err() {
                return;
            }
            continue;
        }
        let conn = match dial.connect(&url, &[], CONNECT_TIMEOUT).await {
            Ok(conn) => conn,
            Err(e) => {
                log::debug!(target: "emotes", "7tv: cannot connect: {e}");
                sleep(backoff.delay()).await;
                continue;
            }
        };
        let opened = Instant::now();
        let (end, worked) = session(&inner, conn, &mut wake, &mut link).await;
        if worked && link.lost_at.is_none() {
            link.lost_at = Some(Instant::now());
        }
        if opened.elapsed() >= STABLE {
            backoff.reset();
        }
        let delay = match end {
            End::Gone => return,
            End::Idle => {
                link.session = None;
                link.subscribed.clear();
                continue;
            }
            End::Dropped => backoff.delay(),
            End::Stream(code) => {
                link.session = None;
                link.subscribed.clear();
                after_end_of_stream(code, &mut backoff)
            }
        };
        sleep(delay).await;
    }
}

/// How long to wait after End of Stream, by its code.
fn after_end_of_stream(code: u64, backoff: &mut Backoff) -> Duration {
    match code {
        4007 => MAINTENANCE_WAIT + random_up_to(Duration::from_secs(60)),
        // Rate limited, not allowed, or a mistake on our side (unknown operation, bad payload,
        // already / not subscribed): a fresh session after a pause.
        4001..=4005 | 4009..=4011 => COOL_DOWN + random_up_to(Duration::from_secs(15)),
        _ => backoff.delay(),
    }
}

/// One connection's life. Returns why it ended and whether it got as far as the Hello.
async fn session(
    inner: &Weak<Inner>,
    mut conn: WsConn,
    wake: &mut watch::Receiver<u64>,
    link: &mut Link,
) -> (End, bool) {
    let mut heartbeat: Option<Duration> = None;
    let mut limit = usize::MAX;
    // While waiting for the answer to a Resume: until when, and whether to reload afterwards
    // even if it works (the gap was long).
    let mut resuming: Option<(Instant, bool)> = None;
    let mut last = Instant::now();
    let far = Duration::from_secs(365 * 24 * 3600);
    loop {
        let quiet = heartbeat.map_or(HELLO_TIMEOUT, |h| h * MISSED_HEARTBEATS);
        let resume_deadline = resuming.map_or(last + far, |(t, _)| t);
        let ready = heartbeat.is_some() && resuming.is_none();
        let step = tokio::select! {
            event = conn.next() => match event {
                WsEvent::Text(raw) => {
                    last = Instant::now();
                    Step::Message(raw)
                }
                WsEvent::Closed(why) => {
                    log::debug!(target: "emotes", "7tv: connection closed: {}", printable(&why));
                    return (End::Dropped, heartbeat.is_some());
                }
            },
            () = sleep_until(last + quiet) => {
                log::debug!(target: "emotes", "7tv: nothing heard for {}s, reconnecting", quiet.as_secs());
                return (End::Dropped, heartbeat.is_some());
            }
            () = sleep_until(resume_deadline), if resuming.is_some() => Step::ResumeTimeout,
            changed = wake.changed(), if ready => match changed {
                Ok(()) => Step::Sync,
                Err(_) => return (End::Gone, true),
            },
        };
        let Some(this) = inner.upgrade() else { return (End::Gone, heartbeat.is_some()) };
        // Every branch that does not `continue` or return ends in a subscription sync.
        match step {
            Step::Sync => {}
            Step::ResumeTimeout => {
                log::debug!(target: "emotes", "7tv: no answer to resume, subscribing again");
                resuming = None;
                link.subscribed.clear();
                this.stv_refresh();
            }
            Step::Message(raw) => {
                if raw.len() > MAX_MESSAGE {
                    // Something was missed: read the sets again instead.
                    log::debug!(target: "emotes", "7tv: skipping a {} byte message", raw.len());
                    this.stv_refresh();
                    continue;
                }
                let Some(msg) = parse(&raw) else {
                    log::debug!(target: "emotes", "7tv: unreadable message");
                    continue;
                };
                match msg {
                    Msg::Hello { session, heartbeat: interval, limit: max } => {
                        if heartbeat.is_some() {
                            continue;
                        }
                        heartbeat = Some(interval);
                        limit = max.unwrap_or(usize::MAX);
                        let lost = link.lost_at.take();
                        let long_gap = lost.is_some_and(|t| t.elapsed() > LONG_GAP);
                        let previous = std::mem::replace(&mut link.session, session);
                        log::debug!(target: "emotes", "7tv: connected (heartbeat {}s)", interval.as_secs());
                        match previous.filter(|_| lost.is_some()) {
                            Some(old) => {
                                if !conn.send(json!({ "op": OP_RESUME, "d": { "session_id": old } }).to_string()).await
                                {
                                    return (End::Dropped, true);
                                }
                                resuming = Some((Instant::now() + RESUME_TIMEOUT, long_gap));
                                continue;
                            }
                            None => {
                                link.subscribed.clear();
                                if lost.is_some() {
                                    this.stv_refresh();
                                }
                            }
                        }
                    }
                    Msg::Ack { command, data } if command == "RESUME" => {
                        let Some((_, long_gap)) = resuming.take() else { continue };
                        let success = data.get("success").and_then(Value::as_bool).unwrap_or(false);
                        log::debug!(target: "emotes", "7tv: resume {}", if success { "worked" } else { "failed" });
                        if !success {
                            link.subscribed.clear();
                        }
                        if long_gap || !success {
                            this.stv_refresh();
                        }
                    }
                    Msg::Ack { .. } | Msg::Heartbeat | Msg::Other(_) => continue,
                    Msg::Dispatch { kind, body } => {
                        this.stv_dispatch(&kind, &body);
                        continue;
                    }
                    Msg::Reconnect => {
                        log::debug!(target: "emotes", "7tv: the server asks to reconnect");
                        return (End::Dropped, heartbeat.is_some());
                    }
                    Msg::Error(message) => {
                        log::debug!(target: "emotes", "7tv: error from the server: {message}");
                        continue;
                    }
                    Msg::EndOfStream { code, message } => {
                        log::debug!(target: "emotes", "7tv: end of stream {code}: {message}");
                        return (End::Stream(code), heartbeat.is_some());
                    }
                }
            }
        }
        if !sync(&this, &conn, &mut link.subscribed, limit).await {
            return (End::Dropped, true);
        }
        if link.subscribed.is_empty() && this.stv_topics().is_empty() {
            log::debug!(target: "emotes", "7tv: nothing to follow, closing");
            return (End::Idle, false);
        }
    }
}

enum Step {
    Message(String),
    Sync,
    ResumeTimeout,
}

/// Brings the subscriptions in line with what is followed: unsubscribes first, then subscribes
/// up to the server's limit. `false` when the connection is gone.
async fn sync(inner: &Arc<Inner>, conn: &WsConn, subscribed: &mut BTreeSet<Topic>, limit: usize) -> bool {
    let wanted = inner.stv_topics();
    let stale: Vec<Topic> = subscribed.difference(&wanted).cloned().collect();
    for topic in stale {
        log::debug!(target: "emotes", "7tv: unsubscribing {topic:?}");
        if !conn.send(topic.message(OP_UNSUBSCRIBE)).await {
            return false;
        }
        subscribed.remove(&topic);
    }
    let new: Vec<Topic> = wanted.difference(subscribed).cloned().collect();
    for topic in new {
        if subscribed.len() >= limit {
            log::debug!(target: "emotes", "7tv: subscription limit {limit} reached");
            break;
        }
        log::debug!(target: "emotes", "7tv: subscribing {topic:?}");
        if !conn.send(topic.message(OP_SUBSCRIBE)).await {
            return false;
        }
        subscribed.insert(topic);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn emote(id: &str, name: &str) -> Value {
        json!({ "id": id, "name": name, "data": { "id": id, "name": name,
            "host": { "url": format!("//cdn.7tv.app/emote/{id}"), "files": [{ "name": "1x.webp" }, { "name": "2x.webp" }] } } })
    }

    #[test]
    fn reads_the_server_messages() {
        let hello = r#"{"d":{"heartbeat_interval":46756,"session_id":"01M8ZBRM82ARQCA8V6SHHR6WTX","subscription_limit":500,"instance":{"name":"event-api-7"}},"op":1,"t":1796348858626,"s":0}"#;
        assert_eq!(
            parse(hello),
            Some(Msg::Hello {
                session: Some("01M8ZBRM82ARQCA8V6SHHR6WTX".into()),
                heartbeat: Duration::from_millis(46756),
                limit: Some(500)
            })
        );
        let ack = r#"{"d":{"command":"RESUME","data":{"success":false,"dispatches_replayed":0,"subscriptions_restored":0}},"op":5,"t":1,"s":5}"#;
        assert!(
            matches!(parse(ack), Some(Msg::Ack { command, data }) if command == "RESUME" && data["success"] == false)
        );
        assert_eq!(
            parse(r#"{"op":7,"d":{"code":4007,"message":"maintenance"}}"#),
            Some(Msg::EndOfStream { code: 4007, message: "maintenance".into() })
        );
        assert_eq!(parse(r#"{"op":2,"d":{"count":3}}"#), Some(Msg::Heartbeat));
        assert_eq!(parse(r#"{"op":4}"#), Some(Msg::Reconnect));
        assert_eq!(parse(r#"{"op":99,"d":{}}"#), Some(Msg::Other(99)));
        assert_eq!(parse("not json"), None);
        assert_eq!(parse(r#"{"d":{}}"#), None);
        // A Hello without numbers falls back to sane values.
        assert!(matches!(
            parse(r#"{"op":1,"d":{"heartbeat_interval":0,"subscription_limit":-1}}"#),
            Some(Msg::Hello { session: None, heartbeat, limit: None }) if heartbeat == Duration::from_secs(1)
        ));
    }

    #[test]
    fn subscription_messages_follow_the_documented_shape() {
        let msg: Value = serde_json::from_str(&Topic::Set("01ABC".into()).message(OP_SUBSCRIBE)).unwrap();
        assert_eq!(
            msg,
            json!({ "op": 35, "d": { "type": "emote_set.update", "condition": { "object_id": "01ABC" } } })
        );
        let msg: Value = serde_json::from_str(&Topic::User("01U".into()).message(OP_UNSUBSCRIBE)).unwrap();
        assert_eq!(msg, json!({ "op": 36, "d": { "type": "user.update", "condition": { "object_id": "01U" } } }));
    }

    #[test]
    fn a_set_update_becomes_ordered_edits() {
        let body = json!({
            "id": "01SET",
            "kind": 3,
            "actor": { "display_name": "mod" },
            "pushed": [{ "key": "emotes", "index": 5, "value": emote("01NEW", "New") },
                       { "key": "emotes", "index": 6, "value": { "id": "01BARE", "name": "Bare" } },
                       { "key": "other", "value": emote("01X", "Ignored") }],
            "pulled": [{ "key": "emotes", "index": 2, "old_value": { "id": "01OLD", "name": "Old" } }],
            "updated": [{ "key": "emotes", "index": 1, "old_value": { "id": "01A", "name": "13" }, "value": emote("01B", "13") }]
        });
        let change = set_change(&body).unwrap();
        assert_eq!((change.added, change.removed, change.updated), (2, 1, 1));
        assert_eq!(change.set_id, "01SET");
        assert_eq!(
            change.edits,
            [
                Edit::Remove { name: "Old".into(), id: Some("01OLD".into()) },
                Edit::Rename {
                    from: "13".into(),
                    from_id: Some("01A".into()),
                    to: "13".into(),
                    to_id: Some("01B".into()),
                    url: Some("https://cdn.7tv.app/emote/01B/2x.webp".into())
                },
                Edit::Put { name: "New".into(), url: "https://cdn.7tv.app/emote/01NEW/2x.webp".into() },
                Edit::Put { name: "Bare".into(), url: "https://cdn.7tv.app/emote/01BARE/2x.webp".into() },
            ]
        );
        assert!(set_change(&json!({ "pushed": [] })).is_none());
    }

    #[test]
    fn only_set_switches_count_as_user_switches() {
        let switch = json!({ "id": "01U", "updated": [{ "key": "connections", "index": 0, "nested": true,
            "value": [{ "key": "emote_set", "old_value": { "id": "01A" }, "value": { "id": "01B" } }] }] });
        assert!(switches_set(&switch));
        let renamed = json!({ "id": "01U", "updated": [{ "key": "connections", "index": 0, "nested": true,
            "value": [{ "key": "display_name", "old_value": "a", "value": "b" }] }] });
        assert!(!switches_set(&renamed));
        let avatar = json!({ "id": "01U", "updated": [{ "key": "avatar_url", "value": "x" }] });
        assert!(!switches_set(&avatar));
        assert!(switches_set(&json!({ "pushed": [{ "key": "connections", "value": {} }] })));
    }

    #[test]
    fn ids_come_from_both_answer_shapes() {
        let user = json!({ "id": "71092938", "platform": "TWITCH", "emote_set_id": "01SET",
            "emote_set": { "id": "01SET", "name": "Christmas\n2026" }, "user": { "id": "01USER" } });
        assert_eq!(
            ids_of_user(&user),
            StvIds { set_id: Some("01SET".into()), set_name: "Christmas2026".into(), user_id: Some("01USER".into()) }
        );
        let bare = json!({ "emote_set_id": "01SET", "emote_set": null, "user": { "id": "../x" } });
        assert_eq!(ids_of_user(&bare), StvIds { set_id: Some("01SET".into()), ..StvIds::default() });
        assert_eq!(ids_of_set(&json!({ "id": "01SET", "name": "Mine" })).set_name, "Mine");
    }
}
