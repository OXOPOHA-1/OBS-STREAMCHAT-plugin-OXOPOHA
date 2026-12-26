//! Above all: nobody may see another chat after the update that turned looks into designs.
//!
//! `tests/settings/*.json` are settings files that the version before it has written, or that it
//! could read at least. The file with `.seen` in its name says what that version told a chat with
//! each style after a start with those settings: the look, as far as it differs from the default
//! one, and what all chats have in common.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use streamchat_core::clock::ManualClock;
use streamchat_core::hub::{ClientInfo, ClientKind, Subscription};
use streamchat_stage::design::old;

use super::*;
use crate::config::{self, NEW_STYLE};

/// A server without anything around it.
struct Place {
    dir: PathBuf,
    store: Arc<ConfigStore>,
    hub: Arc<Hub>,
    styles: Arc<Styles>,
}

impl Place {
    /// `settings`: what stands in the settings file.
    fn new(tag: &str, settings: Option<&str>) -> Place {
        crate::register_locales();
        let dir = std::env::temp_dir().join(format!("streamchat-styles-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        if let Some(settings) = settings {
            std::fs::write(dir.join("config.json"), settings).unwrap();
        }
        Place::start(dir)
    }

    fn start(dir: PathBuf) -> Place {
        let store = ConfigStore::load(&dir).0;
        let hub = Hub::new(tokio::runtime::Handle::current(), ManualClock::new(1));
        let styles = Arc::new(Styles::new());
        let theirs = (Arc::downgrade(&hub), store.clone(), styles.clone());
        hub.make_views(move |view| {
            if let Some(hub) = theirs.0.upgrade() {
                theirs.2.bring(&theirs.1, &hub, view);
            }
        });
        let place = Place { dir, store, hub, styles };
        place.styles.keep_looks(&place.store);
        place.publish();
        place
    }

    fn restart(self) -> Place {
        assert!(self.store.save_now());
        Place::start(self.dir)
    }

    fn publish(&self) {
        self.styles.publish(&self.store, &self.hub, None);
    }

    fn page(&self, view: &str) -> Subscription {
        let view = (!view.is_empty()).then(|| view.to_string());
        self.hub.subscribe(ClientInfo { kind: ClientKind::Overlay, view, ..Default::default() })
    }

    /// What a page is told first about this view.
    fn told(&self, view: &str) -> Value {
        let frame = self.page(view).try_recv().unwrap();
        serde_json::from_str::<Value>(frame.json()).unwrap()["settings"].take()
    }

    /// What a chat source with this style shows. The style is as the scene has it.
    fn source(&self, style: &str) -> Value {
        self.styles.set_source("source", &json!({ "style": style }), &self.store, &self.hub);
        let mut told = self.told("source");
        let its = told.as_object_mut().unwrap();
        assert_eq!((its.remove("zoom"), its.remove("parts")), (Some(json!(100)), Some(json!("all"))));
        told
    }

    fn config(&self) -> Config {
        self.store.get()
    }

    fn save(&self, wish: Wish) -> String {
        Styles::save(&self.store, wish).unwrap()
    }

    fn end(self) {
        std::fs::remove_dir_all(&self.dir).unwrap();
    }
}

fn design_wish<'a>(id: Option<&'a str>, from: Option<&'a str>, design: &'a Value) -> Wish<'a> {
    Wish { id, name: None, from, body: Body::Design(design) }
}

/// The design of a chat, with everything in it that is as usual.
fn drawn(settings: &Value) -> Value {
    Design::read(&settings["design"]).write_full()
}

/// How a chat looked, as an older version said it.
struct Before {
    look: Value,
    /// `None`: only a page could show it.
    design: Option<Design>,
}

impl Before {
    fn new(seen: &Value) -> Before {
        let mut look = look::defaults();
        for (key, value) in seen.as_object().unwrap() {
            look[key] = value.clone();
        }
        // The size of the text and what is shown of the chat are a matter of the source.
        look.as_object_mut().unwrap().retain(|key, _| key != "zoom" && key != "parts");
        let design = (!old::needs_a_page(&look)).then(|| Design::read(&old::from_look(&look)));
        Before { look, design }
    }

    /// Whether a chat with these settings looks as it did.
    fn check(&self, now: &Value, what: &str) {
        let Some(design) = &self.design else {
            for (key, value) in self.look.as_object().unwrap() {
                assert_eq!(&now[key], value, "{what}: {key}");
            }
            assert!(now.get("design").is_none(), "{what}");
            return;
        };
        let mut its = Design::read(&now["design"]);
        // The ready styles have a counter of their own now, instead of one that was the same in all of them.
        if its.combo != design.combo {
            let ready = |p: &presets::Preset| Design::read(&presets::find(p.id).unwrap().design()).combo == its.combo;
            assert!(presets::all().iter().any(ready), "{what}: {}", its.write());
            its.combo = design.combo.clone();
        }
        assert!(its == *design, "{what}: {} and not {}", its.write(), design.write());
        for key in look::chat_keys().chain(["bots", "featuredSec", "featuredOn"]) {
            assert_eq!(now[key], self.look[key], "{what}: {key}");
        }
        assert!(look::MOVED.iter().all(|key| now.get(key).is_none()), "{what}");
    }
}

/// What a page has been told about its look since the last time.
fn new_settings(page: &mut Subscription) -> Vec<Value> {
    let news = std::iter::from_fn(|| page.try_recv()).filter(|frame| frame.event() == "settings");
    news.map(|frame| serde_json::from_str::<Value>(frame.json()).unwrap()["settings"].take()).collect()
}

fn fixtures() -> Vec<(String, String, Value)> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/settings");
    let mut all = Vec::new();
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_stem().unwrap().to_str().unwrap().to_string();
        if !name.ends_with(".seen") {
            let seen = std::fs::read_to_string(path.with_file_name(format!("{name}.seen.json"))).unwrap();
            all.push((name, std::fs::read_to_string(&path).unwrap(), serde_json::from_str(&seen).unwrap()));
        }
    }
    assert!(all.len() >= 4);
    all
}

#[tokio::test]
async fn nobody_sees_another_chat_after_the_update() {
    for (name, settings, seen) in fixtures() {
        let mut place = Place::new(&format!("update-{name}"), Some(&settings));
        let seen: Vec<_> = seen.as_object().unwrap().iter().map(|(style, seen)| (style, Before::new(seen))).collect();
        // At once, after a start with the settings as they are written now, and after one more.
        for round in 0..3 {
            for (style, before) in &seen {
                before.check(&place.source(style), &format!("{name}, start {round}, style {style:?}"));
                // The address of a page, with this style in it or none.
                let view = if style.is_empty() { String::new() } else { format!("style:{style}") };
                before.check(&place.told(&view), &format!("{name}, start {round}, the page {view:?}"));
            }
            place = place.restart();
        }
        place.end();
    }
}

#[tokio::test]
async fn whichever_style_was_in_use_it_looks_the_same() {
    let place = Place::new("in-use", None);
    for (name, settings, seen) in fixtures().into_iter().filter(|(name, ..)| name == "used" || name == "edited") {
        let in_use = |style: &str| format!("\"defaultStyle\": \"{style}\"");
        let was = config::parse(settings.as_bytes()).unwrap().config.default_style;
        assert!(settings.contains(&in_use(&was)), "{name}");
        for (style, before) in seen.as_object().unwrap().iter().filter(|(style, _)| !style.is_empty()) {
            // One that is not there was nobody's style: the standard one took its place.
            let before = Before::new(if style == "u_gone" { &seen["classic"] } else { before });
            let mut file = settings.replace(&in_use(&was), &in_use(style));
            // As at a start, and at the next one with what the first has saved.
            for start in ["the first start", "the second start"] {
                place.store.replace(config::parse(file.as_bytes()).unwrap().config);
                Styles::new().keep_looks(&place.store);
                let config = place.config();
                before.check(&told_to_all(&config), &format!("{name}, {style} in use, {start}"));
                file = config::to_text(&config);
            }
        }
    }
    place.end();
}

/// What the chats are told that follow the style in use.
fn told_to_all(config: &Config) -> Value {
    settings(config, used(config))
}

#[tokio::test]
async fn fifty_styles_of_all_kinds_are_all_there() {
    let used = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/settings/used.json")).unwrap();
    let mut settings: Value = serde_json::from_str(&used).unwrap();
    let looks: Vec<Value> = settings["styles"].as_array().unwrap().iter().map(|s| s["look"].clone()).collect();
    // Each one takes every setting from another of those that are there.
    let mut dice = 7u64;
    let mut roll = |n: usize| {
        dice = dice.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (dice >> 33) as usize % n
    };
    let mut all = Vec::new();
    for n in 0..50 {
        let mut look = looks[0].clone();
        for (key, value) in look.as_object_mut().unwrap() {
            *value = looks[roll(looks.len())][key].clone();
        }
        if n % 7 != 0 {
            look["css"] = json!("");
        }
        all.push(json!({ "id": format!("u_7{n:x}"), "name": format!("Стиль {n}"), "look": look }));
    }
    settings["styles"] = json!(all);
    settings["defaultStyle"] = json!("big");
    let before = all.iter().map(|style| {
        let mut look = style["look"].clone();
        for (key, value) in settings["chat"].as_object().unwrap() {
            look[key] = value.clone();
        }
        look["bots"] = settings["hiddenUsers"].clone();
        look["featuredSec"] = settings["featuredSec"].clone();
        look["featuredOn"] = settings["featuredOn"].clone();
        (style["id"].as_str().unwrap(), Before::new(&look))
    });
    let before: Vec<_> = before.collect();
    let mut place = Place::new("fifty", Some(&settings.to_string()));
    for round in 0..2 {
        for (style, before) in &before {
            before.check(&place.source(style), &format!("start {round}, {style}"));
        }
        // One for "big", whose copy does not take the place of one of theirs.
        let config = place.config();
        assert_eq!(config.styles.len(), 51);
        assert_eq!(config.styles.last().unwrap().id, "u_first_big");
        let full = Styles::copy(&place.store, "neon").unwrap_err();
        assert!(full.0.contains("50"), "{full:?}");
        place = place.restart();
    }
    place.end();
}

/// A version from before there were designs reads the settings with these types, all or nothing.
#[derive(serde::Deserialize)]
struct OldStyle {
    id: String,
    name: String,
    look: Value,
}

#[tokio::test]
async fn an_older_version_can_read_the_settings_again() {
    for (name, settings, seen) in fixtures() {
        let place = Place::new(&format!("back-{name}"), Some(&settings));
        let before = place.config();
        // Something of every kind: a new style, a changed one of theirs, a ready one in use.
        let new = place.save(design_wish(None, Some("plates/cherry"), &json!({ "flow": { "gap": 9 } })));
        let own = before.styles[0].id.clone();
        place.save(design_wish(Some(&own), None, &json!({ "card": { "plan": "names" } })));
        assert!(place.store.save_now());
        let file: Value = serde_json::from_slice(&std::fs::read(place.dir.join("config.json")).unwrap()).unwrap();
        let styles: Vec<OldStyle> = serde_json::from_value(file["styles"].clone()).unwrap();
        assert_eq!(file["defaultStyle"], json!(before.default_style), "{name}");
        // That version cuts the list after fifty.
        assert!(styles.len() <= 50);
        for style in &styles {
            assert!(!style.name.is_empty() && style.look.is_object(), "{name}: {}", style.id);
            // It lays its settings for all chats over the look.
            let mut look = look::sanitize(&style.look, None);
            for (key, value) in file["chat"].as_object().unwrap() {
                look[key] = value.clone();
            }
            if let Some(was) = seen.get(&style.id) {
                let mut full = look::defaults();
                full.as_object_mut().unwrap().extend(was.as_object().unwrap().clone());
                full.as_object_mut().unwrap().retain(|key, _| look::field(key).is_some());
                assert_eq!(look, full, "{name}: {}", style.id);
            }
        }
        assert!(styles.iter().any(|s| s.id == new) && styles.iter().any(|s| s.id == own));
        place.end();
    }
}

#[tokio::test]
async fn a_first_start_makes_no_styles() {
    let place = Place::new("fresh", None);
    let config = place.config();
    assert!(config.styles.is_empty() && config.deleted_copies.is_empty());
    assert!(look::MOVED.iter().all(|key| !config.chat.contains_key(*key)));
    assert_eq!(config.chat.len(), look::chat_keys().count());
    assert_eq!(Styles::in_use(&config), NEW_STYLE);
    // Every ready style is there under its own name, in both spellings where there are two.
    for preset in presets::all() {
        let design = Design::read(&Found { preset, theme: None }.design()).write_full();
        assert_eq!(drawn(&place.source(preset.id)), design, "{}", preset.id);
        assert_eq!(drawn(&place.told(&style_view(preset.id))), design, "{}", preset.id);
        for theme in &preset.themes {
            let found = Found { preset, theme: Some(theme) };
            assert_eq!(drawn(&place.source(&found.reference())), Design::read(&found.design()).write_full());
        }
    }
    assert!(place.config().styles.is_empty());
    let place = place.restart();
    assert!(place.config().styles.is_empty());
    place.end();
}

fn with_icons_off(tag: &str) -> Place {
    let settings = json!({ "defaultStyle": "neon", "chat": { "icons": false, "nocmd": false }, "styles": [] });
    Place::new(tag, Some(&settings.to_string()))
}

#[tokio::test]
async fn a_ready_style_that_looked_different_is_kept_as_a_copy() {
    let place = with_icons_off("copies");
    let config = place.config();
    // Only for the style that somebody has seen.
    let ids: Vec<&str> = config.styles.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["u_first_neon"]);
    assert!(["Neon", "Неон"].iter().any(|name| config.styles[0].name.starts_with(name)), "{}", config.styles[0].name);
    assert_eq!(config.styles[0].from.as_deref(), Some("neon"));
    assert_eq!((config.default_style.as_str(), Styles::in_use(&config).as_str()), ("neon", "u_first_neon"));
    let without = drawn(&place.told(""));
    assert_ne!(without, drawn(&place.told(&style_view("neon"))), "the ready one has icons");
    assert_eq!(without, drawn(&place.told(&style_view("u_first_neon"))));

    // A source gets one the moment it asks for its style.
    assert!(place.styles.set_source("a", &json!({ "style": "cards" }), &place.store, &place.hub));
    assert!(!place.styles.set_source("b", &json!({ "style": "cards" }), &place.store, &place.hub));
    assert!(!place.styles.set_source("c", &json!({ "style": "cards/" }), &place.store, &place.hub));
    assert!(!place.styles.set_source("d", &json!({ "style": "plates" }), &place.store, &place.hub));
    let config = place.config();
    assert_eq!(config.styles.len(), 2);
    assert_eq!(place.told("a"), place.told("b"));
    assert_ne!(place.told("a")["design"], place.told("c")["design"]);

    // What everybody else calls them, and how they are written into a scene.
    let pairs = [
        ("neon", "u_first_neon"),
        ("neon/", "neon"),
        ("cards", "u_first_cards"),
        ("cards/", "cards"),
        ("plates", "plates"),
        ("plates/cherry", "plates/cherry"),
        ("", ""),
    ];
    for (scene, reference) in pairs {
        assert_eq!(from_scene(&config, scene), reference);
        assert_eq!(for_scene(&config, reference), scene);
    }
    // Nobody has asked for this one yet. Choosing it in a list means the ready one.
    assert_eq!((from_scene(&config, "pixel").as_str(), for_scene(&config, "pixel").as_str()), ("pixel", "pixel/"));

    // What OBS offers: the copy under the name that scenes have, and the ready one apart from it.
    let choices = place.styles.choices(&place.store);
    let keys: Vec<&str> = choices.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(keys[..2], ["neon", "cards"]);
    assert!(keys.contains(&"neon/") && keys.contains(&"plates") && !keys.contains(&"plates/cherry"), "{keys:?}");
    let mut names: Vec<&str> = choices.iter().map(|(_, name)| name.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), choices.len(), "two styles with one name: {choices:?}");
    place.end();
}

#[tokio::test]
async fn a_deleted_copy_does_not_come_back() {
    let place = with_icons_off("deleted-copy");
    let ready = drawn(&place.told(&style_view("neon")));
    Styles::delete(&place.store, "u_first_neon").unwrap();
    let place = place.restart();
    let config = place.config();
    assert!(config.styles.is_empty());
    assert_eq!(config.deleted_copies, ["neon"]);
    // The style in use, scenes and old addresses now have the ready one.
    assert_eq!(Styles::in_use(&config), "neon");
    for told in [place.told(""), place.source("neon"), place.told("style:neon")] {
        assert_eq!(drawn(&told), ready);
    }
    assert_eq!(for_scene(&place.config(), "neon"), "neon");
    place.end();
}

#[tokio::test]
async fn saving_a_ready_style_makes_one_of_the_user() {
    let place = Place::new("save", None);
    let design = json!({ "flow": { "gap": 11 } });
    let first = place.save(design_wish(Some("plates/cherry"), None, &design));
    place.save(design_wish(None, Some("plates"), &design));
    let nameless = place.save(design_wish(None, None, &design));
    let config = place.config();
    let name = |n: usize| config.styles[n].name.as_str();
    // The ready one is called that already.
    assert!(
        [("Cards 2", "Cards 3"), ("Карточки 2", "Карточки 3")].contains(&(name(0), name(1))),
        "{}, {}",
        name(0),
        name(1)
    );
    assert!(["My style", "Мой стиль"].contains(&name(2)), "{}", name(2));
    let from: Vec<Option<&str>> = config.styles.iter().map(|s| s.from.as_deref()).collect();
    assert_eq!(from, [Some("plates/cherry"), Some("plates"), None]);
    assert_eq!(config.styles[0].id, first);

    // Changing it leaves its name, and where it came from.
    place.save(design_wish(Some(&first), None, &json!({ "flow": { "gap": 12 }, "nonsense": 5 })));
    let config = place.config();
    assert_eq!(config.styles.len(), 3);
    assert_eq!(config.styles[0].design, Some(json!({ "flow": { "gap": 12 } })), "only what is known, only differences");
    assert_eq!((config.styles[0].name.as_str(), config.styles[0].from.as_deref()), (name(0), Some("plates/cherry")));
    // Another ready one was put into it.
    place.save(design_wish(Some(&first), Some("frost/light"), &design));
    assert_eq!(place.config().styles[0].from.as_deref(), Some("frost/light"));
    // It was deleted in another window: what somebody is working on is not lost.
    Styles::delete(&place.store, &nameless).unwrap();
    let again = place.save(design_wish(Some(&nameless), None, &design));
    assert_ne!(again, nameless);
    // A name of its own.
    let named = Wish { name: Some("  Вечер \n"), ..design_wish(None, None, &design) };
    let named = place.save(named);
    assert_eq!(place.config().styles.iter().find(|s| s.id == named).unwrap().name, "Вечер");
    let blank = Wish { name: Some(" "), ..design_wish(None, None, &design) };
    assert!(Styles::save(&place.store, blank).is_err());
    let place = place.restart();
    assert_eq!(place.config().styles.len(), 4);
    place.end();
}

#[tokio::test]
async fn copy_rename_use_and_delete() {
    let place = Place::new("verbs", None);
    let store = &place.store;
    let mine = Styles::copy(store, "frost/light").unwrap();
    assert_eq!(place.source(&mine)["design"], Styles::design_of(&place.config(), "frost/light"));
    Styles::copy(store, &mine).unwrap();
    let names = |config: Config| config.styles.into_iter().map(|s| s.name).collect::<Vec<_>>();
    let both = names(place.config());
    assert_eq!(both[1], format!("{} 2", both[0]));
    assert_eq!(place.config().styles[1].from.as_deref(), Some("frost/light"));

    Styles::rename(store, &mine, "Зима").unwrap();
    assert_eq!(names(place.config())[0], "Зима");
    for (id, name) in [("frost", "x"), ("u_none", "x"), (mine.as_str(), "\u{200b} "), (mine.as_str(), "")] {
        assert!(Styles::rename(store, id, name).is_err() || id == mine && name.starts_with('\u{200b}'), "{id} {name}");
    }

    Styles::set_in_use(store, &mine).unwrap();
    assert!(Styles::set_in_use(store, "u_none").is_err());
    place.publish();
    assert_eq!(place.told("")["design"], Styles::design_of(&place.config(), &mine));
    // Deleted while it is in use and while a source shows it: both have the one it was made from.
    place.save(design_wish(Some(&mine), None, &json!({ "flow": { "gap": 1 } })));
    let mut source = {
        place.styles.set_source("s", &json!({ "style": mine }), store, &place.hub);
        place.page("s")
    };
    source.try_recv().unwrap();
    Styles::delete(store, &mine).unwrap();
    place.publish();
    assert_eq!(place.config().default_style, "frost/light");
    let snow = Styles::design_of(&place.config(), "frost/light");
    assert_eq!(place.told("")["design"], snow);
    let news = new_settings(&mut source);
    assert_eq!((news.len(), &news[0]["design"]), (1, &snow));
    assert_eq!(place.told(&style_view(&mine))["design"], snow, "a page that looks at it");
    let ready = Styles::delete(store, "frost").unwrap_err();
    assert_ne!(ready, Styles::delete(store, "u_none").unwrap_err());
    place.end();
}

#[tokio::test]
async fn a_chat_is_told_only_what_is_new_to_it() {
    let place = Place::new("quiet", None);
    let mine = Styles::copy(&place.store, "frost").unwrap();
    place.styles.set_source("s", &json!({ "style": mine, "zoom": 130, "parts": "chat" }), &place.store, &place.hub);
    place.styles.set_source("other", &json!({ "style": "labels" }), &place.store, &place.hub);
    place.publish();
    let told = place.told("s");
    assert_eq!((&told["zoom"], &told["parts"]), (&json!(130), &json!("chat")));
    let mut pages = [place.page("s"), place.page("other"), place.page(&style_view("plates/cherry"))];
    let mut news = || pages.each_mut().map(|page| new_settings(page).len());
    assert_eq!(news(), [0, 0, 0]);
    place.publish();
    assert_eq!(news(), [0, 0, 0]);
    place.save(design_wish(Some(&mine), None, &json!({ "flow": { "gap": 1 } })));
    place.publish();
    assert_eq!(news(), [1, 0, 0]);
    // What all chats have in common.
    place.store.update(|c| c.featured_sec = 40);
    place.publish();
    assert_eq!(news(), [1, 1, 1]);
    for view in ["other", &style_view("plates/cherry"), "style:neon", "style:neon/"] {
        assert_eq!(place.told(view)["featuredSec"], 40, "{view}");
    }
    assert_eq!(place.styles.source_count(), 2);
    place.styles.drop_source("s", &place.hub);
    assert_eq!(place.styles.source_count(), 1);
    place.end();
}

#[tokio::test]
async fn who_looks_at_a_style_that_is_gone_follows_the_one_in_use() {
    let place = Place::new("gone", None);
    let store = &place.store;
    let (mine, other) = (Styles::copy(store, "frost").unwrap(), Styles::copy(store, "labels").unwrap());
    place.publish();
    // One looks at a style that will be deleted, the other at one that was never here.
    let mut pages = [place.page(&style_view(&mine)), place.page("style:u_never")];
    pages.iter_mut().for_each(|page| drop(new_settings(page)));
    for id in [&mine, &other] {
        Styles::delete(store, id).unwrap();
    }
    for reference in ["plates/cherry", "neon"] {
        Styles::set_in_use(store, reference).unwrap();
        place.publish();
        let design = Styles::design_of(&place.config(), reference);
        for page in &mut pages {
            let news = new_settings(page);
            assert_eq!((news.len(), &news[0]["design"]), (1, &design), "{reference}");
        }
    }
    // What nobody looks at is forgotten.
    let told = |view: &str| place.styles.state.lock().told.contains_key(view);
    assert_eq!([told(&style_view(&mine)), told("style:u_never"), told(&style_view(&other))], [true, true, false]);
    drop(pages);
    place.publish();
    assert_eq!([told(&style_view(&mine)), told("style:u_never"), told("style:plates")], [false, false, false]);
    // One of the ready ones is there for as long as somebody looks at it.
    let page = place.page("style:plates");
    place.publish();
    assert!(told("style:plates"));
    drop(page);
    place.publish();
    assert!(!told("style:plates"));
    place.end();
}

#[tokio::test]
async fn a_style_with_css_is_still_one_for_a_page() {
    let settings = json!({
        "chat": { "icons": false },
        "styles": [{ "id": "u_css", "name": "Свой CSS", "look": { "size": 33, "css": ".msg { outline: 1px solid red }" } }]
    });
    let place = Place::new("css", Some(&settings.to_string()));
    let told = place.source("u_css");
    assert_eq!((&told["size"], &told["icons"], told.get("design")), (&json!(33), &json!(false), None));
    let listed = |place: &Place| Styles::listing(&place.config())["styles"][0].take();
    let entry = listed(&place);
    assert_eq!((entry["look"]["size"].as_i64(), entry.get("design")), (Some(33), None));
    // Pictures of styles are drawn by the plugin: as good as that goes.
    assert!(Styles::design_of(&place.config(), "u_css").is_object());

    // Changed on its own page. From now on the icons are its own matter.
    let look = json!({ "icons": true, "size": 34 });
    place.save(Wish { id: Some("u_css"), name: None, from: None, body: Body::Look(&look) });
    let told = place.source("u_css");
    assert_eq!((&told["size"], &told["icons"]), (&json!(34), &json!(true)));
    assert!(told["css"].as_str().unwrap().contains("outline"), "what was not sent stays");
    // Without the CSS it can be drawn like any other.
    place.save(Wish { id: Some("u_css"), name: None, from: None, body: Body::Look(&json!({ "css": "" })) });
    let told = place.source("u_css");
    assert!(told["design"].is_object() && told.get("css").is_none());
    let place = place.restart();
    assert_eq!(place.source("u_css"), told);
    assert!(listed(&place)["design"].is_object());
    place.end();
}

#[tokio::test]
async fn styles_travel_as_files() {
    let place = Place::new("files", None);
    let images = place.dir.join("images");
    std::fs::create_dir_all(&images).unwrap();
    let png = b"\x89PNG\r\n\x1a\nnot much of a picture";
    let picture = crate::uploads::content_name(png, "png");
    std::fs::write(images.join(&picture), png).unwrap();
    let design = json!({ "card": { "frame": { "image": format!("/img/{picture}") } }, "flow": { "gap": 9 } });
    let mine =
        place.save(Wish { name: Some("Моя рамка"), ..design_wish(None, Some("plates/cherry"), &design) });
    let (name, file) = files::pack(&place.config(), &images, &mine).unwrap();
    assert_eq!(name, "Моя рамка");

    // On another computer, where another picture has that name in the file.
    let other = Place::new("files-other", None);
    let there = other.dir.join("images");
    std::fs::create_dir_all(&there).unwrap();
    let text = String::from_utf8(file).unwrap().replace(&picture, "00000000000000ff.png");
    let (id, warn) = files::take(&other.store, &there, serde_json::from_str(&text).unwrap()).unwrap();
    assert_eq!(warn, None);
    let config = other.config();
    assert_eq!((config.styles[0].id.as_str(), config.styles[0].name.as_str()), (id.as_str(), "Моя рамка"));
    assert_eq!(
        (config.styles[0].design.as_ref(), config.styles[0].from.as_deref()),
        (Some(&design), Some("plates/cherry"))
    );
    assert_eq!(std::fs::read(there.join(&picture)).unwrap(), png);
    assert!(!there.join("00000000000000ff.png").exists());
    // The same file once more is a second style, not the end of the first one.
    files::take(&other.store, &there, serde_json::from_str(&text).unwrap()).unwrap();
    assert_eq!(other.config().styles[1].name, "Моя рамка 2");
    // A picture the file only speaks of may be here already. Otherwise people have to know.
    for (name, here) in [(picture.as_str(), true), ("00000000000000ff.png", false)] {
        let file = json!({ "design": { "card": { "frame": { "image": format!("/img/{name}") } } } });
        let (_, warn) = files::take(&other.store, &there, file).unwrap();
        assert_eq!(warn.is_none(), here, "{name}: {warn:?}");
    }

    // Ready styles can be written down as well. What is no picture, or none at all, is left out.
    let (_, file) = files::pack(&other.config(), &there, "frost/light").unwrap();
    let file: Value = serde_json::from_slice(&file).unwrap();
    assert_eq!(
        (&file["streamchatStyle"], &file["from"], file.get("pictures")),
        (&json!(2), &json!("frost/light"), None)
    );
    let odd = json!({ "streamchatStyle": 2, "name": "Чужой", "from": "u_1", "design": {
            "card": { "frame": { "image": "https://evil.example/a.png" } },
            "scene": { "panel": { "image": "/img/00000000000000aa.png" } }
        },
        "pictures": { "/img/00000000000000aa.png": "bm90IGEgcGljdHVyZQ==", "/img/../../config.json": "e30=", "x": 5 } });
    let (id, warn) = files::take(&other.store, &there, odd).unwrap();
    assert!(warn.unwrap().contains("evil.example"));
    let config = other.config();
    let odd = config.styles.iter().find(|s| s.id == id).unwrap();
    assert_eq!((odd.from.as_ref(), odd.design.as_ref().unwrap().pointer("/card/frame/image")), (None, None));
    assert_eq!(std::fs::read_dir(&there).unwrap().count(), 1);
    for nothing in [json!(5), json!([]), json!({ "twitch": ["x"] })] {
        assert!(files::take(&other.store, &there, nothing).is_err());
    }
    other.end();
    place.end();
}

#[tokio::test]
async fn an_old_style_file_looks_as_it_did_here() {
    // The person who loads it has switched the icons off for all chats: so it was seen until now.
    let settings = json!({ "chat": { "icons": false, "max": 12 }, "styles": [] });
    let old = Place::new("old-file", Some(&settings.to_string()));
    let fresh = Place::new("old-file-fresh", None);
    let file = json!({ "type": "stream-chat-style", "version": 1, "name": "Old",
        "look": { "theme": "cards", "size": 26, "icons": true, "max": 50 } });
    for (place, icons, max) in [(&old, false, 12), (&fresh, true, 30)] {
        let (id, _) = files::take(&place.store, &place.dir, file.clone()).unwrap();
        let mut look = look::sanitize(&file["look"], None);
        (look["icons"], look["max"]) = (json!(icons), json!(max));
        assert_eq!(drawn(&place.source(&id)), Design::read(&old::from_look(&look)).write_full());
    }
    old.end();
    fresh.end();
}

#[tokio::test]
async fn the_list_has_everything_a_page_needs() {
    let place = Place::new("list", None);
    let mine = Styles::copy(&place.store, "frost").unwrap();
    let list = Styles::listing(&place.config());
    assert_eq!(list["defaultStyle"], NEW_STYLE);
    let own = &list["styles"][0];
    assert_eq!((own["id"].as_str(), own["from"].as_str()), (Some(mine.as_str()), Some("frost")));
    assert!(own["design"].is_object() && own.get("look").is_none());
    let ready = list["presets"].as_array().unwrap();
    assert_eq!(ready.len(), presets::all().len());
    let groups: Vec<&str> = list["groups"].as_array().unwrap().iter().map(|g| g["id"].as_str().unwrap()).collect();
    for preset in ready {
        assert!(groups.contains(&preset["group"].as_str().unwrap()), "{preset}");
        assert!(!preset["name"].as_str().unwrap().is_empty() && preset["colors"].is_object(), "{preset}");
        assert!(preset["themes"].is_array(), "{preset}");
    }
    // Every ready style with other colours is found by the reference a page makes of it.
    for preset in ready {
        for theme in preset["themes"].as_array().unwrap() {
            let reference = format!("{}/{}", preset["id"].as_str().unwrap(), theme["id"].as_str().unwrap());
            assert!(Styles::exists(&place.config(), &reference), "{reference}");
        }
    }
    place.end();
}

/// `web/dev/mock-styles.mjs` fills in what a design leaves as it is, without an engine at hand.
#[test]
fn the_pretended_engine_knows_every_setting_of_a_design() {
    let known = include_str!("../../../../web/dev/usual-design.json");
    let real = serde_json::to_string_pretty(&Design::default().write_full()).unwrap() + "\n";
    let same = serde_json::from_str::<Value>(known).ok() == serde_json::from_str::<Value>(&real).ok();
    assert!(same, "web/dev/usual-design.json has to be:\n{real}");
}
