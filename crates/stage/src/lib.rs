//! The chat as viewers see it, drawn by the plugin itself.
//!
//! [`Stage`] is everything one source in a scene needs: it takes a [`design::Design`] and what
//! happens in the chat, and gives pictures as plain data (`streamchat-draw`) that any renderer can
//! paint. It has no thread, no clock and no network: whoever runs it says what time it is and
//! brings the [`pictures`] it asks for.
//!
//! What happens on the way from an event to a picture:
//!
//! 1. [`chat`] knows which messages stand in the chat right now, how often something was repeated
//!    and who is on the big card.
//! 2. `looks` finds out which of them are special and what they look like then.
//! 3. `card` lays one message out, once: letters, boxes, badges and emotes with their places in it.
//! 4. `flow` says where on the source each card belongs and how it gets there.
//! 5. `motion` and `effects` move cards, words and letters about; `lens` bends the whole picture.
//! 6. `pen` writes the picture down. Letters and emotes are taken from the `atlas`.

mod air;
mod atlas;
mod card;
pub mod chat;
pub mod check;
mod colors;
pub mod design;
mod effects;
mod flow;
mod glyphs;
mod lens;
mod looks;
mod motion;
mod pen;
mod people;
pub mod pictures;
pub mod presets;
mod stage;

pub use card::Part;
pub use pen::Owner;
pub use stage::{Hit, Parts, Stage, Watch};
