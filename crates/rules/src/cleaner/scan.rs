//! Finds swear words in a text, however they are taken apart: `х.у.й`, `х у й`, `х🔥у🔥й`, `бл#ть`.

use super::extra::{OwnWord, letters_only};
use super::pattern::MASK;
use super::swears::{Hit, Source, Swears, has_cyrillic};
use super::tables;
use super::text::{
    Normalized, char_at, chars, has_space, is, is_cyrillic, is_digit, is_latin, is_letter, is_letterish,
    is_punctuation, is_word, last_char, link_at, same,
};

/// A swear word in a text.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Found {
    /// Bytes of the text.
    pub start: usize,
    pub end: usize,
    pub source: Source,
    /// Its length without separators, in letters.
    pub letters: usize,
}

/// The swear words of a text, in order. They can overlap.
pub(super) fn scan(text: &str, swears: &Swears) -> Vec<Found> {
    if text.is_empty() || swears.is_empty() {
        return Vec::new();
    }
    let normalized = Normalized::new(text);
    let mut scan =
        Scan { swears, text, low: &normalized.units, normalized: &normalized, hits: vec![], covered: vec![] };
    let tokens = scan.tokens();
    if !swears.own.phrases.is_empty() {
        scan.phrases();
    }
    scan.words(&tokens);
    let mut hits = scan.hits;
    if !swears.own.phrases.is_empty() {
        hits.sort_by_key(|h| h.start);
    }
    for hit in &mut hits {
        (hit.start, hit.end) = normalized.bytes(hit.start, hit.end);
    }
    hits
}

/// What stands between white space: `start..end`, and in it the word without punctuation around it.
struct Token {
    start: usize,
    end: usize,
    word_start: usize,
    word_end: usize,
}

impl Token {
    fn punctuation_after(&self) -> usize {
        self.end - self.word_end
    }
}

/// Letters without a separator between them.
#[derive(Clone, Copy)]
struct Piece {
    start: usize,
    end: usize,
}

impl Piece {
    fn len(&self) -> usize {
        self.end - self.start
    }
}

/// How firmly a separator divides a word, from weak to strong.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Divides {
    /// `х.у.й`: joined.
    Softly,
    /// `,` `!` `…` end a phrase: joined only between single letters.
    Firmly,
    /// `х🔥у🔥й`: joined after a single letter.
    AsPicture,
}

/// What stands between two pieces.
#[derive(Clone, Copy)]
struct Gap {
    start: usize,
    end: usize,
    divides: Divides,
    /// It may stand for a letter: `бл.ть`, `п!дор`.
    mask: bool,
}

const APOSTROPHES: &str = "'’‘`´ʼ";
const FIRM: &str = ",;!?…";
const MASKS: &str = ".#%_-?!~";
const VOWELS: &str = "аеиоуыэюяіaeiouy";

fn among(c: u16, set: &str) -> bool {
    set.encode_utf16().any(|other| other == c)
}

fn is_vowel(word: &[u16]) -> bool {
    word.len() == 1 && among(word[0], VOWELS)
}

fn is_one_letter_word(word: &[u16]) -> bool {
    tables::ONE_LETTER_WORDS.iter().any(|w| same(word, w))
}

/// Two ordinary words with a missing space («за-бан», «её.блин»), not one word in disguise.
fn are_two_words(a: &[u16], b: &[u16]) -> bool {
    let known = |words: &[&str], word| words.iter().any(|w| same(word, w));
    same(a, "ее")
        || (a.len() > 1 || b.len() > 1)
            && known(tables::GLUE_RIGHT, b)
            && (is_one_letter_word(a) || known(tables::GLUE_LEFT, a))
}

/// One letter, possibly repeated (`яяя`) or written with two characters (`}{`, `ya`).
fn is_one_letter(word: &[u16]) -> bool {
    let Some(&first) = word.first() else { return false };
    if word.len() <= 6 && word.iter().all(|&c| c == first) {
        return is_letterish(char_at(word, 0).0);
    }
    word.len() <= 10
        && word.len().is_multiple_of(2)
        && tables::LETTER_PAIRS.iter().any(|pair| same(&word[..2], pair))
        && word.chunks(2).all(|pair| pair == &word[..2])
}

/// `Shure-ом`, `Job'ом`: a Latin word with a Russian ending. How long the Latin word is.
fn latin_before_ending(word: &[u16]) -> Option<usize> {
    let latin = word.iter().take_while(|&&c| is_latin(c) || is_digit(c)).count();
    let ending = word.get(latin + 1..)?;
    let fits = latin >= 2
        && is_latin(word[0])
        && among(word[latin], "'’-")
        && matches!(ending.len(), 1..=7)
        && ending.iter().all(|&c| is_cyrillic(c));
    fits.then_some(latin)
}

/// Which piece holds the unit `at` of the joined word, and where in it.
fn locate(pieces: &[Piece], mut at: usize) -> (Piece, usize) {
    let holds = pieces.iter().find(|p| {
        let here = at < p.len();
        at -= if here { 0 } else { p.len() };
        here
    });
    (*holds.unwrap_or(&pieces[pieces.len() - 1]), at)
}

fn is_upper(text: &str) -> bool {
    text.chars().flat_map(char::to_uppercase).eq(text.chars())
}

fn is_lower(text: &str) -> bool {
    text.to_lowercase() == text
}

fn is_lower_char(c: char) -> bool {
    c.to_lowercase().eq([c])
}

struct Scan<'a> {
    swears: &'a Swears,
    text: &'a str,
    low: &'a [u16],
    normalized: &'a Normalized,
    /// Positions are those of `low` until the scan is over.
    hits: Vec<Found>,
    /// Where own phrases were found: nothing else counts there.
    covered: Vec<(usize, usize)>,
}

impl<'a> Scan<'a> {
    fn word(&self, piece: Piece) -> &'a [u16] {
        &self.low[piece.start..piece.end]
    }

    fn original(&self, start: usize, end: usize) -> &'a str {
        self.normalized.original(self.text, start, end)
    }

    fn push(&mut self, start: usize, end: usize, source: Source, letters: usize) {
        if !self.covered.iter().any(|&(s, e)| start < e && end > s) {
            self.hits.push(Found { start, end, source, letters });
        }
    }

    // ------------------------------------------------------------ taking the text apart

    fn tokens(&self) -> Vec<Token> {
        let mut tokens = Vec::new();
        let mut at = 0;
        while at < self.low.len() {
            if has_space(self.low[at]) {
                at += 1;
                continue;
            }
            let start = at;
            while at < self.low.len() && !has_space(self.low[at]) {
                at += 1;
            }
            // Links are left alone, but not a word glued to the front of one.
            let end = link_at(&self.low[start..at]).map_or(at, |link| start + link);
            if end > start {
                tokens.push(self.token(start, end));
            }
        }
        tokens
    }

    fn token(&self, start: usize, end: usize) -> Token {
        let chunk = &self.low[start..end];
        let mut lead = 0;
        while lead < chunk.len() {
            let (c, len) = char_at(chunk, lead);
            if matches!(c, '@' | '$') || is_word(c) || same(&chunk[lead..chunk.len().min(lead + 2)], "}{") {
                break;
            }
            lead += len;
        }
        if lead == chunk.len() {
            return Token { start, end, word_start: end, word_end: end };
        }
        let mut word = chunk.len();
        while word > 0
            && let (c, len) = last_char(&chunk[..word])
            && !(matches!(c, '@' | '$' | '*') || is_word(c))
        {
            word -= len;
        }
        // «}{» at the end is a letter.
        if let Some(at) = chunk[word..].windows(2).rposition(|pair| same(pair, "}{")) {
            word += at + 2;
        }
        Token { start, end, word_start: start + lead, word_end: start + word }
    }

    /// Own phrases are looked for in the whole text, and nothing else counts where one is.
    fn phrases(&mut self) {
        let mut found: Vec<Found> = Vec::new();
        for (phrase, number) in &self.swears.own.phrases {
            found.extend(self.occurrences(phrase, *number));
        }
        found.sort_by(|a, b| a.start.cmp(&b.start).then(b.end.cmp(&a.end)));
        for hit in found {
            if self.covered.last().is_none_or(|&(_, end)| hit.start >= end) {
                self.covered.push((hit.start, hit.end));
                self.hits.push(hit);
            }
        }
    }

    fn occurrences(&self, phrase: &OwnWord, number: usize) -> Vec<Found> {
        let mut found = Vec::new();
        let mut from = 0;
        if !self.low.iter().any(|c| phrase.first.contains(c)) {
            return found;
        }
        while from < self.low.len()
            && let Some((start, match_end)) = phrase.find(self.low, from)
        {
            // Up to the end of its last word.
            let rest = &self.low[match_end..];
            let end = match_end + rest.iter().take_while(|&&c| is(c, '*') || is_word(char_at(&[c], 0).0)).count();
            let letters = self.low[start..match_end].iter().filter(|&&c| !has_space(c)).count();
            found.push(Found { start, end, source: Source::Own(number), letters });
            from = end.max(start + 1);
        }
        found
    }

    // ------------------------------------------------------------ word by word

    fn words(&mut self, tokens: &[Token]) {
        let mut at = 0;
        while at < tokens.len() {
            let token = &tokens[at];
            if token.word_end <= token.word_start {
                at += 1;
                continue;
            }
            let run = self.spaced_run(&tokens[at..]);
            if run >= 3 {
                self.spaced_word(&tokens[at..at + run]);
                at += run;
                continue;
            }
            let (start, end) = (token.word_start, token.word_end);
            // «@» is an «а» (@хуеть) or a mention (@Suka_Chan).
            if !self.judge(start, end) && is(self.low[start], '@') {
                self.judge(start + 1, end);
            }
            at += 1;
        }
    }

    /// How many single letters follow each other with spaces between them: `х у й`.
    fn spaced_run(&self, tokens: &[Token]) -> usize {
        let letter = |t: &Token| is_one_letter(&self.low[t.word_start..t.word_end]);
        let near = |a: &Token, b: &Token| {
            b.word_start == b.start
                && b.start - a.end <= 2
                && match a.punctuation_after() {
                    0 => true,
                    1 => among(self.low[a.word_end], ".,"),
                    _ => false,
                }
        };
        if !letter(&tokens[0]) {
            return 0;
        }
        1 + tokens.windows(2).take_while(|pair| letter(&pair[1]) && near(&pair[0], &pair[1])).count()
    }

    fn spaced_word(&mut self, tokens: &[Token]) {
        let letters: Vec<Piece> = tokens.iter().map(|t| Piece { start: t.word_start, end: t.word_end }).collect();
        // It may begin after the first letter only if that is a word of its own («я х у й», not «т е б е»).
        let starts = if is_one_letter_word(self.word(letters[0])) { 2 } else { 1 };
        for first in 0..starts.min(letters.len() - 2) {
            let word = self.join(&letters[first..]);
            if let Some(hit) = self.swears.find(&word) {
                let start = locate(&letters[first..], hit.skip).0.start;
                let end = letters[letters.len() - 1].end;
                return self.push(start, end, hit.source, word.len() - hit.skip);
            }
        }
    }

    fn join(&self, pieces: &[Piece]) -> Vec<u16> {
        pieces.iter().flat_map(|&p| self.word(p)).copied().collect()
    }

    /// Whether `start..end` holds a swear word, or is one the streamer allows.
    fn judge(&mut self, start: usize, end: usize) -> bool {
        let word = &self.low[start..end];
        if self.swears.allows(word) {
            return true;
        }
        if chars(word).all(is_letterish) {
            self.plain_word(Piece { start, end })
        } else {
            self.divided_word(start, end)
        }
    }

    fn plain_word(&mut self, piece: Piece) -> bool {
        let word = self.word(piece);
        let Some(hit) = self.swears.find(word) else {
            // х$й
            return self.unmask(&[piece], &[], false);
        };
        !self.is_name(hit, piece.start, piece.end, word) && self.push_hit(hit, piece)
    }

    fn push_hit(&mut self, hit: Hit, piece: Piece) -> bool {
        self.push(piece.start + hit.skip, piece.end, hit.source, piece.len() - hit.skip);
        true
    }

    fn piece(&mut self, piece: Piece) -> bool {
        let word = self.word(piece);
        match self.swears.find(word) {
            Some(hit) if !self.is_name(hit, piece.start, piece.end, word) => self.push_hit(hit, piece),
            _ => false,
        }
    }

    /// «ЕБ» in capitals is an abbreviation; «Нигер» and «Хачик» with one are names.
    fn is_name(&self, hit: Hit, start: usize, end: usize, word: &[u16]) -> bool {
        if hit.source.is_group("eb") && word.len() == 2 {
            return is_upper(self.original(start, end));
        }
        if !hit.source.is_group("slurs") || !begins_like_a_name(word) {
            return false;
        }
        let mut letters = self.original(start, end).chars().filter(|&c| is_letter(c));
        let capital = letters.next().is_some_and(|c| !is_lower_char(c));
        let rest: Vec<char> = letters.collect();
        capital && rest.iter().all(|&c| is_lower_char(c)) && rest.iter().any(|&c| !c.to_uppercase().eq([c]))
    }

    // ------------------------------------------------------------ words with separators in them

    fn divided_word(&mut self, start: usize, end: usize) -> bool {
        let word = &self.low[start..end];
        if let Some(latin) = latin_before_ending(word) {
            let Some(hit) = self.swears.find(&word[..latin]) else { return false };
            self.push(start, end, hit.source, latin);
            return true;
        }
        let (pieces, gaps) = self.take_apart(start, end);
        if pieces.is_empty() {
            return false;
        }
        let spelled = pieces.iter().all(|&p| is_one_letter(self.word(p)));
        let mut found = false;
        let mut first = 0;
        for k in 0..=gaps.len() {
            if k == gaps.len() || !self.joins(pieces[k], gaps[k], pieces[k + 1], spelled) {
                found |= self.segment(&pieces[first..=k], &gaps[first..k]);
                first = k + 1;
            }
        }
        // «!», «?» and «..» divide a word, but they can be a letter of it as well.
        if !found && gaps.iter().any(|g| g.mask && g.divides == Divides::Firmly) {
            let mut first = 0;
            for k in 0..=gaps.len() {
                if gaps.get(k).is_some_and(|g| g.mask || g.divides == Divides::Softly) {
                    continue;
                }
                found |= k > first && self.unmask(&pieces[first..=k], &gaps[first..k], false);
                first = k + 1;
            }
        }
        found
    }

    fn take_apart(&self, start: usize, end: usize) -> (Vec<Piece>, Vec<Gap>) {
        let latin = !has_cyrillic(&self.low[start..end]);
        let (pieces, gaps) = self.split(start, end, latin, false);
        // An apostrophe divides single letters (х'у'й), and one Latin letter from the rest
        // (s'ebatsya). Else it is part of the word: от'ебись, don't.
        let has_apostrophe = gaps.iter().any(|g| self.low[g.start..g.end].iter().any(|&c| among(c, APOSTROPHES)));
        let one_latin_letter = || {
            let first = self.word(pieces[0]);
            latin && pieces.len() == 2 && first.len() == 1 && is_latin(first[0]) && !among(first[0], "aeiouy")
        };
        if has_apostrophe && !pieces.iter().all(|&p| is_one_letter(self.word(p))) && !one_latin_letter() {
            return self.split(start, end, latin, true);
        }
        (pieces, gaps)
    }

    fn split(&self, start: usize, end: usize, latin: bool, apostrophe_is_letter: bool) -> (Vec<Piece>, Vec<Gap>) {
        let mut pieces: Vec<Piece> = Vec::new();
        let mut gaps: Vec<Gap> = Vec::new();
        let mut gap: Option<Gap> = None;
        let mut at = start;
        while at < end {
            let (c, len) = char_at(self.low, at);
            let divides = if is_letterish(c) {
                None
            } else if FIRM.contains(c) {
                Some(Divides::Firmly)
            } else if APOSTROPHES.contains(c) {
                let apart = if latin { Divides::Softly } else { Divides::AsPicture };
                (!apostrophe_is_letter).then_some(apart)
            } else if is_punctuation(c) || "+=^`´|~<>−∙°′″".contains(c) {
                Some(Divides::Softly)
            } else {
                Some(Divides::AsPicture)
            };
            match (divides, &mut gap, pieces.last_mut()) {
                (Some(divides), Some(gap), _) => {
                    gap.end = at + len;
                    gap.divides = gap.divides.max(divides);
                }
                (Some(divides), None, _) => gap = Some(Gap { start: at, end: at + len, divides, mask: false }),
                (None, None, Some(piece)) => piece.end = at + len,
                (None, _, last) => {
                    if last.is_some() {
                        gaps.extend(gap);
                    }
                    gap = None;
                    pieces.push(Piece { start: at, end: at + len });
                }
            }
            at += len;
        }
        for gap in &mut gaps {
            let signs = &self.low[gap.start..gap.end];
            if gap.divides == Divides::Softly && signs.windows(2).any(|two| same(two, "..")) {
                gap.divides = Divides::Firmly;
            }
            gap.mask = signs.len() <= 2 && signs.iter().all(|&c| among(c, MASKS));
        }
        (pieces, gaps)
    }

    /// Whether the pieces around a gap can be one word. `spelled`: the whole word is written
    /// letter by letter.
    fn joins(&self, a: Piece, gap: Gap, b: Piece, spelled: bool) -> bool {
        let (a, b) = (self.word(a), self.word(b));
        match gap.divides {
            Divides::Softly => !are_two_words(a, b),
            _ if spelled => true,
            // х😂уй, but not и😂обновление
            Divides::AsPicture => a.len() == 1 && (b.len() == 1 || !is_vowel(a)),
            Divides::Firmly => false,
        }
    }

    /// Pieces that can be one word: first joined, then with the gaps as letters, then one by one.
    fn segment(&mut self, pieces: &[Piece], gaps: &[Gap]) -> bool {
        let (first, last) = (pieces[0], pieces[pieces.len() - 1]);
        if pieces.len() == 1 {
            return first.len() >= 2 && self.piece(first);
        }
        if self.are_initials(pieces, gaps) {
            // «х.й» is a word with a mask; «Ж.Д.», «ж.д», «Е.А.» are initials and abbreviations.
            if pieces.len() == 2
                && is_lower(self.original(first.start, last.end))
                && !self.low.get(last.end).is_some_and(|&c| is(c, '.'))
                && self.unmask(pieces, gaps, true)
            {
                return true;
            }
        } else {
            let word = self.join(pieces);
            if let Some(hit) = self.swears.find(&word)
                && !self.is_name(hit, first.start, last.end, &word)
            {
                let (piece, inside) = locate(pieces, hit.skip);
                self.push(piece.start + inside, last.end, hit.source, word.len() - hit.skip);
                return true;
            }
            if self.unmask(pieces, gaps, false) {
                return true;
            }
        }
        self.one_by_one(pieces)
    }

    /// Single letters in a row (three and more) count as a word, longer pieces each for itself.
    fn one_by_one(&mut self, pieces: &[Piece]) -> bool {
        let mut found = false;
        for run in pieces.chunk_by(|a, b| a.len() == 1 && b.len() == 1) {
            if run[0].len() > 1 {
                found |= self.piece(run[0]);
            } else if run.len() >= 3 {
                let word = self.join(run);
                if let Some(hit) = self.swears.find(&word) {
                    self.push(run[hit.skip].start, run[run.len() - 1].end, hit.source, word.len() - hit.skip);
                    found = true;
                }
            }
        }
        found
    }

    /// «Е.Б.», «Е.Б.Иванова»: two single letters with a dot are not joined.
    fn are_initials(&self, pieces: &[Piece], gaps: &[Gap]) -> bool {
        let dot = |g: Gap| same(&self.low[g.start..g.end], ".");
        if pieces[0].len() != 1 || pieces[1].len() != 1 || !dot(gaps[0]) {
            return false;
        }
        let Some(&name) = pieces.get(2) else { return true };
        if name.len() == 1 {
            return false;
        }
        let mut letters = self.original(name.start, name.end).chars();
        let capital = letters.next().is_some_and(|c| c.is_uppercase() && is_letter(c));
        is_upper(self.original(pieces[0].start, pieces[1].end))
            && capital
            && letters.next().is_some_and(|c| c.is_lowercase() && is_letter(c))
    }

    // ------------------------------------------------------------ signs in place of letters

    /// `бл.ть`, `х#й`, `п!дор`, `х$й`: the word was not found without the signs, so they are tried
    /// as letters. `only_hui`: nothing but that group counts.
    ///
    /// Not every sign is one: «ох!уехал» and «до.уйдёт» are two words, «е-мое» and «ху-ху» have the
    /// sign at the edge of the match, and dots, dashes and underscores occur in Latin words anyway.
    fn unmask(&mut self, pieces: &[Piece], gaps: &[Gap], only_hui: bool) -> bool {
        let inner_dollar = |word: &[u16]| word.len() > 2 && word[1..word.len() - 1].iter().any(|&c| is(c, '$'));
        if !gaps.iter().any(|g| g.mask) && !pieces.iter().any(|&p| inner_dollar(self.word(p))) {
            return false;
        }
        let single = pieces.iter().all(|p| p.len() == 1);
        let letters: usize = pieces.iter().map(Piece::len).sum();
        if single && pieces.len() > 2 || letters > 8 {
            return false;
        }
        let Some(masked) = self.masked_word(pieces, gaps, single, letters) else { return false };
        let end = pieces[pieces.len() - 1].end;
        for word in [masked.exclaimed.as_ref(), masked.starred.as_ref()].into_iter().flatten() {
            let Some(hit) = self.swears.at_start(word) else { continue };
            // The sign must stand inside of the match, not at its end.
            let last = last_unit(word, hit.len);
            let inside = masked.signs.iter().any(|&s| s <= last) && !masked.signs.contains(&last);
            if inside && (!only_hui || hit.source.is_group("hui")) {
                self.push(pieces[0].start, end, hit.source, word.len());
                return true;
            }
        }
        false
    }

    fn masked_word(&self, pieces: &[Piece], gaps: &[Gap], single: bool, letters: usize) -> Option<Masked> {
        let cyrillic = pieces.iter().any(|&p| has_cyrillic(self.word(p)));
        let is_word = |w: &[u16]| w.len() >= 2 || is_one_letter_word(w);
        let (mut starred, mut exclaimed) = (Vec::new(), Vec::new());
        let mut signs = Vec::new();
        let mut exclamations = false;
        let mut strict = single;
        let mut use_stars = letters <= 6;
        for (k, &piece) in pieces.iter().enumerate() {
            let word = self.word(piece);
            if k > 0 {
                let (gap, before) = (gaps[k - 1], self.word(pieces[k - 1]));
                let text = &self.low[gap.start..gap.end];
                strict |= gap.mask && gap.divides == Divides::Firmly && is_word(before) && is_word(word);
                let letter = self.may_be_letter(gap, before, word);
                // «!» for «и» is a safer guess than any letter, so it is always tried.
                let exclamation = same(text, "!")
                    && has_cyrillic(before) == has_cyrillic(word)
                    && !(before.len() == 1 && is_vowel(before));
                if letter || exclamation {
                    for &c in text {
                        signs.push(starred.len());
                        starred.push(MASK as u16);
                        let i = if cyrillic { 'и' } else { 'i' };
                        exclaimed.push(if is(c, '!') { i } else { MASK } as u16);
                        exclamations |= is(c, '!');
                    }
                    use_stars &= letter;
                }
            }
            for (i, &c) in word.iter().enumerate() {
                let mask = is(c, '$') && i > 0 && i + 1 < word.len();
                if mask {
                    signs.push(starred.len());
                }
                let c = if mask { MASK as u16 } else { c };
                starred.push(c);
                exclaimed.push(c);
            }
        }
        if signs.is_empty() || strict && self.swears.at_start(&self.join(pieces)).is_some() {
            return None;
        }
        Some(Masked { exclaimed: exclamations.then_some(exclaimed), starred: use_stars.then_some(starred), signs })
    }

    /// Whether the gap can be a letter between `a` and `b`.
    fn may_be_letter(&self, gap: Gap, a: &[u16], b: &[u16]) -> bool {
        let text = &self.low[gap.start..gap.end];
        // The same alphabet on both sides: «e#тема», «вы-by» are none.
        if !gap.mask || has_cyrillic(a) != has_cyrillic(b) || are_two_words(a, b) {
            return false;
        }
        if gap.divides == Divides::Firmly {
            // After a one-letter word («а!уехал») and between words («ох!уехал») a phrase ends.
            let ends_phrase = if a.len() == 1 {
                is_one_letter_word(a) || is_vowel(a) && text.iter().any(|&c| among(c, "!?"))
            } else {
                a.len() > 2 || b.len() > 2
            };
            return has_cyrillic(a) && !ends_phrase;
        }
        text.iter().all(|&c| among(c, "#%~")) || has_cyrillic(a)
    }
}

/// A word with signs for letters, as it is tried.
struct Masked {
    /// `!` as «и».
    exclaimed: Option<Vec<u16>>,
    /// Every sign as any letter.
    starred: Option<Vec<u16>>,
    /// Where the signs are.
    signs: Vec<usize>,
}

/// Where the last letter of a match of `len` letters stands in `word`: matching shortens
/// stretched letters first.
fn last_unit(word: &[u16], len: usize) -> usize {
    if word.len() <= 3 {
        return len - 1;
    }
    let mut kept = (0..word.len()).filter(|&i| i < 2 || word[i] != word[i - 1] || word[i] != word[i - 2]);
    kept.nth(len - 1).unwrap_or(word.len() - 1)
}

/// «Нигер», «Хачик»: a country, a river, an Armenian name.
fn begins_like_a_name(word: &[u16]) -> bool {
    let starts = |start: &str| word.get(..5).is_some_and(|word| same(word, start));
    starts("хачик") || (starts("нигер") || starts("нігер")) && !word.get(5).is_some_and(|&c| is(c, 'г'))
}

/// Allowed words from the settings: also without their separators and with stretched letters shortened.
pub(super) fn allowed_forms(word: &[u16]) -> Vec<Vec<u16>> {
    let text: Vec<char> = chars(word).collect();
    let Some(start) = text.iter().position(|&c| is_word(c)) else { return Vec::new() };
    let end = text.iter().rposition(|&c| is_word(c) || c == '*').unwrap_or(start);
    let word: Vec<u16> = text[start..=end].iter().collect::<String>().encode_utf16().collect();
    let joined = letters_only(&word);
    let squeezed = if joined.len() > 3 { super::text::squeeze(&joined).collect() } else { joined.clone() };
    vec![word, joined, squeezed]
}
