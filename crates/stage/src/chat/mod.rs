//! Which messages stand in the chat right now.
//!
//! [`Chat`] takes the same events the pages get and decides what is to be seen: who is hidden,
//! which words are covered, how long a message stays, which repeats become a "×N" combo, which
//! message the streamer shows on screen. It knows nothing about pictures or places.

pub(crate) mod color;
mod filters;
pub mod line;
mod make;
mod options;
pub mod picture;
mod repeats;
mod state;
#[cfg(test)]
mod tests;
mod text;
#[rustfmt::skip]
mod unicode;
mod who;

use std::sync::Arc;

pub use line::{Badge, Event, Line, Picture, Piece, Size, Via};
pub use options::{Options, Partners, Show};
pub use state::{Chat, times};

/// Milliseconds since 1970, with fractions.
pub type Now = f64;

/// A message in the chat.
#[derive(Clone, Debug)]
pub struct Standing {
    /// Its own number for as long as it stands, also when its contents change.
    pub key: u64,
    pub line: Arc<Line>,
    /// When it came.
    pub since: Now,
    /// It was there before the chat was opened: it does not arrive, it just stands.
    pub old: bool,
    /// It is only there to show what a chat looks like.
    pub sample: bool,
    /// How many times it was written, when repeats are collected in the message itself.
    pub count: u32,
    /// Changes whenever `line` or `count` does.
    pub version: u32,
}

/// The "×N" card of something many people write.
#[derive(Clone, Debug)]
pub struct Combo {
    pub key: u64,
    pub line: Arc<Line>,
    pub count: u32,
    /// 1 to 4: how big it has become.
    pub tier: u8,
    pub since: Now,
    /// When it last grew.
    pub hit: Now,
    /// When it ends unless it grows again.
    pub until: Now,
    pub version: u32,
}

/// The message the streamer shows on screen.
#[derive(Clone, Debug)]
pub struct Spot {
    pub key: u64,
    pub line: Arc<Line>,
    pub since: Now,
}

/// Why a message is no longer in the chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gone {
    /// Too many newer ones.
    Pushed,
    /// Its time was up.
    Expired,
    /// Taken away by a moderator or the streamer: it must not linger.
    Removed,
}
