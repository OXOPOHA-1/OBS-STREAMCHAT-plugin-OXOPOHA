//! What all shows have in common.

use std::borrow::Cow;
use std::pin::Pin;
use std::sync::{Arc, OnceLock, Weak};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use streamchat_core::hub::Hub;
use streamchat_stage::chat::Now;
use streamchat_text::Fonts;
use tokio::runtime::Handle;
use tokio::sync::Semaphore;

use crate::films::Films;
use crate::show::{Report, Stats};

/// Pictures decoded at the same time.
const DECODERS: usize = 2;
/// The clock of the computer may be this far away, in milliseconds, before it is followed.
const DRIFT: Now = 2000.0;

/// What became of a picture somebody asked for.
#[derive(Clone, Debug)]
pub enum Fetched {
    /// The file. `poor`: a smaller one, or one that does not move, in place of the right one: ask
    /// again.
    Ready { bytes: Arc<[u8]>, poor: bool },
    /// It is still on its way: ask again.
    Later,
    /// It could not be had. That may change.
    Failed,
    /// There is no such picture, or it is none that may be shown.
    Never,
}

/// A picture somebody needs.
#[derive(Clone, Debug, PartialEq)]
pub struct Wish {
    /// An `https://` address, or one of the plugin's own, as
    /// [`Want::url`](streamchat_stage::pictures::Want::url).
    pub address: Arc<str>,
    /// How many pixels high it will be, about.
    pub height: u32,
    /// A poor one has come already.
    pub again: bool,
}

/// Where the files of pictures come from.
pub trait Gallery: Send + Sync + 'static {
    /// May take some seconds.
    fn fetch(&self, wish: Wish) -> Pin<Box<dyn Future<Output = Fetched> + Send + '_>>;
}

/// One for the whole program.
pub struct World {
    pub(crate) hub: Arc<Hub>,
    pub(crate) rt: Handle,
    pub(crate) gallery: Arc<dyn Gallery>,
    pub(crate) films: Films,
    pub(crate) decoders: Semaphore,
    pub(crate) zone: fn() -> i32,
    own_fonts: fn() -> Vec<Cow<'static, [u8]>>,
    fonts: OnceLock<Arc<std::sync::Mutex<Fonts>>>,
    clock: Clock,
    shows: Mutex<Vec<Weak<Stats>>>,
}

impl World {
    /// `zone`: how many minutes the local time is ahead of UTC right now. `own_fonts`: the font files
    /// the plugin brings along.
    pub fn new(
        hub: Arc<Hub>,
        rt: Handle,
        gallery: Arc<dyn Gallery>,
        zone: fn() -> i32,
        own_fonts: fn() -> Vec<Cow<'static, [u8]>>,
    ) -> Arc<World> {
        Arc::new(World {
            hub,
            rt,
            gallery,
            films: Films::default(),
            decoders: Semaphore::new(DECODERS),
            zone,
            own_fonts,
            fonts: OnceLock::new(),
            clock: Clock::new(),
            shows: Mutex::new(Vec::new()),
        })
    }

    /// Milliseconds since 1970, as everything about a chat is counted. Runs evenly, also while
    /// the clock of the computer is being corrected.
    pub fn now(&self) -> Now {
        self.clock.now()
    }

    /// The fonts of the computer and the plugin's own. The first call takes a tenth of a second.
    pub fn fonts(&self) -> &Arc<std::sync::Mutex<Fonts>> {
        self.fonts.get_or_init(|| {
            let mut fonts = Fonts::new();
            for file in (self.own_fonts)() {
                fonts.add(file);
            }
            Arc::new(std::sync::Mutex::new(fonts))
        })
    }

    pub(crate) fn enter(&self, stats: &Arc<Stats>) {
        let mut shows = self.shows.lock();
        shows.retain(|s| s.strong_count() > 0);
        shows.push(Arc::downgrade(stats));
    }

    /// As if somebody had set the computer's clock back.
    #[cfg(test)]
    pub fn set_back(&self, ms: Now) {
        *self.clock.back.lock() = ms;
    }

    /// How all shows are doing, for the diagnostic report.
    pub fn reports(&self) -> Vec<Report> {
        self.shows.lock().iter().filter_map(Weak::upgrade).map(|s| s.report()).collect()
    }
}

struct Clock {
    began: Instant,
    /// What the computer's clock said then.
    epoch: Mutex<Now>,
    /// How far a test has set the computer's clock back.
    #[cfg(test)]
    back: Mutex<Now>,
}

impl Clock {
    fn new() -> Clock {
        Clock {
            began: Instant::now(),
            epoch: Mutex::new(wall()),
            #[cfg(test)]
            back: Mutex::new(0.0),
        }
    }

    fn now(&self) -> Now {
        let since = self.began.elapsed().as_secs_f64() * 1000.0;
        let wall = wall();
        #[cfg(test)]
        let wall = wall - *self.back.lock();
        followed(&mut self.epoch.lock(), since, wall)
    }
}

/// The time by the even clock. It follows the computer's only when that was set anew, or when the
/// computer has slept.
fn followed(epoch: &mut Now, since: Now, wall: Now) -> Now {
    if (*epoch + since - wall).abs() > DRIFT {
        *epoch = wall - since;
    }
    *epoch + since
}

fn wall() -> Now {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64() * 1000.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_corrections_of_the_clock_do_not_disturb_and_large_ones_are_followed() {
        let mut epoch = 1_000_000.0;
        assert_eq!(followed(&mut epoch, 5000.0, 1_005_000.0), 1_005_000.0);
        assert_eq!(followed(&mut epoch, 6000.0, 1_006_900.0), 1_006_000.0);
        assert_eq!(followed(&mut epoch, 7000.0, 9_000_000.0), 9_000_000.0);
        assert_eq!(followed(&mut epoch, 7016.0, 9_000_016.0), 9_000_016.0);
    }
}
