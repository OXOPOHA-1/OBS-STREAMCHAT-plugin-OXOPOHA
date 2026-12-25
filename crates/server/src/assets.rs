//! The pages, compiled into the binary.
//!
//! Release builds embed everything under `web/` (except `web/dev`); debug builds read the files
//! from disk on every request, so a page can be edited and reloaded without rebuilding.

use std::borrow::Cow;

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
        "ttf" => "font/ttf",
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

/// Whether the page has the colours of the interface, which the person chooses (`web/js/theme.js`).
pub fn is_themed(file: &str) -> bool {
    matches!(file, "dock.html" | "settings.html")
}

/// Loads a file. HTML pages get what they have to know before anything of them is seen as `<meta>` tags: names and
/// contents.
pub fn load(file: &str, metas: &[(&str, &str)]) -> Option<Asset> {
    let found = Web::get(file)?;
    let mime = mime(file);
    let mut bytes = found.data.into_owned();
    let mut tag = hex(&found.metadata.sha256_hash()[..8]);
    if file.ends_with(".html") {
        let text = String::from_utf8_lossy(&bytes);
        let mut head = "<head>".to_string();
        for (name, content) in metas {
            head += &format!("\n<meta name=\"{name}\" content=\"{}\">", attribute(content));
        }
        bytes = text.replacen("<head>", &head, 1).into_bytes();
        tag = format!("{tag}-{}", &hex(&Sha256::digest(&head))[..16]);
    }
    Some(Asset { bytes, mime, tag })
}

/// The font files the plugin brings along: the chat on stream is written with them, and the pages too (`web/css/fonts.css`).
pub fn fonts() -> Vec<Cow<'static, [u8]>> {
    let mut names: Vec<_> = Web::iter().filter(|name| name.ends_with(".ttf")).collect();
    names.sort();
    names.iter().filter_map(|name| Web::get(name)).map(|file| file.data).collect()
}

/// For between two double quotes in a page.
fn attribute(text: &str) -> String {
    text.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;")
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

    #[test]
    fn pages_begin_with_what_they_have_to_know() {
        let page = |theme: &str| load("dock.html", &[("lang", "ru"), ("theme", theme)]).unwrap();
        let (dark, hostile) = (page(r#"{"theme":"dark"}"#), page(r#"{"theme":"\"><script>"}"#));
        let text = String::from_utf8(dark.bytes).unwrap();
        assert!(text.contains(r#"<meta name="theme" content="{&quot;theme&quot;:&quot;dark&quot;}">"#), "{text}");
        assert!(text.find(r#"name="theme""#) < text.find("/js/theme.js"), "the page asks for it there");
        assert!(!String::from_utf8(hostile.bytes).unwrap().contains(r#""><script>"#));
        // Another theme is another page: a browser must not take the one it has kept.
        assert_ne!(dark.tag, hostile.tag);
        assert_eq!(dark.tag, page(r#"{"theme":"dark"}"#).tag);
        assert!(load("js/theme.js", &[("lang", "ru")]).unwrap().bytes.starts_with(b"//"));
    }
}
