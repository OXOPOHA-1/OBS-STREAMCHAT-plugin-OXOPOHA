//! What people type to break a chat, and how names are compared.

use super::unicode::{INVISIBLE, MARKS};

/// More combining marks than this on one letter are left out: dozens of them ("Zalgo") draw over
/// the messages above and below.
const MARKS_KEPT: usize = 4;

fn within(table: &[(u32, u32)], c: char) -> bool {
    let c = u32::from(c);
    let after = table.partition_point(|&(first, _)| first <= c);
    after > 0 && c <= table[after - 1].1
}

pub(super) fn is_mark(c: char) -> bool {
    c >= '\u{300}' && within(MARKS, c)
}

/// White space and characters without anything to see.
pub(super) fn is_invisible(c: char) -> bool {
    if c.is_ascii() { matches!(c, ' ' | '\t'..='\r') } else { within(INVISIBLE, c) }
}

pub(super) fn calm(text: &str) -> String {
    let mut marks = 0;
    let keep = |c: &char| {
        marks = if is_mark(*c) { marks + 1 } else { 0 };
        marks <= MARKS_KEPT
    };
    text.chars().filter(keep).collect()
}

/// The same for every way of writing a name: `@Ann`, `ann `, `ANN`.
pub(super) fn name_key(name: &str) -> String {
    name.trim().to_lowercase().trim_start_matches('@').to_string()
}

/// `!command`: a "!" followed by a letter or a digit. "!!! WOW" is not one.
pub(super) fn is_command(text: &str) -> bool {
    text.trim_start().strip_prefix('!').and_then(|rest| rest.chars().next()).is_some_and(char::is_alphanumeric)
}

fn is_flag_letter(c: char) -> bool {
    ('\u{1f1e6}'..='\u{1f1ff}').contains(&c)
}

/// A piece of a text with flags in it.
#[derive(Debug, PartialEq)]
pub(super) enum Flagged<'a> {
    Text(&'a str),
    Flag(&'a str),
}

/// Cuts a text at its flags. Windows has no pictures for them and shows two letters instead.
pub(super) fn split_flags(text: &str) -> Vec<Flagged<'_>> {
    let mut out = Vec::new();
    let mut done = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if !is_flag_letter(c) {
            continue;
        }
        let Some((second, last)) = chars.next_if(|&(_, next)| is_flag_letter(next)) else { continue };
        if at > done {
            out.push(Flagged::Text(&text[done..at]));
        }
        done = second + last.len_utf8();
        out.push(Flagged::Flag(&text[at..done]));
    }
    if done < text.len() {
        out.push(Flagged::Text(&text[done..]));
    }
    out
}

/// A picture of a flag, from the same set YouTube uses for its emoji.
pub(super) fn flag_url(flag: &str) -> String {
    let codes: Vec<String> = flag.chars().map(|c| format!("{:x}", u32::from(c))).collect();
    format!("https://fonts.gstatic.com/s/e/notoemoji/15.1/{}/72.png", codes.join("_"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn towers_of_accents_are_cut() {
        let tower: String = std::iter::once('e').chain(std::iter::repeat_n('\u{301}', 30)).chain(['x']).collect();
        assert_eq!(calm(&tower), "e\u{301}\u{301}\u{301}\u{301}x");
        for fine in ["привет", "ที่นี่", "نَصٌّ", "e\u{301}te\u{301}", "👨‍👩‍👧"] {
            assert_eq!(calm(fine), fine);
        }
    }

    #[test]
    fn characters_without_anything_to_see() {
        for c in [' ', '\n', '\u{a0}', '\u{200b}', '\u{feff}', '\u{2800}', '\u{3164}', '\u{e0020}', '\u{ad}'] {
            assert!(is_invisible(c), "{c:?}");
        }
        for c in ['a', '.', 'я', '👋', '\u{1}'] {
            assert!(!is_invisible(c), "{c:?}");
        }
    }

    #[test]
    fn commands_are_not_shouts() {
        assert!(is_command("!roll") && is_command("  !замена a b") && is_command("!7"));
        assert!(!is_command("!!! WOW") && !is_command("! hi") && !is_command("hi !roll") && !is_command("!"));
    }

    #[test]
    fn flags_are_cut_out_in_pairs() {
        assert_eq!(
            split_flags("a🇷🇺🇺🇦 b"),
            [Flagged::Text("a"), Flagged::Flag("🇷🇺"), Flagged::Flag("🇺🇦"), Flagged::Text(" b"),]
        );
        assert_eq!(split_flags("🇷 x"), [Flagged::Text("🇷 x")]);
        assert_eq!(flag_url("🇷🇺"), "https://fonts.gstatic.com/s/e/notoemoji/15.1/1f1f7_1f1fa/72.png");
    }
}
