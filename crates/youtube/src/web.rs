//! Small text helpers for web data: URL pieces, percent-encoding, HTTP dates, JSON in the
//! loosely typed shape YouTube sends (JavaScript truthiness included).

use serde_json::Value;

/// The parts of an absolute `http(s)` URL this crate looks at.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Url<'a> {
    /// Lower-cased host name, without user info or port.
    pub host: String,
    /// The path as written (still percent-encoded), always starting with `/`.
    pub path: &'a str,
    /// The query without `?`, or `""`.
    pub query: &'a str,
}

/// Splits an absolute `http://` or `https://` URL. `None` for anything else or an empty host.
pub(crate) fn split_url(s: &str) -> Option<Url<'_>> {
    let rest = strip_prefix_ci(s, "https://").or_else(|| strip_prefix_ci(s, "http://"))?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = match host_port.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => host_port.split(':').next().unwrap_or(""),
    };
    if host.is_empty() || host.contains(char::is_whitespace) {
        return None;
    }
    let tail = tail.split('#').next().unwrap_or("");
    let (path, query) = tail.split_once('?').unwrap_or((tail, ""));
    let path = if path.is_empty() { "/" } else { path };
    Some(Url { host: host.to_ascii_lowercase(), path, query })
}

fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix).then(|| &s[prefix.len()..])
}

/// `true` when `s` starts with `http://` or `https://` (any case).
pub(crate) fn is_http_url(s: &str) -> bool {
    strip_prefix_ci(s, "https://").is_some() || strip_prefix_ci(s, "http://").is_some()
}

/// The first value of query parameter `name`, decoded like a browser's `URLSearchParams`.
pub(crate) fn query_param(query: &str, name: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        (decode_form(k) == name).then(|| decode_form(v))
    })
}

/// Form decoding: `+` is a space, invalid `%` sequences are kept as they are.
fn decode_form(s: &str) -> String {
    let replaced = s.replace('+', " ");
    percent_decode(&replaced, true).unwrap_or(replaced)
}

/// Percent-decodes `s`. With `lenient` a malformed escape is kept literally; without it the
/// result is `None` (the behaviour of JavaScript's `decodeURIComponent`).
pub(crate) fn percent_decode(s: &str, lenient: bool) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'%' {
            let hex = bytes.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok());
            match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                Some(v) => {
                    out.push(v);
                    i += 3;
                    continue;
                }
                None if !lenient => return None,
                None => {}
            }
        }
        out.push(b);
        i += 1;
    }
    match String::from_utf8(out) {
        Ok(text) => Some(text),
        Err(e) if lenient => Some(String::from_utf8_lossy(e.as_bytes()).into_owned()),
        Err(_) => None,
    }
}

/// JavaScript's `encodeURIComponent`.
pub(crate) fn encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// A YouTube video id: exactly 11 characters of `[A-Za-z0-9_-]`.
pub(crate) fn is_video_id(s: &str) -> bool {
    s.len() == 11 && s.bytes().all(is_id_byte)
}

/// A channel id: `UC` and 22 characters of `[A-Za-z0-9_-]`.
pub(crate) fn is_channel_id(s: &str) -> bool {
    s.len() == 24 && s.starts_with("UC") && s.bytes().all(is_id_byte)
}

fn is_id_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

/// Parses an HTTP date (`Sun, 06 Nov 1994 08:49:37 GMT`) into milliseconds since the epoch.
pub(crate) fn parse_http_date(s: &str) -> Option<i64> {
    let mut it = s.split_whitespace();
    let _weekday = it.next()?;
    let day: i64 = it.next()?.parse().ok()?;
    let month = it.next()?;
    let year: i64 = it.next()?.parse().ok()?;
    let time = it.next()?;
    if !matches!(it.next(), Some("GMT" | "UTC") | None) {
        return None;
    }
    const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let month = MONTHS.iter().position(|m| month.eq_ignore_ascii_case(m))? as i64 + 1;
    let mut hms = time.split(':').map(|p| p.parse::<i64>().ok());
    let (h, m, sec) = (hms.next()??, hms.next()??, hms.next()??);
    if !(1..=31).contains(&day) || h > 23 || m > 59 || sec > 60 {
        return None;
    }
    let days = days_from_civil(year, month, day);
    Some(((days * 24 + h) * 60 + m) * 60_000 + sec * 1000)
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

/// Follows a path of object keys and array indexes.
pub(crate) fn at<'a>(v: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter().try_fold(v, |v, key| match v {
        Value::Object(map) => map.get(*key),
        Value::Array(list) => list.get(key.parse::<usize>().ok()?),
        _ => None,
    })
}

/// JavaScript truthiness.
pub(crate) fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(_) | Value::Object(_)) => true,
    }
}

/// A string or number as text, the way JavaScript would concatenate it; `None` for anything else.
pub(crate) fn text_of(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// [`text_of`] for a value that counts only when truthy (a non-empty string, a non-zero number).
pub(crate) fn truthy_text(v: Option<&Value>) -> Option<String> {
    if truthy(v) { text_of(v) } else { None }
}

/// The value of `"<name>":"…"` in a page's source.
pub(crate) fn scrape_quoted(html: &str, name: &str) -> Option<String> {
    let marker = format!("\"{name}\":\"");
    let start = html.find(&marker)? + marker.len();
    let len = html[start..].find('"')?;
    (len > 0).then(|| html[start..start + len].to_string())
}

/// The `ytInitialData` object embedded in a YouTube page:
/// `var ytInitialData = {…};</script>` or `window["ytInitialData"] = {…};</script>`.
pub(crate) fn scrape_initial_data(html: &str) -> Option<&str> {
    let mut starts: Vec<(usize, usize)> = Vec::new();
    for marker in ["window[\"ytInitialData\"]", "var ytInitialData"] {
        starts.extend(html.match_indices(marker).map(|(i, m)| (i, i + m.len())));
    }
    starts.sort_unstable();
    starts.into_iter().find_map(|(_, after)| {
        let rest = html[after..].trim_start();
        let rest = rest.strip_prefix('=')?.trim_start();
        if !rest.starts_with('{') {
            return None;
        }
        // The shortest `{…};` followed by `</script>` (the object itself may contain "};").
        let mut from = 1;
        while let Some(pos) = rest[from..].find("};") {
            let end = from + pos + 1;
            if rest[end + 1..].trim_start().starts_with("</script>") {
                return Some(&rest[..end]);
            }
            from = end;
        }
        None
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn urls() {
        let u = split_url("HTTPS://user@WWW.YouTube.com:443/watch?v=abc&x=1#t").unwrap();
        assert_eq!(u, Url { host: "www.youtube.com".into(), path: "/watch", query: "v=abc&x=1" });
        assert_eq!(split_url("https://youtu.be").unwrap().path, "/");
        assert!(split_url("https://").is_none());
        assert!(split_url("ftp://x").is_none());
        assert_eq!(query_param("a=1&q=https%3A%2F%2Fx.y%2F%3Fa%3D1+2", "q").as_deref(), Some("https://x.y/?a=1 2"));
        assert_eq!(query_param("a=1", "q"), None);
        assert_eq!(percent_decode("%D0%BC%", true).as_deref(), Some("м%"));
        assert_eq!(percent_decode("%D0%BC%", false), None);
        assert_eq!(encode_component("Мир a+b"), "%D0%9C%D0%B8%D1%80%20a%2Bb");
    }

    #[test]
    fn http_dates() {
        assert_eq!(parse_http_date("Thu, 01 Jan 1970 00:00:00 GMT"), Some(0));
        assert_eq!(parse_http_date("Sun, 06 Nov 1994 08:49:37 GMT"), Some(784_111_777_000));
        assert_eq!(parse_http_date("Fri, 04 Dec 2026 10:00:01 GMT"), Some(1_796_378_401_000));
        assert_eq!(parse_http_date("yesterday"), None);
        assert_eq!(parse_http_date(""), None);
    }

    #[test]
    fn json_helpers() {
        let v = json!({ "a": [{ "b": "x" }], "n": 0, "s": "" });
        assert_eq!(at(&v, &["a", "0", "b"]), Some(&json!("x")));
        assert!(!truthy(at(&v, &["n"])) && !truthy(at(&v, &["s"])) && truthy(at(&v, &["a"])));
        assert_eq!(truthy_text(at(&v, &["a", "0", "b"])).as_deref(), Some("x"));
        assert_eq!(truthy_text(at(&v, &["s"])), None);
    }

    #[test]
    fn page_scraping() {
        let html =
            r#"<script>var ytInitialData = {"a":"};","b":{}};</script><script>"INNERTUBE_API_KEY":"KEY1"</script>"#;
        assert_eq!(scrape_initial_data(html), Some(r#"{"a":"};","b":{}}"#));
        assert_eq!(scrape_quoted(html, "INNERTUBE_API_KEY").as_deref(), Some("KEY1"));
        let html = "<script>window[\"ytInitialData\"] = {\"x\":1};\n</script>";
        assert_eq!(scrape_initial_data(html), Some("{\"x\":1}"));
        assert_eq!(scrape_initial_data("<script>var ytInitialData = null;</script>"), None);
    }
}
