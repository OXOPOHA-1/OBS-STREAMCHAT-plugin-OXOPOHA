//! Small JSON files in the data folder: caches and state that should survive a restart.
//!
//! Writes are atomic (temporary file + rename), so a crash never leaves half a file.

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use parking_lot::Mutex;
use serde_json::Value;

/// Named JSON documents. Names are simple file names without extension (`cache`, `yt-seen`).
pub trait Store: Send + Sync + 'static {
    fn load(&self, name: &str) -> Option<Value>;
    fn save(&self, name: &str, value: &Value);
    fn remove(&self, name: &str);
}

/// Writes `bytes` to `path` so that readers see either the old file or the complete new one.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write(path, bytes, true)
}

/// The same for what can be had again. It is not waited for until the disk has it, which takes seconds on a busy one: a
/// power cut may leave an empty file.
pub fn write_quickly(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write(path, bytes, false)
}

fn write(path: &Path, bytes: &[u8], surely: bool) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    // A name of its own for every write: two writers of one file must not share a temporary file.
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = path.with_extension(format!("tmp{}-{n}", std::process::id()));
    let result = (|| {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        if surely {
            f.sync_all()?;
        }
        drop(f);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// A [`Store`] backed by `<dir>/<name>.json`.
pub struct FileStore {
    dir: PathBuf,
}

impl FileStore {
    pub fn new(dir: impl Into<PathBuf>) -> FileStore {
        FileStore { dir: dir.into() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn path(&self, name: &str) -> Option<PathBuf> {
        let ok = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        ok.then(|| self.dir.join(format!("{name}.json")))
    }
}

impl Store for FileStore {
    fn load(&self, name: &str) -> Option<Value> {
        let bytes = fs::read(self.path(name)?).ok()?;
        // Tolerate a UTF-8 byte-order mark left by an editor.
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
        serde_json::from_slice(bytes).ok()
    }

    fn save(&self, name: &str, value: &Value) {
        let Some(path) = self.path(name) else { return };
        let Ok(bytes) = serde_json::to_vec(value) else { return };
        if let Err(e) = write_quickly(&path, &bytes) {
            log::warn!(target: "store", "could not save {}: {e}", path.display());
        }
    }

    fn remove(&self, name: &str) {
        if let Some(path) = self.path(name) {
            let _ = fs::remove_file(path);
        }
    }
}

/// A [`Store`] that lives in memory. For tests.
#[derive(Default)]
pub struct MemStore(Mutex<HashMap<String, Value>>);

impl MemStore {
    pub fn new() -> MemStore {
        MemStore::default()
    }
}

impl Store for MemStore {
    fn load(&self, name: &str) -> Option<Value> {
        self.0.lock().get(name).cloned()
    }

    fn save(&self, name: &str, value: &Value) {
        self.0.lock().insert(name.to_string(), value.clone());
    }

    fn remove(&self, name: &str) {
        self.0.lock().remove(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn file_store_round_trip_in_a_non_ascii_folder() {
        let dir = std::env::temp_dir().join(format!("streamchat-store-тест-{}", std::process::id()));
        let store = FileStore::new(&dir);
        assert!(store.load("cache").is_none());
        store.save("cache", &json!({ "a": 1 }));
        store.save("cache", &json!({ "a": 2 }));
        assert_eq!(store.load("cache"), Some(json!({ "a": 2 })));
        // Names cannot escape the folder.
        store.save("../evil", &json!(1));
        assert!(!dir.parent().unwrap().join("evil.json").exists());
        store.remove("cache");
        assert!(store.load("cache").is_none());
        fs::remove_dir_all(&dir).unwrap();
    }
}
