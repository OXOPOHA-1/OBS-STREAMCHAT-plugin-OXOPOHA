//! Stream Chat core.
//!
//! This crate holds what every other crate agrees on: the chat message model, the hub that fans
//! messages out to pages, settings, translations and the small interfaces (HTTP, WebSocket, clock,
//! storage) that keep the platform connectors free of any concrete network or OBS code.

pub mod clock;
pub mod host;
pub mod hub;
pub mod i18n;
pub mod look;
pub mod model;
pub mod net;
pub mod services;
pub mod store;
pub mod util;

pub use host::{
    Backend, ChatSize, ChatSourceInfo, ChatSourceUpdate, Host, HostEvent, HostInfo, PARTS, TEXT_ZOOM_DEFAULT,
    TEXT_ZOOM_MAX, TEXT_ZOOM_MIN, clamp_zoom, clean_parts,
};
pub use hub::Hub;
pub use model::{Badge, Emote, EventInfo, Message, Part, Platform, Reason, Selector, State, Status, User, Via};
pub use services::{Connector, Services};
