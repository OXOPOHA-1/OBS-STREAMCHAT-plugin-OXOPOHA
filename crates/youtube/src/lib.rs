//! YouTube live chat without API keys or daily quotas.
//!
//! YouTube's own web player reads chat through the internal "InnerTube" API that every page of
//! youtube.com uses. This crate does the same:
//!
//! * [`ChannelWatcher`] (`youtube:ch:…`) looks for the live and upcoming broadcasts of a channel
//!   every 20 seconds, reads the chat of each (up to five at once) and publishes one status with
//!   the list of streams;
//! * [`VideoWatcher`] (`youtube:v:…`) reads one broadcast entered as a link, and hands it over to a
//!   channel watcher that already watches its channel;
//! * the chat reader behind both polls `live_chat/get_live_chat` and turns YouTube's renderers into
//!   [`streamchat_core::Message`]s.
//!
//! All of them share one [`YouTube`] context: the scraped client version, the clock skew between
//! this computer and YouTube, which broadcasts are being read, and the persisted record of what has
//! already been shown (so a restart or a reconnect neither repeats nor loses messages).

mod channel;
mod chat;
mod context;
mod input;
mod message;
mod seen;
mod texts;
mod video;
mod web;

#[cfg(test)]
mod chat_tests;
#[cfg(test)]
mod flow_tests;
#[cfg(test)]
mod testkit;

pub use channel::ChannelWatcher;
pub use context::{RouteKind, YouTube};
pub use input::{ChannelEntry, Target, parse_input};
pub use video::VideoWatcher;

use streamchat_core::i18n::{self, Lang};

/// Registers the English and Russian texts of this crate.
pub fn register_locales() {
    i18n::register(Lang::En, include_str!("../locale/en-US.ini"));
    i18n::register(Lang::Ru, include_str!("../locale/ru-RU.ini"));
    i18n::register(Lang::Uk, include_str!("../locale/uk-UA.ini"));
}
