//! Replacement rules: a word, a phrase, some signs or a `!command` becomes a picture.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::Value;
use streamchat_core::model::Emote;

use super::text::{is_look_selector, is_space};
use super::words::{Pattern, ends_phrase, ends_word, in_link, starts_phrase, starts_word, stem};
use super::{CleanPicture, js_text};
use crate::filters::detect_kind;
use crate::unicode::{is_punct_or_symbol, trim};

/// A picture from the settings.
#[derive(Clone, Debug)]
pub(super) struct Image {
    url: Arc<str>,
    name: String,
}

impl Image {
    /// Only what the pages load as well: `https://` and uploaded pictures.
    pub fn read(image: Option<&Value>) -> Option<Image> {
        let image = image?;
        let url = image.get("url")?.as_str()?;
        let name = image.get("name").map(js_text).unwrap_or_default();
        (url.starts_with("https://") || url.starts_with("/img/")).then(|| Image { url: url.into(), name })
    }

    pub fn instead_of(&self, original: &str) -> CleanPicture {
        let name = if self.name.is_empty() { original } else { &self.name };
        CleanPicture { covers: false, ..self.picture(name, original) }
    }

    pub fn covering(&self, original: &str) -> CleanPicture {
        CleanPicture { covers: true, ..self.picture("***", original) }
    }

    fn picture(&self, name: &str, original: &str) -> CleanPicture {
        CleanPicture {
            name: name.to_string(),
            url: self.url.clone(),
            emoji: None,
            char: None,
            big: false,
            instead_of: Some(original.to_string()),
            covers: false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Command,
    Text,
    Phrase,
    Word,
}

impl Kind {
    /// Whether the characters around `at` allow a match to begin there.
    fn starts(self, text: &str, at: usize) -> bool {
        match self {
            Kind::Command | Kind::Text => true,
            Kind::Phrase => starts_phrase(text, at),
            Kind::Word => starts_word(text, at),
        }
    }

    fn ends(self, text: &str, at: usize) -> bool {
        match self {
            Kind::Command | Kind::Text => true,
            Kind::Phrase => ends_phrase(text, at),
            Kind::Word => ends_word(text, at),
        }
    }

    /// Links are left alone, also by signs (`:/` in `https://`). An emoji glued to the end of a
    /// link is not part of it.
    fn spares_links(self, found: &str) -> bool {
        matches!(self, Kind::Phrase | Kind::Word) || found.bytes().all(|b| b.is_ascii_graphic())
    }
}

struct Rule {
    text: String,
    any_case: bool,
    forms: bool,
    pattern: Pattern,
    image: Image,
}

impl Rule {
    fn read(rule: &Value) -> Option<(Kind, Rule)> {
        if rule.get("enabled") == Some(&Value::Bool(false)) {
            return None;
        }
        let text = rule.get("pattern").map(js_text)?;
        let text = trim(&text);
        let image = Image::read(rule.get("image"))?;
        if text.is_empty() {
            return None;
        }
        let kind = |name: &str| match name {
            "command" => Some(Kind::Command),
            "text" => Some(Kind::Text),
            "phrase" => Some(Kind::Phrase),
            "word" => Some(Kind::Word),
            _ => None,
        };
        let kind = rule.get("kind").and_then(Value::as_str).and_then(kind).or_else(|| kind(detect_kind(text)))?;
        let flag = |name| rule.get(name).is_some_and(|v| *v == Value::Bool(true));
        let (any_case, forms) = (flag("anyCase"), kind == Kind::Word && flag("forms"));
        let pattern = match kind {
            Kind::Phrase => Pattern::phrase(text, any_case),
            _ if forms => Pattern::text(stem(text), any_case, true),
            _ => Pattern::text(text, any_case, false),
        };
        Some((kind, Rule { text: text.to_string(), any_case, forms, pattern, image }))
    }
}

/// Rules of one kind, the ones that win first.
struct RuleSet {
    kind: Kind,
    rules: Vec<Rule>,
    /// Which rules can match where this character stands, sorted by it.
    by_first: Vec<(char, Vec<usize>)>,
}

impl RuleSet {
    /// Long before short, exact case before any case.
    fn new(kind: Kind, mut rules: Vec<Rule>) -> RuleSet {
        rules.sort_by_key(|r| (std::cmp::Reverse(r.text.encode_utf16().count()), r.any_case));
        let mut by_first: HashMap<char, Vec<usize>> = HashMap::new();
        for (i, rule) in rules.iter().enumerate() {
            for &c in rule.pattern.first() {
                let list = by_first.entry(c).or_default();
                if list.last() != Some(&i) {
                    list.push(i);
                }
            }
        }
        let mut by_first: Vec<_> = by_first.into_iter().collect();
        by_first.sort_unstable_by_key(|&(c, _)| c);
        RuleSet { kind, rules, by_first }
    }

    fn starting_with(&self, c: char) -> &[usize] {
        self.by_first.binary_search_by_key(&c, |&(first, _)| first).map_or(&[], |i| &self.by_first[i].1)
    }

    /// Everything in `text` that a rule replaces: from, to and the rule.
    fn find(&self, text: &str) -> Vec<(usize, usize, &Rule)> {
        let mut found = Vec::new();
        let mut free_from = 0;
        for (at, c) in text.char_indices() {
            let candidates = self.starting_with(c);
            if at < free_from || candidates.is_empty() || !self.kind.starts(text, at) {
                continue;
            }
            let ends = |text: &str, at| self.kind.ends(text, at);
            let hit = candidates.iter().find_map(|&i| Some((self.rules[i].pattern.end_at(text, at, ends)?, i)));
            if let Some((end, i)) = hit {
                free_from = end;
                if !(self.kind.spares_links(&text[at..end]) && in_link(text, at)) {
                    found.push((at, end, &self.rules[i]));
                }
            }
        }
        found
    }
}

/// A piece of a message on its way through the filters.
#[derive(Clone, Debug)]
pub(super) enum Piece<'a> {
    Text(&'a str),
    /// A picture of the message itself.
    Emote(&'a Emote),
    Picture(CleanPicture),
    /// A swear word under stars.
    Stars {
        shown: String,
        orig: &'a str,
    },
}

pub(super) struct Rules {
    commands: RuleSet,
    texts: RuleSet,
    phrases: RuleSet,
    words: RuleSet,
    /// Whole names of emotes, in this case and in any, with the number of the rule in
    /// [`Rules::emote_rules`].
    emotes: HashMap<String, usize>,
    emotes_any_case: HashMap<String, usize>,
}

impl Rules {
    pub fn new(rules: Option<&Value>) -> Rules {
        let mut kinds = [Kind::Command, Kind::Text, Kind::Phrase, Kind::Word].map(|kind| (kind, Vec::new()));
        for (kind, rule) in rules.and_then(Value::as_array).into_iter().flatten().filter_map(Rule::read) {
            if let Some((_, list)) = kinds.iter_mut().find(|(k, _)| *k == kind) {
                list.push(rule);
            }
        }
        let [commands, texts, phrases, words] = kinds.map(|(kind, list)| RuleSet::new(kind, list));
        let (emotes, emotes_any_case) = (HashMap::new(), HashMap::new());
        let mut all = Rules { commands, texts, phrases, words, emotes, emotes_any_case };
        all.index_emotes();
        all
    }

    pub fn is_empty(&self) -> bool {
        [&self.commands, &self.texts, &self.phrases, &self.words].iter().all(|set| set.rules.is_empty())
    }

    /// The rules for emotes, numbered in the order they win.
    fn emote_rules(&self) -> impl Iterator<Item = &Rule> {
        [&self.texts, &self.phrases, &self.words].into_iter().flat_map(|set| &set.rules)
    }

    fn index_emotes(&mut self) {
        let (mut exact, mut any_case) = (HashMap::new(), HashMap::new());
        for (i, rule) in self.emote_rules().enumerate().filter(|(_, rule)| !rule.forms) {
            let key = without_selectors(&rule.text);
            if rule.any_case {
                any_case.entry(lower(&key)).or_insert(i);
            } else {
                exact.entry(one_ye(&key)).or_insert(i);
            }
        }
        (self.emotes, self.emotes_any_case) = (exact, any_case);
    }

    /// Applies all rules; whether something was replaced, and whether a command was.
    pub fn apply(&self, pieces: &mut Vec<Piece>) -> (bool, bool) {
        let mut replaced = false;
        for piece in pieces.iter_mut() {
            if let Piece::Emote(emote) = piece
                && let Some(picture) = self.for_emote(emote)
            {
                *piece = Piece::Picture(picture);
                replaced = true;
            }
        }
        let command = self.replace_command(pieces);
        replaced |= command;
        for rules in [&self.texts, &self.phrases, &self.words] {
            replaced |= replace(pieces, rules);
        }
        (replaced, command)
    }

    /// The picture for an emote or emoji of the platform with the name of a rule.
    fn for_emote(&self, emote: &Emote) -> Option<CleanPicture> {
        let sign = emote.char.as_deref().unwrap_or_default();
        // YouTube sends emoji as pictures: both the name (`:rainbow_flag:`) and the sign count.
        let names = [&emote.name, sign].map(without_selectors);
        let whole = names.iter().filter(|name| !name.is_empty()).flat_map(|name| {
            [self.emotes.get(&one_ye(name)).copied(), self.emotes_any_case.get(&lower(name)).copied()]
        });
        let whole = whole.flatten().min();
        let begins = |rule: &Rule| {
            let stem = stem(&rule.text);
            if rule.any_case {
                lower(&emote.name).starts_with(&lower(stem))
            } else {
                one_ye(&emote.name).starts_with(&one_ye(stem))
            }
        };
        let form = self.emote_rules().enumerate().take(whole.unwrap_or(usize::MAX));
        let form = form.filter(|(_, rule)| rule.forms && !emote.name.is_empty()).find(|(_, rule)| begins(rule));
        let rule = self.emote_rules().nth(form.map(|(i, _)| i).or(whole)?)?;
        Some(rule.image.instead_of(if sign.is_empty() { &emote.name } else { sign }))
    }

    /// A message that begins with `!command`: the whole word, or without the punctuation after it.
    fn replace_command(&self, pieces: &mut Vec<Piece>) -> bool {
        let Some(&Piece::Text(text)) = pieces.first() else { return false };
        let Some((start, word)) = command_of(text) else { return false };
        let bare = word.trim_end_matches(is_punct_or_symbol);
        let find = |word: &str| self.commands.rules.iter().find(|rule| rule.is_command(word));
        let found = find(word).map(|rule| (rule, word));
        let Some((rule, word)) = found.or_else(|| find(bare).filter(|_| bare.len() > 1).map(|rule| (rule, bare)))
        else {
            return false;
        };
        let picture = Piece::Picture(rule.image.instead_of(word));
        pieces.splice(0..1, [Piece::Text(&text[..start]), picture, Piece::Text(&text[start + word.len()..])]);
        true
    }
}

impl Rule {
    fn is_command(&self, word: &str) -> bool {
        if self.any_case { lower(&self.text) == lower(word) } else { one_ye(&self.text) == one_ye(word) }
    }
}

/// The `!command` a text begins with, and where it stands.
fn command_of(text: &str) -> Option<(usize, &str)> {
    let word = text.trim_start_matches(is_space);
    let start = text.len() - word.len();
    let word = &word[..word.find(is_space).unwrap_or(word.len())];
    (word.starts_with('!') && word.len() > 1).then_some((start, word))
}

fn replace(pieces: &mut Vec<Piece>, rules: &RuleSet) -> bool {
    if rules.rules.is_empty() {
        return false;
    }
    split(pieces, |text, out| {
        let mut last = 0;
        for (start, end, rule) in rules.find(text) {
            out.push(Piece::Text(&text[last..start]));
            out.push(Piece::Picture(rule.image.instead_of(&text[start..end])));
            last = end;
        }
        last
    })
}

/// Takes the texts among the pieces apart. `cut` adds the first pieces of a text to the list and
/// returns how much of the text they are; nothing added means that the text stays.
pub(super) fn split<'a>(
    pieces: &mut Vec<Piece<'a>>,
    mut cut: impl FnMut(&'a str, &mut Vec<Piece<'a>>) -> usize,
) -> bool {
    let mut any = false;
    for piece in std::mem::take(pieces) {
        let Piece::Text(text) = piece else {
            pieces.push(piece);
            continue;
        };
        let before = pieces.len();
        let done = cut(text, pieces);
        any |= pieces.len() > before;
        pieces.push(Piece::Text(&text[done..]));
    }
    any
}

fn without_selectors(text: &str) -> String {
    text.chars().filter(|&c| !is_look_selector(c)).collect()
}

/// `ё` and `е` are one letter in every mode.
fn one_ye(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c == 'ё' {
                'е'
            } else if c == 'Ё' {
                'Е'
            } else {
                c
            }
        })
        .collect()
}

fn lower(text: &str) -> String {
    let lower = text.to_lowercase();
    if lower.encode_utf16().count() == text.encode_utf16().count() {
        return lower.replace('ё', "е");
    }
    // A letter whose lower case is longer stays as it is.
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        let mut lower = c.to_lowercase();
        out.push(if lower.len() == 1 { lower.next().unwrap_or(c) } else { c });
    }
    out.replace('ё', "е")
}
