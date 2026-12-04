//! `application/x-www-form-urlencoded` bodies and query strings.

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use streamchat_core::net::Request;

/// Everything but the RFC 3986 unreserved characters is escaped.
const ESCAPED: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'~');

/// `a=1&b=x%20y` from name/value pairs.
pub(crate) fn encode(pairs: &[(&str, &str)]) -> String {
    let mut out = String::new();
    for (name, value) in pairs {
        if !out.is_empty() {
            out.push('&');
        }
        out.extend(utf8_percent_encode(name, ESCAPED));
        out.push('=');
        out.extend(utf8_percent_encode(value, ESCAPED));
    }
    out
}

/// A POST carrying `pairs` as a form.
pub(crate) fn post(url: &str, pairs: &[(&str, &str)]) -> Request {
    Request::post(url, encode(pairs)).header("Content-Type", "application/x-www-form-urlencoded")
}

/// `url?pairs`.
pub(crate) fn with_query(url: &str, pairs: &[(&str, &str)]) -> String {
    format!("{url}?{}", encode(pairs))
}
