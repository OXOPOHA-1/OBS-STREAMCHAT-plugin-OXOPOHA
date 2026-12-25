//! Moderator commands, with a fake emote lookup and a fake sink.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use streamchat_core::clock::ManualClock;
use streamchat_core::i18n::{self, Lang};
use streamchat_core::model::{Badge, Emote, EventInfo, Message, Part, Platform, User};
use streamchat_rules::commands::{BoxFuture, is_7tv_id, parse_7tv_id, tokenize};
use streamchat_rules::filters::{pattern_key, sanitize_at};
use streamchat_rules::{Commands, EmoteImage, EmoteLookup, LookupError, RulesSink, SevenTvEmote};

const NOW: u64 = 1_700_000_000_000;
/// The streamer's channel, where [`message`] is written.
const OWN: &str = "twitch:streamer";
const IMG: &str = "https://cdn.7tv.app/emote/AAA/2x.webp";
const ULID: &str = "01F0000000000000000000000A";
const HEX: &str = "63e1c2a1b0e8a3d9f4a5b6c7";
const FAM: &str = "👨‍👩‍👧";
const FLAG: &str = "🏳\u{fe0f}\u{200d}🌈";
const FLAG0: &str = "🏳\u{200d}🌈";

static LANG: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn lang(l: Lang) -> tokio::sync::MutexGuard<'static, ()> {
    let guard = LANG.lock().await;
    streamchat_rules::register_locales();
    i18n::set_lang(l);
    guard
}

#[derive(Clone, Debug, PartialEq)]
struct Line {
    platform: Platform,
    user: String,
    ok: bool,
    text: String,
}

struct Sink {
    filters: Mutex<Arc<Value>>,
    log: Mutex<Vec<Line>>,
    applied: AtomicUsize,
}

impl Sink {
    fn new(filters: &Value) -> Arc<Sink> {
        Arc::new(Sink {
            filters: Mutex::new(Arc::new(sanitize_at(filters, NOW))),
            log: Mutex::default(),
            applied: AtomicUsize::new(0),
        })
    }
}

impl RulesSink for Sink {
    fn filters(&self) -> Arc<Value> {
        self.filters.lock().unwrap().clone()
    }
    fn apply_filters(&self, filters: Value) {
        *self.filters.lock().unwrap() = Arc::new(filters);
        self.applied.fetch_add(1, Ordering::SeqCst);
    }
    fn journal(&self, platform: Platform, user: &str, ok: bool, text: &str) {
        self.log.lock().unwrap().push(Line { platform, user: user.into(), ok, text: text.into() });
    }
    fn own_channels(&self) -> Vec<String> {
        vec!["other".into(), OWN.into()]
    }
}

#[derive(Default)]
struct Lookup {
    loaded: Vec<EmoteImage>,
    by_id: HashMap<String, SevenTvEmote>,
    by_name: HashMap<String, SevenTvEmote>,
    unreachable: bool,
    calls: Mutex<Vec<String>>,
}

impl Lookup {
    fn answer(&self, found: Option<&SevenTvEmote>) -> Result<SevenTvEmote, LookupError> {
        if self.unreachable {
            return Err(LookupError {
                message: "7TV не отвечает — попробуйте ещё раз".into(), not_found: false
            });
        }
        found.cloned().ok_or(LookupError { message: "смайл не найден на 7TV".into(), not_found: true })
    }
}

impl EmoteLookup for Lookup {
    fn find_loaded(&self, name: &str) -> Option<EmoteImage> {
        self.calls.lock().unwrap().push(format!("loaded:{name}"));
        self.loaded.iter().find(|e| e.name == name).cloned()
    }
    fn seventv_by_id<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<SevenTvEmote, LookupError>> {
        Box::pin(async move {
            self.calls.lock().unwrap().push(format!("id:{id}"));
            self.answer(self.by_id.get(id))
        })
    }
    fn seventv_by_name<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<SevenTvEmote, LookupError>> {
        Box::pin(async move {
            self.calls.lock().unwrap().push(format!("name:{name}"));
            self.answer(self.by_name.get(name))
        })
    }
}

fn emote7(id: &str, name: &str) -> SevenTvEmote {
    SevenTvEmote { id: id.into(), name: name.into(), url: format!("https://cdn.7tv.app/emote/{id}/2x.webp") }
}

struct Rig {
    cmds: Commands,
    sink: Arc<Sink>,
    lookup: Arc<Lookup>,
    clock: Arc<ManualClock>,
}

fn rig_with(filters: Value, lookup: Lookup) -> Rig {
    let sink = Sink::new(&filters);
    let lookup = Arc::new(lookup);
    let clock = ManualClock::new(NOW);
    let cmds = Commands::new(lookup.clone(), sink.clone(), clock.clone(), tokio::runtime::Handle::current());
    Rig { cmds, sink, lookup, clock }
}

fn rig(filters: Value) -> Rig {
    rig_with(filters, Lookup::default())
}

fn rule(id: &str, pattern: &str, any_case: bool) -> Value {
    json!({ "id": id, "pattern": pattern, "anyCase": any_case, "image": { "url": IMG, "name": "old", "source": "7tv" }, "at": 1 })
}

fn text(s: &str) -> Part {
    Part::text(s)
}

fn kick_emote() -> Part {
    Part::emote("KEKW", "https://files.kick.com/emotes/1/fullsize")
}

fn badges(kinds: &[&str]) -> Vec<Badge> {
    kinds.iter().map(|k| Badge::new(*k, *k)).collect()
}

fn message(platform: Platform, name: &str, kinds: &[&str], parts: Vec<Part>) -> Message {
    let user = User {
        id: Some(format!("id-{name}")),
        name: name.into(),
        color: "#fff".into(),
        badges: badges(kinds),
        avatar: None,
    };
    let mut msg = Message::new("m1", platform, "chan", user, parts);
    msg.source = OWN.into();
    msg
}

impl Rig {
    /// Sends a message from a moderator and waits for the command to finish.
    async fn say(&self, platform: Platform, parts: Vec<Part>) -> Line {
        self.say_as(message(platform, "mod", &["moderator"], parts)).await
    }

    async fn say_as(&self, mut m: Message) -> Line {
        let before = self.sink.log.lock().unwrap().len();
        let task = self.cmds.handle_task(&mut m);
        assert!(m.cmd, "marked synchronously");
        task.expect("a command").await.unwrap();
        let log = self.sink.log.lock().unwrap();
        assert_eq!(log.len(), before + 1, "one journal line per command: {log:?}");
        log.last().unwrap().clone()
    }

    async fn run(&self, m: &mut Message) {
        self.cmds.handle_task(m).expect("a command").await.unwrap();
    }

    fn rules(&self) -> Vec<Value> {
        self.sink.filters()["rules"].as_array().unwrap().clone()
    }

    fn find(&self, pattern: &str) -> Vec<Value> {
        let want = pattern_key(pattern, false);
        self.rules().into_iter().filter(|r| pattern_key(r["pattern"].as_str().unwrap(), false) == want).collect()
    }

    fn lookups(&self) -> Vec<String> {
        self.lookup.calls.lock().unwrap().clone()
    }

    fn log(&self) -> Vec<Line> {
        self.sink.log.lock().unwrap().clone()
    }
}

fn yt_emoji(name: &str, ch: &str) -> Part {
    Part::Emote(Emote {
        name: name.into(),
        url: "https://yt3.ggpht.com/x".into(),
        emoji: Some(true),
        char: Some(ch.into()),
        big: false,
    })
}

#[test]
fn tokenizer_keeps_emoji_joiners_and_drops_the_rest() {
    let toks = tokenize(&[text(&format!("!замена {FAM} x\u{200d}y\u{200b} z"))]);
    let words: Vec<&str> = toks.iter().map(|t| t.text.as_str()).collect();
    assert_eq!(words, ["!замена", FAM, "xy", "z"]);

    let sun = yt_emoji(":smiling_face_with_sunglasses:", "😎");
    let toks = tokenize(&[text("!замена "), sun.clone(), text(" KEKW")]);
    assert_eq!(toks[1].text, "😎");
    assert_eq!(toks[1].alt, ":smiling_face_with_sunglasses:");
    assert_eq!(toks[1].emote.clone().map(Part::Emote), Some(sun));
    let own = tokenize(&[Part::emote(":_member:", "https://yt3.ggpht.com/y")]);
    assert_eq!(own[0].text, ":_member:");
    // An emote glued to text is a part of that word and no longer stands for the picture.
    let glued = tokenize(&[text("a"), kick_emote(), text("b")]);
    assert_eq!((glued.len(), glued[0].text.as_str(), glued[0].emote.is_none()), (1, "aKEKWb", true));
    assert!(tokenize(&[]).is_empty());
    assert!(tokenize(&[text("  \u{200b} ")]).is_empty());
}

#[test]
fn seventv_ids() {
    assert!(is_7tv_id(ULID) && is_7tv_id(HEX) && is_7tv_id(&ULID.to_lowercase()));
    assert!(!is_7tv_id("01F000000000000000000000IA"), "I is not a Crockford digit");
    assert!(!is_7tv_id("short") && !is_7tv_id(&format!("{HEX}0")));
    let want_ulid = Some(ULID.to_string());
    let want_hex = Some(HEX.to_string());
    let cases = [
        (ULID.to_string(), want_ulid.clone()),
        (ULID.to_lowercase(), want_ulid.clone()),
        (HEX.to_uppercase(), want_hex.clone()),
        (format!("https://7tv.app/emotes/{ULID}"), want_ulid.clone()),
        (format!("7tv.app/emotes/{ULID}"), want_ulid.clone()),
        (format!("<https://7tv.app/emotes/{ULID}>"), want_ulid.clone()),
        (format!("https://old.7tv.app/emotes/{HEX}?x=1#y"), want_hex.clone()),
        (format!("https://cdn.7tv.app/emote/{ULID}/2x.webp"), want_ulid.clone()),
        (format!("https://7TV.IO/emotes/{ULID}/"), want_ulid.clone()),
        (format!("https://7tv.app/emotes/{ULID}.webp"), want_ulid),
        (format!("https://evil.com/emotes/{ULID}"), None),
        (format!("https://not7tv.app/emotes/{ULID}"), None),
        (format!("https://7tv.app.evil.com/emotes/{ULID}"), None),
        ("https://7tv.app/emotes/short".to_string(), None),
        (format!("https://7tv.app/emotes/{ULID}X"), None),
        (format!("https://7tv.app/users/{ULID}"), None),
        (String::new(), None),
        ("   ".to_string(), None),
        ("::::".to_string(), None),
        // Only the leftmost candidate counts, even when a later one would be valid.
        (format!("https://7tv.app/emotes/{}/emotes/{ULID}", "A".repeat(25)), None),
        (format!("https://7tv.app/emotes/{}I/emotes/{ULID}", &ULID[..25]), None),
        (format!("https://cdn.7tv.app/emote/{HEX}/x/emotes/{ULID}"), Some(HEX.to_string())),
        // A segment that is not exactly `emote` or `emotes` is no candidate.
        (format!("https://7tv.app/emotess/{HEX}/emotes/{ULID}"), Some(ULID.to_string())),
    ];
    for (input, want) in cases {
        assert_eq!(parse_7tv_id(&input), want, "{input}");
    }
}

#[tokio::test]
async fn ported_command_scenarios() {
    let _g = lang(Lang::Ru).await;
    let base = json!({ "rules": [
        rule("r_flag", FLAG0, false), rule("r_ev", "АНТОХА", false), rule("r_yo", "ухтрём", false), rule("r_joy", ":joy:", false)
    ], "commands": { "enabled": true } });
    let r = rig(base);

    let e = r.say(Platform::Kick, vec![text(&format!("!замена {FAM} ")), kick_emote()]).await;
    assert!(e.ok, "{e:?}");
    assert_eq!(r.find(FAM).len(), 1);
    assert_eq!(r.find(FAM)[0]["pattern"], FAM);

    let e = r.say(Platform::Kick, vec![text(&format!("!замена {FLAG} ")), kick_emote()]).await;
    assert!(e.ok && e.text.contains("обновил"), "{e:?}");
    assert_eq!(r.find(FLAG).len(), 1);
    assert_eq!(r.find(FLAG)[0]["id"], "r_flag", "the panel's rule without U+FE0F is updated, not duplicated");

    let sun = yt_emoji(":smiling_face_with_sunglasses:", "😎");
    let e = r.say(Platform::Youtube, vec![text("!замена "), sun.clone(), text(" "), kick_emote()]).await;
    assert!(e.ok, "{e:?}");
    assert_eq!(r.find("😎").len(), 1);
    assert_eq!(r.find("😎")[0]["kind"], "text", "an emoji becomes a symbols rule");

    let e = r.say(Platform::Kick, vec![text("!замена антоха "), kick_emote()]).await;
    assert!(e.ok, "{e:?}");
    assert_eq!(r.find("антоха").len(), 1);
    assert_eq!(r.find("антоха")[0]["id"], "r_ev");
    assert_eq!(r.find("антоха")[0]["anyCase"], true);
    assert!(r.find("АНТОХА").is_empty(), "the exact rule was updated, not duplicated");

    let e = r.say(Platform::Kick, vec![text("!замена точно синема "), kick_emote()]).await;
    assert!(e.ok && e.text.contains("точно как написано"), "{e:?}");
    assert_eq!(r.find("синема")[0]["anyCase"], false);

    let e = r.say(Platform::Kick, vec![text("!замена все КОТ "), kick_emote()]).await;
    assert!(e.ok, "{e:?}");
    assert_eq!(r.find("КОТ")[0]["anyCase"], true);

    let e = r.say(Platform::Kick, vec![text("!замена точно ухтрем "), kick_emote()]).await;
    assert!(e.ok && e.text.contains("обновил"), "{e:?}");
    assert_eq!(r.find("ухтрем").len(), 1);
    assert_eq!(r.find("ухтрем")[0]["id"], "r_yo", "ё equals е when looking for the same rule");

    let e = r.say(Platform::Kick, vec![text(&format!("!убрать {FLAG}"))]).await;
    assert!(e.ok, "{e:?}");
    assert!(r.find(FLAG0).is_empty());

    let joy = yt_emoji(":joy:", "😂");
    let e = r.say(Platform::Youtube, vec![text("!убрать "), joy]).await;
    assert!(e.ok, "{e:?}");
    assert!(r.find(":joy:").is_empty(), "an old rule stored by :name: is found by the emoji's name");

    let e = r.say(Platform::Youtube, vec![text("!убрать "), sun]).await;
    assert!(e.ok, "{e:?}");
    assert!(r.find("😎").is_empty());

    let e = r.say(Platform::Kick, vec![text(&format!("!убрать {FAM}"))]).await;
    assert!(e.ok, "{e:?}");
    assert!(r.find(FAM).is_empty());
}

#[tokio::test]
async fn add_text_and_rule_shape() {
    let _g = lang(Lang::Ru).await;
    let r = rig(json!({}));
    let e = r.say(Platform::Twitch, vec![text("!замена КОТхихи "), kick_emote()]).await;
    let want = "@mod добавил замену «КОТхихи» (все вариации регистра) → KEKW (смайл)";
    assert_eq!(e, Line { platform: Platform::Twitch, user: "mod".into(), ok: true, text: want.into() });
    let rules = r.rules();
    assert_eq!(rules.len(), 1);
    let rule = &rules[0];
    assert_eq!(rule["pattern"], "КОТхихи");
    assert_eq!(rule["kind"], "word");
    assert_eq!(rule["anyCase"], true);
    assert_eq!(rule["forms"], false);
    assert_eq!(rule["enabled"], true);
    assert_eq!(rule["by"], "@mod (Twitch)");
    assert_eq!(rule["at"], NOW);
    let image = json!({ "url": "https://files.kick.com/emotes/1/fullsize", "name": "KEKW", "source": "emote" });
    assert_eq!(rule["image"], image);
    assert!(rule["id"].as_str().unwrap().starts_with("r_"));
    assert_eq!(r.sink.applied.load(Ordering::SeqCst), 1);

    // Updating the same rule says so, and a pattern without letters has no case note.
    r.clock.advance(5000);
    let e = r.say(Platform::Kick, vec![text("!замена точно КОТхихи "), kick_emote()]).await;
    assert_eq!(e.text, "@mod обновил замену «КОТхихи» (точно как написано) → KEKW (смайл)");
    assert_eq!(r.rules().len(), 1);
    assert_eq!(r.rules()[0]["by"], "@mod (Kick)");
    assert_eq!(r.rules()[0]["at"], NOW + 5000);
    let e = r.say(Platform::Kick, vec![text("!замена <3 "), kick_emote()]).await;
    assert_eq!(e.text, "@mod добавил замену «<3» → KEKW (смайл)");
    assert_eq!(r.find("<3")[0]["kind"], "text");
    // A phrase with a platform emote inside warns that the emote is not replaced.
    let e = r.say(Platform::Kick, vec![text("!замена добрый "), kick_emote(), text(" вечер "), kick_emote()]).await;
    assert!(e.ok && e.text.ends_with("(внимание: смайл платформы внутри фразы не заменяется)"), "{e:?}");
    assert_eq!(r.find("добрый KEKW вечер")[0]["kind"], "phrase");
    // Nicknames already starting with @ are not doubled.
    let m = message(Platform::Kick, "@boss", &["broadcaster"], vec![text("!замена пёс "), kick_emote()]);
    assert!(r.say_as(m).await.text.starts_with("@boss добавил"));
}

#[tokio::test]
async fn usage_and_validation_messages() {
    let _g = lang(Lang::Ru).await;
    let r = rig(json!({}));
    let usage = "@mod: формат — !замена [точно] слово смайл (ссылка 7TV, ID или имя смайла)";
    for parts in [vec![text("!замена")], vec![text("!замена слово")], vec![text("!замена "), kick_emote()]]
    {
        let e = r.say(Platform::Kick, parts).await;
        assert_eq!((e.ok, e.text.as_str()), (false, usage));
    }
    // A flag counts only with a word and an emote after it: "!замена все KEKW" replaces "все".
    let e = r.say(Platform::Kick, vec![text("!замена все "), kick_emote()]).await;
    assert!(e.ok && e.text.contains("«все»"), "{e:?}");
    let long = "а".repeat(61);
    let e = r.say(Platform::Kick, vec![text(&format!("!замена {long} ")), kick_emote()]).await;
    assert_eq!(e.text, "@mod: слишком длинно — не больше 60 символов");
    let e = r.say(Platform::Kick, vec![text("!замена !ЗАМЕНА "), kick_emote()]).await;
    assert_eq!(e.text, "@mod: команды !замена и !убрать заменять нельзя");
    let e = r.say(Platform::Kick, vec![text("!замена !убрать "), kick_emote()]).await;
    assert!(!e.ok);
    let e = r.say(Platform::Kick, vec![text("!убрать")]).await;
    assert_eq!(e.text, "@mod: формат — !убрать слово");
    let e = r.say(Platform::Kick, vec![text("!убрать нету")]).await;
    assert_eq!(e.text, "@mod: замена «нету» не найдена");
    assert!(!e.ok);
    // Only the one successful replacement changed anything.
    assert_eq!(r.sink.applied.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn rule_limit() {
    let _g = lang(Lang::Ru).await;
    let rules: Vec<Value> = (0..300).map(|i| rule(&format!("r{i}"), &format!("слово{i}"), true)).collect();
    let r = rig(json!({ "rules": rules }));
    let e = r.say(Platform::Kick, vec![text("!замена новое "), kick_emote()]).await;
    assert_eq!(e.text, "@mod: достигнут лимит 300 замен — удалите лишние в панели");
    assert_eq!(r.rules().len(), 300);
    // Updating an existing rule still works at the limit.
    let e = r.say(Platform::Kick, vec![text("!замена слово5 "), kick_emote()]).await;
    assert!(e.ok && e.text.contains("обновил"), "{e:?}");
}

#[tokio::test]
async fn remove_flags_and_counts() {
    let _g = lang(Lang::Ru).await;
    let r = rig(json!({ "rules": [
        rule("a", "КОТхихи", true), rule("b", "КОТхихи", false), rule("c", "кот хихи", true), rule("d", "пёс", false)
    ] }));
    // Without a flag every rule with that text goes, whatever its case mode.
    let e = r.say(Platform::Kick, vec![text("!убрать котхихи")]).await;
    assert_eq!(e.text, "@mod убрал замену «котхихи» (2 правила)");
    assert_eq!(r.rules().len(), 2);
    let r = rig(json!({ "rules": [rule("a", "КОТхихи", true), rule("b", "КОТхихи", false)] }));
    // A flag selects one when the flag is not part of any rule's text.
    let e = r.say(Platform::Kick, vec![text("!убрать точно КОТхихи")]).await;
    assert_eq!(e.text, "@mod убрал замену «КОТхихи»");
    assert_eq!(r.rules().len(), 1);
    assert_eq!(r.rules()[0]["id"], "a");
    let e = r.say(Platform::Kick, vec![text("!убрать точно КОТхихи")]).await;
    assert_eq!(e.text, "@mod: замена «КОТхихи» не найдена");
    let e = r.say(Platform::Kick, vec![text("!убрать все котхихи")]).await;
    assert!(e.ok);
    assert!(r.rules().is_empty());
    // When the flag word is itself part of a rule's text, that rule wins.
    let r = rig(json!({ "rules": [rule("a", "все наши", true), rule("b", "наши", true)] }));
    let e = r.say(Platform::Kick, vec![text("!убрать все наши")]).await;
    assert_eq!(e.text, "@mod убрал замену «все наши»");
    assert_eq!(r.rules()[0]["id"], "b");
    // Plural forms follow the language.
    let rules: Vec<Value> = (0..5).map(|i| rule(&format!("x{i}"), "дубль", i % 2 == 0)).collect();
    let r = rig(json!({ "rules": rules }));
    let e = r.say(Platform::Kick, vec![text("!убрать дубль")]).await;
    assert_eq!(e.text, "@mod убрал замену «дубль» (5 правил)");
}

#[tokio::test]
async fn permissions() {
    let _g = lang(Lang::Ru).await;
    let r = rig(json!({}));
    let add = |kinds: &[&str]| message(Platform::Twitch, "viewer", kinds, vec![text("!замена кот "), kick_emote()]);
    for (name, kinds) in [("viewer", &[][..]), ("regular", &["vip", "subscriber", "founder", "staff"])] {
        let e = r.say_as(message(Platform::Twitch, name, kinds, vec![text("!замена кот "), kick_emote()])).await;
        let want = format!("@{name}: нет прав на !замена (только модераторы и стример)");
        assert_eq!((e.ok, e.text), (false, want), "{kinds:?}");
    }
    assert!(r.rules().is_empty());
    let e = r.say_as(message(Platform::Twitch, "another", &[], vec![text("!убрать кот")])).await;
    assert_eq!(e.text, "@another: нет прав на !убрать (только модераторы и стример)");
    for kinds in [&["moderator"][..], &["broadcaster"], &["subscriber", "moderator"]] {
        let e = r.say_as(add(kinds)).await;
        assert!(e.ok, "{kinds:?}: {e:?}");
    }

    // Owner-only: moderators are refused, the broadcaster is not.
    let r = rig(json!({ "commands": { "who": "owner" } }));
    let e = r.say_as(add(&["moderator"])).await;
    assert_eq!(e.text, "@viewer: нет прав на !замена (только стример)");
    assert!(r.rules().is_empty());
    assert!(r.say_as(add(&["broadcaster"])).await.ok);
    assert_eq!(r.rules().len(), 1);
}

#[tokio::test]
async fn moderators_of_a_guests_channel_change_nothing() {
    let _g = lang(Lang::Ru).await;
    for who in ["mods", "owner"] {
        let r = rig(json!({ "rules": [rule("r", "привет", true)], "commands": { "who": who } }));
        for (name, badge) in [("guestmod", "moderator"), ("guest", "broadcaster")] {
            let mut m = message(Platform::Twitch, name, &[badge], vec![text("!убрать привет")]);
            m.source = "twitch:guest".into();
            let e = r.say_as(m).await;
            assert!(!e.ok);
            if badge == "broadcaster" {
                let scope = "только на своих каналах стримера — первых в списках";
                assert_eq!(e.text, format!("@guest: нет прав на !убрать ({scope})"));
            }
        }
        // A message whose channel is not known is nobody's own.
        let mut m = message(Platform::Twitch, "nowhere", &["broadcaster"], vec![text("!убрать привет")]);
        m.source = String::new();
        assert!(!r.say_as(m).await.ok);
        assert_eq!(r.rules().len(), 1);
        let own = message(Platform::Twitch, "streamer", &["broadcaster"], vec![text("!убрать привет")]);
        assert!(r.say_as(own).await.ok);
        assert!(r.rules().is_empty());
    }
}

#[tokio::test]
async fn recognition() {
    let _g = lang(Lang::Ru).await;
    let r = rig(json!({ "commands": { "add": "!add", "remove": "!Del" } }));
    let handle = |parts: Vec<Part>| {
        let mut m = message(Platform::Kick, "mod", &["moderator"], parts);
        let hit = r.cmds.handle(&mut m);
        assert_eq!(hit, m.cmd);
        hit
    };
    assert!(handle(vec![text("!ADD кот "), kick_emote()]), "names are case-insensitive");
    assert!(handle(vec![text("!del кот")]));
    assert!(handle(vec![text("\u{200b}!add кот"), kick_emote()]), "invisible characters are ignored");
    assert!(!handle(vec![text("!замена кот "), kick_emote()]), "the configured names only");
    assert!(!handle(vec![text("hello !add")]));
    assert!(!handle(vec![text("!address")]));
    assert!(!handle(vec![]));
    assert!(!handle(vec![kick_emote()]));

    let mut test = message(Platform::Kick, "mod", &["moderator"], vec![text("!add x "), kick_emote()]);
    test.test = true;
    assert!(!r.cmds.handle(&mut test) && !test.cmd);
    let mut event = message(Platform::Kick, "mod", &["moderator"], vec![text("!add x "), kick_emote()]);
    event.event = Some(EventInfo { kind: "raid".into(), label: "l".into(), ..Default::default() });
    assert!(!r.cmds.handle(&mut event) && !event.cmd);

    let off = rig(json!({ "commands": { "enabled": false } }));
    let mut m = message(Platform::Kick, "mod", &["moderator"], vec![text("!замена x "), kick_emote()]);
    assert!(!off.cmds.handle(&mut m) && !m.cmd);
    // ё = е in command names.
    let r = rig(json!({ "commands": { "add": "!ёж", "remove": "!убрать" } }));
    let mut m = message(Platform::Kick, "mod", &["moderator"], vec![text("!еЖ x "), kick_emote()]);
    assert!(r.cmds.handle(&mut m));
}

#[tokio::test]
async fn denied_commands_are_still_marked_as_commands() {
    let _g = lang(Lang::Ru).await;
    let r = rig(json!({}));
    let mut m = message(Platform::Kick, "viewer", &[], vec![text("!замена x "), kick_emote()]);
    r.run(&mut m).await;
    assert!(m.cmd);
    assert_eq!(r.log().len(), 1);
    assert_eq!(r.sink.applied.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn rate_limit_is_ten_a_minute_per_author_and_warns_once() {
    let _g = lang(Lang::Ru).await;
    let r = rig(json!({}));
    for i in 0..13 {
        let mut m = message(Platform::Kick, "mod", &["moderator"], vec![text(&format!("!убрать слово{i}"))]);
        r.run(&mut m).await;
    }
    let log = r.log();
    // Ten answered ("not found"), then one warning, then silence.
    assert_eq!(log.len(), 11);
    assert!(log[..10].iter().all(|l| l.text.contains("не найдена")));
    assert_eq!(log[10].text, "@mod: слишком много команд — не больше 10 в минуту");
    assert!(!log[10].ok);
    // Another author is not affected, nor is the same name on another platform.
    let other = message(Platform::Kick, "other", &["moderator"], vec![text("!убрать x")]);
    assert!(r.say_as(other).await.text.contains("не найдена"));
    let yt = message(Platform::Youtube, "mod", &["moderator"], vec![text("!убрать x")]);
    assert!(r.say_as(yt).await.text.contains("не найдена"));
    // After a minute the budget is back, and so is the warning.
    r.clock.advance(60_000);
    for i in 0..10 {
        let mut m = message(Platform::Kick, "mod", &["moderator"], vec![text(&format!("!убрать z{i}"))]);
        r.run(&mut m).await;
    }
    let before = r.log().len();
    let mut m = message(Platform::Kick, "mod", &["moderator"], vec![text("!убрать q")]);
    r.run(&mut m).await;
    assert_eq!(r.log().len(), before + 1);
    assert!(r.log().last().unwrap().text.contains("слишком много"));
}

#[tokio::test]
async fn a_refused_person_is_written_down_once_in_ten_minutes() {
    let _g = lang(Lang::Ru).await;
    let r = rig(json!({}));
    let refused = async |name: &str| {
        let mut m = message(Platform::Kick, name, &[], vec![text("!убрать x")]);
        r.run(&mut m).await;
        assert!(m.cmd);
        r.log().iter().filter(|l| l.text.contains("нет прав")).count()
    };
    for _ in 0..30 {
        assert_eq!(refused("viewer").await, 1);
    }
    assert_eq!(refused("another").await, 2);
    r.clock.advance(9 * 60_000);
    assert_eq!(refused("viewer").await, 2);
    r.clock.advance(60_000);
    assert_eq!(refused("viewer").await, 3);
    assert_eq!(r.log().len(), 3, "and nothing about too many commands");
}

fn lookup_with_emotes() -> Lookup {
    let mut l = Lookup::default();
    l.loaded.push(EmoteImage { name: "Pog".into(), url: "https://cdn.7tv.app/emote/CH/2x.webp".into() });
    l.by_id.insert(ULID.into(), emote7(ULID, "Catjam"));
    l.by_id.insert(HEX.into(), emote7(HEX, "Hexy"));
    l.by_name.insert("Gigachad".into(), emote7("01GIGA0000000000000000000A", "Gigachad"));
    l
}

#[tokio::test]
async fn emote_resolution() {
    let _g = lang(Lang::Ru).await;
    let r = rig_with(json!({}), lookup_with_emotes());
    let said = |text_: String| vec![text(&text_)];

    // A 7TV link and a bare id (in the wrong case).
    let e = r.say(Platform::Kick, said(format!("!замена кот https://7tv.app/emotes/{ULID}"))).await;
    assert_eq!(e.text, "@mod добавил замену «кот» (все вариации регистра) → Catjam (7TV)");
    let img = &r.find("кот")[0]["image"];
    let want = json!({ "url": format!("https://cdn.7tv.app/emote/{ULID}/2x.webp"), "name": "Catjam", "source": "7tv", "id": ULID });
    assert_eq!(*img, want);
    let e = r.say(Platform::Kick, said(format!("!замена пёс {}", ULID.to_lowercase()))).await;
    assert!(e.ok && e.text.ends_with("Catjam (7TV)"), "{e:?}");
    // A link in angle brackets with trailing punctuation.
    let e = r.say(Platform::Kick, said(format!("!замена кошка <7tv.app/emotes/{HEX}>."))).await;
    assert!(e.ok && e.text.ends_with("Hexy (7TV)"), "{e:?}");
    assert_eq!(r.lookups(), [format!("id:{ULID}"), format!("id:{ULID}"), format!("id:{HEX}")]);

    // A name: the loaded sets first, then 7TV.
    let e = r.say(Platform::Kick, said("!замена хайп Pog".into())).await;
    assert!(e.ok && e.text.ends_with("Pog (смайл канала)"), "{e:?}");
    assert_eq!(r.find("хайп")[0]["image"]["source"], "emote");
    let e = r.say(Platform::Kick, said("!замена чад Gigachad".into())).await;
    assert!(e.ok && e.text.ends_with("Gigachad (7TV)"), "{e:?}");
    assert_eq!(
        r.lookups()[3..],
        ["loaded:Pog".to_string(), "loaded:Gigachad".to_string(), "name:Gigachad".to_string()]
    );

    // Not found by name.
    let e = r.say(Platform::Kick, said("!замена х НетТакого".into())).await;
    assert_eq!((e.ok, e.text.as_str()), (false, "@mod: смайл «НетТакого» не найден"));
    // A 7TV id that does not exist, and a link that cannot be parsed.
    let e = r.say(Platform::Kick, said("!замена х 01F0000000000000000000000B".into())).await;
    assert_eq!(e.text, "@mod: смайл не найден на 7TV");
    let e = r.say(Platform::Kick, said("!замена х https://7tv.app/users/x".into())).await;
    assert_eq!(e.text, "@mod: не удалось разобрать ссылку 7TV — нужна вида 7tv.app/emotes/…");
    // Links to anything else are refused without a lookup. (A minute later: the rate limit is per author.)
    r.clock.advance(60_000);
    let before = r.lookups().len();
    for link in ["https://example.com/a.png", "http://x.y", "www.example.com", "(https://example.com/a)."] {
        let e = r.say(Platform::Kick, said(format!("!замена х {link}"))).await;
        assert_eq!(e.text, "@mod: нужна ссылка на смайл 7TV (7tv.app/emotes/…), ID или имя смайла", "{link}");
    }
    assert_eq!(r.lookups().len(), before);
}

#[tokio::test]
async fn an_id_that_is_also_a_local_emote_name() {
    let _g = lang(Lang::Ru).await;
    let mut l = Lookup::default();
    l.loaded.push(EmoteImage { name: ULID.into(), url: "https://cdn.7tv.app/emote/CH/2x.webp".into() });
    let r = rig_with(json!({}), l);
    let e = r.say(Platform::Kick, vec![text(&format!("!замена х {ULID}"))]).await;
    assert!(e.ok && e.text.ends_with("(смайл канала)"), "7TV has no such id, the channel does: {e:?}");
}

#[tokio::test]
async fn unreachable_7tv_reports_the_lookup_message() {
    let _g = lang(Lang::Ru).await;
    let mut l = lookup_with_emotes();
    l.unreachable = true;
    let r = rig_with(json!({}), l);
    let e = r.say(Platform::Kick, vec![text("!замена х Gigachad")]).await;
    assert_eq!(e.text, "@mod: 7TV не отвечает — попробуйте ещё раз", "a network error is not 'not found'");
    let e = r.say(Platform::Kick, vec![text(&format!("!замена х {ULID}"))]).await;
    assert_eq!(e.text, "@mod: 7TV не отвечает — попробуйте ещё раз");
    assert!(r.rules().is_empty());
}

#[tokio::test]
async fn filters_changed_during_the_lookup_are_not_lost() {
    let _g = lang(Lang::Ru).await;
    struct Slow(Arc<Sink>);
    impl EmoteLookup for Slow {
        fn find_loaded(&self, _: &str) -> Option<EmoteImage> {
            None
        }
        fn seventv_by_id<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<SevenTvEmote, LookupError>> {
            Box::pin(async move {
                // A panel edit lands while 7TV is being asked.
                let mut f = (*self.0.filters()).clone();
                f["rules"] = json!([rule("panel", "из панели", true)]);
                self.0.apply_filters(sanitize_at(&f, NOW));
                Ok(emote7(id, "Late"))
            })
        }
        fn seventv_by_name<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<SevenTvEmote, LookupError>> {
            Box::pin(async { Err(LookupError { message: "x".into(), not_found: true }) })
        }
    }
    let sink = Sink::new(&json!({}));
    let cmds = Commands::new(
        Arc::new(Slow(sink.clone())),
        sink.clone(),
        ManualClock::new(NOW),
        tokio::runtime::Handle::current(),
    );
    let mut m = message(Platform::Kick, "mod", &["moderator"], vec![text(&format!("!замена кот {ULID}"))]);
    cmds.handle_task(&mut m).unwrap().await.unwrap();
    let rules = sink.filters()["rules"].clone();
    let names: Vec<&str> = rules.as_array().unwrap().iter().map(|r| r["pattern"].as_str().unwrap()).collect();
    assert_eq!(names, ["из панели", "кот"]);
}

#[tokio::test]
async fn english_texts_and_flags() {
    let _g = lang(Lang::En).await;
    let r = rig_with(json!({}), lookup_with_emotes());
    let e = r.say(Platform::Twitch, vec![text("!замена Cat Pog")]).await;
    assert_eq!(e.text, "@mod added the replacement “Cat” (every letter case) → Pog (channel emote)");
    // The English flag words work in the English interface, the Russian ones always do.
    let e = r.say(Platform::Twitch, vec![text("!замена exact Cat Pog")]).await;
    assert_eq!(e.text, "@mod updated the replacement “Cat” (exactly as written) → Pog (channel emote)");
    assert_eq!(r.find("Cat")[0]["anyCase"], false);
    let e = r.say(Platform::Twitch, vec![text("!замена точно Dog Pog")]).await;
    assert!(e.text.contains("exactly as written"), "{e:?}");
    let e = r.say(Platform::Twitch, vec![text("!замена")]).await;
    assert_eq!(e.text, "@mod: usage: !замена [exact] word emote (7TV link, ID or emote name)");
    let e = r.say(Platform::Twitch, vec![text("!убрать nothing")]).await;
    assert_eq!(e.text, "@mod: replacement “nothing” not found");
    let e = r.say(Platform::Twitch, vec![text("!убрать exact Cat")]).await;
    assert_eq!(e.text, "@mod removed the replacement “Cat”");
    let e = r.say_as(message(Platform::Twitch, "viewer", &[], vec![text("!убрать x")])).await;
    assert_eq!(e.text, "@viewer: no permission for !убрать (moderators and streamer only)");
    let e = r.say(Platform::Twitch, vec![text("!замена x Unknown")]).await;
    assert_eq!(e.text, "@mod: emote “Unknown” not found");
    let rules: Vec<Value> = (0..2).map(|i| rule(&format!("x{i}"), "dup", i == 0)).collect();
    let r = rig(json!({ "rules": rules }));
    let e = r.say(Platform::Twitch, vec![text("!убрать dup")]).await;
    assert_eq!(e.text, "@mod removed the replacement “dup” (2 rules)");
}

#[tokio::test]
async fn new_rules_are_sanitized_like_any_others() {
    let _g = lang(Lang::Ru).await;
    let r = rig(json!({}));
    let insecure = Part::emote("KEKW", "http://insecure.example/a.png");
    let e = r.say(Platform::Kick, vec![text("!замена  Ёж\u{a0}  Ёж  "), insecure]).await;
    // The emote's address is not https, so nothing usable comes out of it, and the name is no known emote.
    assert!(!e.ok, "{e:?}");
    assert!(r.rules().is_empty());
    let e = r.say(Platform::Kick, vec![text("!замена  Ёж\u{a0}  Ёж  "), kick_emote()]).await;
    assert!(e.ok, "{e:?}");
    assert_eq!(r.rules()[0]["pattern"], "Ёж Ёж");
    assert_eq!(r.rules()[0]["kind"], "phrase");
}

/// Never answers: a 7TV that hangs.
struct Hanging;

impl EmoteLookup for Hanging {
    fn find_loaded(&self, _: &str) -> Option<EmoteImage> {
        None
    }
    fn seventv_by_id<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<SevenTvEmote, LookupError>> {
        Box::pin(std::future::pending())
    }
    fn seventv_by_name<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<SevenTvEmote, LookupError>> {
        Box::pin(std::future::pending())
    }
}

#[tokio::test]
async fn stop_aborts_commands_in_progress_and_runs_no_new_ones() {
    let _g = lang(Lang::Ru).await;
    let sink = Sink::new(&json!({}));
    let cmds = Commands::new(Arc::new(Hanging), sink.clone(), ManualClock::new(NOW), tokio::runtime::Handle::current());
    let mut m = message(Platform::Kick, "mod", &["moderator"], vec![text(&format!("!замена кот {ULID}"))]);
    let task = cmds.handle_task(&mut m).expect("a command");
    tokio::task::yield_now().await;
    assert!(!task.is_finished(), "waiting for the lookup");
    cmds.stop();
    assert!(task.await.unwrap_err().is_cancelled());

    let mut again = message(Platform::Kick, "mod", &["moderator"], vec![text("!убрать кот")]);
    assert!(cmds.handle_task(&mut again).is_none());
    assert!(again.cmd, "still recognized and marked after stop");
    let mut third = message(Platform::Kick, "mod", &["moderator"], vec![text("!убрать кот")]);
    assert!(cmds.handle(&mut third) && third.cmd);
    tokio::task::yield_now().await;
    assert!(sink.log.lock().unwrap().is_empty() && sink.applied.load(Ordering::SeqCst) == 0);
}

#[tokio::test]
async fn dropping_commands_aborts_the_tasks() {
    let _g = lang(Lang::Ru).await;
    let sink = Sink::new(&json!({}));
    let cmds = Commands::new(Arc::new(Hanging), sink.clone(), ManualClock::new(NOW), tokio::runtime::Handle::current());
    let mut m = message(Platform::Kick, "mod", &["moderator"], vec![text(&format!("!замена кот {ULID}"))]);
    let task = cmds.handle_task(&mut m).expect("a command");
    drop(cmds);
    assert!(task.await.unwrap_err().is_cancelled());
}

/// Hands out valid filters once, then something that is not a filters document at all.
struct Flaky {
    calls: AtomicUsize,
    applied: Mutex<Vec<Value>>,
    log: Mutex<Vec<String>>,
}

impl RulesSink for Flaky {
    fn filters(&self) -> Arc<Value> {
        if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
            Arc::new(sanitize_at(&json!({}), NOW))
        } else {
            Arc::new(json!("not filters"))
        }
    }
    fn apply_filters(&self, filters: Value) {
        self.applied.lock().unwrap().push(filters);
    }
    fn journal(&self, _: Platform, _: &str, _: bool, text: &str) {
        self.log.lock().unwrap().push(text.into());
    }
    fn own_channels(&self) -> Vec<String> {
        vec![OWN.into()]
    }
}

#[tokio::test]
async fn a_sink_with_broken_filters_does_not_panic_the_command() {
    let _g = lang(Lang::Ru).await;
    let sink = Arc::new(Flaky { calls: AtomicUsize::new(0), applied: Mutex::default(), log: Mutex::default() });
    let cmds = Commands::new(
        Arc::new(Lookup::default()),
        sink.clone(),
        ManualClock::new(NOW),
        tokio::runtime::Handle::current(),
    );
    let mut m = message(Platform::Kick, "mod", &["moderator"], vec![text("!замена кот "), kick_emote()]);
    cmds.handle_task(&mut m).expect("a command").await.expect("no panic");
    let applied = sink.applied.lock().unwrap();
    assert_eq!(applied.len(), 1);
    assert_eq!(applied[0]["rules"][0]["pattern"], "кот");
    assert_eq!(applied[0]["commands"]["add"], "!замена", "a complete document is published");
}

#[tokio::test]
async fn commands_are_understood_in_every_language() {
    let _g = lang(Lang::Ru).await;
    let r = rig(json!({}));
    // English and Ukrainian names and flags work while the interface is Russian.
    assert!(r.say(Platform::Youtube, vec![text("!replace hello "), kick_emote()]).await.ok);
    assert!(r.say(Platform::Youtube, vec![text("!заміна exact Привіт "), kick_emote()]).await.ok);
    assert_eq!(r.find("hello").len(), 1);
    assert_eq!(r.find("Привіт")[0]["anyCase"], false);
    assert!(r.say(Platform::Kick, vec![text("!remove hello")]).await.ok);
    assert!(r.say(Platform::Kick, vec![text("!прибрати Привіт")]).await.ok);
    assert!(r.rules().is_empty());
    // A command of another language cannot be made a word to replace.
    assert!(!r.say(Platform::Twitch, vec![text("!замена !remove "), kick_emote()]).await.ok);

    // A renamed command answers to its new name only; the other one keeps all its languages.
    let r = rig(json!({ "commands": { "enabled": true, "add": "!remove", "remove": "!убрать", "who": "mods" } }));
    assert!(r.say(Platform::Twitch, vec![text("!remove кот "), kick_emote()]).await.ok);
    assert_eq!(r.find("кот").len(), 1);
    let mut m = message(Platform::Twitch, "mod", &["moderator"], vec![text("!replace пёс "), kick_emote()]);
    assert!(r.cmds.handle_task(&mut m).is_none() && !m.cmd, "the renamed command has no other names");
    assert!(r.say(Platform::Twitch, vec![text("!прибрати кот")]).await.ok);
    assert!(r.rules().is_empty());
}
