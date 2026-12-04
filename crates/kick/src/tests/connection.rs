//! The connector against a fake Pusher server and scripted REST answers, in paused time.

use std::sync::atomic::Ordering;
use std::time::Duration;

use serde_json::{Value, json};
use streamchat_core::Connector;
use streamchat_core::model::{State, Status};
use streamchat_core::net::WsEvent;
use streamchat_core::store::Store;

use super::*;

pub const API: &str = "https://kick.com/api/v2";

pub fn status(ctx: &Ctx, slug: &str) -> Option<Status> {
    ctx.services.hub.status(&format!("kick:{slug}"))
}

pub fn is_ok(ctx: &Ctx, slug: &str) -> bool {
    status(ctx, slug).is_some_and(|s| s.state == State::Ok)
}

pub fn has_text(ctx: &Ctx, slug: &str, text: &str) -> bool {
    status(ctx, slug).is_some_and(|s| s.text == text)
}

pub fn cache(ctx: &Ctx, entries: Value) {
    ctx.store.save("cache", &entries);
}

pub fn known(chatroom: u64, channel: u64, user: u64) -> Value {
    json!({ "chatroomId": chatroom, "channelId": channel, "userId": user, "subBadges": [], "at": NOW })
}

pub const LONG: Duration = Duration::from_secs(60);

#[tokio::test(start_paused = true)]
async fn subscribes_parses_answers_pings_and_records_raw_frames() {
    let _l = ru();
    let ctx = Ctx::new();
    cache(&ctx, json!({ "kick:some-streamer": known(1, 2, 3) }));
    let chat = ctx.chat("some-streamer", None);
    chat.clone().start();
    assert!(wait_for(LONG, || is_ok(&ctx, "some-streamer")).await);
    let st = status(&ctx, "some-streamer").unwrap();
    assert_eq!((st.text.as_str(), st.detail.as_deref()), ("Подключено", Some("kick.com/some-streamer")));
    let ws = ctx.pusher.last();
    assert_eq!(ws.subscriptions(), ["chatrooms.1.v2", "chatroom_1", "channel.2", "channel_2"]);
    assert_eq!(ws.sent()[0]["data"]["auth"], "");

    let msg = frame("ChatMessageEvent", |d| d["type"] == "reply");
    ws.recv(msg.text.clone()).await;
    ws.recv("не json").await;
    ws.recv(json!({ "event": "pusher:ping", "data": {} }).to_string()).await;
    assert!(wait_for(LONG, || ws.sent().iter().any(|m| m["event"] == "pusher:pong")).await);
    let pushed = ctx.sink.pushed();
    assert_eq!(pushed.len(), 1);
    assert_eq!(pushed[0].id, format!("kk:{}", msg.data["id"].as_str().unwrap()));

    let raw = ctx.raw.0.lock().unwrap().clone();
    assert!(raw.iter().all(|(s, _)| s == "kick"));
    assert!(raw.iter().any(|(_, f)| f.contains("pusher:connection_established")));
    assert!(raw.iter().any(|(_, f)| f == "не json"));
    assert!(raw.iter().any(|(_, f)| *f == msg.text));
    assert_eq!(ctx.emotes.calls().first().map(String::as_str), Some("load 3"));

    chat.stop();
    assert!(status(&ctx, "some-streamer").is_none());
    assert!(wait_for(LONG, || ws.closed.load(Ordering::SeqCst)).await, "the socket is closed");
    // Nothing keeps running: no reconnects, no statuses, no messages.
    let _ = ws.to_client.send(WsEvent::Text(msg.text.clone())).await;
    tokio::time::sleep(Duration::from_secs(120)).await;
    assert_eq!(ctx.pusher.count(), 1);
    assert!(status(&ctx, "some-streamer").is_none());
    assert_eq!(ctx.sink.pushed().len(), 1);
    assert_eq!(ctx.emotes.calls().last().map(String::as_str), Some("drop 3"));
}

#[tokio::test(start_paused = true)]
async fn the_same_chat_under_two_names_connects_once_and_keeps_its_emotes() {
    let _l = ru();
    let ctx = Ctx::new();
    // own and own_2 are one chat (like some-streamer and kick.com/Some_streamer); friend is another channel.
    cache(
        &ctx,
        json!({ "kick:own": known(21, 22, 200), "kick:own_2": known(21, 22, 200), "kick:friend": known(11, 12, 100) }),
    );
    let drops = |ctx: &Ctx| ctx.emotes.calls().into_iter().filter(|c| c.starts_with("drop")).collect::<Vec<_>>();

    let own = ctx.chat("own", None);
    own.clone().start();
    assert!(wait_for(LONG, || is_ok(&ctx, "own")).await);
    let friend = ctx.chat("friend", None);
    friend.clone().start();
    assert!(wait_for(LONG, || is_ok(&ctx, "friend")).await);
    assert_eq!(ctx.pusher.count(), 2);

    // A second spelling added and removed again: it never connects, the emote set stays.
    let dup = ctx.chat("own_2", None);
    dup.clone().start();
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(ctx.pusher.count(), 2);
    assert!(status(&ctx, "own_2").is_none());
    dup.stop();
    settle().await;
    assert!(drops(&ctx).is_empty());

    // The main spelling removed: the second one takes the chat over; the emote set stays.
    let dup2 = ctx.chat("own_2", None);
    dup2.clone().start();
    tokio::time::sleep(Duration::from_secs(1)).await;
    own.stop();
    assert!(wait_for(LONG, || is_ok(&ctx, "own_2")).await);
    assert_eq!(ctx.pusher.count(), 3);
    assert!(drops(&ctx).is_empty());

    // Removed completely: now its set goes; then the friend's.
    dup2.stop();
    settle().await;
    assert_eq!(drops(&ctx), ["drop 200"]);
    friend.stop();
    settle().await;
    assert_eq!(drops(&ctx), ["drop 200", "drop 100"]);
    let key = (std::sync::Arc::as_ptr(&ctx.services.hub) as *const () as usize, 21);
    assert_eq!(crate::rooms::owner(key), None);
}

#[tokio::test(start_paused = true)]
async fn channel_lookup_statuses_and_cache() {
    let _l = ru();
    let ctx = Ctx::new();
    let (under, dash) = (format!("{API}/channels/some_streamer"), format!("{API}/channels/some-streamer"));
    let chat = ctx.chat("some_streamer", None);
    chat.clone().start();
    // Neither spelling exists: "not found", checked again in 5 minutes.
    assert!(wait_for(LONG, || has_text(&ctx, "some_streamer", "Канал не найден на Kick")).await);
    let st = status(&ctx, "some_streamer").unwrap();
    assert_eq!(st.state, State::Error);
    assert_eq!(st.detail.as_deref(), Some("Проверьте ник — он такой же, как в адресе канала: kick.com/ник"));
    assert_eq!((ctx.http.hits(&under), ctx.http.hits(&dash)), (1, 1));
    tokio::time::sleep(Duration::from_secs(299)).await;
    assert_eq!(ctx.http.hits(&under), 1);
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(ctx.http.hits(&under), 2);

    // Kick answers but refuses: a different message, with the manual way around it.
    ctx.http.route(&dash, 403, json!({}));
    chat.refresh();
    assert!(wait_for(LONG, || has_text(&ctx, "some_streamer", "Kick не пускает программу")).await);
    let detail = status(&ctx, "some_streamer").unwrap().detail.unwrap();
    assert!(
        detail
            .starts_with("Повторю через минуту. Если так и не получится — впишите канал как some_streamer:номер_чата.")
    );
    assert!(detail.ends_with("kick.com/api/v2/channels/some_streamer и найдите \"chatroom\":{\"id\":"));

    // Kick not reachable at all.
    ctx.http.fail(&under);
    ctx.http.fail(&dash);
    chat.refresh();
    assert!(wait_for(LONG, || has_text(&ctx, "some_streamer", "Нет связи с Kick")).await);
    assert_eq!(
        status(&ctx, "some_streamer").unwrap().detail.as_deref(),
        Some("Проверьте интернет — программа повторит через минуту")
    );

    // An unexpected answer counts as "Kick refuses". (A failure of the first spelling would win:
    // "not found" is the only error a later spelling replaces.)
    ctx.http.route(&under, 404, json!({}));
    ctx.http.route(&dash, 200, json!({ "chatroom": null }));
    chat.refresh();
    assert!(wait_for(LONG, || has_text(&ctx, "some_streamer", "Kick не пускает программу")).await);

    // Found under the dashed spelling: cached under the name as typed, badge images fetched ahead.
    let channel = json!({
        "id": 2, "user_id": 3, "user": { "username": "Some_Streamer" }, "chatroom": { "id": 1 },
        "subscriber_badges": [
            { "months": 6, "badge_image": { "src": SUB_BADGE_6 } },
            { "months": 1, "badge_image": { "src": SUB_BADGE_1 } },
            { "months": 0, "badge_image": { "src": "https://x/0" } },
            { "months": 3, "badge_image": null },
        ],
    });
    ctx.http.route(&dash, 200, channel);
    chat.refresh();
    assert!(wait_for(LONG, || is_ok(&ctx, "some_streamer")).await);
    let cached = ctx.store.load("cache").unwrap()["kick:some_streamer"].clone();
    assert_eq!(
        cached,
        json!({ "chatroomId": 1, "channelId": 2, "userId": 3, "name": "Some_Streamer",
                "subBadges": [{ "months": 1, "url": SUB_BADGE_1 }, { "months": 6, "url": SUB_BADGE_6 }], "at": NOW })
    );
    assert_eq!(ctx.pics.0.lock().unwrap()[0], (vec![SUB_BADGE_1.to_string(), SUB_BADGE_6.to_string()], false));
    assert_eq!(ctx.pusher.last().subscriptions(), ["chatrooms.1.v2", "chatroom_1", "channel.2", "channel_2"]);
    chat.stop();
}

#[tokio::test(start_paused = true)]
async fn a_hand_entered_room_number_skips_the_lookup() {
    let _l = ru();
    let ctx = Ctx::new();
    let chat = ctx.chat("xqc", Some(668));
    chat.clone().start();
    assert!(wait_for(LONG, || is_ok(&ctx, "xqc")).await);
    chat.refresh();
    tokio::time::sleep(Duration::from_secs(5)).await;
    let hits = ctx.http.hits.lock().unwrap().clone();
    assert!(hits.iter().all(|(url, _)| url == crate::realtime::DISCOVERY_URL), "{hits:?}");
    assert_eq!(ctx.pusher.last().subscriptions(), ["chatrooms.668.v2", "chatroom_668"]);
    assert!(ctx.store.load("cache").is_none());
    chat.stop();
}

#[tokio::test(start_paused = true)]
async fn stale_channel_data_is_refreshed_in_the_background() {
    let _l = ru();
    let ctx = Ctx::new();
    let url = format!("{API}/channels/old");
    // Cached before subscriber badges were stored.
    cache(
        &ctx,
        json!({ "kick:old": { "chatroomId": 5, "channelId": 6, "userId": 7, "at": NOW }, "kick:fresh": known(8, 9, 10) }),
    );
    ctx.http.route(&url, 200, json!({ "id": 6, "user_id": 7, "chatroom": { "id": 5 }, "subscriber_badges": [] }));
    let old = ctx.chat("old", None);
    let fresh = ctx.chat("fresh", None);
    old.clone().start();
    fresh.clone().start();
    assert!(wait_for(LONG, || is_ok(&ctx, "old") && is_ok(&ctx, "fresh")).await);
    assert_eq!(ctx.http.hits(&url), 1);
    assert_eq!(ctx.http.hits(&format!("{API}/channels/fresh")), 0);
    assert_eq!(ctx.store.load("cache").unwrap()["kick:old"]["subBadges"], json!([]));
    // Fresh now: "find the stream" does not look it up again.
    old.refresh();
    settle().await;
    assert_eq!(ctx.http.hits(&url), 1);
    // A day later it does.
    ctx.clock.advance(24 * 3600 * 1000);
    old.refresh();
    assert!(wait_for(LONG, || ctx.http.hits(&url) == 2).await);
    old.stop();
    fresh.stop();
}

#[tokio::test(start_paused = true)]
async fn failed_attempts_turn_red_after_three_tries_and_fifteen_seconds_without_a_fallback() {
    let _l = ru();
    let ctx = Ctx::new();
    // A hand-entered room without a known channel id: the message list cannot be read instead.
    ctx.pusher.refuse.store(100, Ordering::SeqCst);
    let chat = ctx.chat("k", Some(1));
    chat.clone().start();
    assert!(wait_for(LONG, || has_text(&ctx, "k", "Нет связи с чатом Kick — пробую снова")).await);
    assert_eq!(status(&ctx, "k").unwrap().state, State::Connecting);
    let started = tokio::time::Instant::now();
    assert!(wait_for(LONG, || status(&ctx, "k").is_some_and(|s| s.state == State::Error)).await);
    // Attempts at 0, 1, 3, 7 and 15 s: the fifth is the first one 15 s after the first failure.
    assert!(started.elapsed() >= Duration::from_secs(14), "{:?}", started.elapsed());
    let st = status(&ctx, "k").unwrap();
    assert_eq!(st.text, "Нет связи с чатом Kick");
    assert_eq!(
        st.detail.as_deref(),
        Some(
            "Программа пробует снова каждые 10 с. Проверьте интернет. Если включён VPN или прокси — попробуйте без него (или, наоборот, с ним): сервер чата Kick — ws-us2.pusher.com"
        )
    );
    // Back-off is capped at 10 s.
    let before = 100 - ctx.pusher.refuse.load(Ordering::SeqCst);
    tokio::time::sleep(Duration::from_secs(31)).await;
    let after = 100 - ctx.pusher.refuse.load(Ordering::SeqCst);
    assert_eq!(after - before, 3);
    // The network is back: connected at the next attempt.
    ctx.pusher.refuse.store(0, Ordering::SeqCst);
    assert!(wait_for(Duration::from_secs(11), || is_ok(&ctx, "k")).await);
    chat.stop();
}

#[tokio::test(start_paused = true)]
async fn a_silent_link_is_probed_with_ping_and_replaced() {
    let _l = ru();
    let ctx = Ctx::new();
    cache(&ctx, json!({ "kick:k": known(1, 2, 3) }));
    let chat = ctx.chat("k", None);
    chat.clone().start();
    assert!(wait_for(LONG, || is_ok(&ctx, "k")).await);
    // Answered pings keep the connection.
    tokio::time::sleep(Duration::from_secs(65)).await;
    assert_eq!(ctx.pusher.count(), 1);
    assert!(ctx.pusher.last().sent().iter().filter(|m| m["event"] == "pusher:ping").count() >= 2);
    // The link dies without closing: one ping after 20 s of silence, dropped 10 s later.
    ctx.pusher.deaf.store(true, Ordering::SeqCst);
    let ws = ctx.pusher.last();
    let pings = |ws: &PusherConn| ws.sent().iter().filter(|m| m["event"] == "pusher:ping").count();
    let before = pings(&ws);
    assert!(wait_for(Duration::from_secs(21), || pings(&ws) == before + 1).await);
    assert!(
        wait_for(Duration::from_secs(11), || has_text(&ctx, "k", "Связь с чатом Kick прервалась — переподключаюсь…"))
            .await
    );
    assert_eq!(pings(&ws), before + 1);
    ctx.pusher.deaf.store(false, Ordering::SeqCst);
    assert!(wait_for(Duration::from_secs(5), || is_ok(&ctx, "k")).await);
    assert_eq!(ctx.pusher.count(), 2);
    chat.stop();
}

#[tokio::test(start_paused = true)]
async fn a_closed_connection_is_reopened() {
    let _l = ru();
    let ctx = Ctx::new();
    cache(&ctx, json!({ "kick:k": known(1, 2, 3) }));
    let chat = ctx.chat("k", None);
    chat.clone().start();
    assert!(wait_for(LONG, || is_ok(&ctx, "k")).await);
    let ws = ctx.pusher.last();
    ws.recv(json!({ "event": "pusher:error", "data": { "code": 4200, "message": "x" } }).to_string()).await;
    ws.to_client.send(WsEvent::Closed("1006".into())).await.unwrap();
    assert!(wait_for(Duration::from_secs(5), || ctx.pusher.count() == 2).await);
    assert!(wait_for(Duration::from_secs(5), || is_ok(&ctx, "k")).await);
    chat.stop();
}

pub fn kick_msg(id: &str, created: &str, content: &str) -> Value {
    json!({ "id": id, "content": content, "type": "message", "created_at": created,
            "sender": { "id": 9, "username": "v", "identity": { "color": "#FFFFFF", "badges": [] } } })
}

#[tokio::test(start_paused = true)]
async fn after_a_reconnect_missed_messages_are_loaded_oldest_first() {
    let _l = ru();
    let ctx = Ctx::new();
    cache(&ctx, json!({ "kick:k": known(1, 2, 3) }));
    let history = format!("{API}/channels/2/messages");
    // Already in the chat at the first connection: never "missed".
    let before = vec![kick_msg("old2", "2026-10-01T01:00:01Z", "b"), kick_msg("old1", "2026-10-01T01:00:00Z", "a")];
    ctx.http.route(&history, 200, json!({ "data": { "messages": before } }));
    let chat = ctx.chat("k", None);
    chat.clone().start();
    assert!(wait_for(LONG, || is_ok(&ctx, "k")).await);
    assert!(wait_for(LONG, || chat.state().known).await);
    let ws = ctx.pusher.last();
    ws.recv(make("App\\Events\\ChatMessageEvent", kick_msg("live", "2026-10-01T01:10:00Z", "live"), "chatrooms.1.v2"))
        .await;
    assert!(wait_for(LONG, || ctx.sink.pushed().len() == 1).await);

    let mut reply = kick_msg("new1", "2026-10-01T01:10:05Z", "n1");
    reply["type"] = json!("reply");
    reply["metadata"] = json!(json!({ "original_sender": { "username": "@ann" } }).to_string());
    let after = vec![
        kick_msg("new2", "2026-10-01T01:10:20Z", "n2"),
        reply,
        kick_msg("live", "2026-10-01T01:10:00Z", "live"),
        kick_msg("edge", "2026-10-01T01:09:59.500Z", "edge"),
        kick_msg("tooold", "2026-10-01T01:09:58Z", "x"),
        kick_msg("old2", "2026-10-01T01:00:01Z", "b"),
        kick_msg("old1", "2026-10-01T01:00:00Z", "a"),
    ];
    ctx.http.route(&history, 200, json!({ "data": { "messages": after } }));
    ws.to_client.send(WsEvent::Closed("1006".into())).await.unwrap();
    assert!(wait_for(LONG, || ctx.sink.pushed().len() == 4).await);
    let ids: Vec<String> = ctx.sink.pushed().into_iter().map(|m| m.id).collect();
    assert_eq!(ids, ["kk:live", "kk:edge", "kk:new1", "kk:new2"]);
    assert_eq!(ctx.sink.pushed()[2].reply.as_deref(), Some("ann"));
    assert!(is_ok(&ctx, "k"));
    chat.stop();
}

#[tokio::test(start_paused = true)]
async fn without_a_baseline_the_gap_starts_five_seconds_before_the_first_connection() {
    let _l = ru();
    let ctx = Ctx::new();
    cache(&ctx, json!({ "kick:k": known(1, 2, 3) }));
    let history = format!("{API}/channels/2/messages");
    ctx.http.fail(&history);
    let chat = ctx.chat("k", None);
    chat.clone().start();
    assert!(wait_for(LONG, || is_ok(&ctx, "k")).await);
    // NOW is 01:30:00; the first connection was made at NOW.
    let after = vec![kick_msg("in", "2026-10-01T01:29:56Z", "x"), kick_msg("out", "2026-10-01T01:29:53Z", "y")];
    ctx.http.route(&history, 200, json!({ "data": { "messages": after } }));
    ctx.pusher.last().to_client.send(WsEvent::Closed("1006".into())).await.unwrap();
    assert!(wait_for(LONG, || ctx.pusher.count() == 2 && !ctx.sink.pushed().is_empty()).await);
    tokio::time::sleep(Duration::from_secs(1)).await;
    let ids: Vec<String> = ctx.sink.pushed().into_iter().map(|m| m.id).collect();
    assert_eq!(ids, ["kk:in"]);
    chat.stop();
}

#[tokio::test(start_paused = true)]
async fn back_fills_run_one_after_another_in_reconnect_order() {
    let _l = ru();
    let ctx = Ctx::new();
    let chat = ctx.known_chat();
    let history = format!("{API}/channels/2/messages");
    // The first back-fill's answer is slow; the second must still come after it.
    ctx.http.route(&history, 200, json!({ "data": { "messages": [kick_msg("first", "2026-10-01T01:29:00Z", "1")] } }));
    ctx.http.delays.lock().unwrap().push_back(Duration::from_secs(5));
    chat.queue_backfill(0, "first reconnect".into());
    settle().await;
    ctx.http.route(&history, 200, json!({ "data": { "messages": [kick_msg("second", "2026-10-01T01:29:30Z", "2")] } }));
    chat.queue_backfill(0, "second reconnect".into());
    settle().await;
    assert_eq!(ctx.http.hits(&history), 1, "the second waits for the first");
    assert!(wait_for(LONG, || ctx.sink.pushed().len() == 2).await);
    let ids: Vec<String> = ctx.sink.pushed().into_iter().map(|m| m.id).collect();
    assert_eq!(ids, ["kk:first", "kk:second"]);
    chat.stop();
}

#[tokio::test(start_paused = true)]
async fn an_emote_set_learned_after_a_background_refresh_is_dropped_on_stop() {
    let _l = ru();
    let ctx = Ctx::new();
    // An old cache entry without the broadcaster's id (and without badges, so it is refreshed).
    cache(&ctx, json!({ "kick:late": { "chatroomId": 5, "channelId": 6, "at": NOW } }));
    let url = format!("{API}/channels/late");
    ctx.http.route(&url, 200, json!({ "id": 6, "user_id": 7, "chatroom": { "id": 5 }, "subscriber_badges": [] }));
    let chat = ctx.chat("late", None);
    chat.clone().start();
    assert!(wait_for(LONG, || is_ok(&ctx, "late")).await);
    assert!(wait_for(LONG, || chat.state().info.as_ref().and_then(|i| i.user_id) == Some(7)).await);
    // The next connection loads the channel's emote set…
    ctx.pusher.last().to_client.send(WsEvent::Closed("1006".into())).await.unwrap();
    assert!(wait_for(LONG, || ctx.pusher.count() == 2 && is_ok(&ctx, "late")).await);
    assert!(ctx.emotes.calls().contains(&"load 7".to_string()));
    // …and leaving the room drops it again.
    chat.stop();
    settle().await;
    assert_eq!(ctx.emotes.calls().last().map(String::as_str), Some("drop 7"));
}

#[tokio::test]
async fn a_byte_order_mark_in_front_of_the_answer_is_ignored() {
    let http = FakeHttp::default();
    let url = format!("{API}/channels/bom");
    http.route_text(&url, 200, format!("\u{feff}{}", json!({ "id": 2, "chatroom": { "id": 1 } })));
    let info = crate::api::channel_info(&http, "bom", NOW).await.unwrap();
    assert_eq!((info.chatroom_id, info.channel_id), (1, Some(2)));
}
