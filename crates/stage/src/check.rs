//! What is wrong with a design that somebody has written by hand.
//!
//! Reading a design never fails: whatever makes no sense in it becomes the default
//! ([`crate::design::node`]). That is right for somebody who only opens a style. Whoever writes
//! one, a designer or a program, has to know about it, so [`check`] names every place that is not
//! taken the way it was written, and says why.

use std::fmt;

use serde_json::{Map, Value, json};

use crate::design::node::{key, number};
use crate::design::var::{Formula, Trouble};
use crate::design::{By, Choice, Design, Ink, Node, Over};

mod guide;

pub use guide::guide;

/// Nobody reads more than these.
const MOST: usize = 200;
/// The colours of a gradient and of a palette, and the limits of a gradient's settings.
const STOPS: usize = 8;
const PALETTE: usize = 24;
const ANGLE: [f32; 2] = [-360.0, 360.0];
const RUN: [f32; 2] = [-5.0, 5.0];

/// One place of a design that is not taken as it stands there.
#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    /// The way to it: `card.frame.radius`, `special[1].when.events[0]`.
    pub at: String,
    pub what: Wrong,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Wrong {
    /// There is no setting of this name. The one that was probably meant, if one is like it.
    Unknown(Option<String>),
    /// Another kind of value belongs here.
    Kind(Wanted),
    /// A number beyond these limits: the nearer one is taken.
    Beyond([f32; 2]),
    /// None of the names that are possible here.
    Name { given: String, options: Vec<String> },
    /// This name stands in the list already.
    Twice(String),
    /// More characters than these: the rest is cut off.
    Long(usize),
    /// More entries than these: the rest is left out.
    Many(usize),
    /// Line breaks and the like are left out.
    Breaks,
    /// This is no colour.
    Colour(String),
    /// The formula makes no sense.
    Formula(Trouble),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wanted {
    /// `{ … }`
    Object,
    /// `[ … ]`
    List,
    Number,
    /// `true` or `false`
    Switch,
    Text,
    /// `"#rrggbb"`
    Colour,
    /// A colour, the name of one, a gradient or a palette.
    Paint,
    /// A number, two of them, or a formula.
    Moving,
}

impl fmt::Display for Problem {
    /// For whoever makes the presets of the plugin.
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}: ", if self.at.is_empty() { "the design" } else { &self.at })?;
        match &self.what {
            Wrong::Unknown(None) => write!(f, "there is no such setting"),
            Wrong::Unknown(Some(like)) => write!(f, "there is no such setting; {like}?"),
            Wrong::Kind(wanted) => write!(
                f,
                "{} belongs here",
                match wanted {
                    Wanted::Object => "an object { … }",
                    Wanted::List => "a list [ … ]",
                    Wanted::Number => "a number",
                    Wanted::Switch => "true or false",
                    Wanted::Text => "a text",
                    Wanted::Colour => "a colour like \"#ffcc00\"",
                    Wanted::Paint => "a colour, { \"fade\": [ … ] } or { \"any\": [ … ] }",
                    Wanted::Moving => "a number, a pair [from, to] or a formula",
                }
            ),
            Wrong::Beyond([min, max]) => write!(f, "only {min} to {max} is possible"),
            Wrong::Name { given, options } => write!(f, "\"{given}\" is none of {}", options.join(", ")),
            Wrong::Twice(name) => write!(f, "\"{name}\" is there twice"),
            Wrong::Long(max) => write!(f, "longer than {max} characters"),
            Wrong::Many(max) => write!(f, "more than {max}"),
            Wrong::Breaks => write!(f, "no line breaks and the like"),
            Wrong::Colour(given) => write!(f, "\"{given}\" is no colour"),
            Wrong::Formula(trouble) => match trouble {
                Trouble::Empty => write!(f, "the formula is empty"),
                Trouble::TooLong => write!(f, "the formula is too long"),
                Trouble::TooDeep => write!(f, "the formula has too many brackets in each other"),
                Trouble::Unexpected(at) => write!(f, "the formula makes no sense from character {} on", at + 1),
                Trouble::Unknown(at) => write!(f, "the formula has an unknown name at character {}", at + 1),
            },
        }
    }
}

/// What a design may hold: [`Design::schema`], with a note on which part of the design the
/// `changes` of a special message belong to (`"of": "card"`). There the same settings are possible
/// as in that part, and only those that differ from it are written down.
pub fn schema() -> Value {
    let mut schema = Design::schema();
    if let Some(fields) = schema.as_object_mut() {
        name_changes(fields);
    }
    schema
}

fn name_changes(fields: &mut Map<String, Value>) {
    for (name, field) in fields {
        if field["kind"] == "changes" {
            field["of"] = json!(name);
        } else if let Some(Value::Object(inner)) = field.get_mut("node") {
            name_changes(inner);
        }
    }
}

/// Everything in `design` that is not taken the way it was written, in the order of the document.
pub fn check(design: &Value) -> Vec<Problem> {
    let schema = Design::schema();
    let mut checker = Checker { schema: &schema, changes: false, found: Vec::new() };
    checker.node("", design, &schema);
    checker.found
}

struct Checker<'a> {
    schema: &'a Value,
    /// Inside the changes of a special message, which are cleaned without what they are laid over.
    changes: bool,
    found: Vec<Problem>,
}

/// The names in a list of the schema.
fn names(list: &Value) -> Vec<&str> {
    list.as_array().into_iter().flatten().filter_map(Value::as_str).collect()
}

fn join(at: &str, name: &str) -> String {
    if at.is_empty() { name.to_string() } else { format!("{at}.{name}") }
}

impl Checker<'_> {
    fn say(&mut self, at: &str, what: Wrong) {
        if self.found.len() < MOST {
            self.found.push(Problem { at: at.to_string(), what });
        }
    }

    fn node(&mut self, at: &str, value: &Value, fields: &Value) {
        let (Some(object), Some(fields)) = (value.as_object(), fields.as_object()) else {
            return self.say(at, Wrong::Kind(Wanted::Object));
        };
        for (name, value) in object {
            let at = join(at, name);
            match fields.get(name) {
                Some(field) => self.field(&at, name, value, field),
                None => self.say(&at, Wrong::Unknown(like(name, fields.keys().map(String::as_str)))),
            }
        }
    }

    fn field(&mut self, at: &str, name: &str, value: &Value, field: &Value) {
        let limits = ["min", "max"].map(|k| field[k].as_f64().unwrap_or_default() as f32);
        let count = |k: &str| field[k].as_u64().unwrap_or_default() as usize;
        match field["kind"].as_str().unwrap_or_default() {
            "number" => self.number(at, value, limits),
            "flag" if !value.is_boolean() => self.say(at, Wrong::Kind(Wanted::Switch)),
            "words" => self.words(at, value, count("max")),
            "pick" => self.pick(at, value, &names(&field["options"])),
            "several" => {
                let options = names(&field["options"]);
                let mut before: Vec<&str> = Vec::new();
                self.list(at, value, options.len(), |this, at, value| {
                    this.pick(at, value, &options);
                    if let Some(name) = value.as_str() {
                        if before.contains(&name) {
                            this.say(at, Wrong::Twice(name.to_string()));
                        }
                        before.push(name);
                    }
                });
            }
            // One text with commas is a list, too.
            "wordList" if value.is_string() => {}
            "wordList" => {
                let max = count("max");
                self.list(at, value, count("count"), |this, at, value| this.words(at, value, max));
            }
            "node" => self.node(at, value, &field["node"]),
            "many" => self.list(at, value, count("max"), |this, at, value| this.node(at, value, &field["node"])),
            "changes" => {
                let schema = self.schema;
                self.changes = true;
                self.node(at, value, &schema[name]["node"]);
                self.changes = false;
            }
            "paint" => self.paint(at, value, !self.changes && field["default"].get("fade").is_some()),
            "color" => match value.as_str() {
                Some(s) if matches!(Ink::parse(s), Some(Ink::Rgba(_))) => {}
                Some(s) => self.say(at, Wrong::Colour(s.to_string())),
                None => self.say(at, Wrong::Kind(Wanted::Colour)),
            },
            "var" => self.moving(at, value, limits),
            _ => {}
        }
    }

    fn list<'v>(&mut self, at: &str, value: &'v Value, max: usize, mut each: impl FnMut(&mut Self, &str, &'v Value)) {
        let Some(list) = value.as_array() else { return self.say(at, Wrong::Kind(Wanted::List)) };
        if list.len() > max {
            self.say(at, Wrong::Many(max));
        }
        for (n, value) in list.iter().enumerate().take(max) {
            each(self, &format!("{at}[{n}]"), value);
        }
    }

    fn number(&mut self, at: &str, value: &Value, limits: [f32; 2]) {
        match value.as_f64() {
            Some(v) if (v as f32) < limits[0] || (v as f32) > limits[1] => self.say(at, Wrong::Beyond(limits)),
            Some(_) => {}
            None => self.say(at, Wrong::Kind(Wanted::Number)),
        }
    }

    fn words(&mut self, at: &str, value: &Value, max: usize) {
        let Some(words) = value.as_str() else { return self.say(at, Wrong::Kind(Wanted::Text)) };
        if words.chars().any(char::is_control) {
            self.say(at, Wrong::Breaks);
        }
        if words.chars().count() > max {
            self.say(at, Wrong::Long(max));
        }
    }

    fn pick(&mut self, at: &str, value: &Value, options: &[&str]) {
        match value.as_str() {
            Some(given) if options.contains(&given) => {}
            Some(given) => {
                let options = options.iter().map(|o| (*o).to_string()).collect();
                self.say(at, Wrong::Name { given: given.to_string(), options });
            }
            None => self.say(at, Wrong::Kind(Wanted::Text)),
        }
    }

    /// `half`: there is a gradient already, so a new angle alone means something.
    fn paint(&mut self, at: &str, value: &Value, half: bool) {
        let object = match value {
            Value::String(s) if Ink::parse(s).is_none() => return self.say(at, Wrong::Colour(s.clone())),
            Value::String(_) => return,
            Value::Object(object) if object.contains_key("any") || object.contains_key("fade") || half => object,
            _ => return self.say(at, Wrong::Kind(Wanted::Paint)),
        };
        // With both of them the gradient is taken.
        let palette = !object.contains_key("fade") && object.contains_key("any");
        for (name, value) in object {
            let at = join(at, name);
            match (name.as_str(), palette) {
                ("any", true) => self.inks(&at, value, PALETTE),
                ("by", true) => self.pick(&at, value, &By::ALL.iter().map(|c| c.name()).collect::<Vec<_>>()),
                ("fade", false) => self.inks(&at, value, STOPS),
                ("angle", false) => self.number(&at, value, ANGLE),
                ("run", false) => self.number(&at, value, RUN),
                ("over", false) => self.pick(&at, value, &Over::ALL.iter().map(|c| c.name()).collect::<Vec<_>>()),
                (_, true) => self.say(&at, Wrong::Unknown(like(name, ["any", "by"].into_iter()))),
                (_, false) => self.say(&at, Wrong::Unknown(like(name, ["fade", "angle", "run", "over"].into_iter()))),
            }
        }
    }

    fn inks(&mut self, at: &str, value: &Value, max: usize) {
        if value.as_array().is_some_and(Vec::is_empty) {
            return self.say(at, Wrong::Kind(Wanted::Paint));
        }
        self.list(at, value, max, |this, at, value| match value.as_str() {
            Some(s) if Ink::parse(s).is_some() => {}
            Some(s) => this.say(at, Wrong::Colour(s.to_string())),
            None => this.say(at, Wrong::Kind(Wanted::Colour)),
        });
    }

    fn moving(&mut self, at: &str, value: &Value, limits: [f32; 2]) {
        match value {
            Value::Number(_) => self.number(at, value, limits),
            Value::Array(two) if two.len() == 2 && two.iter().all(Value::is_number) => {
                for (n, value) in two.iter().enumerate() {
                    self.number(&format!("{at}[{n}]"), value, limits);
                }
            }
            Value::String(s) => match s.trim().parse::<f32>() {
                Ok(v) if v.is_finite() => self.number(at, &number(v), limits),
                _ => {
                    if let Err(trouble) = Formula::new(s) {
                        self.say(at, Wrong::Formula(trouble));
                    }
                }
            },
            _ => self.say(at, Wrong::Kind(Wanted::Moving)),
        }
    }
}

/// The name that was probably meant: one that differs in little.
fn like<'a>(given: &str, names: impl Iterator<Item = &'a str>) -> Option<String> {
    let plain = |s: &str| -> Vec<char> { key(s).chars().flat_map(char::to_lowercase).collect() };
    let given = plain(given);
    names
        .map(|name| (steps(&given, &plain(name)), name))
        .filter(|(steps, name)| *steps <= name.len().div_ceil(4))
        .min_by_key(|(steps, _)| *steps)
        .map(|(_, name)| name.to_string())
}

/// How many letters have to be changed, added or left out to get from one word to the other.
fn steps(from: &[char], to: &[char]) -> usize {
    let mut row: Vec<usize> = (0..=to.len()).collect();
    for (i, a) in from.iter().enumerate() {
        let mut before = std::mem::replace(&mut row[0], i + 1);
        for (j, b) in to.iter().enumerate() {
            let changed = before + usize::from(a != b);
            before = row[j + 1];
            row[j + 1] = changed.min(row[j] + 1).min(before + 1);
        }
    }
    row[to.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(design: Value) -> Vec<String> {
        check(&design).iter().map(Problem::to_string).collect()
    }

    #[test]
    fn a_good_design_has_no_problems() {
        assert_eq!(check(&json!({})), []);
        assert_eq!(check(&Design::default().write_full()), []);
        let good = json!({
            "colors": { "accent": "#fc0" },
            "card": { "parts": ["name", "value"], "frame": { "wash": { "angle": 90 }, "paint": "accent" },
                      "text": { "face": { "paint": { "fade": ["user", "#ff0080"], "over": "line" } } } },
            "motion": { "arrive": { "x": "-W/2", "y": [-10, 10], "turn": -8 } },
            "special": [{ "when": { "words": ["gg"] }, "card": { "frame": { "paint": { "any": ["#fff", "#000"] } } } }]
        });
        assert_eq!(found(good.clone()), [] as [&str; 0]);
        // What is good stays as it is.
        assert_eq!(found(Design::read(&good).write()), [] as [&str; 0]);
    }

    #[test]
    fn everything_that_is_wrong_is_named_with_its_place() {
        assert_eq!(
            found(json!({
                "card": { "frame": { "raduis": 5, "radius": 500, "alpha": "50", "sharp": ["topLeft", "topLeft", "top"] },
                          "plan": "Stack", "decor": 5, "text": "x" },
                "colours": {},
                "flow": { "whole": 1 },
                "scene": { "layers": [{ "text": "a\nb" }, 7] }
            })),
            [
                "card.decor: a list [ … ] belongs here",
                "card.frame.alpha: a number belongs here",
                "card.frame.radius: only 0 to 200 is possible",
                "card.frame.raduis: there is no such setting; radius?",
                "card.frame.sharp[1]: \"topLeft\" is there twice",
                "card.frame.sharp[2]: \"top\" is none of topLeft, topRight, bottomLeft, bottomRight",
                "card.plan: \"Stack\" is none of line, stack, columns, side, over",
                "card.text: an object { … } belongs here",
                "colours: there is no such setting; colors?",
                "flow.whole: true or false belongs here",
                "scene.layers[0].text: no line breaks and the like",
                "scene.layers[1]: an object { … } belongs here",
            ]
        );
        assert_eq!(found(json!([])), ["the design: an object { … } belongs here"]);
    }

    #[test]
    fn paints_and_moving_numbers_are_checked_too() {
        assert_eq!(
            found(json!({
                "colors": { "accent": "user", "base": 5 },
                "card": { "frame": { "paint": "red", "borderPaint": { "angle": 90 },
                    "wash": { "fade": ["#fff", "blue"], "angel": 5, "angle": 900, "over": "everything" } },
                    "text": { "face": { "paint": { "any": [], "by": "person" } } } },
                "motion": { "arrive": { "x": "sin(", "y": "foo*2", "scale": [50, 5000], "turn": [1, 2, 3], "alpha": "" } }
            })),
            [
                "card.frame.borderPaint: a colour, { \"fade\": [ … ] } or { \"any\": [ … ] } belongs here",
                "card.frame.paint: \"red\" is no colour",
                "card.frame.wash.angel: there is no such setting; angle?",
                "card.frame.wash.angle: only -360 to 360 is possible",
                "card.frame.wash.fade[1]: \"blue\" is no colour",
                "card.frame.wash.over: \"everything\" is none of all, line, word, letter",
                "card.text.face.paint.any: a colour, { \"fade\": [ … ] } or { \"any\": [ … ] } belongs here",
                "colors.accent: \"user\" is no colour",
                "colors.base: a colour like \"#ffcc00\" belongs here",
                "motion.arrive.alpha: the formula is empty",
                "motion.arrive.scale[1]: only 0 to 1000 is possible",
                "motion.arrive.turn: a number, a pair [from, to] or a formula belongs here",
                "motion.arrive.x: the formula makes no sense from character 5 on",
                "motion.arrive.y: the formula has an unknown name at character 1",
            ]
        );
    }

    #[test]
    fn the_changes_of_special_messages_are_checked_like_what_they_change() {
        assert_eq!(
            found(json!({
                "special": [{ "when": { "roles": ["mod"] }, "card": { "frame": { "padding": 3, "wash": { "angle": 90 } } },
                              "motion": { "arrive": { "ms": -5 } } }],
                "combo": { "card": { "plan": "circle" } }
            })),
            [
                "combo.card.plan: \"circle\" is none of line, stack, columns, side, over",
                "special[0].card.frame.padding: there is no such setting",
                "special[0].card.frame.wash: a colour, { \"fade\": [ … ] } or { \"any\": [ … ] } belongs here",
                "special[0].motion.arrive.ms: only 0 to 5000 is possible",
                "special[0].when.roles[0]: \"mod\" is none of streamer, moderator, vip, subscriber, artist, bot, viewer",
            ]
        );
        // This is why: nothing would be left of it.
        let read = Design::read(&json!({ "special": [{ "card": { "frame": { "wash": { "angle": 90 } } } }] }));
        assert_eq!(read.special[0].card, json!({ "frame": {} }));
        let schema = schema();
        assert_eq!(schema["special"]["node"]["card"]["of"], "card");
        assert_eq!(schema["spot"]["node"]["motion"]["of"], "motion");
        assert_eq!(schema["card"]["kind"], "node");
    }

    #[test]
    fn the_limits_of_colours_are_those_that_hold_when_a_design_is_read() {
        let many = vec!["#fff"; 60];
        let read = |paint: Value| Design::read(&json!({ "card": { "frame": { "paint": paint } } })).write();
        let paint = |paint: Value| read(paint)["card"]["frame"]["paint"].clone();
        assert_eq!(paint(json!({ "fade": many }))["fade"].as_array().unwrap().len(), STOPS);
        assert_eq!(paint(json!({ "any": many }))["any"].as_array().unwrap().len(), PALETTE);
        let far = paint(json!({ "fade": ["#fff", "#000"], "angle": 9999, "run": -99 }));
        assert_eq!((far["angle"].as_f64(), far["run"].as_f64()), (Some(ANGLE[1].into()), Some(RUN[0].into())));
        assert_eq!(
            found(json!({ "card": { "frame": { "paint": { "fade": many } } } })),
            ["card.frame.paint.fade: more than 8"]
        );
    }

    #[test]
    fn a_name_that_was_probably_meant_is_found() {
        let names = ["radius", "sharpRadius", "padX", "padY", "alpha", "on"];
        let like = |given: &str| like(given, names.into_iter());
        for (given, meant) in [
            ("raduis", "radius"),
            ("pad_x", "padX"),
            ("padx", "padX"),
            ("Alpha", "alpha"),
            ("sharpradius", "sharpRadius"),
        ] {
            assert_eq!(like(given).as_deref(), Some(meant), "{given}");
        }
        assert_eq!((like("opacity"), like("")), (None, None));
    }
}
