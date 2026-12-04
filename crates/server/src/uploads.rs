//! Images uploaded for replacement rules: `POST /api/upload` and `GET /img/<name>`.
//!
//! An upload is stored under a name derived from its content (`<16 hex of sha1>.<ext>`), so the
//! same picture uploaded twice is kept once, and a name can never point outside the images folder.
//! The type is decided by the file's first bytes, never by what the browser claims: the images are
//! served back to OBS, and a disguised SVG or HTML file must not get through.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_LENGTH, CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde_json::json;
use sha1::{Digest, Sha1};
use streamchat_core::store::write_atomic;
use streamchat_core::t;

use crate::app::Shared;
use crate::http::{fail, ok};

/// The largest image accepted, in bytes.
pub const UPLOAD_MAX: usize = 5 * 1024 * 1024;

/// Declared types accepted for an upload (the content is checked separately).
const UPLOAD_TYPES: [&str; 6] = ["image/png", "image/jpeg", "image/jpg", "image/pjpeg", "image/gif", "image/webp"];

/// The routes of this module, merged into the main router.
pub fn routes() -> Router<Arc<Shared>> {
    Router::new().route("/api/upload", post(upload)).route("/img/{name}", get(image))
}

/// The image format of `bytes` judged by its signature: `png`, `jpg`, `gif` or `webp`.
pub fn sniff(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some("png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("gif")
    } else if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP".as_slice()) {
        Some("webp")
    } else {
        None
    }
}

/// Whether `name` is the name of a stored image: 16 lowercase hex digits and a known extension.
pub fn is_image_name(name: &str) -> bool {
    let Some((stem, ext)) = name.split_once('.') else { return false };
    stem.len() == 16
        && stem.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && matches!(ext, "png" | "jpg" | "gif" | "webp")
}

/// The MIME type served for a stored image's extension.
fn mime_of(ext: &str) -> &'static str {
    match ext {
        "png" => "image/png",
        "jpg" => "image/jpeg",
        "gif" => "image/gif",
        _ => "image/webp",
    }
}

/// The stored name for this content: the first 16 hex digits of its SHA-1 and the extension.
pub(crate) fn content_name(bytes: &[u8], ext: &str) -> String {
    let digest = Sha1::digest(bytes);
    let hex: String = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
    format!("{hex}.{ext}")
}

/// Reads a request body of at most `limit` bytes. A body declared larger is refused before any
/// of it is read, so the person learns at once that the file is too large.
pub(crate) async fn read_body(headers: &HeaderMap, body: Body, limit: usize) -> Option<axum::body::Bytes> {
    let declared = headers.get(CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok());
    if declared.is_some_and(|n| n > limit as u64) {
        return None;
    }
    to_bytes(body, limit).await.ok()
}

/// The name shown for an upload: the original file name without folders, extension, control
/// characters and characters that could break HTML; at most 60 characters.
fn display_name(original: &str) -> String {
    let base = original.rsplit(['/', '\\']).next().unwrap_or("");
    let base = match base.rsplit_once('.') {
        Some((stem, ext)) if (1..=5).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphanumeric()) => stem,
        _ => base,
    };
    let cleaned: String = base.chars().filter(|c| !c.is_control() && !matches!(c, '<' | '>' | '"')).collect();
    let name: String = cleaned.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect();
    if name.is_empty() { t!("Upload.DefaultName") } else { name }
}

/// Stores `bytes` as `<dir>/<name>` unless a file with that name is already there.
pub(crate) fn store_image(dir: &std::path::Path, name: &str, bytes: &[u8]) -> std::io::Result<bool> {
    let path = dir.join(name);
    if path.exists() {
        return Ok(false);
    }
    write_atomic(&path, bytes).map(|()| true)
}

async fn upload(
    State(shared): State<Arc<Shared>>,
    query: Result<Query<HashMap<String, String>>, QueryRejection>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let declared = headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if declared.contains("svg") {
        return fail(t!("Upload.Err.Svg"));
    }
    if !UPLOAD_TYPES.contains(&declared.as_str()) {
        return fail(t!("Upload.Err.Type"));
    }
    let Some(bytes) = read_body(&headers, body, UPLOAD_MAX).await else { return fail(t!("Upload.Err.TooBig")) };
    let Some(ext) = sniff(&bytes) else { return fail(t!("Upload.Err.NotImage")) };
    let name = content_name(&bytes, ext);
    let original = query.ok().and_then(|Query(q)| q.get("name").cloned()).unwrap_or_default();

    let dir: PathBuf = shared.paths.images.clone();
    let file = name.clone();
    let stored = tokio::task::spawn_blocking(move || store_image(&dir, &file, &bytes).map(|new| (new, bytes.len())));
    match stored.await {
        Ok(Ok((new, size))) => {
            if new {
                log::info!(target: "app", "image uploaded: {name} ({} KiB)", size.div_ceil(1024));
            }
            ok(
                json!({ "image": { "url": format!("/img/{name}"), "name": display_name(&original), "source": "upload" } }),
            )
        }
        Ok(Err(e)) => {
            log::warn!(target: "app", "could not store the uploaded image {name}: {e}");
            fail(t!("Upload.Err.Write"))
        }
        Err(_) => fail(t!("Upload.Err.Write")),
    }
}

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, "Not found").into_response()
}

async fn image(State(shared): State<Arc<Shared>>, Path(name): Path<String>) -> Response {
    if !is_image_name(&name) {
        return not_found();
    }
    let path = shared.paths.images.join(&name);
    let Ok(Ok(bytes)) = tokio::task::spawn_blocking(move || std::fs::read(path)).await else {
        return not_found();
    };
    let ext = name.rsplit('.').next().unwrap_or("");
    let mut res = bytes.into_response();
    let h = res.headers_mut();
    h.insert(CONTENT_TYPE, HeaderValue::from_static(mime_of(ext)));
    h.insert(CACHE_CONTROL, HeaderValue::from_static("max-age=86400"));
    h.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signatures() {
        assert_eq!(sniff(b"\x89PNG\r\n\x1a\nrest"), Some("png"));
        assert_eq!(sniff(b"\xFF\xD8\xFF\xE0"), Some("jpg"));
        assert_eq!(sniff(b"GIF87a.."), Some("gif"));
        assert_eq!(sniff(b"GIF89a.."), Some("gif"));
        assert_eq!(sniff(b"RIFF\0\0\0\0WEBPVP8 "), Some("webp"));
        assert_eq!(sniff(b"RIFF\0\0\0\0WAVE"), None);
        assert_eq!(sniff(b"<svg xmlns="), None);
        assert_eq!(sniff(b""), None);
    }

    #[test]
    fn names() {
        assert!(is_image_name("0123456789abcdef.png"));
        assert!(is_image_name("0123456789abcdef.webp"));
        assert!(!is_image_name("0123456789ABCDEF.png"));
        assert!(!is_image_name("0123456789abcdef.svg"));
        assert!(!is_image_name("0123456789abcde.png"));
        assert!(!is_image_name("../0123456789abcd.png"));
        assert!(!is_image_name("0123456789abcdef.png.png"));
        assert_eq!(content_name(b"abc", "png"), "a9993e364706816a.png");
    }

    #[test]
    fn display_names() {
        assert_eq!(display_name("C:\\Users\\Я\\Мой  кот.PNG"), "Мой кот");
        assert_eq!(display_name("dir/<b>\"x\".gif"), "bx");
        assert_eq!(display_name("archive.tar.gz"), "archive.tar");
        assert_eq!(display_name(&"x".repeat(100)).chars().count(), 60);
    }
}
