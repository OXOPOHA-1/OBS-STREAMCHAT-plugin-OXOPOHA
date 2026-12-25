//! The message in the preview of the filters.

use std::sync::Mutex;

use streamchat_core::i18n::{self, Lang};
use streamchat_core::model::Platform;
use streamchat_rules::filters_demo_message;

static LANG: Mutex<()> = Mutex::new(());

fn in_lang(lang: Lang) -> std::sync::MutexGuard<'static, ()> {
    let guard = LANG.lock().unwrap_or_else(|e| e.into_inner());
    streamchat_rules::register_locales();
    i18n::set_lang(lang);
    guard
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
        assert_eq!(m.user.name, "OXOPOHA");
        assert_eq!(m.user.color, "#daa520");
        assert_eq!(m.user.badges[0].kind, "moderator");
        assert_eq!(m.user.badges[0].title, "Модератор");
        assert_eq!(m.plain_text(), "ну это просто пиздец, КОТхихи");
    }
    let _g = in_lang(Lang::En);
    assert!(filters_demo_message().plain_text().contains("CATlol"));
}
