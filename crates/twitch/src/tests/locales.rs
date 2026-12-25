use std::collections::BTreeSet;

use streamchat_core::i18n::parse_catalog;

fn keys(catalog: &str, plural_forms: &[&str]) -> BTreeSet<String> {
    parse_catalog(catalog)
        .into_iter()
        .map(|(key, _)| {
            let form = key.rsplit_once('.').map(|(_, f)| f).unwrap_or("");
            match plural_forms.contains(&form) {
                true => key.rsplit_once('.').map(|(k, _)| k.to_string()).unwrap_or(key),
                false => key,
            }
        })
        .collect()
}

#[test]
fn both_languages_have_the_same_keys() {
    let en = include_str!("../../locale/en-US.ini");
    let ru = include_str!("../../locale/ru-RU.ini");
    let forms = ["one", "few", "many", "other"];
    let (en_keys, ru_keys) = (keys(en, &forms), keys(ru, &forms));
    assert_eq!(en_keys, ru_keys);
    assert!(en_keys.len() > 20);
}

#[test]
fn counted_texts_have_every_form_they_need() {
    for (catalog, forms) in [
        (include_str!("../../locale/en-US.ini"), &["one", "other"][..]),
        (include_str!("../../locale/ru-RU.ini"), &["one", "few", "many"][..]),
    ] {
        let entries = parse_catalog(catalog);
        for base in ["Twitch.Event.Bits", "Twitch.Event.GiftSubs", "Twitch.Event.Raid", "Twitch.Event.WatchStreak"] {
            for form in forms {
                let key = format!("{base}.{form}");
                let text = entries.iter().find(|(k, _)| *k == key).map(|(_, v)| v.as_str());
                assert!(text.is_some_and(|t| t.contains("{n}")), "{key}");
            }
        }
    }
}

#[test]
fn english_texts() {
    let en = parse_catalog(include_str!("../../locale/en-US.ini"));
    let text = |key: &str| en.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone()).unwrap_or_default();
    assert_eq!(text("Twitch.Status.Connecting"), "Connecting…");
    assert_eq!(text("Twitch.Status.Reconnecting"), "Reconnecting in {seconds} s…");
    assert_eq!(text("Twitch.Event.Bits.one"), "{n} bit");
    assert_eq!(text("Twitch.Event.GiftSub"), "Gifts a sub → {recipient}");
}
