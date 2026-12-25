//! How a design document is read, checked and described.
//!
//! A design comes from a file a stranger may have shared, from an older version of the plugin or
//! from the editor in the middle of a drag, so reading never fails: a missing or impossible value
//! becomes the default, a number outside its limits is pulled back, an unknown key is dropped.
//!
//! Every structure of the document is declared once with [`node!`]. That one declaration gives
//! the Rust type, its defaults, reading, writing (only what differs from the defaults), checking
//! of partial documents and the description the editor draws its controls from.

use serde_json::{Map, Value, json};

use super::paint::Paint;

/// A part of the document: an object with known fields.
pub trait Node: Sized + Default + PartialEq + Clone {
    fn read(value: &Value) -> Self;
    /// Only the fields that differ from the defaults.
    fn write(&self) -> Value;
    /// Every field, defaults included.
    fn write_full(&self) -> Value;
    /// A partial document with everything unknown or impossible removed.
    fn clean(value: &Value) -> Value;
    /// The fields with their kinds, limits and defaults.
    fn schema() -> Value;
    /// Goes over every paint in it.
    fn paints(&mut self, each: &mut dyn FnMut(&mut Paint));
}

/// How one field is read, written and described.
pub trait Kind<T> {
    fn read(&self, value: Option<&Value>, default: T) -> T;
    fn write(&self, value: &T) -> Value;
    fn write_full(&self, value: &T) -> Value {
        self.write(value)
    }
    /// The field's value in a partial document, or nothing when it makes no sense.
    fn clean(&self, value: &Value) -> Option<Value>;
    fn schema(&self, default: &T) -> Value;
    /// Goes over every paint in the field.
    fn paints(&self, _value: &mut T, _each: &mut dyn FnMut(&mut Paint)) {}
}

/// `out_cubic` → `outCubic`: Rust field names to document keys.
pub fn key(field: &str) -> String {
    let mut out = String::with_capacity(field.len());
    let mut up = false;
    for c in field.chars() {
        if c == '_' {
            up = true;
        } else if up {
            out.extend(c.to_uppercase());
            up = false;
        } else {
            out.push(c);
        }
    }
    out
}

/// Whole numbers without a trailing `.0`, others with at most three digits after the point.
pub fn number(v: f32) -> Value {
    let v = (f64::from(v) * 1000.0).round() / 1000.0;
    if v.fract() == 0.0 && v.abs() < 1e9 { json!(v as i64) } else { json!(v) }
}

/// A gradient or a palette.
fn whole(v: &Value) -> bool {
    v.get("fade").or(v.get("any")).is_some_and(Value::is_array)
}

/// Lays `patch` over `base`: objects are merged key by key, everything else is replaced. So is a
/// gradient or a palette by another one: half of the one and half of the other are neither.
pub fn merge(base: &mut Value, patch: &Value) {
    match (base, patch) {
        (Value::Object(base), Value::Object(patch)) => {
            for (k, v) in patch {
                match base.get_mut(k) {
                    Some(slot @ Value::Object(_)) if v.is_object() && !whole(v) => merge(slot, v),
                    _ => {
                        base.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        (base, patch) => *base = patch.clone(),
    }
}

/// `node` with `patch` laid over it.
pub fn patched<N: Node>(node: &N, patch: &Value) -> N {
    let mut full = node.write_full();
    merge(&mut full, patch);
    N::read(&full)
}

/// A number between two limits; `step` is what one notch of its slider changes.
pub struct Number(pub f32, pub f32, pub f32, pub &'static str);

pub const fn num(min: f32, max: f32, step: f32, unit: &'static str) -> Number {
    Number(min, max, step, unit)
}

fn as_number(value: &Value) -> Option<f32> {
    let v = match value {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => s.trim().parse::<f64>().ok()?,
        _ => return None,
    };
    v.is_finite().then_some(v as f32)
}

impl Kind<f32> for Number {
    fn read(&self, value: Option<&Value>, default: f32) -> f32 {
        value.and_then(as_number).map_or(default, |v| v.clamp(self.0, self.1))
    }
    fn write(&self, value: &f32) -> Value {
        number(*value)
    }
    fn clean(&self, value: &Value) -> Option<Value> {
        as_number(value).map(|v| number(v.clamp(self.0, self.1)))
    }
    fn schema(&self, default: &f32) -> Value {
        json!({ "kind": "number", "min": number(self.0), "max": number(self.1), "step": number(self.2),
                "unit": self.3, "default": number(*default) })
    }
}

/// On or off.
pub struct Flag;

pub const fn flag() -> Flag {
    Flag
}

impl Kind<bool> for Flag {
    fn read(&self, value: Option<&Value>, default: bool) -> bool {
        value.and_then(Value::as_bool).unwrap_or(default)
    }
    fn write(&self, value: &bool) -> Value {
        json!(value)
    }
    fn clean(&self, value: &Value) -> Option<Value> {
        value.as_bool().map(Value::Bool)
    }
    fn schema(&self, default: &bool) -> Value {
        json!({ "kind": "flag", "default": default })
    }
}

/// A short text without control characters.
pub struct Words {
    max: usize,
    /// Whether spaces at the ends mean something.
    ends: bool,
}

pub const fn words(max: usize) -> Words {
    Words { max, ends: false }
}

/// The same for something written right next to other text: "★ ", ": ".
pub const fn ends(max: usize) -> Words {
    Words { max, ends: true }
}

fn as_words(value: &Value, max: usize) -> Option<String> {
    let s: String = value.as_str()?.chars().filter(|c| !c.is_control()).take(max).collect();
    Some(s.trim().to_string())
}

impl Words {
    fn parse(&self, value: &Value) -> Option<String> {
        if self.ends {
            return Some(value.as_str()?.chars().filter(|c| !c.is_control()).take(self.max).collect());
        }
        as_words(value, self.max)
    }
}

impl Kind<String> for Words {
    fn read(&self, value: Option<&Value>, default: String) -> String {
        value.and_then(|v| self.parse(v)).unwrap_or(default)
    }
    fn write(&self, value: &String) -> Value {
        json!(value)
    }
    fn clean(&self, value: &Value) -> Option<Value> {
        self.parse(value).map(Value::String)
    }
    fn schema(&self, default: &String) -> Value {
        json!({ "kind": "words", "max": self.max, "default": default })
    }
}

/// One of a fixed set of names.
pub trait Choice: Copy + PartialEq + 'static {
    const ALL: &'static [Self];
    fn name(self) -> &'static str;
    fn parse(s: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|c| c.name() == s)
    }
}

pub struct Pick;

pub const fn pick() -> Pick {
    Pick
}

impl<C: Choice> Kind<C> for Pick {
    fn read(&self, value: Option<&Value>, default: C) -> C {
        value.and_then(Value::as_str).and_then(C::parse).unwrap_or(default)
    }
    fn write(&self, value: &C) -> Value {
        json!(value.name())
    }
    fn clean(&self, value: &Value) -> Option<Value> {
        value.as_str().and_then(C::parse).map(|c| json!(c.name()))
    }
    fn schema(&self, default: &C) -> Value {
        json!({ "kind": "pick", "options": C::ALL.iter().map(|c| c.name()).collect::<Vec<_>>(),
                "default": default.name() })
    }
}

/// Several of a fixed set of names, in an order of the person's choosing, each at most once.
pub struct Several;

pub const fn several() -> Several {
    Several
}

fn as_several<C: Choice>(value: &Value) -> Option<Vec<C>> {
    let mut out: Vec<C> = Vec::new();
    for c in value.as_array()?.iter().filter_map(Value::as_str).filter_map(C::parse) {
        if !out.contains(&c) {
            out.push(c);
        }
    }
    Some(out)
}

impl<C: Choice> Kind<Vec<C>> for Several {
    fn read(&self, value: Option<&Value>, default: Vec<C>) -> Vec<C> {
        value.and_then(as_several).unwrap_or(default)
    }
    fn write(&self, value: &Vec<C>) -> Value {
        json!(value.iter().map(|c| c.name()).collect::<Vec<_>>())
    }
    fn clean(&self, value: &Value) -> Option<Value> {
        as_several::<C>(value).map(|v| self.write(&v))
    }
    fn schema(&self, default: &Vec<C>) -> Value {
        json!({ "kind": "several", "options": C::ALL.iter().map(|c| c.name()).collect::<Vec<_>>(),
                "default": self.write(default) })
    }
}

/// A list of short texts: words, names. One text with commas is such a list, too.
pub struct WordList(pub usize, pub usize);

pub const fn word_list(count: usize, max: usize) -> WordList {
    WordList(count, max)
}

impl WordList {
    fn list(&self, value: &Value) -> Option<Vec<String>> {
        let all: Vec<Value> = match value {
            Value::String(s) => s.split([',', '\n']).map(|s| json!(s)).collect(),
            _ => value.as_array()?.clone(),
        };
        let all = all.iter().filter_map(|v| as_words(v, self.1)).filter(|s| !s.is_empty());
        Some(all.take(self.0).collect())
    }
}

impl Kind<Vec<String>> for WordList {
    fn read(&self, value: Option<&Value>, default: Vec<String>) -> Vec<String> {
        value.and_then(|v| self.list(v)).unwrap_or(default)
    }
    fn write(&self, value: &Vec<String>) -> Value {
        json!(value)
    }
    fn clean(&self, value: &Value) -> Option<Value> {
        self.list(value).map(|v| json!(v))
    }
    fn schema(&self, default: &Vec<String>) -> Value {
        json!({ "kind": "wordList", "count": self.0, "max": self.1, "default": default })
    }
}

/// A nested object.
pub struct Inner;

pub const fn inner() -> Inner {
    Inner
}

impl<N: Node> Kind<N> for Inner {
    fn read(&self, value: Option<&Value>, default: N) -> N {
        // The defaults of a nested object may differ from those of its type (a name is bold, a
        // text is not), so what is missing comes from this field's default.
        match value {
            Some(v @ Value::Object(_)) => patched(&default, v),
            _ => default,
        }
    }
    fn write(&self, value: &N) -> Value {
        value.write_full()
    }
    fn clean(&self, value: &Value) -> Option<Value> {
        value.is_object().then(|| N::clean(value))
    }
    fn schema(&self, default: &N) -> Value {
        json!({ "kind": "node", "node": N::schema(), "default": default.write_full() })
    }
    fn paints(&self, value: &mut N, each: &mut dyn FnMut(&mut Paint)) {
        value.paints(each);
    }
}

/// A list of objects.
pub struct Many<N> {
    max: usize,
    /// Has a last look at what was read, and at what was written.
    after: fn(&Value, N) -> N,
}

pub const fn many<N>(max: usize) -> Many<N> {
    Many { max, after: |_, node| node }
}

pub const fn many_then<N>(max: usize, after: fn(&Value, N) -> N) -> Many<N> {
    Many { max, after }
}

impl<N: Node> Many<N> {
    fn all(&self, list: &[Value]) -> Vec<N> {
        list.iter().filter(|v| v.is_object()).take(self.max).map(|v| (self.after)(v, N::read(v))).collect()
    }
}

impl<N: Node> Kind<Vec<N>> for Many<N> {
    fn read(&self, value: Option<&Value>, default: Vec<N>) -> Vec<N> {
        value.and_then(Value::as_array).map_or(default, |list| self.all(list))
    }
    fn write(&self, value: &Vec<N>) -> Value {
        Value::Array(value.iter().map(Node::write).collect())
    }
    fn write_full(&self, value: &Vec<N>) -> Value {
        Value::Array(value.iter().map(Node::write_full).collect())
    }
    fn clean(&self, value: &Value) -> Option<Value> {
        value.as_array().map(|list| self.write(&self.all(list)))
    }
    fn schema(&self, default: &Vec<N>) -> Value {
        json!({ "kind": "many", "max": self.max, "node": N::schema(), "default": self.write_full(default) })
    }
    fn paints(&self, value: &mut Vec<N>, each: &mut dyn FnMut(&mut Paint)) {
        value.iter_mut().for_each(|n| n.paints(each));
    }
}

/// A partial `N`: only the settings that differ from the ordinary ones.
pub struct Changes<N>(std::marker::PhantomData<N>);

pub const fn changes<N: Node>() -> Changes<N> {
    Changes(std::marker::PhantomData)
}

impl<N: Node> Kind<Value> for Changes<N> {
    fn read(&self, value: Option<&Value>, default: Value) -> Value {
        value.and_then(|v| self.clean(v)).unwrap_or(default)
    }
    fn write(&self, value: &Value) -> Value {
        value.clone()
    }
    fn clean(&self, value: &Value) -> Option<Value> {
        value.is_object().then(|| N::clean(value))
    }
    fn schema(&self, _default: &Value) -> Value {
        json!({ "kind": "changes" })
    }
}

/// Used by [`node!`]: writes `value` unless it equals the default.
pub fn put<T: PartialEq>(map: &mut Map<String, Value>, name: &str, kind: &impl Kind<T>, value: &T, default: &T) {
    if value != default {
        map.insert(key(name), diff(kind.write(value), kind.write(default)));
    }
}

/// For nested objects: only the keys whose value differs from the default's. What [`merge`] puts in place of
/// something else has to say everything.
fn diff(value: Value, default: Value) -> Value {
    match (value, default) {
        (value, _) if whole(&value) => value,
        (Value::Object(value), Value::Object(default)) => Value::Object(
            value
                .into_iter()
                .filter_map(|(k, v)| match default.get(&k) {
                    Some(d) if *d == v => None,
                    Some(d) => Some((k, diff(v, d.clone()))),
                    None => Some((k, v)),
                })
                .collect(),
        ),
        (value, _) => value,
    }
}

/// Declares an object of the document. Each field: `name: Type = kind, default;`
macro_rules! node {
    ($(#[$meta:meta])* pub struct $name:ident {
        $( $(#[$about:meta])* $field:ident : $type:ty = $kind:expr, $default:expr; )*
    }) => {
        $(#[$meta])*
        #[derive(Clone, Debug, PartialEq)]
        pub struct $name { $( $(#[$about])* pub $field: $type, )* }

        impl Default for $name {
            fn default() -> Self { $name { $( $field: $default, )* } }
        }

        impl $crate::design::node::Node for $name {
            fn read(value: &serde_json::Value) -> Self {
                use $crate::design::node::{Kind, key};
                let d = Self::default();
                $name { $( $field: Kind::read(&$kind, value.get(key(stringify!($field))), d.$field), )* }
            }
            fn write(&self) -> serde_json::Value {
                let d = Self::default();
                let mut map = serde_json::Map::new();
                $( $crate::design::node::put(&mut map, stringify!($field), &$kind, &self.$field, &d.$field); )*
                serde_json::Value::Object(map)
            }
            fn write_full(&self) -> serde_json::Value {
                use $crate::design::node::{Kind, key};
                let mut map = serde_json::Map::new();
                $( map.insert(key(stringify!($field)), Kind::<$type>::write_full(&$kind, &self.$field)); )*
                serde_json::Value::Object(map)
            }
            fn clean(value: &serde_json::Value) -> serde_json::Value {
                use $crate::design::node::{Kind, key};
                let mut map = serde_json::Map::new();
                $( {
                    let name = key(stringify!($field));
                    if let Some(v) = value.get(&name).and_then(|v| Kind::<$type>::clean(&$kind, v)) {
                        map.insert(name, v);
                    }
                } )*
                serde_json::Value::Object(map)
            }
            fn schema() -> serde_json::Value {
                use $crate::design::node::{Kind, key};
                let d = Self::default();
                let mut map = serde_json::Map::new();
                $( map.insert(key(stringify!($field)), Kind::schema(&$kind, &d.$field)); )*
                serde_json::Value::Object(map)
            }
            fn paints(&mut self, each: &mut dyn FnMut(&mut $crate::design::Paint)) {
                $( $crate::design::node::Kind::<$type>::paints(&$kind, &mut self.$field, each); )*
            }
        }
    };
}

/// Declares a fixed set of names: `Variant = "name"`.
macro_rules! choice {
    ($(#[$meta:meta])* pub enum $name:ident { $( $(#[$about:meta])* $variant:ident = $text:literal ),* $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum $name { $( $(#[$about])* $variant, )* }

        impl $crate::design::node::Choice for $name {
            const ALL: &'static [Self] = &[ $( $name::$variant, )* ];
            fn name(self) -> &'static str {
                match self { $( $name::$variant => $text, )* }
            }
        }
    };
}

pub(crate) use {choice, node};
