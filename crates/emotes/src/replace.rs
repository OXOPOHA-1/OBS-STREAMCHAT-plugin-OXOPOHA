//! Turning words of a text part into emote parts.

use std::sync::Arc;

use streamchat_core::Part;

use crate::map::EmoteMap;

/// Whitespace as the ECMAScript `\s` class defines it, which is how chat text has always been
/// split into words. This is not `char::is_whitespace`: it includes the byte-order mark (U+FEFF)
/// and leaves out U+0085.
fn is_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}'
    )
}

/// Splits into alternating runs of whitespace and non-whitespace, in order.
fn runs(s: &str) -> impl Iterator<Item = &str> {
    let mut rest = s;
    std::iter::from_fn(move || {
        let first = rest.chars().next()?;
        let space = is_space(first);
        let end = rest.find(|c: char| is_space(c) != space).unwrap_or(rest.len());
        let (run, tail) = rest.split_at(end);
        rest = tail;
        Some(run)
    })
}

/// Replaces words that are emote codes in text parts. A word is whatever sits between
/// whitespace: no punctuation is stripped and the comparison is case-sensitive, so `Kappa!`
/// stays text. The maps are consulted in order and the first hit wins. Other parts pass through.
pub(crate) fn replace_words(parts: Vec<Part>, maps: &[Option<Arc<EmoteMap>>]) -> Vec<Part> {
    let maps: Vec<&EmoteMap> = maps.iter().flatten().map(Arc::as_ref).filter(|m| !m.is_empty()).collect();
    if maps.is_empty() {
        return parts;
    }
    let mut out = Vec::with_capacity(parts.len());
    for part in parts {
        let Part::Text { v } = part else {
            out.push(part);
            continue;
        };
        let mut buf = String::new();
        for tok in runs(&v) {
            match maps.iter().find_map(|m| m.get(tok)) {
                Some(url) => {
                    if !buf.is_empty() {
                        out.push(Part::text(std::mem::take(&mut buf)));
                    }
                    out.push(Part::emote(tok, url));
                }
                None => buf.push_str(tok),
            }
        }
        if !buf.is_empty() {
            out.push(Part::text(buf));
        }
    }
    out
}

fn is_code_char(c: char) -> bool {
    c.is_alphabetic() || c.is_numeric() || c == '_' || c == '-'
}

/// Replaces `:shortcode:` written as text by the learned YouTube custom emoji.
pub(crate) fn replace_shortcodes(parts: Vec<Part>, known: &EmoteMap) -> Vec<Part> {
    if known.is_empty() {
        return parts;
    }
    let mut out = Vec::with_capacity(parts.len());
    for part in parts {
        match part {
            Part::Text { v } if v.contains(':') => split_shortcodes(&v, known, &mut out),
            other => out.push(other),
        }
    }
    out
}

fn split_shortcodes(text: &str, known: &EmoteMap, out: &mut Vec<Part>) {
    let mut plain = String::new();
    let mut rest = text;
    while let Some(start) = rest.find(':') {
        let (before, from_colon) = rest.split_at(start);
        let body = from_colon.get(1..).unwrap_or("");
        let len = body.find(|c: char| !is_code_char(c)).unwrap_or(body.len());
        let closed = len > 0 && body.get(len..).is_some_and(|t| t.starts_with(':'));
        plain.push_str(before);
        if !closed {
            // Not a code: the colon is ordinary text and the next candidate may start right after it.
            plain.push(':');
            rest = body;
            continue;
        }
        let code = from_colon.get(..len + 2).unwrap_or("");
        match known.get(code) {
            Some(url) => {
                if !plain.is_empty() {
                    out.push(Part::text(std::mem::take(&mut plain)));
                }
                out.push(Part::emote(code, url));
            }
            // A well-formed but unknown code is consumed whole, as a global scan would: the
            // colon that closes it cannot also open the next one.
            None => plain.push_str(code),
        }
        rest = from_colon.get(code.len()..).unwrap_or("");
    }
    plain.push_str(rest);
    if !plain.is_empty() {
        out.push(Part::text(plain));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pairs: &[(&str, &str)]) -> Arc<EmoteMap> {
        let mut m = EmoteMap::new();
        for (k, v) in pairs {
            m.insert((*k).into(), (*v).into());
        }
        Arc::new(m)
    }

    #[test]
    fn runs_keep_every_character() {
        let s = "a  b\u{a0}c\u{feff}d \u{85}e";
        assert_eq!(runs(s).collect::<String>(), s);
        assert_eq!(runs("  x").collect::<Vec<_>>(), ["  ", "x"]);
        assert_eq!(runs("").count(), 0);
    }

    #[test]
    fn a_closed_unknown_code_does_not_swallow_the_next_one() {
        let known = map(&[(":b:", "https://e/b")]);
        let parts = replace_shortcodes(vec![Part::text(":a:b: :b:")], &known);
        // ":a:" is consumed as a candidate, so ":b:" right behind it is not a separate match,
        // exactly like a global regular-expression scan; the standalone one is.
        assert_eq!(parts, vec![Part::text(":a:b: "), Part::emote(":b:", "https://e/b")]);
    }
}
