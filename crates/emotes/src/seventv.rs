//! A client for the 7TV catalogue: an emote by link or id, search by name.
//!
//! The settings page uses it to let a streamer pick a replacement image, and the moderator
//! command that swaps a word for an emote uses it to look an emote up by name.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{Value, json};
use streamchat_core::clock::Clock;
use streamchat_core::net::{Http, NetError, Request};
use streamchat_core::t;

use crate::fetch::send;
use crate::links::parse_7tv_id;

const API: &str = "https://7tv.io/v3";
const ITEMS: &str = "items { id name animated host { url files { name } } }";

fn query(filter: &str) -> String {
    format!(
        "query SearchEmotes($query: String!, $limit: Int) {{ emotes(query: $query, limit: $limit{filter}) {{ {ITEMS} }} }}"
    )
}

const EMOTE_TIMEOUT: Duration = Duration::from_secs(12);
const GQL_TIMEOUT: Duration = Duration::from_secs(15);
/// The whole search, fallback included. The settings page itself gives up after 15 s.
const SEARCH_DEADLINE: Duration = Duration::from_secs(12);
/// A fallback query is only worth sending when this much of the deadline is left.
const MIN_FALLBACK: Duration = Duration::from_secs(1);

const SEARCH_TTL_MS: u64 = 10 * 60 * 1000;
/// A "not found" is remembered this long; a found emote for good (until evicted).
const MISS_TTL_MS: u64 = 60 * 1000;
const EMOTE_CACHE: usize = 500;
const SEARCH_CACHE: usize = 200;
const DEFAULT_LIMIT: usize = 24;
const MAX_LIMIT: usize = 48;

/// An emote image on the 7TV CDN.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Image {
    pub url: String,
    pub name: String,
    /// Always `"7tv"`.
    pub source: &'static str,
    pub id: String,
}

/// An emote found by link, id or exact name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Found {
    pub image: Image,
    pub animated: bool,
}

/// A search result row.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Item {
    #[serde(flatten)]
    pub image: Image,
    pub animated: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reason {
    /// The text is not an emote link or id.
    BadInput,
    NotFound,
    /// 7TV did not answer, or answered something unusable.
    Network,
}

/// Why a lookup produced nothing. The wording is translated when asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LookupError(Reason);

impl LookupError {
    /// Text for the person using the settings page, in the active language.
    pub fn message(&self) -> String {
        match self.0 {
            Reason::BadInput => t!("SevenTv.Error.BadInput"),
            Reason::NotFound => t!("SevenTv.Error.NotFound"),
            Reason::Network => t!("SevenTv.Error.Network"),
        }
    }

    /// The input is wrong or the emote does not exist (as opposed to a connection problem).
    pub fn not_found(&self) -> bool {
        matches!(self.0, Reason::BadInput | Reason::NotFound)
    }
}

impl std::fmt::Display for LookupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for LookupError {}

/// A map that forgets its oldest entry beyond a size. Updating a key keeps its age.
struct Bounded<V> {
    max: usize,
    map: HashMap<String, V>,
    order: VecDeque<String>,
}

impl<V: Clone> Bounded<V> {
    fn new(max: usize) -> Self {
        Bounded { max, map: HashMap::new(), order: VecDeque::new() }
    }

    fn get(&self, key: &str) -> Option<&V> {
        self.map.get(key)
    }

    fn put(&mut self, key: String, value: V) {
        if self.map.insert(key.clone(), value).is_none() {
            self.order.push_back(key);
        }
        while self.map.len() > self.max {
            match self.order.pop_front() {
                Some(oldest) => {
                    self.map.remove(&oldest);
                }
                None => break,
            }
        }
    }
}

#[derive(Clone)]
struct CachedEmote {
    at: u64,
    result: Result<Found, LookupError>,
}

struct CachedItems {
    at: u64,
    items: Vec<Item>,
}

struct Caches {
    emotes: Bounded<CachedEmote>,
    /// Keyed `"<limit>|<query>"` for searches and `"exact|<name>"` for name lookups.
    searches: Bounded<Arc<CachedItems>>,
}

/// How a catalogue request failed.
enum GqlError {
    /// 7TV answered, but with an error.
    Answered(String),
    /// No usable answer at all (timeout, no connection).
    Unreached(NetError),
}

pub struct SevenTv {
    http: Arc<dyn Http>,
    clock: Arc<dyn Clock>,
    caches: Mutex<Caches>,
}

impl SevenTv {
    pub fn new(http: Arc<dyn Http>, clock: Arc<dyn Clock>) -> SevenTv {
        SevenTv {
            http,
            clock,
            caches: Mutex::new(Caches { emotes: Bounded::new(EMOTE_CACHE), searches: Bounded::new(SEARCH_CACHE) }),
        }
    }

    /// Looks an emote up by link (`7tv.app/emotes/<id>`, `cdn.7tv.app/emote/<id>/2x.webp`) or id.
    pub async fn get_emote(&self, input: &str) -> Result<Found, LookupError> {
        let Some(id) = parse_7tv_id(input) else { return Err(LookupError(Reason::BadInput)) };
        let now = self.clock.now_ms();
        if let Some(hit) = self.caches.lock().emotes.get(&id)
            && (hit.result.is_ok() || now.saturating_sub(hit.at) < MISS_TTL_MS)
        {
            return hit.result.clone();
        }
        let result = match self.fetch_emote(&id).await {
            Ok(result) => result,
            Err(why) => {
                log::warn!(target: "7tv", "emote {id}: {why}");
                return Err(LookupError(Reason::Network));
            }
        };
        let at = self.clock.now_ms();
        let mut caches = self.caches.lock();
        caches.emotes.put(id.clone(), CachedEmote { at, result: result.clone() });
        if let Ok(found) = &result
            && found.image.id != id
        {
            caches.emotes.put(found.image.id.clone(), CachedEmote { at, result: result.clone() });
        }
        result
    }

    /// `Ok(Err(NotFound))`: 7TV says there is no such emote. `Err`: no usable answer.
    async fn fetch_emote(&self, id: &str) -> Result<Result<Found, LookupError>, String> {
        let req = Request::get(format!("{API}/emotes/{id}")).timeout(EMOTE_TIMEOUT);
        let resp = send(&*self.http, req).await.map_err(|e| e.to_string())?;
        if matches!(resp.status, 400 | 404) {
            return Ok(Err(LookupError(Reason::NotFound)));
        }
        if !resp.ok() {
            return Err(format!("HTTP {}", resp.status));
        }
        let json: Value = serde_json::from_slice(&resp.body).map_err(|_| "unreadable answer".to_string())?;
        let item = to_item(&json).ok_or_else(|| "unexpected answer".to_string())?;
        Ok(Ok(Found { image: item.image, animated: item.animated }))
    }

    async fn gql(&self, query: &str, variables: Value, timeout: Duration) -> Result<Vec<Item>, GqlError> {
        let body = json!({ "query": query, "variables": variables });
        let req = Request::post_json(format!("{API}/gql"), &body).timeout(timeout);
        let resp = send(&*self.http, req).await.map_err(GqlError::Unreached)?;
        if !resp.ok() {
            return Err(GqlError::Answered(format!("HTTP {}", resp.status)));
        }
        let json: Value =
            serde_json::from_slice(&resp.body).map_err(|_| GqlError::Answered("unreadable answer".to_string()))?;
        if let Some(first) = json.get("errors").and_then(Value::as_array).and_then(|e| e.first()) {
            let message = first.get("message").and_then(Value::as_str).filter(|m| !m.is_empty());
            return Err(GqlError::Answered(message.unwrap_or("GraphQL error").to_string()));
        }
        let items = json.pointer("/data/emotes/items").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
        Ok(items.iter().filter_map(to_item).collect())
    }

    /// Searches the catalogue by name, most popular first. `limit` is clamped to 1..=48 (0 means
    /// the default, 24). The whole search, retry included, takes at most 12 seconds.
    pub async fn search(&self, query_text: &str, limit: usize) -> Result<Vec<Item>, LookupError> {
        let q: String = query_text.trim().chars().take(100).collect();
        let n = if limit == 0 { DEFAULT_LIMIT } else { limit.min(MAX_LIMIT) };
        let key = format!("{n}|{q}");
        if let Some(items) = self.cached_items(&key) {
            return Ok(items);
        }
        let until = tokio::time::Instant::now() + SEARCH_DEADLINE;
        // The deadline covers everything, including the slack the transport guard allows.
        let found = tokio::time::timeout_at(until, self.search_uncached(&q, n, until))
            .await
            .unwrap_or(Err(GqlError::Unreached(NetError::Timeout { received: false })));
        let mut items = match found {
            Ok(items) => items,
            Err(e) => {
                let why = match e {
                    GqlError::Answered(why) => why,
                    GqlError::Unreached(e) => e.to_string(),
                };
                log::warn!(target: "7tv", "search failed: {why}");
                return Err(LookupError(Reason::Network));
            }
        };
        items.truncate(n);
        self.remember_items(key, items.clone());
        Ok(items)
    }

    /// The popular-first query, and the plain one when 7TV rejects it with time to spare.
    async fn search_uncached(&self, q: &str, n: usize, until: tokio::time::Instant) -> Result<Vec<Item>, GqlError> {
        let vars = json!({ "query": q, "limit": n });
        let top = query(", filter: { category: TOP, ignore_tags: true }");
        match self.gql(&top, vars.clone(), SEARCH_DEADLINE).await {
            Ok(items) => Ok(items),
            // Popular-first search is a nicety: when 7TV rejects it, a plain query still works.
            // After a timeout or with no connection a second request would only wait just as long.
            Err(GqlError::Answered(why))
                if until.saturating_duration_since(tokio::time::Instant::now()) >= MIN_FALLBACK =>
            {
                log::info!(target: "7tv", "filtered search failed: {why}");
                let left = until.saturating_duration_since(tokio::time::Instant::now());
                self.gql(&query(""), vars, left).await
            }
            Err(e) => Err(e),
        }
    }

    /// The emote with exactly this name (the most popular one; letter case is a second choice).
    pub async fn find_by_name(&self, name: &str) -> Result<Found, LookupError> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 100 {
            return Err(LookupError(Reason::NotFound));
        }
        let key = format!("exact|{name}");
        let items = match self.cached_items(&key) {
            Some(items) => items,
            None => {
                let exact = query(", filter: { exact_match: true }");
                let vars = json!({ "query": name, "limit": 20 });
                let items = self.gql(&exact, vars, GQL_TIMEOUT).await.map_err(|e| {
                    let why = match e {
                        GqlError::Answered(why) => why,
                        GqlError::Unreached(e) => e.to_string(),
                    };
                    log::warn!(target: "7tv", "lookup of an emote by name failed: {why}");
                    LookupError(Reason::Network)
                })?;
                self.remember_items(key, items.clone());
                items
            }
        };
        let lower = name.to_lowercase();
        let hit = items
            .iter()
            .find(|i| i.image.name == name)
            .or_else(|| items.iter().find(|i| i.image.name.to_lowercase() == lower))
            .ok_or(LookupError(Reason::NotFound))?;
        Ok(Found { image: hit.image.clone(), animated: hit.animated })
    }

    fn cached_items(&self, key: &str) -> Option<Vec<Item>> {
        let now = self.clock.now_ms();
        let caches = self.caches.lock();
        let hit = caches.searches.get(key)?;
        (now.saturating_sub(hit.at) < SEARCH_TTL_MS).then(|| hit.items.clone())
    }

    fn remember_items(&self, key: String, items: Vec<Item>) {
        let at = self.clock.now_ms();
        self.caches.lock().searches.put(key, Arc::new(CachedItems { at, items }));
    }
}

/// An emote as the API describes it, reduced to what the pages need. `None` for an entry that is
/// unusable: no id, or an id that is not a plain identifier.
fn to_item(e: &Value) -> Option<Item> {
    let id = e
        .get("id")?
        .as_str()
        .filter(|id| (1..=40).contains(&id.len()) && id.chars().all(|c| c.is_ascii_alphanumeric()))?;
    let host = e.get("host");
    let files = host.and_then(|h| h.get("files")).and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
    let file_name = |f: &Value| f.get("name").and_then(Value::as_str).map(str::to_string);
    let file = files
        .iter()
        .find(|f| file_name(f).as_deref() == Some("2x.webp"))
        .or_else(|| files.iter().find(|f| file_name(f).is_some_and(|n| n.starts_with("2x."))))
        .or_else(|| files.first())
        .and_then(file_name);
    let base = host
        .and_then(|h| h.get("url"))
        .and_then(Value::as_str)
        .filter(|u| is_cdn_path(u))
        .map(|u| format!("https:{u}"))
        .unwrap_or_else(|| format!("https://cdn.7tv.app/emote/{id}"));
    let file = file
        .filter(|n| {
            (1..=20).contains(&n.chars().count())
                && n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
        })
        .unwrap_or_else(|| "2x.webp".to_string());
    let name: String =
        e.get("name").and_then(Value::as_str).unwrap_or("").chars().filter(|c| !c.is_control()).take(60).collect();
    let animated = match e.get("animated") {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|n| n != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(_) | Value::Object(_)) => true,
        _ => false,
    };
    Some(Item { image: Image { url: format!("{base}/{file}"), name, source: "7tv", id: id.to_string() }, animated })
}

/// `//cdn.7tv.app/emote/<id>`: the only host path the pages are allowed to be pointed at.
fn is_cdn_path(url: &str) -> bool {
    url.strip_prefix("//cdn.7tv.app/emote/")
        .is_some_and(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_forgets_the_oldest_and_keeps_age_on_update() {
        let mut b = Bounded::new(2);
        b.put("a".into(), 1);
        b.put("b".into(), 2);
        b.put("a".into(), 10);
        b.put("c".into(), 3);
        assert!(b.get("a").is_none(), "a is the oldest even though it was updated");
        assert_eq!(b.get("b"), Some(&2));
        assert_eq!(b.get("c"), Some(&3));
    }

    #[test]
    fn items_are_cleaned_up() {
        let e = json!({
            "id": "01ABCDEFGHJKMNPQRSTVWXYZ00", "name": "Pog\u{7}Champ", "animated": true,
            "host": { "url": "//cdn.7tv.app/emote/01ABCDEFGHJKMNPQRSTVWXYZ00", "files": [{ "name": "1x.webp" }, { "name": "2x.webp" }] }
        });
        let item = to_item(&e).unwrap();
        assert_eq!(item.image.url, "https://cdn.7tv.app/emote/01ABCDEFGHJKMNPQRSTVWXYZ00/2x.webp");
        assert_eq!(item.image.name, "PogChamp");
        assert!(item.animated);
        // A host that is not the 7TV CDN is replaced; an odd file name falls back to 2x.webp.
        let e = json!({ "id": "abc", "name": "x", "host": { "url": "//evil.example/emote/abc", "files": [{ "name": "../../x" }] } });
        assert_eq!(to_item(&e).unwrap().image.url, "https://cdn.7tv.app/emote/abc/2x.webp");
        assert!(to_item(&json!({ "id": "../x" })).is_none());
        assert!(to_item(&json!({ "name": "no id" })).is_none());
    }
}
