//! The Stream Chat application: settings, the local web server and the assembly of all parts.

pub mod app;
mod assets;
pub mod avatars;
mod backup;
mod chat_sources;
pub mod config;
pub mod connectors;
mod css;
mod desk;
pub mod diag;
pub mod engine;
mod gallery;
mod http;
mod http_engine;
mod news;
mod pictures;
mod proxy;
mod samples;
mod stage_socket;
mod stills;
pub mod styles;
mod uploads;
mod when;
mod wire;

pub use app::{App, AppOptions, Paths};

use streamchat_core::i18n::{self, Lang};

/// Registers this crate's translations. Call once at start-up (and in tests that compare text).
pub fn register_locales() {
    i18n::register(Lang::En, include_str!("../locale/en-US.ini"));
    i18n::register(Lang::Ru, include_str!("../locale/ru-RU.ini"));
    i18n::register(Lang::Uk, include_str!("../locale/uk-UA.ini"));
    i18n::register(Lang::En, include_str!("../locale/extras.en-US.ini"));
    i18n::register(Lang::Ru, include_str!("../locale/extras.ru-RU.ini"));
    i18n::register(Lang::Uk, include_str!("../locale/extras.uk-UA.ini"));
}
