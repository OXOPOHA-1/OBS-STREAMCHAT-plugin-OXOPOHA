//! The plugin's own translations. They are compiled in, so the plugin needs no data folder.

use streamchat_core::i18n::{self, Lang};

const EN: &str = include_str!("../locale/en-US.ini");
const RU: &str = include_str!("../locale/ru-RU.ini");
const UK: &str = include_str!("../locale/uk-UA.ini");

/// Registers the plugin's catalogs with the shared translation registry. Idempotent.
pub fn register_locales() {
    i18n::register(Lang::En, EN);
    i18n::register(Lang::Ru, RU);
    i18n::register(Lang::Uk, UK);
}

/// Follows the OBS interface language (`ru-RU`, `en-US`…). The engine may later switch to the
/// language chosen in its own settings.
pub fn follow_obs_locale(locale: &str) {
    i18n::set_lang(Lang::from_locale(locale));
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::view::HOTKEYS;

    fn keys(catalog: &str) -> BTreeSet<String> {
        i18n::parse_catalog(catalog).into_iter().map(|(k, _)| k).collect()
    }

    /// Keys used as `t!("…")` in the given sources.
    fn used_keys(sources: &[&str]) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        for source in sources {
            for part in source.split("t!(\"").skip(1) {
                if let Some(end) = part.find('"') {
                    out.insert(part[..end].to_string());
                }
            }
        }
        out
    }

    #[test]
    fn catalogs_match_and_cover_the_code() {
        let en = keys(EN);
        assert_eq!(en, keys(RU), "en-US and ru-RU must have the same keys");
        assert_eq!(en, keys(UK), "en-US and uk-UA must have the same keys");
        let used = used_keys(&[
            include_str!("backend.rs"),
            include_str!("chat_source.rs"),
            include_str!("dock.rs"),
            include_str!("frontend.rs"),
            include_str!("host.rs"),
            include_str!("module.rs"),
            include_str!("resize.rs"),
            include_str!("source_props.rs"),
            include_str!("sources.rs"),
        ]);
        assert!(used.len() > 10, "the scan found too few keys: {used:?}");
        let mut needed = used;
        needed.extend(HOTKEYS.iter().map(|h| h.label.to_string()));
        let missing: Vec<_> = needed.difference(&en).collect();
        assert!(missing.is_empty(), "keys missing from the catalogs: {missing:?}");
        let unused: Vec<_> = en.difference(&needed).collect();
        assert!(unused.is_empty(), "keys nothing uses: {unused:?}");
    }

    #[test]
    fn language_follows_the_obs_locale() {
        register_locales();
        follow_obs_locale("ru-RU");
        assert_eq!(i18n::t("Plugin.Prop.Width"), "Ширина");
        follow_obs_locale("de-DE");
        assert_eq!(i18n::t("Plugin.Prop.Width"), "Width");
        follow_obs_locale("en-US");
    }
}
