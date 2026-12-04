//! The fallback reader of Kick's message list, while Pusher cannot be reached: when it starts and
//! ends, cadence, order and dedupe across overlapping windows, 429, failures, one request at a
//! time, stop, statuses. In paused time.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde_json::{Value, json};
use streamchat_core::Connector;
use streamchat_core::i18n::Lang;
use streamchat_core::model::State;
use streamchat_core::net::WsEvent;

use super::connection::{API, LONG, cache, has_text, is_ok, kick_msg, known, status};
use super::*;
use crate::chat::KickChat;
use crate::poll::Window;

const DELAYED_RU: &str = "Подключено, с задержкой в несколько секунд";

/// The message list of channel 2.
fn url() -> String {
    format!("{API}/channels/2/messages")
}

/// Kick's answer with these messages (give them newest first, as Kick does).
fn list(messages: &[Value]) -> Value {
    json!({ "status": { "error": false, "code": 200 }, "data": { "messages": messages, "cursor": "1", "pinned_message": null } })
}

fn at(second: u32) -> String {
    format!("2026-10-01T01:30:{second:02}Z")
}

/// Seconds between consecutive requests.
fn gaps(times: &[Instant]) -> Vec<u64> {
    times.windows(2).map(|w| (w[1] - w[0]).as_millis().div_ceil(1000) as u64).collect()
}

fn is_delayed(ctx: &Ctx) -> bool {
    has_text(ctx, "k", DELAYED_RU)
}

/// Channel "k" (room 1, channel 2) with Pusher refusing every connection; returns once the
/// fallback reader has read its first list.
async fn fallback(ctx: &Ctx, first: &[Value]) -> Arc<KickChat> {
    cache(ctx, json!({ "kick:k": known(1, 2, 3) }));
    ctx.pusher.refuse.store(10_000, Ordering::SeqCst);
    ctx.http.route(&url(), 200, list(first));
    let chat = ctx.chat("k", None);
    chat.clone().start();
    assert!(wait_for(LONG, || is_delayed(ctx)).await);
    chat
}

#[tokio::test(start_paused = true)]
async fn starts_when_the_status_would_turn_red_and_says_so() {
    let _l = ru();
    let ctx = Ctx::new();
    let started = Instant::now();
    let chat = fallback(&ctx, &[kick_msg("old", &at(0), "a")]).await;
    // Pusher attempts at 0, 1, 3, 7 and 15 s: the fifth is the first one 15 s after the first failure.
    assert!(started.elapsed() >= Duration::from_secs(15), "{:?}", started.elapsed());
    let st = status(&ctx, "k").unwrap();
    assert_eq!(st.state, State::Ok);
    let detail = st.detail.unwrap();
    assert!(detail.starts_with("kick.com/k. Живое подключение к чату сейчас недоступно"), "{detail}");
    assert!(detail.contains("Удаления сообщений, баны, подарочные подписки и другие события могут не отображаться"));
    // Never connected: the first list is what was there before, not news.
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(ctx.sink.pushed().is_empty());
    // Connection attempts go on meanwhile, without touching the status line.
    let attempts = 10_000 - ctx.pusher.refuse.load(Ordering::SeqCst);
    tokio::time::sleep(Duration::from_secs(31)).await;
    assert_eq!(10_000 - ctx.pusher.refuse.load(Ordering::SeqCst) - attempts, 3);
    assert!(is_delayed(&ctx));
    chat.stop();
}

#[tokio::test(start_paused = true)]
async fn every_two_seconds_five_after_a_quiet_minute_and_back_on_activity() {
    let _l = ru();
    let ctx = Ctx::new();
    let chat = fallback(&ctx, &[kick_msg("a", &at(0), "a")]).await;
    let from = ctx.http.times(&url()).len() - 1;
    tokio::time::sleep(Duration::from_secs(80)).await;
    let g = gaps(&ctx.http.times(&url())[from..]);
    // 2 s for the first minute (reads at 0, 2, … 60), then 5 s.
    assert!(g[..30].iter().all(|&s| s == 2), "{g:?}");
    assert!(g[30..].iter().all(|&s| s == 5), "{g:?}");
    assert!(g.len() >= 33);

    // A new message: back to 2 s.
    ctx.http.route(&url(), 200, list(&[kick_msg("b", &at(5), "b"), kick_msg("a", &at(0), "a")]));
    assert!(wait_for(Duration::from_secs(6), || ctx.sink.pushed().len() == 1).await);
    let n = ctx.http.times(&url()).len();
    tokio::time::sleep(Duration::from_secs(9)).await;
    assert_eq!(gaps(&ctx.http.times(&url())[n - 1..]), [2, 2, 2, 2]);
    chat.stop();
}

#[tokio::test(start_paused = true)]
async fn the_live_connection_back_ends_the_fallback_and_fills_the_last_moments() {
    let _l = ru();
    let ctx = Ctx::new();
    let chat = fallback(&ctx, &[kick_msg("old", &at(0), "a")]).await;
    ctx.http.route(&url(), 200, list(&[kick_msg("p1", &at(10), "b"), kick_msg("old", &at(0), "a")]));
    assert!(wait_for(LONG, || ctx.sink.pushed().len() == 1).await);
    // Pusher works again; one more message came just before.
    ctx.http.route(
        &url(),
        200,
        list(&[kick_msg("p2", &at(12), "c"), kick_msg("p1", &at(10), "b"), kick_msg("old", &at(0), "a")]),
    );
    ctx.pusher.refuse.store(0, Ordering::SeqCst);
    assert!(wait_for(LONG, || has_text(&ctx, "k", "Подключено")).await);
    assert_eq!(status(&ctx, "k").unwrap().detail.as_deref(), Some("kick.com/k"));
    assert!(wait_for(LONG, || ctx.sink.pushed().len() == 2).await);
    assert_eq!(ctx.sink.ids(), ["kk:p1", "kk:p2"]);
    // No more reading of the list.
    let n = ctx.http.hits(&url());
    tokio::time::sleep(Duration::from_secs(30)).await;
    assert_eq!(ctx.http.hits(&url()), n);
    assert!(has_text(&ctx, "k", "Подключено"));
    chat.stop();
}

#[tokio::test(start_paused = true)]
async fn after_a_lost_connection_it_shows_what_came_since_the_last_message() {
    let _l = ru();
    let ctx = Ctx::new();
    cache(&ctx, json!({ "kick:k": known(1, 2, 3) }));
    ctx.http.route(&url(), 200, list(&[kick_msg("old", &at(0), "a")]));
    let chat = ctx.chat("k", None);
    chat.clone().start();
    assert!(wait_for(LONG, || is_ok(&ctx, "k") && chat.state().known).await);
    let ws = ctx.pusher.last();
    ws.recv(make("App\\Events\\ChatMessageEvent", kick_msg("live", &at(20), "live"), "chatrooms.1.v2")).await;
    assert!(wait_for(LONG, || ctx.sink.pushed().len() == 1).await);
    // The link dies and new connections are refused (Kick changed its key, say).
    ctx.pusher.refuse.store(10_000, Ordering::SeqCst);
    let after = list(&[
        kick_msg("n2", &at(31), "n2"),
        kick_msg("n1", &at(30), "n1"),
        kick_msg("live", &at(20), "live"),
        kick_msg("old", &at(0), "a"),
    ]);
    ws.to_client.send(WsEvent::Closed("4001".into())).await.unwrap();
    // The reconnect back-fill cannot run (no connection); the fallback picks these up.
    ctx.http.route(&url(), 200, after);
    assert!(wait_for(LONG, || is_delayed(&ctx)).await);
    assert!(wait_for(LONG, || ctx.sink.pushed().len() == 3).await);
    assert_eq!(ctx.sink.ids(), ["kk:live", "kk:n1", "kk:n2"]);
    chat.stop();
}

#[tokio::test]
async fn order_and_dedupe_across_overlapping_windows() {
    let _l = ru();
    let ctx = Ctx::new();
    let chat = ctx.known_chat();
    let mut w = Window::default();
    let m = |id: &str, s: u32| kick_msg(id, &at(s), id);
    // The first list is the starting point.
    assert_eq!(chat.absorb(&mut w, vec![m("b", 2), m("a", 1)]), 0);
    // Newest first in, oldest first out; two in the same second keep Kick's order.
    assert_eq!(chat.absorb(&mut w, vec![m("e", 4), m("d", 3), m("c", 3), m("b", 2), m("a", 1)]), 3);
    assert_eq!(ctx.sink.ids(), ["kk:c", "kk:d", "kk:e"]);
    // The same window again, and one moved on: only what is new.
    assert_eq!(chat.absorb(&mut w, vec![m("e", 4), m("d", 3), m("c", 3)]), 0);
    assert_eq!(chat.absorb(&mut w, vec![m("f", 5), m("e", 4), m("d", 3)]), 1);
    // A message a moderator removed drops out ("d"), so an older one ("zz", never seen, from
    // before the window) slides in: neither is news, and nothing is taken off the screen.
    assert_eq!(chat.absorb(&mut w, vec![m("g", 6), m("f", 5), m("e", 4), m("zz", 2)]), 1);
    assert_eq!(ctx.sink.ids(), ["kk:c", "kk:d", "kk:e", "kk:f", "kk:g"]);
    assert!(ctx.sink.removed().is_empty());
    // An empty list (chat cleared, or expired) forgets nothing.
    assert_eq!(chat.absorb(&mut w, vec![]), 0);
    assert_eq!(chat.absorb(&mut w, vec![m("g", 6)]), 0);
    // Replies come with their metadata as JSON text; messages without an id are skipped.
    let mut reply = m("h", 7);
    reply["type"] = json!("reply");
    reply["metadata"] = json!(json!({ "original_sender": { "username": "@ann" } }).to_string());
    assert_eq!(chat.absorb(&mut w, vec![json!({ "content": "no id" }), reply]), 1);
    assert_eq!(ctx.sink.pushed().last().unwrap().reply.as_deref(), Some("ann"));

    // Started from a known time: everything since then is news at once.
    let mut w = Window::since(crate::js::parse_date_ms(&at(10)).unwrap());
    assert_eq!(chat.absorb(&mut w, vec![m("j", 11), m("i", 9), m("h0", 8)]), 2);
    assert_eq!(ctx.sink.ids()[6..], ["kk:i".to_string(), "kk:j".to_string()]);
}

#[tokio::test]
async fn a_full_list_of_unseen_messages_is_shown_whole_and_not_fetched_again() {
    let _l = ru();
    let ctx = Ctx::new();
    let chat = ctx.known_chat();
    let mut w = Window::default();
    chat.absorb(&mut w, vec![kick_msg("a", &at(0), "a")]);
    // 25 messages, all newer than anything seen: some in between are lost (logged as a possible
    // gap); the 25 are shown, in order.
    let busy: Vec<Value> = (1..=25).rev().map(|i| kick_msg(&format!("m{i}"), &at(10 + i), "x")).collect();
    assert_eq!(chat.absorb(&mut w, busy), 25);
    let ids = ctx.sink.ids();
    assert_eq!((ids.first().map(String::as_str), ids.last().map(String::as_str)), (Some("kk:m1"), Some("kk:m25")));
    assert!(ctx.http.hits.lock().unwrap().is_empty(), "no extra request to fill the gap");
}

#[tokio::test(start_paused = true)]
async fn too_many_requests_waits_as_long_as_kick_asks() {
    let _l = ru();
    let ctx = Ctx::new();
    let chat = fallback(&ctx, &[]).await;
    let limited = |after: Option<&str>| {
        let headers = after.map(|s| vec![("retry-after".to_string(), s.to_string())]).unwrap_or_default();
        Some((429, headers, "{}".to_string()))
    };
    ctx.http.queue(&url(), limited(Some("7")));
    assert!(wait_for(LONG, || has_text(&ctx, "k", "Kick просит читать чат реже")).await);
    let st = status(&ctx, "k").unwrap();
    assert_eq!((st.state, st.detail.as_deref()), (State::Wait, Some("Прочитаю снова через 7 с.")));
    let n = ctx.http.hits(&url());
    // "Find the stream now" does not cut Kick's pause short.
    chat.refresh();
    tokio::time::sleep(Duration::from_millis(6900)).await;
    assert_eq!(ctx.http.hits(&url()), n);
    assert!(wait_for(Duration::from_millis(200), || ctx.http.hits(&url()) == n + 1).await);
    assert!(is_delayed(&ctx));

    // Without Retry-After: 10 s, then 20 s; a good answer resets it.
    ctx.http.queue(&url(), limited(None));
    ctx.http.queue(&url(), limited(None));
    assert!(wait_for(LONG, || has_text(&ctx, "k", "Kick просит читать чат реже")).await);
    let from = ctx.http.times(&url()).len() - 1;
    assert!(wait_for(LONG, || is_delayed(&ctx)).await);
    assert_eq!(gaps(&ctx.http.times(&url())[from..]), [10, 20]);
    chat.stop();
}

#[tokio::test(start_paused = true)]
async fn failures_back_off_and_turn_red_with_the_right_reason() {
    let _l = ru();
    let ctx = Ctx::new();
    let chat = fallback(&ctx, &[]).await;
    // No connection: yellow first, red from the third attempt; back-off 2, 4, 8, 16, 30 s.
    ctx.http.fail(&url());
    assert!(wait_for(LONG, || has_text(&ctx, "k", "Нет связи с чатом Kick — пробую снова")).await);
    assert_eq!(status(&ctx, "k").unwrap().state, State::Wait);
    let from = ctx.http.times(&url()).len() - 1;
    assert!(wait_for(LONG, || has_text(&ctx, "k", "Нет связи с чатом Kick")).await);
    let st = status(&ctx, "k").unwrap();
    assert_eq!(st.state, State::Error);
    assert_eq!(
        st.detail.as_deref(),
        Some(
            "Программа пробует снова каждые 10 с. Проверьте интернет. Если включён VPN или прокси — попробуйте без него (или, наоборот, с ним): сервер чата Kick — ws-us2.pusher.com"
        )
    );
    tokio::time::sleep(Duration::from_secs(100)).await;
    assert_eq!(gaps(&ctx.http.times(&url())[from..])[..6], [2, 4, 8, 16, 30, 30]);

    // Kick answers but refuses: says so.
    ctx.http.route(&url(), 403, json!({}));
    assert!(wait_for(LONG, || has_text(&ctx, "k", "Kick не пускает программу")).await);
    assert_eq!(status(&ctx, "k").unwrap().detail.as_deref(), Some("Повторю через 30 с."));

    // Back to normal (after the wait was cut short), with a fresh back-off.
    ctx.http.route(&url(), 200, list(&[]));
    chat.refresh();
    assert!(wait_for(Duration::from_secs(1), || is_delayed(&ctx)).await);

    // The channel is gone: final, checked again in 5 minutes.
    ctx.http.route(&url(), 404, json!({}));
    assert!(wait_for(LONG, || has_text(&ctx, "k", "Канал не найден на Kick")).await);
    let n = ctx.http.hits(&url());
    tokio::time::sleep(Duration::from_secs(299)).await;
    assert_eq!(ctx.http.hits(&url()), n);
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(ctx.http.hits(&url()), n + 1);
    chat.stop();
}

#[tokio::test(start_paused = true)]
async fn one_request_at_a_time_and_stop_ends_a_request_in_flight() {
    let _l = ru();
    let ctx = Ctx::new();
    let chat = fallback(&ctx, &[]).await;
    // A slow answer (5 s): the next read starts only after it, right away.
    ctx.http.delays.lock().unwrap().push_back(Duration::from_secs(5));
    let from = ctx.http.times(&url()).len();
    tokio::time::sleep(Duration::from_secs(12)).await;
    assert_eq!(ctx.http.max_in_flight.load(Ordering::SeqCst), 1);
    assert_eq!(gaps(&ctx.http.times(&url())[from..])[..2], [5, 2]);

    // Stopped while a request is out: its answer is not used, nothing else happens.
    ctx.http.delays.lock().unwrap().push_back(Duration::from_secs(5));
    let n = ctx.http.times(&url()).len();
    assert!(wait_for(LONG, || ctx.http.in_flight.load(Ordering::SeqCst) == 1).await);
    ctx.http.route(&url(), 200, list(&[kick_msg("late", &at(30), "x")]));
    let attempts = ctx.pusher.refuse.load(Ordering::SeqCst);
    chat.stop();
    assert!(status(&ctx, "k").is_none());
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(ctx.http.times(&url()).len(), n + 1);
    assert_eq!(ctx.pusher.refuse.load(Ordering::SeqCst), attempts, "no connection attempts either");
    assert!(ctx.sink.pushed().is_empty());
    assert!(status(&ctx, "k").is_none());
}

#[tokio::test(start_paused = true)]
async fn english_statuses() {
    let _l = lang(Lang::En);
    let ctx = Ctx::new();
    cache(&ctx, json!({ "kick:k": known(1, 2, 3) }));
    ctx.pusher.refuse.store(10_000, Ordering::SeqCst);
    ctx.http.route(&url(), 200, list(&[]));
    let chat = ctx.chat("k", None);
    chat.clone().start();
    assert!(wait_for(LONG, || has_text(&ctx, "k", "Connected, a few seconds behind")).await);
    assert_eq!(
        status(&ctx, "k").unwrap().detail.as_deref(),
        Some(
            "kick.com/k. The live chat connection is not available, so the chat is read every few seconds and shows up with a short delay. Deleted messages, bans, gifted subs and other events may not show until the live connection is back."
        )
    );
    ctx.http.queue(&url(), Some((429, vec![("Retry-After".into(), "3".into())], String::new())));
    assert!(wait_for(LONG, || has_text(&ctx, "k", "Kick asks to read the chat less often")).await);
    assert_eq!(status(&ctx, "k").unwrap().detail.as_deref(), Some("Reading again in 3 s."));
    chat.stop();
}
