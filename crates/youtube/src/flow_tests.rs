//! The readers and watchers over time: polling, back-off, statuses, hand-overs, persistence.
//! Tokio time is paused, so minutes pass instantly.

use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::{Value, json};
use streamchat_core::Connector;
use streamchat_core::model::State;
use streamchat_core::net::NetError;

use crate::chat::{ChatReader, ChatSetup, EndReason};
use crate::context::YouTube;
use crate::input::{Target, parse_input};
use crate::testkit::{Kit, NOW, Reply};

const VID: &str = "LIVEVIDEO01";
const UC: &str = "UCfixture0001xxxxxxxxxxx";

async fn sleep(ms: u64) {
    tokio::time::sleep(Duration::from_millis(ms)).await;
}

fn body_of(req: &streamchat_core::net::Request) -> String {
    req.body.as_deref().map(String::from_utf8_lossy).unwrap_or_default().into_owned()
}

fn page(cont: &str) -> String {
    let data = json!({ "contents": { "liveChatRenderer": { "header": { "liveChatHeaderRenderer": { "viewSelector": {
        "sortFilterSubMenuRenderer": { "subMenuItems": [
            { "selected": true, "continuation": { "reloadContinuationData": { "continuation": "top-chat" } } },
            { "selected": false, "continuation": { "reloadContinuationData": { "continuation": cont } } },
        ] } } } } } } });
    format!(
        r#"<html><script>ytcfg.set({{"INNERTUBE_API_KEY":"KEY1","INNERTUBE_CLIENT_VERSION":"2.20261201.00.00"}});</script><script nonce="x">var ytInitialData = {data};</script></html>"#
    )
}

fn poll(actions: Vec<Value>, timeout_ms: Option<u64>) -> Value {
    let mut c = json!({ "continuation": "next" });
    if let Some(t) = timeout_ms {
        c["timeoutMs"] = json!(t);
    }
    json!({ "continuationContents": { "liveChatContinuation": {
        "continuations": [{ "timedContinuationData": c }], "actions": actions } } })
}

fn text_item(id: &str, at_ms: u64, text: &str) -> Value {
    json!({ "addChatItemAction": { "item": { "liveChatTextMessageRenderer": { "id": id,
        "timestampUsec": (at_ms * 1000).to_string(), "authorName": { "simpleText": "@viewer01" },
        "authorExternalChannelId": UC, "message": { "runs": [{ "text": text }] } } } } })
}

struct Reader {
    kit: Kit,
    yt: Arc<YouTube>,
    chat: Arc<ChatReader>,
    ended: Arc<Mutex<Option<EndReason>>>,
}

fn reader(since: i64) -> Reader {
    let kit = Kit::new();
    let yt = YouTube::new(kit.svc.clone());
    let ended = Arc::new(Mutex::new(None));
    let e = ended.clone();
    let setup = ChatSetup {
        title: "Стрим".into(),
        upcoming: false,
        since,
        unconfirmed: false,
        channel_label: "Канал".into(),
        source: format!("youtube:{UC}"),
        on_change: Box::new(|| {}),
        on_end: Box::new(move |r| *e.lock() = Some(r)),
    };
    let chat = ChatReader::new(yt.clone(), VID, setup);
    Reader { kit, yt, chat, ended }
}

#[tokio::test(start_paused = true)]
async fn the_chat_is_polled_every_one_to_two_seconds_with_the_scraped_client() {
    let r = reader(0);
    let http = &r.kit.http;
    http.on("/live_chat?v=", None, vec![Reply::body(200, page("all-chat"))]);
    http.on(
        "get_live_chat",
        None,
        vec![
            Reply::json(&poll(vec![text_item("OLD", NOW - 5000, "история")], Some(5000))),
            Reply::json(&poll(vec![text_item("M1", NOW + 1000, "раз")], Some(300))),
            Reply::json(&poll(vec![text_item("M2", NOW + 2000, "два")], None)),
            Reply::json(&json!({})),
        ],
    );
    let mut l = r.kit.listen();
    r.chat.start();
    assert!(r.yt.is_reading(VID));
    sleep(10_000).await;
    assert_eq!(*r.ended.lock(), Some(EndReason::Ended));
    assert!(!r.yt.is_reading(VID));
    let info = r.chat.info();
    assert_eq!((info.state, info.text.as_str()), (State::Wait, "Эфир завершён"));
    assert_eq!(l.ids(), ["yt:M1", "yt:M2"], "nothing from the history of a chat found at start");

    let (_, page_req) = http.requests("/live_chat?v=")[0].clone();
    assert_eq!(page_req.url, format!("https://www.youtube.com/live_chat?v={VID}&is_popout=1"));
    assert_eq!(page_req.timeout, Duration::from_secs(30));
    let header = |req: &streamchat_core::net::Request, name: &str| {
        req.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone())
    };
    assert_eq!(header(&page_req, "Cookie").as_deref(), Some("SOCS=CAI; CONSENT=YES+1"));
    assert_eq!(header(&page_req, "Accept-Language").as_deref(), Some("ru-RU,ru;q=0.9,en;q=0.8"));

    let polls = http.requests("get_live_chat");
    assert_eq!(polls.len(), 6, "after the answer without a next poll the chat is reloaded twice");
    assert_eq!(http.count("/live_chat?v="), 3);
    let (_, first) = &polls[0];
    assert_eq!(first.url, "https://www.youtube.com/youtubei/v1/live_chat/get_live_chat?prettyPrint=false&key=KEY1");
    assert_eq!(first.timeout, Duration::from_secs(25));
    assert_eq!(header(first, "Origin").as_deref(), Some("https://www.youtube.com"));
    assert_eq!(header(first, "Content-Type").as_deref(), Some("application/json"));
    assert_eq!(header(first, "Cookie").as_deref(), Some("SOCS=CAI; CONSENT=YES+1"));
    let body: Value = serde_json::from_slice(first.body.as_deref().unwrap()).unwrap();
    assert_eq!(body["continuation"], "all-chat", "the full chat, not Top chat");
    assert_eq!(
        body["context"]["client"],
        json!({ "clientName": "WEB", "clientVersion": "2.20261201.00.00", "hl": "ru" }),
        "the plugin's language; the region is the viewer's own"
    );
    // timeoutMs 5000 → 2 s, 300 → 1 s, none → 1.5 s.
    let gaps: Vec<u128> = polls.windows(2).map(|w| (w[1].0 - w[0].0).as_millis()).collect();
    assert_eq!(gaps, [2000, 1000, 1500, 1000, 1000]);
    let reports = r.kit.route.reports.lock().clone();
    assert_eq!(reports.len(), http.sent.lock().len(), "every request is reported to the route supervisor");
}

#[tokio::test(start_paused = true)]
async fn one_answer_without_a_next_poll_reloads_the_chat_and_reading_goes_on() {
    let r = reader(0);
    r.kit.http.on("/live_chat?v=", None, vec![Reply::body(200, page("c"))]);
    r.kit.http.on(
        "get_live_chat",
        None,
        vec![
            Reply::json(&poll(vec![], None)),
            Reply::json(&poll(vec![text_item("M1", NOW, "раз")], None)),
            Reply::json(&json!({ "responseContext": {} })),
            // The history of the reloaded chat: one item was shown, one was missed meanwhile.
            Reply::json(&poll(vec![text_item("M1", NOW, "раз"), text_item("M2", NOW + 500, "два")], None)),
            Reply::json(&poll(vec![], None)),
        ],
    );
    let mut l = r.kit.listen();
    r.chat.start();
    sleep(60_000).await;
    assert!(r.ended.lock().is_none());
    assert_eq!(r.chat.info().state, State::Ok);
    assert_eq!(l.ids(), ["yt:M1", "yt:M2"]);
    assert_eq!(r.kit.http.count("/live_chat?v="), 2);
    assert_eq!(r.kit.http.count("youtubei/v1/player"), 0);
    r.chat.stop();
}

#[tokio::test(start_paused = true)]
async fn a_chat_that_was_read_and_is_gone_ends_when_the_player_says_the_stream_is_over() {
    let r = reader(0);
    let off = json!({ "contents": { "messageRenderer": { "text": { "runs": [{ "text": "Чат отключен" }] } } } });
    r.kit.http.on(
        "/live_chat?v=",
        None,
        vec![Reply::body(200, page("c")), Reply::body(200, format!("<script>var ytInitialData = {off};</script>"))],
    );
    r.kit.http.on("get_live_chat", None, vec![Reply::json(&poll(vec![], None)), Reply::json(&json!({}))]);
    r.kit.http.on("youtubei/v1/player", None, vec![Reply::json(&not_live())]);
    r.chat.start();
    sleep(5_000).await;
    assert_eq!(*r.ended.lock(), Some(EndReason::Ended));
    assert_eq!(r.chat.info().text, "Эфир завершён", "not \"the chat is off\"");
    assert!(r.chat.chat_off().is_none());
}

#[tokio::test(start_paused = true)]
async fn a_hanging_poll_shows_slow_youtube_after_12_seconds() {
    let r = reader(0);
    r.kit.http.on("/live_chat?v=", None, vec![Reply::body(200, page("c"))]);
    r.kit.http.on("get_live_chat", None, vec![Reply::json(&poll(vec![], None)).after(Duration::from_secs(15))]);
    r.chat.start();
    sleep(11_000).await;
    assert_eq!(r.chat.info().text, "Подключено");
    sleep(2_000).await;
    let info = r.chat.info();
    assert_eq!((info.state, info.text.as_str()), (State::Error, "YouTube долго не отвечает — жду…"));
    sleep(3_000).await;
    let info = r.chat.info();
    assert_eq!((info.state, info.text.as_str()), (State::Ok, "Подключено"));
    assert!(r.chat.net_error().is_none());
    r.chat.stop();
}

#[tokio::test(start_paused = true)]
async fn back_off_grows_and_a_route_change_cuts_it_short() {
    let r = reader(0);
    r.kit.http.on("/live_chat?v=", None, vec![Reply::fail(NetError::Connect("refused".into()))]);
    r.chat.start();
    sleep(100).await;
    let info = r.chat.info();
    assert_eq!((info.state, info.text.as_str()), (State::Error, "Нет связи — переподключаюсь…"));
    assert_eq!(r.kit.http.count("/live_chat?v="), 1);
    sleep(4_800).await;
    assert_eq!(r.kit.http.count("/live_chat?v="), 1);
    sleep(200).await;
    assert_eq!(r.kit.http.count("/live_chat?v="), 2, "5 s after the first failure");
    // Now 10 s, but the route changed: at once.
    sleep(1_000).await;
    r.kit.route.switch();
    sleep(10).await;
    assert_eq!(r.kit.http.count("/live_chat?v="), 3);
    r.chat.stop();
    sleep(60_000).await;
    assert_eq!(r.kit.http.count("/live_chat?v="), 3, "nothing runs after stop");
}

#[tokio::test(start_paused = true)]
async fn four_failed_polls_reload_the_chat_page() {
    let r = reader(0);
    r.kit.http.on("/live_chat?v=", None, vec![Reply::body(200, page("c"))]);
    r.kit.http.on("get_live_chat", None, vec![Reply::fail(NetError::Connect("reset".into()))]);
    r.chat.start();
    sleep(100).await;
    assert_eq!(r.chat.info().text, "Подключено", "one failure is not worth a status");
    sleep(2_000).await;
    assert_eq!(r.chat.info().text, "Нет связи — переподключаюсь…");
    // Polls at 0, 2, 6 and 12 s; then the page again 3 s later.
    sleep(12_500).await;
    assert_eq!(r.kit.http.count("/live_chat?v="), 1);
    sleep(1_000).await;
    assert_eq!(r.kit.http.count("/live_chat?v="), 2);
    assert_eq!(r.kit.http.count("get_live_chat"), 5);
    r.chat.stop();
}

#[tokio::test(start_paused = true)]
async fn a_chat_turned_off_is_rechecked_and_closed_when_the_stream_is_over() {
    let r = reader(0);
    let off = json!({ "contents": { "messageRenderer": { "text": { "runs": [{ "text": "Чат отключен" }] } } } });
    r.kit.http.on(
        "/live_chat?v=",
        None,
        vec![Reply::body(200, format!("<script>var ytInitialData = {off};</script>"))],
    );
    r.kit.http.on(
        "youtubei/v1/player",
        None,
        vec![Reply::json(&json!({ "videoDetails": { "channelId": UC, "isLiveContent": true } }))],
    );
    r.chat.start();
    sleep(100).await;
    let info = r.chat.info();
    assert_eq!((info.state, info.text.as_str()), (State::Error, "Чат отключен"));
    assert_eq!(r.chat.chat_off().as_deref(), Some("Чат отключен"));
    sleep(89_000).await;
    assert_eq!(r.kit.http.count("/live_chat?v="), 3);
    assert!(r.ended.lock().is_none());
    sleep(1_000).await;
    assert_eq!(r.kit.http.count("youtubei/v1/player"), 1, "the player is asked every 4th time");
    assert_eq!(*r.ended.lock(), Some(EndReason::Ended));
}

fn wait_saved(kit: &Kit) -> Option<Value> {
    for _ in 0..1000 {
        if let Some(v) = kit.svc.store.load("yt-seen") {
            return Some(v);
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    None
}

#[tokio::test(start_paused = true)]
async fn the_record_of_shown_items_is_saved_soon_lazily_or_at_once() {
    let r = reader(0);
    // A message: within 2 s.
    r.chat.take(&poll(vec![text_item("A", NOW, "привет")], None), false);
    sleep(1_900).await;
    assert!(r.kit.svc.store.load("yt-seen").is_none());
    sleep(200).await;
    assert!(wait_saved(&r.kit).is_some_and(|v| v[VID]["ids"] == json!(["yt:A"])));
    r.kit.svc.store.remove("yt-seen");
    // Only "the chat is alive": within 30 s.
    r.chat.take(&poll(vec![], None), false);
    sleep(29_000).await;
    assert!(r.kit.svc.store.load("yt-seen").is_none());
    sleep(1_100).await;
    assert!(wait_saved(&r.kit).is_some());
    r.kit.svc.store.remove("yt-seen");
    // A moderator command: at once (after a crash it must not run twice).
    r.kit.svc.hub.add_push_hook(|m| m.cmd = m.plain_text().starts_with('!'));
    r.chat.take(&poll(vec![text_item("CMD", NOW, "!замена a b")], None), false);
    assert!(wait_saved(&r.kit).is_some_and(|v| v[VID]["ids"].as_array().unwrap().contains(&json!("yt:CMD"))));
}

// ---- watchers

fn script_channel(kit: &Kit, player: Vec<Value>) {
    let http = &kit.http;
    http.on(
        "navigation/resolve_url",
        Some("@marina"),
        vec![Reply::json(&json!({ "endpoint": { "browseEndpoint": { "browseId": UC } } }))],
    );
    http.on(
        "navigation/resolve_url",
        Some("/live"),
        vec![Reply::json(&json!({ "endpoint": { "watchEndpoint": { "videoId": VID } } }))],
    );
    http.on(
        "youtubei/v1/browse",
        None,
        vec![Reply::json(
            &json!({ "contents": {}, "metadata": { "channelMetadataRenderer": { "title": "Marina Ch." } } }),
        )],
    );
    http.on("youtubei/v1/player", Some(VID), player.iter().map(Reply::json).collect());
    http.on("/live_chat?v=", None, vec![Reply::body(200, page("all-chat"))]);
    http.on(
        "get_live_chat",
        None,
        vec![
            Reply::json(&poll(vec![text_item("NEW", NOW + 1000, "только что")], None)),
            Reply::json(&poll(vec![], None)),
        ],
    );
}

fn live() -> Value {
    json!({ "videoDetails": { "title": "Стрим", "author": "Marina", "channelId": UC, "isLive": true, "isLiveContent": true } })
}

fn not_live() -> Value {
    json!({ "videoDetails": { "title": "Стрим", "author": "Marina", "channelId": UC, "isLiveContent": true } })
}

/// The player's answer to an anonymous viewer it does not trust.
fn refusal() -> Value {
    json!({ "playabilityStatus": { "status": "LOGIN_REQUIRED", "reason": "Подтвердите, что вы не бот" } })
}

fn chat_page_without_a_chat() -> Reply {
    let off = json!({ "contents": { "messageRenderer": { "text": { "runs": [{ "text": "Чат недоступен" }] } } } });
    Reply::body(200, format!("<script>var ytInitialData = {off};</script>"))
}

fn channel(yt: &Arc<YouTube>, input: &str) -> Arc<dyn Connector> {
    let target = parse_input(input, false).unwrap();
    yt.connector(target)
}

#[tokio::test(start_paused = true)]
async fn a_channel_watcher_finds_the_broadcast_and_reads_its_chat() {
    let kit = Kit::new();
    script_channel(&kit, vec![live()]);
    let yt = YouTube::new(kit.svc.clone());
    let mut l = kit.listen();
    let w = channel(&yt, "@marina");
    assert_eq!(w.key(), "youtube:ch:https://www.youtube.com/@marina");
    w.clone().start();
    sleep(5_000).await;
    let st = kit.svc.hub.status(w.key()).unwrap();
    assert_eq!((st.state, st.text.as_str(), st.channel.as_str()), (State::Ok, "Подключено к эфиру", "Marina"));
    let streams = st.streams.unwrap();
    assert_eq!(streams.len(), 1);
    assert_eq!((streams[0].id.as_str(), streams[0].url.as_str()), (VID, "https://youtu.be/LIVEVIDEO01"));
    assert_eq!(
        (streams[0].state, streams[0].text.as_str(), streams[0].title.as_str()),
        (State::Ok, "Подключено", "Стрим")
    );
    let pushed = l.pushed();
    assert_eq!(pushed.len(), 1, "a broadcast that started after the watcher: its new messages are shown");
    assert_eq!(pushed[0]["channel"], "Marina");

    w.stop();
    assert!(kit.svc.hub.status(w.key()).is_none());
    assert!(!yt.is_reading(VID));
    let sent = kit.http.sent.lock().len();
    sleep(120_000).await;
    assert_eq!(kit.http.sent.lock().len(), sent, "nothing runs after stop");
}

#[tokio::test(start_paused = true)]
async fn a_channel_that_does_not_exist_is_reported_and_rechecked_rarely() {
    let kit = Kit::new();
    kit.http.on("navigation/resolve_url", None, vec![Reply::status(404)]);
    let yt = YouTube::new(kit.svc.clone());
    let w = channel(&yt, "@nobody_here");
    w.clone().start();
    sleep(1_000).await;
    let st = kit.svc.hub.status(w.key()).unwrap();
    assert_eq!((st.state, st.text.as_str()), (State::Error, "Канал не найден"));
    assert!(st.detail.unwrap().starts_with("Проверьте @ник"));
    sleep(4 * 60_000).await;
    assert_eq!(kit.http.count("resolve_url"), 1);
    sleep(60_000).await;
    assert_eq!(kit.http.count("resolve_url"), 2);
    w.stop();
}

#[tokio::test(start_paused = true)]
async fn no_answer_is_explained_by_the_route_in_use() {
    let kit = Kit::new();
    kit.http.on("navigation/resolve_url", None, vec![Reply::fail(NetError::Timeout { received: false })]);
    let yt = YouTube::new(kit.svc.clone());
    yt.set_route_kind(crate::RouteKind::Proxy);
    let w = channel(&yt, UC);
    w.clone().start();
    sleep(1_000).await;
    let st = kit.svc.hub.status(w.key()).unwrap();
    assert_eq!((st.state, st.text.as_str()), (State::Error, "Прокси не отвечает"));
    assert!(st.detail.unwrap().starts_with("Проверьте, что VPN/прокси-программа запущена"));
    // The route changed: checked again at once instead of in 20 s.
    kit.route.switch();
    sleep(10).await;
    assert_eq!(kit.http.count("resolve_url"), 2);
    w.stop();
}

#[tokio::test(start_paused = true)]
async fn a_channel_entered_twice_is_polled_once_and_a_link_to_its_broadcast_defers_to_it() {
    let kit = Kit::new();
    script_channel(&kit, vec![live()]);
    let yt = YouTube::new(kit.svc.clone());
    let by_id = channel(&yt, UC);
    let by_handle = channel(&yt, "@marina");
    by_id.clone().start();
    by_handle.clone().start();
    sleep(5_000).await;
    let shown: Vec<_> = [&by_id, &by_handle].iter().filter_map(|w| kit.svc.hub.status(w.key())).collect();
    assert_eq!(shown.len(), 1, "one status for one channel");
    assert_eq!(kit.http.count("/live_chat?v="), 1, "one chat reader");

    let video = yt.connector(parse_input(&format!("https://youtu.be/{VID}"), true).unwrap());
    assert_eq!(video.key(), format!("youtube:v:{VID}"));
    video.clone().start();
    sleep(1_000).await;
    let st = kit.svc.hub.status(video.key()).unwrap();
    assert_eq!((st.state, st.text.as_str(), st.detail.as_deref()), (State::Ok, "Читается через канал", Some("Стрим")));
    assert_eq!(kit.http.count("/live_chat?v="), 1);
    for w in [by_id, by_handle, video] {
        w.stop();
    }
    assert!(kit.svc.hub.statuses().is_empty());
}

#[tokio::test(start_paused = true)]
async fn the_other_entry_of_a_channel_takes_over_when_the_one_in_use_is_removed() {
    let kit = Kit::new();
    script_channel(&kit, vec![live()]);
    let yt = YouTube::new(kit.svc.clone());
    let (by_id, by_handle) = (channel(&yt, UC), channel(&yt, "@marina"));
    by_id.clone().start();
    sleep(1_000).await;
    by_handle.clone().start();
    sleep(60_000).await;
    assert!(kit.svc.hub.status(by_handle.key()).is_none());
    let handles = kit.http.sent.lock().iter().filter(|(_, r)| body_of(r).contains("@marina")).count();
    assert_eq!(handles, 1, "the entry that waits asks nothing");

    by_id.stop();
    sleep(3_000).await;
    let st = kit.svc.hub.status(by_handle.key()).unwrap();
    assert_eq!((st.state, st.text.as_str()), (State::Ok, "Подключено к эфиру"), "at once, not at the next check");
    assert!(yt.is_reading(VID));
    by_handle.stop();
    assert!(kit.svc.hub.statuses().is_empty());
}

#[tokio::test(start_paused = true)]
async fn messages_name_the_channel_they_were_read_in_whichever_entry_reads_them() {
    let kit = Kit::new();
    script_channel(&kit, vec![live()]);
    let sources = Arc::new(Mutex::new(Vec::new()));
    let seen = sources.clone();
    kit.svc.hub.add_push_hook(move |m| seen.lock().push(m.source.clone()));
    let yt = YouTube::new(kit.svc.clone());
    let (by_id, by_handle) = (channel(&yt, UC), channel(&yt, "@marina"));
    by_id.clone().start();
    sleep(1_000).await;
    by_handle.clone().start();
    sleep(5_000).await;
    assert_eq!(*sources.lock(), [format!("youtube:{UC}")]);
    assert_eq!(yt.sources_of(by_handle.key()), [by_handle.key().to_string(), format!("youtube:{UC}")]);
    assert_eq!(yt.sources_of("youtube:v:unknown"), ["youtube:v:unknown"]);
    by_id.stop();
    by_handle.stop();
}

#[tokio::test(start_paused = true)]
async fn refresh_looks_again_at_a_broadcast_that_was_passed_over() {
    let kit = Kit::new();
    // YouTube names the broadcast as live a little before the player does.
    script_channel(&kit, vec![not_live(), not_live(), live()]);
    let yt = YouTube::new(kit.svc.clone());
    let w = channel(&yt, UC);
    w.clone().start();
    kit.pass(26).await;
    assert_eq!(kit.http.count("youtubei/v1/player"), 1, "not asked about at every check");
    w.refresh();
    kit.pass(1).await;
    assert_eq!(kit.http.count("youtubei/v1/player"), 2);
    assert!(!yt.is_reading(VID));
    // Its channel names it as live, so it is asked about every minute even without that.
    kit.pass(50).await;
    assert!(!yt.is_reading(VID));
    kit.pass(35).await;
    assert!(yt.is_reading(VID));
    w.stop();
}

#[tokio::test(start_paused = true)]
async fn a_live_broadcast_the_player_does_not_describe_is_read_when_its_chat_works() {
    let kit = Kit::new();
    script_channel(&kit, vec![refusal()]);
    let yt = YouTube::new(kit.svc.clone());
    let mut l = kit.listen();
    let w = channel(&yt, UC);
    w.clone().start();
    sleep(5_000).await;
    let st = kit.svc.hub.status(w.key()).unwrap();
    assert_eq!((st.state, st.text.as_str()), (State::Ok, "Подключено к эфиру"));
    assert_eq!(l.ids(), ["yt:NEW"]);
    w.stop();
}

#[tokio::test(start_paused = true)]
async fn a_refusal_of_the_player_is_explained_and_tried_again_every_minute() {
    let kit = Kit::new();
    // Refused twice, then the player answers as usual.
    kit.http.on(
        "/live_chat?v=",
        None,
        vec![chat_page_without_a_chat(), chat_page_without_a_chat(), Reply::body(200, page("all-chat"))],
    );
    script_channel(&kit, vec![refusal(), refusal(), live()]);
    let yt = YouTube::new(kit.svc.clone());
    let w = channel(&yt, UC);
    w.clone().start();
    for wait in [5, 60] {
        kit.pass(wait).await;
        let st = kit.svc.hub.status(w.key()).unwrap();
        assert_eq!((st.state, st.text.as_str()), (State::Error, "YouTube не показывает этот эфир без входа в аккаунт"));
        assert!(st.detail.unwrap().contains("«Подтвердите, что вы не бот»"));
        assert_eq!(st.streams, Some(vec![]));
        assert!(!yt.is_reading(VID), "a chat of an unknown video does not wait to be turned on");
    }
    assert_eq!(kit.http.count("/live_chat?v="), 2);
    kit.pass(80).await;
    let st = kit.svc.hub.status(w.key()).unwrap();
    assert_eq!((st.state, st.text.as_str()), (State::Ok, "Подключено к эфиру"));
    w.stop();
}

#[tokio::test(start_paused = true)]
async fn a_link_the_player_refuses_says_so_and_connects_later() {
    let kit = Kit::new();
    kit.http.on("/live_chat?v=", None, vec![chat_page_without_a_chat(), Reply::body(200, page("all-chat"))]);
    script_channel(&kit, vec![refusal()]);
    let yt = YouTube::new(kit.svc.clone());
    let video = yt.connector(Target::Video(VID.into()));
    video.clone().start();
    sleep(5_000).await;
    let st = kit.svc.hub.status(video.key()).unwrap();
    assert_eq!((st.state, st.text.as_str()), (State::Error, "YouTube не показывает этот эфир без входа в аккаунт"));
    sleep(60_000).await;
    let st = kit.svc.hub.status(video.key()).unwrap();
    assert_eq!((st.state, st.text.as_str()), (State::Ok, "Подключено"));
    video.stop();
}

#[tokio::test(start_paused = true)]
async fn the_channel_of_a_link_is_asked_for_until_it_is_known() {
    let refused = || Reply::json(&refusal());
    let no_answer = || Reply::fail(NetError::Connect("reset".into()));
    for unknown in [refused(), no_answer()] {
        let kit = Kit::new();
        kit.http.on("youtubei/v1/player", Some(VID), vec![unknown.clone(), unknown, Reply::json(&live())]);
        let at = |id: &str, seconds: u64| {
            Reply::json(&poll(vec![text_item(id, NOW + 1000, "привет")], None)).after(Duration::from_secs(seconds))
        };
        // The second message comes when the player has answered, 10 + 20 s after the first question.
        kit.http.on(
            "get_live_chat",
            None,
            vec![Reply::json(&poll(vec![], None)), at("BEFORE", 20), at("AFTER", 20), Reply::json(&poll(vec![], None))],
        );
        script_channel(&kit, vec![]);
        let sources = Arc::new(Mutex::new(Vec::new()));
        let seen = sources.clone();
        kit.svc.hub.add_push_hook(move |m| seen.lock().push((m.id.clone(), m.source.clone())));
        let yt = YouTube::new(kit.svc.clone());
        let video = yt.connector(Target::Video(VID.into()));
        video.clone().start();
        kit.pass(60).await;
        let (key, channel) = (format!("youtube:v:{VID}"), format!("youtube:{UC}"));
        let expected = [("yt:BEFORE", &key), ("yt:AFTER", &channel)];
        assert_eq!(*sources.lock(), expected.map(|(id, source)| (id.to_string(), source.clone())));
        assert_eq!(yt.sources_of(video.key()), [key, channel]);
        assert_eq!(kit.http.count("youtubei/v1/player"), 3, "not asked any more");
        assert_eq!(kit.http.count("/live_chat?v="), 1, "the reading goes on undisturbed");
        let st = kit.svc.hub.status(video.key()).unwrap();
        assert_eq!((st.text.as_str(), st.channel.as_str()), ("Подключено", "Marina"));
        video.stop();
    }
}

#[tokio::test(start_paused = true)]
async fn a_link_says_read_via_the_channel_only_while_the_channel_reads_it() {
    let kit = Kit::new();
    // The channel page never names the broadcast (it is unlisted, say).
    kit.http.on("navigation/resolve_url", Some("/live"), vec![Reply::json(&json!({}))]);
    script_channel(&kit, vec![not_live(), not_live(), live()]);
    let yt = YouTube::new(kit.svc.clone());
    let status = |c: &Arc<dyn Connector>| kit.svc.hub.status(c.key()).map(|s| (s.state, s.text));
    // The channel looked at the video a moment too early and passes over it for ten minutes.
    let w = channel(&yt, &format!("https://youtu.be/{VID}"));
    w.clone().start();
    sleep(1_000).await;
    assert!(!yt.is_reading(VID));
    let video = yt.connector(Target::Video(VID.into()));
    video.clone().start();
    sleep(5_000).await;
    assert!(yt.is_reading(VID), "the player says it is live: the channel looks again");
    assert_eq!(status(&video), Some((State::Ok, "Читается через канал".into())));
    // The channel is removed: the broadcast is read here.
    w.stop();
    sleep(3_000).await;
    assert_eq!(status(&video), Some((State::Ok, "Подключено".into())));
    video.stop();
}

#[tokio::test(start_paused = true)]
async fn a_link_waits_visibly_until_the_channel_opens_the_chat() {
    let kit = Kit::new();
    kit.http.on("navigation/resolve_url", Some("/live"), vec![Reply::json(&json!({}))]);
    // The channel's own question about the video takes ten seconds.
    kit.http.on(
        "youtubei/v1/player",
        Some(VID),
        vec![Reply::json(&live()), Reply::json(&live()).after(Duration::from_secs(10))],
    );
    script_channel(&kit, vec![live()]);
    let yt = YouTube::new(kit.svc.clone());
    let w = channel(&yt, UC);
    w.clone().start();
    sleep(1_000).await;
    let video = yt.connector(Target::Video(VID.into()));
    video.clone().start();
    sleep(2_000).await;
    let st = kit.svc.hub.status(video.key()).unwrap();
    assert_eq!((st.state, st.text.as_str()), (State::Wait, "Жду, пока чат откроется через канал"));
    sleep(10_000).await;
    let st = kit.svc.hub.status(video.key()).unwrap();
    assert_eq!((st.state, st.text.as_str()), (State::Ok, "Читается через канал"));
    w.stop();
    video.stop();
}

#[tokio::test(start_paused = true)]
async fn a_link_to_a_finished_broadcast_of_a_watched_channel_says_it_is_over() {
    let kit = Kit::new();
    kit.http.on("navigation/resolve_url", Some("/live"), vec![Reply::json(&json!({}))]);
    script_channel(&kit, vec![not_live()]);
    let yt = YouTube::new(kit.svc.clone());
    let w = channel(&yt, UC);
    w.clone().start();
    sleep(1_000).await;
    let video = yt.connector(Target::Video(VID.into()));
    video.clone().start();
    sleep(5_000).await;
    let st = kit.svc.hub.status(video.key()).unwrap();
    assert_eq!((st.state, st.text.as_str()), (State::Wait, "Эфир завершён"));
    w.stop();
    video.stop();
}

#[tokio::test(start_paused = true)]
async fn the_chat_closes_when_the_player_twice_says_the_broadcast_is_over() {
    let kit = Kit::new();
    script_channel(&kit, vec![live(), not_live()]);
    let yt = YouTube::new(kit.svc.clone());
    let w = channel(&yt, UC);
    w.clone().start();
    sleep(5_000).await;
    assert_eq!(kit.svc.hub.status(w.key()).unwrap().text, "Подключено к эфиру");
    // The player is asked at 60 s (not live: once) and at 80 s (twice: closed).
    sleep(60_000).await;
    assert!(yt.is_reading(VID));
    sleep(20_000).await;
    assert!(!yt.is_reading(VID));
    let st = kit.svc.hub.status(w.key()).unwrap();
    assert_eq!((st.state, st.text.as_str()), (State::Wait, "Ждём эфир — проверяю каждые 20 с"));
    assert_eq!(st.streams, Some(vec![]));
    w.stop();
}

#[tokio::test(start_paused = true)]
async fn refresh_checks_the_channel_at_once() {
    let kit = Kit::new();
    kit.http.on(
        "navigation/resolve_url",
        None,
        vec![Reply::json(&json!({ "endpoint": { "browseEndpoint": { "browseId": UC } } }))],
    );
    kit.http.on("youtubei/v1/browse", None, vec![Reply::json(&json!({ "contents": {} }))]);
    let yt = YouTube::new(kit.svc.clone());
    let w = channel(&yt, UC);
    w.clone().start();
    sleep(1_000).await;
    let st = kit.svc.hub.status(w.key()).unwrap();
    assert_eq!((st.state, st.text.as_str()), (State::Wait, "Ждём эфир — проверяю каждые 20 с"));
    assert_eq!(kit.http.count("resolve_url"), 1);
    w.refresh();
    sleep(10).await;
    assert_eq!(kit.http.count("resolve_url"), 2);
    assert_eq!(kit.http.count("browse"), 2, "a refresh also loads the Streams tab");
    w.stop();
}

#[tokio::test(start_paused = true)]
async fn video_links_ordinary_videos_and_missing_ones() {
    let kit = Kit::new();
    kit.http.on(
        "youtubei/v1/player",
        Some("PLAINVIDEO1"),
        vec![Reply::json(&json!({ "videoDetails": { "title": "Клип", "author": "Автор", "channelId": UC } }))],
    );
    kit.http.on(
        "youtubei/v1/player",
        Some("MISSINGVID1"),
        vec![Reply::json(&json!({ "playabilityStatus": { "status": "ERROR" } }))],
    );
    let yt = YouTube::new(kit.svc.clone());
    let plain = yt.connector(Target::Video("PLAINVIDEO1".into()));
    let missing = yt.connector(Target::Video("MISSINGVID1".into()));
    plain.clone().start();
    missing.clone().start();
    sleep(1_000).await;
    let st = kit.svc.hub.status(plain.key()).unwrap();
    assert_eq!(
        (st.state, st.text.as_str(), st.channel.as_str()),
        (State::Error, "Это обычное видео, не трансляция", "Автор")
    );
    let st = kit.svc.hub.status(missing.key()).unwrap();
    assert_eq!((st.state, st.text.as_str(), st.channel.as_str()), (State::Error, "Видео не найдено", "MISSINGVID1"));
    sleep(10 * 60_000).await;
    assert_eq!(
        kit.http.count("player"),
        1 + 3,
        "an ordinary video is final; a missing one is rechecked every 5 minutes"
    );
    plain.stop();
    missing.stop();
}

#[tokio::test(start_paused = true)]
async fn a_video_link_reads_the_chat_itself_when_its_channel_is_not_watched() {
    let kit = Kit::new();
    script_channel(&kit, vec![live()]);
    let yt = YouTube::new(kit.svc.clone());
    let video = yt.connector(Target::Video(VID.into()));
    video.clone().start();
    sleep(5_000).await;
    let st = kit.svc.hub.status(video.key()).unwrap();
    assert_eq!((st.state, st.text.as_str(), st.channel.as_str()), (State::Ok, "Подключено", "Marina"));
    assert_eq!(st.streams.map(|s| s.len()), Some(1));
    assert!(yt.is_reading(VID));
    video.stop();
    assert!(!yt.is_reading(VID));
    assert!(kit.svc.hub.status(video.key()).is_none());
}

#[tokio::test(start_paused = true)]
async fn a_reader_stopped_before_it_starts_never_runs_or_counts_as_reading() {
    // An owner stopped on another thread while starting a reader calls `stop` before `start`.
    let r = reader(0);
    r.kit.http.on("/live_chat?v=", None, vec![Reply::body(200, page("c"))]);
    r.chat.stop();
    r.chat.start();
    assert!(!r.yt.is_reading(VID), "a stale entry would make the channel say \"read through its link\" forever");
    sleep(60_000).await;
    assert_eq!(r.kit.http.count("/live_chat?v="), 0);
}
