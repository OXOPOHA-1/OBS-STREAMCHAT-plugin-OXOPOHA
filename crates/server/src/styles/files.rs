//! A style as a file, to keep it or to give it to somebody.
//!
//! ```json
//! { "streamchatStyle": 2, "name": "Mine", "from": "plates/rose", "design": { … },
//!   "pictures": { "/img/0123456789abcdef.png": "<base64>" } }
//! ```
//!
//! A style with CSS of its own has a `look` in place of the `design`. Versions from before there
//! were designs wrote `{ "type": "stream-chat-style", "version": 1, "name", "look" }`; that is read
//! as well, and so are the files of the presets and a design with nothing around it.
//!
//! A file may come from a stranger. If a style loaded a picture from somewhere, that server would
//! see the address of the streamer each time the chat starts, and could show something else one
//! day. So pictures travel inside the file, and every other address is taken out ([`keep_inside`]).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde_json::{Map, Value, json};
use streamchat_core::{i18n, look, t};
use streamchat_stage::design::{Design, Node};
use streamchat_stage::presets;
use url::Url;

use super::{Chosen, Style, StyleError, find, free_name, saved};
use crate::config::{Config, ConfigStore};
use crate::css;
use crate::uploads::{UPLOAD_MAX, content_name, is_image_name, sniff, store_image};

const FORMAT: u32 = 2;
/// All pictures of one file together.
const PICTURES_MAX: usize = 8 * 1024 * 1024;
/// The largest file. As text, pictures are a third larger.
pub const FILE_MAX: usize = 16 * 1024 * 1024;
/// More hosts than these are not named.
const HOSTS_SHOWN: usize = 5;

/// Where uploaded pictures are, in every address of one.
const UPLOADED: &str = "/img/";

// ---- pictures and addresses

/// Calls `with` for every text in there.
fn each_text(value: &mut Value, with: &mut impl FnMut(&mut String)) {
    match value {
        Value::String(text) => with(text),
        Value::Array(items) => items.iter_mut().for_each(|v| each_text(v, with)),
        Value::Object(map) => map.values_mut().for_each(|v| each_text(v, with)),
        _ => {}
    }
}

/// The names of the uploaded pictures a text speaks of. CSS has them in the middle of it.
fn names_in(text: &str, names: &mut BTreeSet<String>) {
    for part in text.split(UPLOADED).skip(1) {
        let end = part.find(|c: char| !c.is_ascii_alphanumeric() && c != '.').unwrap_or(part.len());
        if is_image_name(&part[..end]) {
            names.insert(part[..end].to_string());
        }
    }
}

fn pictures_in(value: &Value) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    each_text(&mut value.clone(), &mut |text| names_in(text, &mut names));
    names
}

/// The names of the uploaded pictures this style shows.
pub(crate) fn pictures_of(style: &Style) -> BTreeSet<String> {
    [&style.design, &style.look].into_iter().flatten().flat_map(pictures_in).collect()
}

/// Takes everything out of a style that would load something from the internet, except for emotes
/// and badges from the servers every chat has them from. Returns where that would have been.
pub(crate) fn keep_inside(style: &mut Style) -> BTreeSet<String> {
    let mut hosts = BTreeSet::new();
    if let Some(design) = &mut style.design {
        only_our_pictures(design, &mut hosts);
    }
    if let Some(css) = style.look.as_mut().and_then(|look| look.get_mut("css")) {
        let found = css.as_str().map(css::foreign_hosts).unwrap_or_default();
        if !found.is_empty() {
            *css = json!(css.as_str().map(css::without_foreign).unwrap_or_default());
            hosts.extend(found);
        }
    }
    hosts
}

fn only_our_pictures(value: &mut Value, hosts: &mut BTreeSet<String>) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(|v| only_our_pictures(v, hosts)),
        Value::Object(map) => {
            for (key, value) in map {
                match value {
                    Value::String(address) if key == "image" && !is_ours(address) => {
                        hosts.insert(host_of(address));
                        *value = json!("");
                    }
                    // The heads of a style.
                    Value::Array(all) if key == "pictures" => all.retain(|picture| {
                        let foreign = picture.as_str().filter(|address| !is_ours(address));
                        hosts.extend(foreign.map(host_of));
                        foreign.is_none()
                    }),
                    _ => only_our_pictures(value, hosts),
                }
            }
        }
        _ => {}
    }
}

/// Where an address leads, for a sentence.
fn host_of(address: &str) -> String {
    let host = Url::parse(address).ok().and_then(|url| url.host_str().map(str::to_string));
    host.unwrap_or_else(|| address.chars().take(40).collect())
}

fn is_ours(address: &str) -> bool {
    address.is_empty() || address.strip_prefix(UPLOADED).is_some_and(is_image_name) || streamchat_pics::allowed(address)
}

/// A few of them, for a sentence.
pub(crate) fn name_hosts(hosts: &BTreeSet<String>) -> String {
    let shown = hosts.iter().take(HOSTS_SHOWN).cloned().collect::<Vec<_>>().join(", ");
    if hosts.len() > HOSTS_SHOWN { shown + ", …" } else { shown }
}

// ---- writing

/// The file for a style, and the name of the style.
pub fn pack(config: &Config, images: &Path, reference: &str) -> Result<(String, Vec<u8>), StyleError> {
    let style = find(config, reference).ok_or_else(|| StyleError(t!("Style.Err.Unknown")))?;
    let (kind, body) = match &style {
        Chosen::Own(own) if own.is_page() => ("look", own.whole_look(&config.chat)),
        style => ("design", style.design(config)),
    };
    let mut pictures = Map::new();
    let mut total = 0;
    for name in pictures_in(&body) {
        // One that is gone cannot be seen here either.
        let Ok(bytes) = std::fs::read(images.join(&name)) else { continue };
        total += bytes.len();
        pictures.insert(format!("{UPLOADED}{name}"), json!(BASE64.encode(bytes)));
    }
    if total > PICTURES_MAX {
        return Err(StyleError(t!("Style.Err.PicturesTooBig", mb = total.div_ceil(1024 * 1024))));
    }
    let name = style.name();
    let mut file = json!({ "streamchatStyle": FORMAT, "name": name, kind: body });
    if let Some(from) = style.from() {
        file["from"] = json!(from);
    }
    if !pictures.is_empty() {
        file["pictures"] = Value::Object(pictures);
    }
    let mut text = serde_json::to_string_pretty(&file).map_err(|_| StyleError(t!("Style.Err.Export")))?;
    text.push('\n');
    Ok((name, text.into_bytes()))
}

/// A file name made of what a person called their style: readable, and valid on every system.
pub fn file_stem(name: &str) -> String {
    let safe: String =
        name.chars()
            .map(|c| {
                if c.is_control() || matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                    ' '
                } else {
                    c
                }
            })
            .collect();
    let stem = safe.split_whitespace().collect::<Vec<_>>().join(" ");
    let stem: String = stem.chars().take(60).collect();
    let stem = stem.trim_matches(['.', ' ']);
    // Windows keeps a few names for devices, with any extension.
    let device = stem.split('.').next().unwrap_or("").trim().to_ascii_uppercase();
    let reserved = matches!(device.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (device.len() == 4
            && (device.starts_with("COM") || device.starts_with("LPT"))
            && device.ends_with(|c: char| c.is_ascii_digit()));
    match stem {
        "" => "style".to_string(),
        stem if reserved => format!("{stem} style"),
        stem => stem.to_string(),
    }
}

// ---- reading

/// What stands in a file, whoever wrote it.
#[derive(Debug, Default, PartialEq)]
struct Contents {
    name: Option<String>,
    from: Option<String>,
    design: Option<Value>,
    look: Option<Value>,
    /// The file is from the time when icons and the like were not a matter of the style.
    early: bool,
    pictures: Map<String, Value>,
}

/// `None`: this is no style.
fn unpack(mut file: Map<String, Value>) -> Option<Contents> {
    let object = |value: Option<Value>| value.filter(Value::is_object);
    let text = |value: Option<&Value>| value.and_then(Value::as_str).map(str::to_string);
    let name = file.remove("name");
    let mut contents = Contents {
        name: text(name.as_ref().map(|n| n.get(i18n::lang().code()).or_else(|| n.get("en")).unwrap_or(n))),
        from: text(file.get("from")),
        early: !file.contains_key("streamchatStyle"),
        ..Contents::default()
    };
    if let Some(Value::Object(pictures)) = file.remove("pictures") {
        contents.pictures = pictures;
    }
    // Two settings nobody else has: this is a look, and not some other JSON.
    let is_look = |v: &Value| v.as_object().is_some_and(|v| v.keys().filter(|k| look::field(k).is_some()).count() > 1);
    if let Some(design) = object(file.remove("design")) {
        contents.design = Some(design);
    } else if let Some(look) = object(file.remove("look")).filter(is_look) {
        contents.look = Some(look);
    } else {
        let parts = Design::schema();
        let bare = Value::Object(file);
        if bare.as_object()?.iter().any(|(k, v)| v.is_object() && parts.get(k).is_some()) {
            contents.design = Some(bare);
        } else if is_look(&bare) {
            contents.look = Some(bare);
        } else {
            return None;
        }
    }
    Some(contents)
}

/// Makes a style of a file and adds it to those of the user. Returns its id, and what the person
/// has to know although all went well.
pub fn take(store: &ConfigStore, images: &Path, file: Value) -> Result<(String, Option<String>), StyleError> {
    let not_one = || StyleError(t!("Style.Err.NotAStyle"));
    let Value::Object(file) = file else { return Err(not_one()) };
    let contents = unpack(file).ok_or_else(not_one)?;
    // Before its pictures are written.
    store.read(super::room)?;

    let mut style = Style { whole: contents.look.is_some(), ..Style::default() };
    style.from = contents.from.filter(|from| presets::find(from).is_some());
    let (names, all_well) = store_pictures(images, &contents.pictures);
    let renamed = |mut value: Value| {
        each_text(&mut value, &mut |text| {
            for (old, new) in &names {
                if old != new && text.contains(old.as_str()) {
                    *text = text.replace(old.as_str(), new);
                }
            }
        });
        value
    };
    style.design = contents.design.map(renamed);
    style.look = contents.look.map(|look| {
        let mut look = look::sanitize(&renamed(look), None);
        if contents.early {
            // Whoever made it saw what all chats had in common there, and never what stands here.
            let shared = store.read(|c| look::moved_settings(&Value::Object(c.chat.clone())));
            for (key, value) in shared {
                look[key] = value;
            }
        }
        look
    });
    let hosts = keep_inside(&mut style);
    style.design = style.design.map(|design| Design::read(&design).write());
    let mut warnings = Vec::new();
    // One that the file only speaks of may be here from before.
    if !all_well || !pictures_of(&style).iter().all(|name| images.join(name).is_file()) {
        warnings.push(t!("Style.Warn.Pictures"));
    }
    if !hosts.is_empty() {
        warnings.push(t!("Style.Warn.Outside", hosts = name_hosts(&hosts)));
    }

    let id = store.update(|config| {
        let ready = style.from.as_deref().and_then(presets::find).map(|found| super::preset_name(&found));
        let named = contents.name.map(|name| saved::clean_name(&name)).filter(|name| !name.is_empty());
        style.name = free_name(config, &named.or(ready).unwrap_or_else(|| t!("Style.New")));
        style.id = saved::new_id(&config.styles);
        super::add(config, style)
    })?;
    Ok((id, (!warnings.is_empty()).then(|| warnings.join(" "))))
}

/// Puts the pictures of a file where uploaded ones are. Each gets the name that belongs to what is
/// in it, whatever the file calls it. Returns the names, old and new, and whether all of them were
/// good.
fn store_pictures(images: &Path, pictures: &Map<String, Value>) -> (BTreeMap<String, String>, bool) {
    let mut names = BTreeMap::new();
    let (mut total, mut all_well) = (0, true);
    for (address, data) in pictures {
        let mut stored = || {
            let old = address.strip_prefix(UPLOADED).filter(|name| is_image_name(name))?;
            // Written by hand, it may begin like the address of a picture in a page.
            let data = data.as_str()?.rsplit(',').next()?;
            let bytes = BASE64.decode(data.trim()).ok()?;
            let new = content_name(&bytes, sniff(&bytes)?);
            total += bytes.len();
            if bytes.len() > UPLOAD_MAX || total > PICTURES_MAX {
                return None;
            }
            match store_image(images, &new, &bytes) {
                Ok(_) => Some((old.to_string(), new)),
                Err(e) => {
                    log::warn!(target: "app", "a picture of a style was not written: {e}");
                    None
                }
            }
        };
        match stored() {
            Some((old, new)) => drop(names.insert(old, new)),
            None => all_well = false,
        }
    }
    (names, all_well)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names() {
        assert_eq!(file_stem(" Мой: неон/2 "), "Мой неон 2");
        assert_eq!(file_stem("..\\..\\config"), "config");
        assert_eq!(file_stem("con"), "con style");
        assert_eq!(file_stem("Compact"), "Compact");
        assert_eq!(file_stem("?*"), "style");
        assert_eq!(file_stem(&"я".repeat(100)).chars().count(), 60);
    }

    #[test]
    fn pictures_are_found_wherever_they_are() {
        let style = Style {
            design: Some(json!({
                "scene": { "layers": [{ "image": "/img/0123456789abcdef.png" }, { "image": "/img/../config.json" }] },
                "card": { "frame": { "image": "https://cdn.7tv.app/emote/A/2x.webp" } }
            })),
            look: Some(
                json!({ "css": "a { background: url(/img/fedcba9876543210.gif) } b { x: url('/img/00000000000000aa.webp?x') }" }),
            ),
            ..Style::default()
        };
        let names: Vec<String> = pictures_of(&style).into_iter().collect();
        assert_eq!(names, ["00000000000000aa.webp", "0123456789abcdef.png", "fedcba9876543210.gif"]);
    }

    #[test]
    fn nothing_is_loaded_from_elsewhere() {
        let mut style = Style {
            design: Some(json!({
                "card": { "frame": { "image": "https://evil.example/a.png" }, "avatar": { "pictures": ["/img/0123456789abcdef.png", "https://heads.example/a.png"] }, "text": { "font": "https://font.example" } },
                "special": [{ "card": { "frame": { "image": "//evil.example/b.png" }, "decor": [{ "image": "https://cdn.7tv.app/emote/A/2x.webp" }] } }],
                "scene": { "panel": { "image": "file:///c:/x.png" }, "layers": [{ "image": "/img/0123456789abcdef.png" }, { "image": "/events" }] }
            })),
            look: Some(json!({ "css": ".msg { background: url(https://css.example/x.png) }", "size": 20 })),
            ..Style::default()
        };
        let hosts: Vec<String> = keep_inside(&mut style).into_iter().collect();
        assert_eq!(
            hosts,
            ["//evil.example/b.png", "/events", "css.example", "evil.example", "file:///c:/x.png", "heads.example"]
        );
        let design = style.design.unwrap();
        for path in ["/card/frame/image", "/special/0/card/frame/image", "/scene/panel/image", "/scene/layers/1/image"]
        {
            assert_eq!(design.pointer(path), Some(&json!("")), "{path}");
        }
        assert_eq!(design.pointer("/card/avatar/pictures"), Some(&json!(["/img/0123456789abcdef.png"])));
        assert_eq!(design.pointer("/scene/layers/0/image"), Some(&json!("/img/0123456789abcdef.png")));
        assert_eq!(
            design.pointer("/special/0/card/decor/0/image"),
            Some(&json!("https://cdn.7tv.app/emote/A/2x.webp"))
        );
        let css = ".msg { background: url(\"data:,\") }";
        assert_eq!(style.look.unwrap(), json!({ "css": css, "size": 20 }));
    }

    fn unpacked(file: Value) -> Option<Contents> {
        unpack(file.as_object().unwrap().clone())
    }

    #[test]
    fn every_kind_of_file_is_understood() {
        let look = json!({ "theme": "cards", "size": 26 });
        let old = unpacked(json!({ "type": "stream-chat-style", "version": 1, "name": "Old", "look": look })).unwrap();
        assert_eq!((old.name.as_deref(), &old.look, old.early), (Some("Old"), &Some(look.clone()), true));
        assert_eq!(unpacked(look.clone()).unwrap().look, Some(look));

        let design = json!({ "card": { "plan": "line" } });
        let new =
            json!({ "streamchatStyle": 2, "name": "New", "design": design, "from": "neon", "pictures": { "a": "b" } });
        let new = unpacked(new).unwrap();
        assert_eq!((&new.design, new.from.as_deref(), new.early), (&Some(design.clone()), Some("neon"), false));
        assert_eq!(new.pictures.len(), 1);
        assert_eq!(unpacked(design.clone()).unwrap().design, Some(design.clone()));
        let preset = json!({ "id": "x", "group": "cards", "name": { "en": "Three", "ru": "Три", "uk": "Три" }, "design": design, "themes": [] });
        assert!(["Three", "Три"].contains(&unpacked(preset).unwrap().name.unwrap().as_str()));

        for other in [json!({}), json!({ "size": 4 }), json!({ "twitch": [], "look": {} }), json!({ "card": 5 })] {
            assert_eq!(unpacked(other.clone()), None, "{other}");
        }
    }
}
