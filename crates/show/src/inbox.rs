//! What a show is told, by everyone who has something to say to it.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};
use streamchat_core::hub;
use streamchat_pics::film::Film;
use streamchat_stage::Stage;
use streamchat_stage::chat::Now;
use streamchat_stage::design::Design;
use streamchat_stage::pictures::PictureId;

use crate::show::Screen;

/// Without anybody wanting pictures for this long, nobody is looking.
pub const NAP: Duration = Duration::from_millis(1000);
/// More events than this wait only when the show is stuck. It starts again from the beginning.
const TOO_MANY: usize = 5000;

pub type Deed = Box<dyn FnOnce(&mut Stage, Now) + Send>;

pub enum Order {
    Size([u32; 2]),
    Scale(f32),
    Zoom(Option<f32>),
    Glass(bool),
    Draft(Option<Arc<Design>>),
    Screen(Box<dyn Screen>),
    Lost,
    Do(Deed),
}

/// Somebody is ready for the next picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wanted {
    /// It will be seen at this moment.
    At(Now),
    /// As soon as there is something new to see.
    Soon,
}

/// A picture that has come, or none. The number says which stage has asked.
pub type Brought = (u32, PictureId, Option<Arc<Film>>);

#[derive(Default)]
pub struct Mail {
    pub events: Vec<hub::Frame>,
    pub pictures: Vec<Brought>,
    pub orders: Vec<Order>,
    pub wanted: Option<Wanted>,
    /// Nobody has looked for a while, and now somebody does.
    pub slept: bool,
    pub stop: bool,
}

#[derive(Default)]
struct Pile {
    mail: Mail,
    /// There is a reason to get up.
    ring: bool,
    /// Since when nobody has wanted a picture.
    idle: Option<Instant>,
    closed: bool,
}

#[derive(Default)]
pub struct Inbox {
    pile: Mutex<Pile>,
    bell: Condvar,
    /// Before this moment there is nothing new to see (the bits of a [`Now`]).
    next: AtomicU64,
}

impl Inbox {
    fn add(&self, change: impl FnOnce(&mut Mail)) {
        let mut pile = self.pile.lock();
        if !pile.closed {
            change(&mut pile.mail);
            pile.ring = true;
            self.bell.notify_one();
        }
    }

    /// False when nobody reads any more.
    pub fn event(&self, event: hub::Frame) -> bool {
        self.add(|mail| mail.events.push(event));
        let mut pile = self.pile.lock();
        if pile.mail.events.len() > TOO_MANY {
            pile.mail.events.clear();
            return false;
        }
        !pile.closed
    }

    pub fn picture(&self, brought: Brought) {
        self.add(|mail| mail.pictures.push(brought));
    }

    pub fn order(&self, order: Order) {
        self.add(|mail| mail.orders.push(order));
    }

    pub fn stop(&self) {
        self.add(|mail| mail.stop = true);
    }

    pub fn want(&self, wanted: Wanted) {
        let mut pile = self.pile.lock();
        if pile.closed {
            return;
        }
        let now = Instant::now();
        let slept = pile.idle.is_some_and(|since| now - since > NAP);
        pile.mail.slept |= slept;
        // Whoever says when comes again for every picture; the others wait for as long as it takes.
        pile.idle = matches!(wanted, Wanted::At(_)).then_some(now);
        pile.mail.wanted = Some(wanted);
        let due = match wanted {
            Wanted::At(at) => at >= Now::from_bits(self.next.load(Ordering::Acquire)),
            Wanted::Soon => true,
        };
        if due || slept {
            pile.ring = true;
            self.bell.notify_one();
        }
    }

    /// Somebody has got a picture and does not want the next one yet.
    pub fn satisfied(&self) {
        self.pile.lock().idle.get_or_insert_with(Instant::now);
    }

    /// Since when nobody has wanted a picture.
    pub fn idle(&self) -> Option<Instant> {
        self.pile.lock().idle
    }

    /// There will be nothing new before this moment.
    pub fn set_next(&self, next: Option<Now>) {
        self.next.store(next.unwrap_or(Now::INFINITY).to_bits(), Ordering::Release);
    }

    /// Waits until there is something to do, but not longer than until this moment.
    pub fn wait(&self, until: Option<Instant>) -> Mail {
        let mut pile = self.pile.lock();
        while !pile.ring {
            match until {
                Some(at) if self.bell.wait_until(&mut pile, at).timed_out() => break,
                Some(_) => {}
                None => self.bell.wait(&mut pile),
            }
        }
        pile.ring = false;
        std::mem::take(&mut pile.mail)
    }

    /// Everything that has not been read is of no use any more, but for what the show was told to
    /// do.
    pub fn clear(&self) {
        let mut pile = self.pile.lock();
        pile.mail.events.clear();
        pile.mail.pictures.clear();
    }

    /// Nobody reads any more.
    pub fn close(&self) {
        let mut pile = self.pile.lock();
        (pile.closed, pile.mail) = (true, Mail::default());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wishes_wake_nobody_while_there_is_nothing_new() {
        let inbox = Inbox::default();
        inbox.set_next(Some(500.0));
        let soon = || Some(Instant::now() + Duration::from_millis(5));
        inbox.want(Wanted::At(499.0));
        let begin = Instant::now();
        assert_eq!(inbox.wait(Some(begin + Duration::from_millis(5))).wanted, Some(Wanted::At(499.0)));
        assert!(begin.elapsed() >= Duration::from_millis(5), "it slept on");
        inbox.want(Wanted::At(500.0));
        assert_eq!(inbox.wait(None).wanted, Some(Wanted::At(500.0)));
        inbox.set_next(None);
        inbox.want(Wanted::At(1e15));
        assert!(!inbox.pile.lock().ring);
        assert_eq!(inbox.wait(soon()).wanted, Some(Wanted::At(1e15)));
        inbox.want(Wanted::Soon);
        assert!(!inbox.wait(None).slept);
    }

    #[test]
    fn after_a_while_without_wishes_nobody_is_looking() {
        let inbox = Inbox::default();
        let long_ago = Instant::now().checked_sub(NAP * 2);
        inbox.want(Wanted::Soon);
        assert_eq!(inbox.idle(), None, "somebody waits, however long it takes");
        inbox.satisfied();
        assert!(inbox.idle().is_some());
        inbox.pile.lock().idle = long_ago;
        inbox.want(Wanted::Soon);
        assert!(inbox.wait(None).slept);

        inbox.want(Wanted::At(5.0));
        inbox.want(Wanted::At(6.0));
        assert!(!inbox.wait(None).slept);
        inbox.pile.lock().idle = long_ago;
        inbox.set_next(None);
        inbox.want(Wanted::At(7.0));
        assert!(inbox.wait(None).slept, "it is woken up also when nothing is new");
    }

    #[test]
    fn a_closed_one_takes_nothing() {
        let inbox = Inbox::default();
        inbox.close();
        inbox.order(Order::Lost);
        inbox.want(Wanted::Soon);
        assert!(inbox.pile.lock().mail.orders.is_empty() && !inbox.pile.lock().ring);
    }
}
