//! The on-disk copy of emote sets: `<dir>/<key>__<service>.json`, one flat JSON object per file.
//!
//! Every loaded list is kept, so after a restart (or while a provider is too slow to download
//! from) emotes work from the last known list. All functions here block; call them from
//! `spawn_blocking` or at construction.

use std::fs;
use std::path::{Path, PathBuf};

use streamchat_core::store::write_quickly;

use crate::map::EmoteMap;
use crate::sources::Service;

pub(crate) struct Disk {
    dir: PathBuf,
}

/// A set key made safe for a file name: everything but ASCII letters, digits, `_` and `-` becomes `_`.
fn file_stem(key: &str) -> String {
    key.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect()
}

impl Disk {
    pub(crate) fn new(dir: impl Into<PathBuf>) -> Disk {
        Disk { dir: dir.into() }
    }

    fn set_file(&self, key: &str, service: Service) -> PathBuf {
        self.dir.join(format!("{}__{}.json", file_stem(key), service.name()))
    }

    fn profile_file(&self, user: &str) -> PathBuf {
        self.dir.join(format!("stv-user_{}.json", file_stem(user)))
    }

    pub(crate) fn read_set(&self, key: &str, service: Service) -> Option<EmoteMap> {
        EmoteMap::from_json(&fs::read(self.set_file(key, service)).ok()?)
    }

    pub(crate) fn write_set(&self, key: &str, service: Service, map: &EmoteMap) {
        write_logged(&self.set_file(key, service), map.to_json().as_bytes());
    }

    pub(crate) fn remove_set(&self, key: &str, service: Service) {
        let _ = fs::remove_file(self.set_file(key, service));
    }

    /// The emote set last found for a 7TV profile.
    pub(crate) fn read_profile_set(&self, user: &str) -> Option<String> {
        let bytes = fs::read(self.profile_file(user)).ok()?;
        let v: serde_json::Value =
            serde_json::from_slice(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes)).ok()?;
        v.get("set").and_then(|s| s.as_str()).map(str::to_string)
    }

    pub(crate) fn write_profile_set(&self, user: &str, set: &str) {
        let body = serde_json::json!({ "set": set }).to_string();
        write_logged(&self.profile_file(user), body.as_bytes());
    }
}

fn write_logged(path: &Path, bytes: &[u8]) {
    if let Err(e) = write_quickly(path, bytes) {
        log::warn!(target: "emotes", "could not save {}: {e}", path.display());
    }
}

/// Reads the learned YouTube emoji.
pub(crate) fn read_youtube(path: &Path) -> Option<EmoteMap> {
    EmoteMap::from_json(&fs::read(path).ok()?)
}

pub(crate) fn write_youtube(path: &Path, map: &EmoteMap) {
    write_logged(path, map.to_json().as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_follow_the_set_key() {
        let d = Disk::new("x");
        assert_eq!(d.set_file("stv-set:01ABC", Service::Stv), Path::new("x").join("stv-set_01ABC__stv.json"));
        assert_eq!(d.set_file("twitch:123", Service::Bttv), Path::new("x").join("twitch_123__bttv.json"));
        assert_eq!(d.set_file("../../evil", Service::Ffz), Path::new("x").join("______evil__ffz.json"));
    }
}
