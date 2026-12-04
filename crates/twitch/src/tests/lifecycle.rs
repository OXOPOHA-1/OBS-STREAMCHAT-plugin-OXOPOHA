//! The connection against a scripted server, on tokio's paused clock: every wait of the real
//! connector (keep-alive, silence detection, back-off) is stepped through second by second.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use parking_lot::Mutex;
use streamchat_core::clock::ManualClock;
use streamchat_core::net::{BoxFuture, Http, NetError, NoRoute, Request, Response, WsConn, WsDial, WsEvent};
use streamchat_core::services::{EmoteBook, NoPrefetch, RawLog};
use streamchat_core::store::MemStore;
use streamchat_core::{Connector, Hub, Part, Services, State, Status};
use tokio::sync::mpsc;
use tokio::time::Instant;

use super::russian;
use crate::TwitchChat;

const KEY: &str = "twitch:somechan";

/// The server's end of one connection.
struct Server {
    to_client: mpsc::Sender<WsEvent>,
    from_client: mpsc::Receiver<String>,
}

impl Server {
    async fn say(&self, text: &str) {
        self.to_client.send(WsEvent::Text(text.to_string())).await.unwrap();
        settle().await;
    }

    async fn hang_up(&self, why: &str) {
        self.to_client.send(WsEvent::Closed(why.to_string())).await.unwrap();
        settle().await;
    }

    /// Everything the client has sent so far.
    fn received(&mut self) -> Vec<String> {
        std::iter::from_fn(|| self.from_client.try_recv().ok()).collect()
    }
}

/// A WebSocket dialer that hands every connection the connector opens to the test.
struct Dial {
    servers: mpsc::UnboundedSender<Server>,
    urls: Mutex<Vec<String>>,
    /// The first this-many attempts fail.
    failures: AtomicUsize,
    /// How many client lines fit in a connection's send queue.
    queue: AtomicUsize,
}

impl WsDial for Dial {
    fn connect<'a>(
        &'a self,
        url: &'a str,
        _headers: &'a [(String, String)],
        _timeout: Duration,
    ) -> BoxFuture<'a, Result<WsConn, NetError>> {
        Box::pin(async move {
            self.urls.lock().push(url.to_string());
            if self.failures.load(Ordering::SeqCst) > 0 {
                self.failures.fetch_sub(1, Ordering::SeqCst);
                return Err(NetError::Connect("refused".into()));
            }
            let (to_client, incoming) = mpsc::channel(64);
            let (outgoing, from_client) = mpsc::channel(self.queue.load(Ordering::SeqCst));
            let _ = self.servers.send(Server { to_client, from_client });
            Ok(WsConn { incoming, outgoing })
        })
    }
}

struct Offline;

impl Http for Offline {
    fn send(&self, _: Request) -> BoxFuture<'_, Result<Response, NetError>> {
        Box::pin(async { Err(NetError::Connect("offline".into())) })
    }
}

/// Remembers which channels were asked for emotes and tags the parts it is given.
#[derive(Default)]
struct Book {
    loaded: Mutex<Vec<String>>,
    applied: Mutex<Vec<Option<String>>>,
}

impl EmoteBook for Book {
    fn apply(&self, parts: Vec<Part>, channel: Option<&str>) -> Vec<Part> {
        self.applied.lock().push(channel.map(str::to_string));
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
        self.loaded.lock().push(room_id.to_string());
        format!("twitch:{room_id}")
    }
    fn load_kick_channel(&self, user_id: &str) -> String {
        format!("kick:{user_id}")
    }
    fn drop_kick_channel(&self, _: &str) {}
}

#[derive(Default)]
struct Raw(Mutex<Vec<(String, String)>>);

impl RawLog for Raw {
    fn enabled(&self) -> bool {
        true
    }
    fn record(&self, source: &str, payload: &str) {
        self.0.lock().push((source.to_string(), payload.to_string()));
    }
}

struct Rig {
    chat: Arc<TwitchChat>,
    hub: Arc<Hub>,
    dial: Arc<Dial>,
    servers: mpsc::UnboundedReceiver<Server>,
    book: Arc<Book>,
    raw: Arc<Raw>,
}

impl Rig {
    fn new(failures: usize) -> Rig {
        russian();
        let clock = ManualClock::new(1_000_000);
        let rt = tokio::runtime::Handle::current();
        let hub = Hub::new(rt.clone(), clock.clone());
        let (tx, servers) = mpsc::unbounded_channel();
        let dial = Arc::new(Dial {
            servers: tx,
            urls: Mutex::new(Vec::new()),
            failures: AtomicUsize::new(failures),
            queue: AtomicUsize::new(64),
        });
        let book = Arc::new(Book::default());
        let raw = Arc::new(Raw::default());
        let services = Services {
            hub: hub.clone(),
            http: Arc::new(Offline),
            ws: dial.clone(),
            emotes: book.clone(),
            pics: Arc::new(NoPrefetch),
            store: Arc::new(MemStore::new()),
            clock,
            route: Arc::new(NoRoute),
            rawlog: raw.clone(),
            rt,
        };
        Rig { chat: TwitchChat::new("SomeChan", services), hub, dial, servers, book, raw }
    }

    fn status(&self) -> Option<Status> {
        self.hub.status(KEY)
    }

    fn status_line(&self) -> String {
        self.status()
            .map(|s| format!("{:?} {} / {}", s.state, s.text, s.detail.unwrap_or_default()))
            .unwrap_or_default()
    }

    /// The next connection the connector opens; waits at most `secs` of (virtual) time.
    async fn accept(&mut self, secs: u64) -> Option<Server> {
        tokio::time::timeout(Duration::from_secs(secs), self.servers.recv()).await.ok().flatten()
    }
}

/// Lets every ready task run.
async fn settle() {
    for _ in 0..16 {
        tokio::task::yield_now().await;
    }
}

/// Moves the clock forward second by second, letting the tasks react in between.
async fn elapse(secs: u64) {
    for _ in 0..secs {
        tokio::time::advance(Duration::from_secs(1)).await;
        settle().await;
    }
}

const GREETING: [&str; 4] =
    ["CAP REQ :twitch.tv/tags twitch.tv/commands", "PASS SCHMOOPIIE", "NICK justinfan", "JOIN #somechan"];

fn assert_greeting(lines: &[String]) {
    assert_eq!(lines.len(), 4, "{lines:?}");
    for (line, want) in lines.iter().zip(GREETING) {
        assert!(line.starts_with(want), "{line} vs {want}");
    }
    let digits = &lines[2]["NICK justinfan".len()..];
    assert_eq!(digits.len(), 5, "{digits}");
    assert!(digits.parse::<u32>().is_ok_and(|n| (10_000..90_000).contains(&n)));
}

const JOIN: &str = ":justinfan12345!justinfan12345@justinfan12345.tmi.twitch.tv JOIN #somechan\r\n";

#[tokio::test(start_paused = true)]
async fn lifecycle_connect_keepalive_silence_backoff_refresh_stop() {
    let mut rig = Rig::new(0);
    assert_eq!(rig.chat.key(), KEY);
    assert_eq!(rig.chat.channel(), "somechan");
    assert!(rig.status().is_none());

    // Start: the status shows at once, the socket is opened, the greeting goes out in order.
    rig.chat.clone().start();
    assert_eq!(rig.status_line(), "Connecting Подключаюсь… / ");
    let mut s1 = rig.accept(5).await.expect("first connection");
    settle().await;
    assert_eq!(*rig.dial.urls.lock(), ["wss://irc-ws.chat.twitch.tv:443"]);
    assert_greeting(&s1.received());

    // JOIN confirms the channel; chat arrives in pieces; PING is answered.
    s1.say(JOIN).await;
    assert_eq!(rig.status_line(), "Ok Подключено / twitch.tv/somechan");
    s1.say(":tmi.twitch.tv PING :tmi.twitch.tv\r\n").await;
    assert_eq!(s1.received(), ["PONG :tmi.twitch.tv"]);
    s1.say("@room-id=12826;slow=0 :tmi.twitch.tv ROOMSTATE #somechan\r\n").await;
    assert_eq!(*rig.book.loaded.lock(), ["12826"]);
    s1.say("@id=m1;display-name=Viewer;user-id=7;emotes=25:6-10 :viewer!viewer@viewer.tmi.twitch.tv PRI").await;
    assert!(rig.hub.history().is_empty());
    s1.say("VMSG #somechan :hello Kappa\r\n").await;
    let history = rig.hub.history();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].id, "tw:m1");
    assert_eq!(history[0].channel, "somechan");
    assert_eq!(history[0].plain_text(), "hello Kappa");
    assert_eq!(*rig.book.applied.lock(), [Some("twitch:12826".to_string())]);
    assert!(rig.raw.0.lock().iter().all(|(source, _)| source == "twitch"));
    // Raw capture sees frames as they arrive, here the message in two pieces.
    let raw: String = rig.raw.0.lock().iter().map(|(_, payload)| payload.as_str()).collect();
    assert!(raw.contains("PRIVMSG #somechan :hello Kappa"));

    // Moderation reaches the hub.
    s1.say("@target-msg-id=m1 :tmi.twitch.tv CLEARMSG #somechan :hello Kappa\r\n").await;
    assert!(rig.hub.history().is_empty());

    // Our own keep-alive goes out after a minute of quiet; the answer keeps the link alive.
    elapse(59).await;
    assert!(s1.received().is_empty());
    elapse(1).await;
    assert_eq!(s1.received(), ["PING :keepalive"]);
    elapse(1).await;
    s1.say(":tmi.twitch.tv PONG tmi.twitch.tv :keepalive\r\n").await; // heard at t = 61 s

    // Silence: dead 90 s after the last frame, noticed by the 15 s check, i.e. at t = 165 s.
    elapse(103).await; // t = 164 s
    assert_eq!(rig.status_line(), "Ok Подключено / twitch.tv/somechan");
    elapse(1).await; // t = 165 s
    assert_eq!(rig.status_line(), "Connecting Переподключение через 1 с… / ");
    // The old socket was dropped.
    assert!(s1.received().iter().all(|l| l == "PING :keepalive"));
    assert!(s1.from_client.recv().await.is_none());

    // The first wait is one second, and, the connection having lived long, it was reset to one.
    let mut s2 = rig.accept(5).await.expect("second connection");
    settle().await;
    assert_greeting(&s2.received());
    // RECONNECT: the connection ends at once, the next wait is two seconds (the back-off grew).
    s2.say(":tmi.twitch.tv RECONNECT\r\n").await;
    assert_eq!(rig.status_line(), "Connecting Переподключение через 2 с… / ");
    elapse(1).await;
    assert!(rig.servers.try_recv().is_err());
    elapse(1).await;
    let s3 = rig.accept(5).await.expect("third connection");

    // A connection that lived more than a minute resets the wait to one second.
    elapse(61).await;
    s3.hang_up("peer went away").await;
    assert_eq!(rig.status_line(), "Connecting Переподключение через 1 с… / ");
    elapse(1).await;
    let s4 = rig.accept(5).await.expect("fourth connection");

    // A short one does not: two seconds now (1 doubled), and refresh() cuts the wait short.
    s4.hang_up("rejected").await;
    assert_eq!(rig.status_line(), "Connecting Переподключение через 2 с… / ");
    let before = Instant::now();
    rig.chat.refresh();
    let mut s5 = rig.accept(5).await.expect("fifth connection, at once");
    assert!(before.elapsed() < Duration::from_secs(1), "waited {:?}", before.elapsed());
    settle().await;
    assert_greeting(&s5.received());
    s5.say(JOIN).await;
    assert_eq!(rig.status_line(), "Ok Подключено / twitch.tv/somechan");
    // Refreshing a healthy connection does nothing.
    rig.chat.refresh();
    settle().await;
    assert!(rig.servers.try_recv().is_err());
    assert_eq!(rig.status_line(), "Ok Подключено / twitch.tv/somechan");

    // The room id survives reconnects: emotes are applied with the channel key at once.
    s5.say("@id=m2;display-name=Viewer :viewer!viewer@viewer.tmi.twitch.tv PRIVMSG #somechan :hi\r\n").await;
    assert_eq!(rig.book.applied.lock().last(), Some(&Some("twitch:12826".to_string())));

    // stop(): the status is gone, the socket is closed, nothing comes back.
    rig.chat.stop();
    assert!(rig.status().is_none());
    settle().await;
    assert!(s5.from_client.recv().await.is_none());
    elapse(120).await;
    assert!(rig.servers.try_recv().is_err());
    assert!(rig.status().is_none());
    assert_eq!(rig.dial.urls.lock().len(), 5);
}

#[tokio::test(start_paused = true)]
async fn channel_that_does_not_exist_is_reported_and_corrected_by_a_late_join() {
    let mut rig = Rig::new(0);
    rig.chat.clone().start();
    let s = rig.accept(5).await.unwrap();
    settle().await;
    elapse(9).await;
    assert_eq!(rig.status_line(), "Connecting Подключаюсь… / ");
    elapse(1).await;
    assert_eq!(
        rig.status_line(),
        "Error Канал не найден на Twitch / Проверьте ник — он такой же, как в адресе канала: twitch.tv/ник"
    );
    // The socket stays open; a JOIN that finally arrives corrects the status.
    s.say(JOIN).await;
    assert_eq!(rig.status_line(), "Ok Подключено / twitch.tv/somechan");
    rig.chat.stop();
}

#[tokio::test(start_paused = true)]
async fn refusal_notice_wins_over_the_join_timeout() {
    let mut rig = Rig::new(0);
    rig.chat.clone().start();
    let s = rig.accept(5).await.unwrap();
    s.say("@msg-id=msg_channel_suspended :tmi.twitch.tv NOTICE #somechan :This channel has been suspended.\r\n").await;
    assert_eq!(rig.status_line(), "Error Канал не найден или заблокирован / ");
    elapse(30).await;
    assert_eq!(rig.status_line(), "Error Канал не найден или заблокирован / ");
    rig.chat.stop();
}

#[tokio::test(start_paused = true)]
async fn failed_dials_show_an_error_and_back_off() {
    let mut rig = Rig::new(3);
    rig.chat.clone().start();
    settle().await;
    let error = "Error Не удалось подключиться к Twitch / ";
    assert_eq!(rig.status_line(), format!("{error}Переподключение через 1 с…"));
    elapse(1).await;
    assert_eq!(rig.status_line(), format!("{error}Переподключение через 2 с…"));
    elapse(2).await;
    assert_eq!(rig.status_line(), format!("{error}Переподключение через 4 с…"));
    elapse(4).await;
    // The fourth attempt connects.
    let _s = rig.accept(5).await.expect("connected after three failures");
    assert_eq!(rig.dial.urls.lock().len(), 4);
    rig.chat.stop();
    assert!(rig.status().is_none());
}

#[tokio::test(start_paused = true)]
async fn back_off_is_capped_at_thirty_seconds() {
    let rig = Rig::new(8);
    rig.chat.clone().start();
    settle().await;
    let mut waits = Vec::new();
    for _ in 0..7 {
        let detail = rig.status().and_then(|s| s.detail).unwrap_or_default();
        waits.push(detail.chars().filter(char::is_ascii_digit).collect::<String>());
        let secs: u64 = waits.last().and_then(|w| w.parse().ok()).unwrap_or(1);
        elapse(secs).await;
    }
    assert_eq!(waits, ["1", "2", "4", "8", "16", "30", "30"]);
    rig.chat.stop();
}

#[tokio::test(start_paused = true)]
async fn stop_before_start_or_during_the_first_wait_leaves_nothing() {
    let mut rig = Rig::new(0);
    rig.chat.stop();
    rig.chat.clone().start();
    settle().await;
    assert!(rig.status().is_none());
    assert!(rig.accept(5).await.is_none());

    let mut rig = Rig::new(1);
    rig.chat.clone().start();
    settle().await;
    assert_eq!(rig.status().map(|s| s.state), Some(State::Error));
    rig.chat.stop();
    elapse(10).await;
    assert!(rig.status().is_none());
    assert!(rig.accept(1).await.is_none());
    assert_eq!(rig.dial.urls.lock().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn start_is_idempotent() {
    let mut rig = Rig::new(0);
    rig.chat.clone().start();
    rig.chat.clone().start();
    let _s = rig.accept(5).await.unwrap();
    settle().await;
    assert!(rig.servers.try_recv().is_err());
    assert_eq!(rig.dial.urls.lock().len(), 1);
    rig.chat.stop();
}

#[tokio::test(start_paused = true)]
async fn a_full_send_queue_does_not_stop_the_silence_check() {
    let mut rig = Rig::new(0);
    // Room for the greeting only, and the server never reads: the link is stuck.
    rig.dial.queue.store(GREETING.len(), Ordering::SeqCst);
    rig.chat.clone().start();
    let s1 = rig.accept(5).await.expect("first connection");
    s1.say(JOIN).await; // heard at t = 0
    // The server's PING cannot be answered and our keep-alive at 60 s does not fit either;
    // neither may block the connection.
    s1.say(
        ":tmi.twitch.tv PING :tmi.twitch.tv
",
    )
    .await;
    elapse(89).await;
    assert_eq!(rig.status_line(), "Ok Подключено / twitch.tv/somechan");
    // 90 s of silence: replaced as usual.
    elapse(1).await;
    assert_eq!(rig.status_line(), "Connecting Переподключение через 1 с… / ");
    let mut s2 = rig.accept(5).await.expect("second connection");
    settle().await;
    assert_greeting(&s2.received());
    rig.chat.stop();
}
