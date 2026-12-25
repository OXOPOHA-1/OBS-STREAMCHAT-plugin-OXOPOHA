//! What happens to the browser of the dock, and when. The watcher in [`crate::dock`] looks at the
//! dock, passes what it saw to [`DockWatch::step`] and carries out the answer; how long it may
//! sleep until the next look says [`DockWatch::pause`]. It never sleeps for good: nobody reports
//! reliably that the dock has been opened (see [`crate::dock`]).
//!
//! The browser costs memory and processor time as long as it exists, so it exists only while the
//! dock is in use:
//! * It is made when the dock is on screen for the first time, not when OBS starts.
//! * It stays while the dock is behind another tab, or OBS is minimised or in the tray.
//! * It is closed when the dock has been closed for [`CLOSE_AFTER`].
//!
//! While there is no page to look at, a cover in the colours of the page hides the browser, which
//! is white until then. The cover is taken away when the page has connected to the engine.
//!
//! The browser is made again when its page never loads (the embedded browser is there, but no
//! page has connected for [`NO_PAGE_LIMIT`]; seen on a first start, where the dock then stayed
//! white) and when a loaded page is gone for as long. Only time on screen counts.
//!
//! A browser that has not appeared yet is still being made on obs-browser's own thread by a task
//! that holds a plain pointer to the dock's widget. Deleting the widget would not cancel that
//! task, and OBS would crash when it runs. So no step takes a browser away before it is there.
//!
//! Closing a dock that floats in a window of its own destroys that window, and the browser with
//! it. What is left is an empty widget that never shows anything again, so it is taken away too.

use std::time::{Duration, Instant};

use crate::platform::Embedded;

/// How often the dock is looked at when nothing is going on. A look costs a few microseconds.
pub const TICK: Duration = Duration::from_millis(500);
/// How often it is looked at while somebody waits for the page.
const FAST: Duration = Duration::from_millis(50);
/// How long the dock may show its browser without a page connected to the engine; twice as long
/// with every new browser. The page normally connects in 1 to 8 seconds, but a computer that is
/// busy with something else needs far longer, and starting over would only cost it more time.
pub const NO_PAGE_LIMIT: Duration = Duration::from_secs(20);
/// How many times the browser is made again while the dock stays in use.
pub const MAX_REMAKES: u32 = 3;
/// How long the dock must have been closed before its browser is closed too: longer than anyone
/// needs who closes it by mistake or moves it around.
pub const CLOSE_AFTER: Duration = Duration::from_secs(60);
/// The page has drawn its first picture this long after it has connected.
const DRAWN: Duration = Duration::from_millis(100);
/// A page that has not connected by now, with the engine running, is shown anyway: it may have
/// something to say.
const SHOW_ANYWAY: Duration = Duration::from_secs(10);
/// How long the cover stays empty before it says what the dock is waiting for.
const SAY_AFTER: Duration = Duration::from_millis(1500);
/// OBS's browser engine starts in a second or two, and from a cold and busy hard disk in half a
/// minute. After this time the dock says that it is not coming; if it does come, it is used.
const ENGINE_LIMIT: Duration = Duration::from_secs(90);
/// How often the browser engine is asked for until it runs.
const ASK_AGAIN: Duration = Duration::from_secs(2);
/// Where the system cannot say whether a browser is there, it is by this age.
const SURELY_THERE: Duration = Duration::from_secs(5);

/// How far the chat engine is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    Starting,
    /// Its pages can be opened.
    Serving,
    Failed,
}

/// The browser in the dock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Browser {
    None,
    /// It has been asked for, and this is what can be seen of it.
    Made(Embedded),
}

/// What the watcher saw.
#[derive(Clone, Copy, Debug)]
pub struct Seen {
    /// The dock is shown: neither closed nor behind another tab, and its window is not hidden.
    pub visible: bool,
    /// The user has closed the dock (which is more than not visible).
    pub closed: bool,
    /// The system has the dock's window on screen, not minimised.
    pub on_screen: bool,
    pub engine: Engine,
    /// OBS's browser engine runs. It has to be started once; asking again does no harm.
    pub can_browse: bool,
    pub browser: Browser,
    /// How many dock pages are connected; `None` while there is no engine to ask. Pages opened
    /// in other browsers count too.
    pub pages: Option<u32>,
}

/// What to do now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Start OBS's browser engine.
    StartBrowsing,
    /// Make the browser, under the cover.
    Make,
    /// Take the cover away: the page is there.
    Uncover,
    /// Close the browser and make a new one.
    Remake,
    /// Close the browser, or take away what is left of it; the cover comes back.
    Close,
    /// Write this on the cover.
    Say(Text),
}

/// What the cover says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Text {
    #[default]
    Nothing,
    /// The chat is starting.
    Starting,
    /// The chat engine did not start.
    NoEngine,
    /// OBS's browser engine did not start.
    NoBrowser,
}

/// The present browser.
#[derive(Debug)]
struct Current {
    made: Instant,
    /// It has been there.
    seen: bool,
    connected: Option<Instant>,
    /// Since when the engine could have answered the page.
    served: Option<Instant>,
    /// How many pages were connected without this one.
    others: u32,
    /// How long the dock has been on screen without its page.
    blank: Duration,
    uncovered: bool,
}

#[derive(Debug, Default)]
pub struct DockWatch {
    looked: Option<Instant>,
    /// Since when somebody looks at a dock without a page.
    waiting: Option<Instant>,
    closed: Option<Instant>,
    current: Option<Current>,
    /// Pages connected at the last look without a browser.
    pages_before: u32,
    /// When the browser engine was last asked for.
    asked: Option<Instant>,
    remade: u32,
    said: Text,
}

impl DockWatch {
    /// One look at the dock. The answer has been carried out by the next look, or could not be.
    pub fn step(&mut self, now: Instant, seen: &Seen) -> Option<Step> {
        // Time that nobody watched (the pause was long, the computer slept) is not held against a page.
        let passed = self.looked.map_or(Duration::ZERO, |before| now.duration_since(before)).min(2 * TICK);
        self.looked = Some(now);
        self.closed = if seen.closed { self.closed.or(Some(now)) } else { None };
        if !seen.visible {
            self.waiting = None;
            self.asked = None;
        }
        match seen.browser {
            Browser::None => {
                self.current = None;
                self.pages_before = seen.pages.unwrap_or(0);
                if self.closed.is_some() {
                    self.remade = 0;
                }
                if seen.visible { self.without_browser(now, seen) } else { None }
            }
            Browser::Made(browser) => self.with_browser(now, passed, browser, seen),
        }
    }

    fn without_browser(&mut self, now: Instant, seen: &Seen) -> Option<Step> {
        if seen.engine == Engine::Failed {
            return self.say(Text::NoEngine);
        }
        let waited = now.duration_since(*self.waiting.get_or_insert(now));
        if !seen.can_browse {
            // The engines of the chat and of OBS's browser start side by side.
            if waited >= ENGINE_LIMIT {
                return self.say(Text::NoBrowser);
            }
            if self.asked.is_none_or(|asked| now.duration_since(asked) >= ASK_AGAIN) {
                self.asked = Some(now);
                return Some(Step::StartBrowsing);
            }
        } else if seen.engine == Engine::Serving {
            return Some(Step::Make);
        }
        self.say_waiting(waited)
    }

    fn with_browser(&mut self, now: Instant, passed: Duration, browser: Embedded, seen: &Seen) -> Option<Step> {
        let others = self.pages_before;
        let current = self.current.get_or_insert(Current {
            made: now,
            seen: false,
            connected: None,
            served: None,
            others,
            blank: Duration::ZERO,
            uncovered: false,
        });
        if let Some(pages) = seen.pages.filter(|_| current.connected.is_none()) {
            if pages > current.others {
                current.connected = Some(now);
            }
            current.others = current.others.min(pages);
        }
        let there = match browser {
            Embedded::There => true,
            Embedded::Missing if current.seen => return self.close(),
            Embedded::Missing | Embedded::Busy => false,
            Embedded::Unknown => current.connected.is_some() || now.duration_since(current.made) >= SURELY_THERE,
        };
        current.seen |= browser == Embedded::There;
        if !there {
            current.blank = Duration::ZERO;
        } else {
            if seen.pages.is_some() {
                current.served.get_or_insert(now);
            }
            let unused = self.closed.is_some_and(|closed| now.duration_since(closed) >= CLOSE_AFTER);
            if unused || seen.engine == Engine::Failed {
                return self.close();
            }
            let missing = match (seen.pages, current.connected) {
                (Some(_), None) => true,
                (Some(pages), Some(_)) => pages == 0,
                (None, _) => false,
            };
            if !missing {
                current.blank = Duration::ZERO;
            } else if seen.visible && seen.on_screen {
                current.blank += passed;
            }
            if self.remade < MAX_REMAKES && current.blank >= NO_PAGE_LIMIT * 2u32.pow(self.remade) {
                self.remade += 1;
                self.said = Text::Nothing;
                // What comes next is another browser.
                self.current = None;
                self.pages_before = seen.pages.unwrap_or(0);
                return Some(Step::Remake);
            }
            let drawn = current.connected.is_some_and(|at| now.duration_since(at) >= DRAWN);
            if !current.uncovered && (drawn || current.served.is_some_and(|at| now.duration_since(at) >= SHOW_ANYWAY)) {
                current.uncovered = true;
                self.waiting = None;
                self.said = Text::Nothing;
                return Some(Step::Uncover);
            }
        }
        if !seen.visible || self.uncovered() {
            return None;
        }
        let waited = now.duration_since(*self.waiting.get_or_insert(now));
        self.say_waiting(waited)
    }

    fn close(&mut self) -> Option<Step> {
        // The cover is empty when it comes back.
        self.said = Text::Nothing;
        Some(Step::Close)
    }

    fn uncovered(&self) -> bool {
        self.current.as_ref().is_some_and(|current| current.uncovered)
    }

    fn say_waiting(&mut self, waited: Duration) -> Option<Step> {
        self.say(if waited >= SAY_AFTER { Text::Starting } else { Text::Nothing })
    }

    fn say(&mut self, text: Text) -> Option<Step> {
        (std::mem::replace(&mut self.said, text) != text).then_some(Step::Say(text))
    }

    /// How long nothing needs to be looked at after `seen`, unless there is news.
    pub fn pause(&self, seen: &Seen) -> Duration {
        let waits = seen.visible && !self.uncovered();
        if waits && !(seen.browser == Browser::None && seen.engine == Engine::Failed) { FAST } else { TICK }
    }
}

/// When the picture of the browser is refreshed after the dock has come (back) on screen.
///
/// OBS's embedded browser sometimes shows nothing but white in a dock that has just come back on
/// screen: after OBS starts, or after its window was minimised and restored (seen with OBS 33.0.3
/// and a floating dock on 2026-12-04; the page itself was running and connected the whole time).
/// Any resize of the dock brings the picture back.
#[derive(Debug, Default)]
pub struct Repaint {
    since: Option<Instant>,
    done: usize,
}

impl Repaint {
    /// The picture is sometimes lost a moment after the window appears: refresh it then, and
    /// again later.
    const AFTER: [Duration; 3] = [Duration::from_millis(500), Duration::from_millis(1500), Duration::from_secs(4)];

    /// One look; `true` when the picture should be refreshed now.
    pub fn step(&mut self, now: Instant, on_screen: bool) -> bool {
        if !on_screen {
            *self = Repaint::default();
            return false;
        }
        let since = *self.since.get_or_insert(now);
        let due = Self::AFTER.iter().filter(|after| now.duration_since(since) >= **after).count();
        std::mem::replace(&mut self.done, due) < due
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: fn(u64) -> Duration = Duration::from_millis;
    const THERE: Browser = Browser::Made(Embedded::There);
    const MAKING: Browser = Browser::Made(Embedded::Missing);
    /// A dock that is open and shows its page.
    const OPEN: Seen = Seen {
        visible: true,
        closed: false,
        on_screen: true,
        engine: Engine::Serving,
        can_browse: true,
        browser: THERE,
        pages: Some(1),
    };
    /// The same dock before anything was made.
    const FRESH: Seen = Seen { browser: Browser::None, pages: Some(0), ..OPEN };
    /// Its browser is there, its page is not.
    const BLANK: Seen = Seen { pages: Some(0), ..OPEN };
    const TAB: Seen = Seen { visible: false, on_screen: false, ..OPEN };
    const CLOSED: Seen = Seen { closed: true, ..TAB };

    /// A watch with its own clock.
    struct Sim {
        watch: DockWatch,
        now: Instant,
    }

    impl Sim {
        fn new() -> Sim {
            Sim { watch: DockWatch::default(), now: Instant::now() }
        }

        /// Looks at the same thing for `time`, as often as the watch wants to, and returns the
        /// steps with the time (from now) each came at.
        fn run(&mut self, time: Duration, seen: Seen) -> Vec<(Duration, Step)> {
            let (from, mut steps) = (self.now, Vec::new());
            while self.now < from + time {
                if let Some(step) = self.watch.step(self.now, &seen) {
                    steps.push((self.now - from, step));
                }
                self.now += self.watch.pause(&seen);
            }
            self.now = self.now.max(from + time);
            steps
        }

        /// The dock is opened and its page comes up.
        fn open() -> Sim {
            let mut sim = Sim::new();
            assert_eq!(sim.watch.step(sim.now, &FRESH), Some(Step::Make));
            assert_eq!(sim.run(MS(500), BLANK), []);
            assert_eq!(sim.run(MS(1000), OPEN), [(DRAWN, Step::Uncover)]);
            sim
        }
    }

    #[test]
    fn a_dock_nobody_opens_costs_nothing() {
        let mut watch = DockWatch::default();
        for seen in [Seen { browser: Browser::None, ..TAB }, Seen { browser: Browser::None, ..CLOSED }] {
            for engine in [Engine::Starting, Engine::Serving, Engine::Failed] {
                let seen = Seen { engine, can_browse: false, ..seen };
                assert_eq!(watch.step(Instant::now(), &seen), None);
                assert_eq!(watch.pause(&seen), TICK, "looked at now and then: nobody tells when it is opened");
            }
        }
    }

    #[test]
    fn a_dock_that_opens_gets_its_browser_at_once() {
        Sim::open();
    }

    #[test]
    fn a_cold_start() {
        let mut sim = Sim::new();
        // Both engines start; the browser one is asked for once, without waiting for the other.
        let cold = Seen { engine: Engine::Starting, can_browse: false, pages: None, ..FRESH };
        assert_eq!(sim.run(MS(300), cold), [(MS(0), Step::StartBrowsing)]);
        assert_eq!(sim.run(MS(300), Seen { engine: Engine::Serving, ..cold }), []);
        // The chat engine is not ready to say anything about pages, but its address is known.
        assert_eq!(sim.watch.step(sim.now, &Seen { pages: None, ..FRESH }), Some(Step::Make));
        let making = Seen { browser: MAKING, pages: None, ..OPEN };
        assert_eq!(sim.run(MS(300), making), []);
        // A page has nothing to show before the engine answers it, so the cover stays.
        let mut slow = Sim::new();
        assert_eq!(slow.watch.step(slow.now, &Seen { pages: None, ..FRESH }), Some(Step::Make));
        let unanswered = Seen { pages: None, ..OPEN };
        assert_eq!(slow.run(Duration::from_secs(90), unanswered), [(SAY_AFTER, Step::Say(Text::Starting))]);
        assert_eq!(slow.run(MS(1000), OPEN), [(DRAWN, Step::Uncover)]);
        // It takes long enough to say so.
        assert_eq!(sim.run(MS(1000), BLANK), [(MS(600), Step::Say(Text::Starting))]);
        assert_eq!(sim.run(MS(1000), OPEN), [(DRAWN, Step::Uncover)]);
        assert_eq!(sim.run(Duration::from_secs(1000), OPEN), []);
    }

    #[test]
    fn a_dock_that_only_flashed_by_is_asked_again() {
        // OBS shows and hides every dock while it lays them out. A request made then is dropped.
        let mut sim = Sim::new();
        let cold = Seen { can_browse: false, ..FRESH };
        assert_eq!(sim.watch.step(sim.now, &cold), Some(Step::StartBrowsing));
        assert_eq!(sim.watch.step(sim.now, &Seen { browser: Browser::None, ..CLOSED }), None);
        assert_eq!(sim.watch.step(sim.now, &cold), Some(Step::StartBrowsing));
        // Also when nobody looked while it was hidden.
        let asked = sim.run(MS(5000), cold);
        assert_eq!(asked.iter().filter(|(_, step)| *step == Step::StartBrowsing).count(), 2, "{asked:?}");
    }

    #[test]
    fn a_dock_that_opens_unnoticed_is_found() {
        // No signal: the first thing that tells is the next look.
        let mut sim = Sim::new();
        let gone = Seen { browser: Browser::None, pages: Some(0), ..CLOSED };
        assert_eq!(sim.run(Duration::from_secs(600), gone), []);
        assert_eq!(sim.watch.step(sim.now, &FRESH), Some(Step::Make));
    }

    #[test]
    fn engines_that_do_not_start() {
        let failed = Seen { engine: Engine::Failed, can_browse: false, pages: None, ..FRESH };
        let mut sim = Sim::new();
        assert_eq!(sim.run(MS(5000), failed), [(MS(0), Step::Say(Text::NoEngine))]);
        // The address was known already, and the dock was open, when the start failed.
        let mut sim = Sim::new();
        assert_eq!(sim.watch.step(sim.now, &FRESH), Some(Step::Make));
        let making = Seen { browser: MAKING, engine: Engine::Failed, ..BLANK };
        assert_eq!(sim.run(MS(1000), making), [], "not before the browser is there");
        assert_eq!(sim.watch.step(sim.now, &Seen { browser: THERE, ..making }), Some(Step::Close));
        assert_eq!(sim.watch.step(sim.now, &failed), Some(Step::Say(Text::NoEngine)));

        let mut sim = Sim::new();
        let no_browser = Seen { can_browse: false, ..FRESH };
        let mut steps = sim.run(Duration::from_secs(120), no_browser);
        assert_eq!(steps[0], (MS(0), Step::StartBrowsing));
        steps.retain(|(_, step)| *step != Step::StartBrowsing);
        assert_eq!(steps, [(SAY_AFTER, Step::Say(Text::Starting)), (ENGINE_LIMIT, Step::Say(Text::NoBrowser))]);
        // Late is better than never.
        assert_eq!(sim.watch.step(sim.now, &FRESH), Some(Step::Make));
    }

    #[test]
    fn a_closed_dock_gives_its_browser_back() {
        let mut sim = Sim::open();
        assert_eq!(sim.run(MS(59_500), CLOSED), []);
        // Opened again in time: the count starts anew.
        assert_eq!(sim.run(MS(1000), OPEN), []);
        let steps = sim.run(MS(60_500), CLOSED);
        assert_eq!(steps, [(CLOSE_AFTER, Step::Close)]);
        let gone = Seen { browser: Browser::None, pages: Some(0), ..CLOSED };
        assert_eq!(sim.watch.step(sim.now, &gone), None);
        assert_eq!(sim.watch.pause(&gone), TICK);
        // And the next time it is made anew.
        sim.now += Duration::from_secs(3600);
        assert_eq!(sim.watch.step(sim.now, &FRESH), Some(Step::Make));
        assert_eq!(sim.run(MS(500), BLANK), []);
        assert_eq!(sim.run(MS(1000), OPEN), [(DRAWN, Step::Uncover)]);
    }

    #[test]
    fn a_dock_behind_another_tab_keeps_its_browser() {
        let mut sim = Sim::open();
        assert_eq!(sim.watch.pause(&TAB), TICK);
        for _ in 0..100 {
            sim.now += Duration::from_secs(600);
            assert_eq!(sim.watch.step(sim.now, &TAB), None);
        }
        assert_eq!(sim.run(MS(5000), OPEN), [], "and shows its page at once");
    }

    #[test]
    fn a_browser_that_is_still_being_made_is_not_taken_away() {
        let mut sim = Sim::new();
        assert_eq!(sim.watch.step(sim.now, &FRESH), Some(Step::Make));
        let making = Seen { browser: MAKING, ..CLOSED };
        assert_eq!(sim.run(Duration::from_secs(300), making), []);
        assert_eq!(sim.watch.step(sim.now, &Seen { browser: THERE, ..making }), Some(Step::Close));
        // On screen, too, the time counts from the moment the browser appears.
        let mut sim = Sim::new();
        assert_eq!(sim.watch.step(sim.now, &FRESH), Some(Step::Make));
        let making = Seen { visible: true, closed: false, on_screen: true, pages: Some(0), ..making };
        assert_eq!(sim.run(Duration::from_secs(100), making), [(SAY_AFTER, Step::Say(Text::Starting))]);
        assert_eq!(sim.run(MS(9900), BLANK), []);
    }

    #[test]
    fn a_browser_that_went_with_its_window_is_replaced() {
        // A floating dock was closed.
        let mut sim = Sim::open();
        let lost = Seen { browser: MAKING, pages: Some(0), ..CLOSED };
        assert_eq!(sim.watch.step(sim.now, &lost), Some(Step::Close));
        assert_eq!(sim.watch.step(sim.now, &Seen { browser: Browser::None, ..lost }), None);
        assert_eq!(sim.watch.step(sim.now, &FRESH), Some(Step::Make));
        // It was opened again before anybody had looked.
        let mut sim = Sim::open();
        assert_eq!(sim.watch.step(sim.now, &Seen { browser: MAKING, ..BLANK }), Some(Step::Close));
        assert_eq!(sim.watch.step(sim.now, &FRESH), Some(Step::Make));
        // One that only does not answer is still there.
        let mut sim = Sim::open();
        assert_eq!(sim.run(MS(5000), Seen { browser: Browser::Made(Embedded::Busy), ..OPEN }), []);
    }

    #[test]
    fn a_page_that_never_loads_is_opened_again() {
        let mut sim = Sim::new();
        assert_eq!(sim.watch.step(sim.now, &FRESH), Some(Step::Make));
        let steps = sim.run(Duration::from_secs(300), BLANK);
        let remakes: Vec<_> = steps.iter().filter(|(_, step)| *step == Step::Remake).map(|(at, _)| *at).collect();
        // Three times, then it is left alone.
        assert_eq!(remakes.len(), 3);
        for (n, at) in [1, 3, 7].into_iter().zip(&remakes) {
            assert!(*at >= NO_PAGE_LIMIT * n && *at < NO_PAGE_LIMIT * n + MS(2000), "{at:?}");
        }
        // Whatever each of them shows is let through in the end.
        assert_eq!(steps.iter().filter(|(_, step)| *step == Step::Uncover).count(), 4);
        // Closing the dock and opening it again is a new try.
        assert_eq!(sim.run(MS(60_500), Seen { pages: Some(0), ..CLOSED }), [(CLOSE_AFTER, Step::Close)]);
        assert_eq!(sim.watch.step(sim.now, &Seen { browser: Browser::None, pages: Some(0), ..CLOSED }), None);
        assert_eq!(sim.watch.step(sim.now, &FRESH), Some(Step::Make));
        assert!(sim.run(Duration::from_secs(30), BLANK).iter().any(|(_, step)| *step == Step::Remake));
    }

    #[test]
    fn only_time_on_screen_counts() {
        let mut sim = Sim::open();
        assert_eq!(sim.run(MS(15_000), BLANK), []);
        assert_eq!(sim.run(MS(100_000), Seen { on_screen: false, ..BLANK }), []);
        assert_eq!(sim.run(MS(100_000), Seen { pages: Some(0), ..TAB }), []);
        // A page that comes back ends the count, and so does an engine that cannot be asked.
        assert_eq!(sim.run(MS(4000), BLANK), []);
        assert_eq!(sim.run(MS(1000), OPEN), []);
        assert_eq!(sim.run(MS(15_000), BLANK), []);
        assert_eq!(sim.run(MS(1000), Seen { pages: None, ..OPEN }), []);
        assert_eq!(sim.run(MS(15_000), BLANK), []);
        assert_eq!(sim.run(MS(5500), BLANK).last().map(|(_, step)| *step), Some(Step::Remake));
    }

    #[test]
    fn pages_in_other_browsers_are_not_mistaken_for_this_one() {
        let phone = |seen: Seen| Seen { pages: seen.pages.map(|n| n + 1), ..seen };
        let mut sim = Sim::new();
        assert_eq!(sim.watch.step(sim.now, &phone(FRESH)), Some(Step::Make));
        assert_eq!(sim.run(MS(1000), phone(BLANK)), []);
        assert_eq!(sim.run(MS(1000), phone(OPEN)), [(DRAWN, Step::Uncover)]);
        // The other page closes while ours is loading.
        let mut sim = Sim::new();
        assert_eq!(sim.watch.step(sim.now, &phone(FRESH)), Some(Step::Make));
        assert_eq!(sim.run(MS(500), phone(BLANK)), []);
        assert_eq!(sim.run(MS(500), BLANK), []);
        assert_eq!(sim.run(MS(1000), OPEN), [(DRAWN, Step::Uncover)]);
        // Ours never loads.
        let mut sim = Sim::new();
        assert_eq!(sim.watch.step(sim.now, &phone(FRESH)), Some(Step::Make));
        assert!(sim.run(MS(21_000), phone(BLANK)).iter().any(|(_, step)| *step == Step::Remake));
    }

    #[test]
    fn a_system_that_cannot_look_at_windows() {
        let unknown = |seen: Seen| Seen { browser: Browser::Made(Embedded::Unknown), ..seen };
        // The engine's address was not known when the dock was opened.
        let mut sim = Sim::new();
        assert_eq!(sim.run(MS(1000), Seen { engine: Engine::Starting, pages: None, ..FRESH }), []);
        assert_eq!(sim.watch.step(sim.now, &FRESH), Some(Step::Make));
        assert_eq!(sim.run(MS(400), unknown(BLANK)), []);
        assert_eq!(sim.run(MS(1000), unknown(OPEN)), [(DRAWN, Step::Uncover)]);
        assert_eq!(sim.run(MS(60_500), unknown(CLOSED)), [(CLOSE_AFTER, Step::Close)]);
        // The engine fails after the dock was opened: the browser is only taken away when it is
        // old enough to be there for certain.
        let mut sim = Sim::new();
        assert_eq!(sim.watch.step(sim.now, &FRESH), Some(Step::Make));
        let steps = sim.run(MS(5050), unknown(Seen { engine: Engine::Failed, ..BLANK }));
        assert_eq!(steps, [(SAY_AFTER, Step::Say(Text::Starting)), (SURELY_THERE, Step::Close)]);
    }

    #[test]
    fn the_picture_is_refreshed_when_the_dock_appears() {
        let start = Instant::now();
        let mut repaint = Repaint::default();
        let mut kicks = |from: u64, to: u64, on_screen: bool| -> Vec<u64> {
            (from..to).step_by(500).filter(|ms| repaint.step(start + MS(*ms), on_screen)).collect()
        };
        assert_eq!(kicks(0, 20_000, true), [500, 1500, 4000]);
        assert!(kicks(20_000, 30_000, false).is_empty());
        assert_eq!(kicks(30_000, 31_000, true), [30_500]);
        assert!(kicks(31_000, 32_000, false).is_empty());
        assert_eq!(kicks(32_000, 60_000, true), [32_500, 33_500, 36_000]);
    }
}
