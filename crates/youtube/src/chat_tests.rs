//! The chat reader on recorded `get_live_chat` answers (`tests/fixtures/youtube-*`: viewer names
//! and channel ids replaced, tracking fields removed). `youtube-history.jsonl` is a run of answers
//! (the first one is the chat history), `youtube-moderated.jsonl` holds gifts, an approved message,
//! deletions and bans, `youtube-items.json` single items.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::chat::{ChatReader, ChatSetup};
use crate::context::YouTube;
use crate::testkit::{Kit, NOW, fresh, history, items, moderated};

const SHOWN: &[&str] = &[
    "liveChatTextMessageRenderer",
    "liveChatPaidMessageRenderer",
    "liveChatPaidStickerRenderer",
    "liveChatMembershipItemRenderer",
    "giftMessageViewModel",
    "liveChatSponsorshipsGiftRedemptionAnnouncementRenderer",
    "liveChatSponsorshipsGiftPurchaseAnnouncementRenderer",
];

fn actions_of(res: &Value) -> Vec<Value> {
    res["continuationContents"]["liveChatContinuation"]["actions"].as_array().cloned().unwrap_or_default()
}

fn response(actions: Vec<Value>) -> Value {
    json!({ "continuationContents": { "liveChatContinuation": {
        "continuations": [{ "invalidationContinuationData": { "continuation": "next", "timeoutMs": 5000 } }],
        "actions": actions } } })
}

fn add(item: Value) -> Value {
    json!({ "addChatItemAction": { "item": item } })
}

fn type_of(item: &Value) -> &str {
    item.as_object().and_then(|o| o.keys().next()).map_or("", String::as_str)
}

fn body_of(item: &Value) -> &Value {
    item.as_object().and_then(|o| o.values().next()).unwrap_or(&Value::Null)
}

fn yt_id(item: &Value) -> String {
    format!("yt:{}", body_of(item)["id"].as_str().unwrap())
}

/// Items of an answer that should be shown, in order.
fn shown_items(res: &Value) -> Vec<Value> {
    actions_of(res)
        .into_iter()
        .filter_map(|a| a.get("addChatItemAction").map(|x| x["item"].clone()))
        .filter(|i| SHOWN.contains(&type_of(i)))
        .collect()
}

fn text(parts: &Value) -> String {
    parts.as_array().unwrap().iter().filter(|p| p["t"] == "text").map(|p| p["v"].as_str().unwrap()).collect()
}

fn item_ms(item: &Value) -> i64 {
    body_of(item)["timestampUsec"]
        .as_str()
        .and_then(|s| s.parse::<f64>().ok())
        .map_or(0, |u| (u / 1000.0).round() as i64)
}

struct Chat {
    kit: Kit,
    yt: Arc<YouTube>,
}

impl Chat {
    fn new() -> Chat {
        let kit = Kit::new();
        let yt = YouTube::new(kit.svc.clone());
        Chat { kit, yt }
    }

    fn reader(&self, video: &str, since: i64) -> Arc<ChatReader> {
        let setup = ChatSetup {
            title: String::new(),
            upcoming: false,
            since,
            unconfirmed: false,
            channel_label: "Канал".into(),
            source: "youtube:UCfixture0001xxxxxxxxxxx".into(),
            on_change: Box::new(|| {}),
            on_end: Box::new(|_| {}),
        };
        ChatReader::new(self.yt.clone(), video, setup)
    }
}

fn is_viewer(name: &str) -> bool {
    name.strip_prefix("@viewer").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

#[tokio::test]
async fn every_message_after_connecting_is_shown() {
    let c = Chat::new();
    let mut l = c.kit.listen();
    let chat = c.reader("fixture0001", 0);
    let all = history();
    chat.take(&all[0], false);
    for res in &all[1..] {
        assert!(chat.take(res, false).is_some(), "has a continuation");
    }
    let want: Vec<Value> = all.iter().flat_map(shown_items).collect();
    let pushed = l.pushed();
    assert_eq!(pushed.len(), want.len());
    assert_eq!(l.ids(), want.iter().map(yt_id).collect::<Vec<_>>());
    for m in &pushed {
        assert_eq!(m["platform"], "youtube");
        assert_eq!(m["channel"], "Канал");
        let name = m["user"]["name"].as_str().unwrap();
        assert!(is_viewer(name), "{name}");
        let id = m["user"]["id"].as_str().unwrap();
        assert!(crate::web::is_channel_id(id) || id.strip_prefix("name:").is_some_and(is_viewer), "{id}");
        let color = m["user"]["color"].as_str().unwrap();
        assert!(color.len() == 7 && color.starts_with('#'), "{color}");
        assert!(m["parts"].is_array() && m["user"]["badges"].is_array());
    }
    // A plain message reads as recorded (links and emoji are separate parts).
    let plain = want
        .iter()
        .find(|i| {
            type_of(i) == "liveChatTextMessageRenderer"
                && body_of(i)["message"]["runs"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|r| r.get("text").is_some() && r.get("navigationEndpoint").is_none())
        })
        .unwrap();
    let msg = pushed.iter().find(|m| m["id"] == yt_id(plain)).unwrap();
    let runs: String =
        body_of(plain)["message"]["runs"].as_array().unwrap().iter().map(|r| r["text"].as_str().unwrap()).collect();
    assert_eq!(msg["parts"], json!([{ "t": "text", "v": runs }]));
    assert_eq!(l.removed().len(), 1, "one deletion in the recording");
}

#[tokio::test]
async fn emoji_standard_ones_keep_the_character_custom_ones_are_learned() {
    let c = Chat::new();
    let mut l = c.kit.listen();
    let chat = c.reader("fixture0002", 0);
    for res in history() {
        chat.take(&res, false);
    }
    let parts: Vec<Value> =
        l.pushed().iter().flat_map(|m| m["parts"].as_array().cloned().unwrap()).filter(|p| p["t"] == "emote").collect();
    let std = parts.iter().find(|p| p["emoji"] == true).expect("a standard emoji");
    let custom = parts.iter().find(|p| p["emoji"] == false).expect("a custom emoji");
    assert!(std["char"].as_str().is_some_and(|c| !c.contains('/')));
    assert!(std["url"].as_str().unwrap().starts_with("https://"));
    let name = custom["name"].as_str().unwrap();
    assert!(name.len() > 2 && name.starts_with(':') && name.ends_with(':'));
    let url = custom["url"].as_str().unwrap();
    assert!(url.starts_with("https://yt") && url.contains(".ggpht.com/"), "{url}");
    assert_eq!(c.kit.emotes.learned.lock().get(name).map(String::as_str), Some(url));
    // A channel emoji written as text (happens in Super Chats) becomes the image.
    let item = json!({ "liveChatTextMessageRenderer": { "id": "TXT-EMOJI", "timestampUsec": (NOW * 1000).to_string(),
        "authorName": { "simpleText": "@viewer01" }, "authorExternalChannelId": "UCfixture0001xxxxxxxxxxx",
        "message": { "runs": [{ "text": format!("ну {name} да") }] } } });
    chat.take(&response(vec![add(item)]), false);
    let last = l.pushed().last().cloned().unwrap();
    assert_eq!(
        last["parts"],
        json!([{ "t": "text", "v": "ну " }, { "t": "emote", "name": name, "url": url }, { "t": "text", "v": " да" }])
    );
}

#[tokio::test]
async fn placeholders_tickers_notices_and_unknown_actions_are_not_shown() {
    let c = Chat::new();
    let mut l = c.kit.listen();
    let chat = c.reader("fixture0003", 0);
    let mut odd: Vec<Value> = history()
        .iter()
        .chain(moderated().iter())
        .flat_map(actions_of)
        .filter(|a| a.get("addChatItemAction").is_none_or(|x| !SHOWN.contains(&type_of(&x["item"]))))
        .filter(|a| {
            ["removeChatItemAction", "removeChatItemByAuthorAction", "replaceChatItemAction"]
                .iter()
                .all(|k| a.get(*k).is_none())
        })
        .collect();
    assert!(odd.iter().any(|a| type_of(&a["addChatItemAction"]["item"]) == "liveChatPlaceholderItemRenderer"));
    assert!(odd.iter().any(|a| a.get("addLiveChatTickerItemAction").is_some()));
    assert!(odd.iter().any(|a| a.get("addBannerToLiveChatCommand").is_some()));
    odd.extend([
        add(Value::Null),
        add(json!({})),
        json!({ "addChatItemAction": {} }),
        json!({ "unknownAction": { "x": 1 } }),
    ]);
    chat.take(&response(odd), false);
    assert!(l.pushed().is_empty());
    assert!(l.removed().is_empty());
}

#[tokio::test]
async fn no_continuation_or_a_replay_continuation_ends_the_chat() {
    let c = Chat::new();
    let chat = c.reader("fixture0004", 0);
    assert_eq!(chat.take(&json!({}), false), None);
    assert_eq!(
        chat.take(&json!({ "continuationContents": { "liveChatContinuation": { "actions": [] } } }), false),
        None
    );
    let replay = json!({ "continuationContents": { "liveChatContinuation": {
        "continuations": [{ "liveChatReplayContinuationData": { "continuation": "x" } }], "actions": [] } } });
    assert_eq!(chat.take(&replay, false), None);
    assert_eq!(chat.take(&history()[1], false).unwrap().continuation, "fixture-continuation-1");
}

// ---- history

#[tokio::test]
async fn started_mid_stream_old_messages_are_not_shown_new_ones_are() {
    let c = Chat::new();
    let mut l = c.kit.listen();
    let chat = c.reader("fixture0005", 0);
    let all = history();
    chat.take(&fresh(&all[0], 2000), true);
    assert!(l.pushed().is_empty());
    chat.take(&fresh(&all[1], 0), false);
    assert_eq!(l.pushed().len(), shown_items(&all[1]).len());
}

/// Times as the reader sees them: an item's own, or the previous item's for gifts (which have none).
fn times(items: &[Value]) -> Vec<i64> {
    let mut last = 0;
    items
        .iter()
        .map(|i| {
            let t = item_ms(i);
            if t != 0 {
                last = t;
            }
            if t != 0 { t } else { last }
        })
        .collect()
}

#[tokio::test]
async fn stream_found_while_running_everything_since_the_last_check_is_shown() {
    let res = fresh(&history()[0], 1000);
    let items = shown_items(&res);
    let times = times(&items);
    let since = times[times.len() / 2];
    let c = Chat::new();
    let mut l = c.kit.listen();
    c.reader("fixture0006", since).take(&res, true);
    let want: Vec<String> = items.iter().zip(&times).filter(|(_, t)| **t > since).map(|(i, _)| yt_id(i)).collect();
    assert!(want.len() > 5 && want.len() < items.len());
    assert_eq!(l.ids(), want);
}

#[tokio::test]
async fn history_older_than_three_minutes_is_never_shown() {
    let res = fresh(&history()[0], 4 * 60_000);
    let c = Chat::new();
    let mut l = c.kit.listen();
    c.reader("fixture0007", NOW as i64 - 60 * 60_000).take(&res, true);
    assert!(l.pushed().is_empty());
}

#[tokio::test]
async fn reconnecting_to_the_same_stream_shows_only_what_was_not_shown() {
    let c = Chat::new();
    let all = history();
    let first = fresh(&all[0], 5000);
    let a = c.reader("fixtureRECN", 0);
    let mut la = c.kit.listen();
    a.take(&first, false);
    let shown_before = la.pushed().len();
    a.stop();
    // The new connection's history: the old items plus those missed while reconnecting.
    let missed = shown_items(&fresh(&all[2], 0));
    let mut actions = actions_of(&first);
    actions.extend(missed.iter().cloned().map(add));
    let b = c.reader("fixtureRECN", 0);
    let mut lb = c.kit.listen();
    b.take(&response(actions), true);
    assert!(shown_before > 50);
    assert_eq!(lb.ids(), missed.iter().map(yt_id).collect::<Vec<_>>());
}

#[tokio::test]
async fn after_a_restart_only_unseen_items_are_shown_and_a_stale_record_is_ignored() {
    let res = fresh(&history()[0], 3000);
    let items = shown_items(&res);
    let half = items.len() / 2;
    let last_ts = item_ms(&items[half - 1]);
    let ids: Vec<String> = items[..half].iter().map(yt_id).collect();
    let kit = Kit::new();
    kit.svc.store.save(
        "yt-seen",
        &json!({
            "fixtureDISK": { "ts": last_ts, "ids": ids, "at": NOW - 30_000 },
            "fixtureOLDD": { "ts": last_ts, "ids": ids, "at": NOW - 5 * 60_000 },
        }),
    );
    let c = Chat { yt: YouTube::new(kit.svc.clone()), kit };
    let mut la = c.kit.listen();
    c.reader("fixtureDISK", 0).take(&res, true);
    assert_eq!(la.ids(), items[half..].iter().map(yt_id).collect::<Vec<_>>());
    let mut lb = c.kit.listen();
    c.reader("fixtureOLDD", 0).take(&res, true);
    assert!(lb.pushed().is_empty());
    c.yt.flush_seen();
    let saved = c.kit.svc.store.load("yt-seen").unwrap();
    let last = yt_id(items.last().unwrap());
    assert!(saved["fixtureDISK"]["ids"].as_array().unwrap().iter().any(|x| *x == last), "shown items are saved");
}

// ---- moderation

#[tokio::test]
async fn deleted_messages_say_deleted_and_author_removals_say_ban() {
    let c = Chat::new();
    let mut l = c.kit.listen();
    let chat = c.reader("fixture0010", 0);
    let recorded = moderated();
    for res in &recorded {
        chat.take(res, false);
    }
    let acts: Vec<Value> = recorded.iter().flat_map(actions_of).collect();
    let dels: Vec<Value> = acts
        .iter()
        .filter_map(|a| a.get("removeChatItemAction"))
        .map(
            |d| json!({ "id": format!("yt:{}", d["targetItemId"].as_str().unwrap()), "reason": { "type": "deleted" } }),
        )
        .collect();
    let bans: Vec<Value> = acts
        .iter()
        .filter_map(|a| a.get("removeChatItemByAuthorAction"))
        .map(|d| json!({ "platform": "youtube", "userId": d["externalChannelId"], "reason": { "type": "ban" } }))
        .collect();
    assert_eq!(dels.len(), 5);
    assert_eq!(bans.len(), 5);
    let removed = l.removed();
    assert_eq!(removed.iter().filter(|r| r.get("id").is_some()).cloned().collect::<Vec<_>>(), dels);
    assert_eq!(removed.iter().filter(|r| r.get("id").is_none()).cloned().collect::<Vec<_>>(), bans);
    // The banned viewer had written: those messages were shown (the hub removes them by user id).
    assert!(l.pushed().iter().any(|m| m["user"]["id"] == bans[0]["userId"]));
}

#[tokio::test]
async fn old_style_deletions() {
    let c = Chat::new();
    let mut l = c.kit.listen();
    c.reader("fixture0011", 0).take(
        &response(vec![
            json!({ "markChatItemAsDeletedAction": { "targetItemId": "OLD-1", "deletedStateMessage": { "runs": [{ "text": "[сообщение удалено]" }] } } }),
            json!({ "markChatItemsByAuthorAsDeletedAction": { "externalChannelId": "UCfixture0001xxxxxxxxxxx" } }),
        ]),
        false,
    );
    assert_eq!(
        l.removed(),
        [
            json!({ "id": "yt:OLD-1", "reason": { "type": "deleted" } }),
            json!({ "platform": "youtube", "userId": "UCfixture0001xxxxxxxxxxx", "reason": { "type": "ban" } }),
        ]
    );
}

// ---- held messages (replaceChatItemAction)

fn text0() -> Value {
    shown_items(&history()[1])[0].clone()
}

fn placeholder() -> Value {
    actions_of(&history()[0])
        .into_iter()
        .map(|a| a["addChatItemAction"]["item"].clone())
        .find(|i| type_of(i) == "liveChatPlaceholderItemRenderer")
        .unwrap()
}

fn replace(target: &str, item: Value) -> Value {
    json!({ "replaceChatItemAction": { "targetItemId": target, "replacementItem": item } })
}

#[tokio::test]
async fn a_recorded_replacement_of_a_shown_message_is_not_shown_again() {
    let c = Chat::new();
    let mut l = c.kit.listen();
    let res = &moderated()[0];
    c.reader("fixture0012", 0).take(res, false);
    let rep = actions_of(res).into_iter().find_map(|a| a.get("replaceChatItemAction").cloned()).unwrap();
    let ids = l.ids();
    let target = format!("yt:{}", rep["targetItemId"].as_str().unwrap());
    assert_eq!(ids.iter().filter(|id| **id == target).count(), 1);
    let unique: std::collections::HashSet<&String> = ids.iter().collect();
    assert_eq!(unique.len(), ids.len());
}

#[tokio::test]
async fn a_placeholder_replaced_by_the_real_message_is_shown_once_under_the_placeholder_id() {
    let c = Chat::new();
    let mut l = c.kit.listen();
    let chat = c.reader("fixture0013", 0);
    let ph = placeholder();
    let pid = body_of(&ph)["id"].as_str().unwrap().to_string();
    let real = text0();
    chat.take(&response(vec![add(ph)]), false);
    assert!(l.pushed().is_empty(), "the placeholder is not shown");
    chat.take(&response(vec![replace(&pid, real.clone())]), false);
    let pushed = l.pushed();
    assert_eq!(pushed.len(), 1);
    assert_eq!(pushed[0]["id"], format!("yt:{pid}"));
    let runs: String =
        body_of(&real)["message"]["runs"].as_array().unwrap().iter().map(|r| r["text"].as_str().unwrap()).collect();
    assert_eq!(text(&pushed[0]["parts"]), runs);
    // The same replacement again, and the message under its own id: no duplicates.
    chat.take(&response(vec![replace(&pid, real.clone()), add(real.clone())]), false);
    assert_eq!(l.pushed().len(), 1);
    // Deleting the message by its own id removes the one shown under the placeholder id too.
    let own = body_of(&real)["id"].as_str().unwrap().to_string();
    chat.take(&response(vec![json!({ "removeChatItemAction": { "targetItemId": own } })]), false);
    assert_eq!(
        l.removed(),
        [
            json!({ "id": format!("yt:{own}"), "reason": { "type": "deleted" } }),
            json!({ "id": format!("yt:{pid}"), "reason": { "type": "deleted" } })
        ]
    );
}

#[tokio::test]
async fn a_replacement_by_a_placeholder_or_without_a_target_does_nothing() {
    let c = Chat::new();
    let mut l = c.kit.listen();
    c.reader("fixture0014", 0).take(
        &response(vec![
            replace("X1", placeholder()),
            json!({ "replaceChatItemAction": { "replacementItem": text0() } }),
            json!({ "replaceChatItemAction": { "targetItemId": "X2" } }),
        ]),
        false,
    );
    assert!(l.pushed().is_empty());
}

#[tokio::test]
async fn a_replacement_in_the_history_passes_the_history_filter() {
    let c = Chat::new();
    let mut l = c.kit.listen();
    let chat = c.reader("fixture0015", NOW as i64 - 60_000);
    chat.take(&response(vec![replace("OLD-PH", fresh(&text0(), 10 * 60_000))]), true);
    assert!(l.pushed().is_empty(), "ten minutes old: not shown");
    let mut now = fresh(&text0(), 0);
    now["liveChatTextMessageRenderer"]["id"] = json!("NEW-REAL");
    chat.take(&response(vec![replace("NEW-PH", now)]), false);
    assert_eq!(l.ids(), ["yt:NEW-PH"]);
}

#[tokio::test]
async fn an_approved_message_is_not_shown_again_after_a_reconnect() {
    let c = Chat::new();
    let mut l = c.kit.listen();
    let real = fresh(&text0(), 1000);
    c.reader("fixtureAPPR", 0).take(&response(vec![add(placeholder()), replace("PH-1", real.clone())]), false);
    assert_eq!(l.ids(), ["yt:PH-1"]);
    // The new connection's history has the message under its own id (or replaced again).
    let b = c.reader("fixtureAPPR", 0);
    b.take(&response(vec![add(real.clone()), replace("PH-1", real)]), true);
    assert_eq!(l.ids(), ["yt:PH-1"]);
}

// ---- paid and special items

async fn one(item: &Value) -> Value {
    let c = Chat::new();
    let mut l = c.kit.listen();
    c.reader("fixture0020", 0).take(&response(vec![add(item.clone())]), false);
    l.pushed().first().cloned().unwrap()
}

#[tokio::test]
async fn super_chat_amount_colour_text_and_emoji() {
    let fx = items();
    let m = one(&fx["paid"]).await;
    // YouTube puts a no-break space into the amount: "5,00 R$".
    assert_eq!(m["event"], json!({ "type": "superchat", "label": "Super Chat · 5,00\u{a0}R$", "color": "#1de9b6" }));
    assert!(text(&m["parts"]).starts_with("hello everyone"));
    assert_eq!(m["parts"].as_array().unwrap().last().unwrap()["t"], "emote");
    assert_eq!(m["user"]["badges"][0]["type"], "member");
    let v2 = one(&fx["paidV2"]).await;
    assert_eq!(v2["event"]["type"], "superchat");
    let amount = fx["paidV2"]["liveChatPaidMessageRenderer"]["purchaseAmountText"]["simpleText"].as_str().unwrap();
    assert_eq!(v2["event"]["label"], format!("Super Chat · {amount}"));
    assert!(v2["event"]["color"].as_str().is_some_and(|c| c.len() == 7 && c.starts_with('#')));
}

#[tokio::test]
async fn super_sticker_is_a_big_image() {
    let m = one(&json!({ "liveChatPaidStickerRenderer": { "id": "STICKER-1", "timestampUsec": (NOW * 1000).to_string(),
        "authorName": { "simpleText": "@viewer01" }, "authorExternalChannelId": "UCfixture0001xxxxxxxxxxx",
        "purchaseAmountText": { "simpleText": "100,00 ₽" }, "moneyChipBackgroundColor": 4280191205u64,
        "sticker": { "thumbnails": [{ "url": "//lh3.googleusercontent.com/s1", "width": 40 }, { "url": "//lh3.googleusercontent.com/s2", "width": 80 }] } } }))
    .await;
    assert_eq!(
        m["parts"],
        json!([{ "t": "emote", "name": "sticker", "url": "https://lh3.googleusercontent.com/s2", "big": true }])
    );
    assert_eq!(m["event"], json!({ "type": "superchat", "label": "Super Sticker · 100,00 ₽", "color": "#1e88e5" }));
}

#[tokio::test]
async fn memberships_renewed_and_new() {
    let fx = items();
    let m = one(&fx["member"]).await;
    assert_eq!(m["event"], json!({ "type": "member", "label": "Спонсор (26 месяцев)" }));
    assert!(text(&m["parts"]).starts_with("that was close"));
    let nw = one(&fx["memberNew"]).await;
    assert_eq!(nw["event"], json!({ "type": "member", "label": "Добро пожаловать на уровень \"Page\"!" }));
    assert_eq!(nw["parts"], json!([]));
}

#[tokio::test]
async fn gifted_memberships_purchase_and_redemption() {
    let buy = one(&items()["giftPurchase"]).await;
    assert_eq!(buy["user"]["name"], "@viewer01");
    assert_eq!(buy["event"]["type"], "member");
    let label = buy["event"]["label"].as_str().unwrap();
    let (a, b, c) = (label.find("подарил"), label.find("50"), label.find("спонсорство"));
    assert!(a < b && b < c && a.is_some(), "{label}");
    let got = one(&json!({ "liveChatSponsorshipsGiftRedemptionAnnouncementRenderer": { "id": "REDEEM-1",
        "timestampUsec": (NOW * 1000).to_string(), "authorExternalChannelId": "UCfixture0002xxxxxxxxxxx",
        "authorName": { "simpleText": "@viewer02" },
        "message": { "runs": [{ "text": "получил(а) подарок от " }, { "text": "@viewer01", "bold": true }] } } }))
    .await;
    assert_eq!(got["event"], json!({ "type": "member", "label": "Спонсорство в подарок" }));
    assert_eq!(text(&got["parts"]), "получил(а) подарок от @viewer01");
}

#[tokio::test]
async fn gifts_trimmed_name_big_image_capitalized_label() {
    let c = Chat::new();
    let mut l = c.kit.listen();
    let chat = c.reader("fixture0021", 0);
    chat.take(&moderated()[0], false);
    chat.take(&response(vec![add(items()["gift"].clone())]), false);
    let gifts: Vec<Value> =
        l.pushed().into_iter().filter(|m| m["user"]["id"].as_str().is_some_and(|id| id.starts_with("name:"))).collect();
    assert_eq!(gifts.len(), 10);
    for g in &gifts {
        let name = g["user"]["name"].as_str().unwrap();
        assert!(is_viewer(name), "{name}");
        assert_eq!(g["user"]["id"], format!("name:{name}"));
        assert_eq!(g["parts"].as_array().unwrap().len(), 1);
        assert_eq!(g["parts"][0]["big"], true);
        let url = g["parts"][0]["url"].as_str().unwrap();
        assert!(url.starts_with("https://www.gstatic.com/") && url.contains("640"), "{url}");
        assert_eq!(g["event"]["type"], "superchat");
        let label = g["event"]["label"].as_str().unwrap();
        let first = label.chars().next().unwrap();
        assert_eq!(first.to_uppercase().next(), Some(first));
    }
    assert_eq!(gifts.last().unwrap()["event"]["label"], "Отправлен подарок \"Звезда\"");
}

#[tokio::test]
async fn sets_enabled_for_youtube_apply_after_custom_emoji() {
    let c = Chat::new();
    let mut l = c.kit.listen();
    c.kit.emotes.words.lock().insert("KEKW".into(), "https://cdn.7tv.app/emote/K1/2x.webp".into());
    let msg = |id: &str, t: &str| {
        response(vec![add(
            json!({ "liveChatTextMessageRenderer": { "id": id, "timestampUsec": (NOW * 1000).to_string(),
            "authorName": { "simpleText": "@viewer01" }, "authorExternalChannelId": "UCfixture0001xxxxxxxxxxx",
            "message": { "runs": [{ "text": t }] } } }),
        )])
    };
    let chat = c.reader("fixture0022", 0);
    chat.take(&msg("M1", "KEKW EZ привет"), false);
    assert_eq!(
        l.pushed().last().unwrap()["parts"],
        json!([{ "t": "emote", "name": "KEKW", "url": "https://cdn.7tv.app/emote/K1/2x.webp" }, { "t": "text", "v": " EZ привет" }])
    );
}

#[tokio::test]
async fn every_answer_goes_to_the_raw_event_log() {
    let c = Chat::new();
    let chat = c.reader("fixture0023", 0);
    let res = history()[1].clone();
    chat.take(&res, false);
    chat.take(&json!({}), false);
    let got = c.kit.raw.0.lock().clone();
    assert_eq!(got.len(), 2);
    assert_eq!(got[0].0, "youtube");
    assert_eq!(serde_json::from_str::<Value>(&got[0].1).unwrap(), res);
}

// ---- subtle points

#[tokio::test]
async fn gifts_without_a_time_take_the_time_of_the_previous_item() {
    let c = Chat::new();
    let mut l = c.kit.listen();
    let since = NOW as i64 - 60_000;
    let text_at = |id: &str, ms: i64| {
        let mut t = text0();
        t["liveChatTextMessageRenderer"]["id"] = json!(id);
        t["liveChatTextMessageRenderer"]["timestampUsec"] = json!((ms * 1000).to_string());
        add(t)
    };
    let gift = |id: &str| {
        let mut g = items()["gift"].clone();
        g["giftMessageViewModel"]["id"] = json!(id);
        add(g)
    };
    let history = vec![text_at("OLD", since - 1000), gift("G-OLD"), text_at("NEW", since + 1000), gift("G-NEW")];
    c.reader("fixture0030", since).take(&response(history), true);
    assert_eq!(l.ids(), ["yt:NEW", "yt:G-NEW"]);
}

#[tokio::test]
async fn late_items_up_to_90_seconds_behind_the_newest_shown_one_still_count_as_new() {
    let c = Chat::new();
    let mut l = c.kit.listen();
    let text_at = |id: &str, ms: i64| {
        let mut t = text0();
        t["liveChatTextMessageRenderer"]["id"] = json!(id);
        t["liveChatTextMessageRenderer"]["timestampUsec"] = json!((ms * 1000).to_string());
        add(t)
    };
    let now = NOW as i64;
    let a = c.reader("fixtureLATE", 0);
    a.take(&response(vec![text_at("SHOWN", now - 1000)]), false);
    a.stop();
    let history = vec![text_at("SHOWN", now - 1000), text_at("LATE", now - 61_000), text_at("TOO-LATE", now - 100_000)];
    c.reader("fixtureLATE", 0).take(&response(history), true);
    assert_eq!(l.ids(), ["yt:SHOWN", "yt:LATE"]);
}

#[tokio::test]
async fn a_computer_clock_minutes_ahead_does_not_hide_a_fresh_history() {
    let c = Chat::new();
    c.kit.http.on(
        "youtubei/v1/player",
        None,
        vec![crate::testkit::Reply::json(&json!({})).date("Fri, 04 Dec 2026 09:50:00 GMT")],
    );
    // The computer says 10:00, YouTube says 09:50.
    c.yt.video_info("dQw4w9WgXcQ").await.unwrap();
    assert_eq!(c.yt.yt_now(), NOW as i64 - 600_000 + 500);
    let mut l = c.kit.listen();
    // The stream was found 30 s ago (local clock), its history is a second old on YouTube's clock.
    let res = fresh(&history()[0], 600_000 + 1000);
    c.reader("fixtureSKEW", c.yt.to_yt(NOW - 30_000)).take(&res, true);
    assert!(!l.pushed().is_empty());
}
