//! The picture of a chat, as seen from the thread OBS draws on.
//!
//! A show writes its pictures down and puts them into a [`Mailbox`]. Once per frame of OBS the
//! [`Painter`] draws what has come ([`Picture::catch_up`]), and the result is put into every place
//! OBS shows the source at ([`Picture::show`]). If the graphics card cannot do it, the show paints
//! them itself (see [`plain`](super::plain)).
//!
//! What is seen stays until there is something newer to see, also while the chat begins anew.

use streamchat_draw::{Frame, Load};
use streamchat_show::{Mailbox, Screen, Taken};

use super::plain::{Pixels, Sheet, Texture, Tray};
use crate::paint::Painter;

/// What the [`Painter`] does. The tests have one that needs no graphics card.
pub trait Paint: Send {
    fn new() -> Self;
    fn load(&mut self, loads: &[Load]);
    fn draw(&mut self, frame: &Frame) -> bool;
    fn show(&self, size: [u32; 2]) -> Option<bool>;
    fn works(&self) -> bool;
    fn lost(&mut self) -> bool;
}

impl Paint for Painter {
    fn new() -> Painter {
        Painter::new()
    }
    fn load(&mut self, loads: &[Load]) {
        self.load(loads);
    }
    fn draw(&mut self, frame: &Frame) -> bool {
        self.draw(frame)
    }
    fn show(&self, size: [u32; 2]) -> Option<bool> {
        self.show(size)
    }
    fn works(&self) -> bool {
        self.works()
    }
    fn lost(&mut self) -> bool {
        self.lost()
    }
}

/// What the show has to be told.
pub enum Change {
    /// All its textures are gone.
    Lost,
    /// Its pictures go somewhere else from now on.
    Screen(Box<dyn Screen>),
}

/// One way for pictures to get into the scene.
pub enum Way<P = Painter, S = Texture> {
    /// The graphics card draws them.
    Card(Mailbox, P),
    /// The show has painted them.
    Plain(Tray, S),
}

impl<P: Paint, S: Sheet> Way<P, S> {
    fn card() -> Way<P, S> {
        Way::Card(Mailbox::default(), P::new())
    }

    fn screen(&self) -> Box<dyn Screen> {
        match self {
            Way::Card(mailbox, _) => mailbox.screen(),
            Way::Plain(tray, _) => tray.screen(),
        }
    }

    fn is_empty(&self) -> bool {
        match self {
            Way::Card(mailbox, _) => mailbox.is_empty(),
            Way::Plain(tray, _) => tray.is_empty(),
        }
    }

    fn lost(&mut self) -> bool {
        match self {
            Way::Card(_, painter) => painter.lost(),
            Way::Plain(..) => false,
        }
    }
}

/// `P` draws, `S` keeps what the show has painted itself.
pub struct Picture<P = Painter, S = Texture> {
    /// What is seen, and how large it is.
    seen: Way<P, S>,
    size: [u32; 2],
    /// After a new beginning: takes over as soon as it has a picture.
    next: Option<Way<P, S>>,
    /// What came last. The next one is written into the same memory.
    frame: Frame,
    pixels: Pixels,
    /// Everything that takes a while the first time has been done.
    ready: bool,
    /// Nothing is seen until the next picture.
    hidden: bool,
    /// One that does not work. With a new graphics device it might.
    broken: Option<P>,
}

fn current<'a, P, S>(seen: &'a mut Way<P, S>, next: &'a mut Option<Way<P, S>>) -> &'a mut Way<P, S> {
    next.as_mut().unwrap_or(seen)
}

impl<P: Paint, S: Sheet> Picture<P, S> {
    pub fn new() -> Picture<P, S> {
        Picture {
            seen: Way::card(),
            size: [0; 2],
            next: None,
            frame: Frame::default(),
            pixels: Pixels::default(),
            ready: false,
            hidden: true,
            broken: None,
        }
    }

    /// Where the show has to put its pictures.
    pub fn screen(&self) -> Box<dyn Screen> {
        self.next.as_ref().unwrap_or(&self.seen).screen()
    }

    /// Gets ready for another show, which begins at the beginning: what is seen stays until its first
    /// picture. What this returns is of no use any more, but it may only be dropped without holding a
    /// lock that is also taken while OBS draws.
    #[must_use]
    pub fn begin_anew(&mut self) -> Option<Way<P, S>> {
        self.next.replace(Way::card())
    }

    /// Nothing is seen any more, and nothing is taken until the show begins anew.
    pub fn hide(&mut self) {
        self.hidden = true;
        match current(&mut self.seen, &mut self.next) {
            Way::Card(mailbox, _) => mailbox.lost(),
            Way::Plain(tray, _) => tray.close(),
        }
    }

    /// Whether [`Picture::catch_up`] will take a while: nothing has been drawn yet.
    pub fn is_new(&self) -> bool {
        !self.ready
    }

    /// Whether there is something to do for [`Picture::catch_up`].
    pub fn is_behind(&self) -> bool {
        !self.ready || !self.next.as_ref().unwrap_or(&self.seen).is_empty()
    }

    /// Draws what has come since the last frame. Needs the graphics context.
    pub fn catch_up(&mut self) -> Option<Change> {
        if let Some(change) = self.look_for_loss() {
            return Some(change);
        }
        if !std::mem::replace(&mut self.ready, true)
            && let Way::Card(_, painter) = &mut self.seen
        {
            // Nobody looks yet. The painter makes its things now, not when the scene is switched to.
            painter.draw(&Frame::default());
        }
        let mut taken = Taken::default();
        if let Way::Card(mailbox, _) = current(&mut self.seen, &mut self.next) {
            taken = mailbox.take(&mut self.frame);
            if taken.restart {
                self.next = Some(Way::Card(mailbox.clone(), P::new()));
            }
        }
        let drawn = match current(&mut self.seen, &mut self.next) {
            Way::Card(_, painter) => {
                painter.load(&self.frame.loads);
                (taken.fresh && painter.draw(&self.frame)).then_some(self.frame.size)
            }
            Way::Plain(tray, sheet) => {
                (tray.take(&mut self.pixels) && sheet.put(&self.pixels)).then_some(self.pixels.size)
            }
        };
        if let Some(size) = drawn {
            (self.size, self.hidden) = (size, false);
            if let Some(next) = self.next.take() {
                self.seen = next;
            }
            if matches!(self.seen, Way::Card(..)) {
                self.broken = None;
            }
        }
        let way = current(&mut self.seen, &mut self.next);
        if !matches!(way, Way::Card(_, painter) if !painter.works()) {
            return None;
        }
        let tray = Tray::default();
        let screen = tray.screen();
        if let Way::Card(_, painter) = std::mem::replace(way, Way::Plain(tray, S::default())) {
            self.broken = Some(painter);
        }
        Some(Change::Screen(screen))
    }

    /// Whether the graphics device was lost since the last time. Everything on it is gone then, and
    /// what did not work may work now. Needs the graphics context.
    pub fn look_for_loss(&mut self) -> Option<Change> {
        // All of them have to be asked.
        let mut lost = self.seen.lost();
        lost |= self.next.as_mut().is_some_and(Way::lost);
        lost |= self.broken.as_mut().is_some_and(P::lost);
        if !lost {
            return None;
        }
        (self.hidden, self.broken) = (true, None);
        let way = current(&mut self.seen, &mut self.next);
        if let Way::Card(mailbox, _) = way {
            mailbox.lost();
            return Some(Change::Lost);
        }
        *way = Way::card();
        Some(Change::Screen(way.screen()))
    }

    /// Puts the picture into the scene, if there is one. For pictures with frosted glass it says
    /// whether there can be any at this place. In `video_render`.
    pub fn show(&self) -> Option<bool> {
        if self.hidden {
            return None;
        }
        match &self.seen {
            Way::Card(_, painter) => painter.show(self.size),
            Way::Plain(_, sheet) => {
                sheet.show();
                Some(false)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeSet;

    use streamchat_draw::{Format, Quad, Tex};

    use super::*;

    /// What happened to the graphics card, in the thread of a test.
    #[derive(Default)]
    struct Card {
        made: u32,
        /// How often the device was lost.
        losses: u32,
        broken: bool,
        /// Which painter put a picture into the scene last, with which textures, and its size.
        shown: Option<(u32, BTreeSet<u32>, [u32; 2])>,
        plain: Option<[u32; 2]>,
    }

    thread_local!(static CARD: RefCell<Card> = RefCell::default());

    struct Fake {
        number: u32,
        textures: BTreeSet<u32>,
        drawn: bool,
        losses: u32,
        broken: bool,
    }

    impl Paint for Fake {
        fn new() -> Fake {
            CARD.with_borrow_mut(|card| {
                card.made += 1;
                Fake { number: card.made, textures: BTreeSet::new(), drawn: false, losses: card.losses, broken: false }
            })
        }
        fn load(&mut self, loads: &[Load]) {
            for load in loads {
                match load {
                    Load::New { tex, .. } => assert!(self.textures.insert(tex.0), "{} is there already", tex.0),
                    Load::Part { .. } => {}
                    Load::Drop(tex) => assert!(self.textures.remove(&tex.0), "{} is not there", tex.0),
                }
            }
        }
        fn draw(&mut self, frame: &Frame) -> bool {
            self.broken |= CARD.with_borrow(|card| card.broken);
            self.drawn = !self.broken && frame.size != [0; 2];
            !self.broken
        }
        fn show(&self, size: [u32; 2]) -> Option<bool> {
            if self.drawn {
                CARD.with_borrow_mut(|card| card.shown = Some((self.number, self.textures.clone(), size)));
            }
            None
        }
        fn works(&self) -> bool {
            !self.broken
        }
        fn lost(&mut self) -> bool {
            let losses = CARD.with_borrow(|card| card.losses);
            let lost = std::mem::replace(&mut self.losses, losses) != losses;
            if lost {
                (self.textures, self.drawn, self.broken) = (BTreeSet::new(), false, false);
            }
            lost
        }
    }

    #[derive(Default)]
    struct FakeSheet([u32; 2]);

    impl Sheet for FakeSheet {
        fn put(&mut self, pixels: &Pixels) -> bool {
            self.0 = pixels.size;
            true
        }
        fn show(&self) {
            CARD.with_borrow_mut(|card| card.plain = Some(self.0));
        }
    }

    type Tested = Picture<Fake, FakeSheet>;

    /// A picture with one box that brings these textures.
    fn frame(size: u32, new: &[u32]) -> Frame {
        let loads = new.iter().map(|t| Load::New { tex: Tex(*t), format: Format::Mask, size: [8, 8] }).collect();
        Frame { size: [size, size], loads, quads: vec![Quad::default()], ..Frame::default() }
    }

    /// What is in the scene after a frame of OBS: which painter, its textures, the size.
    fn seen(picture: &mut Tested) -> Option<(u32, Vec<u32>, u32)> {
        CARD.with_borrow_mut(|card| (card.shown, card.plain) = (None, None));
        picture.show();
        CARD.with_borrow(|card| card.shown.clone()).map(|(n, t, s)| (n, t.into_iter().collect(), s[0]))
    }

    fn plain() -> Option<u32> {
        CARD.with_borrow(|card| card.plain.map(|s| s[0]))
    }

    #[test]
    fn every_change_of_the_textures_arrives_and_the_last_picture_stays() {
        let mut picture = Tested::new();
        let mut screen = picture.screen();
        assert!(picture.is_behind(), "the shaders");
        assert!(picture.catch_up().is_none());
        assert!(!picture.is_behind());
        assert_eq!(seen(&mut picture), None);

        screen.show(&mut frame(50, &[1]));
        screen.show(&mut frame(60, &[2]));
        assert!(picture.is_behind());
        picture.catch_up();
        assert_eq!(seen(&mut picture), Some((1, vec![1, 2], 60)));
        screen.load(&mut vec![Load::Drop(Tex(1))]);
        assert!(picture.is_behind());
        picture.catch_up();
        assert_eq!(seen(&mut picture), Some((1, vec![2], 60)));
    }

    #[test]
    fn a_new_beginning_is_seen_when_it_has_a_picture() {
        let mut picture = Tested::new();
        let mut screen = picture.screen();
        screen.show(&mut frame(50, &[1]));
        picture.catch_up();
        screen.restart();
        screen.load(&mut frame(0, &[1, 2]).loads);
        picture.catch_up();
        assert_eq!(seen(&mut picture), Some((1, vec![1], 50)), "the old one, untouched");
        screen.show(&mut frame(70, &[3]));
        picture.catch_up();
        assert_eq!(seen(&mut picture), Some((2, vec![1, 2, 3], 70)));

        // Another show.
        drop(picture.begin_anew());
        assert!(!picture.is_behind());
        screen.show(&mut frame(10, &[4]));
        assert!(!picture.is_behind(), "the old one has nothing to say any more");
        let mut screen = picture.screen();
        assert_eq!(seen(&mut picture).unwrap().0, 2);
        screen.show(&mut frame(80, &[1]));
        picture.catch_up();
        assert_eq!(seen(&mut picture), Some((3, vec![1], 80)));
        // Twice before anything was drawn.
        drop(picture.begin_anew());
        drop(picture.begin_anew());
        picture.screen().show(&mut frame(90, &[1]));
        picture.catch_up();
        assert_eq!(seen(&mut picture).unwrap().2, 90);
    }

    #[test]
    fn a_hidden_one_stays_away_until_the_show_begins_anew() {
        let mut picture = Tested::new();
        let mut screen = picture.screen();
        screen.show(&mut frame(50, &[1]));
        picture.catch_up();
        picture.hide();
        assert_eq!(seen(&mut picture), None);
        screen.show(&mut frame(50, &[2]));
        assert!(!picture.is_behind());
        screen.restart();
        picture.catch_up();
        assert_eq!(seen(&mut picture), None);
        screen.show(&mut frame(55, &[1]));
        picture.catch_up();
        assert_eq!(seen(&mut picture).unwrap().2, 55);
    }

    #[test]
    fn after_a_loss_everything_is_asked_for_again() {
        let mut picture = Tested::new();
        let mut screen = picture.screen();
        screen.show(&mut frame(50, &[1]));
        picture.catch_up();
        CARD.with_borrow_mut(|card| card.losses += 1);
        assert!(matches!(picture.look_for_loss(), Some(Change::Lost)));
        assert!(picture.look_for_loss().is_none(), "it is said once");
        assert_eq!(seen(&mut picture), None);
        // What was on its way is of no use.
        screen.show(&mut frame(50, &[2]));
        assert!(!picture.is_behind());
        screen.restart();
        screen.show(&mut frame(50, &[1]));
        assert!(picture.catch_up().is_none());
        assert_eq!(seen(&mut picture).unwrap().1, [1]);
    }

    #[test]
    fn without_a_graphics_card_the_show_paints() {
        let mut picture = Tested::new();
        CARD.with_borrow_mut(|card| card.broken = true);
        let Some(Change::Screen(mut screen)) = picture.catch_up() else { panic!("the first draw tells") };
        assert_eq!((seen(&mut picture), plain()), (None, None));
        screen.show(&mut frame(50, &[1]));
        assert!(picture.is_behind());
        assert!(picture.catch_up().is_none());
        assert_eq!((seen(&mut picture), plain()), (None, Some(50)));
        assert_eq!(picture.show(), Some(false), "there is no glass");

        // The same screen for a show that begins now, and for one that begins anew.
        picture.screen().show(&mut frame(52, &[1]));
        picture.catch_up();
        seen(&mut picture);
        assert_eq!(plain(), Some(52));

        // With a new device the graphics card gets another chance.
        CARD.with_borrow_mut(|card| (card.losses, card.broken) = (card.losses + 1, false));
        let Some(Change::Screen(mut screen)) = picture.catch_up() else { panic!("back to the graphics card") };
        assert_eq!((seen(&mut picture), plain()), (None, None), "nobody knows what is in that texture now");
        screen.show(&mut frame(60, &[1]));
        assert!(picture.catch_up().is_none());
        assert_eq!((seen(&mut picture).unwrap().2, plain()), (60, None));
    }

    #[test]
    fn what_works_is_seen_until_the_show_has_painted_something() {
        let mut picture = Tested::new();
        let mut screen = picture.screen();
        screen.show(&mut frame(50, &[1]));
        picture.catch_up();
        // The new painter does not get its memory.
        CARD.with_borrow_mut(|card| card.broken = true);
        screen.restart();
        screen.show(&mut frame(60, &[1]));
        let Some(Change::Screen(mut screen)) = picture.catch_up() else { panic!("another way") };
        assert_eq!(seen(&mut picture), Some((1, vec![1], 50)));
        screen.show(&mut frame(61, &[1]));
        picture.catch_up();
        assert_eq!((seen(&mut picture), plain()), (None, Some(61)));
        // A new show tries the graphics card again.
        CARD.with_borrow_mut(|card| card.broken = false);
        drop(picture.begin_anew());
        picture.screen().show(&mut frame(62, &[1]));
        picture.catch_up();
        assert_eq!(seen(&mut picture).unwrap().2, 62);
    }
}
