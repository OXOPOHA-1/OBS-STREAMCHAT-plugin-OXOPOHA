//! Kick's public REST API: channel lookup and the latest chat messages, plus the on-disk cache of
//! channel lookups.
//!
//! Answers are sorted into: 404 (final), 429 (slow down, with `Retry-After`), any other answer
//! (Kick is reachable but refuses) and no answer at all.
//!
//! Kick filters clients by their TLS fingerprint and answers unknown ones with 403. The
//! [`Http`](streamchat_core::net::Http) implementation uses the operating system's TLS stack, which
//! Kick accepts; when Kick still refuses, the error says so ([`ApiError::blocked`]) so the status
//! line can tell "Kick refuses us" apart from "no connection at all".

use std::sync::Mutex;
use std::time::Duration;

use serde_json::{Map, Value, json};
use streamchat_core::net::{Http, Request, Response};
use streamchat_core::store::Store;

use crate::js;

pub const API: &str = "https://kick.com/api/v2";
const TIMEOUT: Duration = Duration::from_secs(15);
/// Store document holding `{"kick:<slug>": ChannelInfo}`.
const CACHE_DOC: &str = "cache";

/// Longest `Retry-After` honoured; a larger value is treated as this.
const RETRY_AFTER_MAX: Duration = Duration::from_secs(10 * 60);

/// Why a Kick API request gave nothing usable.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ApiError {
    /// Kick says there is no such channel (404). Final: no point in retrying soon.
    pub not_found: bool,
    /// Kick answered but refused or sent something unusable; `false` means it was never reached.
    pub blocked: bool,
    /// Kick asked to slow down (429).
    pub rate_limited: bool,
    /// How long Kick asked to wait (`Retry-After` in seconds), when it said.
    pub retry_after: Option<Duration>,
    pub message: String,
}

impl ApiError {
    fn not_found() -> ApiError {
        ApiError { not_found: true, blocked: true, message: "channel not found (404)".into(), ..ApiError::default() }
    }

    pub fn refused(message: impl Into<String>) -> ApiError {
        ApiError { blocked: true, message: message.into(), ..ApiError::default() }
    }

    pub fn unreachable(message: impl Into<String>) -> ApiError {
        ApiError { message: message.into(), ..ApiError::default() }
    }
}

/// `Retry-After: <seconds>`. The HTTP-date form is not used by Kick and reads as absent.
fn retry_after(res: &Response) -> Option<Duration> {
    let secs: u64 = res.header("retry-after")?.trim().parse().ok()?;
    Some(Duration::from_secs(secs).min(RETRY_AFTER_MAX))
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// GET + JSON with Kick's rules: 404 is final, any other answer means Kick is reachable.
/// `pick` extracts what is needed and returns `None` when the answer is not the expected one.
async fn kick_get<T>(http: &dyn Http, url: &str, pick: impl FnOnce(&Value) -> Option<T>) -> Result<T, ApiError> {
    let req = Request::get(url).header("Accept", "application/json").timeout(TIMEOUT);
    let res = match http.send(req).await {
        Ok(res) => res,
        Err(e) => return Err(ApiError::unreachable(e.to_string())),
    };
    if res.status == 404 {
        return Err(ApiError::not_found());
    }
    if res.status == 429 {
        return Err(ApiError { rate_limited: true, retry_after: retry_after(&res), ..ApiError::refused("HTTP 429") });
    }
    if !res.ok() {
        return Err(ApiError::refused(format!("HTTP {}", res.status)));
    }
    // A byte-order mark is not JSON, but some proxies and Windows tools put one in front.
    let body = res.body.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&res.body);
    serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|v| pick(&v))
        .ok_or_else(|| ApiError::refused("unexpected answer from Kick"))
}

/// A subscriber badge image of the channel, for subscriptions of at least `months`.
#[derive(Clone, Debug, PartialEq)]
pub struct SubBadge {
    pub months: f64,
    pub url: String,
}

/// What the program needs to know about a channel. Cached in the store under `kick:<slug>`.
#[derive(Clone, Debug, PartialEq)]
pub struct ChannelInfo {
    pub chatroom_id: u64,
    pub channel_id: Option<u64>,
    pub user_id: Option<u64>,
    pub name: Option<String>,
    /// `None` when never fetched (an old cache entry or a hand-entered room number).
    pub sub_badges: Option<Vec<SubBadge>>,
    /// When it was fetched, ms since the epoch.
    pub at: u64,
}

/// An id that may come as a number or as a string of digits.
fn id_of(v: Option<&Value>) -> Option<u64> {
    match v? {
        Value::Number(n) => {
            n.as_u64().or_else(|| n.as_f64().filter(|f| *f >= 1.0 && f.fract() == 0.0).map(|f| f as u64))
        }
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
    .filter(|&id| id > 0)
}

fn sub_badges_of(list: Option<&Value>, months_key: &str, url_of: impl Fn(&Value) -> Option<&str>) -> Vec<SubBadge> {
    let mut out: Vec<SubBadge> = list
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|b| {
            let url = url_of(b).filter(|u| !u.is_empty())?;
            let months = js::number(b.get(months_key));
            (months > 0.0).then(|| SubBadge { months, url: url.to_string() })
        })
        .collect();
    out.sort_by(|a, b| a.months.total_cmp(&b.months));
    out
}

impl ChannelInfo {
    /// Reads the answer of `/api/v2/channels/<slug>`.
    pub fn from_api(j: &Value, slug: &str, now_ms: u64) -> Option<ChannelInfo> {
        let chatroom_id = id_of(j.get("chatroom").and_then(|c| c.get("id")))?;
        let name = js::truthy_text(j.get("user").and_then(|u| u.get("username"))).unwrap_or_else(|| slug.to_string());
        Some(ChannelInfo {
            chatroom_id,
            channel_id: id_of(j.get("id")),
            user_id: id_of(j.get("user_id")),
            name: Some(name),
            sub_badges: Some(sub_badges_of(j.get("subscriber_badges"), "months", |b| {
                b.get("badge_image").and_then(|i| i.get("src")).and_then(Value::as_str)
            })),
            at: now_ms,
        })
    }

    /// Reads a cache entry; `None` if it has no chat room.
    pub fn from_cache(v: &Value) -> Option<ChannelInfo> {
        let mut info = ChannelInfo::partial_from_cache(v);
        info.chatroom_id = id_of(v.get("chatroomId"))?;
        Some(info)
    }

    /// Whatever a cache entry holds, chat room or not (a hand-entered room number fills it in).
    pub fn partial_from_cache(v: &Value) -> ChannelInfo {
        ChannelInfo {
            chatroom_id: id_of(v.get("chatroomId")).unwrap_or(0),
            channel_id: id_of(v.get("channelId")),
            user_id: id_of(v.get("userId")),
            name: v.get("name").and_then(Value::as_str).map(str::to_string),
            sub_badges: v
                .get("subBadges")
                .filter(|b| b.is_array())
                .map(|b| sub_badges_of(Some(b), "months", |x| x.get("url").and_then(Value::as_str))),
            at: v.get("at").and_then(Value::as_f64).filter(|f| *f > 0.0).map_or(0, |f| f as u64),
        }
    }

    pub fn to_cache(&self) -> Value {
        let mut m = Map::new();
        m.insert("chatroomId".into(), json!(self.chatroom_id));
        if let Some(id) = self.channel_id {
            m.insert("channelId".into(), json!(id));
        }
        if let Some(id) = self.user_id {
            m.insert("userId".into(), json!(id));
        }
        if let Some(name) = &self.name {
            m.insert("name".into(), json!(name));
        }
        if let Some(badges) = &self.sub_badges {
            let list: Vec<Value> =
                badges.iter().map(|b| json!({ "months": whole_number(b.months), "url": b.url })).collect();
            m.insert("subBadges".into(), Value::Array(list));
        }
        m.insert("at".into(), json!(self.at));
        Value::Object(m)
    }
}

/// Writes whole numbers as integers (`6`, not `6.0`), as every other writer of this file does.
fn whole_number(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9.0e15 { json!(n as i64) } else { json!(n) }
}

/// Looks a channel up by name.
pub async fn channel_info(http: &dyn Http, slug: &str, now_ms: u64) -> Result<ChannelInfo, ApiError> {
    kick_get(http, &format!("{API}/channels/{slug}"), |j| ChannelInfo::from_api(j, slug, now_ms)).await
}

/// The latest chat messages of a channel (about 25), newest first. Takes the channel id, not the
/// chat room id (for the chat room id Kick answers with an empty list).
pub async fn recent_messages(http: &dyn Http, channel_id: u64) -> Result<Vec<Value>, ApiError> {
    kick_get(http, &format!("{API}/channels/{channel_id}/messages"), |j| {
        j.get("data").and_then(|d| d.get("messages")).and_then(Value::as_array).cloned()
    })
    .await
}

/// Serializes read-modify-write of the cache document between channels.
static CACHE_LOCK: Mutex<()> = Mutex::new(());

fn cache_key(slug: &str) -> String {
    format!("kick:{slug}")
}

pub fn cache_get(store: &dyn Store, slug: &str) -> Option<Value> {
    store.load(CACHE_DOC)?.get(cache_key(slug)).cloned()
}

pub fn cache_set(store: &dyn Store, slug: &str, info: &ChannelInfo) {
    let _guard = CACHE_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut doc = store.load(CACHE_DOC).filter(Value::is_object).unwrap_or_else(|| json!({}));
    if let Some(map) = doc.as_object_mut() {
        map.insert(cache_key(slug), info.to_cache());
    }
    store.save(CACHE_DOC, &doc);
}
