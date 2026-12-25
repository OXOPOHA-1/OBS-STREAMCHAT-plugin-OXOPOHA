//! Pictures that were decoded a moment ago: two sources in a scene show the same emotes.

use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::Mutex;
use streamchat_pics::film::Film;
use streamchat_stage::pictures::{Fit, Want};

/// So many bytes of pixels are kept.
const MOST: usize = 48 << 20;

type Key = (Arc<str>, Fit, bool);

#[derive(Default)]
pub struct Films(Mutex<Shelf>);

#[derive(Default)]
struct Shelf {
    all: HashMap<Key, (Arc<Film>, u64)>,
    bytes: usize,
    /// Goes up with every use: the smallest number is the one nobody has needed for longest.
    uses: u64,
}

fn key(want: &Want) -> Key {
    (want.url.clone(), want.fit, want.still)
}

pub fn bytes(film: &Film) -> usize {
    film.frames.iter().map(Vec::len).sum()
}

impl Films {
    pub fn get(&self, want: &Want) -> Option<Arc<Film>> {
        let mut shelf = self.0.lock();
        shelf.uses += 1;
        let uses = shelf.uses;
        let (film, used) = shelf.all.get_mut(&key(want))?;
        *used = uses;
        Some(film.clone())
    }

    pub fn put(&self, want: &Want, film: &Arc<Film>) {
        self.put_within(want, film, MOST);
    }

    fn put_within(&self, want: &Want, film: &Arc<Film>, most: usize) {
        let mut shelf = self.0.lock();
        let shelf = &mut *shelf;
        shelf.uses += 1;
        shelf.bytes += bytes(film);
        if let Some((old, _)) = shelf.all.insert(key(want), (film.clone(), shelf.uses)) {
            shelf.bytes -= bytes(&old);
        }
        while shelf.bytes > most {
            let Some(oldest) = shelf.all.iter().min_by_key(|(_, (_, used))| *used).map(|(k, _)| k.clone()) else {
                break;
            };
            if let Some((film, _)) = shelf.all.remove(&oldest) {
                shelf.bytes -= bytes(&film);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use streamchat_stage::pictures::PictureId;

    fn want(name: &str) -> Want {
        Want { id: PictureId(1), url: name.into(), fit: Fit::Height(10), still: false }
    }

    #[test]
    fn what_nobody_has_needed_for_longest_goes_first() {
        let films = Films::default();
        let film = Arc::new(Film { size: [10, 10], frames: vec![vec![0; 400]], ends: vec![100] });
        for name in ["a", "b", "c"] {
            films.put_within(&want(name), &film, 1200);
        }
        assert!(films.get(&want("a")).is_some());
        films.put_within(&want("d"), &film, 1200);
        assert!(films.get(&want("b")).is_none());
        assert!(["a", "c", "d"].iter().all(|n| films.get(&want(n)).is_some()));
        let other = Want { still: true, ..want("a") };
        assert!(films.get(&other).is_none(), "another picture");
        films.put_within(&want("a"), &film, 1200);
        assert_eq!(films.0.lock().bytes, 1200, "the same one twice is one");
    }
}
