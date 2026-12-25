//! Swear words, replacements and mentions, applied to what people write.
//!
//! The pages do the same in `web/js/filters.js`; both follow the same list of cases
//! (`tests/fixtures/filter-cases.json`), so a word that is covered in the panel is covered on
//! stream too. The word tables are taken out of that script: after a change there run
//! `node web/dev/make-filter-cases.mjs`.

mod extra;
mod pattern;
mod rules;
mod scan;
mod swears;
#[rustfmt::skip]
mod tables;
#[cfg(test)]
mod tests;
mod text;
mod words;

use std::sync::Arc;

use serde_json::Value;
use streamchat_core::model::{Emote, Part};

use crate::unicode::collapse_spaces;
use rules::{Image, Piece, Rules};
use scan::{Found, scan};
use swears::{Source, Swears};
use tables::GROUPS;
use text::{chars, is_look_selector, is_word, normalize_word};
use words::{Pattern, ends_word, starts_word};

/// A message after the filters.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cleaned {
    pub parts: Vec<Clean>,
    /// It holds a swear word and the streamer wants such messages hidden.
    pub hide: bool,
    /// It is a `!command` that a replacement turned into something to show.
    pub command: bool,
}

/// A piece of a message after the filters.
#[derive(Clone, Debug, PartialEq)]
pub enum Clean {
    Text(String),
    /// A covered word: the stars, and what was written.
    Stars {
        shown: String,
        orig: String,
    },
    Picture(CleanPicture),
}

#[derive(Clone, Debug, PartialEq)]
pub struct CleanPicture {
    pub name: String,
    pub url: Arc<str>,
    pub emoji: Option<bool>,
    pub char: Option<String>,
    pub big: bool,
    /// What it stands for when it replaced something; nothing for an emote of the message itself.
    pub instead_of: Option<String>,
    /// It covers a swear word.
    pub covers: bool,
}

/// What happens to swear words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// A picture; stars where the streamer chose none.
    Image,
    Stars,
    /// The whole message goes; the page decides what to show instead.
    Hide,
}

/// The `filters` settings, ready to be applied to messages.
pub struct Cleaner {
    rules: Rules,
    /// Swear words are looked for only if there are any and the streamer wants it.
    censor: bool,
    swears: Swears,
    mode: Mode,
    image: Option<Image>,
    /// By index in [`GROUPS`].
    group_images: Vec<Option<Image>>,
    /// By the number of the own word.
    own_images: Vec<Option<Image>>,
}

impl Cleaner {
    pub fn new(filters: &Value) -> Cleaner {
        let censor = &filters["censor"];
        let group = |g: &tables::Group| &censor["groups"][g.id];
        let on = |g: &tables::Group| group(g)["enabled"].as_bool().unwrap_or(g.default_on);
        let mut swears =
            Swears { groups: (0..GROUPS.len()).filter(|&i| on(&GROUPS[i])).collect(), ..Swears::default() };
        for word in censor["whitelist"].as_str().unwrap_or_default().split([',', ';', '\n', '\r']) {
            swears.allowed.extend(scan::allowed_forms(&normalize_word(word)));
        }
        let mut own_images = Vec::new();
        for own in censor["extra"].as_array().into_iter().flatten() {
            let word = normalize_word(&js_text(own.get("word").unwrap_or(own)));
            if chars(&word).any(is_word) {
                swears.own.add(&word, own_images.len());
                own_images.push(Image::read(own.get("image")));
            }
        }
        Cleaner {
            rules: Rules::new(filters.get("rules")),
            censor: censor["enabled"] == Value::Bool(true) && !swears.is_empty(),
            swears,
            mode: match censor["mode"].as_str() {
                Some("stars") => Mode::Stars,
                Some("hide") => Mode::Hide,
                _ => Mode::Image,
            },
            image: Image::read(censor.get("image")),
            group_images: GROUPS.iter().map(|g| Image::read(group(g).get("image"))).collect(),
            own_images,
        }
    }

    pub fn clean(&self, parts: &[Part]) -> Cleaned {
        let mut pieces: Vec<Piece> = parts
            .iter()
            .map(|p| match p {
                Part::Text { v } => Piece::Text(v),
                Part::Emote(e) => Piece::Emote(e),
            })
            .collect();
        let (replaced, command) = if self.rules.is_empty() { (false, false) } else { self.rules.apply(&mut pieces) };
        let censored = self.censor && rules::split(&mut pieces, |text, out| self.cover(text, out));
        let parts = if replaced || censored { join(pieces) } else { pieces.into_iter().map(Clean::from).collect() };
        Cleaned { parts, hide: censored && self.mode == Mode::Hide, command }
    }

    /// Adds the pieces of `text` up to its last swear word; returns where that ends.
    fn cover<'a>(&self, text: &'a str, out: &mut Vec<Piece<'a>>) -> usize {
        let mut last = 0;
        for found in scan(text, &self.swears) {
            if found.start < last {
                continue;
            }
            let orig = &text[found.start..found.end];
            out.push(Piece::Text(&text[last..found.start]));
            out.push(match self.image_for(found.source) {
                Some(image) => Piece::Picture(image.covering(orig)),
                None => Piece::Stars { shown: stars(orig, found.letters), orig },
            });
            last = found.end;
        }
        last
    }

    fn image_for(&self, source: Source) -> Option<&Image> {
        if self.mode != Mode::Image {
            return None;
        }
        let own = match source {
            Source::Group(group) => &self.group_images[group],
            Source::Own(number) => &self.own_images[number],
        };
        own.as_ref().or(self.image.as_ref())
    }

    /// Swear words in names, labels and the like become stars.
    pub fn name(&self, name: &str) -> String {
        let mut out = String::with_capacity(name.len());
        let mut last = 0;
        let found: Vec<Found> = if self.censor { scan(name, &self.swears) } else { Vec::new() };
        for found in found {
            if found.start >= last {
                out.push_str(&name[last..found.start]);
                out.push_str(&stars(&name[found.start..found.end], found.letters));
                last = found.end;
            }
        }
        out + &name[last..]
    }
}

/// The first letter, and a star for each of the others.
fn stars(orig: &str, letters: usize) -> String {
    let mut out: String = orig.chars().take(1).collect();
    out.push_str(&"*".repeat(letters.saturating_sub(1).max(1)));
    out
}

impl From<Piece<'_>> for Clean {
    fn from(piece: Piece) -> Clean {
        match piece {
            Piece::Text(text) => Clean::Text(text.to_string()),
            Piece::Stars { shown, orig } => Clean::Stars { shown, orig: orig.to_string() },
            Piece::Picture(picture) => Clean::Picture(picture),
            Piece::Emote(emote) => Clean::Picture(CleanPicture::from(emote)),
        }
    }
}

impl From<&Emote> for CleanPicture {
    fn from(e: &Emote) -> CleanPicture {
        CleanPicture {
            name: e.name.clone(),
            url: e.url.as_str().into(),
            emoji: e.emoji,
            char: e.char.clone(),
            big: e.big,
            instead_of: None,
            covers: false,
        }
    }
}

/// Texts that became neighbours are joined, empty ones dropped.
fn join(pieces: Vec<Piece>) -> Vec<Clean> {
    let mut out: Vec<Clean> = Vec::with_capacity(pieces.len());
    for piece in pieces {
        match (piece, out.last_mut()) {
            (Piece::Text(""), _) => {}
            (Piece::Text(text), Some(Clean::Text(before))) => before.push_str(text),
            (piece, _) => out.push(piece.into()),
        }
    }
    out
}

/// A text setting; numbers are texts too.
fn js_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// Finds messages that mention the streamer or a word of theirs.
///
/// Whole words in any case; from five letters on in other forms too («Стример» → «Стримеру»), shorter
/// ones not: «макс» does not find «максимум».
pub struct Mentions {
    patterns: Vec<Pattern>,
}

/// Longer words are cut, in UTF-16 units.
const MENTION_MAX: usize = 100;

impl Mentions {
    /// `words` from the settings, `me` the streamer's own names.
    pub fn new(words: &[String], me: &[String]) -> Mentions {
        let mut list: Vec<String> = Vec::new();
        for word in words.iter().chain(me) {
            let word: String = word
                .chars()
                .filter(|&c| !is_look_selector(c))
                .map(|c| if c.is_ascii_control() { ' ' } else { c })
                .collect();
            let word = collapse_spaces(&word);
            let mut units = 0;
            let word: String = word
                .trim_start_matches('@')
                .chars()
                .take_while(|c| {
                    units += c.len_utf16();
                    units <= MENTION_MAX
                })
                .collect();
            if !list.contains(&word) {
                list.push(word);
            }
        }
        Mentions { patterns: list.iter().filter_map(|word| Pattern::mention(word)).collect() }
    }

    pub fn found_in(&self, text: &str) -> bool {
        !self.patterns.is_empty()
            && text.char_indices().any(|(at, c)| {
                let mut candidates = self.patterns.iter().filter(|p| p.first().contains(&c)).peekable();
                candidates.peek().is_some()
                    && starts_word(text, at)
                    && candidates.any(|p| p.end_at(text, at, ends_word).is_some())
            })
    }
}
