//! Pictures on their way to whoever draws them on another thread: in OBS only the graphics thread
//! may, and it must not wait for anybody.

use std::sync::Arc;

use parking_lot::Mutex;
use streamchat_draw::{Frame, Load};

use crate::show::Screen;

/// If nobody takes them, changes of the textures pile up to this many bytes.
const MOST: usize = 96 << 20;

/// Holds the newest picture, and everything that happened to the textures since the last one was
/// taken.
#[derive(Clone, Default)]
pub struct Mailbox(Arc<Mutex<Slot>>);

#[derive(Default)]
struct Slot {
    frame: Frame,
    fresh: bool,
    restart: bool,
    /// Whoever takes the pictures has lost the textures. What comes before a new beginning is of
    /// no use.
    deaf: bool,
    /// Of the loads that wait.
    bytes: usize,
}

/// What was in a [`Mailbox`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Taken {
    /// All textures there were are gone, and their names are used again.
    pub restart: bool,
    /// There is a new picture. If not, only [`Frame::loads`] counts.
    pub fresh: bool,
}

impl Mailbox {
    /// The end where the pictures go in.
    pub fn screen(&self) -> Box<dyn Screen> {
        Box::new(Entrance(self.clone()))
    }

    /// Takes what is there. The buffers of `into` are used for one of the next pictures. All
    /// [`Frame::loads`] have to be carried out, whether the picture is drawn or not.
    pub fn take(&self, into: &mut Frame) -> Taken {
        let mut slot = self.0.lock();
        let slot = &mut *slot;
        let taken = Taken { restart: std::mem::take(&mut slot.restart), fresh: std::mem::take(&mut slot.fresh) };
        into.loads.clear();
        if taken.fresh {
            std::mem::swap(into, &mut slot.frame);
        } else {
            std::mem::swap(&mut into.loads, &mut slot.frame.loads);
        }
        slot.bytes = 0;
        taken
    }

    /// Whether there is anything to take.
    pub fn is_empty(&self) -> bool {
        let slot = self.0.lock();
        !slot.fresh && !slot.restart && slot.frame.loads.is_empty()
    }

    /// The graphics device was lost, and all textures with it. Until the show, which has to be
    /// told as well ([`Show::lost`](crate::Show::lost)), begins anew there is nothing to take.
    pub fn lost(&self) {
        let mut slot = self.0.lock();
        *slot = Slot { deaf: true, ..Slot::default() };
    }
}

struct Entrance(Mailbox);

impl Slot {
    fn add(&mut self, loads: &mut Vec<Load>) -> bool {
        self.bytes += loads.iter().map(size).sum::<usize>();
        self.frame.loads.append(loads);
        self.bytes <= MOST
    }
}

fn size(load: &Load) -> usize {
    match load {
        Load::Part { bytes, .. } => bytes.len(),
        Load::New { .. } | Load::Drop(_) => 0,
    }
}

impl Screen for Entrance {
    fn show(&mut self, frame: &mut Frame) -> bool {
        let mut slot = self.0.0.lock();
        if !slot.deaf {
            slot.add(&mut frame.loads);
            let loads = std::mem::take(&mut slot.frame.loads);
            std::mem::swap(&mut slot.frame, frame);
            slot.frame.loads = loads;
            slot.fresh = true;
        }
        // Whoever takes it says when the next one is wanted.
        false
    }

    fn load(&mut self, loads: &mut Vec<Load>) -> bool {
        let mut slot = self.0.0.lock();
        slot.deaf || slot.add(loads)
    }

    fn restart(&mut self) {
        *self.0.0.lock() = Slot { restart: true, ..Slot::default() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use streamchat_draw::{Quad, Tex};

    fn frame(n: u32) -> Frame {
        Frame { loads: vec![Load::Drop(Tex(n))], quads: vec![Quad::default(); n as usize], ..Frame::default() }
    }

    #[test]
    fn pictures_may_be_skipped_but_their_loads_may_not() {
        let mailbox = Mailbox::default();
        let mut screen = mailbox.screen();
        assert!(mailbox.is_empty());
        for n in 1..4 {
            screen.show(&mut frame(n));
        }
        screen.load(&mut vec![Load::Drop(Tex(4))]);
        let mut got = Frame::default();
        assert_eq!(mailbox.take(&mut got), Taken { restart: false, fresh: true });
        assert_eq!(got.loads, [1, 2, 3, 4].map(|n| Load::Drop(Tex(n))));
        assert_eq!(got.quads.len(), 3);
        assert!(mailbox.is_empty());

        screen.load(&mut vec![Load::Drop(Tex(5))]);
        assert_eq!(mailbox.take(&mut got), Taken::default());
        assert_eq!(got.loads, [Load::Drop(Tex(5))]);
        assert_eq!(got.quads.len(), 3, "the picture stays the same");
        assert_eq!(mailbox.take(&mut got), Taken::default());
        assert!(got.loads.is_empty());
    }

    #[test]
    fn after_a_loss_there_is_nothing_until_a_new_beginning() {
        let mailbox = Mailbox::default();
        let mut screen = mailbox.screen();
        screen.show(&mut frame(1));
        mailbox.lost();
        assert!(mailbox.is_empty());
        screen.show(&mut frame(2));
        assert!(screen.load(&mut vec![Load::Drop(Tex(3))]));
        assert!(mailbox.is_empty());
        screen.restart();
        screen.show(&mut frame(4));
        let mut got = Frame::default();
        assert_eq!(mailbox.take(&mut got), Taken { restart: true, fresh: true });
        assert_eq!(got.loads, [Load::Drop(Tex(4))]);
    }

    #[test]
    fn it_does_not_grow_without_end() {
        let mailbox = Mailbox::default();
        let mut screen = mailbox.screen();
        let part = || Load::Part { tex: Tex(1), at: [0, 0], size: [1024, 4096], bytes: vec![0; 16 << 20] };
        let kept = (0..10).take_while(|_| screen.load(&mut vec![part()])).count();
        assert_eq!(kept, 6);
    }
}
