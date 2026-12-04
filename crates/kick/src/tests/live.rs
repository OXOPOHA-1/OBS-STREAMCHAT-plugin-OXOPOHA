//! Against the real Kick: public GET requests, the public Pusher feed, and the Pusher-only
//! question of which app the chat runs on. Run on purpose:
//! `cargo test -p streamchat-kick -- --ignored live_ --nocapture` (`KICK_LIVE_SLUG` picks the
//! channel; a busy live one shows the most).

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use serde_json::Value;
use streamchat_core::Connector;
use streamchat_core::clock::{Clock, SystemClock};
use streamchat_core::hub::Hub;
use streamchat_core::model::State;
use streamchat_core::net::NoRoute;
use streamchat_core::services::{NoEmotes, NoPrefetch, RawLog, Services};
use streamchat_core::store::MemStore;
use streamchat_net::{NetClient, NetOptions};
use tokio::runtime::Handle;

use super::*;
use crate::chat::KickChat;
use crate::poll::Window;
use crate::target::KickTarget;

fn slug() -> String {
    std::env::var("KICK_LIVE_SLUG").unwrap_or_else(|_| "maddyson".into())
}

/// When each message read from the list arrived (wall clock) and when Kick says it was written, in ms.
#[derive(Default)]
struct Arrivals(Mutex<Vec<(u64, i64)>>);

impl RawLog for Arrivals {
    fn enabled(&self) -> bool {
        true
    }
    fn record(&self, _: &str, payload: &str) {
        let now = SystemClock.now_ms();
        let created = serde_json::from_str::<Value>(payload)
            .ok()
            .and_then(|m| m["created_at"].as_str().and_then(crate::js::parse_date_ms));
        if let Some(created) = created {
            self.0.lock().unwrap().push((now, created));
        }
    }
}

/// Counts the reader's "possible gap" log lines.
struct GapCounter;

static GAPS: AtomicU32 = AtomicU32::new(0);

impl log::Log for GapCounter {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.target() == "kick"
    }
    fn log(&self, r: &log::Record) {
        if r.target() == "kick" && r.args().to_string().contains("possible gap") {
            GAPS.fetch_add(1, Ordering::SeqCst);
        }
    }
    fn flush(&self) {}
}

fn services(rawlog: Arc<dyn RawLog>) -> Services {
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let net = Arc::new(NetClient::new(NetOptions::default()));
    crate::register_locales();
    Services {
        hub: Hub::new(Handle::current(), clock.clone()),
        http: net.clone(),
        ws: net,
        emotes: Arc::new(NoEmotes),
        pics: Arc::new(NoPrefetch),
        store: Arc::new(MemStore::new()),
        clock,
        route: Arc::new(NoRoute),
        rawlog,
        rt: Handle::current(),
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "talks to kick.com and Pusher"]
async fn live_kick_pusher() {
    let slug = slug();
    let services = services(Arc::new(streamchat_core::services::NoRawLog));
    let sink = Arc::new(Recorder::default());
    let chat =
        KickChat::with_sink(KickTarget { slug: slug.clone(), chatroom_id: None }, services.clone(), sink.clone());
    chat.clone().start();
    tokio::time::sleep(Duration::from_secs(20)).await;
    let st = services.hub.status(&format!("kick:{slug}"));
    chat.stop();
    assert!(services.hub.status(&format!("kick:{slug}")).is_none());
    let shown = sink.pushed();
    let events = shown.iter().filter(|m| m.event.is_some()).count();
    eprintln!(
        "{slug} over Pusher: status {:?}; {} messages in 20 s ({events} events)",
        st.as_ref().map(|s| (s.state, s.text.clone(), s.detail.clone())),
        shown.len()
    );
    assert!(st.is_some_and(|s| s.state == State::Ok));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "talks to kick.com"]
async fn live_kick_poll() {
    let slug = slug();
    if log::set_logger(&GapCounter).is_ok() {
        log::set_max_level(log::LevelFilter::Debug);
    }
    let arrivals = Arc::new(Arrivals::default());
    let services = services(arrivals.clone());
    let info = crate::api::channel_info(&*services.http, &slug, SystemClock.now_ms()).await.unwrap();
    let channel_id = info.channel_id.unwrap();
    let sink = Arc::new(Recorder::default());
    let chat = KickChat::with_sink(KickTarget { slug: slug.clone(), chatroom_id: None }, services, sink.clone());
    chat.set_info_for_test(info);
    let read = tokio::time::timeout(Duration::from_secs(20), chat.read_loop(channel_id, Window::default())).await;
    assert!(read.is_err(), "the reader runs until stopped");
    let shown = sink.pushed().len();
    let mut delays: Vec<i64> = arrivals.0.lock().unwrap().iter().map(|(got, made)| *got as i64 - made).collect();
    delays.sort_unstable();
    let pick = |i: usize| delays.get(i).copied().unwrap_or(0) as f64 / 1000.0;
    eprintln!(
        "{slug} from the message list: {shown} messages in 20 s, {} possible gaps; delay after created_at \
         (s, whole-second stamps): min {:.1}, median {:.1}, max {:.1}",
        GAPS.load(Ordering::SeqCst),
        pick(0),
        pick(delays.len() / 2),
        pick(delays.len().saturating_sub(1)),
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "talks to web.kick.com"]
async fn live_kick_discovery() {
    let net = NetClient::new(NetOptions::default());
    let app = crate::realtime::ask(&net).await;
    eprintln!("Kick's chat runs on {app:?} (built in: {:?})", crate::realtime::PusherApp::builtin());
    let app = app.unwrap();
    assert!(crate::realtime::PusherApp::new(&app.key, &app.cluster).is_some());
}
