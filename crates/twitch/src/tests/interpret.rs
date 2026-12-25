//! Table tests of the line vocabulary. Lines are written the way Twitch sends them.

use parking_lot::Mutex;
use serde_json::{Value, json};
use streamchat_core::services::{EmoteBook, NoEmotes};
use streamchat_core::util::name_color;
use streamchat_core::{Message, Part, Platform, Reason, Selector};

use super::russian;
use crate::interpret::{Context, Event, interpret};
use crate::irc::parse_line;

const ANN: &str = ":ann!ann@ann.tmi.twitch.tv";
const SERVER: &str = ":tmi.twitch.tv";
const KAPPA: &str = "https://static-cdn.jtvnw.net/emoticons/v2/25/default/dark/2.0";

/// Badge tags, badge-info, the `mod` tag, and the badges expected.
type BadgeCase<'a> = (&'a str, &'a str, &'a str, &'a [(&'a str, &'a str)]);

fn event_of(line: &str) -> Option<Event> {
    event_with(line, &NoEmotes, None)
}

fn event_with(line: &str, emotes: &dyn EmoteBook, emote_key: Option<&str>) -> Option<Event> {
    russian();
    interpret(&parse_line(line), &Context { channel: "somechan", emotes, emote_key })
}

fn message_of(line: &str) -> Option<Message> {
    match event_of(line)? {
        Event::Chat(message) => Some(*message),
        other => panic!("not a chat message: {other:?}"),
    }
}

/// The message as the pages receive it, without the hub's timestamp.
fn wire(line: &str) -> Value {
    let mut value = serde_json::to_value(message_of(line).expect("a message")).unwrap();
    value.as_object_mut().unwrap().remove("ts");
    value
}

#[test]
fn chat_messages() {
    let cases: Vec<(&str, String, Value)> = vec![
        (
            "emoji before an emote: ranges count code points, not UTF-16 units",
            format!(
                "@emotes=25:2-6;id=a1;display-name=Ann;user-id=1;color=#00FF7F;badges=broadcaster/1 {ANN} PRIVMSG #somechan :😀 Kappa hi"
            ),
            json!({"id":"tw:a1","platform":"twitch","channel":"somechan",
                "user":{"id":"1","name":"Ann","color":"#00FF7F","badges":[{"type":"broadcaster","title":"Стример"}]},
                "parts":[{"t":"text","v":"😀 "},{"t":"emote","name":"Kappa","url":KAPPA},{"t":"text","v":" hi"}],
                "action":false}),
        ),
        (
            "/me",
            format!("@id=a2;display-name=Ann;user-id=1 {ANN} PRIVMSG #somechan :\u{1}ACTION waves\u{1}"),
            json!({"id":"tw:a2","platform":"twitch","channel":"somechan",
                "user":{"id":"1","name":"Ann","color":"#a384f0","badges":[]},
                "parts":[{"t":"text","v":"waves"}],"action":true}),
        ),
        (
            "a reply loses its leading mention, whatever the case",
            format!(
                "@id=a3;display-name=Ann;user-id=1;reply-parent-display-name=Bob;mod=1;badges=subscriber/12;badge-info=subscriber/14 {ANN} PRIVMSG #somechan :@bob   thanks!"
            ),
            json!({"id":"tw:a3","platform":"twitch","channel":"somechan",
                "user":{"id":"1","name":"Ann","color":"#a384f0","badges":[
                    {"type":"moderator","title":"Модератор"},{"type":"subscriber","title":"Подписчик · 14 мес."}]},
                "parts":[{"t":"text","v":"thanks!"}],"action":false,"reply":"Bob"}),
        ),
        (
            "bits keep the text and add a label",
            format!("@id=a4;bits=100;display-name=Ann;user-id=1;color= {ANN} PRIVMSG #somechan :cheer100 nice"),
            json!({"id":"tw:a4","platform":"twitch","channel":"somechan",
                "user":{"id":"1","name":"Ann","color":"#a384f0","badges":[]},
                "parts":[{"t":"text","v":"cheer100 nice"}],"action":false,
                "event":{"type":"bits","label":"100 битов"}}),
        ),
        (
            "invisible characters are counted by the ranges, then removed",
            format!(
                "@id=a5;emotes=25:4-8;display-name=Ann;user-id=1 {ANN} PRIVMSG #somechan :a\u{34f}b Kappa\u{e0000}"
            ),
            json!({"id":"tw:a5","platform":"twitch","channel":"somechan",
                "user":{"id":"1","name":"Ann","color":"#a384f0","badges":[]},
                "parts":[{"t":"text","v":"ab "},{"t":"emote","name":"Kappa","url":KAPPA}],"action":false}),
        ),
        (
            "no display name and no user id: the login stands in, the id is absent",
            "@id=a6;display-name=;user-id= :nobody!nobody@nobody.tmi.twitch.tv PRIVMSG #somechan :plain".to_string(),
            json!({"id":"tw:a6","platform":"twitch","channel":"somechan",
                "user":{"name":"nobody","color":"#34dac1","badges":[]},
                "parts":[{"t":"text","v":"plain"}],"action":false}),
        ),
        (
            "a reply whose text starts with an emote keeps it; two emotes in a row",
            format!(
                "@id=a7;reply-parent-display-name=Bob;emotes=25:0-4/1902:6-10;display-name=Ann {ANN} PRIVMSG #somechan :Kappa Keepo"
            ),
            json!({"id":"tw:a7","platform":"twitch","channel":"somechan",
                "user":{"name":"Ann","color":"#a384f0","badges":[]},
                "parts":[{"t":"emote","name":"Kappa","url":KAPPA},{"t":"text","v":" "},
                         {"t":"emote","name":"Keepo","url":"https://static-cdn.jtvnw.net/emoticons/v2/1902/default/dark/2.0"}],
                "action":false,"reply":"Bob"}),
        ),
    ];
    for (name, line, want) in cases {
        assert_eq!(wire(&line), want, "{name}");
    }
}

#[test]
fn malformed_emote_tags_do_not_break_the_text() {
    let cases = [
        ("25:0-4", "Kappa and more"),
        ("25:99-120", "Kappa"),
        ("25:3-1", "Kappa"),
        ("25:x-y", "Kappa"),
        ("25", "Kappa"),
        ("25:0-4,0-2", "Kappa"),
        ("a%2e%2e:0-4", "Kappa"),
        ("25:0-400", "Kappa"),
    ];
    for (tag, text) in cases {
        let line = format!("@id=m;emotes={tag} {ANN} PRIVMSG #somechan :{text}");
        let msg = message_of(&line).unwrap();
        assert_eq!(msg.plain_text(), text, "{tag}");
    }
    // Overlapping ranges: the first wins, the second is skipped.
    let msg = message_of(&format!("@id=m;emotes=1:0-4/2:2-6 {ANN} PRIVMSG #somechan :abcdefg")).unwrap();
    assert_eq!(msg.parts.len(), 2);
    assert_eq!(msg.plain_text(), "abcdefg");
    // An id that could not be part of a URL path never becomes a URL.
    let msg = message_of(&format!("@id=m;emotes=a%2e%2e:0-4 {ANN} PRIVMSG #somechan :Kappa")).unwrap();
    assert_eq!(msg.parts, [Part::text("Kappa")]);
}

#[test]
fn message_without_an_id_is_dropped() {
    assert!(event_of(&format!("@display-name=Ann {ANN} PRIVMSG #somechan :hi")).is_none());
    assert!(event_of(&format!("@id=;display-name=Ann {ANN} PRIVMSG #somechan :hi")).is_none());
}

#[test]
fn badges_table() {
    let cases: &[BadgeCase] = &[
        ("", "", "0", &[]),
        (
            "broadcaster/1,subscriber/0",
            "subscriber/3",
            "0",
            &[("broadcaster", "Стример"), ("subscriber", "Подписчик · 3 мес.")],
        ),
        ("moderator/1", "", "1", &[("moderator", "Модератор")]),
        ("lead_moderator/1", "", "1", &[("moderator", "Главный модератор")]),
        ("vip/1,subscriber/6", "", "0", &[("vip", "VIP"), ("subscriber", "Подписчик")]),
        ("founder/0,partner/1", "founder/9", "0", &[("founder", "Основатель"), ("verified", "Партнёр")]),
        ("staff/1,admin/1,bits/100,premium/1", "", "0", &[("staff", "Twitch Staff"), ("staff", "Twitch Staff")]),
        // mod=1 and only unknown badges: a moderator badge is added in front.
        ("bits/100,vip/1", "", "1", &[("moderator", "Модератор"), ("vip", "VIP")]),
        // mod=1 with a broadcaster badge: nothing is added.
        ("broadcaster/1", "", "1", &[("broadcaster", "Стример")]),
        // The months come from badge-info, wherever the entry is.
        ("subscriber/12", "predictions/blue-1,subscriber/25", "0", &[("subscriber", "Подписчик · 25 мес.")]),
        ("subscriber/12", "subscriber/", "0", &[("subscriber", "Подписчик")]),
    ];
    for (badges, info, moderator, want) in cases {
        let line = format!(
            "@id=b;badges={badges};badge-info={info};mod={moderator};display-name=Ann {ANN} PRIVMSG #somechan :x"
        );
        let got: Vec<(String, String)> =
            message_of(&line).unwrap().user.badges.into_iter().map(|b| (b.kind, b.title)).collect();
        let want: Vec<(String, String)> = want.iter().map(|(k, t)| (k.to_string(), t.to_string())).collect();
        assert_eq!(got, want, "badges={badges} info={info} mod={moderator}");
    }
}

#[test]
fn bits_labels_follow_russian_plural_rules() {
    for (bits, label) in [
        (1, "1 бит"),
        (2, "2 бита"),
        (5, "5 битов"),
        (11, "11 битов"),
        (21, "21 бит"),
        (100, "100 битов"),
        (0, "0 битов"),
    ] {
        let line = format!("@id=b;bits={bits};display-name=Ann {ANN} PRIVMSG #somechan :cheer");
        assert_eq!(message_of(&line).unwrap().event.unwrap().label, label);
    }
    let junk = message_of(&format!("@id=b;bits=lots;display-name=Ann {ANN} PRIVMSG #somechan :cheer")).unwrap();
    assert!(junk.event.is_none());
}

#[test]
fn usernotices() {
    let tmi_color = name_color("tmi.twitch.tv");
    let user = |id: Option<&str>, name: &str, badges: Value| {
        let mut u = json!({"name": name, "color": tmi_color, "badges": badges});
        if let Some(id) = id {
            u["id"] = json!(id);
        }
        u
    };
    let cases: Vec<(&str, &str, Value)> = vec![
        (
            "sub",
            "@id=u1;msg-id=sub;display-name=Ann;user-id=1",
            json!({"id":"tw:u1","user":user(Some("1"),"Ann",json!([])),"parts":[],"event":{"type":"sub","label":"Подписка"}}),
        ),
        (
            "resub with a message and a lead moderator badge",
            "@id=u2;msg-id=resub;msg-param-cumulative-months=12;display-name=Ann;user-id=1;badges=lead_moderator/1 :tmi.twitch.tv USERNOTICE #somechan :love it Kappa",
            json!({"id":"tw:u2","user":user(Some("1"),"Ann",json!([{"type":"moderator","title":"Главный модератор"}])),
                "parts":[{"t":"text","v":"love it Kappa"}],"event":{"type":"sub","label":"Подписка · 12 мес."}}),
        ),
        (
            "subgift",
            "@id=u3;msg-id=subgift;msg-param-recipient-display-name=Zed;display-name=Ann;user-id=1",
            json!({"id":"tw:u3","user":user(Some("1"),"Ann",json!([])),"parts":[],"event":{"type":"sub","label":"Дарит подписку → Zed","gift":true}}),
        ),
        (
            "subgift without a recipient",
            "@id=u3b;msg-id=subgift;display-name=Ann;user-id=1",
            json!({"id":"tw:u3b","user":user(Some("1"),"Ann",json!([])),"parts":[],"event":{"type":"sub","label":"Дарит подписку","gift":true}}),
        ),
        (
            "submysterygift, many",
            "@id=u4;msg-id=submysterygift;msg-param-mass-gift-count=5;display-name=Ann;user-id=1",
            json!({"id":"tw:u4","user":user(Some("1"),"Ann",json!([])),"parts":[],"event":{"type":"sub","label":"Дарит 5 подписок","gift":true}}),
        ),
        (
            "submysterygift, one",
            "@id=u4b;msg-id=submysterygift;msg-param-mass-gift-count=1;display-name=Ann;user-id=1",
            json!({"id":"tw:u4b","user":user(Some("1"),"Ann",json!([])),"parts":[],"event":{"type":"sub","label":"Дарит 1 подписку","gift":true}}),
        ),
        (
            "submysterygift, few",
            "@id=u4c;msg-id=submysterygift;msg-param-mass-gift-count=22;display-name=Ann;user-id=1",
            json!({"id":"tw:u4c","user":user(Some("1"),"Ann",json!([])),"parts":[],"event":{"type":"sub","label":"Дарит 22 подписки","gift":true}}),
        ),
        (
            "giftpaidupgrade",
            "@id=u5;msg-id=giftpaidupgrade;display-name=Ann;user-id=1",
            json!({"id":"tw:u5","user":user(Some("1"),"Ann",json!([])),"parts":[],"event":{"type":"sub","label":"Продлевает подписку"}}),
        ),
        (
            "primepaidupgrade",
            "@id=u6;msg-id=primepaidupgrade;display-name=Ann;user-id=1",
            json!({"id":"tw:u6","user":user(Some("1"),"Ann",json!([])),"parts":[],"event":{"type":"sub","label":"Продлевает подписку"}}),
        ),
        (
            "raid takes the raider's display name",
            "@id=u7;msg-id=raid;msg-param-displayName=Raider;msg-param-viewerCount=21;display-name=raider;user-id=9",
            json!({"id":"tw:u7","user":user(Some("9"),"Raider",json!([])),"parts":[],"event":{"type":"raid","label":"Рейд · 21 зритель"}}),
        ),
        (
            "raid without the param keeps the sender's name",
            "@id=u7b;msg-id=raid;msg-param-viewerCount=7;display-name=raider;user-id=9",
            json!({"id":"tw:u7b","user":user(Some("9"),"raider",json!([])),"parts":[],"event":{"type":"raid","label":"Рейд · 7 зрителей"}}),
        ),
        (
            "announcement with text and its own colour",
            "@id=u8;msg-id=announcement;display-name=Mod;user-id=2;color=#FF0000;badges=moderator/1 :tmi.twitch.tv USERNOTICE #somechan :Stream starts soon",
            json!({"id":"tw:u8","user":{"id":"2","name":"Mod","color":"#FF0000","badges":[{"type":"moderator","title":"Модератор"}]},
                "parts":[{"t":"text","v":"Stream starts soon"}],"event":{"type":"announce","label":"Объявление"}}),
        ),
        (
            "any other kind shows the system message",
            r"@id=u9;msg-id=ritual;system-msg=Ann\sis\snew\shere;display-name=Ann :tmi.twitch.tv USERNOTICE #somechan :hello",
            json!({"id":"tw:u9","user":user(None,"Ann",json!([])),"parts":[{"t":"text","v":"hello"}],
                "event":{"type":"notice","label":"Ann is new here"}}),
        ),
        (
            "a watch streak",
            r"@id=u11;msg-id=viewermilestone;msg-param-category=watch-streak;msg-param-value=5;system-msg=Ann\swatched\s5\sconsecutive\sstreams!;display-name=Ann;user-id=1 :tmi.twitch.tv USERNOTICE #somechan :still here",
            json!({"id":"tw:u11","user":user(Some("1"),"Ann",json!([])),"parts":[{"t":"text","v":"still here"}],
                "event":{"type":"notice","label":"Смотрит подряд · 5 стримов"}}),
        ),
        (
            "another milestone shows the system message",
            r"@id=u12;msg-id=viewermilestone;msg-param-category=other;msg-param-value=5;system-msg=Ann\sdid\sit;display-name=Ann;user-id=1",
            json!({"id":"tw:u12","user":user(Some("1"),"Ann",json!([])),"parts":[],"event":{"type":"notice","label":"Ann did it"}}),
        ),
    ];
    for (name, tags, mut want) in cases {
        let line = if tags.contains(" :tmi.twitch.tv") {
            tags.to_string()
        } else {
            format!("{tags} {SERVER} USERNOTICE #somechan")
        };
        want["platform"] = json!("twitch");
        want["channel"] = json!("somechan");
        assert_eq!(wire(&line), want, "{name}");
    }
    // Without a system message an unknown notice is not worth showing.
    assert!(
        event_of(&format!("@id=u10;msg-id=ritual;display-name=Ann {SERVER} USERNOTICE #somechan :hello")).is_none()
    );
    assert!(event_of(&format!("@msg-id=sub;display-name=Ann {SERVER} USERNOTICE #somechan")).is_none());
}

#[test]
fn the_last_emote_of_a_gigantified_message_is_big() {
    let line = |id: &str| {
        format!(
            "@id=g1;msg-id={id};emotes=25:0-4,9-13;display-name=Ann;user-id=1 {ANN} PRIVMSG #somechan :Kappa hi Kappa!"
        )
    };
    let kappa = json!({"t":"emote","name":"Kappa","url":KAPPA});
    let big = json!({"t":"emote","name":"Kappa","url":KAPPA,"big":true});
    let text = |v: &str| json!({"t":"text","v":v});
    assert_eq!(wire(&line("gigantified-emote-message"))["parts"], json!([kappa, text(" hi "), big, text("!")]));
    assert_eq!(wire(&line("highlighted-message"))["parts"], json!([kappa, text(" hi "), kappa, text("!")]));
}

#[test]
fn moderation() {
    let user = |id: &str, reason: Reason| Event::Remove {
        selector: Selector::User { platform: Platform::Twitch, channel: Some("somechan".into()), user_id: id.into() },
        reason,
    };
    let cases: Vec<(&str, String, Option<Event>)> = vec![
        (
            "CLEARMSG",
            format!("@login=foo;room-id=1;target-msg-id=abc-123;tmi-sent-ts=1 {SERVER} CLEARMSG #somechan :bad word"),
            Some(Event::Remove { selector: Selector::Id { id: "tw:abc-123".into() }, reason: Reason::DELETED }),
        ),
        ("CLEARMSG without a target", format!("@login=foo {SERVER} CLEARMSG #somechan :x"), None),
        (
            "timeout of 10 minutes",
            format!("@ban-duration=600;room-id=1;target-user-id=111 {SERVER} CLEARCHAT #somechan :foo"),
            Some(user("111", Reason::timeout(10.0))),
        ),
        (
            "a short timeout is at least a minute",
            format!("@ban-duration=30;target-user-id=112 {SERVER} CLEARCHAT #somechan :bar"),
            Some(user("112", Reason::timeout(1.0))),
        ),
        (
            "ninety seconds round to two minutes",
            format!("@ban-duration=90;target-user-id=114 {SERVER} CLEARCHAT #somechan :bar"),
            Some(user("114", Reason::timeout(2.0))),
        ),
        (
            "a ban has no duration",
            format!("@room-id=1;target-user-id=113 {SERVER} CLEARCHAT #somechan :baz"),
            Some(user("113", Reason::BAN)),
        ),
        (
            "a zero duration is a ban",
            format!("@ban-duration=0;target-user-id=115 {SERVER} CLEARCHAT #somechan :baz"),
            Some(user("115", Reason::BAN)),
        ),
        (
            "a broken duration is a ban",
            format!("@ban-duration=soon;target-user-id=116 {SERVER} CLEARCHAT #somechan :baz"),
            Some(user("116", Reason::BAN)),
        ),
        (
            "nobody named: the chat was cleared",
            format!("@room-id=1;tmi-sent-ts=1 {SERVER} CLEARCHAT #somechan"),
            Some(Event::Clear),
        ),
    ];
    for (name, line, want) in cases {
        assert_eq!(event_of(&line), want, "{name}");
    }
    assert_eq!(Reason::timeout(10.0).minutes, Some(10));
}

#[test]
fn protocol_lines() {
    let ping = |token: &str| Some(Event::Ping(token.to_string()));
    assert_eq!(event_of("PING :tmi.twitch.tv"), ping("tmi.twitch.tv"));
    assert_eq!(event_of("PING :keepalive-77"), ping("keepalive-77"));
    assert_eq!(event_of("PING"), ping("tmi.twitch.tv"));
    assert_eq!(event_of("PING :"), ping("tmi.twitch.tv"));
    assert_eq!(event_of(&format!("{SERVER} RECONNECT")), Some(Event::Reconnect));
    assert_eq!(event_of(":justinfan1!justinfan1@justinfan1.tmi.twitch.tv JOIN #somechan"), Some(Event::Joined));
    assert_eq!(
        event_of(&format!("@room-id=12826;slow=0 {SERVER} ROOMSTATE #somechan")),
        Some(Event::RoomState { room_id: "12826".into() })
    );
    assert_eq!(event_of(&format!("@slow=0 {SERVER} ROOMSTATE #somechan")), None);
    for id in ["msg_channel_suspended", "msg_banned", "MSG_BANNED", r"channel\sdoes\snot\sexist"] {
        assert_eq!(
            event_of(&format!("@msg-id={id} {SERVER} NOTICE #somechan :nope")),
            Some(Event::ChannelRefused),
            "{id}"
        );
    }
    for id in ["msg_slowmode", "", "color_changed"] {
        assert_eq!(event_of(&format!("@msg-id={id} {SERVER} NOTICE #somechan :ok")), None, "{id}");
    }
    assert_eq!(event_of(&format!("{SERVER} NOTICE * :Login unsuccessful")), None);
    for ignored in [
        ":tmi.twitch.tv 001 justinfan1 :Welcome, GLHF!",
        ":tmi.twitch.tv CAP * ACK :twitch.tv/tags twitch.tv/commands",
        "@msg-id=x :tmi.twitch.tv USERSTATE #somechan",
        ":tmi.twitch.tv HOSTTARGET #somechan :other 5",
        "",
        "garbage",
    ] {
        assert_eq!(event_of(ignored), None, "{ignored:?}");
    }
}

/// An emote book that knows one emote and records the keys it was asked with.
struct OneEmote(Mutex<Vec<Option<String>>>);

impl EmoteBook for OneEmote {
    fn apply(&self, parts: Vec<Part>, channel: Option<&str>) -> Vec<Part> {
        self.0.lock().push(channel.map(str::to_string));
        parts
            .into_iter()
            .flat_map(|p| match p {
                Part::Text { v } if v.contains("KEKW") => {
                    let mut out = Vec::new();
                    for (i, piece) in v.split("KEKW").enumerate() {
                        if i > 0 {
                            out.push(Part::emote("KEKW", "https://cdn.7tv.app/emote/kekw/2x.webp"));
                        }
                        out.push(Part::text(piece));
                    }
                    out
                }
                other => vec![other],
            })
            .collect()
    }
    fn apply_youtube(&self, parts: Vec<Part>) -> Vec<Part> {
        parts
    }
    fn apply_youtube_shortcodes(&self, parts: Vec<Part>) -> Vec<Part> {
        parts
    }
    fn learn_youtube(&self, _: &str, _: &str) {}
    fn load_twitch_channel(&self, room_id: &str) -> String {
        format!("twitch:{room_id}")
    }
    fn load_kick_channel(&self, user_id: &str) -> String {
        format!("kick:{user_id}")
    }
    fn drop_kick_channel(&self, _: &str) {}
}

#[test]
fn third_party_emotes_use_the_channel_key_and_see_cleaned_text() {
    let book = OneEmote(Mutex::new(Vec::new()));
    let line = format!("@id=e1;emotes=25:0-4;display-name=Ann {ANN} PRIVMSG #somechan :Kappa KE\u{34f}KW KEKW");
    let Some(Event::Chat(msg)) = event_with(&line, &book, Some("twitch:12826")) else { panic!("no message") };
    assert_eq!(*book.0.lock(), [Some("twitch:12826".to_string())]);
    // The invisible character was removed before third-party emotes were looked up.
    assert_eq!(
        msg.parts,
        [
            Part::emote("Kappa", KAPPA),
            Part::text(" "),
            Part::emote("KEKW", "https://cdn.7tv.app/emote/kekw/2x.webp"),
            Part::text(" "),
            Part::emote("KEKW", "https://cdn.7tv.app/emote/kekw/2x.webp"),
        ]
    );

    // Before the room is known the book is asked without a key.
    let book = OneEmote(Mutex::new(Vec::new()));
    event_with(&format!("@id=e2;display-name=Ann {ANN} PRIVMSG #somechan :hi"), &book, None);
    assert_eq!(*book.0.lock(), [None]);

    // Events with text go through the same path.
    let book = OneEmote(Mutex::new(Vec::new()));
    let line = format!("@id=e3;msg-id=announcement;display-name=Ann {SERVER} USERNOTICE #somechan :KEKW");
    event_with(&line, &book, Some("twitch:1"));
    assert_eq!(*book.0.lock(), [Some("twitch:1".to_string())]);
}
