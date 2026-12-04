//! The cache directory: `<sha1 of url>.<ext>` for real images, `<sha1>-lite.<ext>` for stand-ins.
//!
//! Every function here does blocking file IO and is meant to run on the blocking thread pool.
//! Nothing in the directory is trusted: names that do not fit the scheme are left alone, broken
//! files are dropped when read, and a failed write leaves no partial file behind.

use std::collections::HashSet;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, UNIX_EPOCH};

use sha1::{Digest, Sha1};

use crate::kind::Kind;

/// Suffix of a stand-in's key.
pub(crate) const LITE: &str = "-lite";

/// What the index knows about one file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DiskEntry {
    pub file: String,
    pub size: u64,
    pub kind: Kind,
    /// When the image was last needed (ms since the epoch); kept in the file's mtime too.
    pub used_ms: u64,
}

/// The cache key of a URL: lower-case hex SHA-1 of its text.
pub(crate) fn key_of(url: &str) -> String {
    let digest = Sha1::digest(url.as_bytes());
    let mut hex = String::with_capacity(40);
    for b in digest.iter() {
        hex.push(char::from_digit(u32::from(b >> 4), 16).unwrap_or('0'));
        hex.push(char::from_digit(u32::from(b & 0xf), 16).unwrap_or('0'));
    }
    hex
}

pub(crate) fn file_name(key: &str, kind: Kind) -> String {
    format!("{key}.{}", kind.ext())
}

/// Splits a cache file name into its key (with `-lite` if present) and format.
pub(crate) fn parse_name(name: &str) -> Option<(&str, Kind)> {
    let (key, ext) = name.rsplit_once('.')?;
    let kind = Kind::from_ext(ext)?;
    let hash = key.strip_suffix(LITE).unwrap_or(key);
    let valid = hash.len() == 40 && hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    valid.then_some((key, kind))
}

fn is_temp_name(name: &str) -> bool {
    name.ends_with(".tmp")
}

/// Lists the images already cached. Leftover temporary files are deleted, and so are extra files
/// for a key that is already listed. Files larger than `max_size` cannot be images the cache wrote;
/// they are left alone and never read.
pub(crate) fn scan(dir: &Path, max_size: u64) -> Vec<(String, DiskEntry)> {
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    let mut found: Vec<(String, DiskEntry)> = Vec::new();
    let mut keys: HashSet<String> = HashSet::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let path = entry.path();
        let Some((key, kind)) = parse_name(name) else {
            if is_temp_name(name) {
                remove(&path);
            }
            continue;
        };
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() || meta.len() > max_size {
            continue;
        }
        if !keys.insert(key.to_string()) {
            remove(&path);
            continue;
        }
        let used_ms =
            meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as u64);
        found.push((key.to_string(), DiskEntry { file: name.to_string(), size: meta.len(), kind, used_ms }));
    }
    found
}

/// Reads a cached file, refusing one larger than `max_size` without loading it.
pub(crate) fn read(path: &Path, max_size: u64) -> io::Result<Vec<u8>> {
    let mut file = fs::File::open(path)?;
    if file.metadata()?.len() > max_size {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "larger than any cached image"));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}
/// Sets the file's modification time, which records when it was last needed.
pub(crate) fn touch(path: &Path, ms: u64) {
    let when = UNIX_EPOCH + Duration::from_millis(ms);
    let result = fs::File::options().write(true).open(path).and_then(|f| f.set_modified(when));
    if let Err(e) = result {
        log::debug!(target: "pics", "cannot update the time of {}: {e}", path.display());
    }
}

/// Writes `dir/file` so that readers see either nothing or the complete file. The temporary
/// name is unique per write, so two writes of one file at once cannot corrupt each other.
pub(crate) fn write_atomic(dir: &Path, file: &str, bytes: &[u8]) -> io::Result<()> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    fs::create_dir_all(dir)?;
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp: PathBuf = dir.join(format!("{file}.{}-{seq}.tmp", std::process::id()));
    let result = (|| {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, dir.join(file))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

pub(crate) fn remove(path: &Path) {
    if let Err(e) = fs::remove_file(path)
        && e.kind() != io::ErrorKind::NotFound
    {
        log::debug!(target: "pics", "cannot delete {}: {e}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_names() {
        assert_eq!(key_of("abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
        let key = key_of("https://cdn.7tv.app/emote/A/1x.webp");
        let name = file_name(&key, Kind::Webp);
        assert_eq!(parse_name(&name), Some((key.as_str(), Kind::Webp)));
        let lite = file_name(&format!("{key}{LITE}"), Kind::Avif);
        assert_eq!(parse_name(&lite).map(|(k, _)| k.len()), Some(45));
        for bad in [
            "a9993e364706816aba3e25717850c26c9cd0d89d.svg",
            "A9993E364706816ABA3E25717850C26C9CD0D89D.png",
            "a9993e364706816aba3e25717850c26c9cd0d89.png",
            "a9993e364706816aba3e25717850c26c9cd0d89d-heavy.png",
            "a9993e364706816aba3e25717850c26c9cd0d89d.png.123-0.tmp",
            "notes.txt",
            ".png",
        ] {
            assert_eq!(parse_name(bad), None, "{bad}");
        }
    }
}
