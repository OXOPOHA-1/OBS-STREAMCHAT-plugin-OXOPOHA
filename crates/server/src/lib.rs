//! The Stream Chat application: settings, the local web server and the assembly of all parts.

pub mod app;
mod assets;
pub mod avatars;
mod backup;
mod chat_sources;
pub mod config;
pub mod connectors;
mod desk;
pub mod diag;
pub mod engine;
mod http;
mod http_engine;
pub mod styles;
mod uploads;
mod when;

pub use app::{App, AppOptions, Paths};

use streamchat_core::i18n::{self, Lang};

/// Registers this crate's translations. Call once at start-up (and in tests that compare text).
pub fn register_locales() {
    i18n::register(Lang::En, include_str!("../locale/en-US.ini"));
    i18n::register(Lang::Ru, include_str!("../locale/ru-RU.ini"));
    i18n::register(Lang::En, include_str!("../locale/extras.en-US.ini"));
    i18n::register(Lang::Ru, include_str!("../locale/extras.ru-RU.ini"));
}
