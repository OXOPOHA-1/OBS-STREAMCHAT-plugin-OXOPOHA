//! Translations for everything the Rust side says to people: statuses, event labels, errors.
//!
//! Each crate keeps its own catalogs in the OBS locale format (`key="text"` per line) and
//! registers them once at start-up. English is the fallback for a key missing in the active
//! language; a key missing everywhere is shown as is, which makes a forgotten string obvious.
//!
//! Placeholders are written `{name}`. Counted strings use the suffixes `.one`, `.few`, `.many`
//! and `.other` (Russian and Ukrainian need three forms, English two).

use std::collections::HashMap;
use std::sync::OnceLock;

use parking_lot::RwLock;

/// A user-interface language.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lang {
    En,
    Ru,
    Uk,
}

impl Lang {
    pub const ALL: [Lang; 3] = [Lang::En, Lang::Ru, Lang::Uk];

    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Ru => "ru",
            Lang::Uk => "uk",
        }
    }

    /// The OBS locale whose file holds this language.
    pub fn obs_locale(self) -> &'static str {
        match self {
            Lang::En => "en-US",
            Lang::Ru => "ru-RU",
            Lang::Uk => "uk-UA",
        }
    }

    /// Picks a language from a locale such as `ru-RU` or `en_GB`. Anything we have no
    /// translation for gets English; people can always choose another language in the settings.
    pub fn from_locale(locale: &str) -> Lang {
        let l = locale.trim().to_ascii_lowercase();
        let primary = l.split(['-', '_']).next().unwrap_or("");
        Lang::parse(primary).unwrap_or(Lang::En)
    }

    /// Reads a setting value: `en`, `ru`, `uk`; anything else (including `auto`) is `None`.
    pub fn parse(code: &str) -> Option<Lang> {
        Lang::ALL.into_iter().find(|l| l.code() == code)
    }

    fn plural(self, n: u64) -> &'static str {
        match self {
            Lang::En => {
                if n == 1 {
                    "one"
                } else {
                    "other"
                }
            }
            Lang::Ru | Lang::Uk => {
                let (d, dd) = (n % 10, n % 100);
                if d == 1 && dd != 11 {
                    "one"
                } else if (2..=4).contains(&d) && !(12..=14).contains(&dd) {
                    "few"
                } else {
                    "many"
                }
            }
        }
    }
}

struct Registry {
    lang: Lang,
    catalogs: HashMap<Lang, HashMap<String, String>>,
}

fn registry() -> &'static RwLock<Registry> {
    static R: OnceLock<RwLock<Registry>> = OnceLock::new();
    R.get_or_init(|| RwLock::new(Registry { lang: Lang::En, catalogs: HashMap::new() }))
}

/// Parses the OBS locale format: `Key="Text"` lines, `#` or `;` comments, `\n` and `\"` escapes.
pub fn parse_catalog(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let value = value.trim();
        let value = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(value);
        let mut text = String::with_capacity(value.len());
        let mut chars = value.chars();
        while let Some(c) = chars.next() {
            if c != '\\' {
                text.push(c);
                continue;
            }
            match chars.next() {
                Some('n') => text.push('\n'),
                Some(other) => text.push(other),
                None => text.push('\\'),
            }
        }
        out.push((key.trim().to_string(), text));
    }
    out
}

/// Adds a catalog. Later registrations override earlier keys.
pub fn register(lang: Lang, catalog: &str) {
    let mut r = registry().write();
    r.catalogs.entry(lang).or_default().extend(parse_catalog(catalog));
}

pub fn set_lang(lang: Lang) {
    registry().write().lang = lang;
}

pub fn lang() -> Lang {
    registry().read().lang
}

fn lookup(r: &Registry, key: &str) -> Option<String> {
    let find = |l: Lang| r.catalogs.get(&l).and_then(|c| c.get(key)).cloned();
    find(r.lang).or_else(|| find(Lang::En))
}

/// The text for `key` in the active language.
pub fn t(key: &str) -> String {
    lookup(&registry().read(), key).unwrap_or_else(|| key.to_string())
}

/// The text for `key` with `{name}` placeholders filled in.
pub fn tf(key: &str, args: &[(&str, &dyn std::fmt::Display)]) -> String {
    fill(t(key), args)
}

/// A counted text: picks `key.one` / `key.few` / `key.many` / `key.other` for `n` and fills `{n}`.
pub fn tn(key: &str, n: u64, args: &[(&str, &dyn std::fmt::Display)]) -> String {
    let text = {
        let r = registry().read();
        let form = r.lang.plural(n);
        lookup(&r, &format!("{key}.{form}"))
            .or_else(|| lookup(&r, &format!("{key}.other")))
            .or_else(|| lookup(&r, key))
            .unwrap_or_else(|| key.to_string())
    };
    fill(fill(text, &[("n", &n)]), args)
}

fn fill(mut text: String, args: &[(&str, &dyn std::fmt::Display)]) -> String {
    for (name, value) in args {
        let needle = format!("{{{name}}}");
        if text.contains(&needle) {
            text = text.replace(&needle, &value.to_string());
        }
    }
    text
}

/// Every key of a language (with English filling the gaps), for sending the dictionary to pages.
pub fn dictionary(lang: Lang) -> HashMap<String, String> {
    let r = registry().read();
    let mut out = r.catalogs.get(&Lang::En).cloned().unwrap_or_default();
    if let Some(c) = r.catalogs.get(&lang) {
        out.extend(c.iter().map(|(k, v)| (k.clone(), v.clone())));
    }
    out
}

/// `t!("key")`, `t!("key", name = value, …)`.
#[macro_export]
macro_rules! t {
    ($key:expr) => {
        $crate::i18n::t($key)
    };
    ($key:expr, $($name:ident = $value:expr),+ $(,)?) => {
        $crate::i18n::tf($key, &[$((stringify!($name), &$value as &dyn ::std::fmt::Display)),+])
    };
}

/// `tn!("key", n)`, `tn!("key", n, name = value, …)`: counted text.
#[macro_export]
macro_rules! tn {
    ($key:expr, $n:expr) => {
        $crate::i18n::tn($key, $n as u64, &[])
    };
    ($key:expr, $n:expr, $($name:ident = $value:expr),+ $(,)?) => {
        $crate::i18n::tn($key, $n as u64, &[$((stringify!($name), &$value as &dyn ::std::fmt::Display)),+])
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalogs_plurals_and_fallback() {
        register(
            Lang::En,
            "# comment\nT.Hello=\"Hello, {name}!\"\nT.Bits.one=\"{n} bit\"\nT.Bits.other=\"{n} bits\"\nT.OnlyEn=\"only\"\nT.Quote=\"say \\\"hi\\\"\\nbye\"\n",
        );
        register(
            Lang::Ru,
            "T.Hello=\"Привет, {name}!\"\nT.Bits.one=\"{n} бит\"\nT.Bits.few=\"{n} бита\"\nT.Bits.many=\"{n} битов\"\n",
        );
        set_lang(Lang::Ru);
        assert_eq!(t!("T.Hello", name = "Аня"), "Привет, Аня!");
        assert_eq!(tn!("T.Bits", 1), "1 бит");
        assert_eq!(tn!("T.Bits", 3), "3 бита");
        assert_eq!(tn!("T.Bits", 11), "11 битов");
        assert_eq!(tn!("T.Bits", 21), "21 бит");
        assert_eq!(tn!("T.Bits", 100), "100 битов");
        assert_eq!(t("T.OnlyEn"), "only");
        assert_eq!(t("T.Missing"), "T.Missing");
        assert_eq!(dictionary(Lang::Ru)["T.OnlyEn"], "only");
        set_lang(Lang::En);
        assert_eq!(tn!("T.Bits", 1), "1 bit");
        assert_eq!(tn!("T.Bits", 5), "5 bits");
        assert_eq!(t("T.Quote"), "say \"hi\"\nbye");
        assert_eq!(Lang::from_locale("ru-RU"), Lang::Ru);
        assert_eq!(Lang::from_locale("uk-UA"), Lang::Uk);
        assert_eq!(Lang::from_locale("pt_BR"), Lang::En);
        assert_eq!(Lang::Uk.plural(22), "few");
    }
}
