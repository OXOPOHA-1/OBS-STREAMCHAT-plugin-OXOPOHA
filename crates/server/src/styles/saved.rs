//! The styles of the user, and how the settings file keeps them.
//!
//! Versions from before there were designs know a style as `{id, name, look}` in the list `styles`,
//! and a single one without a look costs them all settings at once. What they do not know in the
//! file they leave alone. So that list is as it was, and what is new stands beside it:
//!
//! ```json
//! "styles": [{ "id": "u_1", "name": "Mine", "look": { "theme": "cards" } }],
//! "designs": { "u_1": { "design": { "card": { "plan": "line" } }, "from": "plates/rose" } }
//! ```
//!
//! * Without a `design` the style is as an older version saved it: its design follows from its look.
//! * With one, that counts. The look stays, so whoever goes back to an older version finds the
//!   style as it was there. A style that never had a look gets an empty one in the file.
//! * `whole` is for a style with CSS of its own, which has no design. See [`Style::whole`].

use std::time::{SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value, json};
use streamchat_core::{look, t};
use streamchat_stage::design::old;

use super::copy_of;
use crate::config::clean_line;

/// More than anybody can make. A settings file from a stranger could hold thousands.
const MOST: usize = 100;
const NAME_MAX: usize = 40;

/// A style of the user.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Style {
    /// `u_` and a few letters or digits. Never changes: scenes refer to it.
    pub id: String,
    pub name: String,
    /// What it looks like; only what differs from the ordinary design. `None`: that follows from
    /// `look`.
    pub design: Option<Value>,
    /// The preset it was made from.
    pub from: Option<String>,
    /// The settings an older version, or the page for styles with CSS, draws it with
    /// ([`streamchat_core::look`]).
    pub look: Option<Value>,
    /// The look says everything itself. Otherwise the settings called [`look::MOVED`] come from
    /// those of all chats together, as in the version that saved it.
    pub whole: bool,
}

impl Style {
    /// Whether only a page in a browser can show it: it has CSS of its own.
    pub fn is_page(&self) -> bool {
        self.design.is_none() && self.look.as_ref().is_some_and(old::needs_a_page)
    }

    /// Its look as it really was seen. `chat`: the settings of all chats.
    pub fn whole_look(&self, chat: &Map<String, Value>) -> Value {
        let mut whole = look::sanitize(self.look.as_ref().unwrap_or(&Value::Null), None);
        for key in look::MOVED {
            if let Some(value) = chat.get(key).filter(|_| !self.whole) {
                whole[key] = value.clone();
            }
        }
        whole
    }

    /// What it looks like. CSS is not part of a design: that is missing here.
    pub fn design(&self, chat: &Map<String, Value>) -> Value {
        self.design.clone().unwrap_or_else(|| old::from_look(&self.whole_look(chat)))
    }
}

pub fn is_id(id: &str) -> bool {
    id.starts_with("u_") && (3..=32).contains(&id.len()) && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// An id nobody has had before: a scene may still refer to a style that was deleted long ago.
pub fn new_id(styles: &[Style]) -> String {
    /// The time in the newest one, in milliseconds.
    static LAST: Mutex<u64> = Mutex::new(0);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |t| t.as_millis() as u64);
    let mut last = LAST.lock();
    *last = now.max(*last + 1);
    while styles.iter().any(|s| s.id == format!("u_{:x}", *last)) {
        *last += 1;
    }
    format!("u_{:x}", *last)
}

/// A name as it is kept. Empty: this was none.
pub fn clean_name(name: &str) -> String {
    clean_line(name, NAME_MAX).trim_end().to_string()
}

/// Gives every style an id of its own and a name. Changes nothing where all is well.
pub fn tidy(styles: &mut Vec<Style>) {
    for mut style in std::mem::take(styles) {
        if !is_id(&style.id) || styles.iter().any(|s| s.id == style.id) {
            style.id = new_id(styles);
        }
        style.name = clean_name(&style.name);
        if style.name.is_empty() {
            style.name = t!("Style.Nameless");
        }
        styles.push(style);
    }
}

// ---- in the settings file

/// The two keys of the settings file.
#[derive(Serialize, Deserialize)]
struct Keys {
    #[serde(default)]
    styles: Value,
    #[serde(default)]
    designs: Value,
}

pub fn serialize<S: Serializer>(styles: &[Style], to: S) -> Result<S::Ok, S::Error> {
    let mut designs = Map::new();
    let mut list = Vec::with_capacity(styles.len());
    for style in styles {
        let mut more = Map::new();
        if let Some(design) = &style.design {
            more.insert("design".into(), design.clone());
        }
        if let Some(from) = &style.from {
            more.insert("from".into(), json!(from));
        }
        if style.whole {
            more.insert("whole".into(), json!(true));
        }
        if !more.is_empty() {
            designs.insert(style.id.clone(), Value::Object(more));
        }
        let look = style.look.clone().unwrap_or_else(|| json!({}));
        list.push(json!({ "id": style.id, "name": style.name, "look": look }));
    }
    Keys { styles: Value::Array(list), designs: Value::Object(designs) }.serialize(to)
}

pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<Style>, D::Error> {
    let Keys { styles, designs } = Keys::deserialize(from)?;
    Ok(read(styles, designs, &mut Vec::new()))
}

/// Reads the values of the two keys. What cannot be read is named in `dropped`: `styles.<id>` for
/// a part of that style, `styles[2]` where nobody can tell which one it was.
pub fn read(styles: Value, designs: Value, dropped: &mut Vec<String>) -> Vec<Style> {
    let mut designs = match designs {
        Value::Object(designs) => designs,
        Value::Null => Map::new(),
        _ => {
            dropped.push("designs".into());
            Map::new()
        }
    };
    let list = match styles {
        Value::Array(list) => list,
        Value::Null => Vec::new(),
        _ => {
            dropped.push("styles".into());
            Vec::new()
        }
    };
    let mut out = Vec::new();
    for (n, style) in list.into_iter().enumerate() {
        if out.len() == MOST {
            dropped.push(format!("styles[{}…]", n + 1));
            break;
        }
        match read_one(style, &mut designs, dropped) {
            Some(style) => out.push(style),
            None => dropped.push(format!("styles[{}]", n + 1)),
        }
    }
    // Older versions keep the first fifty styles. The copies of the first ones stand at the end of
    // the list and are the first to go; what somebody has made of them is still here.
    for (id, more) in designs {
        if let (Some(name), Some(design @ Value::Object(_))) = (copy_of(&id), more.get("design")) {
            let (from, design) = (Some(name.to_string()), Some(design.clone()));
            out.push(Style { name: super::copy_name(name), id, design, from, ..Style::default() });
        }
    }
    out
}

/// Before 2.0.0-beta.5 a message that arrived like jelly did so by a second movement that ended after
/// a moment. It is a part of the arrival now, where people look for it.
fn one_jelly(mut design: Value) -> Value {
    let motion = &design["motion"];
    let Some([idle]) = motion["idle"].as_array().map(Vec::as_slice) else { return design };
    let short = idle["secs"].as_f64().is_some_and(|secs| secs > 0.0 && secs <= 2.0);
    let arrive = &motion["arrive"];
    let whole = (arrive.is_null() || arrive.is_object()) && (arrive["unit"].is_null() || arrive["unit"] == "card");
    if idle["kind"] != "jelly" || idle["unit"] != "card" || !short || !whole {
        return design;
    }
    let power = idle["power"].as_f64().unwrap_or(40.0);
    design["motion"]["arrive"]["jelly"] = json!(power);
    if let Some(motion) = design["motion"].as_object_mut() {
        motion.remove("idle");
    }
    design
}

fn read_one(style: Value, designs: &mut Map<String, Value>, dropped: &mut Vec<String>) -> Option<Style> {
    let Value::Object(mut style) = style else { return None };
    let Some(Value::String(id)) = style.remove("id") else { return None };
    let mut damaged = false;
    let mut more = match designs.remove(&id) {
        Some(Value::Object(more)) => more,
        None => Map::new(),
        Some(_) => {
            damaged = true;
            Map::new()
        }
    };
    let mut kept = |value: Option<Value>, fits: fn(&Value) -> bool| {
        damaged |= value.as_ref().is_some_and(|v| !fits(v));
        value.filter(fits)
    };
    let design = kept(more.remove("design"), Value::is_object).map(one_jelly);
    let from = kept(more.remove("from"), Value::is_string);
    let name = kept(style.remove("name"), Value::is_string);
    let look = style.remove("look").filter(Value::is_object);
    if design.is_none() && look.is_none() {
        return None;
    }
    if damaged {
        dropped.push(format!("styles.{id}"));
    }
    let text = |value: Option<Value>| value.as_ref().and_then(Value::as_str).map(str::to_string);
    Some(Style {
        id,
        name: text(name).unwrap_or_default(),
        // An empty look beside a design only stands there for older versions.
        look: look.filter(|l| design.is_none() || l.as_object().is_some_and(|l| !l.is_empty())),
        design,
        from: text(from),
        whole: more.get("whole") == Some(&json!(true)),
    })
}

/// Puts back what could not be read in a file somebody has changed while this program ran:
/// `known` are the styles from before, `dropped` comes from [`read`].
pub fn restore(styles: &mut Vec<Style>, known: &[Style], dropped: &[String]) {
    let all = dropped.iter().any(|d| d == "designs");
    for style in styles.iter_mut() {
        let damaged = all || dropped.iter().any(|d| d.strip_prefix("styles.") == Some(style.id.as_str()));
        if let Some(before) = known.iter().find(|s| s.id == style.id).filter(|_| damaged) {
            *style = before.clone();
        }
    }
    // Which style it was cannot be told, so none is taken for deleted.
    for (at, before) in known.iter().enumerate() {
        if styles.iter().all(|s| s.id != before.id) {
            styles.insert(at.min(styles.len()), before.clone());
        }
    }
}

/// Puts together what two programs have done with the styles they both had as `base`. Where both
/// have changed the same one, `mine` is taken, and `lost` says that the other one is gone.
pub fn merge(base: &[Style], mine: &[Style], theirs: &[Style], lost: &mut bool) -> Vec<Style> {
    let find = |styles: &'_ [Style], id: &str| styles.iter().find(|s| s.id == id).cloned();
    let new = theirs.iter().filter(|t| mine.iter().all(|m| m.id != t.id));
    let mut out = Vec::new();
    for id in mine.iter().chain(new).map(|s| &s.id) {
        let (before, mine, theirs) = (find(base, id), find(mine, id), find(theirs, id));
        out.extend(if mine == before || mine == theirs {
            theirs
        } else {
            *lost |= theirs != before && theirs.is_some();
            mine
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn style(id: &str, name: &str) -> Style {
        Style { id: id.into(), name: name.into(), look: Some(json!({ "size": 30 })), ..Style::default() }
    }

    fn there_and_back(styles: &[Style]) -> (Value, Vec<Style>, Vec<String>) {
        let mut file = serialize(styles, serde_json::value::Serializer).unwrap();
        let (list, designs, mut dropped) = (file["styles"].take(), file["designs"].take(), Vec::new());
        let read = read(list.clone(), designs.clone(), &mut dropped);
        (json!({ "styles": list, "designs": designs }), read, dropped)
    }

    #[test]
    fn a_message_like_jelly_is_an_arrival() {
        let of = |arrive: Value, secs: f64| {
            let idle = json!([{ "kind": "jelly", "unit": "card", "power": 20, "secs": secs }]);
            one_jelly(json!({ "motion": { "arrive": arrive, "idle": idle } }))
        };
        assert_eq!(of(json!({ "ms": 280 }), 1.0), json!({ "motion": { "arrive": { "ms": 280, "jelly": 20.0 } } }));
        // What goes on all the time, or goes with single letters, stays what it is.
        for (arrive, secs) in [(json!({}), 0.0), (json!({ "unit": "letter" }), 1.0), (json!(3), 1.0)] {
            assert!(of(arrive, secs)["motion"]["idle"].is_array());
        }
        assert_eq!(one_jelly(json!({})), json!({}));
    }

    #[test]
    fn the_file_is_one_that_older_versions_can_read() {
        let styles = [
            style("u_1", "As it was"),
            Style {
                design: Some(json!({ "card": { "plan": "line" } })),
                from: Some("plates/rose".into()),
                ..style("u_2", "Changed since")
            },
            Style { design: Some(json!({})), look: None, ..style("u_3", "New") },
            Style { whole: true, ..style("u_4", "With CSS") },
        ];
        let (file, read, dropped) = there_and_back(&styles);
        assert_eq!(read, styles);
        assert!(dropped.is_empty());
        let looks: Vec<&Value> = file["styles"].as_array().unwrap().iter().map(|s| &s["look"]).collect();
        assert_eq!(looks, [&json!({ "size": 30 }), &json!({ "size": 30 }), &json!({}), &json!({ "size": 30 })]);
        assert_eq!(
            file["designs"],
            json!({
                "u_2": { "design": { "card": { "plan": "line" } }, "from": "plates/rose" },
                "u_3": { "design": {} }, "u_4": { "whole": true }
            })
        );
    }

    #[test]
    fn damage_costs_only_what_is_damaged() {
        let list = json!([
            { "id": "u_1", "name": "Good", "look": {} },
            { "id": 5, "look": {} },
            "u_3",
            { "id": "u_4", "name": 4, "look": { "size": 9 } },
            { "id": "u_5", "name": "No look", "look": "big" },
            { "id": "u_6", "name": "Two", "look": "big" },
            { "id": "u_7", "name": "Three", "look": { "size": 7 } },
            { "id": "u_1", "name": "Again", "look": { "size": 8 } },
            { "id": "my own", "name": " \n", "look": {} },
        ]);
        let designs = json!({ "u_1": 4, "u_6": { "design": {} }, "u_7": { "design": [], "from": "neon" }, "u_9": { "design": {} } });
        let mut dropped = Vec::new();
        let mut styles = read(list, designs, &mut dropped);
        assert_eq!(dropped, ["styles.u_1", "styles[2]", "styles[3]", "styles.u_4", "styles[5]", "styles.u_7"]);
        tidy(&mut styles);
        let names: Vec<&str> = styles.iter().map(|s| s.name.as_str()).collect();
        let nameless = t!("Style.Nameless");
        assert_eq!(names, ["Good", &nameless, "Two", "Three", "Again", &nameless]);
        assert!(styles.iter().all(|s| is_id(&s.id)));
        assert_eq!((styles[3].look.clone(), styles[3].from.as_deref()), (Some(json!({ "size": 7 })), Some("neon")));
        let mut ids: Vec<&str> = styles.iter().map(|s| s.id.as_str()).collect();
        ids.dedup();
        assert_eq!(ids.len(), 6);
        // Now that all is well, nothing changes any more.
        let before = styles.clone();
        tidy(&mut styles);
        assert_eq!(styles, before);
        for wrong in [json!("none"), json!({ "u_1": {} })] {
            let mut dropped = Vec::new();
            assert!(read(wrong, Value::Null, &mut dropped).is_empty());
            assert_eq!(dropped, ["styles"]);
        }
    }

    #[test]
    fn a_file_with_thousands_of_styles_is_not_taken_seriously() {
        let list = (0..5000).map(|n| json!({ "id": format!("u_{n}"), "name": "x", "look": {} })).collect();
        let mut dropped = Vec::new();
        assert_eq!(read(list, Value::Null, &mut dropped).len(), MOST);
        assert_eq!(dropped, ["styles[101…]"]);
    }

    #[test]
    fn a_changed_copy_survives_an_older_version_that_had_no_room_for_it() {
        let copy = Style { from: Some("neon".into()), ..style("u_first_neon", &super::super::copy_name("neon")) };
        let changed = Style { design: Some(json!({ "flow": { "gap": 3 } })), look: None, ..copy.clone() };
        let designs = |s: &Style| there_and_back(std::slice::from_ref(s)).0["designs"].take();
        assert_eq!(read(json!([]), designs(&changed), &mut Vec::new()), [changed]);
        // One that nobody has changed is made again when it is needed, and other styles are deleted.
        assert!(read(json!([]), designs(&copy), &mut Vec::new()).is_empty());
        assert!(read(json!([]), json!({ "u_5": { "design": {} } }), &mut Vec::new()).is_empty());
    }

    #[test]
    fn two_programs_with_the_same_styles() {
        let base = [style("u_1", "One"), style("u_2", "Two"), style("u_3", "Three"), style("u_4", "Four")];
        // Here: one renamed, one deleted, one new. There: another one renamed, one deleted, one new.
        let mine = [style("u_1", "One!"), base[1].clone(), base[3].clone(), style("u_5", "Mine")];
        let theirs = [base[0].clone(), style("u_2", "Two!"), base[2].clone(), style("u_6", "Theirs")];
        let mut lost = false;
        let names = |styles: Vec<Style>| styles.into_iter().map(|s| s.name).collect::<Vec<_>>();
        assert_eq!(names(merge(&base, &mine, &theirs, &mut lost)), ["One!", "Two!", "Mine", "Theirs"]);
        assert!(!lost);
        // The same one on both sides.
        let theirs = [style("u_1", "One?"), base[1].clone(), base[3].clone()];
        assert_eq!(names(merge(&base, &mine, &theirs, &mut lost)), ["One!", "Two", "Four", "Mine"]);
        assert!(lost);
        // Changed here and deleted there: it stays. Nothing of the other side is lost by that.
        lost = false;
        assert_eq!(names(merge(&base[..1], &mine[..1], &[], &mut lost)), ["One!"]);
        assert!(!lost);
        // Deleted here and changed there: it goes, and that is a loss.
        assert!(merge(&base[..1], &[], &theirs[..1], &mut lost).is_empty());
        assert!(lost);
    }

    #[test]
    fn what_could_not_be_read_is_put_back() {
        let known = [style("u_1", "One"), style("u_2", "Two"), style("u_3", "Three")];
        let renamed = style("u_3", "Three!");
        let mut styles = vec![style("u_2", ""), renamed.clone()];
        restore(&mut styles, &known, &["styles[1]".into(), "styles.u_2".into()]);
        assert_eq!(styles, [known[0].clone(), known[1].clone(), renamed.clone()]);
        let mut styles = vec![known[0].clone(), known[1].clone(), renamed];
        restore(&mut styles, &known, &["designs".into()]);
        assert_eq!(styles, known);
    }

    #[test]
    fn ids_are_never_used_twice() {
        let mut styles = Vec::new();
        for _ in 0..50 {
            let id = new_id(&styles);
            assert!(is_id(&id) && styles.iter().all(|s: &Style| s.id != id), "{id}");
            styles.push(style(&id, "x"));
        }
        for bad in ["", "u_", "neon", "u_a b", "u_../x", &format!("u_{}", "a".repeat(31))] {
            assert!(!is_id(bad), "{bad}");
        }
    }
}
