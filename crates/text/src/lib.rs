//! Letters: which font has them, where they stand, what they look like.
//!
//! [`Fonts::lay`] breaks a text into lines, with everything languages need (joined and reordered
//! scripts, other fonts for missing characters, emoji), and gives back every single letter with its
//! place, so that each of them can be moved on its own. [`Fonts::draw`] turns one of them into a
//! small picture, plain, thicker or out of focus. [`marks`] are the signs the plugin brings along.

mod draw;
mod lay;
pub mod marks;
mod soften;
mod ties;

use std::collections::HashMap;
use std::sync::Arc;

use parley::fontique::{Blob, Collection, CollectionOptions, FallbackKey, FamilyId, Script, SourceCache};
use parley::{FontContext, GenericFamily, Layout, LayoutContext};

pub use draw::{Look, Picture};
pub use lay::{Block, Even, Glyph, Kind, Letter, Lines, Piece, Room, Side, Style};

/// A font in one size, weight and slant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FaceId(u32);

/// The fonts of this computer and the ones the plugin brings along.
pub struct Fonts {
    cx: FontContext,
    work: LayoutContext<u16>,
    layout: Layout<u16>,
    /// Where a word had to be torn in the text that was laid last.
    torn: Vec<usize>,
    /// The families the plugin brings along.
    own: Vec<String>,
    /// Families that are asked after the wanted one and before whatever the system suggests.
    after: Vec<String>,
    /// What became of the names of families that were asked for.
    members: HashMap<String, Member>,
    /// How high the capital letters of a family are, by its name, weight, width and slant.
    capitals: HashMap<(String, u32, u32, bool), f32>,
    faces: Vec<draw::Face>,
    face_ids: HashMap<draw::FaceKey, FaceId>,
    brush: draw::Brush,
}

/// A family, and which weight and width of it a longer name means.
#[derive(Clone, Debug, PartialEq)]
struct Member {
    family: String,
    weight: Option<f32>,
    width: Option<f32>,
}

/// The scripts that get the symbol fonts behind their own: a symbol has no script and takes the one
/// of the text around it.
const SCRIPTS: &[&[u8; 4]] = &[
    b"Zyyy", b"Zinh", b"Latn", b"Cyrl", b"Grek", b"Arab", b"Hebr", b"Thai", b"Hani", b"Hira", b"Kana", b"Hang",
    b"Deva", b"Armn", b"Geor", b"Beng", b"Taml", b"Telu", b"Knda", b"Mlym", b"Laoo", b"Khmr", b"Mymr", b"Ethi",
];

impl Default for Fonts {
    fn default() -> Fonts {
        Fonts::new()
    }
}

impl Fonts {
    /// Asks the system which fonts it has: this takes a moment, one for all chats is enough.
    pub fn new() -> Fonts {
        let mut fonts = Fonts {
            cx: FontContext {
                collection: Collection::new(CollectionOptions { shared: false, system_fonts: true }),
                // A shared one finds a file again that some glyphs are still drawn from. Otherwise
                // it would be taken for a new font each time, with new pictures of every letter.
                source_cache: SourceCache::new_shared(),
            },
            work: LayoutContext::new(),
            layout: Layout::new(),
            torn: Vec::new(),
            own: Vec::new(),
            after: Vec::new(),
            members: HashMap::new(),
            capitals: HashMap::new(),
            faces: Vec::new(),
            face_ids: HashMap::new(),
            brush: draw::Brush::new(),
        };
        let (after, symbols): (&[&str], &[&str]) = if cfg!(windows) {
            (&["Segoe UI"], &["Segoe UI Symbol", "Cambria Math", "Segoe UI Historic"])
        } else if cfg!(target_os = "macos") {
            (&["Helvetica Neue"], &["Apple Symbols", "STIX Two Math"])
        } else {
            (&["Noto Sans", "DejaVu Sans"], &["Noto Sans Symbols", "Noto Sans Symbols 2", "Noto Sans Math"])
        };
        fonts.after = after.iter().map(|s| (*s).into()).collect();
        let ids: Vec<FamilyId> = symbols.iter().filter_map(|n| fonts.cx.collection.family_id(n)).collect();
        for script in SCRIPTS {
            fonts.also(script, &ids);
        }
        fonts
    }

    /// Adds families behind the ones the system suggests for a script. Asking first copies the
    /// system's answer: an entry that exists would hide it.
    fn also(&mut self, script: &[u8; 4], ids: &[FamilyId]) {
        let all = &mut self.cx.collection;
        let key = FallbackKey::new(Script::from_bytes(*script), None);
        let list: Vec<FamilyId> = all.fallback_families(key).chain(ids.iter().copied()).collect();
        all.set_fallbacks(key, list.into_iter());
    }

    /// A font file that comes with the plugin. Returns the names of its families.
    pub fn add(&mut self, bytes: impl AsRef<[u8]> + Send + Sync + 'static) -> Vec<String> {
        let blob = Blob::new(Arc::new(bytes) as Arc<dyn AsRef<[u8]> + Send + Sync>);
        self.members.clear();
        self.capitals.clear();
        let all = &mut self.cx.collection;
        let ids: Vec<FamilyId> = all.register_fonts(blob, None).into_iter().map(|(id, _)| id).collect();
        if all.generic_families(GenericFamily::SansSerif).next().is_none() {
            // On a system without any fonts everything is written with this one.
            all.set_generic_families(GenericFamily::SansSerif, ids.iter().copied());
        }
        let names: Vec<String> = ids.iter().filter_map(|id| all.family_name(*id).map(String::from)).collect();
        for name in &names {
            if !self.own.contains(name) {
                self.own.push(name.clone());
            }
        }
        names
    }

    /// The families that came with [`Fonts::add`].
    pub fn own(&self) -> &[String] {
        &self.own
    }

    /// Which font a name means; of several names with commas between them the first one that is here.
    fn member(&mut self, names: &str) -> Member {
        if let Some(known) = self.members.get(names) {
            return known.clone();
        }
        let mut list = names.split(',').map(str::trim).filter(|n| !n.is_empty());
        let found = list.clone().find_map(|n| self.one(n)).unwrap_or_else(|| {
            // None of them: the ones behind have their turn.
            Member { family: list.next().unwrap_or_default().to_string(), weight: None, width: None }
        });
        if self.members.len() > 500 {
            self.members.clear();
        }
        self.members.insert(names.to_string(), found.clone());
        found
    }

    /// Fonts are sorted by families: "Segoe UI Black" or "Arial Narrow" are none of their own,
    /// although other programs list them. The last words say which member of the family is meant.
    fn one(&mut self, name: &str) -> Option<Member> {
        const WORDS: [(&str, Option<f32>, Option<f32>); 16] = [
            ("thin", Some(100.0), None),
            ("extralight", Some(200.0), None),
            ("light", Some(300.0), None),
            ("semilight", Some(350.0), None),
            ("regular", Some(400.0), None),
            ("medium", Some(500.0), None),
            ("semibold", Some(600.0), None),
            ("demibold", Some(600.0), None),
            ("bold", Some(700.0), None),
            ("extrabold", Some(800.0), None),
            ("heavy", Some(900.0), None),
            ("black", Some(900.0), None),
            ("semicondensed", None, Some(0.875)),
            ("condensed", None, Some(0.75)),
            ("narrow", None, Some(0.75)),
            ("expanded", None, Some(1.25)),
        ];
        let mut found = Member { family: name.to_string(), weight: None, width: None };
        while self.cx.collection.family_id(&found.family).is_none() {
            let (rest, last) = found.family.rsplit_once(' ')?;
            let (_, weight, width) = WORDS.iter().find(|w| last.eq_ignore_ascii_case(w.0))?;
            found = Member {
                family: rest.trim_end().to_string(),
                weight: found.weight.or(*weight),
                width: found.width.or(*width),
            };
        }
        Some(found)
    }

    /// The names of all families, sorted.
    pub fn families(&mut self) -> Vec<String> {
        let mut names: Vec<String> = self.cx.collection.family_names().map(String::from).collect();
        // Fonts with a leading "@" are the same ones turned for vertical writing.
        names.retain(|n| !n.starts_with('@') && !n.starts_with('.'));
        names.sort_by_key(|n| n.to_lowercase());
        names.dedup();
        names
    }
}

#[cfg(test)]
mod tests;
