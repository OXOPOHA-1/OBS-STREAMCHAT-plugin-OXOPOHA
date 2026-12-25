//! Parsing recorded Kick frames: messages, badges, events, moderation.

use std::collections::HashSet;

use serde_json::{Value, json};
use streamchat_core::i18n::Lang;
use streamchat_core::model::{EventInfo, Part, Platform, Reason, ReasonKind, Selector};

use super::*;
use crate::events::{ban_reason, kick_parts};

fn ev(kind: &str, label: &str) -> Option<EventInfo> {
    Some(EventInfo { kind: kind.into(), label: label.into(), ..Default::default() })
}

fn gift(label: &str) -> Option<EventInfo> {
    Some(EventInfo { gift: true, ..ev("sub", label).unwrap() })
}

fn has_emote(d: &Value) -> bool {
    d["content"].as_str().is_some_and(|c| c.contains("[emote:"))
}

#[tokio::test]
async fn plain_message_fields_and_dedupe() {
    let _l = ru();
    let ctx = Ctx::new();
    let chat = ctx.known_chat();
    let f = frame("ChatMessageEvent", |d| d["type"] == "message" && !has_emote(d));
    chat.handle_frame(&f.text);
    let pushed = ctx.sink.pushed();
    assert_eq!(pushed.len(), 1);
    let m = &pushed[0];
    let d = &f.data;
    assert_eq!(m.id, format!("kk:{}", d["id"].as_str().unwrap()));
    assert_eq!(m.platform, Platform::Kick);
    assert_eq!(m.channel, "some-streamer");
    assert_eq!(m.user.id.as_deref(), Some(d["sender"]["id"].to_string().as_str()));
    assert_eq!(m.user.name, d["sender"]["username"].as_str().unwrap());
    assert_eq!(m.user.color, d["sender"]["identity"]["color"].as_str().unwrap());
    assert_eq!(m.parts, vec![Part::text(d["content"].as_str().unwrap())]);
    assert_eq!(m.reply, None);
    assert_eq!(m.event, None);
    // The same frame again (the chat connected twice): shown once.
    chat.handle_frame(&f.text);
    assert_eq!(ctx.sink.pushed().len(), 1);
}

#[tokio::test]
async fn kick_emotes_alone_and_inside_text() {
    let _l = ru();
    let ctx = Ctx::new();
    let chat = ctx.known_chat();
    let only = frame("ChatMessageEvent", |d| {
        let c = d["content"].as_str().unwrap_or("");
        c.starts_with("[emote:") && c.ends_with(']') && c.matches('[').count() == 1
    });
    chat.handle_frame(&only.text);
    assert_eq!(
        ctx.sink.pushed()[0].parts,
        vec![Part::emote("HYPERCLAP", "https://files.kick.com/emotes/4148074/fullsize")]
    );
    let mixed = frame("ChatMessageEvent", |d| d["content"].as_str().unwrap_or("").contains(" [emote:37226:KEKW]"));
    chat.handle_frame(&mixed.text);
    let m = &ctx.sink.pushed()[1];
    assert_eq!(m.parts.last(), Some(&Part::emote("KEKW", "https://files.kick.com/emotes/37226/fullsize")));
    let content = mixed.data["content"].as_str().unwrap();
    let mut plain = content.to_string();
    while let (Some(a), Some(b)) = (plain.find("[emote:"), plain.find(']')) {
        plain.replace_range(a..=b, "");
    }
    assert_eq!(text_of(&m.parts), plain);
}

#[test]
fn emote_tokens_edge_cases() {
    assert_eq!(kick_parts(""), vec![]);
    assert_eq!(kick_parts("a [emote:x:y] b"), vec![Part::text("a [emote:x:y] b")]);
    assert_eq!(kick_parts("[emote:1:]"), vec![Part::emote("", "https://files.kick.com/emotes/1/fullsize")]);
    assert_eq!(kick_parts("[emote:1:a"), vec![Part::text("[emote:1:a")]);
    assert_eq!(
        kick_parts("[[emote:12:Ok]]x"),
        vec![Part::text("["), Part::emote("Ok", "https://files.kick.com/emotes/12/fullsize"), Part::text("]x")]
    );
    assert_eq!(
        kick_parts("привет[emote:5:🙂]"),
        vec![Part::text("привет"), Part::emote("🙂", "https://files.kick.com/emotes/5/fullsize")]
    );
}

#[tokio::test]
async fn replies_and_bot_names() {
    let _l = ru();
    let ctx = Ctx::new();
    let chat = ctx.known_chat();
    let replies = frames("ChatMessageEvent", |d| d["type"] == "reply");
    for f in &replies {
        chat.handle_frame(&f.text);
    }
    let pushed = ctx.sink.pushed();
    assert_eq!(pushed.len(), replies.len());
    for (m, f) in pushed.iter().zip(&replies) {
        let want = f.data["metadata"]["original_sender"]["username"].as_str().unwrap().trim_start_matches('@');
        assert_eq!(m.reply.as_deref(), Some(want));
    }
    let (bot, _) = pushed
        .iter()
        .zip(&replies)
        .find(|(_, f)| f.data["sender"]["username"].as_str().unwrap().starts_with('@'))
        .expect("the recording has a bot with @ in its name");
    assert!(bot.user.name.starts_with("viewer") && !bot.user.name.contains('@'));
    assert!(bot.user.badges.iter().any(|b| b.kind == "bot" && b.title == "Бот"));
}

#[tokio::test]
async fn badges_with_the_channels_subscriber_images() {
    let _l = ru();
    let ctx = Ctx::new();
    let chat = ctx.known_chat();
    let all = frames("ChatMessageEvent", any);
    for f in &all {
        chat.handle_frame(&f.text);
    }
    let pushed = ctx.sink.pushed();
    let kinds: HashSet<&str> = pushed.iter().flat_map(|m| m.user.badges.iter().map(|b| b.kind.as_str())).collect();
    for k in ["subscriber", "moderator", "vip", "og", "founder", "verified", "gifter", "bot"] {
        assert!(kinds.contains(k), "{k}");
    }
    let mut checked = 0;
    for f in &all {
        let Some(count) = f.data["sender"]["identity"]["badges"]
            .as_array()
            .and_then(|l| l.iter().find(|b| b["type"] == "subscriber"))
            .map(|b| b["count"].as_u64().unwrap())
        else {
            continue;
        };
        let m = pushed.iter().find(|m| m.id == format!("kk:{}", f.data["id"].as_str().unwrap())).unwrap();
        let b = m.user.badges.iter().find(|b| b.kind == "subscriber").unwrap();
        assert_eq!(b.url.as_deref(), Some(if count >= 6 { SUB_BADGE_6 } else { SUB_BADGE_1 }));
        assert_eq!(b.title, format!("Подписчик · {count} мес."));
        checked += 1;
    }
    assert!(checked >= 5);
    // Other titles, in the platform's order.
    let mod_badges = &pushed.iter().find(|m| m.user.badges.iter().any(|b| b.kind == "gifter")).unwrap().user.badges;
    assert!(mod_badges.iter().any(|b| b.title == "Дарит подписки"));
}

#[tokio::test]
async fn subscriber_badge_without_count_or_channel_images() {
    let _l = ru();
    let list = json!([{ "type": "subscriber" }, { "type": "unknown" }, { "type": "staff" }, null, 5]);
    let badges = crate::events::kick_badges(Some(&list), &[]);
    assert_eq!(badges.len(), 2);
    assert_eq!(
        (badges[0].kind.as_str(), badges[0].title.as_str(), badges[0].url.as_deref()),
        ("subscriber", "Подписчик", None)
    );
    assert_eq!((badges[1].kind.as_str(), badges[1].title.as_str()), ("staff", "Kick Staff"));
    // A one-month subscriber with only a 6-month image gets no image; 0 months counts as 1.
    let six = [crate::api::SubBadge { months: 6.0, url: SUB_BADGE_6.into() }];
    let one = json!([{ "type": "subscriber", "count": 1 }]);
    assert_eq!(crate::events::kick_badges(Some(&one), &six)[0].url, None);
    let first = [crate::api::SubBadge { months: 1.0, url: SUB_BADGE_1.into() }];
    let zero = json!([{ "type": "subscriber", "count": 0 }]);
    assert_eq!(crate::events::kick_badges(Some(&zero), &first)[0].url.as_deref(), Some(SUB_BADGE_1));
}

#[tokio::test]
async fn celebrations_carry_the_months() {
    let _l = ru();
    let ctx = Ctx::new();
    let chat = ctx.known_chat();
    let cels = frames("ChatMessageEvent", |d| d["type"] == "celebration");
    assert!(cels.len() >= 3);
    for f in &cels {
        chat.handle_frame(&f.text);
    }
    let pushed = ctx.sink.pushed();
    for (m, f) in pushed.iter().zip(&cels) {
        let c = &f.data["metadata"]["celebration"];
        let months = c["total_months"].as_u64().unwrap_or(0);
        let want = if c["type"].as_str().unwrap().to_lowercase().contains("subscri") {
            ev("sub", &if months > 0 { format!("Подписка · {months} мес.") } else { "Подписка".into() })
        } else {
            None
        };
        assert_eq!(m.event, want);
        assert_eq!(text_of(&m.parts), f.data["content"].as_str().unwrap());
    }
    assert!(pushed.iter().any(|m| m.event.as_ref().is_some_and(|e| e.label == "Подписка · 20 мес.")));
}

#[tokio::test]
async fn broken_frames_do_not_break_parsing() {
    let _l = ru();
    let ctx = Ctx::new();
    let chat = ctx.known_chat();
    chat.handle_frame(r#"{"event":"App\\Events\\ChatMessageEvent","data":"{не json"}"#);
    chat.handle_frame(r#"{"event":"App\\Events\\ChatMessageEvent","data":"{}"}"#);
    chat.handle_frame(r#"{"event":"App\\Events\\MessageDeletedEvent","data":"{\"message\":null}"}"#);
    chat.handle_frame(r#"{"data":"{}"}"#);
    chat.handle_frame("null");
    chat.handle_frame("не json");
    chat.handle_frame(r#"{"event":"App\\Events\\UserBannedEvent","data":"[]"}"#);
    chat.handle_frame(&make(
        "App\\Events\\ChatMessageEvent",
        json!({ "id": "x1", "content": "привет", "sender": null }),
        "chatrooms.1.v2",
    ));
    let pushed = ctx.sink.pushed();
    let chat_msg = pushed.iter().find(|m| m.id == "kk:x1").unwrap();
    assert_eq!(chat_msg.user.name, "???");
    assert_eq!(chat_msg.user.id.as_deref(), Some(""));
    assert_eq!(chat_msg.parts, vec![Part::text("привет")]);
    assert_eq!(pushed.len(), 1);
    assert!(ctx.sink.removed().is_empty());
}

#[tokio::test]
async fn subscriptions_and_gifted_subscriptions() {
    let _l = ru();
    let ctx = Ctx::new();
    let chat = ctx.known_chat();
    let subs = frames("SubscriptionEvent", any);
    for f in &subs {
        chat.handle_frame(&f.text);
    }
    let pushed = ctx.sink.pushed();
    assert_eq!(pushed.iter().map(|m| m.event.clone()).collect::<Vec<_>>(), vec![ev("sub", "Подписка"); subs.len()]);
    let slot = NOW / 10_000;
    let name = subs[0].data["username"].as_str().unwrap();
    assert_eq!(pushed[0].id, format!("kk:ev:sub:1:{name}:1:{slot}"));
    assert_eq!(pushed[0].user.id, None);
    let gifts = frames("GiftedSubscriptionsEvent", any);
    for f in &gifts {
        chat.handle_frame(&f.text);
    }
    let pushed = ctx.sink.pushed();
    let g = &pushed[pushed.len() - gifts.len()..];
    assert_eq!(g[0].user.name, gifts[0].data["gifter_username"].as_str().unwrap());
    assert_eq!(g[0].event, gift("Дарит 5 подписок"));
    assert_eq!(g[0].id, format!("kk:ev:gift:{}", gifts[0].data["correlation_id"].as_str().unwrap()));
    assert_eq!(g[1].event, gift("Дарит 1 подписку"));
}

#[tokio::test]
async fn subscription_months_and_gift_fallbacks() {
    let _l = ru();
    let ctx = Ctx::new();
    let chat = ctx.known_chat();
    chat.handle_frame(&make(
        "App\\Events\\SubscriptionEvent",
        json!({ "username": "Ann", "months": "3" }),
        "chatrooms.1.v2",
    ));
    chat.handle_frame(&make(
        "GiftedSubscriptionsEvent",
        json!({ "gifter_username": "@Bob", "gifted_total": 2 }),
        "chatroom_1",
    ));
    chat.handle_frame(&make("GiftedSubscriptionsEvent", json!({}), "chatroom_1"));
    let slot = NOW / 10_000;
    let p = ctx.sink.pushed();
    assert_eq!(
        (p[0].id.as_str(), p[0].event.clone()),
        (format!("kk:ev:sub:1:ann:3:{slot}").as_str(), ev("sub", "Подписка · 3 мес."))
    );
    assert_eq!((p[1].id.as_str(), p[1].user.name.as_str()), (format!("kk:ev:gift:1:@bob:2:{slot}").as_str(), "Bob"));
    assert_eq!(p[1].event, gift("Дарит 2 подписки"));
    // Nothing known: one subscription from "Kick", with the original's "undefined" in the id.
    assert_eq!(
        (p[2].id.as_str(), p[2].user.name.as_str()),
        (format!("kk:ev:gift:1:undefined:1:{slot}").as_str(), "Kick")
    );
}

#[tokio::test]
async fn gift_chunks_hash_the_details_as_kick_wrote_them() {
    let _l = ru();
    let ctx = Ctx::new();
    let chat = ctx.known_chat();
    // Key order is Kick's, not alphabetical: the hash must match the one computed from the raw text.
    let data = r#"{"correlation_id":"c9","gifted_usernames":["a","b","c"],"gifter_username":"g","chunk_details":{"total_chunks":3,"chunk_index":1}}"#;
    let frame = json!({ "event": "GiftedSubscriptionsEvent", "channel": "chatroom_1", "data": data }).to_string();
    chat.handle_frame(&frame);
    let want = crate::js::hash36(r#"{"total_chunks":3,"chunk_index":1}"#);
    assert_eq!(ctx.sink.pushed()[0].id, format!("kk:ev:gift:c9:{want}"));
    assert_eq!(ctx.sink.pushed()[0].event, gift("Дарит 3 подписки"));
}

#[tokio::test(start_paused = true)]
async fn channel_subscription_waits_for_the_chat_one() {
    let _l = ru();
    let ctx = Ctx::new();
    let chat = ctx.known_chat();
    let cse = frame("ChannelSubscriptionEvent", any);
    chat.handle_frame(&cse.text);
    chat.handle_frame(&frame("NewActivityFeedEvent", any).text);
    chat.handle_frame(&frame("NewSubscriberUpdatedEvent", any).text);
    settle().await;
    assert!(ctx.sink.pushed().is_empty());
    ctx.advance(3100).await;
    let p = ctx.sink.pushed();
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].event, ev("sub", "Подписка"));
    assert_eq!(p[0].user.name, cse.data["username"].as_str().unwrap());
    // The id was taken when the event arrived, not when it was shown.
    assert_eq!(p[0].id, format!("kk:ev:sub:1:{}:0:{}", cse.data["username"].as_str().unwrap(), NOW / 10_000));

    // The chat-side SubscriptionEvent (with months) also came: only it is shown.
    let name = "viewer_new";
    chat.handle_frame(&make(
        "App\\Events\\ChannelSubscriptionEvent",
        json!({ "user_ids": [1], "username": name, "channel_id": 2 }),
        "channel_2",
    ));
    chat.handle_frame(&make(
        "App\\Events\\SubscriptionEvent",
        json!({ "chatroom_id": 1, "username": name, "months": 7 }),
        "chatrooms.1.v2",
    ));
    ctx.advance(3100).await;
    let labels: Vec<String> = ctx.sink.pushed()[1..].iter().map(|m| m.event.clone().unwrap().label).collect();
    assert_eq!(labels, ["Подписка · 7 мес."]);

    // A gifted subscription is not a separate "Subscription" of its recipient.
    let gift = frame("GiftedSubscriptionsEvent", any);
    chat.handle_frame(&gift.text);
    let recipient = gift.data["gifted_usernames"][0].as_str().unwrap();
    chat.handle_frame(&make("App\\Events\\ChannelSubscriptionEvent", json!({ "username": recipient }), "channel_2"));
    ctx.advance(3100).await;
    let labels: Vec<String> = ctx.sink.pushed()[2..].iter().map(|m| m.event.clone().unwrap().label).collect();
    assert_eq!(labels, ["Дарит 5 подписок"]);

    // A chat-side subscription older than 15 s no longer suppresses the channel-side one.
    chat.handle_frame(&make(
        "App\\Events\\SubscriptionEvent",
        json!({ "username": "Late", "months": 2 }),
        "chatrooms.1.v2",
    ));
    ctx.advance(16_000).await;
    chat.handle_frame(&make("App\\Events\\ChannelSubscriptionEvent", json!({ "username": "late" }), "channel_2"));
    ctx.advance(3100).await;
    let last = ctx.sink.pushed().last().cloned().unwrap();
    assert_eq!((last.user.name.as_str(), last.event), ("late", ev("sub", "Подписка")));
}

#[tokio::test(start_paused = true)]
async fn stopping_cancels_waiting_channel_subscriptions() {
    let _l = ru();
    let ctx = Ctx::new();
    let chat = ctx.known_chat();
    chat.handle_frame(&frame("ChannelSubscriptionEvent", any).text);
    streamchat_core::Connector::stop(&*chat);
    ctx.advance(5000).await;
    assert!(ctx.sink.pushed().is_empty());
}

#[tokio::test]
async fn kicks_gifts_with_amount_message_and_colour() {
    let _l = ru();
    let ctx = Ctx::new();
    let chat = ctx.known_chat();
    let ks = frames("KicksGifted", any);
    for f in &ks {
        chat.handle_frame(&f.text);
    }
    chat.handle_frame(&frame("KicksLeaderboardUpdated", any).text);
    chat.handle_frame(&frame("GiftsLeaderboardUpdated", any).text);
    let pushed = ctx.sink.pushed();
    assert_eq!(pushed.len(), ks.len());
    for (m, f) in pushed.iter().zip(&ks) {
        let d = &f.data;
        assert_eq!(m.id, format!("kk:ev:kicks:{}", d["gift_transaction_id"].as_str().unwrap()));
        assert_eq!(
            m.event,
            ev("superchat", &format!("Kicks · {} · {}", d["gift"]["name"].as_str().unwrap(), d["gift"]["amount"]))
        );
        assert_eq!(m.user.name, d["sender"]["username"].as_str().unwrap());
        assert_eq!(m.user.id.as_deref(), Some(d["sender"]["id"].to_string().as_str()));
        assert_eq!(m.user.color, d["sender"]["username_color"].as_str().unwrap());
        assert_eq!(text_of(&m.parts), d["message"].as_str().unwrap());
    }
}

#[tokio::test]
async fn kicks_without_transaction_or_gift_name() {
    let _l = ru();
    let ctx = Ctx::new();
    let chat = ctx.known_chat();
    let d = json!({ "sender": { "username": "Ann", "username_color": "red" }, "amount": 0, "gift": { "name": "" } });
    chat.handle_frame(&make("KickGifted", d.clone(), "channel_2"));
    chat.handle_frame(&make("KickGifted", d, "channel_2"));
    let p = ctx.sink.pushed();
    let slot = NOW / 10_000;
    assert_eq!(p[0].id, format!("kk:ev:kicks:1:ann:0:{slot}"));
    assert_eq!(p[1].id, format!("kk:ev:kicks:1:ann:0:{slot}:1"));
    assert_eq!(p[0].event, ev("superchat", "Kicks · 0"));
    assert_eq!(p[0].user.color, streamchat_core::util::name_color("Ann"));
    assert_eq!(p[0].user.id, None);
    assert!(p[0].parts.is_empty());

    // `gift.amount ?? amount`: an explicit `null` is written into the id, a missing one as "undefined".
    chat.handle_frame(&make("KicksGifted", json!({ "sender": { "username": "Bo" }, "amount": null }), "channel_2"));
    chat.handle_frame(&make("KicksGifted", json!({ "sender": { "username": "Cy" }, "gift": {} }), "channel_2"));
    let p = ctx.sink.pushed();
    assert_eq!(p[2].id, format!("kk:ev:kicks:1:bo:null:{slot}"));
    assert_eq!(p[3].id, format!("kk:ev:kicks:1:cy:undefined:{slot}"));
    assert_eq!(p[2].event, ev("superchat", "Kicks"));
}

#[tokio::test]
async fn rewards_with_title_colour_and_viewer_text() {
    let _l = ru();
    let ctx = Ctx::new();
    let chat = ctx.known_chat();
    let f = frame("RewardRedeemedEvent", any);
    chat.handle_frame(&f.text);
    chat.handle_frame(&make(
        "RewardRedeemedEvent",
        json!({ "reward_title": "Скажи привет", "user_id": 5, "channel_id": 2, "username": "viewer_r",
                "user_input": "привет всем", "reward_background_color": "not-a-color" }),
        "chatroom_1",
    ));
    let p = ctx.sink.pushed();
    let d = &f.data;
    assert_eq!(
        p[0].event,
        Some(EventInfo {
            kind: "reward".into(),
            label: format!("Награда · {}", d["reward_title"].as_str().unwrap()),
            color: Some(d["reward_background_color"].as_str().unwrap().into()),
            gift: false,
        })
    );
    assert!(p[0].parts.is_empty());
    assert_eq!(p[1].event, ev("reward", "Награда · Скажи привет"));
    assert_eq!(p[1].parts, vec![Part::text("привет всем")]);
    assert_eq!(p[1].user.id.as_deref(), Some("5"));
    let slot = NOW / 10_000;
    assert_eq!(p[1].id, format!("kk:ev:reward:1:viewer_r:{}:{slot}", crate::js::hash36("Скажи привет\nпривет всем")));
}

#[tokio::test]
async fn raids_count_viewers() {
    let _l = ru();
    let ctx = Ctx::new();
    let chat = ctx.known_chat();
    chat.handle_frame(&frame("StreamHostEvent", any).text);
    chat.handle_frame(&frame("StreamHostedEvent", any).text);
    let p = ctx.sink.pushed();
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].event, ev("raid", "Рейд · 103 зрителя"));
    assert_eq!(p[0].id, format!("kk:ev:raid:1:viewer370:{}", NOW / 10_000));
}

#[tokio::test]
async fn other_events_show_nothing() {
    let _l = ru();
    let ctx = Ctx::new();
    let chat = ctx.known_chat();
    let skip = [
        "PinnedMessageCreatedEvent",
        "PinnedMessageDeletedEvent",
        "ChatroomUpdatedEvent",
        "ChatSettingsChanged",
        "StopStreamBroadcast",
        "StreamerIsLive",
        "GoalProgressUpdateEvent",
        "EventParticipantLeft",
        "ChatMessageSentEvent",
        "UserUnbannedEvent",
        "StreamHostedEvent",
        "KicksLeaderboardUpdated",
        "GiftsLeaderboardUpdated",
        "NewSubscriberUpdatedEvent",
    ];
    let fs: Vec<Frame> = frames_all().into_iter().filter(|f| skip.contains(&f.event.as_str())).collect();
    assert_eq!(fs.iter().map(|f| f.event.as_str()).collect::<HashSet<_>>().len(), skip.len());
    for f in &fs {
        chat.handle_frame(&f.text);
    }
    assert!(
        ctx.sink.pushed().is_empty() && ctx.sink.removed().is_empty() && ctx.sink.cleared.lock().unwrap().is_empty()
    );
}

#[tokio::test(start_paused = true)]
async fn whole_recording_in_a_row() {
    let _l = ru();
    let ctx = Ctx::new();
    let chat = ctx.known_chat();
    for f in frames_all() {
        chat.handle_frame(&f.text);
    }
    ctx.advance(3100).await;
    // 17 messages, 3 Kicks, a reward, 2 subscriptions, 2 gifted subscriptions, a raid, a channel subscription.
    let p = ctx.sink.pushed();
    assert_eq!(p.len(), 27);
    assert_eq!(p.iter().map(|m| m.id.as_str()).collect::<HashSet<_>>().len(), p.len());
    for m in &p {
        assert!(m.id.starts_with("kk:") && !m.user.name.is_empty());
    }
    assert_eq!(ctx.sink.removed().len(), 7);
}

#[tokio::test]
async fn deletions_by_moderators_and_by_kicks_ai() {
    let _l = ru();
    let ctx = Ctx::new();
    let chat = ctx.known_chat();
    let fs = frames("MessageDeletedEvent", any);
    for f in &fs {
        chat.handle_frame(&f.text);
    }
    let want: Vec<(Selector, Reason)> = fs
        .iter()
        .map(|f| {
            let id = format!("kk:{}", f.data["message"]["id"].as_str().unwrap());
            (Selector::Id { id }, if f.data["aiModerated"] == true { Reason::AI } else { Reason::DELETED })
        })
        .collect();
    assert_eq!(ctx.sink.removed(), want);
    let mut kinds: Vec<ReasonKind> = want.iter().map(|(_, r)| r.kind).collect();
    kinds.sort_by_key(|k| format!("{k:?}"));
    assert_eq!(kinds, [ReasonKind::Ai, ReasonKind::Ai, ReasonKind::Deleted, ReasonKind::Deleted]);
    // `aiModerated` may also come as the string "true".
    chat.handle_frame(&make(
        "App\\Events\\MessageDeletedEvent",
        json!({ "message": { "id": "m1" }, "aiModerated": "true" }),
        "chatrooms.1.v2",
    ));
    assert_eq!(ctx.sink.removed().last().unwrap().1, Reason::AI);
}

#[tokio::test]
async fn bans_and_timeouts() {
    let _l = ru();
    let ctx = Ctx::new();
    let chat = ctx.known_chat();
    let fs = frames("UserBannedEvent", any);
    for f in &fs {
        chat.handle_frame(&f.text);
    }
    let want: Vec<(Selector, Reason)> = fs
        .iter()
        .map(|f| {
            let d = &f.data;
            let sel = Selector::User {
                platform: Platform::Kick,
                channel: Some("some-streamer".into()),
                user_id: d["user"]["id"].to_string(),
            };
            let reason =
                if d["permanent"] == true { Reason::BAN } else { Reason::timeout(d["duration"].as_f64().unwrap()) };
            (sel, reason)
        })
        .collect();
    assert_eq!(ctx.sink.removed(), want);
    assert_eq!(ctx.sink.removed().iter().map(|(_, r)| r.minutes).collect::<Vec<_>>(), [None, Some(10), Some(5)]);
}

#[test]
fn ban_reasons() {
    let now = NOW;
    let in_30 = now + 30 * 60_000;
    let iso = |ms: u64| {
        // Kick's format, built by hand: 2026-10-01T01:30:00Z is NOW.
        let secs = (ms - NOW) / 1000;
        format!("2026-10-01T{:02}:{:02}:{:02}Z", 1 + (30 * 60 + secs) / 3600, ((30 * 60 + secs) % 3600) / 60, secs % 60)
    };
    assert_eq!(ban_reason(&json!({ "permanent": false, "expires_at": iso(in_30) }), now), Reason::timeout(30.0));
    assert_eq!(ban_reason(&json!({ "permanent": false }), now), Reason { kind: ReasonKind::Timeout, minutes: None });
    assert_eq!(ban_reason(&json!({ "permanent": true, "duration": 5 }), now), Reason::BAN);
    assert_eq!(ban_reason(&json!({}), now), Reason::BAN);
    assert_eq!(ban_reason(&json!({ "duration": "0.2" }), now), Reason { kind: ReasonKind::Timeout, minutes: Some(1) });
    // Already expired: no minutes left, so it reads as a ban unless Kick said "not permanent".
    assert_eq!(ban_reason(&json!({ "expires_at": "2020-01-01T00:00:00Z" }), now), Reason::BAN);
}

#[tokio::test]
async fn refunded_kicks_are_removed() {
    let _l = ru();
    let ctx = Ctx::new();
    let chat = ctx.known_chat();
    let k = frame("KicksGifted", any);
    chat.handle_frame(&k.text);
    let tx = k.data["gift_transaction_id"].as_str().unwrap();
    // The shape follows Kick's SDK schema (not seen live yet): { gifted_transaction_id }.
    chat.handle_frame(&make("KicksGiftedDeleted", json!({ "gifted_transaction_id": tx }), "channel_2"));
    chat.handle_frame(&make("KicksGiftedDeleted", json!({}), "channel_2"));
    chat.handle_frame(&make("KicksGiftedDeleted", json!({ "gifted_transaction_id": { "x": 1 } }), "channel_2"));
    chat.handle_frame(&make(
        "KicksGiftedDeleted",
        json!({ "gifted_transaction_id": "", "sender": { "username": "x" }, "gift": { "amount": 1 } }),
        "channel_2",
    ));
    chat.handle_frame(&make(
        "KicksGiftedDeleted",
        json!({ "gifted_transaction_id": null, "gift_transaction_id": 77 }),
        "channel_2",
    ));
    assert_eq!(
        ctx.sink.removed(),
        vec![
            (Selector::Id { id: format!("kk:ev:kicks:{tx}") }, Reason::DELETED),
            (Selector::Id { id: "kk:ev:kicks:77".into() }, Reason::DELETED),
        ]
    );
    let p = ctx.sink.pushed();
    assert_eq!(p.len(), 1, "a refund is not shown as a new gift");
    assert_eq!(p[0].id, format!("kk:ev:kicks:{tx}"));
}

#[tokio::test]
async fn chat_clear() {
    let _l = ru();
    let ctx = Ctx::new();
    let chat = ctx.known_chat();
    chat.handle_frame(&make("App\\Events\\ChatroomClearEvent", json!({ "id": "c1" }), "chatrooms.1.v2"));
    assert_eq!(*ctx.sink.cleared.lock().unwrap(), vec![(Platform::Kick, "some-streamer".to_string())]);
}

#[tokio::test]
async fn event_ids_are_deterministic_per_ten_second_slot() {
    let _l = ru();
    let ctx = Ctx::new();
    let a = ctx.known_chat();
    let b = ctx.known_chat();
    // The same chat connected twice produces the same ids (the hub keeps one of each).
    let raid =
        make("App\\Events\\StreamHostEvent", json!({ "number_viewers": 1, "host_username": "R" }), "chatrooms.1.v2");
    a.handle_frame(&raid);
    b.handle_frame(&raid);
    // A second identical event in the same slot gets ":1"; a new slot starts over.
    a.handle_frame(&raid);
    ctx.clock.advance(10_000);
    a.handle_frame(&raid);
    let slot = NOW / 10_000;
    let ids: Vec<String> = ctx.sink.pushed().into_iter().map(|m| m.id).collect();
    assert_eq!(
        ids,
        [
            format!("kk:ev:raid:1:r:{slot}"),
            format!("kk:ev:raid:1:r:{slot}"),
            format!("kk:ev:raid:1:r:{slot}:1"),
            format!("kk:ev:raid:1:r:{}", slot + 1),
        ]
    );
    assert_eq!(ctx.sink.pushed()[0].event, ev("raid", "Рейд · 1 зритель"));
}

#[tokio::test]
async fn event_counters_forget_old_slots() {
    let _l = ru();
    let ctx = Ctx::new();
    let chat = ctx.known_chat();
    for i in 0..301 {
        chat.event_id(&format!("x:{i}"));
    }
    ctx.clock.advance(20_000);
    chat.event_id("y");
    assert_eq!(chat.state().event_counts.len(), 1);
}

#[tokio::test]
async fn third_party_emotes_use_the_channel_key() {
    let _l = ru();
    let ctx = Ctx::new();
    ctx.emotes.words.lock().unwrap().insert("KEKW".into(), "https://cdn.7tv.app/emote/C1/2x.webp".into());
    let chat = ctx.known_chat();
    let d = json!({ "id": "e1", "content": "KEKW да [emote:1:Kappa] да", "type": "message", "sender": { "id": 9, "username": "v" } });
    chat.handle_frame(&make("App\\Events\\ChatMessageEvent", d, "chatrooms.1.v2"));
    assert_eq!(
        ctx.sink.pushed()[0].parts,
        vec![
            Part::emote("KEKW", "https://cdn.7tv.app/emote/C1/2x.webp"),
            Part::text(" да "),
            Part::emote("Kappa", "https://files.kick.com/emotes/1/fullsize"),
            Part::text(" да"),
        ]
    );
    assert_eq!(ctx.emotes.keys.lock().unwrap().last().cloned().flatten().as_deref(), Some("kick:3"));
}

#[tokio::test]
async fn english_labels() {
    let _l = lang(Lang::En);
    let ctx = Ctx::new();
    let chat = ctx.known_chat();
    chat.handle_frame(&make("App\\Events\\StreamHostEvent", json!({ "number_viewers": 1, "host_username": "R" }), "x"));
    chat.handle_frame(&make("GiftedSubscriptionsEvent", json!({ "gifter_username": "g", "gifted_total": 5 }), "x"));
    chat.handle_frame(&make("App\\Events\\SubscriptionEvent", json!({ "username": "s", "months": 2 }), "x"));
    let labels: Vec<String> = ctx.sink.pushed().into_iter().map(|m| m.event.unwrap().label).collect();
    assert_eq!(labels, ["Raid · 1 viewer", "Gifts 5 subs", "Subscription · 2 months"]);
}
