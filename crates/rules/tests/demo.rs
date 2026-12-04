//! Demo messages in both languages.

use std::sync::Mutex;

use streamchat_core::i18n::{self, Lang};
use streamchat_core::model::Platform;
use streamchat_rules::{filters_demo_message, repeat_key, test_messages};

static LANG: Mutex<()> = Mutex::new(());

fn in_lang(lang: Lang) -> std::sync::MutexGuard<'static, ()> {
    let guard = LANG.lock().unwrap_or_else(|e| e.into_inner());
    streamchat_rules::register_locales();
    i18n::set_lang(lang);
    guard
}

#[test]
fn the_nine_test_messages_keep_their_shape() {
    let _g = in_lang(Lang::Ru);
    let list = test_messages(1_700_000_000_123);
    assert_eq!(list.len(), 9);
    for (i, m) in list.iter().enumerate() {
        assert_eq!(m.id, format!("test:1700000000123:{i}"));
        assert_eq!(m.channel, "test");
        assert!(m.test);
        assert_eq!(m.ts, 0);
        assert_eq!(repeat_key(m), None, "test messages have no repeat key");
    }
    let platforms: Vec<Platform> = list.iter().map(|m| m.platform).collect();
    use Platform::*;
    assert_eq!(platforms, [Youtube, Youtube, Twitch, Kick, Youtube, Twitch, Youtube, Kick, Twitch]);
    assert_eq!(list[0].user.name, "@Котейкин-з8472");
    assert_eq!(list[0].plain_text(), "Привет всем! 👋");
    assert_eq!(list[1].user.badges[0].kind, "member");
    assert_eq!(list[1].user.badges[0].title, "Спонсор");
    assert_eq!(list[4].user.badges[0].title, "Модератор");
    assert_eq!(list[8].user.badges[0].title, "Стример");
    assert_eq!(list[8].user.name, "СтримерПро");
    let sc = list[6].event.as_ref().unwrap();
    assert_eq!(
        (sc.kind.as_str(), sc.label.as_str(), sc.color.as_deref()),
        ("superchat", "Super Chat · 500,00 ₽", Some("#ffca28"))
    );
    let raid = list[7].event.as_ref().unwrap();
    assert_eq!((raid.kind.as_str(), raid.label.as_str(), raid.color.as_deref()), ("raid", "Рейд · 42 зрителя", None));
    assert!(list[7].parts.is_empty());
    // Shape on the wire: emoji flags and no stray fields.
    let json = serde_json::to_value(&list[1]).unwrap();
    assert_eq!(
        json["parts"][1],
        serde_json::json!({ "t": "emote", "name": ":face_with_tears_of_joy:", "url": "https://fonts.gstatic.com/s/e/notoemoji/15.1/1f602/72.png", "emoji": true })
    );
    assert_eq!(json["test"], true);
    let kappa = serde_json::to_value(&list[5]).unwrap();
    assert_eq!(
        kappa["parts"][1],
        serde_json::json!({ "t": "emote", "name": "Kappa", "url": "https://static-cdn.jtvnw.net/emoticons/v2/25/default/dark/2.0" })
    );
    assert_eq!(list[3].parts.len(), 5);
}

#[test]
fn english_variants() {
    let _g = in_lang(Lang::En);
    let list = test_messages(5);
    assert_eq!(list.len(), 9);
    assert_eq!(list[0].plain_text(), "Hi everyone! 👋");
    assert_eq!(list[1].user.badges[0].title, "Member");
    assert_eq!(list[7].event.as_ref().unwrap().label, "Raid · 42 viewers");
    assert_eq!(list[8].user.badges[0].title, "Streamer");
    assert_eq!(list[6].event.as_ref().unwrap().label, "Super Chat · $5.00");
    // The streamer is still recognized by badge kind, whatever the language.
    assert!(list[8].is_owner());
    assert!(list[4].is_mod() && !list[4].is_owner());
}

#[test]
fn filter_preview_sample() {
    {
        let _g = in_lang(Lang::Ru);
        let m = filters_demo_message();
        assert_eq!(m.id, "demo:filters");
        assert_eq!(m.platform, Platform::Twitch);
        assert_eq!(m.channel, "test");
        assert!(m.test);
        assert_eq!(m.user.name, "ModTester");
        assert_eq!(m.user.color, "#B48CFF");
        assert_eq!(m.user.badges[0].kind, "moderator");
        assert_eq!(m.user.badges[0].title, "Модератор");
        assert_eq!(m.plain_text(), "ну это просто пиздец, КОТхихи");
    }
    let _g = in_lang(Lang::En);
    assert!(filters_demo_message().plain_text().contains("CATlol"));
}

#[test]
fn every_key_exists_in_both_catalogs() {
    let en: Vec<String> =
        i18n::parse_catalog(include_str!("../locale/en-US.ini")).into_iter().map(|(k, _)| k).collect();
    let ru: Vec<String> =
        i18n::parse_catalog(include_str!("../locale/ru-RU.ini")).into_iter().map(|(k, _)| k).collect();
    // Plural forms differ between the languages; compare the keys without the form suffix.
    let base = |k: &String| {
        k.rsplit_once('.')
            .filter(|(_, f)| ["one", "few", "many", "other"].contains(f))
            .map_or(k.clone(), |(b, _)| b.to_string())
    };
    let set = |v: &Vec<String>| v.iter().map(base).collect::<std::collections::BTreeSet<_>>();
    assert_eq!(set(&en), set(&ru));
    assert!(en.len() > 40);
}
