//! The same results as the pages: `web/dev/make-filter-cases.mjs` records what `filters.js` does
//! with a few thousand inputs. After a change there, run it and make these pass again.

use std::collections::HashMap;
use std::time::Instant;

use serde_json::Value;

use super::*;

fn strings(v: &Value) -> Vec<String> {
    v.as_array().unwrap().iter().map(|s| s.as_str().unwrap().to_string()).collect()
}

fn parts(v: &Value) -> Vec<Part> {
    let part = |p: &Value| match p.as_str() {
        Some(text) => Part::text(text),
        None => Part::Emote(Emote {
            name: p["name"].as_str().unwrap().into(),
            url: "https://cdn.example/e.webp".into(),
            emoji: None,
            char: p["char"].as_str().map(Into::into),
            big: false,
        }),
    };
    v.as_array().unwrap().iter().map(part).collect()
}

/// A result in the short form of the case file.
fn short(cleaned: &Cleaned, original: &[Part]) -> Value {
    let unchanged: Vec<Clean> = Cleaner::new(&Value::Null).clean(original).parts;
    if cleaned.parts == unchanged {
        return 0.into();
    }
    let flags = format!("{}{}", if cleaned.hide { "h" } else { "" }, if cleaned.command { "c" } else { "" });
    let part = |p: &Clean| match p {
        Clean::Text(text) => Value::from(text.as_str()),
        Clean::Stars { shown, orig } => Value::from(vec!["*", shown, orig]),
        Clean::Picture(p) => match &p.instead_of {
            Some(orig) => Value::from(vec![if p.covers { "covers" } else { "instead" }, &p.name, &p.url, orig]),
            None => Value::from(vec!["emote", &p.name]),
        },
    };
    std::iter::once(flags.into()).chain(cleaned.parts.iter().map(part)).collect()
}

/// The swear words of a text with their groups, whether or not the filter is on.
fn words(cleaner: &Cleaner, text: &str) -> String {
    let word = |f: Found| {
        let group = match f.source {
            Source::Group(g) => GROUPS[g].id,
            Source::Own(_) => "extra",
        };
        format!("{group}:{}", &text[f.start..f.end])
    };
    scan(text, &cleaner.swears).into_iter().map(word).collect::<Vec<_>>().join(" ")
}

fn result(cleaner: Option<&Cleaner>, case: &Value) -> Value {
    let text = || case[2].as_str().unwrap();
    match (case[0].as_str().unwrap(), cleaner) {
        ("message", Some(cleaner)) => {
            let parts = parts(&case[2]);
            short(&cleaner.clean(&parts), &parts)
        }
        ("words", Some(cleaner)) => words(cleaner, text()).into(),
        ("name", Some(cleaner)) => {
            let name = cleaner.name(text());
            if name == text() { 0.into() } else { name.into() }
        }
        _ => i32::from(Mentions::new(&strings(&case[1]), &[]).found_in(text())).into(),
    }
}

/// Cases that come out different: `[input, expected, found]`.
fn differences(file: &str) -> (usize, Vec<String>) {
    let file: Value = serde_json::from_str(file).unwrap();
    let cleaners: HashMap<&str, Cleaner> =
        file["settings"].as_object().unwrap().iter().map(|(name, s)| (name.as_str(), Cleaner::new(s))).collect();
    let cases = file["cases"].as_array().unwrap();
    let different = cases.iter().filter_map(|case| {
        let result = result(case[1].as_str().and_then(|name| cleaners.get(name)), case);
        (result != case[3]).then(|| format!("{case}\n    {result}"))
    });
    (cases.len(), different.collect())
}

#[test]
fn the_pages_and_the_plugin_agree() {
    let (all, different) = differences(include_str!("../../../../tests/fixtures/filter-cases.json"));
    assert!(all > 3000);
    assert!(different.is_empty(), "{} of {all} differ:\n{}", different.len(), different.join("\n"));
}

/// For a one-time comparison with many more cases, see `make-filter-cases.mjs --fuzz`.
#[test]
#[ignore = "needs a file of cases"]
fn random_cases_agree() {
    let file = std::fs::read_to_string(std::env::var("STREAMCHAT_FILTER_CASES").unwrap()).unwrap();
    let (all, different) = differences(&file);
    println!("{} of {all} differ", different.len());
    different.iter().take(40).for_each(|d| println!("{d}"));
    assert!(different.is_empty());
}

fn settings(name: &str) -> Value {
    let file: Value = serde_json::from_str(include_str!("../../../../tests/fixtures/filter-cases.json")).unwrap();
    file["settings"][name].clone()
}

/// Whatever is written, it must not hold up the chat.
#[test]
fn no_text_takes_long() {
    let cleaner = Cleaner::new(&settings("pictures"));
    for text in ["ху", "аa@4", "по", "}{", "х у й ", "а.", "п1", "a-", "w.a/", "сам ", "ее", "\u{301}", "пипипепе"]
    {
        let text = text.repeat(4000 / text.chars().count());
        let start = Instant::now();
        cleaner.clean(&[Part::text(&text)]);
        assert!(start.elapsed().as_millis() < 500, "{:?} for {:.20}", start.elapsed(), text);
    }
}

#[test]
fn settings_of_any_shape_are_accepted() {
    for text in [
        "null",
        "[]",
        r#"{"censor": 1, "rules": {}}"#,
        r#"{"censor": {"extra": [null, 5, {}], "groups": []}, "rules": [1, {}]}"#,
    ] {
        let cleaner = Cleaner::new(&serde_json::from_str(text).unwrap());
        assert_eq!(cleaner.clean(&[Part::text("хуй")]).parts, [Clean::Text("хуй".into())]);
        assert_eq!(cleaner.name("хуй"), "хуй");
    }
}

/// `cargo test --release -p streamchat-rules cleaner -- --ignored --nocapture time`
#[test]
#[ignore = "a measurement"]
fn time_per_message() {
    let ordinary = [
        "привет как дела стример, это просто лучший стрим за всю неделю",
        "когда следующий турнир? не вижу смысла играть дальше",
        "lol nice stream, what is this game called",
        "спасибо за подписку ❤️ https://www.youtube.com/watch?v=abc",
        "да блять опять он накуй пошёл туда, сука",
        "gg",
    ];
    for name in ["everything", "pictures", "hide", "rules"] {
        let cleaner = Cleaner::new(&settings(name));
        for text in ordinary.map(Part::text).iter().chain([&Part::text(ordinary.join(" ").repeat(2))]) {
            let start = Instant::now();
            (0..2000).for_each(|_| drop(cleaner.clean(std::slice::from_ref(text))));
            let Part::Text { v } = text else { continue };
            println!("{:>8.1} µs {name}: {:.40}", start.elapsed().as_secs_f64() * 1e6 / 2000.0, v);
        }
    }
    let settings = settings("hide");
    let start = Instant::now();
    (0..100).for_each(|_| drop(Cleaner::new(&settings)));
    println!("{:>8.1} µs to read settings", start.elapsed().as_secs_f64() * 1e4);
}
