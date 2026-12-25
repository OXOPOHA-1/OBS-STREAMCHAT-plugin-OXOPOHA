//! Stream Chat rules: the server-side logic that decides what happens to a message and to the
//! settings that govern it.
//!
//! * [`filters`]: sanitizing and merging the `filters` settings (censor, replacement rules,
//!   commands, anti-spam, highlight), which travel as JSON.
//! * [`antispam`]: marking repeats and floods, and the key that folds equal messages together.
//! * [`commands`]: the moderator chat commands that edit the replacement rules.
//! * [`demo`]: the messages of the "Test" button and the filter preview.
//!
//! Call [`register_locales`] once at start-up so the texts in the moderator journal and the demo
//! messages are translated.

pub mod antispam;
pub mod cleaner;
pub mod commands;
pub mod demo;
pub mod filters;
mod unicode;
#[rustfmt::skip]
mod unicode_tables;

pub use antispam::{Antispam, AntispamSettings, repeat_key, spam_key};
pub use commands::{CommandSettings, Commands, EmoteImage, EmoteLookup, LookupError, RulesSink, SevenTvEmote};
pub use demo::filters_demo_message;

use streamchat_core::i18n::{self, Lang};

/// Registers this crate's translations.
pub fn register_locales() {
    i18n::register(Lang::En, include_str!("../locale/en-US.ini"));
    i18n::register(Lang::Ru, include_str!("../locale/ru-RU.ini"));
    i18n::register(Lang::Uk, include_str!("../locale/uk-UA.ini"));
}
