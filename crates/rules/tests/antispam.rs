//! Anti-spam marking, spam keys and repeat keys.

use streamchat_core::model::{Badge, EventInfo, Message, Part, Platform, Spam, User};
use streamchat_rules::{Antispam, AntispamSettings, repeat_key, spam_key};

fn key(s: &str) -> String {
    spam_key(&[Part::text(s)])
}

fn msg_from(platform: Platform, id: &str, text: &str) -> Message {
    let user =
        User { id: Some(id.into()), name: format!("user{id}"), color: "#fff".into(), badges: vec![], avatar: None };
    Message::new(format!("m{text}"), platform, "chan", user, vec![Part::text(text)])
}

fn msg(id: &str, text: &str) -> Message {
    msg_from(Platform::Twitch, id, text)
}

fn cfg() -> AntispamSettings {
    AntispamSettings { enabled: true, repeats: 2, window: 60, flood: 0, exempt_mods: true }
}

#[test]
fn numbers_are_different_messages_stretched_letters_are_not() {
    let k: std::collections::HashSet<_> = ["100", "10", "1000", "10000"].iter().map(|s| key(s)).collect();
    assert_eq!(k.len(), 4);
    let k: std::collections::HashSet<_> = ["1", "11", "111"].iter().map(|s| key(s)).collect();
    assert_eq!(k.len(), 3);
    assert_eq!(key("кууупи  слоона"), key("КУПИ СЛОНА"));
    assert_eq!(key("ахаааа"), key("ахааааааа"));
    assert_eq!(key("урааааа"), key("ураааааааааа"));
    assert_eq!(key("ПРИВЕТ!!!"), key("привет"));
    assert_eq!(key("привет привет?"), key("привет"));
    assert_eq!(key("😂😂😂"), key("😂😂😂😂😂"));
    assert_eq!(key(")))"), key("))))))"));
    assert_eq!(key("+"), key("++++"));
}

#[test]
fn key_normalization_details() {
    assert_eq!(key("  Ёж   ЕЖ "), "еж");
    assert_eq!(key("купите курс!"), key("купите курс."));
    assert_eq!(key("«купите курс»"), "купите курс");
    assert_eq!(key("???"), "?");
    assert_ne!(key("???"), key(")))"), "a message of only symbols is compared by them");
    assert_eq!(key(""), "");
    assert_eq!(key("!!! ???"), "! ?");
    assert_eq!(key("he\u{200b}llo \u{feff}world"), "helo world");
    assert_eq!(key("a\u{fe0f}b"), "ab");
    assert_eq!(key("a b b a"), "a b a", "only consecutive duplicate words fold");
    assert_eq!(key("a1 a11"), "a1 a11", "digits keep their length");
    assert_eq!(key("a  \t\n b"), "a b");
}

#[test]
fn look_alike_letters_are_different_letters() {
    // Latin "p" and Cyrillic "р" are not unified: the key stays as typed.
    assert_ne!(key("привет"), key("пpивет"));
    assert_ne!(key("привет"), key("privet"));
    assert_ne!(key("cat"), key("сat"));
    assert_eq!(key("сat"), key("сaaat"));
    assert_eq!(key("Cat"), key("cAt"));
    assert_ne!(key("ß"), key("ss"));
}

#[test]
fn emotes_count_by_name() {
    let with = |name: &str| spam_key(&[Part::text("hi"), Part::emote(name, "https://x/e"), Part::text("there")]);
    assert_eq!(with("Kappa"), "hi kapa there", "letters collapse in names too");
    assert_eq!(with("Kappa"), with("kappa"));
    assert_ne!(with("Kappa"), with("KEKW"));
    let adjacent = spam_key(&[Part::emote("a", "u"), Part::emote("a", "u")]);
    assert_eq!(adjacent, "a");
}

#[test]
fn repeat_key_is_stable_and_only_for_ordinary_messages() {
    let a = msg("1", "Привет!!!");
    let b = msg("2", "привет");
    let ka = repeat_key(&a).unwrap();
    assert_eq!(ka, repeat_key(&b).unwrap());
    assert_eq!(ka, repeat_key(&a).unwrap());
    assert_ne!(ka, repeat_key(&msg("1", "пока")).unwrap());
    assert!(ka.len() <= 13 && ka.bytes().all(|c| c.is_ascii_digit() || c.is_ascii_lowercase()));
    // The same text on another platform and from another user is the same message.
    assert_eq!(ka, repeat_key(&msg_from(Platform::Kick, "9", "ПРИВЕТ")).unwrap());

    let mut event = msg("1", "привет");
    event.event = Some(EventInfo { kind: "raid".into(), label: "x".into(), ..Default::default() });
    assert_eq!(repeat_key(&event), None);
    let mut cmd = msg("1", "привет");
    cmd.cmd = true;
    assert_eq!(repeat_key(&cmd), None);
    let mut test = msg("1", "привет");
    test.test = true;
    assert_eq!(repeat_key(&test), None);
    assert_eq!(repeat_key(&msg("1", "   ")), None);
    assert_eq!(repeat_key(&msg("1", "\u{200b}\u{200b}")), None);
    let empty = Message::new("x", Platform::Kick, "c", User::default(), vec![]);
    assert_eq!(repeat_key(&empty), None);
    // Emotes only: counted by name.
    let emotes = Message::new("x", Platform::Kick, "c", User::default(), vec![Part::emote("KEKW", "u")]);
    assert!(repeat_key(&emotes).is_some());
}

#[test]
fn repeats_are_marked_after_the_allowed_number() {
    let spam = Antispam::new();
    let c = cfg();
    let mut results = Vec::new();
    for i in 0..4u64 {
        let mut m = msg("1", "купи слона");
        results.push(spam.check(&mut m, &c, 1000 + i * 1000));
        assert_eq!(m.spam, results[i as usize]);
    }
    assert_eq!(results, [None, None, Some(Spam::Repeat), Some(Spam::Repeat)]);
    // Another author, another text: fine.
    assert_eq!(spam.check(&mut msg("2", "купи слона"), &c, 5000), None);
    assert_eq!(spam.check(&mut msg("1", "другое"), &c, 5000), None);
}

#[test]
fn only_shown_messages_enter_the_window() {
    let spam = Antispam::new();
    let c = AntispamSettings { repeats: 1, window: 10, ..cfg() };
    assert_eq!(spam.check(&mut msg("1", "a"), &c, 0), None);
    // Spam attempts do not extend the memory: after the first message ages out the text is allowed again.
    assert_eq!(spam.check(&mut msg("1", "a"), &c, 4000), Some(Spam::Repeat));
    assert_eq!(spam.check(&mut msg("1", "a"), &c, 9000), Some(Spam::Repeat));
    assert_eq!(spam.check(&mut msg("1", "a"), &c, 10_001), None);
}

#[test]
fn the_window_is_the_repeat_window() {
    let spam = Antispam::new();
    let c = AntispamSettings { repeats: 2, window: 5, ..cfg() };
    assert_eq!(spam.check(&mut msg("1", "x"), &c, 0), None);
    assert_eq!(spam.check(&mut msg("1", "x"), &c, 4000), None);
    assert_eq!(spam.check(&mut msg("1", "x"), &c, 4500), Some(Spam::Repeat));
    // 6 s after the first one: only one remains inside the 5 s window.
    assert_eq!(spam.check(&mut msg("1", "x"), &c, 6000), None);
}

#[test]
fn flood_counts_every_shown_message_in_ten_seconds() {
    let spam = Antispam::new();
    let c = AntispamSettings { flood: 3, ..cfg() };
    for (i, text) in ["a", "b", "c"].iter().enumerate() {
        assert_eq!(spam.check(&mut msg("1", text), &c, i as u64 * 1000), None);
    }
    assert_eq!(spam.check(&mut msg("1", "d"), &c, 3000), Some(Spam::Flood));
    assert_eq!(spam.check(&mut msg("1", "e"), &c, 9999), Some(Spam::Flood));
    // The first message is 10 s old: it no longer counts.
    assert_eq!(spam.check(&mut msg("1", "f"), &c, 10_000), None);
    // A repeat is reported as a repeat before a flood.
    let mut m = msg("2", "same");
    let c2 = AntispamSettings { flood: 2, repeats: 1, ..cfg() };
    assert_eq!(spam.check(&mut m, &c2, 0), None);
    assert_eq!(spam.check(&mut msg("2", "same"), &c2, 10), Some(Spam::Repeat));
    assert_eq!(spam.check(&mut msg("2", "other"), &c2, 20), None);
    assert_eq!(spam.check(&mut msg("2", "third"), &c2, 30), Some(Spam::Flood));
}

#[test]
fn empty_keys_never_count_as_repeats() {
    let spam = Antispam::new();
    let c = AntispamSettings { repeats: 1, ..cfg() };
    for i in 0..5 {
        assert_eq!(spam.check(&mut msg("1", "\u{200b}"), &c, i), None);
    }
}

#[test]
fn exemptions() {
    let spam = Antispam::new();
    let c = AntispamSettings { repeats: 1, ..cfg() };
    let mut test = msg("1", "x");
    test.test = true;
    let mut event = msg("1", "x");
    event.event = Some(EventInfo { kind: "sub".into(), label: "l".into(), ..Default::default() });
    let mut cmd = msg("1", "x");
    cmd.cmd = true;
    for _ in 0..3 {
        for m in [&mut test, &mut event, &mut cmd] {
            assert_eq!(spam.check(m, &c, 0), None);
            assert_eq!(m.spam, None);
        }
    }
    assert_eq!(spam.size(), 0);

    let modmsg = |kind: &str| {
        let mut m = msg("7", "x");
        m.user.badges = vec![Badge::new(kind, "t")];
        m
    };
    for kind in ["moderator", "broadcaster"] {
        for _ in 0..3 {
            assert_eq!(spam.check(&mut modmsg(kind), &c, 0), None, "{kind}");
        }
    }
    let strict = AntispamSettings { exempt_mods: false, ..c.clone() };
    assert_eq!(spam.check(&mut modmsg("moderator"), &strict, 0), None);
    assert_eq!(spam.check(&mut modmsg("moderator"), &strict, 1), Some(Spam::Repeat));
    // A vip is not a moderator.
    spam.check(&mut modmsg("vip"), &c, 0);
    assert_eq!(spam.check(&mut modmsg("vip"), &c, 1), Some(Spam::Repeat));

    let off = AntispamSettings { enabled: false, ..c };
    for _ in 0..3 {
        assert_eq!(spam.check(&mut msg("5", "x"), &off, 0), None);
    }
}

#[test]
fn authors_are_told_apart_by_platform_and_id_or_name() {
    let spam = Antispam::new();
    let c = AntispamSettings { repeats: 1, ..cfg() };
    assert_eq!(spam.check(&mut msg_from(Platform::Twitch, "1", "x"), &c, 0), None);
    assert_eq!(spam.check(&mut msg_from(Platform::Kick, "1", "x"), &c, 0), None);
    assert_eq!(spam.check(&mut msg_from(Platform::Twitch, "1", "x"), &c, 1), Some(Spam::Repeat));
    // No id: the name identifies the author.
    let anon = |name: &str| {
        let mut m = msg("0", "x");
        m.user.id = None;
        m.user.name = name.into();
        m
    };
    assert_eq!(spam.check(&mut anon("Ann"), &c, 0), None);
    assert_eq!(spam.check(&mut anon("Bob"), &c, 0), None);
    assert_eq!(spam.check(&mut anon("Ann"), &c, 1), Some(Spam::Repeat));
}

#[test]
fn history_is_bounded_and_idle_authors_are_forgotten() {
    let spam = Antispam::new();
    let c = AntispamSettings { repeats: 20, window: 3600, flood: 0, ..cfg() };
    for i in 0..400u64 {
        assert_eq!(spam.check(&mut msg("1", &format!("text {i}")), &c, i), None);
    }
    assert_eq!(spam.size(), 1);
    spam.check(&mut msg("2", "x"), &c, 1000);
    assert_eq!(spam.size(), 2);
    spam.sweep(1000 + 3_599_000);
    assert_eq!(spam.size(), 2);
    spam.sweep(1000 + 3_600_001);
    assert_eq!(spam.size(), 0);

    // Idle authors also go away on their own while messages keep coming.
    let c = AntispamSettings { window: 5, ..cfg() };
    spam.check(&mut msg("a", "x"), &c, 100_000);
    spam.check(&mut msg("b", "x"), &c, 160_000);
    assert_eq!(spam.size(), 1);
}

#[test]
fn settings_are_read_from_filters() {
    let f = serde_json::json!({ "antispam": { "enabled": true, "repeats": 99, "window": "30", "flood": 1, "exemptMods": false } });
    let s = AntispamSettings::from_filters(&f);
    assert_eq!(s, AntispamSettings { enabled: true, repeats: 20, window: 30, flood: 2, exempt_mods: false });
    assert_eq!(AntispamSettings::from_filters(&serde_json::json!(null)), AntispamSettings::default());
    assert_eq!(AntispamSettings::from_section(&serde_json::json!(5)), AntispamSettings::default());
}
