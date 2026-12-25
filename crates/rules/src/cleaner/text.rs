//! Text as the matching sees it, and what its characters are.
//!
//! Words are matched on UTF-16 code units, like in the pages: the lengths and limits of both
//! engines count the same way.

use icu_normalizer::{ComposingNormalizerBorrowed, DecomposingNormalizerBorrowed};

use super::tables;
pub(super) use crate::unicode::{is_js_space as is_space, is_number};

// ---------------------------------------------------------------- characters

pub(super) fn is_letter(c: char) -> bool {
    matches!(c, 'а'..='я' | 'А'..='Я') || crate::unicode::is_letter(c)
}

fn in_ranges(table: &[(u32, u32)], c: char) -> bool {
    let c = u32::from(c);
    table.get(table.partition_point(|&(_, last)| last < c)).is_some_and(|&(first, _)| first <= c)
}

/// `\p{L}` or `\p{N}`.
pub(super) fn is_word(c: char) -> bool {
    is_letter(c) || is_number(c)
}

pub(super) fn is_mark(c: char) -> bool {
    c >= '\u{300}' && in_ranges(tables::MARK, c)
}

pub(super) fn is_punctuation(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_punctuation() && !matches!(c, '$' | '+' | '<' | '=' | '>' | '^' | '`' | '|' | '~')
    } else {
        in_ranges(tables::PUNCTUATION, c)
    }
}

/// The variation selectors that ask for an emoji or a text look; invisible by themselves.
pub(super) fn is_look_selector(c: char) -> bool {
    matches!(c, '\u{fe0e}' | '\u{fe0f}')
}

/// Letters, and signs that are written in place of letters.
pub(super) fn is_letterish(c: char) -> bool {
    matches!(c, '*' | '@' | '$' | '{' | '}') || is_word(c)
}

pub(super) fn is_cyrillic(c: u16) -> bool {
    matches!(c, 0x430..=0x44f)
}

pub(super) fn is_latin(c: u16) -> bool {
    matches!(c, 0x61..=0x7a)
}

pub(super) fn is_digit(c: u16) -> bool {
    matches!(c, 0x30..=0x39)
}

/// `c` is this ASCII or Cyrillic character.
pub(super) fn is(c: u16, other: char) -> bool {
    u32::from(c) == other as u32
}

pub(super) fn same(word: &[u16], other: &str) -> bool {
    word.iter().copied().eq(other.encode_utf16())
}

/// The character at `at` and how many units it takes. Half a character counts as unknown.
pub(super) fn char_at(text: &[u16], at: usize) -> (char, usize) {
    let c = char::decode_utf16(text[at..].iter().copied().take(2)).next();
    c.and_then(Result::ok).map_or((char::REPLACEMENT_CHARACTER, 1), |c| (c, c.len_utf16()))
}

/// The last character of a text that is not empty.
pub(super) fn last_char(text: &[u16]) -> (char, usize) {
    let pair = text.len() >= 2 && matches!(text[text.len() - 1], 0xdc00..=0xdfff);
    char_at(text, text.len() - if pair { 2 } else { 1 })
}

pub(super) fn chars(text: &[u16]) -> impl Iterator<Item = char> + '_ {
    char::decode_utf16(text.iter().copied()).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
}

pub(super) fn has_space(unit: u16) -> bool {
    char::from_u32(unit.into()).is_some_and(is_space)
}

/// `хуууууй` → `хууй`: three and more equal units in a row become two.
pub(super) fn squeeze(word: &[u16]) -> impl Iterator<Item = u16> + '_ {
    word.iter().enumerate().filter(|&(i, c)| i < 2 || word[i - 1] != *c || word[i - 2] != *c).map(|(_, c)| *c)
}

// ---------------------------------------------------------------- normalized text

/// A text in lower case with `ё` as `е`, without marks and invisible characters, and with letters
/// that only look different (`𝐱`, `ｘ`, `χ`) as the ones they look like.
#[derive(Default)]
pub(super) struct Normalized {
    pub units: Vec<u16>,
    /// Where in the original (in bytes) the character behind each unit begins and ends.
    start: Vec<u32>,
    end: Vec<u32>,
}

impl Normalized {
    pub fn new(text: &str) -> Normalized {
        let mut out = Normalized::default();
        out.units.reserve(text.len());
        out.start.reserve(text.len());
        out.end.reserve(text.len());
        if !text.chars().all(is_ordinary) {
            out.fold(text);
            return out;
        }
        for (at, c) in text.char_indices() {
            out.push(lower_ordinary(c), at, at + c.len_utf8());
        }
        out
    }

    fn push(&mut self, c: char, start: usize, end: usize) {
        for unit in c.encode_utf16(&mut [0; 2]) {
            self.units.push(*unit);
            self.start.push(start as u32);
            self.end.push(end as u32);
        }
    }

    fn fold(&mut self, text: &str) {
        let mut chars = text.char_indices().peekable();
        while let Some((start, c)) = chars.next() {
            while chars.next_if(|&(_, c)| is_mark(c)).is_some() {}
            let end = chars.peek().map_or(text.len(), |&(at, _)| at);
            if end - start == c.len_utf8() && is_plain(c) {
                self.push(lower_ordinary(c), start, end);
            } else if !is_invisible(c) {
                fold(&text[start..end], |c| self.push(c, start, end));
            }
        }
    }

    /// The part of the original behind a range of units.
    pub fn original<'t>(&self, text: &'t str, start: usize, end: usize) -> &'t str {
        let (start, end) = self.bytes(start, end);
        &text[start..end]
    }

    pub fn bytes(&self, start: usize, end: usize) -> (usize, usize) {
        (self.start[start] as usize, self.end[end - 1] as usize)
    }
}

/// A character that folds to itself in lower case (`ё` to `е`), whatever stands around it.
fn is_plain(c: char) -> bool {
    matches!(c, ' '..='~' | 'А'..='я' | 'Ё' | 'ё')
}

/// A text of only these is taken as it is: `…` stays one character, a no-break space stays one too.
fn is_ordinary(c: char) -> bool {
    is_plain(c)
        || matches!(
            c,
            '\t' | '\n' | '\r' | '\u{a0}' | '«' | '»' | '·' | '–' | '—' | '‘' | '’' | '“' | '”' | '•' | '…' | '№'
                | '\u{1f300}'..='\u{1f64f}' | '\u{1f680}'..='\u{1f6ff}'
                | '\u{1f900}'..='\u{1f9ff}' | '\u{1fa70}'..='\u{1faff}'
        )
}

fn lower_ordinary(c: char) -> char {
    match c {
        'A'..='Z' => c.to_ascii_lowercase(),
        'А'..='Я' => char::from_u32(c as u32 + 32).unwrap_or(c),
        'Ё' | 'ё' => 'е',
        _ => c,
    }
}

/// Format characters, and letters that are drawn as nothing.
fn is_invisible(c: char) -> bool {
    matches!(c, '\u{115f}' | '\u{1160}' | '\u{3164}' | '\u{ffa0}') || in_ranges(tables::FORMAT, c)
}

/// One character with its marks → what it looks like: nothing, one letter or several.
fn fold(cluster: &str, mut push: impl FnMut(char)) {
    let compose = ComposingNormalizerBorrowed::new_nfkc();
    let decompose = DecomposingNormalizerBorrowed::new_nfd();
    for c in compose.normalize_iter(cluster.chars()) {
        let lower = c.to_lowercase();
        // й is a letter of its own, not an и with a mark.
        if lower.len() == 1 && matches!(lower.clone().next(), Some('а'..='я')) {
            lower.for_each(&mut push);
            continue;
        }
        for c in decompose.normalize_iter(lower).filter(|&c| !is_mark(c)) {
            let same = tables::HOMOGLYPHS.binary_search_by_key(&c, |&(from, _)| from);
            push(same.map_or(c, |i| tables::HOMOGLYPHS[i].1));
        }
    }
}

/// A word from the settings, normalized like the text it is compared with.
pub(super) fn normalize_word(word: &str) -> Vec<u16> {
    let units = Normalized::new(word).units;
    let trimmed = units.iter().position(|&c| !has_space(c)).map(|start| {
        let end = units.iter().rposition(|&c| !has_space(c)).unwrap_or(start);
        units[start..=end].to_vec()
    });
    trimmed.unwrap_or_default()
}

// ---------------------------------------------------------------- links

/// Where in a word a link begins (`https://site.com…`, `www.site.ru…`, `site.com/…`).
///
/// It takes a site with a domain: `https://хуй` is no link.
pub(super) fn link_at(word: &[u16]) -> Option<usize> {
    let may_be = word.iter().any(|&c| is(c, '/')) || (0..word.len()).any(|at| starts_with(&word[at..], "www."));
    may_be.then(|| (0..word.len()).find(|&at| is_full_link(&word[at..]) || is_short_link(&word[at..])))?
}

/// Letters fold like in a regular expression without case: `ſ` is an s and the Kelvin sign a k.
fn link_unit(c: u16) -> u16 {
    match c {
        0x41..=0x5a | 0x410..=0x42f => c + 32,
        0x17f => 0x73,
        0x212a => 0x6b,
        _ => c,
    }
}

fn starts_with(word: &[u16], start: &str) -> bool {
    start.len() <= word.len() && start.bytes().zip(word).all(|(a, &b)| u16::from(a) == link_unit(b))
}

fn is_domain_end(label: &[u16]) -> bool {
    matches!(label.len(), 2..=12) && label.iter().all(|&c| is_latin(link_unit(c)))
        || label.iter().map(|&c| link_unit(c)).eq("рф".encode_utf16())
}

/// `https://` or `www.` and a site.
fn is_full_link(word: &[u16]) -> bool {
    let scheme = ["https://", "http://", "ftp://"].into_iter().find(|s| starts_with(word, s));
    let rest = &word[scheme.map_or(0, str::len)..];
    let www = starts_with(rest, "www.");
    www && is_site(&rest[4..]) || scheme.is_some() && is_site(rest)
}

fn is_site(host: &[u16]) -> bool {
    let mut at = 0;
    let mut first = true;
    loop {
        let start = at;
        while at < host.len() {
            let (c, len) = char_at(host, at);
            if c != '-' && !is_word(c) {
                break;
            }
            at += len;
        }
        if at == start {
            return false;
        }
        if !first && is_domain_end(&host[start..at]) {
            return true;
        }
        if !host.get(at).is_some_and(|&c| is(c, '.')) {
            return false;
        }
        at += 1;
        first = false;
    }
}

/// A site without `https://`: the slash after it tells that it is one.
fn is_short_link(word: &[u16]) -> bool {
    const DOTS: usize = 5;
    const LABEL_LEN: usize = 63;
    let is_label = |c: u16| is(c, '-') || is_digit(c) || is_latin(link_unit(c));
    if is(word[0], '-') {
        return false;
    }
    let mut at = 0;
    for label in 0..=DOTS {
        let start = at;
        while word.get(at).is_some_and(|&c| is_label(c)) {
            at += 1;
        }
        let name = &word[start..at];
        if label > 0 {
            // The domain may be Cyrillic, the names before it are not.
            let end = if name.is_empty() { (start + 2).min(word.len()) } else { at };
            if is_domain_end(&word[start..end]) && ends_in_slash(&word[end..]) {
                return true;
            }
        }
        if name.is_empty() || name.len() > LABEL_LEN || !word.get(at).is_some_and(|&c| is(c, '.')) {
            return false;
        }
        at += 1;
    }
    false
}

/// `/` or `:8080/`.
fn ends_in_slash(rest: &[u16]) -> bool {
    let port = match rest.first() {
        Some(&c) if is(c, ':') => {
            let digits = rest[1..].iter().take_while(|&&c| is_digit(c)).count();
            if matches!(digits, 1..=5) { digits + 1 } else { return false }
        }
        _ => 0,
    };
    rest.get(port).is_some_and(|&c| is(c, '/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn normalized(text: &str) -> String {
        String::from_utf16(&Normalized::new(text).units).unwrap()
    }

    fn link(text: &str) -> Option<usize> {
        link_at(&text.encode_utf16().collect::<Vec<_>>())
    }

    #[test]
    fn dressed_up_letters_are_undressed() {
        assert_eq!(normalized("Ёлка И Й"), "елка и й");
        assert_eq!(normalized("х\u{336}у\u{336}й\u{336}"), "хуй");
        assert_eq!(normalized("и\u{306}"), "й");
        assert_eq!(normalized("ｘ𝐲ⓩ χ\u{200b}ї"), "xyz xі");
        assert_eq!(normalized("a…"), "a…");
        assert_eq!(normalized("á…"), "a...");
    }

    #[test]
    fn units_know_where_they_come_from() {
        let text = "é\u{200b}… x";
        let n = Normalized::new(text);
        assert_eq!(n.original(text, 0, 1), "é");
        assert_eq!(n.original(text, 1, 2), "…");
        assert_eq!(n.original(text, 5, 6), "x");
    }

    #[test]
    fn links() {
        for yes in [
            "https://site.com",
            "www.сайт.рф",
            "t.me/x",
            "HTTP://a-b.ru?x",
            "a.b.co:80/",
            "https://www.ru",
            "сайт.x.рф/",
        ] {
            assert!(link(yes).is_some(), "{yes}");
        }
        for no in ["https://site", "www.site", "site.com", "a/b", "привет/", "https://a.b1", "a..com/", ""] {
            assert_eq!(link(no), None, "{no}");
        }
        assert_eq!(link("словоhttps://site.com"), Some(5));
        assert_eq!(link("словоt.me/x"), Some(5));
    }
}
