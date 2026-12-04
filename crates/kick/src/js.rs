//! Loose value handling in the style of the Kick web client.
//!
//! Kick's payloads are inconsistent: ids arrive as numbers or strings, counters as numbers,
//! strings or `null`. Event ids are built from these values, and those ids must stay identical to
//! the ones the program has always produced (docks key rows by id, duplicate connectors are
//! deduplicated by id). The helpers here therefore reproduce JavaScript's conversions (`+x`,
//! `String(x)`, truthiness, `JSON.stringify`) instead of inventing new rules.

use std::fmt::Write as _;

use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::Value;

/// JavaScript truthiness.
pub fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(_) | Value::Object(_)) => true,
    }
}

/// `+v`: JavaScript's conversion to a number (`NaN` when there is none).
pub fn number(v: Option<&Value>) -> f64 {
    match v {
        None => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) => {
            let s = s.trim();
            if s.is_empty() { 0.0 } else { s.parse().unwrap_or(f64::NAN) }
        }
        Some(Value::Array(a)) => match a.as_slice() {
            [] => 0.0,
            [one] => number(Some(one)),
            _ => f64::NAN,
        },
        Some(Value::Object(_)) => f64::NAN,
    }
}

/// `+v || 0`.
pub fn number_or_zero(v: Option<&Value>) -> f64 {
    let n = number(v);
    if n.is_nan() { 0.0 } else { n }
}

/// `String(n)` for a number: the shortest digits that read back as `n`, written the way
/// ECMAScript's `Number::toString` does (plain notation from 1e-6 up to 1e21, exponent outside).
pub fn number_text(n: f64) -> String {
    if n.is_nan() {
        return "NaN".into();
    }
    if n.is_infinite() {
        return if n > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    if n == 0.0 {
        return "0".into();
    }
    // `{:e}` gives the shortest round-trip digits as `d[.ddd]e<exp>`.
    let sci = format!("{:e}", n.abs());
    let (mantissa, exp) = sci.split_once('e').unwrap_or((sci.as_str(), "0"));
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let k = digits.len() as i32;
    // The value is 0.<digits> x 10^point.
    let point = exp.parse::<i32>().unwrap_or(0) + 1;
    let mut out = String::from(if n < 0.0 { "-" } else { "" });
    if k <= point && point <= 21 {
        out.push_str(&digits);
        out.extend(std::iter::repeat_n('0', (point - k) as usize));
    } else if 0 < point && point <= 21 {
        let (int, frac) = digits.split_at(point as usize);
        out.push_str(int);
        out.push('.');
        out.push_str(frac);
    } else if -6 < point && point <= 0 {
        out.push_str("0.");
        out.extend(std::iter::repeat_n('0', (-point) as usize));
        out.push_str(&digits);
    } else {
        let (first, rest) = digits.split_at(1);
        out.push_str(first);
        if !rest.is_empty() {
            out.push('.');
            out.push_str(rest);
        }
        let e = point - 1;
        out.push_str(&format!("e{}{}", if e < 0 { '-' } else { '+' }, e.abs()));
    }
    out
}

/// `String(v)`, with `None` standing for `undefined`.
pub fn text(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(Value::Null) => "null".into(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => {
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else if let Some(u) = n.as_u64() {
                u.to_string()
            } else {
                number_text(n.as_f64().unwrap_or(f64::NAN))
            }
        }
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => {
            a.iter().map(|x| if x.is_null() { String::new() } else { text(Some(x)) }).collect::<Vec<_>>().join(",")
        }
        Some(Value::Object(_)) => "[object Object]".into(),
    }
}

/// The value as text when it is truthy (`v || fallback` patterns).
pub fn truthy_text(v: Option<&Value>) -> Option<String> {
    truthy(v).then(|| text(v))
}

/// A string field, only when it really is a string.
pub fn str_of(v: Option<&Value>) -> Option<&str> {
    v.and_then(Value::as_str)
}

/// A `#rgb` … `#rrggbbaa` colour.
pub fn is_color(v: Option<&Value>) -> bool {
    str_of(v).is_some_and(|c| {
        let hex = c.strip_prefix('#').unwrap_or("");
        c.starts_with('#') && (3..=8).contains(&hex.len()) && hex.bytes().all(|b| b.is_ascii_hexdigit())
    })
}

/// Removes one leading `@` (Kick bots carry it in their names).
pub fn strip_at(name: &str) -> &str {
    name.strip_prefix('@').unwrap_or(name)
}

/// The short content hash used inside event ids: `h = h * 31 + code point` in 32 bits, base 36.
pub fn hash36(s: &str) -> String {
    let mut h: u32 = 0;
    for c in s.chars() {
        h = h.wrapping_mul(31).wrapping_add(c as u32);
    }
    radix36(u64::from(h))
}

fn radix36(mut n: u64) -> String {
    let mut digits = Vec::new();
    loop {
        let d = (n % 36) as u8;
        digits.push(if d < 10 { b'0' + d } else { b'a' + d - 10 });
        n /= 36;
        if n == 0 {
            break;
        }
    }
    digits.reverse();
    String::from_utf8(digits).unwrap_or_default()
}

/// `Date.parse` for the ISO 8601 timestamps Kick sends (`2026-10-01T01:29:46Z`,
/// `…+00:00`, up to nanosecond fractions, or a bare date). Times without an offset are read as UTC.
pub fn parse_date_ms(s: &str) -> Option<i64> {
    let s = s.trim();
    let num = |part: &str| -> Option<i64> {
        (!part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())).then(|| part.parse().ok()).flatten()
    };
    let (date, rest) = match s.find(['T', 't', ' ']) {
        Some(i) => (s.get(..i)?, s.get(i + 1..)),
        None => (s, None),
    };
    let mut d = date.split('-');
    let (year, month, day) = (num(d.next()?)?, num(d.next()?)?, num(d.next()?)?);
    if d.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let mut ms = days_from_civil(year, month, day) * 86_400_000;
    let Some(rest) = rest else { return Some(ms) };
    let (clock, offset_ms) = split_offset(rest)?;
    let (hms, frac) = match clock.split_once('.') {
        Some((a, b)) => (a, Some(b)),
        None => (clock, None),
    };
    let mut t = hms.split(':');
    let (h, m) = (num(t.next()?)?, num(t.next()?)?);
    let sec = match t.next() {
        Some(x) => num(x)?,
        None => 0,
    };
    if t.next().is_some() || h > 24 || m > 59 || sec > 59 {
        return None;
    }
    let millis = match frac {
        Some(f) => {
            num(f)?;
            let three: String = f.chars().chain("000".chars()).take(3).collect();
            num(&three)?
        }
        None => 0,
    };
    ms += ((h * 60 + m) * 60 + sec) * 1000 + millis;
    Some(ms - offset_ms)
}

/// Splits `HH:MM:SS[.f]` from a trailing `Z` / `±HH:MM` / `±HHMM`; returns the offset in ms.
fn split_offset(s: &str) -> Option<(&str, i64)> {
    if let Some(clock) = s.strip_suffix(['Z', 'z']) {
        return Some((clock, 0));
    }
    let Some(i) = s.rfind(['+', '-']) else { return Some((s, 0)) };
    let (clock, off) = (s.get(..i)?, s.get(i..)?);
    let sign = if off.starts_with('-') { -1 } else { 1 };
    let digits: String = off.get(1..)?.chars().filter(|c| *c != ':').collect();
    if digits.len() != 4 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let hh: i64 = digits.get(..2)?.parse().ok()?;
    let mm: i64 = digits.get(2..)?.parse().ok()?;
    Some((clock, sign * (hh * 60 + mm) * 60_000))
}

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// A JSON value that remembers the order of object keys, so it can be written back exactly the
/// way `JSON.stringify` would write the parsed original (key order is part of some event ids).
#[derive(Debug, Clone, PartialEq)]
pub enum OrderedJson {
    Null,
    Bool(bool),
    Number(serde_json::Number),
    String(String),
    Array(Vec<OrderedJson>),
    Object(Vec<(String, OrderedJson)>),
}

impl OrderedJson {
    pub fn get(&self, key: &str) -> Option<&OrderedJson> {
        match self {
            OrderedJson::Object(entries) => entries.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn truthy(&self) -> bool {
        match self {
            OrderedJson::Null => false,
            OrderedJson::Bool(b) => *b,
            OrderedJson::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
            OrderedJson::String(s) => !s.is_empty(),
            OrderedJson::Array(_) | OrderedJson::Object(_) => true,
        }
    }

    /// `JSON.stringify(value)`.
    pub fn stringify(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out
    }

    fn write(&self, out: &mut String) {
        match self {
            OrderedJson::Null => out.push_str("null"),
            OrderedJson::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            OrderedJson::Number(n) => out.push_str(&text(Some(&Value::Number(n.clone())))),
            OrderedJson::String(s) => write_string(s, out),
            OrderedJson::Array(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    item.write(out);
                }
                out.push(']');
            }
            OrderedJson::Object(entries) => {
                out.push('{');
                // JavaScript's property order: array-index keys ascending, then the other keys in
                // the order they were written. A repeated key keeps its first position and its last value.
                let mut keys: Vec<&str> = Vec::new();
                for (k, _) in entries {
                    if !keys.contains(&k.as_str()) {
                        keys.push(k);
                    }
                }
                keys.sort_by_key(|k| array_index(k).map_or((1, 0), |i| (0, i)));
                for (i, k) in keys.into_iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write_string(k, out);
                    out.push(':');
                    if let Some(v) = self.get(k) {
                        v.write(out);
                    }
                }
                out.push('}');
            }
        }
    }
}

/// The key as a JavaScript array index (`"0"`, `"17"`; not `"01"` or `"-1"`), which objects list first.
fn array_index(key: &str) -> Option<u32> {
    let canonical = key == "0" || (!key.starts_with('0') && !key.is_empty() && key.bytes().all(|b| b.is_ascii_digit()));
    key.parse::<u32>().ok().filter(|&i| canonical && i < u32::MAX)
}

fn write_string(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

impl<'de> Deserialize<'de> for OrderedJson {
    fn deserialize<D: Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        de.deserialize_any(OrderedVisitor)
    }
}

struct OrderedVisitor;

impl<'de> Visitor<'de> for OrderedVisitor {
    type Value = OrderedJson;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("any JSON value")
    }

    fn visit_unit<E>(self) -> Result<OrderedJson, E> {
        Ok(OrderedJson::Null)
    }
    fn visit_none<E>(self) -> Result<OrderedJson, E> {
        Ok(OrderedJson::Null)
    }
    fn visit_bool<E>(self, v: bool) -> Result<OrderedJson, E> {
        Ok(OrderedJson::Bool(v))
    }
    fn visit_i64<E>(self, v: i64) -> Result<OrderedJson, E> {
        Ok(OrderedJson::Number(v.into()))
    }
    fn visit_u64<E>(self, v: u64) -> Result<OrderedJson, E> {
        Ok(OrderedJson::Number(v.into()))
    }
    fn visit_f64<E>(self, v: f64) -> Result<OrderedJson, E> {
        Ok(serde_json::Number::from_f64(v).map_or(OrderedJson::Null, OrderedJson::Number))
    }
    fn visit_str<E>(self, v: &str) -> Result<OrderedJson, E> {
        Ok(OrderedJson::String(v.to_string()))
    }
    fn visit_string<E>(self, v: String) -> Result<OrderedJson, E> {
        Ok(OrderedJson::String(v))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<OrderedJson, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element()? {
            items.push(item);
        }
        Ok(OrderedJson::Array(items))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<OrderedJson, A::Error> {
        let mut entries = Vec::new();
        while let Some((k, v)) = map.next_entry::<String, OrderedJson>()? {
            entries.push((k, v));
        }
        Ok(OrderedJson::Object(entries))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn conversions_follow_javascript() {
        assert_eq!(number(Some(&json!("7"))), 7.0);
        assert_eq!(number(Some(&json!(null))), 0.0);
        assert!(number(None).is_nan());
        assert!(number(Some(&json!({}))).is_nan());
        assert_eq!(number_or_zero(Some(&json!("x"))), 0.0);
        assert_eq!(text(None), "undefined");
        assert_eq!(text(Some(&json!(12))), "12");
        assert_eq!(text(Some(&json!(1.5))), "1.5");
        assert_eq!(text(Some(&json!(2.0))), "2");
        assert_eq!(text(Some(&json!([1, null, "a"]))), "1,,a");
        assert!(truthy(Some(&json!([]))));
        assert!(!truthy(Some(&json!(0))));
        assert!(is_color(Some(&json!("#75FD46"))));
        assert!(!is_color(Some(&json!("not-a-color"))));
        assert!(!is_color(Some(&json!("#12"))));
    }

    #[test]
    fn hash_matches_the_original() {
        // (h * 31 + code point) >>> 0, base 36, computed with the JavaScript code.
        assert_eq!(hash36(""), "0");
        assert_eq!(hash36("a"), "2p");
        assert_eq!(hash36("OREJON\n"), "1qyjarn");
        assert_eq!(hash36("😀x"), "2de2g");
        assert_eq!(hash36(r#"{"chunk_index":1,"total_chunks":3}"#), "17ak1sp");
        assert_eq!(hash36("Скажи привет\nпривет всем"), "5cih6b");
    }

    #[test]
    fn dates() {
        assert_eq!(parse_date_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_date_ms("2026-10-01T01:29:46Z"), Some(1_790_818_186_000));
        assert_eq!(parse_date_ms("2026-10-01T04:05:24+00:00"), Some(1_790_827_524_000));
        assert_eq!(parse_date_ms("2026-10-01T04:05:24+03:00"), Some(1_790_827_524_000 - 3 * 3_600_000));
        assert_eq!(parse_date_ms("2026-10-01T04:04:37.119079012Z"), Some(1_790_827_477_119));
        assert_eq!(parse_date_ms("2026-10-01"), Some(1_790_812_800_000));
        assert_eq!(parse_date_ms("garbage"), None);
        assert_eq!(parse_date_ms(""), None);
        assert_eq!(parse_date_ms("2026-13-01T00:00:00Z"), None);
    }

    #[test]
    fn ordered_json_keeps_key_order() {
        let v: OrderedJson = serde_json::from_str(r#"{"z":1,"a":[true,null,"q\"\n"],"m":{"b":2.5,"a":-1}}"#).unwrap();
        assert_eq!(v.stringify(), r#"{"z":1,"a":[true,null,"q\"\n"],"m":{"b":2.5,"a":-1}}"#);
    }

    #[test]
    fn ordered_json_lists_index_keys_first_like_javascript() {
        // JSON.stringify(JSON.parse(...)) in JavaScript.
        let v: OrderedJson = serde_json::from_str(r#"{"b":1,"10":2,"a":3,"2":4,"01":5,"-1":6,"b":7}"#).unwrap();
        assert_eq!(v.stringify(), r#"{"2":4,"10":2,"b":7,"a":3,"01":5,"-1":6}"#);
    }

    #[test]
    fn numbers_are_written_like_javascript() {
        // String(x) in JavaScript.
        let cases = [
            (0.0, "0"),
            (-0.0, "0"),
            (7.0, "7"),
            (-2.5, "-2.5"),
            (0.1 + 0.2, "0.30000000000000004"),
            (123_456.789, "123456.789"),
            (1e20, "100000000000000000000"),
            (1e21, "1e+21"),
            (1.5e22, "1.5e+22"),
            (0.000001, "0.000001"),
            (1e-7, "1e-7"),
            (-1.25e-7, "-1.25e-7"),
            (f64::NAN, "NaN"),
            (f64::NEG_INFINITY, "-Infinity"),
        ];
        for (n, want) in cases {
            assert_eq!(number_text(n), want, "{n}");
        }
        assert_eq!(text(Some(&json!(1e21))), "1e+21");
    }
}
