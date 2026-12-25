//! The anonymous chat connection: one WebSocket to Twitch's IRC server per watched channel,
//! kept alive and reconnected for as long as the connector runs.
//!
//! Lines are understood by [`crate::interpret`]; this module only moves bytes, keeps time and
//! turns the results into hub calls and statuses.
//!
//! Timing, in short: our own `PING` every minute; a connection that has produced nothing for
//! 90 seconds (the server's `PONG` counts) is considered dead and replaced. Between attempts the
//! wait starts at one second and doubles up to 30 seconds. It starts over once a connection
//! lived for more than a minute.

use std::hash::{BuildHasher, Hasher};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use streamchat_core::net::{WsConn, WsEvent};
use streamchat_core::{Connector, Platform, Services, State, Status, t};
use tokio::sync::Notify;
use tokio::sync::mpsc::error::TrySendError;
use tokio::task::JoinHandle;
use tokio::time::{Instant, interval_at, sleep, sleep_until};

use crate::gifts::CommunityGifts;
use crate::interpret::{Context, Event, interpret};
use crate::irc::{LineBuffer, Tags, parse_line};
use crate::rooms::RoomDirectory;
use crate::shared::Aliases;

const URL: &str = "wss://irc-ws.chat.twitch.tv:443";
/// The password Twitch accepts from anonymous `justinfan` users; it is not a secret.
const ANONYMOUS_PASS: &str = "SCHMOOPIIE";

const PING_EVERY: Duration = Duration::from_secs(60);
const DEAD_AFTER: Duration = Duration::from_secs(90);
const WATCHDOG_EVERY: Duration = Duration::from_secs(15);
/// Twitch stays silent when asked to join a channel that does not exist.
const JOIN_WITHIN: Duration = Duration::from_secs(10);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);

const FIRST_DELAY: Duration = Duration::from_secs(1);
const MAX_DELAY: Duration = Duration::from_secs(30);
/// A connection that lived longer than this was healthy: the back-off starts over.
const HEALTHY_AFTER: Duration = Duration::from_secs(60);

/// A connector for one Twitch channel's chat. Read-only and anonymous: no account, no tokens.
pub struct TwitchChat {
    channel: String,
    key: String,
    services: Services,
    /// Names and pictures of the partner channels of a shared chat session.
    rooms: RoomDirectory,
    run: Mutex<Run>,
    /// Cuts a back-off wait short.
    wake: Notify,
}

#[derive(Default)]
struct Run {
    started: bool,
    stopped: bool,
    task: Option<JoinHandle<()>>,
}

/// What survives from one connection to the next.
#[derive(Default)]
struct Session {
    /// Key of the channel's third-party emotes, known after the first `ROOMSTATE`.
    emote_key: Option<String>,
    /// Which id each copy of a shared chat message was shown under, for deletions.
    aliases: Aliases,
    /// Gifts to many viewers that were announced; their single notices are not shown.
    gifts: CommunityGifts,
}

/// State of the connection being served.
struct Link {
    last_rx: Instant,
    lines: LineBuffer,
    joined: bool,
    refused: bool,
    join_deadline: Option<Instant>,
}

enum Ended {
    /// The WebSocket could not be opened.
    NotOpened,
    /// It was open and has been closed, by either side.
    Closed,
}

impl TwitchChat {
    /// `channel` is a login as returned by [`crate::normalize_channel`].
    pub fn new(channel: &str, services: Services) -> Arc<TwitchChat> {
        let channel = channel.to_lowercase();
        Arc::new(TwitchChat {
            key: format!("twitch:{channel}"),
            channel,
            rooms: RoomDirectory::new(&services),
            services,
            run: Mutex::new(Run::default()),
            wake: Notify::new(),
        })
    }

    /// The channel login this connector watches.
    pub fn channel(&self) -> &str {
        &self.channel
    }

    /// Shows a status, unless the connector has been stopped: a late call must not bring a
    /// status back after `stop` removed it.
    fn publish(&self, state: State, text: String, detail: Option<String>) {
        let run = self.run.lock();
        if run.stopped {
            return;
        }
        let mut status = Status::new("twitch", self.channel.as_str(), state, text);
        if let Some(detail) = detail {
            status = status.detail(detail);
        }
        self.services.hub.set_status(&self.key, status);
    }

    async fn run_loop(self: Arc<Self>) {
        let mut session = Session::default();
        let mut delay = FIRST_DELAY;
        loop {
            let began = Instant::now();
            let ended = self.connect_once(&mut session).await;
            if began.elapsed() > HEALTHY_AFTER {
                delay = FIRST_DELAY;
            }
            let waiting = t!("Twitch.Status.Reconnecting", seconds = delay.as_secs());
            match ended {
                Ended::NotOpened => self.publish(State::Error, t!("Twitch.Status.ConnectFailed"), Some(waiting)),
                Ended::Closed => self.publish(State::Connecting, waiting, None),
            }
            self.pause(delay).await;
            delay = (delay * 2).min(MAX_DELAY);
        }
    }

    /// Waits, unless `refresh` asks to stop waiting.
    async fn pause(&self, delay: Duration) {
        let woken = self.wake.notified();
        tokio::pin!(woken);
        woken.as_mut().enable();
        tokio::select! {
            () = sleep(delay) => {}
            () = &mut woken => {}
        }
    }

    /// One connection, from the handshake to its end.
    async fn connect_once(&self, session: &mut Session) -> Ended {
        let mut conn = match self.services.ws.connect(URL, &[], HANDSHAKE_TIMEOUT).await {
            Ok(conn) => conn,
            Err(e) => {
                log::warn!(target: "twitch", "{}: could not connect: {e}", self.channel);
                return Ended::NotOpened;
            }
        };
        for line in greeting(&self.channel, random_digits()) {
            if !conn.send(line).await {
                return Ended::Closed;
            }
        }
        let now = Instant::now();
        let mut link = Link {
            last_rx: now,
            lines: LineBuffer::default(),
            joined: false,
            refused: false,
            join_deadline: Some(now + JOIN_WITHIN),
        };
        let mut ping = interval_at(now + PING_EVERY, PING_EVERY);
        let mut watchdog = interval_at(now + WATCHDOG_EVERY, WATCHDOG_EVERY);
        loop {
            tokio::select! {
                event = conn.next() => match event {
                    WsEvent::Text(frame) => {
                        link.last_rx = Instant::now();
                        if !self.on_frame(&frame, &mut link, session, &conn) {
                            return Ended::Closed;
                        }
                    }
                    WsEvent::Closed(why) => {
                        log::debug!(target: "twitch", "{}: connection closed {why}", self.channel);
                        return Ended::Closed;
                    }
                },
                _ = ping.tick() => {
                    if !self.send_now(&conn, "PING :keepalive".to_string()) {
                        return Ended::Closed;
                    }
                }
                _ = watchdog.tick() => {
                    if link.last_rx.elapsed() >= DEAD_AFTER {
                        log::warn!(target: "twitch", "{}: {} s without data, reconnecting", self.channel, DEAD_AFTER.as_secs());
                        return Ended::Closed;
                    }
                }
                () = sleep_until(link.join_deadline.unwrap_or(now)), if link.join_deadline.is_some() => {
                    link.join_deadline = None;
                    if !link.joined && !link.refused {
                        log::warn!(target: "twitch", "{}: Twitch did not confirm joining the channel", self.channel);
                        self.publish(State::Error, t!("Twitch.Status.ChannelNotFound"), Some(t!("Twitch.Status.ChannelNotFoundHint")));
                    }
                }
            }
        }
    }

    /// Queues a line without waiting; `false` when the connection is gone.
    ///
    /// Waiting for room in the send queue would also stop the silence check: a link that went
    /// dead with a full queue would then hang for good instead of being replaced. A line that does
    /// not fit is dropped; if the link really is dead, the silence check ends it.
    fn send_now(&self, conn: &WsConn, line: String) -> bool {
        match conn.outgoing.try_send(line) {
            Ok(()) => true,
            Err(TrySendError::Full(line)) => {
                log::debug!(target: "twitch", "{}: send queue full, dropped {line:?}", self.channel);
                true
            }
            Err(TrySendError::Closed(_)) => false,
        }
    }

    /// Handles one WebSocket frame; `false` when the connection must be closed.
    fn on_frame(&self, frame: &str, link: &mut Link, session: &mut Session, conn: &WsConn) -> bool {
        self.services.raw("twitch", || frame.to_string());
        for text in link.lines.push(frame) {
            let line = parse_line(&text);
            let cx = Context {
                channel: &self.channel,
                emotes: self.services.emotes.as_ref(),
                emote_key: session.emote_key.as_deref(),
            };
            if line.command == "USERNOTICE" && session.gifts.is_share(&line.tags) {
                continue;
            }
            let Some(event) = interpret(&line, &cx) else { continue };
            match self.shared_chat(event, &line.tags, session) {
                Event::Ping(token) => {
                    if !self.send_now(conn, format!("PONG :{token}")) {
                        return false;
                    }
                }
                Event::Reconnect => return false,
                other => self.apply(other, link, session),
            }
        }
        true
    }

    /// Applies what the line alone does not tell: the channel a message was read in, and what a
    /// shared chat session adds. Remembers the ids of the room's copies, points
    /// deletions at the id a message was shown under and adds the partner channel's name and
    /// picture to its messages, as far as they are known by now (a message never waits for them).
    fn shared_chat(&self, event: Event, tags: &Tags, session: &mut Session) -> Event {
        match event {
            Event::Chat(mut message) => {
                message.source = self.key.clone();
                session.aliases.learn(tags);
                if let Some(via) = message.via.as_mut()
                    && let Some(info) = self.rooms.lookup(&via.room)
                {
                    via.name = info.name;
                    via.avatar = info.avatar;
                }
                Event::Chat(message)
            }
            Event::Remove { selector, reason } => Event::Remove { selector: session.aliases.resolve(selector), reason },
            other => other,
        }
    }

    /// Carries out an event that touches the hub or the connection's own state.
    fn apply(&self, event: Event, link: &mut Link, session: &mut Session) {
        let hub = &self.services.hub;
        match event {
            Event::Joined => {
                link.joined = true;
                self.publish(State::Ok, t!("Twitch.Status.Connected"), Some(format!("twitch.tv/{}", self.channel)));
            }
            Event::RoomState { room_id } => {
                // Asked on every room update, also after a reconnect: a set that failed to load
                // earlier gets another chance, a loaded one costs nothing.
                session.emote_key = Some(self.services.emotes.load_twitch_channel(&room_id));
            }
            Event::ChannelRefused => {
                link.refused = true;
                self.publish(State::Error, t!("Twitch.Status.ChannelRefused"), None);
            }
            Event::Chat(message) => hub.push(*message),
            Event::Remove { selector, reason } => hub.remove(&selector, reason),
            Event::Clear => hub.clear(Platform::Twitch, &self.channel),
            Event::Ping(_) | Event::Reconnect => {}
        }
    }
}

impl Connector for TwitchChat {
    fn key(&self) -> &str {
        &self.key
    }

    fn start(self: Arc<Self>) {
        {
            let mut run = self.run.lock();
            if run.started || run.stopped {
                return;
            }
            run.started = true;
        }
        self.publish(State::Connecting, t!("Twitch.Status.Connecting"), None);
        let task = self.services.rt.spawn(Arc::clone(&self).run_loop());
        let mut run = self.run.lock();
        if run.stopped {
            task.abort();
        } else {
            run.task = Some(task);
        }
    }

    fn stop(&self) {
        let mut run = self.run.lock();
        run.stopped = true;
        if let Some(task) = run.task.take() {
            task.abort();
        }
        self.rooms.shutdown();
        self.services.hub.drop_status(&self.key);
    }

    /// Ends a back-off wait early. A working connection is left alone.
    fn refresh(&self) {
        self.wake.notify_waiters();
    }
}

/// The lines sent right after the WebSocket opens, in order: ask for tags and commands, log in
/// anonymously, join.
fn greeting(channel: &str, digits: u32) -> [String; 4] {
    [
        "CAP REQ :twitch.tv/tags twitch.tv/commands".to_string(),
        format!("PASS {ANONYMOUS_PASS}"),
        format!("NICK justinfan{digits}"),
        format!("JOIN #{channel}"),
    ]
}

/// A random number of five digits, `10000..=89999`, for the anonymous nickname.
fn random_digits() -> u32 {
    let noise = std::collections::hash_map::RandomState::new().build_hasher().finish();
    10_000 + (noise % 80_000) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn greeting_is_in_protocol_order() {
        let lines = greeting("somechan", 12345);
        assert_eq!(
            lines,
            ["CAP REQ :twitch.tv/tags twitch.tv/commands", "PASS SCHMOOPIIE", "NICK justinfan12345", "JOIN #somechan",]
        );
    }

    #[test]
    fn nicknames_have_five_digits() {
        for _ in 0..200 {
            assert!((10_000..=89_999).contains(&random_digits()));
        }
    }
}
