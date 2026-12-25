//! Where the window stands: on screens that come and go, of any size and resolution, some of them
//! left of the main one or above it.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::thread::JoinHandle;

use serde_json::{Value, json};
use streamchat_core::store::write_quickly;

/// The resolution at which a pixel of the design is one of the screen.
pub const PLAIN: u32 = 96;
/// The window is never smaller than this, in pixels of the design: the buttons need the room.
pub const LEAST: [i32; 2] = [220, 160];
/// More than this no picture of a chat may measure.
const MOST: i32 = 8192;
/// What it measures at first, and how far from the edge of the screen it stands.
const FIRST: [i32; 2] = [420, 620];
const MARGIN: i32 = 40;
/// So much of the top of the window has to be on a screen: whoever arranges it holds it there.
const REACH: [i32; 2] = [120, 56];

/// A rectangle of the desktop, in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn right(&self) -> i32 {
        self.x.saturating_add(self.w)
    }

    pub fn bottom(&self) -> i32 {
        self.y.saturating_add(self.h)
    }

    /// How much of it is inside the other one, across and down.
    fn shared(&self, other: &Rect) -> [i32; 2] {
        let across = self.right().min(other.right()).saturating_sub(self.x.max(other.x));
        let down = self.bottom().min(other.bottom()).saturating_sub(self.y.max(other.y));
        [across.max(0), down.max(0)]
    }

    /// How far it is from the other one, squared; 0 when they touch.
    fn away(&self, other: &Rect) -> i64 {
        let gap = |from: i32, to: i32, a: i32, b: i32| i64::from((a - to).max(from - b).max(0));
        let across = gap(self.x, self.right(), other.x, other.right());
        let down = gap(self.y, self.bottom(), other.y, other.bottom());
        across * across + down * down
    }
}

/// One of the screens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Monitor {
    pub area: Rect,
    /// Without the taskbar.
    pub work: Rect,
    /// Its resolution; [`PLAIN`] is 100 % in the settings of Windows.
    pub dpi: u32,
    pub main: bool,
}

/// Where the window stands, and the resolution its size was meant for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub rect: Rect,
    pub dpi: u32,
}

pub fn scaled(length: i32, dpi: u32) -> i32 {
    (f64::from(length) * f64::from(dpi) / f64::from(PLAIN)).round() as i32
}

pub fn least(dpi: u32) -> [i32; 2] {
    LEAST.map(|v| scaled(v, dpi))
}

/// Where the window has to stand on these screens so that it is as near as possible to where its
/// owner has put it. Nothing if there is no screen at all, as while the computer sleeps.
pub fn fit(wanted: Option<Place>, screens: &[Monitor]) -> Option<Place> {
    let Some(place) = wanted else { return first(screens) };
    if let Some(on) = screens.iter().find(|s| s.dpi == place.dpi && holds(s, &place.rect)) {
        return Some(Place { dpi: on.dpi, ..place });
    }
    let screen = nearest(&place.rect, screens)?;
    let (area, from) = (screen.area, place.rect);
    let k = f64::from(screen.dpi) / f64::from(place.dpi.max(1));
    let [least_w, least_h] = least(screen.dpi);
    let size = |v: i32, least: i32, room: i32| ((f64::from(v) * k).round() as i32).max(least).min(room.max(least));
    let (w, h) = (size(from.w, least_w, area.w), size(from.h, least_h, area.h));
    // What stood near an edge stays near it.
    let slide = |at: i32, was: i32, is: i32, start: i32, room: i32| {
        let part = f64::from(at - start) / f64::from((room - was).max(1));
        start + (part.clamp(0.0, 1.0) * f64::from((room - is).max(0))).round() as i32
    };
    let x = slide(from.x, from.w, w, area.x, area.w);
    let y = slide(from.y, from.h, h, area.y, area.h);
    Some(Place { rect: Rect { x, y, w, h }, dpi: screen.dpi })
}

/// On the right side of the main screen, a little above the middle.
fn first(screens: &[Monitor]) -> Option<Place> {
    let screen = screens.iter().find(|s| s.main).or(screens.first())?;
    let (work, dpi) = (screen.work, screen.dpi);
    let (w, h) = (scaled(FIRST[0], dpi).min(work.w), scaled(FIRST[1], dpi).min(work.h));
    let x = (work.right() - w - scaled(MARGIN, dpi)).max(work.x);
    Some(Place { rect: Rect { x, y: work.y + (work.h - h) / 3, w, h }, dpi })
}

/// Whether enough of the top of the window can be seen on this screen.
fn holds(screen: &Monitor, rect: &Rect) -> bool {
    let [across, down] = REACH.map(|v| scaled(v, screen.dpi));
    let top = Rect { h: down.min(rect.h), ..*rect };
    let seen = top.shared(&screen.area);
    seen[0] >= across.min(rect.w) && seen[1] >= top.h
}

/// The screen most of it is on, or else the one next to it.
fn nearest<'a>(rect: &Rect, screens: &'a [Monitor]) -> Option<&'a Monitor> {
    let most = |s: &&Monitor| {
        let [across, down] = rect.shared(&s.area);
        i64::from(across) * i64::from(down)
    };
    let best = screens.iter().max_by_key(most)?;
    if most(&best) > 0 { Some(best) } else { screens.iter().min_by_key(|s| rect.away(&s.area)) }
}

/// The screen at a point, or else the one next to it.
pub fn screen_at([x, y]: [i32; 2], screens: &[Monitor]) -> Option<&Monitor> {
    screens.iter().min_by_key(|s| Rect { x, y, w: 1, h: 1 }.away(&s.area) + i64::from(!inside([x, y], &s.area)))
}

fn inside([x, y]: [i32; 2], area: &Rect) -> bool {
    x >= area.x && x < area.right() && y >= area.y && y < area.bottom()
}

/// After the window was dragged: moved back as little as possible if its upper part could not be
/// taken hold of any more.
pub fn settled(place: Place, screens: &[Monitor]) -> Place {
    if screens.is_empty() || screens.iter().any(|s| holds(s, &place.rect)) {
        return place;
    }
    let Some(screen) = nearest(&place.rect, screens) else { return place };
    let (area, mut rect) = (screen.area, place.rect);
    let [across, down] = REACH.map(|v| scaled(v, screen.dpi));
    let across = across.min(rect.w);
    let within = |v: i32, from: i32, to: i32| v.min(to.max(from)).max(from);
    rect.x = within(rect.x, area.x + across - rect.w, area.right() - across);
    rect.y = within(rect.y, area.y, area.bottom() - down.min(rect.h));
    Place { rect, ..place }
}

/// Which edges a handle takes along: -1 the left or the upper one, 1 the right or the lower one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Edge {
    pub x: i8,
    pub y: i8,
}

/// The rectangle after one of its handles was pulled this far. The opposite edges stay where they
/// are.
pub fn pulled(from: Rect, edge: Edge, by: [i32; 2], dpi: u32) -> Rect {
    let least = least(dpi);
    let along = |at: i32, size: i32, side: i8, by: i32, least: i32| match side {
        0 => (at, size),
        s if s > 0 => (at, size.saturating_add(by).clamp(least, MOST)),
        _ => {
            let new = size.saturating_sub(by).clamp(least, MOST);
            (at.saturating_add(size - new), new)
        }
    };
    let (x, w) = along(from.x, from.w, edge.x, by[0], least[0]);
    let (y, h) = along(from.y, from.h, edge.y, by[1], least[1]);
    Rect { x, y, w, h }
}

/// Where a window of this size stands so that the same part of it (0 to 1, across and down) is
/// under the pointer.
pub fn held(part: [f32; 2], pointer: [i32; 2], [w, h]: [i32; 2]) -> Rect {
    let at = |a: usize, size: i32| pointer[a] - (part[a] * size as f32).round() as i32;
    Rect { x: at(0, w), y: at(1, h), w, h }
}

/// Reads what [`write`] has written. A file without the resolution means the one of the screen the
/// window is on.
pub fn read(file: &Path, screens: &[Monitor]) -> Option<Place> {
    let v: Value = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    let n = |key: &str| v.get(key).and_then(Value::as_i64).and_then(|n| i32::try_from(n).ok());
    let rect = Rect { x: n("x")?, y: n("y")?, w: n("w")?, h: n("h")? };
    let known = n("dpi").and_then(|d| u32::try_from(d).ok()).filter(|d| (PLAIN..=PLAIN * 10).contains(d));
    let dpi = known.or_else(|| nearest(&rect, screens).map(|s| s.dpi)).unwrap_or(PLAIN);
    let [least_w, least_h] = least(dpi);
    let rect = Rect { w: rect.w.clamp(least_w, MOST), h: rect.h.clamp(least_h, MOST), ..rect };
    Some(Place { rect, dpi })
}

fn write(file: &Path, place: Place) -> std::io::Result<()> {
    let Place { rect: Rect { x, y, w, h }, dpi } = place;
    write_quickly(file, json!({ "x": x, "y": y, "w": w, "h": h, "dpi": dpi }).to_string().as_bytes())
}

/// Writes places down on a thread of its own: a busy disk may take seconds, and the window has to
/// go on moving. Whoever drops it waits until the last one is on the disk.
pub struct Keeper {
    file: PathBuf,
    writer: Option<(Sender<Place>, JoinHandle<()>)>,
}

impl Keeper {
    pub fn new(file: PathBuf) -> Keeper {
        Keeper { file, writer: None }
    }

    pub fn keep(&mut self, place: Place) {
        if self.writer.is_none() {
            let (file, (places, written)) = (self.file.clone(), channel());
            let work = move || {
                while let Ok(place) = written.recv() {
                    // Only the last one counts.
                    let place = written.try_iter().last().unwrap_or(place);
                    if let Err(why) = write(&file, place) {
                        log::warn!(target: "desk", "the place of the window could not be written down: {why}");
                    }
                }
            };
            let thread = std::thread::Builder::new().name("stream-chat-place".into()).spawn(work);
            self.writer = thread.ok().map(|t| (places, t));
        }
        if let Some((places, _)) = &self.writer {
            let _ = places.send(place);
        }
    }
}

impl Drop for Keeper {
    fn drop(&mut self) {
        if let Some((places, thread)) = self.writer.take() {
            drop(places);
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn rect(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }

    fn screen(x: i32, y: i32, w: i32, h: i32, dpi: u32) -> Monitor {
        let area = rect(x, y, w, h);
        Monitor { area, work: Rect { h: h - 48, ..area }, dpi, main: x == 0 && y == 0 }
    }

    fn at(x: i32, y: i32, w: i32, h: i32, dpi: u32) -> Place {
        Place { rect: rect(x, y, w, h), dpi }
    }

    #[test]
    fn the_first_time_it_stands_on_the_right_of_the_main_screen() {
        let screens = [screen(-2560, 0, 2560, 1440, 144), screen(0, 0, 1920, 1080, 96)];
        assert_eq!(fit(None, &screens), Some(at(1460, 137, 420, 620, 96)));
        // Everything in it is larger on a screen of a higher resolution.
        assert_eq!(fit(None, &[screen(0, 0, 3840, 2160, 192)]), Some(at(2920, 290, 840, 1240, 192)));
        // A small screen.
        let small = fit(None, &[screen(0, 0, 640, 480, 96)]).unwrap();
        assert_eq!(small.rect, rect(180, 0, 420, 432));
        assert_eq!(fit(None, &[]), None);
    }

    #[test]
    fn a_place_that_can_be_seen_is_left_alone() {
        let screens = [screen(0, 0, 1920, 1080, 96), screen(-2560, -300, 2560, 1440, 144)];
        for place in [
            at(1460, 137, 420, 620, 96),
            at(-2400, -200, 630, 930, 144),
            // Partly beyond the edges.
            at(1700, 900, 420, 620, 96),
            at(-100, 0, 420, 620, 96),
            // The upper part on one screen, the rest on the other one.
            at(-300, 100, 420, 620, 96),
        ] {
            assert_eq!(fit(Some(place), &screens), Some(place));
            assert_eq!(settled(place, &screens), place);
        }
    }

    #[test]
    fn when_a_screen_is_gone_the_window_goes_to_the_next_one() {
        let both = [screen(0, 0, 1920, 1080, 96), screen(1920, 0, 1920, 1080, 96)];
        let wanted = at(3300, 200, 420, 620, 96);
        assert_eq!(fit(Some(wanted), &both), Some(wanted));
        assert_eq!(fit(Some(wanted), &both[..1]), Some(at(1500, 200, 420, 620, 96)));
        // A game has made the only screen smaller.
        let game = [screen(0, 0, 1280, 720, 96)];
        assert_eq!(fit(Some(at(1460, 137, 420, 620, 96)), &game), Some(at(860, 100, 420, 620, 96)));
        // It does not fit at all.
        let tiny = [screen(0, 0, 400, 300, 96)];
        assert_eq!(fit(Some(wanted), &tiny).unwrap().rect, rect(0, 0, 400, 300));
    }

    #[test]
    fn another_resolution_makes_everything_larger_in_the_same_corner() {
        let before = at(1500, 460, 420, 620, 96);
        let after = fit(Some(before), &[screen(0, 0, 1920, 1080, 144)]).unwrap();
        assert_eq!(after, at(1290, 150, 630, 930, 144));
        // And back.
        assert_eq!(fit(Some(after), &[screen(0, 0, 1920, 1080, 96)]), Some(before));
        // Another screen has the resolution it was meant for, but the window is not on it.
        let screens = [screen(0, 0, 1920, 1080, 144), screen(5000, 0, 1920, 1080, 96)];
        assert_eq!(fit(Some(before), &screens).unwrap().dpi, 144);
    }

    #[test]
    fn whoever_drags_it_too_far_finds_it_at_the_edge() {
        let screens = [screen(0, 0, 1920, 1080, 96), screen(-1920, 0, 1920, 1080, 96)];
        let end = |x, y| settled(at(x, y, 420, 620, 96), &screens).rect;
        assert_eq!(end(500, -80), rect(500, 0, 420, 620));
        assert_eq!(end(500, 1070), rect(500, 1024, 420, 620));
        assert_eq!(end(1900, 100), rect(1800, 100, 420, 620));
        assert_eq!(end(-2300, 100), rect(-2220, 100, 420, 620));
        assert_eq!(settled(at(9, 9, 420, 620, 96), &[]), at(9, 9, 420, 620, 96));
    }

    #[test]
    fn a_pulled_handle_leaves_the_opposite_edges_where_they_are() {
        let from = rect(-500, 100, 420, 620);
        let pull = |x, y, by| pulled(from, Edge { x, y }, by, 96);
        assert_eq!(pull(1, 1, [30, -40]), rect(-500, 100, 450, 580));
        assert_eq!(pull(-1, -1, [30, -40]), rect(-470, 60, 390, 660));
        assert_eq!(pull(0, 1, [30, 40]), rect(-500, 100, 420, 660));
        assert_eq!(pull(-1, 0, [30, 40]), rect(-470, 100, 390, 620));
        // Not smaller than the buttons need, and not endlessly large.
        assert_eq!(pull(-1, -1, [9999, 9999]), rect(-300, 560, 220, 160));
        assert_eq!(pull(1, 1, [-9999, -9999]), rect(-500, 100, 220, 160));
        assert_eq!(pulled(from, Edge { x: 1, y: 0 }, [-9999, 0], 144).w, 330);
        assert_eq!(pull(1, 1, [i32::MAX, i32::MAX]), rect(-500, 100, 8192, 8192));
    }

    #[test]
    fn what_was_taken_hold_of_stays_under_the_pointer() {
        assert_eq!(held([0.5, 0.25], [100, 50], [400, 600]), rect(-100, -100, 400, 600));
        assert_eq!(held([0.5, 0.25], [100, 50], [600, 900]), rect(-200, -175, 600, 900));
    }

    #[test]
    fn the_screen_under_the_pointer() {
        let screens = [screen(0, 0, 1920, 1080, 96), screen(-2560, 0, 2560, 1440, 144)];
        assert_eq!(screen_at([0, 0], &screens).unwrap().dpi, 96);
        assert_eq!(screen_at([-1, 0], &screens).unwrap().dpi, 144);
        assert_eq!(screen_at([3000, 3000], &screens).unwrap().dpi, 96);
        assert!(screen_at([0, 0], &[]).is_none());
    }

    #[test]
    fn a_place_is_written_and_read_back() {
        let dir = std::env::temp_dir().join(format!("streamchat-desk-место-{}", std::process::id()));
        let file = dir.join("overlay-window.json");
        let screens = [screen(0, 0, 1920, 1080, 96), screen(-2560, 0, 2560, 1440, 144)];
        assert_eq!(read(&file, &screens), None);
        write(&file, at(-1200, 40, 500, 700, 144)).unwrap();
        assert_eq!(read(&file, &screens), Some(at(-1200, 40, 500, 700, 144)));
        let say = |text: &str| std::fs::write(&file, text).unwrap();
        // One from before the resolution was written down.
        say(r#"{"x":-1200,"y":40,"w":500,"h":700}"#);
        assert_eq!(read(&file, &screens), Some(at(-1200, 40, 500, 700, 144)));
        assert_eq!(read(&file, &[]).unwrap().dpi, 96);
        // Nonsense is brought into range or refused.
        say(r#"{"x":1,"y":2,"w":10,"h":99999,"dpi":1}"#);
        assert_eq!(read(&file, &screens), Some(at(1, 2, 220, 8192, 96)));
        for text in [r#"{"x":"a"}"#, "[]", "", r#"{"x":1,"y":2,"w":99999999999,"h":5}"#] {
            say(text);
            assert_eq!(read(&file, &screens), None, "{text}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn whoever_keeps_places_ends_with_the_last_one() {
        let dir = std::env::temp_dir().join(format!("streamchat-desk-keeper-{}", std::process::id()));
        let file = dir.join("overlay-window.json");
        let mut keeper = Keeper::new(file.clone());
        for x in 0..50 {
            keeper.keep(at(x, 40, 500, 700, 96));
        }
        drop(keeper);
        assert_eq!(read(&file, &[]), Some(at(49, 40, 500, 700, 96)));
        std::fs::remove_dir_all(&dir).unwrap();
        // Nothing was to be kept: nothing is written.
        drop(Keeper::new(file.clone()));
        assert!(!file.exists());
    }
}
