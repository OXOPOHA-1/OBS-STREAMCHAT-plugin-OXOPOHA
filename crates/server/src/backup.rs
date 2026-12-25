//! Settings copies: the dated list, restore, and the settings archive (save and load).
//!
//! The archive is a plain zip: `config.json` (without secrets or the port of this installation)
//! and `data/images/<name>` for every uploaded image the rules and the styles use. Version 1.x wrote
//! the same layout, so its archives load too. Loading treats the archive as hostile: only those two
//! kinds of entries are read, each with a size cap, so a crafted archive can neither escape the
//! images folder nor fill the memory or the disk. What belongs to this computer (the proxy, the
//! Twitch application) is never taken from an archive, and its styles load nothing from elsewhere.
//!
//! The browser inside OBS cannot download files, so the pages ask the engine to write them into its
//! `exports` folder, which is then opened. `GET /api/backup/export` stays for ordinary browsers.

use std::collections::BTreeSet;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::HeaderMap;
use axum::http::header::CONTENT_TYPE;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde_json::{Map, Value, json};
use streamchat_core::store::write_atomic;
use streamchat_core::t;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::app::{CONFIG_STATUS, Shared};
use crate::config::{self, Config, ConfigStore, Parsed, TWITCH_CLIENT_ID_KEY};
use crate::diag::local_time::LocalTime;
use crate::http::{body_object, download, fail, ok};
use crate::proxy;
use crate::styles;
use crate::uploads::{UPLOAD_MAX, is_image_name, read_body, sniff, store_image};

/// How archives are called: `<this>-<date and time>.zip`.
const ARCHIVE_STEM: &str = "stream-chat-settings";
/// The largest archive accepted, and the most image data one may carry.
const IMPORT_MAX: usize = 300 * 1024 * 1024;
/// How much all of its pictures may be together.
const UNPACKED_MAX: usize = 2 * IMPORT_MAX;
/// The largest `config.json` read from an archive.
const CONFIG_MAX: u64 = 4 * 1024 * 1024;
/// More entries than this is not a settings archive.
const ENTRIES_MAX: usize = 100_000;
/// A `config.json` with none of these top-level keys belongs to some other program.
const KNOWN_KEYS: [&str; 17] = [
    "youtube",
    "youtubeVideos",
    "twitch",
    "kick",
    "overlay",
    "filters",
    "proxy",
    "port",
    "styles",
    "defaultStyle",
    "hiddenUsers",
    "featuredSec",
    "dock",
    "lang",
    "seventvSet",
    "seventvYoutube",
    "firstRunDone",
];

/// The routes of this module, merged into the main router.
pub fn routes() -> Router<Arc<Shared>> {
    Router::new()
        .route("/api/backup", get(list))
        .route("/api/backup/restore", post(restore))
        .route("/api/backup/export", get(export).post(export_to_folder))
        .route("/api/backup/import", post(import))
}

/// Tells the rest of the application that the settings were replaced as a whole.
fn settings_applied(shared: &Shared) {
    shared.hub.drop_status(CONFIG_STATUS);
    shared.settings_replaced();
}

/// Writes the settings now, trying twice: a write can fail for a moment when the background
/// writer or an antivirus scanner holds the file.
fn save_now(shared_config: &ConfigStore) -> bool {
    shared_config.save_now() || shared_config.save_now()
}

/// The channel settings as `GET /api/config` shows them.
fn public_config(c: &Config) -> Value {
    json!({
        "youtube": c.youtube, "youtubeVideos": c.youtube_videos, "twitch": c.twitch, "kick": c.kick,
        "proxy": proxy::mask(&c.proxy), "seventvSet": c.seventv_set, "seventvYoutube": c.seventv_youtube,
    })
}

/// Removes every key that looks like it holds a secret (tokens, passwords, API keys).
fn strip_secrets(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.retain(|k, _| {
                let k = k.to_ascii_lowercase();
                !["token", "secret", "passw", "apikey", "api_key"].iter().any(|s| k.contains(s))
            });
            map.values_mut().for_each(strip_secrets);
        }
        Value::Array(items) => items.iter_mut().for_each(strip_secrets),
        _ => {}
    }
}

/// Names of uploaded images that the rules refer to as `/img/<name>`.
fn referenced_images(value: &Value, out: &mut BTreeSet<String>) {
    match value {
        Value::String(s) => {
            if let Some(name) = s.strip_prefix("/img/")
                && is_image_name(name)
            {
                out.insert(name.to_string());
            }
        }
        Value::Array(items) => items.iter().for_each(|v| referenced_images(v, out)),
        Value::Object(map) => map.values().for_each(|v| referenced_images(v, out)),
        _ => {}
    }
}

/// Adds what the user should know although all went well.
fn with_warning(mut reply: Value, warn: Option<String>) -> Value {
    if let Some(warn) = warn {
        reply["warn"] = json!(warn);
    }
    reply
}

fn megabytes(n: usize) -> usize {
    n.div_ceil(1024 * 1024).max(1)
}

// ---- list and restore

async fn list(State(shared): State<Arc<Shared>>) -> Response {
    let store = shared.config.clone();
    let backups = tokio::task::spawn_blocking(move || store.backups()).await.unwrap_or_default();
    axum::Json(backups).into_response()
}

enum Restored {
    Filters,
    All,
}

async fn restore(State(shared): State<Arc<Shared>>, bytes: Bytes) -> Response {
    let body = body_object(&bytes);
    let name = body.get("name").and_then(Value::as_str).unwrap_or("").to_string();
    let all = body.get("part").and_then(Value::as_str) == Some("all");
    let store = shared.config.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        let (copy, at) = store.read_backup(&name).ok_or_else(|| t!("Backup.Err.Unreadable"))?;
        let at = LocalTime::at_ms(at).date_minutes();
        if !all {
            store.snapshot("filters");
            store.update(|c| c.filters = copy.filters);
            log::info!(target: "app", "filters restored from the copy {name}");
            return Ok((Restored::Filters, at));
        }
        store.snapshot("config");
        let previous = store.get();
        store.replace(copy);
        if !save_now(&store) {
            store.put_back(previous);
            return Err(t!("Api.Err.Save"));
        }
        log::info!(target: "app", "settings restored from the copy {name}");
        Ok((Restored::All, at))
    })
    .await;
    match outcome {
        Ok(Ok((Restored::Filters, at))) => {
            settings_applied(&shared);
            let warn = shared.engine.rules().all_pictures_warning().await;
            let filters = shared.config.read(|c| c.filters.clone());
            ok(with_warning(json!({ "part": "filters", "at": at, "filters": filters }), warn))
        }
        Ok(Ok((Restored::All, at))) => {
            settings_applied(&shared);
            let warn = shared.engine.rules().all_pictures_warning().await;
            let config = shared.config.read(public_config);
            ok(with_warning(json!({ "part": "all", "at": at, "config": config }), warn))
        }
        Ok(Err(error)) => fail(error),
        Err(_) => fail(t!("Api.Err.Save")),
    }
}

// ---- export

enum ExportError {
    TooBig(usize),
    Zip(String),
}

/// Builds the settings archive in memory.
fn build_archive(config: &Config, images: &Path) -> Result<(Vec<u8>, usize), ExportError> {
    let zip_err = |e: &dyn std::fmt::Display| ExportError::Zip(e.to_string());
    let mut value = serde_json::to_value(config.for_export()).map_err(|e| zip_err(&e))?;
    strip_secrets(&mut value);
    let mut text = serde_json::to_string_pretty(&value).map_err(|e| zip_err(&e))?;
    text.push('\n');

    let now = LocalTime::now();
    let modified = zip::DateTime::from_date_and_time(
        u16::try_from(now.year).unwrap_or(1980),
        now.month as u8,
        now.day as u8,
        now.hour as u8,
        now.minute as u8,
        now.second as u8,
    )
    .unwrap_or_default();
    let deflated =
        SimpleFileOptions::default().compression_method(CompressionMethod::Deflated).last_modified_time(modified);
    // Images are compressed already.
    let stored = deflated.compression_method(CompressionMethod::Stored);

    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("config.json", deflated).map_err(|e| zip_err(&e))?;
    zip.write_all(text.as_bytes()).map_err(|e| zip_err(&e))?;

    let mut names = BTreeSet::new();
    referenced_images(&config.filters, &mut names);
    names.extend(config.styles.iter().flat_map(styles::pictures_of));
    let (mut count, mut total) = (0, 0usize);
    for name in names {
        let Ok(bytes) = std::fs::read(images.join(&name)) else { continue };
        total += bytes.len();
        if total > IMPORT_MAX {
            return Err(ExportError::TooBig(total));
        }
        zip.start_file(format!("data/images/{name}"), stored).map_err(|e| zip_err(&e))?;
        zip.write_all(&bytes).map_err(|e| zip_err(&e))?;
        count += 1;
    }
    let bytes = zip.finish().map_err(|e| zip_err(&e))?.into_inner();
    if bytes.len() > IMPORT_MAX {
        return Err(ExportError::TooBig(bytes.len()));
    }
    Ok((bytes, count))
}

/// Builds the archive of the current settings off the async runtime. `Err` is ready to show.
async fn archive(shared: &Shared) -> Result<Vec<u8>, String> {
    let config = shared.config.get();
    let images = shared.paths.images.clone();
    match tokio::task::spawn_blocking(move || build_archive(&config, &images)).await {
        Ok(Ok((bytes, count))) => {
            log::info!(target: "app", "settings archive made ({count} images)");
            Ok(bytes)
        }
        Ok(Err(ExportError::TooBig(n))) => {
            log::warn!(target: "app", "settings archive not made: {} MB of images", megabytes(n));
            Err(t!("Backup.Err.ExportTooBig", mb = megabytes(n)))
        }
        Ok(Err(ExportError::Zip(e))) => {
            log::warn!(target: "app", "settings archive not made: {e}");
            Err(t!("Backup.Err.Export"))
        }
        Err(_) => Err(t!("Backup.Err.Export")),
    }
}

async fn export(State(shared): State<Arc<Shared>>) -> Response {
    match archive(&shared).await {
        Ok(bytes) => {
            let name = format!("{ARCHIVE_STEM}-{}.zip", LocalTime::now().stamp());
            download(bytes, "application/zip", &name)
        }
        Err(error) => fail(error),
    }
}

/// Writes `bytes` into the folder for exported files under the name `pick` finds there, and opens
/// that folder. Answers `{ok, file, folder, path, opened}`: the name, where it is, and both together.
pub(crate) async fn save_export(
    shared: &Arc<Shared>,
    bytes: Vec<u8>,
    failed: String,
    pick: impl FnOnce(&Path) -> PathBuf + Send + 'static,
) -> Response {
    let folder = shared.paths.exports.clone();
    let host = shared.host.clone();
    let written = tokio::task::spawn_blocking(move || {
        // The folder may have been deleted since the start.
        std::fs::create_dir_all(&folder)?;
        let path = pick(&folder);
        write_atomic(&path, &bytes)?;
        let folder = folder.display().to_string();
        let opened = host.open_external(&folder);
        Ok::<_, std::io::Error>((path, folder, opened))
    });
    match written.await {
        Ok(Ok((path, folder, opened))) => {
            log::info!(target: "app", "saved {}", path.display());
            let file = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            ok(json!({ "file": file, "folder": folder, "path": path.display().to_string(), "opened": opened }))
        }
        Ok(Err(e)) => {
            log::warn!(target: "app", "the exported file was not written: {e}");
            fail(failed)
        }
        Err(_) => fail(failed),
    }
}

async fn export_to_folder(State(shared): State<Arc<Shared>>) -> Response {
    let bytes = match archive(&shared).await {
        Ok(bytes) => bytes,
        Err(error) => return fail(error),
    };
    save_export(&shared, bytes, t!("Backup.Err.Export"), |dir| crate::when::free_name(dir, ARCHIVE_STEM, ".zip")).await
}

// ---- import

enum EntryError {
    TooBig,
    Damaged,
}

/// Reads entry `index`, refusing more than `limit` bytes whatever its header claims.
fn read_entry<R: Read + std::io::Seek>(
    zip: &mut ZipArchive<R>,
    index: usize,
    limit: u64,
) -> Result<Vec<u8>, EntryError> {
    let file = zip.by_index(index).map_err(|_| EntryError::Damaged)?;
    if file.size() > limit {
        return Err(EntryError::TooBig);
    }
    let mut bytes = Vec::new();
    // Reading to the end also checks the CRC.
    file.take(limit + 1).read_to_end(&mut bytes).map_err(|_| EntryError::Damaged)?;
    if bytes.len() as u64 > limit {
        return Err(EntryError::TooBig);
    }
    Ok(bytes)
}

/// A name that could point outside the folder it is extracted to.
fn is_unsafe_name(name: &str) -> bool {
    name.starts_with('/') || name.contains(':') || name.contains('\0') || name.split('/').any(|part| part == "..")
}

/// Whether a `config.json` has any top-level key this program knows.
fn has_known_key(bytes: &[u8]) -> bool {
    let text = if let Some(utf16) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let units: Vec<u16> = utf16.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    };
    let text = text.trim_start_matches('\u{feff}');
    if let Ok(map) = serde_json::from_str::<Map<String, Value>>(text) {
        return KNOWN_KEYS.iter().any(|k| map.contains_key(*k));
    }
    // A hand-edited file (comments, trailing commas): look for `"key":` anywhere.
    KNOWN_KEYS.iter().any(|k| {
        let quoted = format!("\"{k}\"");
        text.match_indices(&quoted).any(|(at, _)| text[at + quoted.len()..].trim_start().starts_with(':'))
    })
}

/// Entry names with `\` turned into `/`; `Err` when the archive is not one to touch.
fn entry_names<R: Read + std::io::Seek>(zip: &ZipArchive<R>) -> Result<Vec<String>, String> {
    let not_ours = || t!("Backup.Err.NotOurs");
    if zip.len() > ENTRIES_MAX || zip.has_duplicate_names() {
        return Err(not_ours());
    }
    let mut names = Vec::with_capacity(zip.len());
    for index in 0..zip.len() {
        let entry = zip.by_index_data(index).map_err(|_| not_ours())?;
        let name = entry.name().map_err(|_| not_ours())?.replace('\\', "/");
        if entry.encrypted() || is_unsafe_name(&name) {
            return Err(not_ours());
        }
        names.push(name);
    }
    Ok(names)
}

/// Loads a settings archive: checks it, keeps a copy of the current settings, adds the images
/// that are new and replaces the settings. Returns how many images were added and what the user
/// should know about the settings that were not taken over.
fn import_archive(shared: &Shared, bytes: Bytes) -> Result<(usize, Vec<String>), String> {
    let not_ours = || t!("Backup.Err.NotOurs");
    if !bytes.starts_with(b"PK\x03\x04") {
        return Err(not_ours());
    }
    let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(|_| not_ours())?;
    let names = entry_names(&zip)?;

    // `config.json` at the root, or in a single folder (an archive repacked with its folder).
    let config_index = names.iter().position(|n| n == "config.json").or_else(|| {
        let nested: Vec<usize> = names
            .iter()
            .enumerate()
            .filter(|(_, n)| n.strip_suffix("/config.json").is_some_and(|dir| !dir.is_empty() && !dir.contains('/')))
            .map(|(i, _)| i)
            .collect();
        if nested.len() == 1 { nested.first().copied() } else { None }
    });
    let Some(config_index) = config_index else { return Err(t!("Backup.Err.NoConfig")) };
    let prefix = names[config_index].trim_end_matches("config.json").to_string();
    let raw = read_entry(&mut zip, config_index, CONFIG_MAX).map_err(|e| match e {
        EntryError::TooBig => t!("Backup.Err.ConfigTooBig"),
        EntryError::Damaged => t!("Backup.Err.ConfigBroken"),
    })?;
    if !has_known_key(&raw) {
        return Err(not_ours());
    }
    let Parsed { config: mut incoming, dropped, .. } =
        config::parse(&raw).ok_or_else(|| t!("Backup.Err.ConfigBroken"))?;
    let mut warnings = Vec::new();
    if !dropped.is_empty() {
        warnings.push(t!("Backup.Warn.Dropped", list = dropped.join(", ")));
    }

    // The current settings stay available in the list of copies.
    shared.config.snapshot("config");

    let images_prefix = format!("{prefix}data/images/");
    let (mut added, mut skipped, mut unpacked) = (0usize, 0usize, 0usize);
    for (index, name) in names.iter().enumerate() {
        let Some(file) = name.strip_prefix(&images_prefix).filter(|f| is_image_name(f)) else { continue };
        if shared.paths.images.join(file).exists() {
            continue;
        }
        let Ok(bytes) = read_entry(&mut zip, index, UPLOAD_MAX as u64) else {
            skipped += 1;
            unpacked += UPLOAD_MAX;
            continue;
        };
        unpacked += bytes.len();
        // A small file can hold a lot of nothing.
        if unpacked > UNPACKED_MAX {
            return Err(t!("Backup.Err.TooBig"));
        }
        let ext = file.rsplit('.').next().unwrap_or("");
        if sniff(&bytes) != Some(ext) {
            skipped += 1;
            continue;
        }
        match store_image(&shared.paths.images, file, &bytes) {
            Ok(_) => added += 1,
            Err(e) => {
                skipped += 1;
                log::warn!(target: "app", "settings archive: image {file} not written: {e}");
            }
        }
    }

    let previous = shared.config.get();
    // A stranger's proxy would see where this computer connects to, and a sign-in made with one
    // Twitch application is refused by another: both stay as they are here.
    if incoming.proxy != previous.proxy
        && let Some(place) = proxy::place(&incoming.proxy)
    {
        warnings.push(t!("Backup.Warn.Proxy", address = place));
    }
    incoming.proxy = previous.proxy.clone();
    incoming.extra.remove(TWITCH_CLIENT_ID_KEY);
    if let Some(id) = previous.extra.get(TWITCH_CLIENT_ID_KEY) {
        incoming.extra.insert(TWITCH_CLIENT_ID_KEY.to_string(), id.clone());
    }
    let hosts: BTreeSet<String> = incoming.styles.iter_mut().flat_map(styles::keep_inside).collect();
    if !hosts.is_empty() {
        warnings.push(t!("Backup.Warn.Outside", hosts = styles::name_hosts(&hosts)));
    }
    shared.config.replace(incoming);
    if !save_now(&shared.config) {
        shared.config.put_back(previous);
        return Err(t!("Api.Err.Save"));
    }
    log::info!(target: "app", "settings archive loaded ({added} new images, {skipped} skipped)");
    Ok((added, warnings))
}

async fn import(State(shared): State<Arc<Shared>>, headers: HeaderMap, body: Body) -> Response {
    let ctype = headers.get(CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase();
    if !(ctype.starts_with("application/zip") || ctype.starts_with("application/x-zip-compressed")) {
        return fail(t!("Backup.Err.NotOurs"));
    }
    let Some(bytes) = read_body(&headers, body, IMPORT_MAX).await else { return fail(t!("Backup.Err.TooBig")) };
    let job = shared.clone();
    match tokio::task::spawn_blocking(move || import_archive(&job, bytes)).await {
        Ok(Ok((images, mut warnings))) => {
            settings_applied(&shared);
            warnings.extend(shared.engine.rules().all_pictures_warning().await);
            let warn = (!warnings.is_empty()).then(|| warnings.join(" "));
            ok(with_warning(json!({ "images": images }), warn))
        }
        Ok(Err(error)) => fail(error),
        Err(_) => fail(t!("Backup.Err.NotOurs")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_and_images_in_settings() {
        let mut v = json!({ "a": { "apiKey": 1, "authToken": "x", "keep": [{ "Password": 2, "ok": 3 }] } });
        strip_secrets(&mut v);
        assert_eq!(v, json!({ "a": { "keep": [{ "ok": 3 }] } }));
        let filters = json!({ "rules": [
            { "image": { "url": "/img/0123456789abcdef.png" } },
            { "image": "/img/../config.json" },
            { "x": ["/img/fedcba9876543210.gif", "https://e.x/a.png"] },
        ] });
        let mut names = BTreeSet::new();
        referenced_images(&filters, &mut names);
        assert_eq!(names.into_iter().collect::<Vec<_>>(), ["0123456789abcdef.png", "fedcba9876543210.gif"]);
    }

    #[test]
    fn names_and_keys() {
        assert!(is_unsafe_name("../config.json"));
        assert!(is_unsafe_name("data/../../x"));
        assert!(is_unsafe_name("/etc/passwd"));
        assert!(is_unsafe_name("C:/x"));
        assert!(!is_unsafe_name("Папка/config.json"));
        assert!(has_known_key(br#"{"twitch":[]}"#));
        assert!(has_known_key("\u{feff}{ // note\n \"overlay\" : {},}".as_bytes()));
        assert!(!has_known_key(br#"{"name":"other","nested":{"twitch":1}}"#));
    }
}
