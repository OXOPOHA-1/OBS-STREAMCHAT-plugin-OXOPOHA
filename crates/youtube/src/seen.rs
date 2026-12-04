//! Which chat items have been shown, per broadcast.
//!
//! The first answer YouTube gives after connecting to a chat is its recent history, and that
//! history also holds whatever arrived while the chat was reconnecting (a crash, an update, a
//! stream found again). Remembering what was shown, and keeping that on disk for a short while,
//! lets the reader show exactly the missed part: nothing twice, nothing lost.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value, json};

/// At most this many broadcasts are remembered; the least recently used one is forgotten first.
const MAX_VIDEOS: usize = 40;
/// Ids kept per broadcast: trimmed to [`IDS_KEEP`] once [`IDS_MAX`] is exceeded.
const IDS_MAX: usize = 400;
const IDS_KEEP: usize = 300;
/// Entries on disk older than this are not loaded.
const DISK_MAX_AGE_MS: u64 = 12 * 3_600_000;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Entry {
    /// The newest shown item, on YouTube's clock (ms).
    pub ts: i64,
    pub ids: Vec<String>,
    /// When the chat was last read (local clock, ms).
    pub at: u64,
    /// Loaded from disk and not used since.
    pub disk: bool,
    /// Recency of use, for picking the entry to forget.
    used: u64,
}

#[derive(Default)]
pub(crate) struct SeenBook {
    entries: HashMap<String, Entry>,
    uses: u64,
}

impl SeenBook {
    /// Reads the saved form, `{ "<videoId>": { "ts": …, "ids": […], "at": … } }`, keeping entries
    /// younger than 12 hours.
    pub fn from_json(v: &Value, now: u64) -> SeenBook {
        let mut book = SeenBook::default();
        let Some(map) = v.as_object() else { return book };
        for (id, e) in map {
            let (Some(ts), Some(ids)) = (e.get("ts").and_then(Value::as_f64), e.get("ids").and_then(Value::as_array))
            else {
                continue;
            };
            let at = e.get("at").and_then(Value::as_f64).filter(|a| *a > 0.0).unwrap_or(0.0) as u64;
            if now.saturating_sub(at) >= DISK_MAX_AGE_MS {
                continue;
            }
            let ids: Vec<String> = ids.iter().filter_map(|x| x.as_str().map(String::from)).collect();
            let ids = ids[ids.len().saturating_sub(IDS_KEEP)..].to_vec();
            book.uses += 1;
            book.entries.insert(id.clone(), Entry { ts: ts as i64, ids, at, disk: true, used: book.uses });
        }
        book
    }

    pub fn to_json(&self) -> Value {
        let map: Map<String, Value> =
            self.entries.iter().map(|(id, e)| (id.clone(), json!({ "ts": e.ts, "ids": e.ids, "at": e.at }))).collect();
        Value::Object(map)
    }

    pub fn get(&self, video: &str) -> Option<&Entry> {
        self.entries.get(video)
    }

    /// The entry of `video`, created if needed and marked as used now. When the book is over its
    /// size, the least recently read broadcast that is not being read (`reading`) is forgotten.
    fn entry(&mut self, video: &str, reading: &HashSet<String>) -> &mut Entry {
        self.uses += 1;
        let uses = self.uses;
        self.entries
            .entry(video.to_string())
            .or_insert_with(|| Entry { ts: 0, ids: Vec::new(), at: 0, disk: false, used: 0 })
            .used = uses;
        if self.entries.len() > MAX_VIDEOS {
            let oldest = self
                .entries
                .iter()
                .filter(|(id, _)| id.as_str() != video && !reading.contains(*id))
                .min_by_key(|(_, e)| (e.at, e.used))
                .map(|(id, _)| id.clone());
            if let Some(id) = oldest {
                self.entries.remove(&id);
            }
        }
        let e = self.entries.entry(video.to_string()).or_insert_with(|| Entry {
            ts: 0,
            ids: Vec::new(),
            at: 0,
            disk: false,
            used: uses,
        });
        e.disk = false;
        e
    }

    /// An item was shown (or deliberately skipped): remember its id and time.
    pub fn mark(&mut self, video: &str, ts: i64, id: &str, now: u64, reading: &HashSet<String>) {
        let e = self.entry(video, reading);
        if ts > e.ts {
            e.ts = ts;
        }
        e.ids.push(id.to_string());
        if e.ids.len() > IDS_MAX {
            e.ids.drain(..e.ids.len() - IDS_KEEP);
        }
        e.at = now;
    }

    /// The chat answered (even with nothing new): its history is still worth keeping.
    pub fn touch(&mut self, video: &str, now: u64, reading: &HashSet<String>) {
        self.entry(video, reading).at = now;
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_recent_entries_only_and_caps_ids() {
        let now = 100 * 3_600_000;
        let many: Vec<String> = (0..350).map(|i| format!("yt:{i}")).collect();
        let saved = json!({
            "fresh": { "ts": 5, "ids": many, "at": now - 1000 },
            "old": { "ts": 5, "ids": [], "at": now - DISK_MAX_AGE_MS },
            "broken": { "ts": "x", "ids": [] },
            "mixed": { "ts": 1, "ids": ["a", 2, null, "b"], "at": now },
        });
        let book = SeenBook::from_json(&saved, now);
        assert_eq!(book.len(), 2);
        let fresh = book.get("fresh").unwrap();
        assert!(fresh.disk);
        assert_eq!(fresh.ids.len(), 300);
        assert_eq!(fresh.ids[0], "yt:50");
        assert_eq!(book.get("mixed").unwrap().ids, ["a", "b"]);
        let back = SeenBook::from_json(&book.to_json(), now);
        assert_eq!(back.get("fresh").unwrap().ids, fresh.ids);
    }

    #[test]
    fn ids_are_trimmed_and_time_only_grows() {
        let mut book = SeenBook::default();
        let none = HashSet::new();
        for i in 0..401 {
            book.mark("v", i, &format!("yt:{i}"), 7, &none);
        }
        book.mark("v", 3, "yt:late", 8, &none);
        let e = book.get("v").unwrap();
        assert_eq!(e.ids.len(), 301);
        assert_eq!(e.ids[0], "yt:101");
        assert_eq!(e.ts, 400);
        assert_eq!(e.at, 8);
        assert!(!e.disk);
    }

    #[test]
    fn the_least_recently_read_broadcast_is_forgotten_but_never_one_being_read() {
        let mut book = SeenBook::default();
        let reading: HashSet<String> = ["v0".to_string()].into();
        for i in 0..MAX_VIDEOS {
            book.touch(&format!("v{i}"), i as u64, &reading);
        }
        assert_eq!(book.len(), MAX_VIDEOS);
        book.touch("new", 1000, &reading);
        assert_eq!(book.len(), MAX_VIDEOS);
        assert!(book.get("v0").is_some(), "being read");
        assert!(book.get("v1").is_none(), "oldest of the rest");
        assert!(book.get("new").is_some());
    }
}
