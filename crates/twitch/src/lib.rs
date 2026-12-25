//! Twitch chat, read anonymously.
//!
//! [`TwitchChat`] is a [`streamchat_core::Connector`] that joins one channel's chat over
//! Twitch's IRC-over-WebSocket endpoint as a `justinfan` guest, turns what it hears into the
//! shared message model and hands it to the hub. No account or token is involved.
//!
//! The crate is layered so that a later signed-in mode can reuse the parts:
//!
//! - [`irc`]: parsing lines and cutting frames into lines;
//! - [`interpret`]: what a line means (messages, events, moderation), as pure functions;
//! - [`connection`]: the socket, keep-alive, reconnects and statuses;
//! - [`rooms`]: names and pictures of the channels in a shared chat session;
//! - [`normalize_channel`]: turning what people type into a channel login.

mod badges;
mod channel;
pub mod connection;
mod emotes;
mod gifts;
pub mod interpret;
pub mod irc;
pub mod rooms;
mod shared;

pub use channel::normalize_channel;
pub use connection::TwitchChat;

use streamchat_core::i18n::{self, Lang};

/// Registers this crate's translations. Call once at start-up, before the first connector runs.
pub fn register_locales() {
    i18n::register(Lang::En, include_str!("../locale/en-US.ini"));
    i18n::register(Lang::Ru, include_str!("../locale/ru-RU.ini"));
    i18n::register(Lang::Uk, include_str!("../locale/uk-UA.ini"));
}

#[cfg(test)]
mod tests;
