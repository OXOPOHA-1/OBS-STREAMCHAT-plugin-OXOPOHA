//! One test per rule about what viewers see, with messages as the hub sends them.

use serde_json::{Value, json};
use streamchat_core::model::Message;

use super::*;
use crate::design::{EventClass, Role};

/// 2026-03-01 15:05 UTC.
const T: Now = 1_772_377_500_000.0;

/// What the hub sends for something Ann wrote on Twitch, changed by `with`.
fn twitch(id: &str, text: &str, with: Value) -> Value {
    let message = json!({
        "id": id, "platform": "twitch", "channel": "somechan",
        "user": { "id": "7", "name": "Ann", "color": "#FF7A45", "badges": [] },
        "parts": [{ "t": "text", "v": text }],
        "action": false, "ts": T as u64
    });
    merged(message, with)
}

fn merged(mut into: Value, with: Value) -> Value {
    for (key, value) in with.as_object().unwrap() {
        if into[key].is_object() && value.is_object() {
            into[key] = merged(into[key].take(), value.clone());
        } else {
            into[key] = value.clone();
        }
    }
    into
}

fn superchat(id: &str) -> Value {
    json!({
        "id": id, "platform": "youtube", "channel": "Канал",
        "user": { "id": "UCfixture0189xxxxxxxxxxx", "name": "@viewer191", "color": "#33d7c9",
                  "badges": [{ "type": "member", "url": "https://yt3.ggpht.com/x=s32-c-k", "title": "2" }] },
        "parts": [
            { "t": "text", "v": "Hey marina " },
            { "t": "emote", "name": ":backhand_index_pointing_right:", "emoji": true, "char": "👉",
              "url": "https://fonts.gstatic.com/s/e/notoemoji/15.1/1f449/72.png" }
        ],
        "event": { "type": "superchat", "label": "Super Chat · 4,99 $", "color": "#1de9b6" },
        "ts": T as u64
    })
}

fn chat() -> Chat {
    let mut c = Chat::new();
    c.event("init", &json!({ "history": [] }), T);
    c
}

/// A chat with these settings, as the pages get them.
fn chat_with(settings: Value) -> Chat {
    let mut c = chat();
    c.set_options(Options::read(&settings), T);
    c
}

fn say(c: &mut Chat, m: Value) {
    let at = m["ts"].as_f64().unwrap();
    c.event("msg", &m, at);
}

fn repeats(mode: &str) -> Value {
    json!({ "filters": { "antispam": { "enabled": false, "combo": mode, "comboWindow": 30 } } })
}

/// A message that says the same as others with the key `rk`, some seconds after the start.
fn repeat(id: &str, rk: &str, secs: u64) -> Value {
    twitch(id, "GG", json!({ "rk": rk, "ts": T as u64 + secs * 1000, "user": { "id": id, "name": id } }))
}

fn ids(c: &Chat) -> Vec<&str> {
    c.standing().iter().map(|s| s.line.id.as_str()).collect()
}

fn shown(c: &mut Chat, m: Value) -> bool {
    let before = c.standing().len();
    say(c, m);
    c.standing().len() > before
}

fn text_of(line: &Line) -> String {
    let piece = |p: &Piece| match p {
        Piece::Text(t) | Piece::Stars(t) => t.clone(),
        Piece::Picture(p) => format!("[{}]", p.name),
    };
    line.pieces.iter().map(piece).collect()
}

// ---- which messages are shown

#[test]
fn a_message_arrives_and_stands() {
    let mut c = chat();
    say(&mut c, twitch("tw:1", "hello", json!({})));
    let s = &c.standing()[0];
    assert_eq!((s.since, s.old, s.count, s.version), (T, false, 1, 0));
    assert_eq!((s.line.name.as_str(), text_of(&s.line).as_str(), s.line.time.as_str()), ("Ann", "hello", "15:05"));
    assert_eq!(c.next_change(), None);
}

#[test]
fn only_the_chosen_platforms() {
    let mut c = chat_with(json!({ "p": "youtube,kick" }));
    assert!(!shown(&mut c, twitch("tw:1", "hello", json!({}))));
    assert!(shown(&mut c, superchat("yt:1")));
    let mut none = chat_with(json!({ "p": "" }));
    assert!(!shown(&mut none, superchat("yt:1")));
}

#[test]
fn hidden_people_and_bots() {
    let bot = json!({ "user": { "name": "Helper", "badges": [{ "type": "bot", "title": "Bot" }] } });
    let mut c = chat_with(json!({ "bots": "Nightbot, @StreamElements" }));
    assert!(!shown(&mut c, twitch("tw:1", "hi", json!({ "user": { "name": "nightbot" } }))));
    assert!(!shown(&mut c, twitch("tw:2", "hi", json!({ "user": { "name": "@streamelements" } }))));
    assert!(!shown(&mut c, twitch("tw:3", "hi", bot.clone())));
    assert!(shown(&mut c, twitch("tw:4", "hi", json!({}))));
    // Nobody is hidden: the platform's own bot mark hides nothing either.
    assert!(shown(&mut chat_with(json!({ "bots": "" })), twitch("tw:3", "hi", bot)));
}

#[test]
fn commands() {
    let mut c = chat();
    assert!(!shown(&mut c, twitch("tw:1", "!roll 20", json!({}))));
    assert!(shown(&mut c, twitch("tw:2", "!!! WOW", json!({}))));
    // Text of a donation is never a command.
    let cheer = json!({ "event": { "type": "bits", "label": "100 bits" } });
    assert!(shown(&mut c, twitch("tw:3", "!roll", cheer)));
    assert!(shown(&mut chat_with(json!({ "nocmd": false })), twitch("tw:1", "!roll", json!({}))));
    // A moderator's command to the plugin is not for viewers in any case.
    assert!(!shown(&mut chat_with(json!({ "nocmd": false })), twitch("tw:4", "!замена a", json!({ "cmd": true }))));
}

#[test]
fn a_command_that_becomes_a_picture_is_shown() {
    let mut c = chat();
    let rule = json!({ "id": "r1", "kind": "command", "pattern": "!love", "on": true, "enabled": true,
                       "image": { "url": "/img/0123456789abcdef.png", "name": "heart", "source": "upload" } });
    c.event("filters", &json!({ "filters": { "rules": [rule] } }), T);
    assert!(shown(&mut c, twitch("tw:1", "!love you", json!({}))));
    let Piece::Picture(p) = &c.standing()[0].line.pieces[0] else { panic!("{:?}", c.standing()[0].line) };
    assert_eq!((&*p.url, p.size), ("/img/0123456789abcdef.png", Size::Emote));
}

#[test]
fn messages_without_anything_to_see() {
    let mut c = chat();
    assert!(!shown(&mut c, twitch("tw:1", " \u{200b}\u{2800}\u{3164} ", json!({}))));
    assert!(!shown(&mut c, twitch("tw:2", "", json!({ "parts": [] }))));
    let emote = json!([{ "t": "text", "v": "\u{200b}" }, { "t": "emote", "name": "Kappa", "url": "https://x/k.png" }]);
    assert!(shown(&mut c, twitch("tw:3", "", json!({ "parts": emote }))));
}

#[test]
fn spam_is_shown_only_without_the_spam_filter() {
    let mut c = chat();
    assert!(shown(&mut c, twitch("tw:1", "buy", json!({ "spam": "repeat" }))));
    c.event("filters", &json!({ "filters": { "antispam": { "enabled": true } } }), T);
    assert!(ids(&c).is_empty(), "what stands follows the filters, too");
    assert!(!shown(&mut c, twitch("tw:2", "buy", json!({ "spam": "flood" }))));
}

#[test]
fn partner_chats() {
    let via = json!({ "via": { "room": "99", "name": "Bob", "avatar": "https://static-cdn.jtvnw.net/b.png" } });
    let mut c = chat();
    say(&mut c, twitch("tw:1", "hi", via.clone()));
    let mark = c.standing()[0].line.via.clone().unwrap();
    assert_eq!((mark.name.as_str(), mark.picture.as_deref()), ("Bob", Some("https://static-cdn.jtvnw.net/b.png")));
    c.set_options(Options::read(&json!({ "via": "plain" })), T);
    assert_eq!(c.standing()[0].line.via, None);
    c.set_options(Options::read(&json!({ "via": "hide" })), T);
    assert!(ids(&c).is_empty());
}

#[test]
fn events_are_special_plain_or_hidden() {
    for (kind, key, class) in [
        ("superchat", "evPaid", EventClass::Paid),
        ("bits", "evPaid", EventClass::Paid),
        ("sub", "evSubs", EventClass::Subs),
        ("member", "evSubs", EventClass::Subs),
        ("raid", "evRaids", EventClass::Raids),
        ("reward", "evOther", EventClass::Rewards),
        ("announce", "evOther", EventClass::Notices),
    ] {
        let event = json!({ "event": { "type": kind, "label": "Label", "color": "#1de9b6" } });
        let mut c = chat();
        say(&mut c, twitch("tw:1", "hi", event.clone()));
        let made = c.standing()[0].line.event.clone().unwrap();
        assert_eq!((made.class, made.label.as_str(), made.color), (class, "Label", Some([0x1d, 0xe9, 0xb6])));

        let mut plain = chat_with(json!({ key: "plain" }));
        say(&mut plain, twitch("tw:1", "hi", event.clone()));
        assert_eq!(plain.standing()[0].line.event, None);
        // Without its label nothing would be left of it.
        assert!(!shown(&mut plain, twitch("tw:2", "", merged(event.clone(), json!({ "parts": [] })))));

        assert!(!shown(&mut chat_with(json!({ key: "hide" })), twitch("tw:1", "hi", event)), "{kind}");
    }
}

/// An own word stands for the whole list: what counts as a swear word is tested elsewhere.
fn no_cabbage(mode: &str) -> Value {
    json!({ "filters": { "censor": { "enabled": true, "mode": mode, "extra": [{ "word": "cabbage" }] } } })
}

#[test]
fn messages_with_swear_words() {
    let mut c = chat();
    c.event("filters", &no_cabbage("stars"), T);
    say(&mut c, twitch("tw:1", "you cabbage", json!({ "reply": "cabbage" })));
    let line = c.standing()[0].line.clone();
    assert!(matches!(&line.pieces[..], [Piece::Text(t), Piece::Stars(s)] if t == "you " && s.starts_with("c*")));
    assert!(line.reply.as_deref().unwrap().starts_with("c*"), "names are covered, too");
    assert_eq!(line.low, "you  ");

    c.event("filters", &no_cabbage("hide"), T);
    assert!(ids(&c).is_empty(), "what stands follows the filters");
    assert!(!shown(&mut c, twitch("tw:2", "cabbage", json!({}))));
    // A donation keeps its label, but not when it is shown like any other message.
    let cheer = json!({ "event": { "type": "bits", "label": "100 bits" } });
    assert!(shown(&mut c, twitch("tw:3", "cabbage", cheer.clone())));
    let line = &c.standing()[0].line;
    assert_eq!((line.event.as_ref().unwrap().label.as_str(), line.pieces.len()), ("100 bits", 0));
    c.set_options(Options::read(&json!({ "evPaid": "plain" })), T);
    assert!(ids(&c).is_empty());
}

// ---- order, limits, ages

#[test]
fn new_ones_push_out_the_oldest() {
    let mut c = chat();
    c.set_limits(3, 0.0, 6000.0, T);
    for i in 0..5 {
        say(&mut c, twitch(&format!("tw:{i}"), "hi", json!({})));
    }
    assert_eq!(ids(&c), ["tw:2", "tw:3", "tw:4"]);
    assert_eq!(c.take_gone(), [(1, Gone::Pushed), (2, Gone::Pushed)]);
    assert!(c.take_gone().is_empty(), "everything is told once");
    // Fewer at once: the oldest go. More: they come back, without arriving.
    c.set_limits(2, 0.0, 6000.0, T);
    assert_eq!(ids(&c), vec!["tw:3", "tw:4"]);
    assert_eq!(c.take_gone(), [(3, Gone::Pushed)]);
    c.set_limits(4, 0.0, 6000.0, T);
    assert_eq!(ids(&c), ["tw:1", "tw:2", "tw:3", "tw:4"]);
    assert_eq!(c.standing().iter().map(|s| s.old).collect::<Vec<_>>(), [true, true, false, false]);
}

#[test]
fn messages_expire() {
    let mut c = chat();
    c.set_limits(30, 5000.0, 6000.0, T);
    say(&mut c, twitch("tw:1", "hi", json!({})));
    c.event("msg", &twitch("tw:2", "hi", json!({ "ts": T as u64 + 2000 })), T + 2000.0);
    assert_eq!(c.next_change(), Some(T + 5000.0));
    c.tick(T + 4999.0);
    assert_eq!(c.standing().len(), 2);
    c.tick(T + 5000.0);
    assert_eq!(ids(&c), vec!["tw:2"]);
    assert_eq!(c.take_gone(), [(1, Gone::Expired)]);
    // One that comes too late is not shown at all; one that just makes it, for a moment.
    c.event("msg", &twitch("tw:3", "hi", json!({})), T + 5001.0);
    assert_eq!(ids(&c), ["tw:2"]);
    c.event("msg", &twitch("tw:4", "hi", json!({ "ts": T as u64 + 1000 })), T + 5900.0);
    c.tick(T + 6500.0);
    assert_eq!(ids(&c), ["tw:2", "tw:4"]);
    c.tick(T + 6700.0);
    assert_eq!(ids(&c), ["tw:2"]);
    // For ever again: nothing changes by itself.
    c.set_limits(30, 0.0, 6000.0, T + 6800.0);
    assert_eq!(c.next_change(), None);
}

#[test]
fn a_shorter_life_holds_for_what_stands() {
    let mut c = chat();
    say(&mut c, twitch("tw:1", "hi", json!({})));
    c.set_limits(30, 3000.0, 6000.0, T + 10_000.0);
    assert_eq!((ids(&c).len(), c.take_gone()), (0, vec![(1, Gone::Expired)]));
}

#[test]
fn the_same_message_twice() {
    let mut c = chat();
    say(&mut c, twitch("tw:1", "hi", json!({})));
    say(&mut c, twitch("tw:1", "hi", json!({})));
    say(&mut c, twitch("", "nobody knows it", json!({})));
    assert_eq!(ids(&c), ["tw:1"]);
}

// ---- repeats

#[test]
fn repeats_stand_by_themselves_without_the_setting() {
    let mut c = chat();
    say(&mut c, repeat("a", "gg", 0));
    say(&mut c, repeat("b", "gg", 1));
    assert_eq!((ids(&c), c.combos().len()), (vec!["a", "b"], 0));
}

#[test]
fn repeats_are_counted_on_a_card() {
    let mut c = chat();
    c.event("filters", &repeats("count"), T);
    say(&mut c, repeat("a", "gg", 0));
    assert!(c.combos().is_empty());
    say(&mut c, repeat("b", "gg", 1));
    let combo = &c.combos()[0];
    assert_eq!((combo.count, combo.tier, combo.since), (2, 1, T + 1000.0));
    assert_eq!(combo.until, T + 7000.0);
    assert_eq!((ids(&c), c.standing()[0].count), (vec!["a"], 1), "the first stays as it was");

    let key = combo.key;
    let mut tiers = Vec::new();
    for i in 3..=25 {
        say(&mut c, repeat(&format!("m{i}"), "gg", 1));
        tiers.push(c.combos()[0].tier);
    }
    assert_eq!(tiers, [vec![1; 2], vec![2; 5], vec![3; 15], vec![4; 1]].concat());
    assert_eq!((c.combos()[0].key, c.combos()[0].count, c.combos()[0].version), (key, 25, 23));

    // It leaves when nobody repeats it, and comes back with the full count if somebody does.
    c.tick(T + 7000.0);
    assert!(c.combos().is_empty());
    assert!(c.take_gone().contains(&(key, Gone::Expired)));
    say(&mut c, repeat("late", "gg", 20));
    assert_eq!((c.combos()[0].count, c.combos()[0].key != key), (26, true));
}

#[test]
fn repeats_end_with_the_window() {
    let mut c = chat();
    c.event("filters", &repeats("count"), T);
    say(&mut c, repeat("a", "gg", 0));
    say(&mut c, repeat("b", "gg", 29));
    say(&mut c, repeat("c", "gg", 58));
    assert_eq!(ids(&c), ["a"], "every repeat makes the window start again");
    say(&mut c, repeat("d", "gg", 88));
    assert_eq!(ids(&c), ["a", "d"]);
}

#[test]
fn at_most_two_cards() {
    let mut c = chat();
    c.event("filters", &repeats("count"), T);
    for text in ["x", "y", "z"] {
        say(&mut c, repeat(&format!("{text}1"), text, 0));
        say(&mut c, repeat(&format!("{text}2"), text, 0));
    }
    let on: Vec<&str> = c.combos().iter().map(|k| k.line.id.as_str()).collect();
    assert_eq!(on, ["y2", "z2"]);
    assert_eq!(c.take_gone().iter().map(|g| g.1).collect::<Vec<_>>(), [Gone::Pushed]);
    // The older one is still repeated: the other one makes room.
    say(&mut c, repeat("y3", "y", 2));
    say(&mut c, repeat("v1", "v", 3));
    say(&mut c, repeat("v2", "v", 3));
    let on: Vec<(&str, u32)> = c.combos().iter().map(|k| (k.line.id.as_str(), k.count)).collect();
    assert_eq!(on, [("y2", 3), ("v2", 2)]);
}

#[test]
fn a_flood_of_different_texts_is_not_remembered_for_ever() {
    let mut c = chat();
    c.event("filters", &repeats("count"), T);
    for i in 0..10_000 {
        let ts = T as u64 + i;
        say(&mut c, twitch(&format!("m{i}"), "GG", json!({ "rk": format!("text {i}"), "ts": ts })));
        assert!(c.held()[3] <= 2000);
    }
    say(&mut c, twitch("again", "GG", json!({ "rk": "text 9999", "ts": T as u64 + 10_000 })));
    assert_eq!(c.combos()[0].count, 2, "the latest are still known");
}

#[test]
fn repeats_can_be_dropped() {
    let mut c = chat();
    c.event("filters", &repeats("hide"), T);
    say(&mut c, repeat("a", "gg", 0));
    say(&mut c, repeat("b", "gg", 1));
    assert_eq!((ids(&c), c.combos().len(), c.standing()[0].count), (vec!["a"], 0, 1));
}

#[test]
fn repeats_are_counted_in_the_message() {
    let mut c = chat();
    c.set_limits(30, 10_000.0, 6000.0, T);
    c.event("filters", &repeats("row"), T);
    say(&mut c, repeat("a", "gg", 0));
    say(&mut c, repeat("x", "other", 0));
    say(&mut c, repeat("b", "gg", 5));
    let s = &c.standing()[0];
    // The newest one's contents in the place of the first.
    assert_eq!((s.key, s.line.id.as_str(), s.count, s.version, s.since), (1, "b", 2, 1, T));
    assert_eq!(ids(&c), ["b", "x"]);
    // It lives as long as it is repeated.
    c.tick(T + 14_000.0);
    assert_eq!(ids(&c), ["b"]);
    c.tick(T + 15_000.0);
    assert!(ids(&c).is_empty());
    // Gone from the chat: the next one stands anew.
    say(&mut c, repeat("d", "gg", 16));
    assert_eq!((ids(&c), c.standing()[0].count), (vec!["d"], 1));
}

#[test]
fn events_and_tests_are_never_repeats() {
    let mut c = chat();
    c.event("filters", &repeats("hide"), T);
    for i in 0..2 {
        let raid = json!({ "rk": "gg", "event": { "type": "raid", "label": "Raid" } });
        assert!(shown(&mut c, twitch(&format!("ev{i}"), "GG", raid)));
        assert!(shown(&mut c, twitch(&format!("test{i}"), "GG", json!({ "rk": "gg", "test": true }))));
    }
}

#[test]
fn another_way_to_treat_repeats() {
    let mut c = chat();
    c.event("filters", &repeats("count"), T);
    for id in ["a", "b", "c"] {
        say(&mut c, repeat(id, "gg", 0));
    }
    let card = c.combos()[0].key;
    c.take_gone();
    c.event("filters", &repeats("row"), T);
    assert_eq!((ids(&c), c.standing()[0].count, c.combos().len()), (vec!["c"], 3, 0));
    assert!(c.take_gone().contains(&(card, Gone::Removed)));
    c.event("filters", &repeats("off"), T);
    assert_eq!(ids(&c), ["a", "b", "c"]);
    assert!(c.standing().iter().all(|s| s.count == 1));
}

// ---- moderation

fn three(c: &mut Chat) {
    say(c, twitch("tw:1", "one", json!({ "user": { "id": "1", "name": "Ann" } })));
    say(c, twitch("tw:2", "two", json!({ "user": { "id": "2", "name": "Bob" }, "channel": "other" })));
    say(c, twitch("tw:3", "three", json!({ "user": { "id": "1", "name": "Ann" }, "channel": "other" })));
}

#[test]
fn moderators_take_messages_away() {
    let cases = [
        ("del", json!({ "id": "tw:2", "reason": { "type": "deleted" } }), vec!["tw:1", "tw:3"]),
        ("del", json!({ "platform": "twitch", "userId": "1", "reason": { "type": "ban" } }), vec!["tw:2"]),
        ("del", json!({ "platform": "twitch", "channel": "other", "userId": "1" }), vec!["tw:1", "tw:2"]),
        ("del", json!({ "platform": "kick", "userId": "1" }), vec!["tw:1", "tw:2", "tw:3"]),
        ("clear", json!({ "platform": "twitch", "channel": "other" }), vec!["tw:1"]),
        ("clear-all", json!({ "at": 1 }), vec![]),
        // Nonsense takes nothing away.
        ("del", json!({ "platform": "twitch" }), vec!["tw:1", "tw:2", "tw:3"]),
        ("del", json!(null), vec!["tw:1", "tw:2", "tw:3"]),
    ];
    for (event, data, left) in cases {
        let mut c = chat();
        three(&mut c);
        c.event(event, &data, T);
        assert_eq!(ids(&c), left, "{event} {data}");
        let gone = c.take_gone();
        assert_eq!(gone.len(), 3 - left.len());
        assert!(gone.iter().all(|g| g.1 == Gone::Removed));
        // Neither other settings nor the history bring them back.
        c.set_options(Options::read(&json!({ "nocmd": false })), T);
        c.event("init", &json!({ "history": [twitch("tw:2", "two", json!({}))] }), T);
        assert_eq!(ids(&c), left);
    }
}

#[test]
fn a_card_goes_with_the_message_it_shows() {
    let mut c = chat();
    c.event("filters", &repeats("count"), T);
    for id in ["a", "b", "c"] {
        say(&mut c, repeat(id, "gg", 0));
    }
    c.event("del", &json!({ "id": "a" }), T);
    assert_eq!((ids(&c).len(), c.combos().len()), (0, 1));
    c.event("del", &json!({ "platform": "twitch", "userId": "b" }), T);
    assert!(c.combos().is_empty());
    say(&mut c, repeat("d", "gg", 1));
    assert_eq!((ids(&c), c.combos().len()), (vec!["d"], 0), "counted from the beginning");
}

#[test]
fn hidden_messages_can_come_back() {
    let mut c = chat();
    three(&mut c);
    c.event("hide", &json!({ "id": "tw:2", "hidden": true }), T);
    assert_eq!(ids(&c), vec!["tw:1", "tw:3"]);
    assert_eq!(c.take_gone(), [(2, Gone::Removed)]);
    c.event("hide", &json!({ "platform": "twitch", "scope": "session", "name": "@ann", "hidden": true }), T);
    assert!(ids(&c).is_empty());
    c.event("hide", &json!({ "platform": "twitch", "userId": "1", "hidden": false }), T);
    c.event("hide", &json!({ "id": "tw:2", "hidden": false }), T);
    assert_eq!(ids(&c), ["tw:1", "tw:2", "tw:3"], "in their places");
    assert!(c.standing().iter().all(|s| s.old && s.key > 3), "they do not arrive again");
}

// ---- the message on screen

#[test]
fn a_message_on_screen() {
    let on = |id: &str, until: Now| json!({ "current": twitch(id, "look", json!({})), "queue": 1, "until": until });
    let mut c = chat();
    c.event("feature", &on("tw:1", T + 15_000.0), T);
    let first = c.spot().unwrap().clone();
    assert_eq!((first.line.id.as_str(), first.since), ("tw:1", T));
    // Only the queue changed.
    c.event("feature", &on("tw:1", T + 15_000.0), T + 100.0);
    assert_eq!(c.spot().unwrap().key, first.key);
    c.event("feature", &on("tw:2", T + 30_000.0), T + 15_000.0);
    assert_eq!(c.take_gone(), [(first.key, Gone::Pushed)]);
    let second = c.spot().unwrap().key;
    c.event("feature", &json!({ "current": null, "queue": 0, "until": 0 }), T + 20_000.0);
    assert!(c.spot().is_none());
    assert_eq!(c.take_gone(), [(second, Gone::Expired)]);
}

#[test]
fn a_message_on_screen_goes_by_itself_if_nobody_says_so() {
    let mut c = chat();
    let m = twitch("tw:1", "look", json!({}));
    c.event("feature", &json!({ "current": m, "queue": 0, "until": T + 5000.0 }), T);
    c.tick(T + 6400.0);
    assert!(c.spot().is_some());
    c.tick(c.next_change().unwrap());
    assert!(c.spot().is_none());
    c.event("feature", &json!({ "current": m, "queue": 0, "until": 0 }), T);
    c.tick(T + 1e9);
    assert!(c.spot().is_some(), "until the streamer takes it off");
    // Switched off as a whole.
    c.set_options(Options::read(&json!({ "featuredOn": false })), T);
    assert!(c.spot().is_none());
    c.set_options(Options::read(&json!({ "featuredOn": true })), T);
    assert!(c.spot().is_some());
    c.event("del", &json!({ "id": "tw:1" }), T);
    assert!(c.spot().is_none());
}

#[test]
fn the_message_on_screen_covers_swear_words() {
    let mut c = chat();
    c.event("filters", &no_cabbage("hide"), T);
    c.event("feature", &json!({ "current": twitch("tw:1", "a cabbage", json!({})), "until": 0 }), T);
    assert!(matches!(&c.spot().unwrap().line.pieces[..], [Piece::Text(_), Piece::Stars(_)]));
    let cheer = json!({ "event": { "type": "bits", "label": "100 bits" } });
    c.event("feature", &json!({ "current": twitch("tw:2", "a cabbage", cheer), "until": 0 }), T);
    assert!(c.spot().unwrap().line.pieces.is_empty());
}

// ---- settings and connections

#[test]
fn settings_change_what_stands() {
    let mut c = chat();
    say(&mut c, twitch("tw:1", "!roll", json!({})));
    say(&mut c, superchat("yt:1"));
    let version = c.standing()[0].version;
    assert_eq!(c.standing()[0].line.name, "@viewer191");
    c.event("settings", &json!({ "settings": { "nocmd": false, "at": false } }), T);
    assert_eq!(ids(&c), ["tw:1", "yt:1"]);
    let s = &c.standing()[1];
    assert_eq!((s.key, s.line.name.as_str(), s.version), (1, "viewer191", version + 1));
    assert!(c.standing()[0].old);

    // What makes no difference changes nothing, a new message does.
    let before = c.changes();
    c.event("settings", &json!({ "settings": { "nocmd": false, "at": false, "theme": "cards" } }), T);
    c.event("filters", &json!({ "filters": { "commands": { "add": "!x" }, "antispam": { "repeats": 5 } } }), T);
    c.event("status", &json!({ "key": "twitch:x" }), T);
    c.event("me", &json!({ "me": ["Ann"] }), T);
    assert_eq!(c.changes(), before);
}

#[test]
fn the_history_is_there_and_does_not_arrive() {
    let mut c = Chat::new();
    let old = |i: u64| twitch(&format!("tw:{i}"), "hi", json!({ "ts": T as u64 - 60_000 + i }));
    let init = json!({ "history": [old(1), old(2), old(3)], "settings": { "p": "twitch" }, "filters": {}, "me": [],
                       "featured": { "current": old(1), "queue": 0, "until": 0 }, "statuses": [], "counts": {} });
    c.event("init", &init, T);
    assert_eq!(ids(&c), ["tw:1", "tw:2", "tw:3"]);
    assert!(c.standing().iter().all(|s| s.old && s.since < T - 59_000.0));
    assert!(c.spot().is_some() && c.take_emotes().is_empty());
}

#[test]
fn a_new_connection_keeps_what_stands() {
    let at = |id: &str, secs: u64| twitch(id, "hi", json!({ "ts": T as u64 + secs * 1000 }));
    let mut c = Chat::new();
    c.event("init", &json!({ "history": [at("tw:1", 0), at("tw:2", 1)] }), T + 1000.0);
    say(&mut c, at("tw:3", 2));
    say(&mut c, at("tw:4", 3));
    let keys: Vec<u64> = c.standing().iter().map(|s| s.key).collect();

    // Meanwhile the third was deleted, and three more were written, one of them long ago.
    let history = [at("tw:2", 1), at("tw:4", 3), at("tw:5", 10), at("tw:6", 38), at("tw:7", 40)];
    c.event("init", &json!({ "history": history }), T + 40_000.0);
    assert_eq!(ids(&c), ["tw:1", "tw:2", "tw:4", "tw:5", "tw:6", "tw:7"]);
    assert_eq!(c.standing().iter().map(|s| s.old).collect::<Vec<_>>(), [true, true, false, true, false, false]);
    assert_eq!(c.standing()[2].key, keys[3]);
    assert_eq!(c.standing()[5].since, T + 40_000.0);
    assert_eq!(c.take_gone(), [(keys[2], Gone::Removed)]);
}

#[test]
fn a_hidden_message_can_come_back_after_a_new_connection() {
    let at = |id: &str, secs: u64| twitch(id, "hi", json!({ "ts": T as u64 + secs * 1000 }));
    let mut c = chat();
    for (i, id) in ["tw:1", "tw:2", "tw:3"].into_iter().enumerate() {
        say(&mut c, at(id, i as u64));
    }
    c.event("hide", &json!({ "id": "tw:2", "hidden": true }), T + 3000.0);
    // The hub does not send hidden messages to the stream.
    c.event("init", &json!({ "history": [at("tw:1", 0), at("tw:3", 2)] }), T + 4000.0);
    assert_eq!(ids(&c), ["tw:1", "tw:3"]);
    c.event("hide", &json!({ "id": "tw:2", "hidden": false }), T + 5000.0);
    assert_eq!(ids(&c), ["tw:1", "tw:2", "tw:3"]);
}

#[test]
fn samples_stand_while_there_is_nothing_else() {
    let mut c = chat_with(json!({ "p": "kick" }));
    let sample = |name: &str| -> Message {
        serde_json::from_value(twitch("", "Hello", json!({ "user": { "name": name } }))).unwrap()
    };
    c.set_samples(vec![sample("Pixel_Pirate"), sample("StarDust")], T);
    let names = |c: &Chat| c.standing().iter().map(|s| s.line.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&c), ["Pixel_Pirate", "StarDust"]);
    assert_eq!(c.standing()[0].line.avatar, None, "samples are nobody");
    c.set_limits(30, 1000.0, 6000.0, T);
    c.tick(T + 1e6);
    assert_eq!(c.standing().len(), 2, "they do not get old");
    let mut kick = twitch("kk:1", "real", json!({ "platform": "kick" }));
    kick["ts"] = json!(T as u64 + 2_000_000);
    say(&mut c, kick);
    assert_eq!(names(&c), ["Ann"]);
    c.event("clear-all", &json!({}), T + 2_000_000.0);
    assert_eq!(names(&c), ["Pixel_Pirate", "StarDust"]);
    c.set_samples(Vec::new(), T + 2_000_000.0);
    assert!(c.standing().is_empty());
}

// ---- what a line is made of

fn line(m: Value) -> Line {
    let mut c = chat();
    say(&mut c, m);
    c.standing()[0].line.as_ref().clone()
}

#[test]
fn emoji_emotes_and_stickers() {
    let sizes = |platform: &str, parts: Value| -> Vec<Size> {
        let l = line(twitch("x", "", json!({ "platform": platform, "parts": parts })));
        l.pieces.iter().filter_map(|p| if let Piece::Picture(p) = p { Some(p.size) } else { None }).collect()
    };
    let emote = |name: &str, url: &str| json!({ "t": "emote", "name": name, "url": url });
    let google = "https://yt3.ggpht.com/a=w48-h48-c-k-nd";
    let youtube = json!([
        merged(emote(":joy:", google), json!({ "emoji": true })),
        merged(emote(":_laugh:", google), json!({ "emoji": false })),
        emote(":_laugh:", google),
        emote(":joy:", google),
        emote("KEKW", "https://cdn.7tv.app/emote/1/2x.webp"),
        merged(emote("sticker", google), json!({ "big": true })),
    ]);
    use Size::*;
    assert_eq!(sizes("youtube", youtube), [Emoji, Emote, Emote, Emoji, Emote, Sticker]);
    assert_eq!(sizes("kick", json!([emote("KEKW", "https://files.kick.com/emotes/37226/fullsize")])), [Emote]);

    let l = line(superchat("yt:1"));
    let Piece::Picture(p) = &l.pieces[1] else { panic!() };
    assert_eq!((p.name.as_str(), p.char.as_deref()), ("👉", Some("👉")));
}

#[test]
fn a_picture_from_nowhere_is_written_out() {
    let parts = json!([{ "t": "emote", "name": "Kappa", "url": "http://x/k.png" },
                       { "t": "emote", "name": "sticker", "url": "", "big": true }]);
    assert_eq!(line(twitch("x", "", json!({ "parts": parts }))).pieces, [Piece::Text("Kappa".into())]);
}

#[test]
fn flags_become_pictures() {
    let l = line(twitch("tw:1", "go 🇺🇦!", json!({})));
    let [Piece::Text(a), Piece::Picture(flag), Piece::Text(b)] = &l.pieces[..] else { panic!("{:?}", l.pieces) };
    assert_eq!((a.as_str(), b.as_str(), flag.size), ("go ", "!", Size::Emoji));
    assert_eq!(&*flag.url, "https://fonts.gstatic.com/s/e/notoemoji/15.1/1f1fa_1f1e6/72.png");
    let youtube = line(twitch("yt:1", "go 🇺🇦!", json!({ "platform": "youtube" })));
    assert_eq!(youtube.pieces.len(), 1);
}

#[test]
fn towers_of_accents_are_cut_everywhere() {
    let tower = format!("e{}", "\u{301}".repeat(40));
    let l = line(twitch("tw:1", &tower, json!({ "user": { "name": tower }, "reply": tower })));
    let calm = format!("e{}", "\u{301}".repeat(4));
    assert_eq!(
        (l.name.as_str(), l.reply.as_deref(), &l.pieces[..]),
        (calm.as_str(), Some(calm.as_str()), &[Piece::Text(calm.clone())][..])
    );
}

#[test]
fn the_two_most_important_badges() {
    let badge = |kind: &str| json!({ "type": kind, "title": "" });
    let months = json!({ "type": "subscriber", "title": "", "url": "https://files.kick.com/b/1/original" });
    let badges = json!([badge("new-thing"), months, badge("bot"), badge("moderator")]);
    let l = line(twitch("tw:1", "hi", json!({ "user": { "badges": badges } })));
    let kinds: Vec<&str> = l.badges.iter().map(|b| b.kind.as_str()).collect();
    assert_eq!(kinds, ["moderator", "subscriber"]);
    assert_eq!(l.badges[1].picture.as_deref(), Some("https://files.kick.com/b/1/original"));
    assert_eq!(l.roles, [Role::Subscriber, Role::Bot, Role::Moderator]);
    assert_eq!(line(twitch("tw:1", "hi", json!({}))).roles, [Role::Viewer]);
}

#[test]
fn pictures_of_people() {
    let of = |with: Value| line(twitch("x", "hi", with)).avatar.map(|a| a.to_string());
    assert_eq!(of(json!({})).unwrap(), "/avatar?p=twitch&id=7");
    assert_eq!(of(json!({ "platform": "kick" })).unwrap(), "/avatar?p=kick&n=Ann");
    assert_eq!(of(json!({ "platform": "kick", "user": { "name": "Аня" } })), None);
    let own = json!({ "user": { "avatar": "https://yt3.ggpht.com/a=s64" } });
    assert_eq!(of(own).unwrap(), "https://yt3.ggpht.com/a=s64");
    assert_eq!(of(json!({ "test": true })), None);
}

#[test]
fn what_rules_ask_about_a_text() {
    let l = line(twitch("tw:1", "ЭТО Просто КОСМОС", json!({})));
    assert_eq!((l.low.as_str(), l.letters, l.loud, l.emotes_only), ("это просто космос", 15, false, false));
    assert!(line(twitch("tw:1", "LET'S GO!", json!({}))).loud);
    assert!(!line(twitch("tw:1", "OK", json!({}))).loud);
    let emote = json!({ "t": "emote", "name": "Kappa", "url": "https://x/k.png" });
    let two = json!([emote, { "t": "text", "v": " " }, emote]);
    let l = line(twitch("tw:1", "", json!({ "parts": two })));
    assert_eq!((l.emotes_only, l.letters), (true, 0));
    assert!(!line(superchat("yt:1")).emotes_only);
}

#[test]
fn everything_one_person_writes_has_the_same_number() {
    let person = |with: Value| line(twitch("x", "hi", with)).person;
    assert_eq!(person(json!({})), person(json!({ "user": { "name": "Ann_new_name" } })));
    assert_ne!(person(json!({})), person(json!({ "user": { "id": "8" } })));
    assert_ne!(person(json!({})), person(json!({ "platform": "kick" })));
    let nameless = json!({ "user": { "id": "", "name": "Bob" } });
    assert_eq!(person(nameless.clone()), person(merged(nameless, json!({ "user": { "name": "@bob" } }))));
}

#[test]
fn mentions_are_marked_only_if_wanted_on_stream() {
    let filters = |overlay: bool| {
        json!({ "filters": { "highlight": { "enabled": true, "overlay": overlay,
        "words": ["giveaway"], "users": ["Bob"], "color": "#ff0000" } } })
    };
    let mut c = chat();
    c.event("me", &json!({ "me": ["Macksos"] }), T);
    c.event("filters", &filters(true), T);
    say(&mut c, twitch("1", "a giveaway!", json!({})));
    say(&mut c, twitch("2", "hi", json!({ "reply": "Macksos" })));
    say(&mut c, twitch("3", "hi", json!({ "user": { "name": "@bob" } })));
    say(&mut c, twitch("4", "hi", json!({})));
    let own = json!({ "user": { "badges": [{ "type": "broadcaster", "title": "" }] } });
    say(&mut c, twitch("5", "a giveaway!", own));
    let red = Some([255, 0, 0]);
    let marks: Vec<_> = c.standing().iter().map(|s| s.line.mention).collect();
    assert_eq!(marks, [red, red, red, None, None]);
    c.event("filters", &filters(false), T);
    assert!(c.standing().iter().all(|s| s.line.mention.is_none()));
}

#[test]
fn the_time_is_the_local_one() {
    let mut c = chat();
    say(&mut c, twitch("tw:1", "hi", json!({})));
    c.set_zone(3 * 60, T);
    assert_eq!(c.standing()[0].line.time, "18:05");
    c.set_zone(-16 * 60, T);
    assert_eq!(c.standing()[0].line.time, "23:05");
}

#[test]
fn counters() {
    assert_eq!(
        (times(12, ","), times(1234, ","), times(1_234_567, "\u{a0}")),
        ("×12".to_string(), "×1,234".to_string(), "×1\u{a0}234\u{a0}567".to_string())
    );
}

#[test]
fn emotes_for_effects() {
    let mut c = chat();
    c.event("filters", &repeats("hide"), T);
    let kappa = json!([{ "t": "emote", "name": "Kappa", "url": "https://x/k.png" }]);
    say(&mut c, twitch("1", "", json!({ "parts": kappa, "rk": "k" })));
    say(&mut c, twitch("2", "", json!({ "parts": kappa, "rk": "k" })));
    say(&mut c, twitch("3", "", json!({ "parts": kappa, "spam": "flood", "cmd": true })));
    // Repeats rain, too; what is not for viewers does not.
    assert_eq!(c.take_emotes().iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["Kappa", "Kappa"]);
    assert!(c.take_emotes().is_empty());
    for i in 0..1000 {
        say(&mut c, twitch(&format!("m{i}"), "", json!({ "parts": kappa })));
    }
    assert_eq!(c.take_emotes().len(), 300);
}

#[test]
fn it_can_live_on_any_thread() {
    fn sent<T: Send>() {}
    sent::<Chat>();
}

// ---- a long stream

/// Small, and the same numbers every time.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % sides
    }
}

fn anything(dice: &mut Dice, id: u64, now: Now) -> Value {
    let person = dice.roll(40);
    let text = format!("text {}", dice.roll(30));
    let platform = ["twitch", "youtube", "kick"][dice.roll(3) as usize];
    let mut m = twitch(
        &format!("m{id}"),
        &text,
        json!({
            "platform": platform, "channel": format!("c{}", dice.roll(3)), "ts": now as u64 - dice.roll(50),
            "user": { "id": person.to_string(), "name": format!("user{person}") }, "rk": text,
        }),
    );
    match dice.roll(12) {
        0 => {
            let kind = ["superchat", "raid", "sub"][dice.roll(3) as usize];
            m["event"] = json!({ "type": kind, "label": "L" });
        }
        1 => m["parts"][0]["v"] = json!("!roll"),
        2 => m["spam"] = json!("repeat"),
        3 => m["test"] = json!(true),
        _ => {}
    }
    m
}

/// Something that happens now and then between the messages.
fn trouble(c: &mut Chat, dice: &mut Dice, recent: &[Value], now: Now) {
    let one = &recent[dice.roll(recent.len() as u64) as usize];
    let (id, platform, user) = (&one["id"], &one["platform"], &one["user"]["id"]);
    let on = dice.roll(2) == 0;
    match dice.roll(14) {
        0 | 1 => c.event("del", &json!({ "id": id }), now),
        2 => c.event("del", &json!({ "platform": platform, "userId": user }), now),
        3 => c.event("clear", &json!({ "platform": platform, "channel": one["channel"] }), now),
        4 if dice.roll(5) == 0 => c.event("clear-all", &json!({}), now),
        5 => c.event("hide", &json!({ "id": id, "hidden": on }), now),
        6 => c.event("hide", &json!({ "platform": platform, "userId": user, "hidden": on }), now),
        7 => c.event("feature", &json!({ "current": one, "until": now + 3000.0 }), now),
        8 => c.event("feature", &json!({ "current": null }), now),
        9 => {
            let platforms = if on { "twitch" } else { "twitch,kick,youtube" };
            c.set_options(Options::read(&json!({ "nocmd": on, "p": platforms })), now);
        }
        10 => {
            let mode = ["off", "count", "hide", "row"][dice.roll(4) as usize];
            c.event(
                "filters",
                &json!({ "filters": { "antispam": { "combo": mode, "enabled": on, "comboWindow": 5 } } }),
                now,
            );
        }
        11 => c.set_limits(1 + dice.roll(40) as usize, dice.roll(3) as f64 * 2000.0, 3000.0, now),
        12 => {
            let last = &recent[recent.len().saturating_sub(20)..];
            c.event("init", &json!({ "history": last }), now);
        }
        _ => c.set_samples(if on { vec![] } else { vec![serde_json::from_value(recent[0].clone()).unwrap()] }, now),
    }
}

/// What the renderer relies on, seen from outside.
#[derive(Default)]
struct Watcher {
    alive: std::collections::BTreeSet<u64>,
    newest: u64,
    /// Those that newer messages have pushed out: a moderator may still take them away.
    pushed: std::collections::BTreeSet<u64>,
    /// Where each message of the stream came.
    came: std::collections::HashMap<String, usize>,
}

impl Watcher {
    fn look(&mut self, c: &mut Chat, max: usize) {
        for (key, why) in c.take_gone() {
            // Something may come and go between two looks.
            let again = why == Gone::Removed && self.pushed.remove(&key);
            assert!(self.alive.remove(&key) || key > self.newest || again, "{key} went twice");
            if why == Gone::Pushed {
                self.pushed.insert(key);
            }
            self.newest = self.newest.max(key);
        }
        let keys = c.standing().iter().map(|s| s.key);
        let keys: Vec<u64> = keys.chain(c.combos().iter().map(|k| k.key)).chain(c.spot().map(|s| s.key)).collect();
        let now: std::collections::BTreeSet<u64> = keys.iter().copied().collect();
        assert_eq!(now.len(), keys.len(), "keys are not unique");
        let silent: Vec<&u64> = self.alive.difference(&now).collect();
        assert!(silent.is_empty(), "went without a word: {silent:?}");
        self.newest = self.newest.max(now.last().copied().unwrap_or(0));
        self.alive = now;
        assert!(c.standing().len() <= max.max(1) && c.combos().len() <= 2);
        if c.standing().iter().all(|s| s.count == 1) {
            let order: Vec<usize> = c.standing().iter().filter_map(|s| self.came.get(&s.line.id).copied()).collect();
            assert!(order.is_sorted(), "out of order: {order:?}");
        }
        let [recent, seen, order, texts, gone, emotes] = c.held();
        assert!(recent <= 400 && seen <= 3000 && order == seen && texts <= 2000 && gone == 0 && emotes <= 300);
    }
}

#[test]
fn a_long_stream_keeps_its_promises() {
    for seed in 1..=8 {
        let mut dice = Dice(0x9e37_79b9_7f4a_7c15 ^ seed);
        let mut c = chat();
        let mut watcher = Watcher::default();
        let (mut now, mut recent) = (T, Vec::new());
        for i in 0..3000 {
            now += dice.roll(80) as f64;
            let m = anything(&mut dice, i, now);
            watcher.came.insert(m["id"].as_str().unwrap().to_string(), i as usize);
            c.event("msg", &m, now);
            recent.push(m);
            if recent.len() > 200 {
                recent.remove(0);
            }
            if dice.roll(12) == 0 {
                trouble(&mut c, &mut dice, &recent, now);
            }
            c.tick(now);
            assert!(c.next_change().is_none_or(|next| next > now), "something is overdue");
            watcher.look(&mut c, 40);
        }
    }
}

/// Twelve hours at 50 messages a second. Prints what it costs:
/// `cargo test --release -p streamchat-stage twelve_hours -- --ignored --nocapture`
#[test]
#[ignore = "takes a while"]
fn twelve_hours() {
    let mut dice = Dice(7);
    let mut c = chat();
    c.set_limits(200, 60_000.0, 6000.0, T);
    c.event("filters", &repeats("count"), T);
    let (hours, rate) = (12, 50);
    let mut spent = [std::time::Duration::ZERO; 2];
    let mut slowest = std::time::Duration::ZERO;
    for second in 0..hours * 3600 {
        let now = T + f64::from(second) * 1000.0;
        for i in 0..rate {
            let m = anything(&mut dice, u64::from(second * rate + i), now);
            let begin = std::time::Instant::now();
            c.event("msg", &m, now);
            slowest = slowest.max(begin.elapsed());
            spent[0] += begin.elapsed();
        }
        let begin = std::time::Instant::now();
        for frame in 0..60 {
            c.tick(now + f64::from(frame) * 16.0);
        }
        spent[1] += begin.elapsed();
        c.take_gone();
        c.take_emotes();
        if second % 3600 == 0 {
            println!(
                "hour {}: {:?} per message so far, holds {:?}",
                second / 3600,
                spent[0] / ((second + 1) * rate),
                c.held()
            );
        }
    }
    println!("tick: {:?}, slowest message {slowest:?}", spent[1] / (hours * 3600 * 60));
    let begin = std::time::Instant::now();
    c.event("filters", &no_cabbage("stars"), T);
    println!("new filters: {:?}", begin.elapsed());
}
