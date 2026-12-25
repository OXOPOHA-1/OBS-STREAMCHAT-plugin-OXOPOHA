//! Places where a line should not end although it could.

use std::ops::Range;

use crate::lay::PLACEHOLDER;

/// What hangs together may have so many characters: more would leave holes at the ends of lines.
const LONGEST: usize = 24;
/// Half a word with a hyphen that is shorter than this does not stand alone: "кто-то".
const HALF: usize = 3;

/// The spaces and hyphens behind which no line should end: between a number and what it counts,
/// before a dash, behind a word of one letter, in a word with a short end.
pub(crate) fn ties(text: &str) -> Vec<Range<usize>> {
    let mut ties = Vec::new();
    let mut before: Option<Range<usize>> = None;
    let mut chain = 0;
    for word in words(text) {
        let gap = before.as_ref().map(|b| b.end..word.start);
        let tied = before.as_ref().zip(gap.as_ref()).is_some_and(|(b, gap)| {
            text[gap.clone()].chars().all(char::is_whitespace)
                && belong(&text[b.clone()], &text[word.clone()])
                && text[chain..word.end].chars().count() <= LONGEST
        });
        match gap {
            Some(gap) if tied => ties.push(gap),
            _ => chain = word.start,
        }
        hyphens(&text[word.clone()], word.start, &mut ties);
        before = Some(word);
    }
    ties
}

fn words(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    let gap = |c: char| c.is_whitespace() || c == PLACEHOLDER;
    let mut at = 0;
    std::iter::from_fn(move || {
        let from = at + text[at..].find(|c| !gap(c))?;
        at = text[from..].find(gap).map_or(text.len(), |n| from + n);
        Some(from..at)
    })
}

/// Whether the second word should not begin a line without the first one.
fn belong(first: &str, second: &str) -> bool {
    let number = |c: char| c.is_ascii_digit();
    let is_number =
        first.trim_start_matches(['+', '-', '~', '×', '(', '$', '€', '£', '¥', '₽', '₴']).starts_with(number)
            && first.trim_end_matches('%').ends_with(number);
    match (first, second) {
        (_, "·" | "—" | "–" | "-") | ("↪" | "№", _) => true,
        _ if is_number => second.chars().count() <= 8,
        _ => {
            let mut letters = first.chars();
            letters.next().is_some_and(char::is_alphabetic)
                && letters.next().is_none()
                && second.chars().nth(1).is_some()
        }
    }
}

fn hyphens(word: &str, at: usize, ties: &mut Vec<Range<usize>>) {
    let mut from = 0;
    for (i, _) in word.match_indices('-') {
        let left = word[from..i].chars().count();
        let right = word[i + 1..].chars().take_while(|c| *c != '-').take(HALF + 1).count();
        if left > 0 && right > 0 && left.min(right) <= HALF {
            ties.push(at + i..at + i + 1);
        }
        from = i + 1;
    }
}

#[test]
fn what_belongs_together_is_found() {
    let shown = |text: &str| {
        let mut out = text.to_string();
        for t in ties(text).into_iter().rev() {
            out.replace_range(t.clone(), if &text[t.clone()] == "-" { "=" } else { "_" });
        }
        out
    };
    assert_eq!(shown("Super Chat · 1 000 ₽ спасибо"), "Super Chat_· 1_000_₽ спасибо");
    assert_eq!(shown("за 7 мес. и ещё 250 зрителей"), "за 7_мес. и_ещё 250_зрителей");
    assert_eq!(shown("кто-то по-русски северо-восток"), "кто=то по=русски северо-восток");
    assert_eq!(shown("↪ @Kaktoos_ это — он"), "↪_@Kaktoos_ это_— он");
    assert_eq!(shown("OXOPOHA228 привет"), "OXOPOHA228 привет");
    assert_eq!(shown("а б в г"), "а б в г");
    assert_eq!(shown("1 2 3 4 5 6 7 8 9 10 11 12 13 14"), "1_2_3_4_5_6_7_8_9_10_11 12_13_14");
    assert_eq!(shown("5 \u{FFFC} раз - --"), "5 \u{FFFC} раз_- --");
    assert_eq!(shown(""), "");
}
