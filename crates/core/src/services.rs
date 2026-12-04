//! What a platform connector gets to work with, and what it must look like to the rest of the app.

use std::sync::Arc;

use tokio::runtime::Handle;

use crate::clock::Clock;
use crate::hub::Hub;
use crate::model::Part;
use crate::net::{Http, RouteWatch, WsDial};
use crate::store::Store;

/// Third-party and channel emotes (7TV, BTTV, FFZ, YouTube custom emoji).
pub trait EmoteBook: Send + Sync + 'static {
    /// Replaces emote codes inside text parts. `channel` is the key given to `load_*_channel`.
    fn apply(&self, parts: Vec<Part>, channel: Option<&str>) -> Vec<Part>;
    /// The same for YouTube messages (only the sets enabled for YouTube).
    fn apply_youtube(&self, parts: Vec<Part>) -> Vec<Part>;
    /// Replaces `:shortcode:` text written by viewers with YouTube custom emoji learned so far.
    fn apply_youtube_shortcodes(&self, parts: Vec<Part>) -> Vec<Part>;
    /// Remembers a YouTube custom emoji seen in a message.
    fn learn_youtube(&self, shortcode: &str, url: &str);
    /// Starts loading (and keeps fresh) the emotes of a Twitch channel; returns its key.
    fn load_twitch_channel(&self, room_id: &str) -> String;
    /// The same for a Kick channel, by the broadcaster's user id.
    fn load_kick_channel(&self, user_id: &str) -> String;
    /// A Kick channel is no longer watched.
    fn drop_kick_channel(&self, user_id: &str);
}

/// An [`EmoteBook`] that knows no emotes.
pub struct NoEmotes;

impl EmoteBook for NoEmotes {
    fn apply(&self, parts: Vec<Part>, _: Option<&str>) -> Vec<Part> {
        parts
    }
    fn apply_youtube(&self, parts: Vec<Part>) -> Vec<Part> {
        parts
    }
    fn apply_youtube_shortcodes(&self, parts: Vec<Part>) -> Vec<Part> {
        parts
    }
    fn learn_youtube(&self, _: &str, _: &str) {}
    fn load_twitch_channel(&self, room_id: &str) -> String {
        format!("twitch:{room_id}")
    }
    fn load_kick_channel(&self, user_id: &str) -> String {
        format!("kick:{user_id}")
    }
    fn drop_kick_channel(&self, _: &str) {}
}

/// Downloads images ahead of time so they are ready when a page asks for them.
pub trait Prefetch: Send + Sync + 'static {
    /// `urgent` images belong to a message that is about to be shown.
    fn prefetch(&self, urls: Vec<String>, urgent: bool);
}

pub struct NoPrefetch;

impl Prefetch for NoPrefetch {
    fn prefetch(&self, _: Vec<String>, _: bool) {}
}

/// Optional capture of raw platform events for bug reports ("record events for the developer").
pub trait RawLog: Send + Sync + 'static {
    fn enabled(&self) -> bool;
    /// One raw event. Called only when [`RawLog::enabled`] is true.
    fn record(&self, source: &str, payload: &str);
}

pub struct NoRawLog;

impl RawLog for NoRawLog {
    fn enabled(&self) -> bool {
        false
    }
    fn record(&self, _: &str, _: &str) {}
}

/// Everything a connector may use. Cheap to clone.
#[derive(Clone)]
pub struct Services {
    pub hub: Arc<Hub>,
    pub http: Arc<dyn Http>,
    pub ws: Arc<dyn WsDial>,
    pub emotes: Arc<dyn EmoteBook>,
    pub pics: Arc<dyn Prefetch>,
    pub store: Arc<dyn Store>,
    pub clock: Arc<dyn Clock>,
    pub route: Arc<dyn RouteWatch>,
    pub rawlog: Arc<dyn RawLog>,
    /// The runtime connectors spawn their tasks on.
    pub rt: Handle,
}

impl Services {
    /// Records a raw platform event if capture is on (the payload is built only then).
    pub fn raw(&self, source: &str, payload: impl FnOnce() -> String) {
        if self.rawlog.enabled() {
            self.rawlog.record(source, &payload());
        }
    }
}

/// One watched channel (or broadcast) of one platform.
///
/// A connector reports what it is doing through `hub.set_status(key, …)` and delivers chat through
/// `hub.push`. `stop` must leave nothing behind: tasks ended, status dropped.
pub trait Connector: Send + Sync + 'static {
    /// Stable identity: saving the settings keeps a running connector whose key did not change.
    fn key(&self) -> &str;
    /// Starts working. Called once.
    fn start(self: Arc<Self>);
    /// Stops for good.
    fn stop(&self);
    /// "Find the stream now": skip any waiting and check or reconnect immediately.
    fn refresh(&self);
}
