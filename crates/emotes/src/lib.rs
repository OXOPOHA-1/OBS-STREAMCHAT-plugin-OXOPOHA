//! Stream Chat emotes: 7TV, BetterTTV, FrankerFaceZ and platform emote sets.
//!
//! - [`Emotes`] is the book connectors use (through `streamchat_core::services::EmoteBook`): it
//!   turns emote codes in message text into emote parts, per platform and channel.
//! - [`SevenTv`] looks emotes up in the 7TV catalogue for the settings page and moderator commands.
//! - [`set_id_of`], [`user_id_of`] and [`parse_7tv_id`] read the links people paste.

mod book;
mod disk;
mod fetch;
mod links;
mod live;
mod loader;
mod map;
mod profile;
mod replace;
mod seventv;
mod sources;
mod state;

pub use book::{EmoteFiles, EmoteHit, EmoteRef, Emotes};
pub use links::{is_7tv_id, parse_7tv_id, set_id_of, user_id_of};
pub use map::EmoteMap;
pub use seventv::{Found, Image, Item, LookupError, SevenTv};
pub use state::Pending;

/// Registers this crate's translations.
pub fn register_locales() {
    use streamchat_core::i18n::{Lang, register};
    register(Lang::En, include_str!("../locale/en-US.ini"));
    register(Lang::Ru, include_str!("../locale/ru-RU.ini"));
    register(Lang::Uk, include_str!("../locale/uk-UA.ini"));
}
