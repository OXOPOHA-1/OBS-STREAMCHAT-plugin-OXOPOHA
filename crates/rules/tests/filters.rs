//! Sanitizing, merging and rule helpers of the filter settings.

use serde_json::{Value, json};
use streamchat_rules::filters::{
    self, RULES_MAX, apply_rule_ops, clean_pattern, clean_text, defaults, detect_kind, find_same_rule, image_urls,
    merge_at, pattern_key, sanitize_at, sanitize_image,
};

const NOW: u64 = 1_700_000_000_000;
const IMG: &str = "https://cdn.7tv.app/emote/AAA/2x.webp";

fn clean(v: Value) -> Value {
    sanitize_at(&v, NOW)
}

fn rule(pattern: &str) -> Value {
    json!({ "pattern": pattern, "image": { "url": IMG } })
}

fn ids(f: &Value) -> Vec<String> {
    f["rules"].as_array().unwrap().iter().map(|r| r["id"].as_str().unwrap().to_string()).collect()
}

fn patterns(rules: &[Value]) -> Vec<String> {
    rules.iter().map(|r| r["pattern"].as_str().unwrap().to_string()).collect()
}

#[test]
fn defaults_are_a_fixed_point_of_sanitize() {
    let d = defaults();
    assert_eq!(clean(d.clone()), d);
    assert_eq!(clean(Value::Null), d);
    assert_eq!(clean(json!([1, 2])), d);
    assert_eq!(clean(json!("text")), d);
    let sections: Vec<&str> = d.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(sections.len(), 5);
    for s in ["censor", "rules", "commands", "antispam", "highlight"] {
        assert!(sections.contains(&s));
    }
}

#[test]
fn hostile_documents_do_not_panic() {
    let junk = [
        json!(null),
        json!({}),
        json!([]),
        json!("x"),
        json!({ "censor": null, "rules": "x" }),
        json!({ "censor": { "groups": null, "extra": 5, "whitelist": 7 } }),
        json!({ "rules": [null, 1, { "pattern": "" }, { "pattern": "x", "image": {} }, []] }),
        json!({ "antispam": { "repeats": [1, 2], "window": {}, "flood": "abc", "combo": 5 } }),
        json!({ "highlight": { "words": 5, "users": [null, {}, 7], "color": 1 } }),
        json!({ "commands": { "add": 5, "remove": [], "who": {} } }),
    ];
    for j in junk {
        let c = clean(j.clone());
        assert_eq!(clean(c.clone()), c, "idempotent for {j}");
        assert_eq!(c.as_object().unwrap().len(), 5);
    }
}

#[test]
fn detect_kind_table() {
    let table = [
        ("кот", "word"),
        ("КОТхихи", "word"),
        ("!hype", "command"),
        ("добрый вечер", "phrase"),
        ("<3", "text"),
        ("))))", "text"),
        ("  кот  ", "word"),
        ("1337", "word"),
        ("!", "command"),
        ("😂", "text"),
        ("a b", "phrase"),
        ("", "text"),
        ("a\u{a0}b", "phrase"),
        ("٣٣", "word"),
    ];
    for (p, k) in table {
        assert_eq!(detect_kind(p), k, "{p:?}");
    }
}

#[test]
fn clean_text_limits_are_code_points() {
    assert_eq!(clean_text("  a \t\n b\u{7}c  ", 60), "a b c");
    assert_eq!(clean_text("😂😂😂😂", 3), "😂😂😂");
    assert_eq!(clean_pattern(&"я".repeat(80)).chars().count(), 60);
    assert_eq!(clean_text("ab  cd", 3), "ab");
    assert_eq!(clean_text("", 3), "");
}

#[test]
fn text_settings_accept_numbers_only_besides_strings() {
    let f = clean(json!({ "highlight": { "words": [5, 1.5, true, null, "x"] } }));
    assert_eq!(f["highlight"]["words"], json!(["5", "1.5", "x"]));
}

#[test]
fn image_rules() {
    let ok = |v: Value| sanitize_image(&v);
    assert_eq!(
        ok(json!({ "url": IMG, "name": "  Kappa ", "source": "7tv", "id": "01ABC" })),
        Some(json!({ "url": IMG, "name": "Kappa", "source": "7tv", "id": "01ABC" }))
    );
    // Remote images cannot claim to be uploads; local ones always are.
    assert_eq!(ok(json!({ "url": IMG, "source": "upload" })).unwrap()["source"], "url");
    assert_eq!(ok(json!({ "url": IMG, "source": "nonsense" })).unwrap()["source"], "url");
    assert_eq!(ok(json!({ "url": "/img/0123456789abcdef.png", "source": "url" })).unwrap()["source"], "upload");
    // Normalization of the address, as a page would see it.
    assert_eq!(ok(json!({ "url": "HTTPS://Example.COM" })).unwrap()["url"], "https://example.com/");
    // Extra slashes after the scheme are ignored by URL parsing, as in a browser.
    assert_eq!(ok(json!({ "url": "https:///a.png" })).unwrap()["url"], "https://a.png/");
    // Rejected addresses.
    let bad = [
        "http://example.com/a.png",
        "ftp://example.com/a.png",
        "/img/0123456789ABCDEF.png",
        "/img/0123456789abcde.png",
        "/img/0123456789abcdef.svg",
        "/img/0123456789abcdef.png/",
        "https://user:pw@example.com/a.png",
        "https://user@example.com/a.png",
        "https://",
        "https://exa mple.com/",
        "https://example.com/a'b.png",
        "javascript:alert(1)",
        "",
    ];
    for u in bad {
        assert_eq!(ok(json!({ "url": u })), None, "{u}");
    }
    let long = format!("https://example.com/{}", "a".repeat(990));
    assert_eq!(ok(json!({ "url": long })), None);
    assert!(ok(json!({ "url": format!("https://example.com/{}", "a".repeat(950)) })).is_some());
    // Spaces and brackets inside the path are percent-encoded by URL parsing, so they are safe.
    assert_eq!(ok(json!({ "url": "https://example.com/a b" })).unwrap()["url"], "https://example.com/a%20b");
    assert_eq!(ok(json!({ "url": "https://example.com/a\\b" })).unwrap()["url"], "https://example.com/a/b");
    // Characters that would break an attribute are percent-encoded by URL parsing, except the
    // apostrophe, which makes the address unusable.
    assert_eq!(
        ok(json!({ "url": "https://example.com/a\"b<c>d`e" })).unwrap()["url"],
        "https://example.com/a%22b%3Cc%3Ed%60e"
    );
    // Ids and names.
    assert!(ok(json!({ "url": IMG, "id": "bad id" })).unwrap().get("id").is_none());
    assert!(ok(json!({ "url": IMG, "id": "x".repeat(41) })).unwrap().get("id").is_none());
    assert_eq!(ok(json!({ "url": IMG, "name": "n".repeat(100) })).unwrap()["name"], "n".repeat(60));
    assert_eq!(ok(json!({ "url": IMG, "name": 7 })).unwrap()["name"], "7");
    for v in [json!(null), json!([]), json!("x"), json!({}), json!({ "url": 5 })] {
        assert_eq!(ok(v), None);
    }
}

#[test]
fn rule_fields() {
    let f = clean(json!({ "rules": [{
        "id": "mine", "kind": "phrase", "pattern": "  кот ", "anyCase": "true", "forms": 1,
        "image": { "url": IMG }, "enabled": "no", "by": "  Вася  ", "at": 12.6
    }] }));
    let r = &f["rules"][0];
    assert_eq!(r["id"], "mine");
    assert_eq!(r["kind"], "word", "a manual kind is kept only when it equals the detected one or is text");
    assert_eq!(r["pattern"], "кот");
    assert_eq!(r["anyCase"], true);
    assert_eq!(r["forms"], true);
    assert_eq!(r["enabled"], false);
    assert_eq!(r["by"], "Вася");
    assert_eq!(r["at"], 13);
    assert_eq!(r["image"]["source"], "url");

    let f = clean(json!({ "rules": [{ "kind": "text", "pattern": "кот", "image": { "url": IMG }, "forms": true }] }));
    assert_eq!(f["rules"][0]["kind"], "text");
    assert_eq!(f["rules"][0]["forms"], false, "forms only for words");
    assert_eq!(f["rules"][0]["at"], NOW);
    assert_eq!(f["rules"][0]["enabled"], true);
    assert_eq!(f["rules"][0]["anyCase"], false);
    assert!(f["rules"][0]["id"].as_str().unwrap().starts_with("r_"));
    assert_eq!(f["rules"][0]["id"].as_str().unwrap().len(), 14);

    for at in [json!(0), json!(-5), json!("x"), json!(null), json!("Infinity")] {
        let f = clean(json!({ "rules": [{ "pattern": "a", "image": { "url": IMG }, "at": at }] }));
        assert_eq!(f["rules"][0]["at"], NOW, "{at}");
    }
    let f = clean(json!({ "rules": [{ "pattern": "a", "image": { "url": IMG }, "at": "1700" }] }));
    assert_eq!(f["rules"][0]["at"], 1700);
}

#[test]
fn rule_ids_are_unique_and_well_formed() {
    let mk = |id: Value| json!({ "id": id, "pattern": "a", "image": { "url": IMG } });
    let f = clean(
        json!({ "rules": [mk(json!("a")), mk(json!("a")), mk(json!("bad id")), mk(json!("x".repeat(25))), mk(json!(5)), mk(json!("ok-1_"))] }),
    );
    let got = ids(&f);
    assert_eq!(got[0], "a");
    assert_eq!(got[5], "ok-1_");
    let unique: std::collections::HashSet<_> = got.iter().collect();
    assert_eq!(unique.len(), 6);
    for g in &got[1..5] {
        assert!(g.starts_with("r_") && g.len() == 14, "{g}");
    }
}

#[test]
fn rules_without_pattern_or_image_are_dropped_and_capped() {
    let f = clean(
        json!({ "rules": [null, 1, {}, { "pattern": "x" }, { "pattern": "", "image": { "url": IMG } }, rule("ok"), { "pattern": "x", "image": { "url": "http://no" } }] }),
    );
    assert_eq!(patterns(f["rules"].as_array().unwrap()), ["ok"]);
    let many: Vec<Value> = (0..RULES_MAX + 20).map(|i| rule(&format!("w{i}"))).collect();
    let f = clean(json!({ "rules": many }));
    assert_eq!(f["rules"].as_array().unwrap().len(), RULES_MAX);
    assert_eq!(f["rules"][RULES_MAX - 1]["pattern"], format!("w{}", RULES_MAX - 1));
}

#[test]
fn censor_section() {
    let mut groups = serde_json::Map::new();
    for i in 0..45 {
        groups.insert(format!("g{i:02}"), json!({ "enabled": true }));
    }
    groups.insert("Bad".into(), json!({}));
    let f = clean(json!({ "censor": { "enabled": 1, "mode": "stars", "groups": groups } }));
    assert_eq!(f["censor"]["enabled"], true);
    assert_eq!(f["censor"]["mode"], "stars");
    assert_eq!(f["censor"]["groups"].as_object().unwrap().len(), 40);

    let f = clean(json!({ "censor": { "mode": "x", "groups": {
        "hui": {}, "shluha": {}, "govno": { "enabled": null }, "english": { "enabled": "1" }, "custom": [],
        "9bad": {}, "Bad": {}, "long_name_long_name_long_name": {}, "num": 5, "n": null,
        "pic": { "image": { "url": IMG } }
    } } }));
    let g = &f["censor"]["groups"];
    assert_eq!(f["censor"]["mode"], "image");
    assert_eq!(g["hui"], json!({ "enabled": true, "image": null }));
    assert_eq!(g["shluha"]["enabled"], false);
    assert_eq!(g["govno"]["enabled"], false, "null is not undefined: it is not true");
    assert_eq!(g["english"]["enabled"], true);
    assert_eq!(g["custom"]["enabled"], true);
    assert_eq!(g["pic"]["image"]["url"], IMG);
    let keys: Vec<&String> = g.as_object().unwrap().keys().collect();
    for bad in ["9bad", "Bad", "long_name_long_name_long_name", "num", "n"] {
        assert!(!keys.iter().any(|k| *k == bad), "{bad}");
    }

    let extra: Vec<Value> = (0..250).map(|i| json!({ "id": format!("e{i}"), "word": format!("слово{i}") })).collect();
    let f = clean(json!({ "censor": { "extra": extra } }));
    assert_eq!(f["censor"]["extra"].as_array().unwrap().len(), 200);
    let f = clean(
        json!({ "censor": { "extra": [{ "word": "  " }, 5, null, { "id": "a", "word": "x" }, { "id": "a", "word": "y", "image": { "url": IMG } }, { "word": 7 }] } }),
    );
    let e = f["censor"]["extra"].as_array().unwrap();
    assert_eq!(e.len(), 3);
    assert_eq!(e[0]["id"], "a");
    assert_ne!(e[1]["id"], "a");
    assert!(e[1]["id"].as_str().unwrap().starts_with("w_"));
    assert_eq!(e[1]["image"]["url"], IMG);
    assert_eq!(e[0]["image"], Value::Null);
    assert_eq!(e[2]["word"], "7");
}

#[test]
fn whitelist_keeps_line_breaks_only() {
    let f = clean(json!({ "censor": { "whitelist": "a\r\nb\rc\u{7}d\te\u{b}f\u{7f}" } }));
    assert_eq!(f["censor"]["whitelist"], "a\nb\nc d e f ");
    let f = clean(json!({ "censor": { "whitelist": "я".repeat(2500) } }));
    assert_eq!(f["censor"]["whitelist"].as_str().unwrap().chars().count(), 2000);
    let f = clean(json!({ "censor": { "whitelist": 5 } }));
    assert_eq!(f["censor"]["whitelist"], "");
}

#[test]
fn command_names() {
    let c = |v: Value| clean(json!({ "commands": v }))["commands"].clone();
    assert_eq!(
        c(json!({ "add": "!add", "remove": "!del", "who": "owner" })),
        json!({ "enabled": true, "add": "!add", "remove": "!del", "who": "owner" })
    );
    assert_eq!(c(json!({ "add": " !a\u{7}b " }))["add"], "!ab");
    for bad in ["add", "!", "! x", "!a b", "", "!".repeat(31).as_str()] {
        assert_eq!(c(json!({ "add": bad }))["add"], "!замена", "{bad:?}");
    }
    assert_eq!(c(json!({ "add": format!("!{}", "я".repeat(29)) }))["add"].as_str().unwrap().chars().count(), 30);
    assert_eq!(
        c(json!({ "add": "!x", "remove": "!X" })),
        json!({ "enabled": true, "add": "!x", "remove": "!убрать", "who": "mods" })
    );
    // Both are the default spelling of the other one: the first reset leaves them equal again.
    assert_eq!(
        c(json!({ "add": "!убрать" })),
        json!({ "enabled": true, "add": "!замена", "remove": "!убрать", "who": "mods" })
    );
    assert_eq!(c(json!({ "remove": "!замена" }))["remove"], "!убрать");
    assert_eq!(c(json!({ "who": "everybody" }))["who"], "mods");
    assert_eq!(c(json!({ "enabled": "false" }))["enabled"], false);
}

#[test]
fn antispam_limits() {
    let a = |v: Value| clean(json!({ "antispam": v }))["antispam"].clone();
    let table = [
        (json!({ "repeats": 0 }), "repeats", json!(1)),
        (json!({ "repeats": 99 }), "repeats", json!(20)),
        (json!({ "repeats": "7" }), "repeats", json!(7)),
        (json!({ "repeats": 2.5 }), "repeats", json!(3)),
        (json!({ "repeats": null }), "repeats", json!(2)),
        (json!({ "repeats": "" }), "repeats", json!(2)),
        (json!({ "repeats": "abc" }), "repeats", json!(2)),
        (json!({ "repeats": [4] }), "repeats", json!(4)),
        (json!({ "repeats": {} }), "repeats", json!(2)),
        (json!({ "repeats": true }), "repeats", json!(1)),
        (json!({ "window": 1 }), "window", json!(5)),
        (json!({ "window": 99999 }), "window", json!(3600)),
        (json!({ "window": "0x10" }), "window", json!(16)),
        (json!({ "flood": 0 }), "flood", json!(0)),
        (json!({ "flood": 1 }), "flood", json!(2)),
        (json!({ "flood": 0.4 }), "flood", json!(0)),
        (json!({ "flood": 0.6 }), "flood", json!(2)),
        (json!({ "flood": 51 }), "flood", json!(50)),
        (json!({ "flood": -3 }), "flood", json!(0)),
        (json!({ "flood": "Infinity" }), "flood", json!(0)),
        (json!({ "dock": "hide" }), "dock", json!("hide")),
        (json!({ "dock": "other" }), "dock", json!("dim")),
        (json!({ "exemptMods": 0 }), "exemptMods", json!(false)),
        (json!({ "exemptMods": "1" }), "exemptMods", json!(true)),
        (json!({}), "exemptMods", json!(true)),
        (json!({ "combo": "count" }), "combo", json!("count")),
        (json!({ "combo": "hide" }), "combo", json!("hide")),
        (json!({ "combo": "off" }), "combo", json!("off")),
        (json!({ "combo": "all" }), "combo", json!("count")),
        (json!({}), "combo", json!("count")),
        (json!({ "comboWindow": 1 }), "comboWindow", json!(5)),
        (json!({ "comboWindow": 5000 }), "comboWindow", json!(600)),
        (json!({ "comboWindow": 45 }), "comboWindow", json!(45)),
        (json!({}), "comboWindow", json!(30)),
        (json!({ "comboDock": true }), "comboDock", json!(true)),
        (json!({ "comboDock": "yes" }), "comboDock", json!(false)),
        (json!({}), "comboDock", json!(false)),
    ];
    for (input, key, want) in table {
        assert_eq!(a(input.clone())[key], want, "{input} -> {key}");
    }
}

#[test]
fn highlight_lists() {
    let h = |v: Value| clean(json!({ "highlight": v }))["highlight"].clone();
    assert_eq!(h(json!({ "words": "кот, Пёс\nкот,, ПЁС ,\n" }))["words"], json!(["кот", "Пёс"]));
    assert_eq!(h(json!({ "words": ["a", "A", " a ", "b"] }))["words"], json!(["a", "b"]));
    assert_eq!(h(json!({ "users": "@@Вася, @, vasya" }))["users"], json!(["Вася", "vasya"]));
    assert_eq!(
        h(json!({ "users": ["@a", "a"] }))["users"],
        json!(["a", "a"]),
        "dedupe happens before the @ is stripped"
    );
    let long: Vec<String> = (0..150).map(|i| format!("w{i}")).collect();
    assert_eq!(h(json!({ "words": long }))["words"].as_array().unwrap().len(), 100);
    assert_eq!(h(json!({ "words": ["я".repeat(80)] }))["words"][0].as_str().unwrap().chars().count(), 60);
    assert_eq!(h(json!({ "users": ["я".repeat(80)] }))["users"][0].as_str().unwrap().chars().count(), 60);
    assert_eq!(h(json!({ "color": " #AbC " }))["color"], "#AbC");
    assert_eq!(h(json!({ "color": "#12345678" }))["color"], "#FFB020");
    assert_eq!(h(json!({ "color": "red" }))["color"], "#FFB020");
    assert_eq!(h(json!({ "color": "#ggg" }))["color"], "#FFB020");
    assert_eq!(h(json!({ "enabled": false, "overlay": "true" }))["overlay"], true);
}

fn base_filters() -> Value {
    clean(json!({
        "censor": { "enabled": true, "mode": "stars", "whitelist": "кот" },
        "rules": [
            { "id": "r1", "pattern": "один", "image": { "url": IMG }, "at": 1 },
            { "id": "r2", "pattern": "два", "image": { "url": IMG }, "at": 2 },
        ],
        "antispam": { "enabled": true, "repeats": 3 },
        "commands": { "who": "owner" },
    }))
}

#[test]
fn merge_merges_sections_shallowly() {
    let cur = base_filters();
    let m = merge_at(&cur, &json!({ "censor": { "mode": "hide" }, "antispam": { "window": 10 } }), &Value::Null, NOW);
    assert_eq!(m["censor"]["mode"], "hide");
    assert_eq!(m["censor"]["enabled"], true);
    assert_eq!(m["censor"]["whitelist"], "кот");
    assert_eq!(m["antispam"]["window"], 10);
    assert_eq!(m["antispam"]["repeats"], 3);
    assert_eq!(m["commands"]["who"], "owner");
    assert_eq!(m["rules"], cur["rules"]);
    // A section that is not an object, and unknown sections, are ignored; garbage values are sanitized.
    let m = merge_at(
        &cur,
        &json!({ "censor": 5, "commands": [1], "nonsense": { "a": 1 }, "antispam": { "repeats": 500 } }),
        &Value::Null,
        NOW,
    );
    assert_eq!(m["censor"], cur["censor"]);
    assert_eq!(m["commands"], cur["commands"]);
    assert_eq!(m["antispam"]["repeats"], 20);
    assert!(m.get("nonsense").is_none());
    // Not an object at all: the current settings stay, sanitized.
    assert_eq!(merge_at(&cur, &json!(7), &Value::Null, NOW), cur);
    assert_eq!(merge_at(&json!("junk"), &json!({}), &Value::Null, NOW), defaults());
}

#[test]
fn merge_replaces_the_rules_array_only_when_an_array_comes() {
    let cur = base_filters();
    let m = merge_at(&cur, &json!({ "rules": [rule("новое")] }), &Value::Null, NOW);
    assert_eq!(patterns(m["rules"].as_array().unwrap()), ["новое"]);
    let m = merge_at(&cur, &json!({ "rules": [] }), &Value::Null, NOW);
    assert_eq!(m["rules"], json!([]));
    let m = merge_at(&cur, &json!({ "rules": { "a": 1 } }), &Value::Null, NOW);
    assert_eq!(m["rules"], cur["rules"]);
    let m = merge_at(&cur, &json!({ "rules": null }), &Value::Null, NOW);
    assert_eq!(m["rules"], cur["rules"]);
}

#[test]
fn rule_ops_apply_to_the_current_list() {
    let cur = base_filters();
    let ops = json!([
        { "op": "upsert", "rule": { "id": "r1", "pattern": "первый", "image": { "url": IMG }, "at": 5 } },
        { "op": "upsert", "rule": { "id": "r3", "pattern": "три", "image": { "url": IMG } } },
        { "op": "remove", "id": "r2" },
        { "op": "remove", "id": "nope" },
        { "op": "remove" },
        { "op": "upsert", "rule": { "pattern": "без картинки" } },
        { "op": "upsert", "rule": "x" },
        { "op": "upsert", "rule": [] },
        { "op": "upsert" },
        { "op": "explode" },
        null,
        5,
        { "op": "upsert", "rule": { "pattern": "безымянное", "image": { "url": IMG } } },
    ]);
    let m = merge_at(&cur, &json!({}), &ops, NOW);
    let rules = m["rules"].as_array().unwrap();
    assert_eq!(patterns(rules), ["первый", "три", "безымянное"]);
    assert_eq!(rules[0]["id"], "r1");
    assert_eq!(rules[0]["at"], 5);
    assert_eq!(rules[1]["id"], "r3");
    assert!(rules[2]["id"].as_str().unwrap().starts_with("r_"));
    // An empty or non-array list of ops changes nothing.
    assert_eq!(merge_at(&cur, &json!({}), &json!([]), NOW), cur);
    assert_eq!(merge_at(&cur, &json!({}), &json!({ "op": "remove", "id": "r1" }), NOW), cur);
}

#[test]
fn rule_ops_run_after_a_rules_replacement_and_keep_ids_unique() {
    let cur = base_filters();
    let ops = json!([{ "op": "upsert", "rule": { "id": "x", "pattern": "иксы", "image": { "url": IMG } } }, { "op": "remove", "id": "x" }]);
    let m = merge_at(&cur, &json!({ "rules": [{ "id": "x", "pattern": "old", "image": { "url": IMG } }] }), &ops, NOW);
    assert_eq!(m["rules"], json!([]));
    // An upsert whose id belongs to another rule cannot happen (ids are looked up first); a rule
    // sent without an id never steals an existing one.
    let m = merge_at(
        &cur,
        &json!({}),
        &json!([{ "op": "upsert", "rule": { "id": "r2 bad", "pattern": "z", "image": { "url": IMG } } }]),
        NOW,
    );
    assert_eq!(m["rules"].as_array().unwrap().len(), 3);
}

#[test]
fn rule_ops_are_capped_and_the_list_is_capped() {
    let cur = base_filters();
    let mut ops: Vec<Value> = (0..1200).map(|i| json!({ "op": "upsert", "rule": rule(&format!("w{i}")) })).collect();
    ops.insert(0, json!({ "op": "remove", "id": "r1" }));
    let m = merge_at(&cur, &json!({}), &Value::Array(ops), NOW);
    // 1000 ops are read: one remove and 999 upserts, but the list stops at 300.
    assert_eq!(m["rules"].as_array().unwrap().len(), RULES_MAX);
    assert_eq!(m["rules"][0]["pattern"], "два");

    let rules: Vec<Value> = (0..5)
        .map(|i| {
            sanitize_at(&json!({ "rules": [{ "id": format!("a{i}"), "pattern": "p", "image": { "url": IMG } }] }), NOW)
                ["rules"][0]
                .clone()
        })
        .collect();
    let out = apply_rule_ops(&rules, &json!([{ "op": "remove", "id": "a2" }]), NOW);
    assert_eq!(out.len(), 4);
    assert_eq!(apply_rule_ops(&rules, &Value::Null, NOW), rules);
}

#[test]
fn pattern_keys_and_same_rule() {
    let flag = "🏳\u{fe0f}\u{200d}🌈";
    let flag0 = "🏳\u{200d}🌈";
    assert_eq!(pattern_key(flag, false), pattern_key(flag0, false));
    assert_eq!(pattern_key("ЁЖик", false), "ЕЖик");
    assert_eq!(pattern_key("ЁЖик", true), "ежик");
    assert_eq!(pattern_key("КОТ", false), "КОТ");
    assert_eq!(pattern_key("\u{fe0e}a", true), "a");

    let rules = vec![
        json!({ "pattern": "АНТОХА", "anyCase": false }),
        json!({ "pattern": "кот", "anyCase": true }),
        json!({ "pattern": "Кот", "anyCase": false }),
        json!({ "pattern": flag0, "anyCase": false }),
    ];
    assert_eq!(find_same_rule(&rules, "антоха", true), Some(0), "any case finds the exact rule of another case");
    assert_eq!(find_same_rule(&rules, "антоха", false), None);
    assert_eq!(find_same_rule(&rules, "АНТОХА", true), Some(0));
    assert_eq!(find_same_rule(&rules, "Кот", false), Some(2));
    assert_eq!(find_same_rule(&rules, "КОТ", true), Some(1));
    assert_eq!(find_same_rule(&rules, flag, true), Some(3));
    assert_eq!(find_same_rule(&rules, "АНТОХА", false), Some(0));
    assert_eq!(find_same_rule(&rules, "кот", false), Some(1), "identical text in another mode");
    assert_eq!(find_same_rule(&[json!(null), json!(5), json!({ "pattern": "a" })], "a", false), Some(2));
    assert_eq!(find_same_rule(&[], "a", true), None);
}

#[test]
fn image_urls_collects_everything_once() {
    let img = |n: u32| json!({ "url": format!("https://x.test/{n}.png") });
    let f = clean(json!({
        "censor": { "image": img(1), "groups": { "hui": { "image": img(2) }, "eb": { "image": img(1) }, "suka": {} },
                    "extra": [{ "word": "a", "image": img(3) }, { "word": "b" }] },
        "rules": [{ "pattern": "a", "image": img(4) }, { "pattern": "b", "image": img(2) }],
    }));
    let mut urls = image_urls(&f);
    assert_eq!(urls[0], "https://x.test/4.png");
    urls.sort();
    assert_eq!(urls, ["https://x.test/1.png", "https://x.test/2.png", "https://x.test/3.png", "https://x.test/4.png"]);
    assert!(image_urls(&json!({})).is_empty());
    assert!(image_urls(&json!(null)).is_empty());
}

#[test]
fn a_remote_image_becomes_an_uploaded_one_everywhere() {
    const LOCAL: &str = "/img/0123456789abcdef.png";
    let img = |n: u32| json!({ "url": format!("https://x.test/{n}.png"), "name": format!("n{n}"), "source": "url" });
    let mut f = json!({
        "censor": { "image": img(1), "groups": { "hui": { "image": img(1) }, "eb": { "image": img(2) }, "suka": {} },
                    "extra": [{ "word": "a", "image": img(1) }, { "word": "b" }] },
        // As typed by hand: the address is recognized in its canonical form.
        "rules": [{ "pattern": "a", "image": { "url": " HTTPS://X.test/1.png", "name": "n1" } }, { "pattern": "b", "image": img(2) }],
        "mystery": 1,
    });
    assert!(filters::replace_image(&mut f, "https://x.test/1.png", LOCAL));
    let local = json!({ "url": LOCAL, "name": "n1", "source": "upload" });
    let censor = &f["censor"];
    let changed =
        [&censor["image"], &censor["groups"]["hui"]["image"], &censor["extra"][0]["image"], &f["rules"][0]["image"]];
    assert_eq!(changed, [&local; 4]);
    assert_eq!(
        (&censor["groups"]["eb"]["image"], &f["rules"][1]["image"], &f["mystery"]),
        (&img(2), &img(2), &json!(1))
    );
    assert_eq!(image_urls(&f), [LOCAL, "https://x.test/2.png"]);
    for mut nothing in [f.clone(), json!(null), json!({ "rules": [1, null], "censor": [] })] {
        let before = nothing.clone();
        assert!(!filters::replace_image(&mut nothing, "https://x.test/1.png", LOCAL));
        assert_eq!(nothing, before);
    }
}

#[test]
fn new_ids_look_like_the_old_ones() {
    let a = filters::new_id("r_");
    let b = filters::new_id("r_");
    assert_ne!(a, b);
    assert_eq!(a.len(), 14);
    assert!(a[2..].bytes().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
}
