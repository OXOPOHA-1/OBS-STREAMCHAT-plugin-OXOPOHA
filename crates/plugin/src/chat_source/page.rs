//! The browser of a chat source, for styles that only a browser can show: those with CSS of their
//! own.
//!
//! It is a private `browser_source` (obs-browser) that shows the engine's page for this source
//! (`view::overlay_url`). The chat source draws the browser's picture as its own and reports it as
//! its active child, so that showing and hiding reach the page.

use std::ffi::c_void;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::obs::{Data, Source, SourcePtr, SourceRef};
use crate::sys;
use crate::view::{BROWSER_SOURCE_ID, BrowserSettings};

/// The name of the private browser. Private sources are never listed, so nobody sees it.
const CHILD_NAME: &str = "stream-chat-page";
/// How long the browser may be there without its page having asked the engine for the chat; twice as long with
/// every new browser. obs-browser loses a page now and then that is opened while OBS starts and the computer is
/// busy: it stays empty for good. Normally the page needs a second or two.
const NO_PAGE_LIMIT: Duration = Duration::from_secs(15);
/// How many times the browser is made again.
const MAX_REMAKES: u32 = 3;

/// Opened and closed on any thread but the one OBS draws on.
pub struct Browser {
    /// The chat source it belongs to.
    parent: SourcePtr,
    page: Mutex<Page>,
}

struct Child {
    source: SourceRef,
    applied: BrowserSettings,
    made: Instant,
    /// How many browsers were given up before this one.
    remade: u32,
    /// The page has been there, or will not be waited for any longer.
    settled: bool,
}

/// What [`Browser::look_after`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// Nothing to wait for.
    Settled,
    Waiting,
}

/// Whether a browser without a page is to be given up by now.
fn too_long(there: Duration, remade: u32) -> bool {
    there >= NO_PAGE_LIMIT * 2u32.pow(remade)
}

/// `B` is the browser; the tests need no OBS.
enum Page<B = Child> {
    None,
    /// One thread is making it. `stale`: the settings have changed since it began. `unwanted`: it is not
    /// needed any more.
    Making {
        stale: bool,
        unwanted: bool,
    },
    Shown(B),
    /// The chat source is deleted: it gets no browser any more.
    Gone,
}

impl<B> Page<B> {
    fn child(&self) -> Option<&B> {
        match self {
            Page::Shown(child) => Some(child),
            _ => None,
        }
    }

    /// Reserves the making of the browser for the caller; `false` if that is not needed (any more).
    fn claim(&mut self) -> bool {
        let free = matches!(self, Page::None);
        if free {
            *self = Page::Making { stale: false, unwanted: false };
        }
        free
    }
}

/// How the making of a browser ended.
enum Made {
    There,
    /// The browser could not be made.
    Failed,
    /// Nobody needs it any more.
    NotNeeded,
}

impl Child {
    fn new(wanted: BrowserSettings) -> Option<Child> {
        let data = Data::from_json(&wanted.to_json().to_string())?;
        let source = SourceRef::create_private(BROWSER_SOURCE_ID, CHILD_NAME, &data)?;
        Some(Child { source, applied: wanted, made: Instant::now(), remade: 0, settled: false })
    }
}

impl Browser {
    pub fn new(parent: SourcePtr) -> Browser {
        Browser { parent, page: Mutex::new(Page::None) }
    }

    fn lock(&self) -> MutexGuard<'_, Page> {
        self.page.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Opens the page unless it is open. `settings` are those that are wanted when it is asked.
    /// Returns whether there is a browser now.
    pub fn open(&self, settings: impl Fn() -> BrowserSettings) -> bool {
        {
            let mut page = self.lock();
            if let Page::Making { unwanted, .. } = &mut *page {
                // Another thread is at it.
                *unwanted = false;
                return true;
            }
            if !page.claim() {
                return page.child().is_some();
            }
        }
        matches!(self.make(settings, 0), Made::There)
    }

    /// Makes the browser. The caller has reserved that.
    fn make(&self, settings: impl Fn() -> BrowserSettings, remade: u32) -> Made {
        let child = Child::new(settings()).map(|child| Child { remade, ..child });
        let mut page = self.lock();
        let Page::Making { stale, unwanted } = *page else {
            // Deleted meanwhile. The browser is released after the lock.
            drop(page);
            return Made::NotNeeded;
        };
        if unwanted {
            *page = Page::None;
            drop(page);
            return Made::NotNeeded;
        }
        let Some(child) = child else {
            *page = Page::None;
            log::error!(target: "plugin", "could not create the browser for chat source {}", self.parent.uuid());
            return Made::Failed;
        };
        // The lock is kept: a source that is being shown on another thread right now asks for its
        // children (`enum_children`) and must meet this one either not at all or fully added.
        // SAFETY: both sources are alive; this replays the state of the chat source (shown, active)
        // onto it, by counters only.
        if !unsafe { sys::obs_source_add_active_child(self.parent.raw(), child.source.raw()) } {
            log::warn!(target: "plugin", "OBS refused the browser as a child of chat source {}", self.parent.uuid());
        }
        *page = Page::Shown(child);
        drop(page);
        if stale {
            self.update(settings());
        }
        Made::There
    }

    /// Makes the browser again if its page never came. `here`: the page is connected to the engine.
    pub fn look_after(&self, here: impl FnOnce() -> bool, settings: impl Fn() -> BrowserSettings) -> Look {
        let mut page = self.lock();
        let Page::Shown(child) = &mut *page else {
            return if matches!(*page, Page::Making { .. }) { Look::Waiting } else { Look::Settled };
        };
        child.settled = child.settled || here();
        if child.settled {
            return Look::Settled;
        }
        if !too_long(child.made.elapsed(), child.remade) {
            return Look::Waiting;
        }
        if child.remade >= MAX_REMAKES {
            log::error!(target: "plugin", "the page of chat source {} does not load", self.parent.uuid());
            child.settled = true;
            return Look::Settled;
        }
        let remade = child.remade + 1;
        log::warn!(target: "plugin", "the page of chat source {} never loaded: opening it again", self.parent.uuid());
        self.release(std::mem::replace(&mut *page, Page::Making { stale: false, unwanted: false }), page);
        match self.make(settings, remade) {
            Made::There => Look::Waiting,
            Made::Failed | Made::NotNeeded => Look::Settled,
        }
    }

    /// Tells the browser, if there is one, what has changed.
    pub fn update(&self, wanted: BrowserSettings) {
        let mut page = self.lock();
        let child = match &mut *page {
            Page::Shown(child) => child,
            Page::Making { stale, .. } => {
                *stale = true;
                return;
            }
            Page::None | Page::Gone => return,
        };
        if child.applied == wanted {
            return;
        }
        if let Some(data) = Data::from_json(&wanted.to_json().to_string()) {
            child.source.update(&data);
            child.applied = wanted;
        }
    }

    /// Closes the page.
    pub fn close(&self) {
        let mut page = self.lock();
        if let Page::Making { unwanted, .. } = &mut *page {
            *unwanted = true;
        } else if page.child().is_some() {
            self.release(std::mem::replace(&mut *page, Page::None), page);
        }
    }

    /// Closes the page; it is never opened again.
    pub fn close_for_good(&self) {
        let mut page = self.lock();
        self.release(std::mem::replace(&mut *page, Page::Gone), page);
    }

    fn release(&self, old: Page, lock: MutexGuard<Page>) {
        drop(lock);
        if let Page::Shown(child) = old {
            // SAFETY: both sources are alive; the child was added with `add_active_child`.
            unsafe { sys::obs_source_remove_active_child(self.parent.raw(), child.source.raw()) };
        }
    }

    /// Draws the page into the scene. Returns whether there is one. In `video_render`.
    pub fn render(&self) -> bool {
        let page = self.lock();
        let Some(child) = page.child() else { return false };
        // The scene tells the chat source whether its texture coordinates are pixel-centred; the
        // browser reads that flag from itself to skip an extra texture copy. libobs only offers
        // a setter in some builds, so this is best effort.
        if let Some(set_centered) = sys::late::get().set_texcoords_centered {
            // SAFETY: both sources are alive; the prototype matches libobs.
            unsafe { set_centered(child.source.raw(), sys::obs_source_get_texcoords_centered(self.parent.raw())) };
        }
        // SAFETY: called from the `video_render` of the chat source.
        unsafe { sys::obs_source_video_render(child.source.raw()) };
        true
    }

    pub fn enum_children(&self, callback: sys::obs_source_enum_proc_t, param: *mut c_void) {
        let page = self.lock();
        if let (Some(callback), Some(child)) = (callback, page.child()) {
            // SAFETY: libobs' own callback and parameter; both sources are alive, and the lock
            // keeps the browser from being released during the call.
            unsafe { callback(self.parent.raw(), child.source.raw(), param) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_gets_longer_with_every_new_browser() {
        let secs = Duration::from_secs;
        assert!(!too_long(secs(14), 0) && too_long(secs(15), 0));
        assert!(!too_long(secs(29), 1) && too_long(secs(30), 1));
        assert!(!too_long(secs(119), MAX_REMAKES) && too_long(secs(120), MAX_REMAKES));
    }

    #[test]
    fn only_one_thread_makes_the_browser() {
        let mut page = Page::<()>::None;
        assert!(page.claim());
        assert!(!page.claim(), "another thread is at it");
        let mut gone = Page::<()>::Gone;
        assert!(!gone.claim(), "a deleted source stays without");
        assert!(matches!(gone, Page::Gone) && gone.child().is_none());
    }
}
