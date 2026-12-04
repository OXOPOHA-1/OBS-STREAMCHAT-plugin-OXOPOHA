//! Differential tests: expectations recorded from the reference implementation (tests/golden/*.json)
//! for a wide table of odd inputs.

use std::sync::Mutex;

use serde_json::Value;
use streamchat_core::i18n::{self, Lang};
use streamchat_core::model::{Emote, Part};
use streamchat_rules::commands::tokenize;
use streamchat_rules::filters::{detect_kind, merge_at, pattern_key, sanitize_at};
use streamchat_rules::spam_key;

/// Stamped on rules without a valid time; recorded as the string "NOW" on the reference side.
const NOW: u64 = 987_654_321_012;

static LANG: Mutex<()> = Mutex::new(());

fn russian() -> std::sync::MutexGuard<'static, ()> {
    let guard = LANG.lock().unwrap_or_else(|e| e.into_inner());
    streamchat_rules::register_locales();
    i18n::set_lang(Lang::Ru);
    guard
}

fn load(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn is_generated_id(s: &str) -> bool {
    let Some(rest) = s.strip_prefix("r_").or_else(|| s.strip_prefix("w_")) else { return false };
    rest.len() == 12 && rest.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The reference predates the combo fields of the anti-spam section; drop them from our side.
fn without_combo(mut v: Value) -> Value {
    if let Some(a) = v.get_mut("antispam").and_then(Value::as_object_mut) {
        for k in ["combo", "comboWindow", "comboDock"] {
            a.remove(k);
        }
    }
    v
}

/// Replaces what is random or clock-dependent by a marker, on both sides.
fn normalize(v: &mut Value) {
    match v {
        Value::Object(m) => {
            for (k, x) in m.iter_mut() {
                if k == "at" && x.as_u64() == Some(NOW) {
                    *x = Value::from("NOW");
                } else if k == "id" && x.as_str().is_some_and(is_generated_id) {
                    *x = Value::from("<id>");
                } else {
                    normalize(x);
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(normalize),
        _ => {}
    }
}

fn parts_of(v: &Value) -> Vec<Part> {
    serde_json::from_value(v.clone()).unwrap_or_else(|e| panic!("{v}: {e}"))
}

#[test]
fn spam_keys_match_the_reference() {
    let cases = load(include_str!("golden/spam_keys.json"));
    let cases = cases.as_array().unwrap();
    assert!(cases.len() > 100);
    for c in cases {
        let parts = parts_of(&c["parts"]);
        assert_eq!(spam_key(&parts), c["key"].as_str().unwrap(), "{}", c["parts"]);
    }
}

#[test]
fn sanitize_matches_the_reference() {
    let _g = russian();
    let cases = load(include_str!("golden/sanitize.json"));
    let cases = cases.as_array().unwrap();
    assert!(cases.len() > 140);
    for c in cases {
        let mut got = without_combo(sanitize_at(&c["input"], NOW));
        let mut want = c["out"].clone();
        normalize(&mut got);
        normalize(&mut want);
        assert_eq!(got, want, "input {}", c["input"]);
    }
}

#[test]
fn merge_matches_the_reference() {
    let _g = russian();
    let doc = load(include_str!("golden/merge.json"));
    let current = &doc["current"];
    for c in doc["cases"].as_array().unwrap() {
        let mut got = without_combo(merge_at(current, &c["patch"], &c["ops"], NOW));
        let mut want = c["out"].clone();
        normalize(&mut got);
        normalize(&mut want);
        assert_eq!(got, want, "patch {} ops {}", c["patch"], c["ops"]);
    }
}

#[test]
fn kinds_and_pattern_keys_match_the_reference() {
    for c in load(include_str!("golden/kinds.json")).as_array().unwrap() {
        let p = c["pattern"].as_str().unwrap();
        assert_eq!(detect_kind(p), c["kind"].as_str().unwrap(), "kind of {p:?}");
        assert_eq!(pattern_key(p, false), c["exact"].as_str().unwrap(), "exact key of {p:?}");
        assert_eq!(pattern_key(p, true), c["loose"].as_str().unwrap(), "loose key of {p:?}");
    }
}

#[test]
fn tokens_match_the_reference() {
    for c in load(include_str!("golden/tokens.json")).as_array().unwrap() {
        let parts = parts_of(&c["parts"]);
        let got: Vec<(String, String, Option<Emote>)> =
            tokenize(&parts).into_iter().map(|t| (t.text, t.alt, t.emote)).collect();
        let want = c["tokens"].as_array().unwrap();
        assert_eq!(got.len(), want.len(), "token count for {}", c["parts"]);
        for ((text, alt, emote), w) in got.iter().zip(want) {
            assert_eq!(text, w["text"].as_str().unwrap(), "{}", c["parts"]);
            assert_eq!(alt, w["alt"].as_str().unwrap(), "{}", c["parts"]);
            assert_eq!(emote.is_some(), w["hasEmote"].as_bool().unwrap(), "{}", c["parts"]);
        }
    }
}
