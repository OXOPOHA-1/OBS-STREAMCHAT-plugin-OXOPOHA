//! The streamer's own words: found with the same disguises as the built-in ones, and in linear
//! time, whatever somebody types into the settings.

use super::pattern::{Lookalike, MASK};
use super::tables;
use super::text::{char_at, has_space, is, is_cyrillic, is_digit, is_latin, is_letter, is_number, squeeze};

/// One letter of an own word.
struct Letter {
    /// What stands for it alone.
    one: Vec<u16>,
    /// What stands for it together (`kh`).
    more: Vec<Vec<u16>>,
    /// The gap between two words of a phrase.
    gap: bool,
    /// How many times in a row it must stand: `длинное` has a double н.
    times: usize,
}

/// An own word or phrase.
pub(super) struct OwnWord {
    letters: Vec<Letter>,
    /// How many characters that are no digits a match needs; see [`super::swears::number_ok`].
    pub weight: usize,
    /// Units a match can begin with.
    pub first: Vec<u16>,
}

impl OwnWord {
    /// `parts`: the normalized words of the phrase, without separators.
    pub fn new(parts: &[Vec<u16>]) -> OwnWord {
        let mut letters: Vec<Letter> = Vec::new();
        for (i, part) in parts.iter().enumerate() {
            if i > 0 {
                letters.push(Letter { one: Vec::new(), more: Vec::new(), gap: true, times: 1 });
            }
            let units: Vec<u16> = squeeze(part).collect();
            let mut at = 0;
            while at < units.len() {
                let len = char_at(&units, at).1;
                let letter = Letter::new(&units[at..at + len]);
                match letters.last_mut() {
                    Some(last) if !last.gap && last.one == letter.one && last.more == letter.more => last.times += 1,
                    _ => letters.push(letter),
                }
                at += len;
            }
        }
        let stars = |c: &u16| is(*c, '*') || is(*c, MASK);
        let first = letters.first().map_or(Vec::new(), |l| {
            l.one.iter().copied().filter(|c| !stars(c)).chain(l.more.iter().map(|m| m[0])).collect()
        });
        let weight = parts.iter().flatten().filter(|&&c| !is_digit(c)).count().min(2);
        OwnWord { letters, weight, first }
    }

    /// The longest match from the start of `word`: how long it is.
    pub fn prefix_of(&self, word: &[u16]) -> Option<usize> {
        let mut states = States::new(self);
        states.enter(word, 0, 0);
        let mut best = None;
        for at in 1..=word.len() {
            if states.empty() {
                break;
            }
            if states.advance(word, at, usize::MAX).is_some() {
                best = Some(at);
            }
        }
        best
    }

    /// The first match in `text` from `from` on, the longest of those that begin there.
    /// It can only begin where a word does.
    pub fn find(&self, text: &[u16], from: usize) -> Option<(usize, usize)> {
        let mut states = States::new(self);
        let mut best: Option<(usize, usize)> = None;
        for at in from..=text.len() {
            let limit = best.map_or(usize::MAX, |(start, _)| start);
            if let Some(start) = states.advance(text, at, limit) {
                best = Some((start, at));
            }
            if best.is_some() && states.empty() {
                break;
            }
            if best.is_none() && at < text.len() && begins_word(text, at) {
                states.enter(text, at, at);
            }
        }
        best
    }
}

fn begins_word(text: &[u16], at: usize) -> bool {
    at == 0 || {
        let before = text[at - 1];
        !(is_latin(before) || is_cyrillic(before) || is_digit(before))
    }
}

impl Letter {
    fn new(units: &[u16]) -> Letter {
        let c = units[0];
        let table: &[Lookalike] = if is_cyrillic(c) {
            tables::CYRILLIC
        } else if is_latin(c) {
            tables::LATIN
        } else {
            let (one, more) = if units.len() == 1 { (units.to_vec(), vec![]) } else { (vec![], vec![units.to_vec()]) };
            return Letter { one, more, gap: false, times: 1 };
        };
        let look = table.iter().find(|l| is(c, l.letter));
        let mut one = look.map_or(units.to_vec(), |l| l.one.encode_utf16().collect());
        one.extend(['*', MASK].map(|c| c as u16));
        if look.is_some_and(|l| l.six) {
            one.push('6' as u16);
        }
        let more = look.map_or(&[][..], |l| l.more).iter().map(|m| m.encode_utf16().collect()).collect();
        Letter { one, more, gap: false, times: 1 }
    }

    /// How many units of the text from `at` on can stand for the letter: every possibility.
    fn lengths(&self, text: &[u16], at: usize) -> impl Iterator<Item = usize> {
        let one = if self.gap { is_gap(text[at]) } else { self.one.contains(&text[at]) };
        let more = self.more.iter().filter(move |m| text[at..].starts_with(m)).map(Vec::len);
        one.then_some(1).into_iter().chain(more)
    }
}

fn is_gap(c: u16) -> bool {
    has_space(c) || ".,!?;:-_~\"'«»()".encode_utf16().any(|gap| gap == c)
}

/// The longest thing that stands for one letter has three units; a ring of four keeps what waits.
const AHEAD: usize = 4;

/// Which letters of the word could have been read up to each of the next places, and where the
/// earliest such match began.
struct States<'a> {
    word: &'a OwnWord,
    /// For every place ahead, letter and count: the start of the match.
    waiting: [Vec<(usize, usize, usize)>; AHEAD],
}

impl<'a> States<'a> {
    fn new(word: &'a OwnWord) -> States<'a> {
        States { word, waiting: [const { Vec::new() }; AHEAD] }
    }

    fn empty(&self) -> bool {
        self.waiting.iter().all(Vec::is_empty)
    }

    /// A match may begin at `at`.
    fn enter(&mut self, text: &[u16], at: usize, start: usize) {
        self.read(text, at, 0, 1, start);
    }

    fn read(&mut self, text: &[u16], at: usize, letter: usize, count: usize, start: usize) {
        if at >= text.len() {
            return;
        }
        for len in self.word.letters[letter].lengths(text, at) {
            let list = &mut self.waiting[(at + len) % AHEAD];
            match list.iter_mut().find(|s| s.0 == letter && s.1 == count) {
                Some(known) => known.2 = known.2.min(start),
                None => list.push((letter, count, start)),
            }
        }
    }

    /// Goes on from everything that was read up to `at`; the earliest start of a word that is
    /// complete there. Matches that began after `limit` are given up.
    fn advance(&mut self, text: &[u16], at: usize, limit: usize) -> Option<usize> {
        let mut complete = None;
        let mut here = std::mem::take(&mut self.waiting[at % AHEAD]);
        here.sort_unstable_by_key(|s| s.2);
        for &(letter, count, start) in &here {
            let last = letter + 1 == self.word.letters.len();
            let enough = count >= self.word.letters[letter].times;
            if start > limit {
                break;
            }
            if last && enough {
                complete = Some(start);
            }
            self.read(text, at, letter, if enough { count } else { count + 1 }, start);
            if enough && !last {
                self.read(text, at, letter + 1, 1, start);
            }
        }
        here.clear();
        self.waiting[at % AHEAD] = here;
        complete
    }
}

/// The own words from the settings, looked up by how a word begins.
#[derive(Default)]
pub(super) struct OwnWords {
    words: Vec<(OwnWord, usize)>,
    pub phrases: Vec<(OwnWord, usize)>,
}

impl OwnWords {
    /// Adds the normalized `word`, known outside as `number`.
    pub fn add(&mut self, word: &[u16], number: usize) {
        let parts: Vec<Vec<u16>> =
            word.split(|&c| has_space(c)).map(letters_only).filter(|part| !part.is_empty()).collect();
        match parts.len() {
            0 => {}
            1 => self.words.push((OwnWord::new(&parts), number)),
            _ => self.phrases.push((OwnWord::new(&parts), number)),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty() && self.phrases.is_empty()
    }

    /// Single words a text word may begin with.
    pub fn candidates(&self, first: u16) -> impl Iterator<Item = &(OwnWord, usize)> {
        self.words.iter().filter(move |(word, _)| word.first.contains(&first))
    }
}

/// A word of the settings without its separators.
pub(super) fn letters_only(word: &[u16]) -> Vec<u16> {
    let keep = |c: char| matches!(c, '*' | '@' | '$' | '{' | '}') || is_letter(c) || is_number(c);
    let mut out = Vec::new();
    let mut at = 0;
    while at < word.len() {
        let (c, len) = char_at(word, at);
        if keep(c) {
            out.extend_from_slice(&word[at..at + len]);
        }
        at += len;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    fn word(s: &str) -> OwnWord {
        OwnWord::new(&s.split(' ').map(units).collect::<Vec<_>>())
    }

    #[test]
    fn words_match_from_their_start() {
        let own = word("хрен");
        assert_eq!(own.prefix_of(&units("хрень")), Some(4));
        assert_eq!(own.prefix_of(&units("khpeh")), Some(5));
        assert_eq!(own.prefix_of(&units("ххрр*нн")), Some(7));
        assert_eq!(own.prefix_of(&units("хре")), None);
        assert_eq!(own.prefix_of(&units("ахрен")), None);
        assert_eq!(word("ванна").prefix_of(&units("вана")), None);
        assert_eq!(word("😀").prefix_of(&units("😀")), Some(2));
    }

    #[test]
    fn phrases_are_found_anywhere() {
        let own = word("сам дурак");
        assert_eq!(own.find(&units("ты сам, дурак!"), 0), Some((3, 13)));
        assert_eq!(own.find(&units("ты сам дурак!"), 0), Some((3, 12)));
        assert_eq!(own.find(&units("сам сам   дурак"), 0), Some((4, 15)));
        assert_eq!(own.find(&units("всам дурак"), 0), None);
    }
}
