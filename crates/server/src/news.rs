//! Whether a newer Stream Chat is out.
//!
//! Once a day GitHub is asked for the list of releases: one request that carries nothing but the
//! program's name and version. The day is counted from GitHub's last answer, which is kept in
//! `state/news.json`, so that starting OBS again does not ask again. A newer one is said in the
//! settings, with a dot on their button; the button there opens the page of the releases. Nothing
//! is downloaded: OBS must be closed to replace the plugin, and that is up to the streamer.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use streamchat_core::clock::{Clock, SystemClock};
use streamchat_core::net::{Http, HttpExt, NetError, Request};
use streamchat_core::store::write_quickly;

use crate::app::Shared;

const LIST: &str = "https://api.github.com/repos/OXOPOHA-1/OBS-STREAMCHAT-plugin-OXOPOHA/releases?per_page=20";
const OWN: &str = env!("CARGO_PKG_VERSION");
const EVERY_MS: u64 = 24 * 60 * 60 * 1000;
/// OBS has enough to do while it starts.
const AFTER_START: Duration = Duration::from_secs(40);
/// How often it is looked whether it is time: a computer may sleep for days.
const LOOK: Duration = Duration::from_secs(30 * 60);

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Known {
    /// When GitHub answered last, in milliseconds since 1970.
    asked: u64,
    /// The newest release then; empty: none that is newer.
    version: String,
}

pub struct News {
    file: PathBuf,
    known: Mutex<Known>,
    /// The switch was turned on.
    pub poke: tokio::sync::Notify,
}

impl News {
    pub fn new(file: PathBuf) -> News {
        let known = std::fs::read(&file).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
        News { file, known: Mutex::new(known), poke: tokio::sync::Notify::new() }
    }

    /// The version that is out, if it is newer than this one.
    pub fn version(&self) -> Option<String> {
        let known = self.known.lock();
        // The file may be from before an update.
        is_newer(&known.version, OWN).then(|| known.version.clone())
    }

    fn due(&self, now: u64) -> bool {
        let asked = self.known.lock().asked;
        // A clock that was set back must not silence it for years.
        now.abs_diff(asked) >= EVERY_MS
    }

    fn keep(&self, known: Known) {
        if let Err(e) = write_quickly(&self.file, &serde_json::to_vec(&known).unwrap_or_default()) {
            log::debug!(target: "app", "news.json was not written: {e}");
        }
        *self.known.lock() = known;
    }
}

/// Asks once a day for as long as the program runs.
pub async fn watch(shared: Arc<Shared>) {
    tokio::time::sleep(AFTER_START).await;
    loop {
        let now = SystemClock.now_ms();
        if shared.config.read(|c| c.update_news) && shared.news.due(now) {
            match ask(&shared.engine.net).await {
                Ok(version) => {
                    shared.news.keep(Known { asked: now, version: version.unwrap_or_default() });
                    shared.refresh_app_info(Some(json!({ "update": shared.update() })));
                }
                Err(e) => log::debug!(target: "app", "GitHub did not say which version is the newest: {e}"),
            }
        }
        tokio::select! {
            () = tokio::time::sleep(LOOK) => {}
            () = shared.news.poke.notified() => {}
        }
    }
}

async fn ask(net: &dyn Http) -> Result<Option<String>, NetError> {
    let request = Request::get(LIST)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", concat!("stream-chat/", env!("CARGO_PKG_VERSION")));
    Ok(newest(&net.get_json::<Value>(request).await?, OWN))
}

/// The newest release that is newer than `own`. Previews are only for those who have one.
fn newest(list: &Value, own: &str) -> Option<String> {
    let preview = own.contains('-');
    let mut found: Option<String> = None;
    for release in list.as_array()? {
        let is = |key: &str| release[key].as_bool().unwrap_or(false);
        let version = release["tag_name"].as_str().unwrap_or_default().trim_start_matches('v');
        let sound = version.len() <= 40
            && version.starts_with(|c: char| c.is_ascii_digit())
            && version.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'));
        if !sound || is("draft") || (!preview && (is("prerelease") || version.contains('-'))) {
            continue;
        }
        if is_newer(version, found.as_deref().unwrap_or(own)) {
            found = Some(version.to_owned());
        }
    }
    found
}

/// Whether version `a` comes after `b`: `2.0.0` after `2.0.0-beta.10`, and that after `2.0.0-beta.9`.
fn is_newer(a: &str, b: &str) -> bool {
    fn parts(version: &str) -> (Vec<u64>, bool, Vec<(u64, String)>) {
        let (numbers, before) = version.split_once('-').unwrap_or((version, ""));
        let numbers = numbers.split('.').map(|part| part.parse().unwrap_or(0)).collect();
        // Within a preview, numbers go by their value and words by the alphabet.
        let before = before
            .split('.')
            .map(|part| part.parse().map_or((0, part.to_owned()), |number: u64| (number, String::new())));
        (numbers, !version.contains('-'), before.collect())
    }
    !a.is_empty() && parts(a) > parts(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, prerelease: bool) -> Value {
        json!({ "tag_name": tag, "prerelease": prerelease, "draft": false })
    }

    #[test]
    fn the_newest_release_is_found_wherever_it_stands() {
        let list = json!([
            release("v2.0.0-beta.9", true), release("v2.0.0-beta.10", true), release("v1.9.0", false),
            { "tag_name": "v9.0.0", "draft": true }, release("nightly", false), { "name": "no tag" },
            release("v3.0.0\" onclick=\"", false),
        ]);
        assert_eq!(newest(&list, "2.0.0-beta.3").as_deref(), Some("2.0.0-beta.10"));
        assert_eq!(newest(&list, "2.0.0-beta.10"), None);
        // Who has a finished version hears of finished ones only.
        assert_eq!(newest(&list, "1.8.0").as_deref(), Some("1.9.0"));
        assert_eq!(newest(&list, "2.0.0"), None);
        for odd in [json!({ "message": "rate limit" }), json!([]), json!(null)] {
            assert_eq!(newest(&odd, "2.0.0"), None);
        }
    }

    #[test]
    fn it_is_asked_once_a_day_and_an_update_ends_the_news() {
        let folder = std::env::temp_dir().join(format!("streamchat-news-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("news.json");
        let news = News::new(file.clone());
        assert!(news.due(SystemClock.now_ms()) && news.version().is_none());
        news.keep(Known { asked: 5 * EVERY_MS, version: "99.0.0".into() });
        let again = News::new(file.clone());
        assert_eq!(again.version().as_deref(), Some("99.0.0"));
        assert!(!again.due(5 * EVERY_MS + 1000) && again.due(6 * EVERY_MS));
        assert!(again.due(EVERY_MS), "the clock was set back");
        again.keep(Known { asked: 0, version: OWN.into() });
        assert!(again.version().is_none(), "that is this one");
        std::fs::write(&file, "{ broken").unwrap();
        assert!(News::new(file).version().is_none());
        let _ = std::fs::remove_dir_all(&folder);
    }
}
