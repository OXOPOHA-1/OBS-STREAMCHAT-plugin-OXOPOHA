//! Keeps chats running: the part between the engine, which knows what happens in the chat, and
//! whoever puts pictures of it on a screen.
//!
//! There is one [`World`] for all of them: the engine's events, the fonts, the pictures. Every
//! place where a chat is seen has a [`Show`] of its own: a source in a scene of OBS, the preview
//! in the settings, the window on top of a game. A show has a thread, because laying out a message
//! or drawing a letter for the first time takes longer than a source may keep OBS waiting. On that
//! thread it
//!
//! 1. follows the events of its view, and the style that belongs to it,
//! 2. brings the emotes, badges and pictures the [`Stage`](streamchat_stage::Stage) asks for,
//! 3. has the stage write down a picture whenever somebody [wants](Show::want) one and there is
//!    something new to see,
//! 4. hands it to its [`Screen`].
//!
//! While the chat stands still, nothing runs. A [`Screen`] draws on the thread of the show, or
//! passes the pictures on to another thread ([`Mailbox`]).

mod bring;
mod films;
mod inbox;
mod mailbox;
mod pixels;
mod show;
mod still;
mod world;

pub use mailbox::{Mailbox, Taken};
pub use pixels::changed;
pub use show::{Report, Screen, Setup, Show};
pub use still::{Still, still};
pub use world::{Fetched, Gallery, Wish, World};
