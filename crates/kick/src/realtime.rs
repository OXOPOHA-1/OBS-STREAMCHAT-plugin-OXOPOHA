//! Which Pusher application Kick's chat runs on, so that a key change heals itself.
//!
//! Kick's site asks `POST https://web.kick.com/api/v1/realtime/connection` which live transport
//! to use. Asked for Pusher only, the answer names the public Pusher app key and cluster:
//! `{"data":{"connections":[{"provider":"pusher","credentials":{"app_key":"…","cluster":"us2"}}]}}`.
//! Nothing else is ever asked for (no other provider, no `/realtime/auth/*`): public Pusher
//! channels need no token.
//!
//! The key is looked up when a connector starts and after Kick rejects the key in use (Pusher
//! error 4001, "App key … not in this cluster"), at most once per 10 minutes per store, whatever
//! the outcome. The last good answer is kept in the store document `kick-realtime`; without one
//! the built-in key is used.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::sync::Mutex;
use std::time::Duration;

use serde_json::{Value, json};
use streamchat_core::net::{Http, Request};
use streamchat_core::store::Store;

pub const DISCOVERY_URL: &str = "https://web.kick.com/api/v1/realtime/connection";
/// Store document with the last good key: `{"appKey", "cluster", "at", "triedAt"}`.
pub const STORE_DOC: &str = "kick-realtime";
/// At most one lookup per this time (ms), successful or not.
pub const RETRY_MS: u64 = 10 * 60 * 1000;
const TIMEOUT: Duration = Duration::from_secs(15);

/// A Pusher application: its public key and cluster.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PusherApp {
    pub key: String,
    pub cluster: String,
}

impl PusherApp {
    /// The key Kick's site used when this was written (December 2026).
    pub fn builtin() -> PusherApp {
        PusherApp { key: "34bf7a0ff419a2a775b9".into(), cluster: "us2".into() }
    }

    /// Accepts only a plausible key (16–40 hex digits) and cluster (2–12 of `a-z0-9`): both end
    /// up in a URL.
    pub fn new(key: &str, cluster: &str) -> Option<PusherApp> {
        let key_ok = (16..=40).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_hexdigit());
        let cluster_ok =
            (2..=12).contains(&cluster.len()) && cluster.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
        (key_ok && cluster_ok).then(|| PusherApp { key: key.into(), cluster: cluster.into() })
    }

    pub fn host(&self) -> String {
        format!("ws-{}.pusher.com", self.cluster)
    }

    pub fn url(&self) -> String {
        format!("wss://{}/app/{}?protocol=7&client=js&version=8.4.0&flash=false", self.host(), self.key)
    }
}

/// The Pusher entry of the answer, if it has a valid one. Other providers are ignored.
pub fn parse_answer(v: &Value) -> Option<PusherApp> {
    v.get("data")?.get("connections")?.as_array()?.iter().find_map(|c| {
        if c.get("provider").and_then(Value::as_str) != Some("pusher") {
            return None;
        }
        let creds = c.get("credentials")?;
        PusherApp::new(creds.get("app_key")?.as_str()?, creds.get("cluster")?.as_str()?)
    })
}

/// The app to connect to: the last good answer, else the built-in key.
pub fn current(store: &dyn Store) -> PusherApp {
    store
        .load(STORE_DOC)
        .and_then(|d| PusherApp::new(d.get("appKey")?.as_str()?, d.get("cluster")?.as_str()?))
        .unwrap_or_else(PusherApp::builtin)
}

/// Serializes read-modify-write of the store document between connectors.
static DOC_LOCK: Mutex<()> = Mutex::new(());

fn update_doc(store: &dyn Store, change: impl FnOnce(&mut serde_json::Map<String, Value>)) {
    let mut doc = store.load(STORE_DOC).filter(Value::is_object).unwrap_or_else(|| json!({}));
    if let Some(map) = doc.as_object_mut() {
        change(map);
    }
    store.save(STORE_DOC, &doc);
}

/// Takes the right to look the key up now: `false` if anyone did within [`RETRY_MS`].
fn claim_attempt(store: &dyn Store, now_ms: u64) -> bool {
    let _guard = DOC_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let tried = store.load(STORE_DOC).and_then(|d| d.get("triedAt")?.as_u64());
    if tried.is_some_and(|t| now_ms.saturating_sub(t) < RETRY_MS) {
        return false;
    }
    update_doc(store, |m| {
        m.insert("triedAt".into(), json!(now_ms));
    });
    true
}

/// A random version 4 UUID: Kick's site sends one per client. Not security relevant.
fn uuid_v4() -> String {
    let half = || {
        let mut h = RandomState::new().build_hasher();
        h.write_u64(0);
        h.finish()
    };
    let (a, b) = (half(), half());
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&a.to_le_bytes());
    bytes[8..].copy_from_slice(&b.to_le_bytes());
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..])
}

/// Asks Kick once which Pusher app to use.
pub async fn ask(http: &dyn Http) -> Result<PusherApp, String> {
    let body = json!({
        "client": { "id": uuid_v4(), "type": "web" },
        "capabilities": { "accepted_providers": [{ "provider": "pusher" }] },
    });
    let req = Request::post_json(DISCOVERY_URL, &body).header("Accept", "application/json").timeout(TIMEOUT);
    let res = http.send(req).await.map_err(|e| e.to_string())?;
    if !res.ok() {
        return Err(format!("HTTP {}", res.status));
    }
    let body = res.body.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&res.body);
    serde_json::from_slice::<Value>(body)
        .ok()
        .as_ref()
        .and_then(parse_answer)
        .ok_or_else(|| "no Pusher app in the answer".to_string())
}

/// Looks the key up unless that was done within [`RETRY_MS`]; a good answer is stored.
/// Returns the app to use now (looked up, stored or built in).
pub async fn refresh(http: &dyn Http, store: &dyn Store, now_ms: u64) -> PusherApp {
    if !claim_attempt(store, now_ms) {
        return current(store);
    }
    match ask(http).await {
        Ok(app) => {
            let _guard = DOC_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            update_doc(store, |m| {
                m.insert("appKey".into(), json!(app.key));
                m.insert("cluster".into(), json!(app.cluster));
                m.insert("at".into(), json!(now_ms));
            });
            log::info!(target: "kick", "chat server: {} (key {})", app.host(), app.key);
            app
        }
        Err(e) => {
            let app = current(store);
            log::info!(target: "kick", "could not ask Kick for its chat server ({e}); using {} (key {})", app.host(), app.key);
            app
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_are_validated_and_built_into_urls() {
        let app = PusherApp::builtin();
        assert_eq!(
            app.url(),
            "wss://ws-us2.pusher.com/app/34bf7a0ff419a2a775b9?protocol=7&client=js&version=8.4.0&flash=false"
        );
        assert_eq!(PusherApp::new("34bf7a0ff419a2a775b9", "us2"), Some(app));
        assert_eq!(
            PusherApp::new("ABCDEF0123456789", "eu"),
            Some(PusherApp { key: "ABCDEF0123456789".into(), cluster: "eu".into() })
        );
        for (key, cluster) in [
            ("34bf7a0ff419a2a7", "u"),
            ("34bf7a0ff419a2a", "us2"),
            (&"a".repeat(41) as &str, "us2"),
            ("34bf7a0ff419a2a775bg", "us2"),
            ("34bf7a0ff419a2a775b9", "US2"),
            ("34bf7a0ff419a2a775b9", "us2.evil.com/x"),
            ("34bf7a0ff419a2a775b9", "abcdefghijklm"),
        ] {
            assert_eq!(PusherApp::new(key, cluster), None, "{key} {cluster}");
        }
    }

    #[test]
    fn uuids_are_version_4() {
        let (a, b) = (uuid_v4(), uuid_v4());
        assert_ne!(a, b);
        let parts: Vec<&str> = a.split('-').collect();
        assert_eq!(parts.iter().map(|p| p.len()).collect::<Vec<_>>(), [8, 4, 4, 4, 12]);
        assert!(parts[2].starts_with('4'));
        assert!(matches!(parts[3].as_bytes()[0], b'8' | b'9' | b'a' | b'b'));
    }
}
