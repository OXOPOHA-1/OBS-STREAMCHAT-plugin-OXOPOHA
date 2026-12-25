//! Kick chat for Stream Chat.
//!
//! [`KickChat`] watches one Kick channel: it finds the channel's chat room through Kick's REST
//! API, listens to the public Pusher WebSocket Kick's own site uses, and turns chat messages,
//! subscriptions, gifts, raids, rewards and moderation into the common message model. While the
//! WebSocket cannot be used, it reads the public list of the latest messages every few seconds.
//! [`normalize_channel`] reads whatever the streamer typed as a channel.

mod api;
mod chat;
mod events;
mod js;
mod poll;
mod realtime;
mod rooms;
mod target;

#[cfg(test)]
mod tests;

pub use chat::KickChat;
pub use target::{KickTarget, normalize_channel};

use streamchat_core::i18n::{self, Lang};

/// Registers this crate's translations. Call once at start-up.
pub fn register_locales() {
    i18n::register(Lang::En, include_str!("../locale/en-US.ini"));
    i18n::register(Lang::Ru, include_str!("../locale/ru-RU.ini"));
    i18n::register(Lang::Uk, include_str!("../locale/uk-UA.ini"));
}
