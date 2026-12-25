//! The pictures of the chat: emotes, badges, the people who write, backgrounds.
//!
//! The stage never fetches anything. It says what it needs ([`Want`]), whoever runs it brings the
//! picture in the size asked for, and until then something else stands in its place.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use streamchat_draw::{Format, Tex};

use crate::atlas::{Atlas, Cell, Rim};
use crate::chat::Now;

/// The size a picture is needed in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Fit {
    /// This high and as wide as its proportions say.
    Height(u32),
    /// Exactly this large; what sticks out is cut off.
    Cover(u32, u32),
    /// Not larger than this, and not larger than it is.
    Inside(u32, u32),
}

/// A picture in one size.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PictureId(pub u32);

/// A picture somebody has to bring.
#[derive(Clone, Debug, PartialEq)]
pub struct Want {
    pub id: PictureId,
    /// An `https://` address, or one of the plugin's own.
    pub url: Arc<str>,
    pub fit: Fit,
    /// Only the first frame is needed.
    pub still: bool,
}

#[derive(Default)]
struct Film {
    size: [u32; 2],
    cells: Vec<Cell>,
    /// When each frame ends, in milliseconds from the start.
    ends: Vec<u32>,
}

enum State {
    Coming,
    Here(Film),
    Failed,
}

struct Entry {
    want: Want,
    state: State,
    /// How many times wider than high it was when it was last here.
    ratio: Option<f32>,
    /// When somebody last needed it.
    used: Now,
    asked: Now,
}

/// What is known about a picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Known {
    /// Nothing, for so many milliseconds.
    Coming(Now),
    Size([u32; 2]),
    /// It does not exist, or it is broken.
    Failed,
}

/// Unused pictures are kept this long, in milliseconds: the same emotes come again and again.
const KEPT: Now = 30_000.0;
/// Above this many bytes they go at once.
const PLENTY: usize = 96 << 20;

#[derive(Default)]
pub struct Pictures {
    ids: HashMap<(Arc<str>, Fit, bool), PictureId>,
    all: HashMap<PictureId, Entry>,
    names: u32,
    wants: Vec<Want>,
    unwanted: Vec<PictureId>,
}

impl Pictures {
    pub fn need(&mut self, url: &Arc<str>, fit: Fit, still: bool, now: Now) -> PictureId {
        let key = (url.clone(), fit, still);
        if let Some(id) = self.ids.get(&key) {
            if let Some(e) = self.all.get_mut(id) {
                e.used = now;
            }
            return *id;
        }
        self.names += 1;
        let id = PictureId(self.names);
        let want = Want { id, url: url.clone(), fit, still };
        self.wants.push(want.clone());
        self.ids.insert(key, id);
        self.all.insert(id, Entry { want, state: State::Coming, ratio: None, used: now, asked: now });
        id
    }

    /// What somebody has to bring; each picture is asked for once, and once more when the textures
    /// were lost.
    pub fn take_wants(&mut self) -> Vec<Want> {
        std::mem::take(&mut self.wants)
    }

    /// What was asked for and is not needed any more, whether it has come or not.
    pub fn take_unwanted(&mut self) -> Vec<PictureId> {
        std::mem::take(&mut self.unwanted)
    }

    pub fn known(&self, id: PictureId, now: Now) -> Known {
        match self.all.get(&id).map(|e| (&e.state, e.asked)) {
            Some((State::Coming, asked)) => Known::Coming(now - asked),
            Some((State::Here(f), _)) => Known::Size(f.size),
            Some((State::Failed, _)) | None => Known::Failed,
        }
    }

    pub fn is_here(&self, id: PictureId) -> bool {
        matches!(self.all.get(&id), Some(Entry { state: State::Here(_), .. }))
    }

    /// Whether there is still hope.
    pub fn may_come(&self, id: PictureId) -> bool {
        matches!(self.all.get(&id), Some(Entry { state: State::Coming, .. }))
    }

    /// How many times wider than high it is.
    pub fn ratio(&self, id: PictureId) -> Option<f32> {
        self.film(id).map(Film::ratio).or_else(|| self.all.get(&id)?.ratio)
    }

    /// The picture has come, or a better one in its place: frames of premultiplied RGBA, and when
    /// each of them ends. Says whether it has other proportions than the one that was here.
    pub fn here(&mut self, id: PictureId, size: [u32; 2], frames: &[Vec<u8>], ends: &[u32], atlas: &mut Atlas) -> bool {
        let Some(e) = self.all.get_mut(&id) else { return false };
        let rim = if matches!(e.want.fit, Fit::Height(_)) { Rim::Clear } else { Rim::Same };
        let mut film = Film { size, cells: Vec::with_capacity(frames.len()), ends: ends.to_vec() };
        for frame in frames {
            match atlas.put(Format::Image, size, frame, rim) {
                Some(cell) => film.cells.push(cell),
                None => break,
            }
        }
        let whole = !film.cells.is_empty() && film.cells.len() == film.ends.len();
        let (unused, other) = match std::mem::replace(&mut e.state, State::Failed) {
            State::Here(before) if whole => (before, true),
            // Better the old one than none.
            State::Here(before) => (std::mem::replace(&mut film, before), false),
            _ if whole => (Film::default(), false),
            _ => (std::mem::take(&mut film), false),
        };
        unused.cells.into_iter().for_each(|c| atlas.free(c));
        if film.cells.is_empty() {
            return false;
        }
        let before = e.ratio.replace(film.ratio());
        e.state = State::Here(film);
        other && before != e.ratio
    }

    /// The textures are gone, and all pictures with them: they have to be brought again.
    pub fn lost(&mut self, now: Now) {
        self.wants.clear();
        for e in self.all.values_mut() {
            (e.state, e.asked) = (State::Coming, now);
            self.wants.push(e.want.clone());
        }
    }

    pub fn failed(&mut self, id: PictureId) {
        if let Some(e) = self.all.get_mut(&id).filter(|e| matches!(e.state, State::Coming)) {
            e.state = State::Failed;
        }
    }

    /// The texture with the frame to show now and its place in it. While the right size is still
    /// coming, any other size of the same picture will do.
    pub fn frame(&self, id: PictureId, now: Now, atlas: &Atlas) -> Option<(Tex, [f32; 4])> {
        let film = self.film(id)?;
        atlas.look_up(film.cells[film.at(now)])
    }

    /// The picture, or for as long as it is still coming another size of it.
    fn film(&self, id: PictureId) -> Option<&Film> {
        let e = self.all.get(&id)?;
        match &e.state {
            State::Here(film) => Some(film),
            State::Coming => self.all.values().find_map(|o| match &o.state {
                State::Here(f) if o.want.url == e.want.url && same_kind(o.want.fit, e.want.fit) => Some(f),
                _ => None,
            }),
            State::Failed => None,
        }
    }

    /// When the picture changes next; nothing when it stands still.
    pub fn changes(&self, id: PictureId, now: Now) -> Option<Now> {
        let Some(Entry { state: State::Here(film), .. }) = self.all.get(&id) else { return None };
        if film.cells.len() < 2 {
            return None;
        }
        let long = Now::from(*film.ends.last()?);
        Some(now - now.rem_euclid(long) + Now::from(film.ends[film.at(now)]))
    }

    /// Lets go of what nobody has needed for a while. `used`: what is on screen.
    pub fn sweep(&mut self, used: &HashSet<PictureId>, now: Now, atlas: &mut Atlas) {
        let kept = if atlas.bytes(Format::Image) > PLENTY { 0.0 } else { KEPT };
        let mut old = Vec::new();
        for (id, e) in &mut self.all {
            if used.contains(id) {
                e.used = now;
            } else if now - e.used > kept {
                old.push(*id);
            }
        }
        for id in old {
            let Some(e) = self.all.remove(&id) else { continue };
            self.ids.remove(&(e.want.url.clone(), e.want.fit, e.want.still));
            self.wants.retain(|w| w.id != id);
            self.unwanted.push(id);
            if let State::Here(film) = e.state {
                film.cells.into_iter().for_each(|c| atlas.free(c));
            }
        }
    }
}

fn same_kind(a: Fit, b: Fit) -> bool {
    matches!(
        (a, b),
        (Fit::Height(_), Fit::Height(_)) | (Fit::Cover(..), Fit::Cover(..)) | (Fit::Inside(..), Fit::Inside(..))
    )
}

impl Film {
    fn ratio(&self) -> f32 {
        self.size[0] as f32 / self.size[1].max(1) as f32
    }

    fn at(&self, now: Now) -> usize {
        let long = self.ends.last().copied().unwrap_or(0).max(1);
        let t = now.rem_euclid(Now::from(long)) as u32;
        self.ends.partition_point(|end| *end <= t).min(self.cells.len() - 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cat() -> Arc<str> {
        "https://cdn.7tv.app/emote/cat/4x.webp".into()
    }

    #[test]
    fn a_picture_is_asked_for_once_and_plays_in_time() {
        let (mut p, mut a) = (Pictures::default(), Atlas::default());
        let id = p.need(&cat(), Fit::Height(2), false, 0.0);
        assert_eq!(p.need(&cat(), Fit::Height(2), false, 5.0), id);
        assert_ne!(p.need(&cat(), Fit::Height(3), false, 5.0), id);
        assert_eq!(p.take_wants().len(), 2);
        assert!(p.take_wants().is_empty());
        assert_eq!(p.known(id, 120.0), Known::Coming(120.0));

        let frames = [vec![1; 16], vec![2; 16], vec![3; 16]];
        p.here(id, [2, 2], &frames, &[40, 80, 200], &mut a);
        assert_eq!(p.known(id, 0.0), Known::Size([2, 2]));
        let at = |t: Now| p.frame(id, t, &a).unwrap().1;
        assert_eq!(at(0.0), at(39.0));
        assert_ne!(at(0.0), at(40.0));
        assert_eq!(at(199.0), at(80.0));
        assert_eq!(at(200.0), at(0.0));
        assert_eq!(p.changes(id, 1010.0), Some(1040.0));
        assert_eq!(p.changes(id, 1100.0), Some(1200.0));
    }

    #[test]
    fn another_size_fills_in_and_unused_ones_go() {
        let (mut p, mut a) = (Pictures::default(), Atlas::default());
        let small = p.need(&cat(), Fit::Height(2), false, 0.0);
        p.here(small, [2, 2], &[vec![1; 16]], &[100], &mut a);
        let large = p.need(&cat(), Fit::Height(4), false, 0.0);
        assert_eq!(p.frame(large, 0.0, &a), p.frame(small, 0.0, &a));
        let on_screen = HashSet::from([large]);
        p.sweep(&on_screen, 20_000.0, &mut a);
        assert!(p.is_here(small));
        p.sweep(&on_screen, 31_000.0, &mut a);
        assert!(!p.is_here(small));
        assert_eq!(a.bytes(Format::Image), 0);
        p.sweep(&HashSet::new(), 90_000.0, &mut a);
        assert_eq!(p.take_unwanted(), [small, large]);
    }

    #[test]
    fn a_better_one_takes_the_place_of_a_poor_one() {
        let (mut p, mut a) = (Pictures::default(), Atlas::default());
        let id = p.need(&cat(), Fit::Height(2), false, 0.0);
        assert!(!p.here(id, [2, 2], &[vec![1; 16]], &[100], &mut a));
        assert!(!p.here(id, [2, 2], &[vec![2; 16], vec![3; 16]], &[50, 90], &mut a), "it is as wide");
        assert_eq!(p.changes(id, 0.0), Some(50.0));
        assert!(p.here(id, [3, 2], &[vec![1; 24]], &[100], &mut a), "now it is wider");
        assert!(!p.here(id, [3, 2], &[vec![1; 5]], &[100], &mut a));
        assert_eq!(p.known(id, 0.0), Known::Size([3, 2]), "a broken one does not take its place");
        p.sweep(&HashSet::new(), 90_000.0, &mut a);
        assert_eq!(a.bytes(Format::Image), 0, "nothing is left of the others");
    }

    #[test]
    fn one_that_failed_may_come_after_all() {
        let (mut p, mut a) = (Pictures::default(), Atlas::default());
        let id = p.need(&cat(), Fit::Height(2), false, 0.0);
        p.failed(id);
        assert_eq!(p.known(id, 0.0), Known::Failed);
        p.here(id, [2, 2], &[vec![1; 16]], &[100], &mut a);
        assert!(p.is_here(id));
    }

    #[test]
    fn lost_pictures_are_asked_for_again_and_keep_their_place() {
        let (mut p, mut a) = (Pictures::default(), Atlas::default());
        let id = p.need(&cat(), Fit::Height(2), false, 0.0);
        p.here(id, [4, 2], &[vec![1; 32]], &[100], &mut a);
        p.take_wants();
        a.forget();
        p.lost(500.0);
        assert_eq!(p.known(id, 700.0), Known::Coming(200.0));
        assert_eq!(p.ratio(id), Some(2.0));
        assert_eq!(p.take_wants().iter().map(|w| w.id).collect::<Vec<_>>(), [id]);
    }

    #[test]
    fn a_broken_picture_is_said_to_be_missing() {
        let (mut p, mut a) = (Pictures::default(), Atlas::default());
        let id = p.need(&cat(), Fit::Height(2), false, 0.0);
        p.here(id, [2, 2], &[vec![1; 3]], &[100], &mut a);
        assert_eq!(p.known(id, 0.0), Known::Failed);
        assert_eq!(p.frame(id, 0.0, &a), None);
    }
}
