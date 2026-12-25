//! The chat on top of a game, for whoever has only one screen: a window one can see through, which
//! stays above the others and lets every click pass to what is below it.
//!
//! [`open`] starts a thread for the window. The chat in it comes from a
//! [`Show`](streamchat_show::Show), like the one of a source in a scene, and is painted by
//! [`Soft`](streamchat_draw::soft::Soft) on the thread of the show; the window's thread gives what
//! has changed to Windows. Both wait for each other only as long as it takes to copy a picture.
//! While the chat stands still neither of them runs, and while only an emote moves nothing but the
//! emote is painted: what this costs is taken from the game.
//!
//! The window is never active, and in no list of windows. Only while its owner
//! [arranges](Overlay::arrange) it does it take the mouse: then it has a frame and a bar and can be
//! dragged, resized, and the text made larger with the wheel. It remembers where it was put, and
//! comes back there when a screen that was gone returns.
//!
//! There is such a window on Windows only. Games that have the screen all to themselves ("exclusive
//! full screen") are above every window, this one too.
//!
//! * `place`: where it stands, on whatever screens there are
//! * `pace`: how soon one picture follows another
//! * `parts`: what is different on the next picture
//! * `canvas`: the picture on its way from one thread to the other
//! * `panel`, `letters`: what is seen while it is being arranged
//! * `window`: the thread of the window, which decides everything
//! * `sys`: what is said to Windows
#![cfg_attr(not(windows), allow(dead_code))]

mod canvas;
mod letters;
mod pace;
mod panel;
mod parts;
mod place;
#[cfg(windows)]
mod sys;
#[cfg(test)]
mod testing;
#[cfg(windows)]
mod window;

use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Once};

use streamchat_core::i18n::{Lang, register};
use streamchat_core::model::Message;
use streamchat_show::World;

/// Whether there can be such a window here.
pub const AVAILABLE: bool = cfg!(windows);

/// How the window is to be.
pub struct Options {
    /// The file in which it remembers its place.
    pub place: PathBuf,
    /// Whose settings the chat follows, see [`Setup::view`](streamchat_show::Setup::view).
    pub view: Option<String>,
    /// The size of the text in percent; 100 is what the style says.
    pub zoom: u32,
    /// Not to be seen in recordings of the screen, if Windows [can do that](can_hide).
    pub hidden: bool,
    /// What is in the chat while the window is being arranged and nobody has written anything.
    pub samples: Box<dyn Fn() -> Vec<Message> + Send>,
    /// Hears what is done in the window itself. Called on its thread.
    pub told: Box<dyn Fn(Told) + Send>,
}

/// What somebody has done in the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Told {
    /// The text has another size, in percent.
    Zoom(u32),
    /// The window stands where it should.
    Arranged,
    /// The window has closed by itself.
    Closed,
}

/// An open window. Dropping it closes the window.
pub struct Overlay(imp::Handle);

/// Opens the window where it was last time.
pub fn open(world: &Arc<World>, options: Options) -> io::Result<Overlay> {
    register_locales();
    imp::Handle::open(world, options).map(Overlay)
}

/// Whether the window can be left out of recordings of the screen: from Windows 10 2004 on.
pub fn can_hide() -> bool {
    imp::can_hide()
}

impl Overlay {
    /// Whether it is still there.
    pub fn is_open(&self) -> bool {
        self.0.is_open()
    }

    /// Whether it can be dragged and resized now.
    pub fn is_arranged(&self) -> bool {
        self.0.is_arranged()
    }

    pub fn arrange(&self, on: bool) {
        self.0.order(Order::Arrange(on));
    }

    pub fn set_view(&self, view: Option<String>) {
        self.0.order(Order::View(view));
    }

    pub fn set_zoom(&self, percent: u32) {
        self.0.order(Order::Zoom(percent));
    }

    /// See [`Options::hidden`].
    pub fn set_hidden(&self, hidden: bool) {
        self.0.order(Order::Hidden(hidden));
    }
}

/// What the window is told from other threads.
#[derive(Clone, Debug, PartialEq)]
enum Order {
    Arrange(bool),
    View(Option<String>),
    Zoom(u32),
    Hidden(bool),
    Close,
}

fn register_locales() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        register(Lang::En, include_str!("../locale/en-US.ini"));
        register(Lang::Ru, include_str!("../locale/ru-RU.ini"));
        register(Lang::Uk, include_str!("../locale/uk-UA.ini"));
    });
}

#[cfg(windows)]
mod imp {
    pub use crate::sys::can_hide;
    pub use crate::window::Handle;
}

#[cfg(not(windows))]
mod imp {
    use super::*;

    pub struct Handle(std::convert::Infallible);

    impl Handle {
        pub fn open(_: &Arc<World>, _: Options) -> io::Result<Handle> {
            Err(io::Error::from(io::ErrorKind::Unsupported))
        }

        pub fn is_open(&self) -> bool {
            match self.0 {}
        }

        pub fn is_arranged(&self) -> bool {
            match self.0 {}
        }

        pub fn order(&self, _: Order) {
            match self.0 {}
        }
    }

    pub fn can_hide() -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use streamchat_core::i18n::parse_catalog;

    #[test]
    fn both_languages_say_the_same() {
        let keys = |text| parse_catalog(text).into_iter().map(|(k, v)| (k, v.contains("{n}"))).collect::<Vec<_>>();
        let en = keys(include_str!("../locale/en-US.ini"));
        assert_eq!(en, keys(include_str!("../locale/ru-RU.ini")));
        assert!(en.len() >= 5);
    }
}
