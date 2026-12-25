//! Is this word a swear word? One word at a time, without separators; [`super::scan`] takes texts
//! apart.

use std::collections::HashSet;
use std::sync::LazyLock;

use super::extra::OwnWords;
use super::pattern::{MASK, Match, Program, code};
use super::tables::{self, GROUPS};
use super::text::{is, is_cyrillic, is_digit, is_latin, squeeze};

/// Whose word it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Source {
    /// Index in [`GROUPS`].
    Group(usize),
    /// The streamer's own word with this number.
    Own(usize),
}

impl Source {
    pub fn is_group(self, id: &str) -> bool {
        matches!(self, Source::Group(g) if GROUPS[g].id == id)
    }
}

/// A swear word at the start of a word, or `skip` units into it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Hit {
    pub source: Source,
    pub len: usize,
    pub skip: usize,
}

struct Patterns {
    cyrillic: Option<Program>,
    latin: Option<Program>,
    cyrillic_anywhere: Option<Program>,
    latin_anywhere: Option<Program>,
}

static PATTERNS: LazyLock<Vec<Patterns>> = LazyLock::new(|| {
    let cyrillic = |prefixes, root| Program::new(prefixes, root, tables::CYRILLIC, tables::SIX);
    let latin = |root| Program::new("", root, tables::LATIN, tables::SIX);
    let patterns = GROUPS.iter().map(|g| Patterns {
        cyrillic: cyrillic(g.prefixes, g.cyrillic),
        latin: latin(g.latin),
        cyrillic_anywhere: cyrillic("", g.cyrillic_anywhere),
        latin_anywhere: latin(g.latin_anywhere),
    });
    patterns.collect()
});

/// Longer words are judged by their beginning.
const WORD_MAX: usize = 64;

/// The words to look for.
#[derive(Default)]
pub(super) struct Swears {
    /// Indexes in [`GROUPS`].
    pub groups: Vec<usize>,
    pub own: OwnWords,
    /// Words that are never covered.
    pub allowed: HashSet<Vec<u16>>,
}

pub(super) fn is_star(c: u16) -> bool {
    is(c, '*') || is(c, MASK)
}

pub(super) fn has_cyrillic(word: &[u16]) -> bool {
    word.iter().any(|&c| is_cyrillic(c))
}

pub(super) fn has_latin(word: &[u16]) -> bool {
    word.iter().any(|&c| is_latin(c))
}

impl Swears {
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty() && self.own.is_empty()
    }

    pub fn allows(&self, word: &[u16]) -> bool {
        !self.allowed.is_empty() && self.allowed.contains(word)
    }

    fn patterns(&self) -> impl Iterator<Item = (usize, &'static Patterns)> + '_ {
        self.groups.iter().map(|&g| (g, &PATTERNS[g]))
    }

    /// A whole word: as it is, then without what is often glued to it (`сука1`, `2хуя`,
    /// `LULхуй`, `@streamerхуй`), then for unmistakable roots inside (`идинахуй`).
    pub fn find(&self, word: &[u16]) -> Option<Hit> {
        if word.len() < 2 || self.allows(word) {
            return None;
        }
        let hit = self.at_start(word);
        if hit.is_some() || word.iter().any(|&c| is_star(c)) {
            return hit;
        }
        let digits = word.iter().rev().take_while(|&&c| is_digit(c)).count();
        let without_digits = &word[..word.len() - digits];
        if digits > 0 && without_digits.len() >= 3 {
            let hit = self.at_start(without_digits);
            if hit.is_some() {
                return hit;
            }
        }
        if let Some(skip) = glued_latin(word).filter(|skip| word.len() - skip >= 2)
            && let Some(hit) = self.at_start(&word[skip..])
        {
            return Some(Hit { skip, ..hit });
        }
        if word.len() >= 5 { self.anywhere(&word[..word.len().min(WORD_MAX)]) } else { None }
    }

    /// A swear word at the start of `word`.
    pub fn at_start(&self, word: &[u16]) -> Option<Hit> {
        if word.len() < 2 || is_star(word[0]) || self.allows(word) {
            return None;
        }
        let (cyrillic, latin) = (has_cyrillic(word), has_latin(word));
        if !(cyrillic || latin) || !enough_letters(word) {
            return None;
        }
        let word = Word::new(word);
        let own = self.own_at_start(word.units());
        if own.is_some() {
            return own;
        }
        if word.units().iter().any(|&c| is_star(c)) {
            let hit = if cyrillic { self.longest(&word, latin, |p| p.cyrillic.as_ref(), true) } else { None };
            return hit.or_else(|| latin.then(|| self.longest(&word, false, |p| p.latin.as_ref(), false))?);
        }
        if cyrillic
            && let Some((group, found)) = self.first(&word, |p| p.cyrillic.as_ref())
            && word.accepts_cyrillic(found, latin)
            && number_ok(word.units(), found.end, 2)
        {
            if !latin || !word.only_prefixes_are_cyrillic(found) {
                return Some(Hit { source: Source::Group(group), len: found.end, skip: 0 });
            }
            // A Russian prefix on a Latin word («отEbay», «наhui»): the Latin word decides.
            let prefix = word.units().iter().take_while(|&&c| is_cyrillic(c)).count();
            return self.at_start(&word.units()[prefix..]);
        }
        if latin
            && let Some((group, found)) = self.first(&word, |p| p.latin.as_ref())
            && number_ok(word.units(), found.end, 2)
        {
            return Some(Hit { source: Source::Group(group), len: found.end, skip: 0 });
        }
        None
    }

    fn own_at_start(&self, word: &[u16]) -> Option<Hit> {
        self.own.candidates(word[0]).find_map(|(own, number)| {
            let len = own.prefix_of(word)?;
            number_ok(word, len, own.weight).then_some(Hit { source: Source::Own(*number), len, skip: 0 })
        })
    }

    fn first(&self, word: &Word, script: impl Fn(&Patterns) -> Option<&Program>) -> Option<(usize, Match)> {
        self.patterns().find_map(|(g, p)| Some((g, script(p)?.match_at(word.codes(), 0)?)))
    }

    /// With stars a word is ambiguous (`п*дор` could be two words): the longest match wins, and of
    /// equal ones the one with fewer letters spent on prefixes (`с**ий`).
    fn longest(
        &self,
        word: &Word,
        latin: bool,
        script: impl Fn(&Patterns) -> Option<&Program>,
        cyrillic: bool,
    ) -> Option<Hit> {
        let mut best: Option<(usize, Match)> = None;
        for (group, patterns) in self.patterns() {
            let Some(found) = script(patterns).and_then(|p| p.match_at(word.codes(), 0)) else { continue };
            if cyrillic && !word.accepts_cyrillic(found, latin) || !number_ok(word.units(), found.end, 2) {
                continue;
            }
            let better =
                best.is_none_or(|(_, b)| found.end > b.end || found.end == b.end && found.prefixes < b.prefixes);
            if better {
                best = Some((group, found));
            }
        }
        best.map(|(group, found)| Hit { source: Source::Group(group), len: found.end, skip: 0 })
    }

    /// Roots that are unmistakable wherever they stand (`нупиздец`).
    fn anywhere(&self, word: &[u16]) -> Option<Hit> {
        let word = Word::cut(word);
        let units = word.units();
        let cyrillic = has_cyrillic(units);
        let script = |p: &'static Patterns| if cyrillic { &p.cyrillic_anywhere } else { &p.latin_anywhere };
        let (group, skip, end) = (0..units.len()).find_map(|at| {
            self.patterns().find_map(|(g, p)| Some((g, at, script(p).as_ref()?.match_at(word.codes(), at)?.end)))
        })?;
        let found = &units[skip..end];
        let sure = if cyrillic {
            // The root itself in Russian letters: «awpезда» is a Latin word and «езда».
            found.iter().filter(|&&c| is_cyrillic(c)).count() >= 2 && is_cyrillic(found[0]) && !has_latin(found)
        } else {
            number_ok(found, found.len(), 2)
        };
        sure.then_some(Hit { source: Source::Group(group), len: found.len(), skip })
    }
}

/// `@nick_1` or `LUL` right before Cyrillic letters: how long it is.
fn glued_latin(word: &[u16]) -> Option<usize> {
    let at = usize::from(is(word[0], '@'));
    let name = word[at..].iter().take_while(|&&c| is_latin(c) || is_digit(c) || is(c, '_')).count();
    (name > 0 && word.get(at + name).is_some_and(|&c| is_cyrillic(c))).then_some(at + name)
}

/// Stars stand for letters, but there must be two real ones and no fewer than stars.
fn enough_letters(word: &[u16]) -> bool {
    let stars = word.iter().filter(|&&c| is_star(c)).count();
    let letters = word.len() - stars;
    stars == 0 || letters >= 2 && letters >= stars
}

/// A word that begins with a digit is mostly a number with a unit («619р», «360s»): the match must
/// hold `weight` characters that are no digits.
fn number_ok(word: &[u16], len: usize, weight: usize) -> bool {
    !is_digit(word[0]) || word[..len].iter().filter(|&&c| !is_digit(c)).count() >= weight
}

/// A word prepared for the patterns, no longer than they look.
struct Word {
    units: [u16; WORD_MAX],
    codes: [u8; WORD_MAX],
    len: usize,
}

impl Word {
    /// Stretched letters are shortened: «хуууууй» → «хууй».
    fn new(word: &[u16]) -> Word {
        if word.len() > 3 { Word::from(squeeze(word)) } else { Word::cut(word) }
    }

    fn cut(word: &[u16]) -> Word {
        Word::from(word.iter().copied())
    }

    fn from(units: impl Iterator<Item = u16>) -> Word {
        let mut word = Word { units: [0; WORD_MAX], codes: [0; WORD_MAX], len: 0 };
        for unit in units.take(WORD_MAX) {
            word.units[word.len] = unit;
            word.codes[word.len] = code(unit);
            word.len += 1;
        }
        word
    }

    fn units(&self) -> &[u16] {
        &self.units[..self.len]
    }

    fn codes(&self) -> &[u8] {
        &self.codes[..self.len]
    }

    /// In a mix of alphabets a Cyrillic pattern counts only with Cyrillic letters close to the
    /// match: «Hyundai-овский» and «Ebayа» are none.
    fn accepts_cyrillic(&self, found: Match, latin: bool) -> bool {
        let signs = self.units()[..found.end].iter().filter(|&&c| !is_latin(c) && !is_cyrillic(c)).count();
        !latin || has_cyrillic(&self.units()[..(found.end + 1 + signs).min(self.len)])
    }

    /// The root is all Latin, only the prefix is Russian.
    fn only_prefixes_are_cyrillic(&self, found: Match) -> bool {
        let start = self.units().iter().take_while(|&&c| is_cyrillic(c)).count();
        start > 0 && start <= found.prefixes && !has_cyrillic(&self.units()[start..])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(word: &str) -> Option<(&'static str, usize, usize)> {
        let swears = Swears { groups: (0..GROUPS.len()).collect(), ..Swears::default() };
        let hit = swears.find(&word.encode_utf16().collect::<Vec<_>>())?;
        let Source::Group(g) = hit.source else { panic!("no own words here") };
        Some((GROUPS[g].id, hit.skip, hit.len))
    }

    #[test]
    fn swear_words_in_every_dress() {
        assert_eq!(found("хуй"), Some(("hui", 0, 3)));
        assert_eq!(found("пи3дец"), Some(("pizd", 0, 4)));
        assert_eq!(found("blyat"), Some(("blya", 0, 5)));
        assert_eq!(found("streamerхуй"), Some(("hui", 8, 3)));
        assert_eq!(found("идинахуй"), Some(("hui", 3, 5)));
        assert_eq!(found("п*дор").map(|f| f.0), Some("pidor"));
        assert_eq!(found("сука1").map(|f| f.0), Some("suka"));
    }

    #[test]
    fn ordinary_words_stay() {
        for word in ["хутор", "сукно", "команда", "hyundai", "ebay", "619р", "бляха", "мудрый", "отebay", "awpезда"]
        {
            assert_eq!(found(word), None, "{word}");
        }
    }
}
