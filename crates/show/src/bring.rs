//! Brings the pictures a stage asks for.

use std::collections::HashMap;
use std::sync::{Arc, Weak};
use std::time::Duration;

use streamchat_pics::film::{self, Film, Limits};
use streamchat_stage::pictures::{Fit, PictureId, Want};
use tokio::task::AbortHandle;

use crate::inbox::Inbox;
use crate::world::{Fetched, Wish, World};

/// Pauses before a picture that could not be had is asked for again, in seconds; the last one
/// repeats.
const AGAIN: [u64; 5] = [3, 10, 30, 60, 300];
/// The same while a poor one stands in its place: the right one may be there right away.
const BETTER: [u64; 5] = [0, 4, 10, 30, 60];
/// A pause where the gallery itself did not wait.
const BREATH: Duration = Duration::from_millis(250);

/// Emotes and badges: a few hundred frames at the size of a line.
const EMOTE: usize = 12 << 20;
/// Backgrounds and frames.
const LARGE: usize = 48 << 20;

pub struct Bringer {
    world: Arc<World>,
    inbox: Weak<Inbox>,
    /// Which stage the pictures are for.
    round: u32,
    tasks: HashMap<PictureId, AbortHandle>,
}

impl Bringer {
    pub fn new(world: &Arc<World>, inbox: &Arc<Inbox>, round: u32) -> Bringer {
        Bringer { world: world.clone(), inbox: Arc::downgrade(inbox), round, tasks: HashMap::new() }
    }

    pub fn round(&self) -> u32 {
        self.round
    }

    /// The picture comes at once if somebody else has needed it lately.
    pub fn bring(&mut self, want: Want) -> Option<Arc<Film>> {
        self.stop(want.id);
        let known = self.world.films.get(&want);
        if known.is_none() {
            if self.tasks.len() > 256 {
                self.tasks.retain(|_, task| !task.is_finished());
            }
            let id = want.id;
            let task = self.world.rt.spawn(bring(self.world.clone(), want, self.inbox.clone(), self.round));
            self.tasks.insert(id, task.abort_handle());
        }
        known
    }

    pub fn stop(&mut self, id: PictureId) {
        if let Some(task) = self.tasks.remove(&id) {
            task.abort();
        }
    }
}

impl Drop for Bringer {
    fn drop(&mut self) {
        self.tasks.values().for_each(AbortHandle::abort);
    }
}

fn pause(all: &[u64], tries: usize) -> Duration {
    Duration::from_secs(all[tries.min(all.len() - 1)])
}

/// Goes on until the picture is there, or it is clear that there is none. Whoever needs it no
/// longer ends the task.
async fn bring(world: Arc<World>, want: Want, inbox: Weak<Inbox>, round: u32) {
    let say = |film: Option<Arc<Film>>| inbox.upgrade().map(|inbox| inbox.picture((round, want.id, film))).is_some();
    let height = match want.fit {
        Fit::Height(h) | Fit::Cover(_, h) | Fit::Inside(_, h) => h,
    };
    // Whether its name stands there meanwhile.
    let mut named = false;
    let (mut failed, mut poor) = (0, 0);
    loop {
        let wish = Wish { address: want.url.clone(), height, again: poor > 0 };
        let wait = match world.gallery.fetch(wish).await {
            Fetched::Ready { poor: true, .. } if poor > 0 => {
                poor += 1;
                pause(&BETTER, poor - 1)
            }
            Fetched::Ready { bytes, poor: stand_in } => {
                let film = decoded(&world, &want, bytes).await;
                if let Some(film) = film.as_ref().filter(|_| !stand_in) {
                    world.films.put(&want, film);
                }
                let there = film.is_some();
                if !say(film) || !stand_in || !there {
                    return;
                }
                poor += 1;
                pause(&BETTER, 0)
            }
            Fetched::Later => {
                if poor == 0 && !std::mem::replace(&mut named, true) {
                    say(None);
                }
                BREATH
            }
            Fetched::Failed => {
                if poor == 0 && !std::mem::replace(&mut named, true) {
                    say(None);
                }
                failed += 1;
                pause(&AGAIN, failed - 1)
            }
            Fetched::Never => {
                if poor == 0 && !named {
                    say(None);
                }
                return;
            }
        };
        tokio::time::sleep(wait).await;
        if inbox.strong_count() == 0 {
            return;
        }
    }
}

async fn decoded(world: &World, want: &Want, bytes: Arc<[u8]>) -> Option<Arc<Film>> {
    let _one_of_few = world.decoders.acquire().await.ok()?;
    let (fit, still, url) = (want.fit, want.still, want.url.clone());
    let made = world.rt.spawn_blocking(move || film(&bytes, fit, still)).await;
    match made.ok()? {
        Ok(film) => Some(Arc::new(film)),
        Err(why) => {
            log::warn!(target: "show", "a picture cannot be shown ({why}): {url}");
            None
        }
    }
}

fn film(bytes: &[u8], fit: Fit, still: bool) -> Result<Film, film::FilmError> {
    let (fit, output) = match fit {
        Fit::Height(h) => (film::Fit::Height(h), EMOTE),
        Fit::Cover(w, h) => (film::Fit::Cover([w, h]), LARGE),
        Fit::Inside(w, h) => {
            // Never larger than it is.
            let own = film::size(bytes).unwrap_or([w, h]);
            (film::Fit::Inside([w.min(own[0]), h.min(own[1])]), LARGE)
        }
    };
    let all = Limits { output, ..Limits::default() };
    film::film(bytes, fit, if still { Limits { frames: 1, ..all } } else { all })
}
