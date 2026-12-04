//! The pages, compiled into the binary.
//!
//! Release builds embed everything under `web/` (except `web/dev`); debug builds read the files
//! from disk on every request, so a page can be edited and reloaded without rebuilding.

use rust_embed::RustEmbed;
use sha2::{Digest, Sha256};

#[derive(RustEmbed)]
#[folder = "../../web"]
#[exclude = "dev/*"]
#[exclude = "*.md"]
struct Web;

/// A file ready to send.
pub struct Asset {
    pub bytes: Vec<u8>,
    pub mime: &'static str,
    /// Changes whenever the content changes; used as the ETag.
    pub tag: String,
}

fn mime(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Maps a request path to a file name: the three pages have short addresses.
pub fn resolve(path: &str) -> Option<String> {
    let path = path.trim_start_matches('/');
    let file = match path {
        "" | "settings" => "settings.html",
        "overlay" => "overlay.html",
        "dock" => "dock.html",
        other => other,
    };
    // Only plain relative names: no parent folders, no drive letters, no backslashes.
    let safe = !file.is_empty()
        && !file.starts_with("dev/")
        && file.split('/').all(|part| !part.is_empty() && part != "." && part != "..")
        && !file.contains(['\\', ':']);
    safe.then(|| file.to_string())
}

/// Loads a file. HTML pages get two `<meta>` tags telling the page which build and language it runs.
pub fn load(file: &str, build: &str, lang: &str) -> Option<Asset> {
    let found = Web::get(file)?;
    let mime = mime(file);
    let mut bytes = found.data.into_owned();
    let mut tag = hex(&found.metadata.sha256_hash()[..8]);
    if file.ends_with(".html") {
        let text = String::from_utf8_lossy(&bytes);
        let meta =
            format!("<head>\n<meta name=\"build\" content=\"{build}\">\n<meta name=\"lang\" content=\"{lang}\">");
        bytes = text.replacen("<head>", &meta, 1).into_bytes();
        tag = format!("{tag}-{build}-{lang}");
    }
    Some(Asset { bytes, mime, tag })
}

/// An id that changes whenever any page file changes: pages compare it with their own and reload.
pub fn build_id(version: &str) -> String {
    let mut names: Vec<String> = Web::iter().map(|n| n.to_string()).collect();
    names.sort();
    let mut all = Sha256::new();
    for name in &names {
        if let Some(f) = Web::get(name) {
            all.update(name.as_bytes());
            all.update([0]);
            all.update(f.metadata.sha256_hash());
        }
    }
    format!("{version}-{}", &hex(&all.finalize())[..10])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_cannot_leave_the_folder() {
        assert_eq!(resolve("/overlay").as_deref(), Some("overlay.html"));
        assert_eq!(resolve("/").as_deref(), Some("settings.html"));
        assert_eq!(resolve("/js/api.js").as_deref(), Some("js/api.js"));
        for bad in ["/../Cargo.toml", "/js/../../x", "/dev/mock-server.mjs", "/C:/x", "/a\\b", "/js//x"] {
            assert!(resolve(bad).is_none(), "{bad}");
        }
        assert_eq!(mime("a/b.css"), "text/css; charset=utf-8");
        assert!(build_id("1.0").starts_with("1.0-"));
    }
}
