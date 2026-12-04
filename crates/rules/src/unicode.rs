//! Unicode property tests that the standard library does not offer.
//!
//! Anti-spam keys and the command tokenizer must treat text exactly like the pages do, so they
//! need the general categories (`L`, `N`, `P`, `S`) and `Extended_Pictographic`, not the
//! approximations behind `char::is_alphabetic`.

use crate::unicode_tables as tables;

fn in_ranges(table: &[(u32, u32)], c: char) -> bool {
    let c = u32::from(c);
    table
        .binary_search_by(|&(lo, hi)| {
            if c < lo {
                std::cmp::Ordering::Greater
            } else if c > hi {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .is_ok()
}

/// General category `L`.
pub(crate) fn is_letter(c: char) -> bool {
    if c.is_ascii() { c.is_ascii_alphabetic() } else { in_ranges(tables::LETTER, c) }
}

/// General category `N`.
pub(crate) fn is_number(c: char) -> bool {
    if c.is_ascii() { c.is_ascii_digit() } else { in_ranges(tables::NUMBER, c) }
}

/// General categories `P` and `S`.
pub(crate) fn is_punct_or_symbol(c: char) -> bool {
    in_ranges(tables::PUNCT_SYMBOL, c)
}

/// The `Extended_Pictographic` property: what emoji sequences are made of.
pub(crate) fn is_pictographic(c: char) -> bool {
    in_ranges(tables::EXT_PICTOGRAPHIC, c)
}

/// What a JavaScript `\s` matches (and `String.prototype.trim` strips). It differs from
/// `char::is_whitespace`: U+FEFF counts, U+0085 does not.
pub(crate) fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}'
    )
}

/// `trim()` with the JavaScript notion of white space.
pub(crate) fn trim(s: &str) -> &str {
    s.trim_matches(is_js_space)
}

/// Replaces every run of white space with one space and trims the result.
pub(crate) fn collapse_spaces(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut pending = false;
    for c in s.chars() {
        if is_js_space(c) {
            pending = !out.is_empty();
        } else {
            if pending {
                out.push(' ');
                pending = false;
            }
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categories() {
        assert!(is_letter('a') && is_letter('Ж') && is_letter('日') && !is_letter('1') && !is_letter('_'));
        assert!(is_number('7') && is_number('٣') && is_number('½') && !is_number('a'));
        assert!(
            is_punct_or_symbol('!') && is_punct_or_symbol('$') && is_punct_or_symbol('😂') && !is_punct_or_symbol('a')
        );
        assert!(is_pictographic('😎') && is_pictographic('🏳') && !is_pictographic('a') && !is_pictographic('\u{200d}'));
    }

    #[test]
    fn js_white_space() {
        assert!(is_js_space('\u{feff}') && is_js_space('\u{a0}') && !is_js_space('\u{85}') && !is_js_space('\u{200b}'));
        assert_eq!(trim("\u{feff} a b\u{3000}"), "a b");
        assert_eq!(collapse_spaces("  a \t\n b  c "), "a b c");
    }
}
