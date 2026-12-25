//! Stream Chat image cache: downloads emote, badge and emoji images once and serves them locally.
//!
//! Overlay pages show images from YouTube, Twitch, Kick, 7TV, BTTV and FFZ servers. Loaded
//! directly, a slow or throttled server leaves empty messages, first frames instead of animations
//! and names instead of emotes on stream. Instead, pages ask the local server, which hands the
//! work to [`Pics`]:
//!
//! - only `https:` URLs on the known image hosts are fetched ([`allowed`]), redirects included;
//! - each image is downloaded once, through the same network route as everything else, resumed
//!   in parallel pieces when a host stalls, checked by its bytes ([`sniff`], [`intact`]) and kept
//!   in memory and on disk (`<dir>/<sha1 of url>.<ext>`), so later streams load it at once;
//! - an answer waits at most a few seconds; a [`PicEvent`] tells pages when a pending image is
//!   ready, failed, or (for 7TV stand-ins) was replaced by the real one;
//! - emote sets are fetched in the background ([`streamchat_core::services::Prefetch`]).

mod cache;
mod disk;
mod fetch;
pub mod film;
mod hosts;
mod kind;
mod recent;
mod variants;

#[cfg(test)]
mod tests;

pub use cache::{HOLD, HOLD_PANEL, Pic, PicCounters, PicEvent, PicReply, PicStats, Pics};
pub use hosts::{allowed, host_allowed, normalize};
pub use kind::{Kind, intact, sniff};

/// Registers this crate's translations. The cache shows no text of its own; the catalogs exist so
/// that every crate is set up the same way.
pub fn register_locales() {
    use streamchat_core::i18n::{Lang, register};
    register(Lang::En, include_str!("../locale/en-US.ini"));
    register(Lang::Ru, include_str!("../locale/ru-RU.ini"));
    register(Lang::Uk, include_str!("../locale/uk-UA.ini"));
}
