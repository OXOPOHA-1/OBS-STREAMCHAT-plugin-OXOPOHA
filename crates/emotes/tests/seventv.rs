mod common;

use std::sync::Arc;
use std::time::Duration;

use common::*;
use serde_json::json;
use streamchat_core::clock::ManualClock;
use streamchat_core::i18n::{self, Lang};
use streamchat_emotes::{SevenTv, register_locales};
use tokio::time::Instant;

const ID: &str = "01F6MQ33FG000FFJ97ZB8MWDAN";

struct Rig {
    tv: SevenTv,
    http: Arc<FakeHttp>,
    clock: Arc<ManualClock>,
}

fn rig() -> Rig {
    let http = FakeHttp::new();
    let clock = ManualClock::new(1_800_000_000_000);
    Rig { tv: SevenTv::new(http.clone(), clock.clone()), http, clock }
}

impl Rig {
    /// Both the tokio timers and the wall clock move.
    async fn pass(&self, d: Duration) {
        self.clock.advance(d.as_millis() as u64);
        tokio::time::sleep(d).await;
    }
}

fn emote_url(id: &str) -> String {
    format!("https://7tv.io/v3/emotes/{id}")
}

fn emote_json(id: &str, name: &str, animated: bool) -> Reply {
    Reply::json(
        json!({
            "id": id, "name": name, "animated": animated,
            "host": { "url": format!("//cdn.7tv.app/emote/{id}"), "files": [{ "name": "1x.webp" }, { "name": "2x.webp" }] }
        })
        .to_string(),
    )
}

fn items(list: &[(&str, &str)]) -> Reply {
    let items: Vec<_> = list
        .iter()
        .map(|(id, name)| {
            json!({ "id": id, "name": name, "animated": false,
                    "host": { "url": format!("//cdn.7tv.app/emote/{id}"), "files": [{ "name": "2x.webp" }] } })
        })
        .collect();
    Reply::json(json!({ "data": { "emotes": { "items": items } } }).to_string())
}

#[tokio::test(start_paused = true)]
async fn an_emote_is_found_by_link_or_id_and_cached() {
    let r = rig();
    r.http.route(&emote_url(ID), emote_json(ID, "Pog\u{7}gers", true));
    for input in [
        ID.to_string(),
        format!("https://7tv.app/emotes/{ID}"),
        format!("<https://cdn.7tv.app/emote/{}/2x.webp>", ID.to_lowercase()),
    ] {
        let found = r.tv.get_emote(&input).await.unwrap();
        assert_eq!(found.image.url, format!("https://cdn.7tv.app/emote/{ID}/2x.webp"));
        assert_eq!(found.image.name, "Poggers");
        assert_eq!(found.image.source, "7tv");
        assert_eq!(found.image.id, ID);
        assert!(found.animated);
    }
    assert_eq!(r.http.count(&emote_url(ID)), 1, "found emotes are remembered");
    let wire = serde_json::to_value(r.tv.get_emote(ID).await.unwrap()).unwrap();
    assert_eq!(wire["image"]["source"], "7tv");
    assert_eq!(wire["animated"], true);
}

#[tokio::test(start_paused = true)]
async fn the_answers_own_id_is_cached_too() {
    let r = rig();
    // A hex id may name an emote whose canonical id is a ULID.
    let hex = "60ae958e229664e8667aea38";
    r.http.route(&emote_url(hex), emote_json(ID, "Alias", false));
    r.tv.get_emote(hex).await.unwrap();
    r.tv.get_emote(ID).await.unwrap();
    assert_eq!(r.http.total(), 1);
}

#[tokio::test(start_paused = true)]
async fn bad_input_and_missing_emotes_are_not_found_but_a_dead_network_is_not() {
    let r = rig();
    for bad in ["", "hello", "https://example.com/emotes/01F6MQ33FG000FFJ97ZB8MWDAN"] {
        let e = r.tv.get_emote(bad).await.unwrap_err();
        assert!(e.not_found(), "{bad}");
    }
    assert_eq!(r.http.total(), 0);

    // 404 and 400 both mean "no such emote"; a miss is remembered for a minute.
    r.http.route(&emote_url(ID), Reply::Status(404));
    assert!(r.tv.get_emote(ID).await.unwrap_err().not_found());
    r.http.route(&emote_url(ID), emote_json(ID, "Now", false));
    r.pass(Duration::from_secs(30)).await;
    assert!(r.tv.get_emote(ID).await.is_err());
    assert_eq!(r.http.count(&emote_url(ID)), 1);
    r.pass(Duration::from_secs(31)).await;
    assert_eq!(r.tv.get_emote(ID).await.unwrap().image.name, "Now");
    r.http.route(&emote_url("60ae958e229664e8667aea38"), Reply::Status(400));
    assert!(r.tv.get_emote("60ae958e229664e8667aea38").await.unwrap_err().not_found());

    // Trouble is never cached.
    let other = "01F6MQ33FG000FFJ97ZB8MWDAB";
    for reply in [Reply::Fail, Reply::Status(502), Reply::json("not json"), Reply::json("{}")] {
        r.http.route(&emote_url(other), reply);
        let e = r.tv.get_emote(other).await.unwrap_err();
        assert!(!e.not_found());
    }
    assert_eq!(r.http.count(&emote_url(other)), 4);
}

#[tokio::test(start_paused = true)]
async fn a_silent_server_gives_up_at_the_deadline() {
    let r = rig();
    r.http.route(&emote_url(ID), Reply::Hang);
    let started = Instant::now();
    assert!(r.tv.get_emote(ID).await.is_err());
    let waited = started.elapsed();
    assert!(waited >= Duration::from_secs(12) && waited <= Duration::from_secs(15), "{waited:?}");
}

#[tokio::test(start_paused = true)]
async fn search_clamps_its_input_and_caches_results() {
    let r = rig();
    r.http.queue_post(items(&[("A1", "Alpha"), ("A2", "Alpine"), ("A3", "Alps")]));
    let long = format!("  {}  ", "ж".repeat(150));
    r.tv.search(&long, 1000).await.unwrap();
    r.tv.search("x", 0).await.unwrap();
    r.tv.search("x", 5).await.unwrap();
    let bodies = r.http.bodies();
    assert_eq!(bodies[0]["variables"]["limit"], 48);
    assert_eq!(bodies[0]["variables"]["query"], "ж".repeat(100));
    assert_eq!(bodies[1]["variables"]["limit"], 24);
    assert_eq!(bodies[2]["variables"]["limit"], 5);
    assert!(bodies[0]["query"].as_str().unwrap().contains("filter: { category: TOP, ignore_tags: true }"));

    // The answer is cut to the limit.
    let found = r.tv.search("al", 2).await.unwrap();
    assert_eq!(found.iter().map(|i| i.image.name.as_str()).collect::<Vec<_>>(), ["Alpha", "Alpine"]);
    let wire = serde_json::to_value(&found[0]).unwrap();
    assert_eq!(
        wire,
        json!({ "url": "https://cdn.7tv.app/emote/A1/2x.webp", "name": "Alpha", "source": "7tv", "id": "A1", "animated": false })
    );

    // Same query and limit: cached for ten minutes.
    let before = r.http.total();
    r.tv.search(" al ", 2).await.unwrap();
    assert_eq!(r.http.total(), before);
    r.pass(Duration::from_secs(11 * 60)).await;
    r.tv.search("al", 2).await.unwrap();
    assert_eq!(r.http.total(), before + 1);
}

#[tokio::test(start_paused = true)]
async fn the_plain_query_is_the_fallback_only_when_7tv_answered_with_an_error() {
    let r = rig();
    r.http.queue_post(Reply::Status(500));
    r.http.queue_post(items(&[("B1", "Beta")]));
    assert_eq!(r.tv.search("beta", 5).await.unwrap().len(), 1);
    let bodies = r.http.bodies();
    assert_eq!(bodies.len(), 2);
    assert!(bodies[0]["query"].as_str().unwrap().contains("category: TOP"));
    assert!(!bodies[1]["query"].as_str().unwrap().contains("filter"));

    // A GraphQL error counts as an answer too.
    let g = rig();
    g.http.queue_post(Reply::json(r#"{"errors":[{"message":"bad filter"}]}"#));
    g.http.queue_post(items(&[("B1", "Beta")]));
    assert!(g.tv.search("beta", 5).await.is_ok());
    assert_eq!(g.http.bodies().len(), 2);

    // No connection: one request only, the second would wait just as long.
    let n = rig();
    n.http.queue_post(Reply::Fail);
    assert!(n.tv.search("beta", 5).await.is_err());
    assert_eq!(n.http.bodies().len(), 1);

    // An error that arrives with less than a second of the 12 s left is final.
    let late = rig();
    late.http.queue_post(Reply::After(Duration::from_millis(11_500), Box::new(Reply::Status(500))));
    late.http.queue_post(items(&[("B1", "Beta")]));
    assert!(late.tv.search("beta", 5).await.is_err());
    assert_eq!(late.http.bodies().len(), 1);

    // Both failing: an error, and nothing is cached.
    let both = rig();
    both.http.queue_post(Reply::Status(500));
    assert!(both.tv.search("beta", 5).await.is_err());
    assert_eq!(both.http.bodies().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn search_never_takes_longer_than_its_deadline() {
    let r = rig();
    r.http.queue_post(Reply::Hang);
    let started = Instant::now();
    assert!(r.tv.search("beta", 5).await.is_err());
    let waited = started.elapsed();
    assert_eq!(waited, Duration::from_secs(12), "the whole search, guard included, stops at 12 s");
    assert_eq!(r.http.bodies().len(), 1);

    // A rejection late in the deadline leaves the fallback only what is left of it.
    let late = rig();
    late.http.queue_post(Reply::After(Duration::from_secs(10), Box::new(Reply::Status(500))));
    late.http.queue_post(Reply::Hang);
    let started = Instant::now();
    assert!(late.tv.search("beta", 5).await.is_err());
    assert_eq!(started.elapsed(), Duration::from_secs(12));
    assert_eq!(late.http.bodies().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn a_name_lookup_prefers_the_exact_spelling() {
    let r = rig();
    r.http.queue_post(items(&[("L1", "kappa"), ("E1", "Kappa"), ("O1", "KappaPride")]));
    assert_eq!(r.tv.find_by_name("Kappa").await.unwrap().image.id, "E1");
    assert!(r.http.bodies()[0]["query"].as_str().unwrap().contains("exact_match: true"));
    assert_eq!(r.http.bodies()[0]["variables"]["limit"], 20);
    // The letter case is a second choice.
    assert_eq!(r.tv.find_by_name("KAPPA").await.unwrap().image.id, "L1");
    assert!(r.tv.find_by_name("Nope").await.unwrap_err().not_found());
    assert!(r.tv.find_by_name("   ").await.unwrap_err().not_found());
    assert!(r.tv.find_by_name(&"x".repeat(101)).await.unwrap_err().not_found());
    // "Kappa" and "KAPPA" are different queries; "Nope" another.
    assert_eq!(r.http.bodies().len(), 3);
    r.tv.find_by_name("Kappa").await.unwrap();
    assert_eq!(r.http.bodies().len(), 3);

    let down = rig();
    down.http.queue_post(Reply::Fail);
    assert!(!down.tv.find_by_name("Kappa").await.unwrap_err().not_found());
}

#[tokio::test(start_paused = true)]
async fn error_texts_are_translated() {
    register_locales();
    let r = rig();
    r.http.route(&emote_url(ID), Reply::Fail);
    let dead = r.tv.get_emote(ID).await.unwrap_err();
    let bad = r.tv.get_emote("???").await.unwrap_err();
    r.http.route(&emote_url(ID), Reply::Status(404));
    r.pass(Duration::from_secs(1)).await;
    let missing = r.tv.get_emote(ID).await.unwrap_err();

    i18n::set_lang(Lang::Ru);
    assert_eq!(dead.message(), "7TV не отвечает — попробуйте ещё раз");
    assert_eq!(missing.message(), "смайл не найден на 7TV");
    assert_eq!(bad.to_string(), "Не похоже на ссылку или ID смайла 7TV");
    i18n::set_lang(Lang::En);
    assert_eq!(dead.message(), "7TV is not responding. Try again");
    assert_eq!(missing.message(), "Emote not found on 7TV");
    assert_eq!(bad.message(), "That does not look like a 7TV emote link or ID");
}
