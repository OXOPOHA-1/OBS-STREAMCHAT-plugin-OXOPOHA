//! Paints the pictures of one page and finds out which parts of them the page does not have yet.
//!
//! All painting happens on the thread of the show. The connection only takes what is ready from here and
//! sends it. There is never more than one picture on its way: the next one is painted when the page has
//! said that it is ready for it. Until then the show may write down as many as it likes, only the newest
//! is kept.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::Mutex;
use serde_json::Value;
use streamchat_draw::soft::{Backdrop, Soft};
use streamchat_draw::{Frame, Load};
use streamchat_show::{Screen, changed};
use tokio::sync::Notify;

use super::behind::Behind;

/// Pictures are compared in squares with this side. Smaller ones mean less to send and more to look after.
const SIDE: u32 = 32;

/// What the first byte of a picture says, so that there can be other kinds of messages one day.
const PICTURE: u8 = 1;
const WHOLE: u8 = 1;
const TRANSPARENT: u8 = 2;

/// What the page has to be told.
#[derive(Debug, Default, PartialEq)]
pub struct News {
    /// The next picture, ready to be sent.
    pub picture: Option<Vec<u8>>,
    /// Where the part is in this picture that the page follows: null when it is nowhere.
    pub follow: Option<Value>,
    /// Whether only the page of the first versions can show this style, if that has changed.
    pub page: Option<bool>,
    /// The show has begun anew and has forgotten what it was told.
    pub anew: bool,
    /// The show has ended by itself.
    pub over: bool,
}

pub struct Easel {
    /// The page is ready for a picture.
    wanted: AtomicBool,
    work: Mutex<Work>,
    news: Mutex<News>,
    bell: Notify,
}

/// Belongs to the thread of the show: nobody else may wait for it.
struct Work {
    soft: Soft,
    /// The last picture, as the stage has written it down.
    frame: Frame,
    /// Nobody has painted it yet.
    fresh: bool,
    /// Where the part is in it that the page follows, if it follows one.
    place: Option<Value>,
    /// The show knows everything it has to show. Before that its pictures are not the right ones.
    complete: bool,

    behind: Behind,
    /// Pixels for every pixel of the design.
    scale: f32,
    backdrop: Option<Backdrop>,

    /// What the page shows when it has painted everything it was sent. Empty: nobody knows.
    shown: Vec<u8>,
    size: [u32; 2],
    /// Room for the next one.
    next: Vec<u8>,
}

impl Easel {
    pub fn new(behind: Behind, scale: f32) -> Arc<Easel> {
        let work = Work {
            soft: Soft::new(),
            frame: Frame::default(),
            fresh: false,
            place: None,
            complete: false,
            behind,
            scale,
            backdrop: None,
            shown: Vec::new(),
            size: [0; 2],
            next: Vec::new(),
        };
        Arc::new(Easel {
            wanted: AtomicBool::new(false),
            work: Mutex::new(work),
            news: Mutex::default(),
            bell: Notify::new(),
        })
    }

    /// The page is ready for the next picture. It is painted as soon as the show has anything to say.
    pub fn ready(&self) {
        self.wanted.store(true, Ordering::Release);
    }

    /// Waits until there is something to tell the page.
    pub async fn news(&self) -> News {
        loop {
            let news = std::mem::take(&mut *self.news.lock());
            if news != News::default() {
                return news;
            }
            self.bell.notified().await;
        }
    }

    pub fn tell(&self, change: impl FnOnce(&mut News)) {
        change(&mut self.news.lock());
        self.bell.notify_one();
    }

    // ---- on the thread of the show

    /// The show has been told everything, for the first time or once more after it had to begin anew.
    pub fn complete(&self) {
        self.work.lock().complete = true;
    }

    /// Where the part that the page follows is in the picture that comes next.
    pub fn set_place(&self, place: Option<Value>) {
        self.work.lock().place = place;
    }

    /// Something else is behind the chat, or the squares behind it have another size.
    pub fn set_behind(&self, behind: Behind, scale: f32) {
        let mut work = self.work.lock();
        if (&behind, scale) == (&work.behind, work.scale) {
            return;
        }
        if (behind == Behind::Clear) != (work.behind == Behind::Clear) {
            work.shown.clear();
        }
        (work.behind, work.scale, work.backdrop) = (behind, scale, None);
        work.fresh = work.frame.size != [0; 2];
    }

    /// Paints the last picture if the page is ready for one. Returns whether it is still waiting: it is when
    /// it would not see a difference.
    fn paint(&self, work: &mut Work) -> bool {
        if !self.wanted.load(Ordering::Acquire) {
            return false;
        }
        let Some(picture) = work.complete.then(|| work.paint()).flatten() else { return true };
        self.wanted.store(false, Ordering::Release);
        let place = work.place.clone();
        self.tell(|news| (news.picture, news.follow) = (Some(picture), place));
        false
    }
}

impl Work {
    /// The next picture for the page, or nothing if it looks the same as what is there.
    fn paint(&mut self) -> Option<Vec<u8>> {
        if !std::mem::take(&mut self.fresh) {
            return None;
        }
        let size = self.frame.size;
        let clear = self.behind == Behind::Clear;
        if clear {
            self.next.clone_from(&self.soft.draw(&self.frame).pixels);
        } else {
            let backdrop = self.backdrop.take().filter(|b| b.size() == size);
            let mut backdrop = backdrop.unwrap_or_else(|| self.behind.backdrop(size, self.scale));
            self.soft.draw_over(&self.frame, &mut backdrop, &mut self.next);
            self.backdrop = Some(backdrop);
        }
        if size != self.size {
            self.shown.clear();
        }
        let tiles = changed(&self.shown, &self.next, size, SIDE);
        if tiles.is_empty() {
            return None;
        }
        let flags = if self.shown.is_empty() { WHOLE } else { 0 } | if clear { TRANSPARENT } else { 0 };
        let packet = pack(&self.next, size, &tiles, flags);
        std::mem::swap(&mut self.shown, &mut self.next);
        self.size = size;
        Some(packet)
    }
}

/// Writes down these rectangles of a picture as the page reads them: see the docs of
/// [`stage_socket`](super).
fn pack(pixels: &[u8], [w, h]: [u32; 2], tiles: &[[u32; 4]], flags: u8) -> Vec<u8> {
    let bytes: usize = tiles.iter().map(|t| 8 + t[2] as usize * t[3] as usize * 4).sum();
    let mut out = Vec::with_capacity(8 + bytes);
    let numbers = |out: &mut Vec<u8>, all: &[u32]| all.iter().for_each(|v| out.extend((*v as u16).to_le_bytes()));
    out.extend([PICTURE, flags]);
    numbers(&mut out, &[tiles.len() as u32, w, h]);
    for tile in tiles {
        numbers(&mut out, tile);
        let [left, top, wide, high] = tile.map(|v| v as usize);
        for y in top..top + high {
            let at = (y * w as usize + left) * 4;
            let row = &pixels[at..at + wide * 4];
            if flags & TRANSPARENT != 0 {
                row.as_chunks::<4>().0.iter().for_each(|px| out.extend(straight(*px)));
            } else {
                out.extend_from_slice(row);
            }
        }
    }
    out
}

/// A pixel as a canvas wants it: the colour not yet multiplied by the alpha. A canvas has nothing for light
/// that is only added to what is behind it; that becomes a colour of its own, which looks the same on black.
fn straight([r, g, b, a]: [u8; 4]) -> [u8; 4] {
    let alpha = a.max(r).max(g).max(b);
    match alpha {
        0 => [0; 4],
        255 => [r, g, b, 255],
        _ => {
            let full = |v: u8| ((u32::from(v) * 255 + u32::from(alpha) / 2) / u32::from(alpha)) as u8;
            [full(r), full(g), full(b), alpha]
        }
    }
}

/// How long a picture is to be seen, at sixty of them in a second.
const FRAME: std::time::Duration = std::time::Duration::from_millis(16);

/// The side of an [`Easel`] that a show sees.
pub struct Brush(pub Arc<Easel>);

impl Screen for Brush {
    fn show(&mut self, frame: &mut Frame) -> bool {
        let work = &mut *self.0.work.lock();
        work.soft.load(&frame.loads);
        frame.loads.clear();
        std::mem::swap(&mut work.frame, frame);
        work.fresh = true;
        let waits = self.0.paint(work);
        if waits {
            // Something moves that cannot be seen: the next picture can wait as long as any other would take.
            std::thread::sleep(FRAME);
        }
        waits
    }

    fn load(&mut self, loads: &mut Vec<Load>) -> bool {
        let work = &mut *self.0.work.lock();
        work.soft.load(loads);
        loads.clear();
        // The chat is as it was, but something else may be behind it, or the page has just become ready.
        self.0.paint(work);
        true
    }

    fn restart(&mut self) {
        let work = &mut *self.0.work.lock();
        (work.soft, work.frame) = (Soft::new(), Frame::default());
        (work.fresh, work.place, work.complete) = (false, None, false);
        self.0.tell(|news| news.anew = true);
    }
}

impl Drop for Brush {
    fn drop(&mut self) {
        self.0.tell(|news| news.over = true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use streamchat_draw::{Batch, Quad};

    /// A white box, eight by eight, with its corner here.
    fn frame(size: [u32; 2], [x, y]: [f32; 2], alpha: u8) -> Frame {
        let quad = Quad { tint: [255, 255, 255, alpha], ..Quad::shape(x + 4.0, y + 4.0, [4.0; 2], 1.0) };
        let batches = vec![Batch { first: 0, end: 1, ..Batch::default() }];
        Frame { size, quads: vec![quad], batches, ..Frame::default() }
    }

    /// What a page makes of what it is sent.
    #[derive(Default)]
    struct Page {
        size: [usize; 2],
        pixels: Vec<u8>,
        /// Tiles and flags of the last picture.
        tiles: usize,
        flags: u8,
    }

    impl Page {
        fn put(&mut self, bytes: &[u8]) {
            let number = |at: usize| usize::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]));
            assert_eq!(bytes[0], PICTURE);
            (self.flags, self.tiles) = (bytes[1], number(2));
            let size = [number(4), number(6)];
            if size != self.size {
                assert!(self.flags & WHOLE != 0, "a new size needs a whole picture");
                (self.size, self.pixels) = (size, vec![0; size[0] * size[1] * 4]);
            }
            let mut at = 8;
            for _ in 0..self.tiles {
                let [x, y, w, h] = [at, at + 2, at + 4, at + 6].map(number);
                at += 8;
                for row in y..y + h {
                    let to = (row * size[0] + x) * 4;
                    self.pixels[to..to + w * 4].copy_from_slice(&bytes[at..at + w * 4]);
                    at += w * 4;
                }
            }
            assert_eq!(at, bytes.len());
        }

        fn at(&self, x: usize, y: usize) -> [u8; 4] {
            let at = (y * self.size[0] + x) * 4;
            self.pixels[at..at + 4].try_into().unwrap()
        }
    }

    /// The picture that is waiting to be sent.
    fn ready(easel: &Easel) -> Option<Vec<u8>> {
        easel.news.lock().picture.take()
    }

    fn easel(behind: Behind) -> (Arc<Easel>, Brush) {
        let easel = Easel::new(behind, 1.0);
        easel.complete();
        (easel.clone(), Brush(easel))
    }

    #[test]
    fn a_page_gets_a_picture_when_it_is_ready_and_only_what_is_new() {
        let (easel, mut brush) = easel(Behind::Colour([10, 20, 30]));
        let mut page = Page::default();

        // Nobody is ready: nothing is painted, however many there are.
        for x in 0..5 {
            assert!(!brush.show(&mut frame([100, 80], [x as f32, 0.0], 255)));
        }
        assert_eq!(ready(&easel), None);

        // Then the newest of them.
        easel.ready();
        assert!(brush.load(&mut Vec::new()));
        page.put(&ready(&easel).unwrap());
        assert_eq!((page.size, page.tiles, page.flags), ([100, 80], 1, WHOLE));
        assert_eq!((page.at(3, 2), page.at(4, 2)), ([10, 20, 30, 255], [255; 4]));

        // Only the part that is another one now.
        easel.ready();
        assert!(!brush.show(&mut frame([100, 80], [50.0, 40.0], 255)));
        let packet = ready(&easel).unwrap();
        assert!(packet.len() < 32 * 32 * 4 * 2 + 100, "{}", packet.len());
        page.put(&packet);
        assert_eq!((page.tiles, page.flags), (2, 0));
        assert_eq!((page.at(4, 2), page.at(51, 41)), ([10, 20, 30, 255], [255; 4]));

        // The same once more: nothing to send, and the page goes on waiting.
        easel.ready();
        assert!(brush.show(&mut frame([100, 80], [50.0, 40.0], 255)));
        assert_eq!(ready(&easel), None);
        assert!(!brush.show(&mut frame([100, 80], [52.0, 40.0], 255)));
        page.put(&ready(&easel).unwrap());
        assert_eq!(page.at(50, 41), [10, 20, 30, 255]);
    }

    #[test]
    fn another_size_and_another_background_reach_the_page_at_once() {
        let (easel, mut brush) = easel(Behind::Colour([0; 3]));
        let mut page = Page::default();
        easel.ready();
        brush.show(&mut frame([60, 40], [0.0, 0.0], 255));
        page.put(&ready(&easel).unwrap());

        // As many pixels as before, but not the same picture.
        easel.ready();
        brush.show(&mut frame([40, 60], [0.0, 0.0], 255));
        page.put(&ready(&easel).unwrap());
        assert_eq!((page.size, page.flags), ([40, 60], WHOLE));

        // The stage has nothing new to say when only the background is another one.
        easel.set_behind(Behind::Colour([7; 3]), 1.0);
        easel.ready();
        brush.load(&mut Vec::new());
        page.put(&ready(&easel).unwrap());
        assert_eq!((page.at(20, 20), page.at(2, 2)), ([7, 7, 7, 255], [255; 4]));

        // From here on the page has to throw away what it had.
        easel.set_behind(Behind::Clear, 1.0);
        easel.ready();
        brush.load(&mut Vec::new());
        page.put(&ready(&easel).unwrap());
        assert_eq!((page.flags, page.at(20, 20)), (WHOLE | TRANSPARENT, [0; 4]));

        // The same background again is no news.
        easel.set_behind(Behind::Clear, 1.0);
        easel.ready();
        brush.load(&mut Vec::new());
        assert_eq!(ready(&easel), None);
    }

    #[test]
    fn a_transparent_picture_has_straight_colours() {
        let (easel, mut brush) = easel(Behind::Clear);
        easel.ready();
        brush.show(&mut frame([20, 20], [4.0, 4.0], 128));
        let mut page = Page::default();
        page.put(&ready(&easel).unwrap());
        assert_eq!((page.at(0, 0), page.at(8, 8)), ([0; 4], [255, 255, 255, 128]));

        assert_eq!(straight([10, 20, 30, 255]), [10, 20, 30, 255]);
        assert_eq!(straight([64, 32, 0, 128]), [128, 64, 0, 128]);
        // Light that is only added: on black, it is as bright as it was.
        let [r, g, b, a] = straight([100, 50, 0, 0]);
        assert_eq!((a, [r, g, b].map(|v| (u32::from(v) * u32::from(a) + 127) / 255)), (100, [100, 50, 0]));
    }

    #[tokio::test]
    async fn the_connection_hears_of_everything_that_happens_to_the_show() {
        let (easel, mut brush) = easel(Behind::Clear);
        easel.ready();
        brush.show(&mut frame([20, 20], [4.0, 4.0], 255));
        easel.tell(|news| news.page = Some(true));
        let news = easel.news().await;
        assert!(news.picture.is_some() && news.page == Some(true) && !news.anew && !news.over);

        // After an accident the textures are gone, and so is the picture made with them.
        brush.show(&mut frame([20, 20], [8.0, 4.0], 255));
        brush.restart();
        assert_eq!(easel.news().await, News { anew: true, ..News::default() });
        easel.ready();
        brush.load(&mut Vec::new());
        assert_eq!(ready(&easel), None);

        // Its next pictures have nothing on them until it has been told everything again.
        assert!(brush.show(&mut Frame { size: [20, 20], ..Frame::default() }));
        assert_eq!(ready(&easel), None);
        easel.complete();
        assert!(!brush.show(&mut frame([20, 20], [8.0, 4.0], 255)));
        assert!(ready(&easel).is_some());

        drop(brush);
        assert!(easel.news().await.over);
    }
}
