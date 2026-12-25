//! An insertion-ordered `name -> image URL` map and the readers for the three providers' JSON.
//!
//! Order matters twice: a later provider overrides an earlier one, and the settings page lists
//! results in the order sets were filled. A plain `HashMap` would lose both.

use std::collections::HashMap;
use std::fmt;

use serde::Deserialize;
use serde::de::{Deserializer, MapAccess, Visitor};
use serde_json::Value;

/// Emote code to image URL, in insertion order. Setting an existing code keeps its position.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EmoteMap {
    entries: Vec<(String, String)>,
    index: HashMap<String, usize>,
}

impl EmoteMap {
    pub fn new() -> EmoteMap {
        EmoteMap::default()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        let i = *self.index.get(name)?;
        self.entries.get(i).map(|(_, url)| url.as_str())
    }

    pub fn contains(&self, name: &str) -> bool {
        self.index.contains_key(name)
    }

    pub fn insert(&mut self, name: String, url: String) {
        if let Some(&i) = self.index.get(&name) {
            if let Some(entry) = self.entries.get_mut(i) {
                entry.1 = url;
            }
            return;
        }
        self.index.insert(name.clone(), self.entries.len());
        self.entries.push((name, url));
    }

    /// Removes a code, keeping the order of the others. Returns its image URL.
    pub fn remove(&mut self, name: &str) -> Option<String> {
        let i = self.index.remove(name)?;
        if i >= self.entries.len() {
            return None;
        }
        let (_, url) = self.entries.remove(i);
        for slot in self.index.values_mut() {
            if *slot > i {
                *slot -= 1;
            }
        }
        Some(url)
    }

    /// Forgets the `n` codes that were added first.
    pub(crate) fn drop_oldest(&mut self, n: usize) {
        self.entries.drain(..n.min(self.entries.len()));
        self.index = self.entries.iter().enumerate().map(|(i, (name, _))| (name.clone(), i)).collect();
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.entries.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    /// Serializes as a JSON object, keeping the order (serde_json's own map would sort the keys).
    pub fn to_json(&self) -> String {
        let mut out = String::with_capacity(self.entries.len() * 64 + 2);
        out.push('{');
        for (i, (k, v)) in self.entries.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(&Value::String(k.clone()).to_string());
            out.push(':');
            out.push_str(&Value::String(v.clone()).to_string());
        }
        out.push('}');
        out
    }

    /// Reads a JSON object written by [`EmoteMap::to_json`]. Entries whose value is not an
    /// `https://` URL are dropped: a damaged or hand-edited file must not feed pages anything else.
    pub fn from_json(bytes: &[u8]) -> Option<EmoteMap> {
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
        let Ordered(pairs) = serde_json::from_slice(bytes).ok()?;
        let mut map = EmoteMap::new();
        for (name, value) in pairs {
            if let Value::String(url) = value
                && url.starts_with("https://")
            {
                map.insert(name, url);
            }
        }
        Some(map)
    }
}

/// A JSON object read as a list of pairs in file order.
struct Ordered(Vec<(String, Value)>);

impl<'de> Deserialize<'de> for Ordered {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Ordered, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Ordered;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Ordered, A::Error> {
                let mut out = Vec::new();
                while let Some(pair) = map.next_entry::<String, Value>()? {
                    out.push(pair);
                }
                Ok(Ordered(out))
            }
        }
        d.deserialize_map(V)
    }
}

/// A provider list field: absent or `null` is an empty list, an array is a list, anything else
/// is a malformed answer (`None`).
fn list(v: Option<&Value>) -> Option<&[Value]> {
    match v {
        None | Some(Value::Null) => Some(&[]),
        Some(Value::Array(a)) => Some(a.as_slice()),
        Some(_) => None,
    }
}

/// A non-empty string field.
pub(crate) fn text<'a>(v: &'a Value, field: &str) -> Option<&'a str> {
    v.get(field).and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn https(url: &str) -> bool {
    url.starts_with("https://")
}

/// FrankerFaceZ: `[{ code, images: { "1x", "2x" } }]` (as relayed by the BetterTTV cache).
pub fn parse_ffz(v: &Value) -> Option<EmoteMap> {
    let mut map = EmoteMap::new();
    for e in list(Some(v))? {
        let images = e.get("images");
        let url =
            images.and_then(|i| text(i, "2x")).or_else(|| images.and_then(|i| text(i, "1x"))).filter(|u| https(u));
        if let (Some(code), Some(url)) = (text(e, "code"), url) {
            map.insert(code.to_string(), url.to_string());
        }
    }
    Some(map)
}

/// The image of a BetterTTV emote. `None` when the id is not a plain identifier.
pub(crate) fn bttv_url(id: &str) -> Option<String> {
    let plain =
        !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    plain.then(|| format!("https://cdn.betterttv.net/emote/{id}/2x"))
}

/// The default image of a 7TV emote, for when its answer names no files.
pub(crate) fn stv_cdn_url(id: &str) -> Option<String> {
    let plain = !id.is_empty() && id.len() <= 40 && id.chars().all(|c| c.is_ascii_alphanumeric());
    plain.then(|| format!("https://cdn.7tv.app/emote/{id}/2x.webp"))
}

/// The emote id inside a 7TV or BetterTTV image URL (`…/emote/<id>/…`).
pub(crate) fn emote_id_of_url(url: &str) -> Option<&str> {
    let (_, rest) = url.split_once("/emote/")?;
    let id = rest.split('/').next()?;
    (!id.is_empty()).then_some(id)
}

/// BetterTTV emote lists: `[{ id, code }]`.
fn add_bttv(map: &mut EmoteMap, entries: &[Value]) {
    for e in entries {
        if let (Some(code), Some(url)) = (text(e, "code"), text(e, "id").and_then(bttv_url)) {
            map.insert(code.to_string(), url);
        }
    }
}

/// BetterTTV global answer: a plain list.
pub fn parse_bttv_global(v: &Value) -> Option<EmoteMap> {
    let mut map = EmoteMap::new();
    add_bttv(&mut map, list(Some(v))?);
    Some(map)
}

/// BetterTTV channel answer: `{ channelEmotes: [], sharedEmotes: [] }`.
pub fn parse_bttv_channel(v: &Value) -> Option<EmoteMap> {
    let mut map = EmoteMap::new();
    add_bttv(&mut map, list(v.get("channelEmotes"))?);
    add_bttv(&mut map, list(v.get("sharedEmotes"))?);
    Some(map)
}

/// One 7TV emote entry, `{ name, data: { host: { url, files: [{ name }] } } }`, as
/// `(name, image URL)`. `None` when the entry has no name or no usable image.
pub(crate) fn stv_emote(e: &Value) -> Option<(String, String)> {
    let name = text(e, "name")?;
    let host = e.get("data").and_then(|d| d.get("host"))?;
    let base = text(host, "url").filter(|u| u.starts_with("//"))?;
    let files = host.get("files").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
    let named = |f: &&Value| text(f, "name").is_some();
    let file_name =
        |pred: &dyn Fn(&str) -> bool| files.iter().filter(named).find_map(|f| text(f, "name").filter(|n| pred(n)));
    let file = file_name(&|n| n == "2x.webp")
        .or_else(|| file_name(&|n| n.starts_with("2x")))
        .or_else(|| file_name(&|_| true))?;
    Some((name.to_string(), format!("https:{base}/{file}")))
}

/// 7TV emote entries (see [`stv_emote`]).
fn add_7tv(map: &mut EmoteMap, entries: &[Value]) {
    for (name, url) in entries.iter().filter_map(stv_emote) {
        map.insert(name, url);
    }
}

/// 7TV emote set (`/emote-sets/<id>`, `/emote-sets/global`): `{ emotes: [] }`.
pub fn parse_7tv_set(v: &Value) -> Option<EmoteMap> {
    let mut map = EmoteMap::new();
    add_7tv(&mut map, list(v.get("emotes"))?);
    Some(map)
}

/// 7TV user by platform id (`/users/twitch/<id>`): `{ emote_set: { emotes: [] } }`.
pub fn parse_7tv_user(v: &Value) -> Option<EmoteMap> {
    let mut map = EmoteMap::new();
    let emotes = v.get("emote_set").and_then(|s| s.get("emotes"));
    add_7tv(&mut map, list(emotes)?);
    Some(map)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn seventv_file_choice_prefers_2x_webp_then_2x_then_first() {
        let set = |files: Value| json!({ "emotes": [{ "name": "Hi", "data": { "host": { "url": "//cdn.7tv.app/emote/ID", "files": files } } }] });
        let url = |files: Value| parse_7tv_set(&set(files)).unwrap().get("Hi").map(str::to_string);
        assert_eq!(
            url(json!([{ "name": "1x.webp" }, { "name": "2x.avif" }, { "name": "2x.webp" }])).as_deref(),
            Some("https://cdn.7tv.app/emote/ID/2x.webp")
        );
        assert_eq!(
            url(json!([{ "name": "1x.webp" }, { "name": "2x.avif" }])).as_deref(),
            Some("https://cdn.7tv.app/emote/ID/2x.avif")
        );
        assert_eq!(url(json!([{ "name": "1x.webp" }])).as_deref(), Some("https://cdn.7tv.app/emote/ID/1x.webp"));
        assert_eq!(url(json!([])), None);
    }

    #[test]
    fn provider_shapes_and_malformed_answers() {
        let ffz = json!([
            { "code": "OMEGALUL", "images": { "1x": "https://cdn.frankerfacez.com/a/1", "2x": "https://cdn.frankerfacez.com/a/2" } },
            { "code": "Small", "images": { "1x": "https://cdn.frankerfacez.com/b/1" } },
            { "code": "NoImage", "images": {} },
            { "images": { "2x": "https://x/y" } },
            { "code": "Insecure", "images": { "2x": "http://x/y" } }
        ]);
        let m = parse_ffz(&ffz).unwrap();
        assert_eq!(m.len(), 2);
        assert_eq!(m.get("OMEGALUL"), Some("https://cdn.frankerfacez.com/a/2"));
        assert_eq!(m.get("Small"), Some("https://cdn.frankerfacez.com/b/1"));

        let bttv = json!({ "channelEmotes": [{ "id": "5a", "code": "Own" }], "sharedEmotes": [{ "id": "6b", "code": "Shared" }, { "id": "../x", "code": "Bad" }] });
        let m = parse_bttv_channel(&bttv).unwrap();
        assert_eq!(m.get("Shared"), Some("https://cdn.betterttv.net/emote/6b/2x"));
        assert!(!m.contains("Bad"));
        assert_eq!(m.iter().map(|(k, _)| k).collect::<Vec<_>>(), ["Own", "Shared"]);

        assert!(parse_7tv_user(&json!({ "emote_set": null })).unwrap().is_empty());
        assert!(parse_7tv_set(&json!({ "emotes": "oops" })).is_none());
        assert!(parse_ffz(&json!({ "not": "a list" })).is_none());
    }

    #[test]
    fn json_round_trip_keeps_order_and_drops_foreign_urls() {
        let mut m = EmoteMap::new();
        m.insert("zzz".into(), "https://a/1".into());
        m.insert("aaa".into(), "https://a/2".into());
        m.insert("zzz".into(), "https://a/3".into());
        assert_eq!(m.to_json(), r#"{"zzz":"https://a/3","aaa":"https://a/2"}"#);
        let back = EmoteMap::from_json(m.to_json().as_bytes()).unwrap();
        assert_eq!(back, m);
        let dirty = br#"{"ok":"https://a/1","http":"http://a/1","num":5,"js":"javascript:alert(1)"}"#;
        assert_eq!(EmoteMap::from_json(dirty).unwrap().len(), 1);
        assert!(EmoteMap::from_json(b"[1,2]").is_none());
        assert!(EmoteMap::from_json(b"not json").is_none());
    }
}
