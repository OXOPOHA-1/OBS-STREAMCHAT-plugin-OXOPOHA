//! A broadcast entered as a link.

use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use streamchat_core::model::{State, Status};
use streamchat_core::{Connector, t};
use tokio::sync::{Notify, oneshot};
use tokio::task::AbortHandle;

use crate::chat::{ChatReader, ChatSetup, EndReason};
use crate::context::{Cancel, VideoInfo, YouTube};
use crate::texts::{Line, chat_off, net_problem};

const NOT_FOUND_RECHECK: Duration = Duration::from_secs(5 * 60);
const RECHECK: Duration = Duration::from_secs(60);

/// Reads one broadcast. Connector key: `youtube:v:<video id>`.
///
/// If a channel watcher already watches the broadcast's channel, the broadcast is handed to it
/// (the channel's status then shows it, and it notices when it starts and ends).
pub struct VideoWatcher {
    yt: Arc<YouTube>,
    id: String,
    key: String,
    cancel: Cancel,
    wake: Notify,
    poller: Mutex<Option<Arc<ChatReader>>>,
    task: Mutex<Option<AbortHandle>>,
    /// Held while a status is set or dropped, so none can appear after [`Connector::stop`].
    status_gate: Mutex<()>,
}

impl VideoWatcher {
    pub(crate) fn new(yt: Arc<YouTube>, id: &str) -> Arc<VideoWatcher> {
        Arc::new(VideoWatcher {
            yt,
            id: id.to_string(),
            key: format!("youtube:v:{id}"),
            cancel: Cancel::new(),
            wake: Notify::new(),
            poller: Mutex::new(None),
            task: Mutex::new(None),
            status_gate: Mutex::new(()),
        })
    }

    fn status(&self, info: &VideoInfo, state: State, text: String, detail: String) {
        self.show(Status::new("youtube", self.channel(info), state, text).detail(detail));
    }

    /// Sets the status unless the watcher was stopped (its task may run on another thread until
    /// its next await).
    fn show(&self, status: Status) {
        let _gate = self.status_gate.lock();
        if !self.cancel.is_cancelled() {
            self.yt.svc.hub.set_status(&self.key, status);
        }
    }

    /// The channel name, or the video id while it is unknown.
    fn channel(&self, info: &VideoInfo) -> String {
        if info.author.is_empty() { self.id.clone() } else { info.author.clone() }
    }

    /// The title of the broadcast, or its short link.
    fn title(&self, info: &VideoInfo) -> String {
        if info.title.is_empty() { format!("youtu.be/{}", self.id) } else { info.title.clone() }
    }

    /// Waits `delay`, or less if asked to look again now.
    async fn pause(&self, delay: Duration) {
        tokio::select! {
            _ = tokio::time::sleep(delay) => {}
            _ = self.wake.notified() => {}
        }
    }

    async fn run(self: Arc<Self>) {
        let yt = self.yt.clone();
        loop {
            let mut info = VideoInfo::default();
            // Without a connection nothing is known about the video yet: try to read the chat anyway.
            if let Ok(found) = yt.video_info(&self.id).await {
                info = found;
                if info.channel_id.is_none() {
                    self.status(&info, State::Error, t!("YouTube.Video.NotFound"), t!("YouTube.Video.NotFoundHint"));
                    self.pause(NOT_FOUND_RECHECK).await;
                    continue;
                }
                // An ordinary video has no chat and never will: no point in retrying.
                if !info.live && !info.upcoming && !info.stream {
                    log::info!(target: "youtube", "{}: an ordinary video, not a broadcast", self.id);
                    self.status(&info, State::Error, t!("YouTube.Video.Plain"), t!("YouTube.Video.PlainHint"));
                    return;
                }
            }
            // The broadcast's channel is watched: hand the broadcast over (status, start and end are
            // handled there). Already read anyway: do not poll it twice.
            let owner = info.channel_id.as_ref().and_then(|id| yt.owners.lock().get(id).and_then(|w| w.upgrade()));
            let owner = owner.filter(|o| o.is_active());
            if let Some(owner) = &owner {
                owner.adopt_video(&self.id);
            }
            if owner.is_some() || yt.is_reading(&self.id) {
                self.status(&info, State::Ok, t!("YouTube.Video.ViaChannel"), self.title(&info));
                self.pause(RECHECK).await;
                continue;
            }
            let ended = self.read_chat(&info).await;
            let text = match ended {
                Some(EndReason::Ended) => t!("YouTube.Chat.Ended"),
                _ => t!("YouTube.Video.Unavailable"),
            };
            self.status(&info, State::Wait, text, self.title(&info));
            self.pause(RECHECK).await;
        }
    }

    /// Reads the chat until it ends by itself.
    async fn read_chat(self: &Arc<Self>, info: &VideoInfo) -> Option<EndReason> {
        let (tx, rx) = oneshot::channel();
        let tx = Mutex::new(Some(tx));
        let weak = Arc::downgrade(self);
        let publish_info = info.clone();
        let setup = ChatSetup {
            title: info.title.clone(),
            upcoming: false,
            since: 0,
            channel_label: info.author.clone(),
            on_change: Box::new(move || {
                if let Some(me) = weak.upgrade() {
                    me.publish(&publish_info);
                }
            }),
            on_end: Box::new(move |reason| {
                if let Some(tx) = tx.lock().take() {
                    let _ = tx.send(reason);
                }
            }),
        };
        let poller = ChatReader::new(self.yt.clone(), &self.id, setup);
        {
            let mut slot = self.poller.lock();
            if self.cancel.is_cancelled() {
                return None;
            }
            *slot = Some(poller.clone());
        }
        poller.start();
        self.publish(info);
        let ended = rx.await.ok();
        if let Some(p) = self.poller.lock().take() {
            p.stop();
        }
        ended
    }

    fn publish(&self, info: &VideoInfo) {
        let Some(poller) = self.poller.lock().clone() else { return };
        let s = poller.info();
        let line = match (poller.chat_off(), poller.net_error()) {
            (Some(text), _) => Some(chat_off(&text)),
            (None, Some(problem)) => Some(net_problem(&problem, self.yt.route_kind(), true)),
            (None, None) => None,
        };
        let (text, detail) = match line {
            Some(Line { text, detail }) => (text, detail.unwrap_or_default()),
            None => (s.text.clone(), String::new()),
        };
        let mut status = Status::new("youtube", self.channel(info), s.state, text).detail(detail);
        status.streams = Some(vec![s]);
        self.show(status);
    }
}

impl Connector for VideoWatcher {
    fn key(&self) -> &str {
        &self.key
    }

    fn start(self: Arc<Self>) {
        let me = self.clone();
        let task = self.yt.svc.rt.spawn(async move {
            let cancel = me.cancel.clone();
            tokio::select! {
                _ = cancel.cancelled() => {}
                _ = me.run() => {}
            }
        });
        *self.task.lock() = Some(task.abort_handle());
    }

    fn stop(&self) {
        self.cancel.cancel();
        if let Some(t) = self.task.lock().take() {
            t.abort();
        }
        if let Some(p) = self.poller.lock().take() {
            p.stop();
        }
        let _gate = self.status_gate.lock();
        self.yt.svc.hub.drop_status(&self.key);
    }

    /// Skips the current pause and looks at the broadcast again.
    fn refresh(&self) {
        self.wake.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::Kit;

    #[tokio::test(start_paused = true)]
    async fn nothing_is_published_or_started_after_stop() {
        // The watcher's task may still be between two awaits on another thread when `stop` runs.
        let kit = Kit::new();
        let yt = YouTube::new(kit.svc.clone());
        let v = yt.video("LIVEVIDEO01");
        let info = VideoInfo::default();
        v.status(&info, State::Wait, "…".into(), String::new());
        assert!(kit.svc.hub.status(&v.key).is_some());
        v.stop();
        assert!(kit.svc.hub.status(&v.key).is_none());
        v.status(&info, State::Wait, "…".into(), String::new());
        assert!(kit.svc.hub.status(&v.key).is_none(), "no status reappears after stop");
        assert_eq!(v.read_chat(&info).await, None, "no reader starts after stop");
        assert!(v.poller.lock().is_none());
        assert!(!yt.is_reading("LIVEVIDEO01"));
    }
}
