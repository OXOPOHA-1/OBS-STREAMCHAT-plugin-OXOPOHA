//! Words as the streamer wrote them into the settings, looked for in a text: for replacement rules
//! and mentions.

use super::text::{is_letter, is_look_selector, is_mark, is_number, is_space, is_word, link_at};
use crate::unicode::{is_pictographic, is_punct_or_symbol, trim};

/// What may stand in the text for one character of a word.
#[derive(Clone, Copy, Debug)]
struct Spelling([char; 4]);

impl Spelling {
    fn new(c: char, any_case: bool) -> Spelling {
        // `е` and `ё` are one letter, with and without case.
        match c {
            'е' | 'ё' | 'Е' | 'Ё' if any_case => return Spelling(['е', 'ё', 'Е', 'Ё']),
            'е' | 'ё' => return Spelling(['е', 'ё', 'е', 'ё']),
            'Е' | 'Ё' => return Spelling(['Е', 'Ё', 'Е', 'Ё']),
            _ => {}
        }
        let same_size = |other: &char| other.len_utf16() == c.len_utf16();
        let lower = only(c.to_lowercase()).filter(same_size);
        let upper = only(c.to_uppercase()).filter(same_size);
        match (lower, upper) {
            (Some(l), Some(u)) if any_case && l != u => Spelling([l, u, l, u]),
            _ => Spelling([c; 4]),
        }
    }
}

fn only(mut chars: impl Iterator<Item = char>) -> Option<char> {
    let first = chars.next();
    if chars.next().is_none() { first } else { None }
}

/// Part of a pattern.
#[derive(Debug)]
enum Item {
    /// `emoji`: invisible look selectors in the text do not matter (`🏳️‍🌈` and `🏳‍🌈` look the same).
    Text { spelling: Vec<Spelling>, emoji: bool },
    /// White space between words.
    Space,
    /// White space and any punctuation between words.
    Punctuation,
}

impl Item {
    fn text(text: &str, any_case: bool) -> Item {
        let emoji = text.chars().any(is_pictographic);
        let chars = text.chars().filter(|&c| !(emoji && is_look_selector(c)));
        Item::Text { spelling: chars.map(|c| Spelling::new(c, any_case)).collect(), emoji }
    }

    fn may_hold(&self, c: char) -> bool {
        is_space(c) || matches!(self, Item::Punctuation) && is_punct_or_symbol(c)
    }
}

/// Something to look for.
#[derive(Debug)]
pub(super) struct Pattern {
    items: Vec<Item>,
    /// After the last item more letters may follow, also after a hyphen («Евгех»: Евгеху, Евгехой).
    forms: bool,
}

impl Pattern {
    /// `text` in one piece, or with `forms` as the stem of a word.
    pub fn text(text: &str, any_case: bool, forms: bool) -> Pattern {
        Pattern { items: vec![Item::text(text, any_case)], forms }
    }

    /// Words in a row, with white space and punctuation between them. A word that itself has
    /// punctuation at the edge (`<3`) is set off by white space only.
    pub fn phrase(text: &str, any_case: bool) -> Pattern {
        let mut items = Vec::new();
        let mut before = None;
        for word in text.split(is_space).filter(|w| !w.is_empty()) {
            if let Some(before) = before {
                let sign = |c: Option<char>| c.is_some_and(is_punct_or_symbol);
                let set_off = sign(before) || sign(word.chars().next());
                items.push(if set_off { Item::Space } else { Item::Punctuation });
            }
            items.push(Item::text(word, any_case));
            before = Some(word.chars().next_back());
        }
        Pattern { items, forms: false }
    }

    /// The words of a mention in any case; the last one, if long enough, in all its forms.
    pub fn mention(text: &str) -> Option<Pattern> {
        let inside = |c: char| is_word(c) || is_mark(c) || matches!(c, '_' | '\'' | '’' | '-');
        let words: Vec<&str> = text.split(|c| !inside(c)).filter(|w| w.chars().any(is_word)).collect();
        let (last, others) = words.split_last()?;
        let forms =
            last.chars().filter(|&c| is_letter(c)).count() >= 5 && last.chars().all(|c| is_letter(c) || is_mark(c));
        let mut items = Vec::new();
        for word in others {
            items.push(Item::text(word, true));
            items.push(Item::Punctuation);
        }
        items.push(Item::text(if forms { stem(last) } else { last }, true));
        Some(Pattern { items, forms })
    }

    /// Characters a match can begin with.
    pub fn first(&self) -> &[char] {
        match self.items.first() {
            Some(Item::Text { spelling, .. }) => spelling.first().map_or(&[], |s| &s.0),
            _ => &[],
        }
    }

    /// Where the match ends that begins at `at`: the longest one that `accept` agrees with.
    pub fn end_at(&self, text: &str, at: usize, accept: impl Fn(&str, usize) -> bool) -> Option<usize> {
        self.end_from(&self.items, text, at, &accept)
    }

    fn end_from(&self, items: &[Item], text: &str, at: usize, accept: &dyn Fn(&str, usize) -> bool) -> Option<usize> {
        let Some((item, rest)) = items.split_first() else {
            let mut ends = if self.forms { form_ends(text, at) } else { vec![at] }.into_iter().rev();
            return ends.find(|&end| accept(text, end));
        };
        match item {
            Item::Text { spelling, emoji } => {
                let (end, before_selector) = text_end(spelling, *emoji, text, at)?;
                self.end_from(rest, text, end, accept)
                    .or_else(|| self.end_from(rest, text, before_selector.filter(|&b| b != end)?, accept))
            }
            gap => {
                let chars = text[at..].char_indices().take_while(|&(_, c)| gap.may_hold(c));
                let ends: Vec<usize> = chars.map(|(i, c)| at + i + c.len_utf8()).collect();
                ends.into_iter().rev().find_map(|end| self.end_from(rest, text, end, accept))
            }
        }
    }
}

/// Where `spelling` ends if it begins at `at`: with a look selector after it, and without.
fn text_end(spelling: &[Spelling], emoji: bool, text: &str, mut at: usize) -> Option<(usize, Option<usize>)> {
    let mut before = None;
    for spelling in spelling {
        let c = text[at..].chars().next().filter(|c| spelling.0.contains(c))?;
        at += c.len_utf8();
        before = Some(at);
        if emoji && let Some(c) = text[at..].chars().next().filter(|&c| is_look_selector(c)) {
            at += c.len_utf8();
        }
    }
    Some((at, before))
}

/// All places a form that begins with the stem up to `at` can end, in order: after any letter, and
/// after any letter behind a hyphen or an apostrophe.
fn form_ends(text: &str, at: usize) -> Vec<usize> {
    let mut ends = vec![at];
    let mut after_joint = false;
    for (i, c) in text[at..].char_indices() {
        if is_word(c) || is_mark(c) {
            ends.push(at + i + c.len_utf8());
            after_joint = false;
        } else if is_joint(c) && !after_joint {
            after_joint = true;
        } else {
            break;
        }
    }
    ends
}

/// The stem of a word that ends in a vowel, й or ь, if three letters are left of it.
pub(super) fn stem(word: &str) -> &str {
    let word = trim(word);
    let stem = word.strip_suffix(|c: char| "аяоеёиыуюйьАЯОЕЁИЫУЮЙЬ".contains(c));
    stem.filter(|s| s.chars().filter(|&c| is_letter(c)).count() >= 3).unwrap_or(word)
}

// ---------------------------------------------------------------- the borders of a word

/// Signs that make one word of two: «синема-синема», `VS_bot`, «VS's».
fn is_joint(c: char) -> bool {
    matches!(c, '-' | '_' | '\'' | '’')
}

/// `1337.5` is one number.
fn joins_numbers(c: char) -> bool {
    matches!(c, '.' | ',' | ':')
}

/// A word can begin at `at`: next to it are white space, punctuation, emoji.
pub(super) fn starts_word(text: &str, at: usize) -> bool {
    let mut before = text[..at].chars().rev();
    let one = before.next();
    let two = before.next();
    let letter = text[..at].chars().rev().find(|&c| !is_mark(c));
    let in_number = one.is_some_and(joins_numbers)
        && two.is_some_and(is_number)
        && text[at..].chars().next().is_some_and(is_number);
    !(letter.is_some_and(is_word) || one.is_some_and(is_joint) && two.is_some_and(is_word) || in_number)
}

/// A word can end at `at`.
pub(super) fn ends_word(text: &str, at: usize) -> bool {
    let mut after = text[at..].chars();
    let Some(one) = after.next() else { return true };
    let two = after.next();
    let in_number =
        joins_numbers(one) && two.is_some_and(is_number) && text[..at].chars().next_back().is_some_and(is_number);
    !(is_word(one) || is_mark(one) || is_joint(one) && two.is_some_and(is_word) || in_number)
}

/// A phrase has simpler borders: no letter, digit or underscore next to it.
pub(super) fn starts_phrase(text: &str, at: usize) -> bool {
    !text[..at].chars().next_back().is_some_and(|c| c == '_' || is_word(c))
}

pub(super) fn ends_phrase(text: &str, at: usize) -> bool {
    !text[at..].chars().next().is_some_and(|c| c == '_' || is_word(c))
}

/// Whether what stands at `at` belongs to a link (`youtube.com/VS`).
pub(super) fn in_link(text: &str, at: usize) -> bool {
    let start = text[..at].char_indices().rev().find(|&(_, c)| is_space(c)).map_or(0, |(i, c)| i + c.len_utf8());
    let end = text[at..].find(is_space).map_or(text.len(), |i| at + i);
    let chunk: Vec<u16> = text[start..end].encode_utf16().collect();
    link_at(&chunk).is_some_and(|link| link <= text[start..at].encode_utf16().count())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(pattern: &Pattern, text: &str) -> Option<String> {
        (0..text.len())
            .filter(|&at| text.is_char_boundary(at) && starts_word(text, at))
            .find_map(|at| pattern.end_at(text, at, ends_word).map(|end| text[at..end].to_string()))
    }

    #[test]
    fn words_have_borders() {
        let vs = Pattern::text("VS", false, false);
        for yes in ["VS", "(VS)", "#VS!", "a VS", "😀VS", "VS-"] {
            assert!(word(&vs, yes).is_some(), "{yes}");
        }
        for no in ["VS_bot", "VS's", "aVS", "a-VS", "vs", "VSa", "VS\u{301}"] {
            assert_eq!(word(&vs, no), None, "{no}");
        }
        assert_eq!(word(&Pattern::text("1337", false, false), "1337.5"), None);
    }

    #[test]
    fn forms_take_the_whole_word() {
        let pattern = Pattern::text(stem("Евгеха"), true, true);
        assert_eq!(word(&pattern, "привет евгехой-кот!").as_deref(), Some("евгехой-кот"));
        assert_eq!(stem("кот"), "кот");
        assert_eq!(stem("мяу"), "мяу");
    }

    #[test]
    fn phrases_allow_punctuation_between_words() {
        let phrase = Pattern::phrase("Доброе  утро", true);
        assert_eq!(word(&phrase, "ДОБРОЕ,\nутро!").as_deref(), Some("ДОБРОЕ,\nутро"));
        assert_eq!(word(&Pattern::phrase("я <3", true), "я, <3"), None);
    }

    #[test]
    fn emoji_match_with_and_without_selectors() {
        let flag = Pattern::text("🏳️‍🌈", false, false);
        assert!(flag.end_at("🏳‍🌈", 0, |_, _| true).is_some());
        assert!(flag.end_at("🏳️‍🌈\u{fe0f}", 0, |_, _| true).is_some());
    }

    #[test]
    fn links_are_recognized_around_a_place() {
        assert!(in_link("см youtube.com/VS", 17));
        assert!(!in_link("VS.https://a.com", 0));
        assert!(!in_link("VS youtube.com/", 0));
    }
}
