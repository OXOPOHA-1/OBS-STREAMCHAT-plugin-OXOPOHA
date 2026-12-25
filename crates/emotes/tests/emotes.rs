mod common;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::*;
use streamchat_core::Part;
use streamchat_core::clock::ManualClock;
use streamchat_core::i18n::{self, Lang};
use streamchat_core::services::{EmoteBook, Prefetch};
use streamchat_emotes::{EmoteFiles, Emotes, register_locales};
use tempfile::TempDir;
use tokio::runtime::Handle;

const START_MS: u64 = 1_800_000_000_000;
const SET_A: &str = "01AAAAAAAAAAAAAAAAAAAAAAAA";
const SET_B: &str = "01BBBBBBBBBBBBBBBBBBBBBBBB";
const SET_C: &str = "01CCCCCCCCCCCCCCCCCCCCCCCC";
const USER: &str = "01UUUUUUUUUUUUUUUUUUUUUUUU";

struct World {
    emotes: Arc<Emotes>,
    http: Arc<FakeHttp>,
    clock: Arc<ManualClock>,
    dir: TempDir,
}

fn temp_dir() -> TempDir {
    // A Cyrillic folder name: user names on the primary platform are often Cyrillic.
    tempfile::Builder::new().prefix("эмоуты-").tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap()
}

fn world() -> World {
    world_in(temp_dir(), FakeHttp::new())
}

fn world_in(dir: TempDir, http: Arc<FakeHttp>) -> World {
    let clock = ManualClock::new(START_MS);
    let emotes = Emotes::new(http.clone(), EmoteFiles::in_data_dir(dir.path()), Handle::current(), clock.clone());
    World { emotes, http, clock, dir }
}

impl World {
    /// Lets `secs` seconds pass, a minute at a time so that every tick sees the clock move.
    async fn pass(&self, secs: u64) {
        let mut left = secs;
        while left > 0 {
            let step = left.min(60);
            left -= step;
            self.clock.advance(step * 1000 + 1);
            tokio::time::sleep(Duration::from_millis(step * 1000 + 1)).await;
            self.emotes.wait_idle().await;
        }
    }

    async fn idle(&self) {
        self.emotes.wait_idle().await;
    }

    fn sets_dir(&self) -> std::path::PathBuf {
        self.dir.path().join("emotes")
    }
}

fn text(s: &str) -> Vec<Part> {
    vec![Part::text(s)]
}

/// Parts as short strings: `t:…` for text, `e:name=url` for emotes.
fn show(parts: &[Part]) -> Vec<String> {
    parts
        .iter()
        .map(|p| match p {
            Part::Text { v } => format!("t:{v}"),
            Part::Emote(e) => format!("e:{}={}", e.name, e.url),
        })
        .collect()
}

fn serve_globals(http: &FakeHttp) {
    http.route(FFZ_GLOBAL, ffz(&[("FfzOnly", "f1"), ("Dup", "f2")]));
    http.route(BTTV_GLOBAL, bttv_global(&[("BttvOnly", "b1"), ("Dup", "b2")]));
    http.route(STV_GLOBAL, stv_set(&[("StvOnly", "s1"), ("Dup", "s2")]));
}

fn write(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
}

#[tokio::test(start_paused = true)]
async fn global_sets_merge_with_7tv_over_betterttv_over_frankerfacez() {
    let w = world();
    serve_globals(&w.http);
    w.emotes.ensure_global().wait().await;
    let out = w.emotes.apply(text("FfzOnly BttvOnly StvOnly Dup"), None);
    assert_eq!(
        show(&out),
        [
            format!("e:FfzOnly={}", ffz_url("f1")),
            "t: ".into(),
            format!("e:BttvOnly={}", bttv_url("b1")),
            "t: ".into(),
            format!("e:StvOnly={}", stv_url("s1")),
            "t: ".into(),
            format!("e:Dup={}", stv_url("s2")),
        ]
    );
    assert_eq!(w.emotes.global_len(), 4);
    assert!(w.emotes.has_emotes());
}

#[tokio::test(start_paused = true)]
async fn precedence_is_channel_then_linked_set_then_global() {
    let w = world();
    w.http.route(STV_GLOBAL, stv_set(&[("Dup", "g"), ("GlobalOnly", "g2")]));
    w.http.route(&twitch_stv("100"), stv_user(&[("Dup", "c"), ("ChanOnly", "c2")]));
    w.http.route(&set_url(SET_A), stv_set(&[("Dup", "l"), ("LinkOnly", "l2")]));
    w.http.route(&twitch_ffz("100"), Reply::Status(404));
    w.http.route(&twitch_bttv("100"), Reply::Status(404));
    w.http.route(FFZ_GLOBAL, Reply::Status(404));
    w.http.route(BTTV_GLOBAL, Reply::Status(404));
    assert_eq!(w.emotes.configure(SET_A, true), None);
    let key = w.emotes.load_twitch_channel("100");
    assert_eq!(key, "twitch:100");
    w.idle().await;

    let url_of = |channel: Option<&str>| {
        let parts = w.emotes.apply(text("Dup"), channel);
        show(&parts).remove(0)
    };
    assert_eq!(url_of(Some("twitch:100")), format!("e:Dup={}", stv_url("c")));
    // Before the room is known (or on a platform without channel sets) the linked set wins.
    assert_eq!(url_of(None), format!("e:Dup={}", stv_url("l")));
    assert_eq!(url_of(Some("twitch:999")), format!("e:Dup={}", stv_url("l")));
    // Without a linked set the global one answers.
    w.emotes.configure("", true);
    assert_eq!(url_of(None), format!("e:Dup={}", stv_url("g")));
    assert_eq!(
        show(&w.emotes.apply(text("ChanOnly LinkOnly"), Some("twitch:100")))[0],
        format!("e:ChanOnly={}", stv_url("c2"))
    );
}

#[tokio::test(start_paused = true)]
async fn twitch_channel_merges_the_three_providers_and_both_bttv_lists() {
    let w = world();
    w.http.route(&twitch_ffz("7"), ffz(&[("Ffz", "f"), ("Same", "f")]));
    w.http.route(&twitch_bttv("7"), bttv_channel(&[("Own", "o")], &[("Shared", "s"), ("Same", "b")]));
    w.http.route(&twitch_stv("7"), stv_user(&[("Same", "v")]));
    w.emotes.load_twitch_channel("7");
    w.idle().await;
    let find = |n: &str| w.emotes.find(n).map(|e| e.url);
    assert_eq!(find("Ffz"), Some(ffz_url("f")));
    assert_eq!(find("Own"), Some(bttv_url("o")));
    assert_eq!(find("Shared"), Some(bttv_url("s")));
    assert_eq!(find("Same"), Some(stv_url("v")));
    assert_eq!(find("Missing"), None);
    assert_eq!(find(""), None);
}

#[tokio::test(start_paused = true)]
async fn words_are_replaced_only_when_the_whole_word_matches() {
    let w = world();
    w.http.route(STV_GLOBAL, stv_set(&[("Kappa", "k"), ("КаппаРу", "r"), ("D:", "d")]));
    w.http.route(FFZ_GLOBAL, Reply::Status(404));
    w.http.route(BTTV_GLOBAL, Reply::Status(404));
    w.emotes.ensure_global().wait().await;
    let k = |s: &str| format!("e:Kappa={}", stv_url(s));
    let apply = |s: &str| show(&w.emotes.apply(text(s), None));

    assert_eq!(apply("Kappa"), [k("k")]);
    assert_eq!(apply("hi Kappa there"), ["t:hi ".to_string(), k("k"), "t: there".to_string()]);
    // Neighbouring punctuation, case and emoji make it a different word.
    for plain in ["Kappa!", "(Kappa)", "kappa", "KAPPA", "Kappa,", "Kappa🎉", "🎉Kappa", "xKappa", "Kappa:"] {
        assert_eq!(apply(plain), [format!("t:{plain}")], "{plain}");
    }
    // An emoji separated by a space does not matter.
    assert_eq!(apply("🎉 Kappa 🎉"), ["t:🎉 ".to_string(), k("k"), "t: 🎉".to_string()]);
    // Cyrillic codes work and are case-sensitive.
    assert_eq!(apply("привет КаппаРу"), ["t:привет ".to_string(), format!("e:КаппаРу={}", stv_url("r"))]);
    assert_eq!(apply("каппару"), ["t:каппару"]);
    // Codes that contain punctuation match as a whole word.
    assert_eq!(apply("D:"), [format!("e:D:={}", stv_url("d"))]);
    // Any run of whitespace separates words and is kept as written, no-break space included.
    assert_eq!(apply("Kappa\u{a0}Kappa"), [k("k"), "t:\u{a0}".to_string(), k("k")]);
    assert_eq!(apply("a\t\tKappa\n"), ["t:a\t\t".to_string(), k("k"), "t:\n".to_string()]);
    assert_eq!(apply("Kappa Kappa"), [k("k"), "t: ".to_string(), k("k")]);
    assert!(apply("").is_empty());
}

#[tokio::test(start_paused = true)]
async fn existing_emote_parts_and_unrelated_text_pass_through() {
    let w = world();
    w.http.route(STV_GLOBAL, stv_set(&[("Kappa", "k")]));
    w.emotes.ensure_global().wait().await;
    let native = Part::emote("Kappa", "https://static-cdn.jtvnw.net/emoticons/v2/25/default/dark/2.0");
    let out = w.emotes.apply(vec![Part::text("a "), native.clone(), Part::text(" Kappa b")], None);
    assert_eq!(out[1], native, "a native emote is never touched");
    assert_eq!(show(&out).len(), 5);
    // No set at all: the very same parts come back.
    let empty = world();
    let parts = vec![Part::text("Kappa"), native];
    assert_eq!(empty.emotes.apply(parts.clone(), Some("kick:1")), parts);
}

#[tokio::test(start_paused = true)]
async fn youtube_uses_the_linked_set_and_the_first_kick_channel_but_never_the_global_set() {
    let w = world();
    w.http.route(STV_GLOBAL, stv_set(&[("EZ", "g")]));
    w.http.route(&set_url(SET_A), stv_set(&[("Linked", "l")]));
    w.http.route(&kick_stv("1"), Reply::Status(404));
    w.http.route(&kick_stv("2"), stv_user(&[("KickTwo", "k2")]));
    w.http.route(&kick_stv("3"), stv_user(&[("KickThree", "k3")]));
    w.emotes.configure(SET_A, true);
    for id in ["1", "2", "3", "2"] {
        assert_eq!(w.emotes.load_kick_channel(id), format!("kick:{id}"));
    }
    w.idle().await;
    let yt = |s: &str| show(&w.emotes.apply_youtube(text(s)));

    // Channel 1 has nothing, 2 is the first with emotes; 3 is ignored while 2 is watched.
    assert_eq!(
        yt("EZ Linked KickTwo KickThree"),
        [
            "t:EZ ".to_string(),
            format!("e:Linked={}", stv_url("l")),
            "t: ".into(),
            format!("e:KickTwo={}", stv_url("k2")),
            "t: KickThree".into()
        ]
    );
    // Watching channel 2 again does not move it behind 3 (order of first appearance).
    w.emotes.drop_kick_channel("2");
    assert_eq!(yt("KickTwo KickThree"), ["t:KickTwo ".to_string(), format!("e:KickThree={}", stv_url("k3"))]);
    // The same word still works on Kick itself, where the global set applies.
    assert_eq!(show(&w.emotes.apply(text("EZ"), Some("kick:3"))), [format!("e:EZ={}", stv_url("g"))]);
    // "7TV in YouTube chat" off: nothing is replaced.
    w.emotes.configure(SET_A, false);
    assert_eq!(yt("Linked KickThree"), ["t:Linked KickThree"]);
}

#[tokio::test(start_paused = true)]
async fn learned_youtube_shortcodes_are_applied_and_survive_a_restart() {
    let dir = temp_dir();
    let url = "https://yt3.ggpht.com/abc=w48-h48";
    let w = world_in(dir, FakeHttp::new());
    w.emotes.learn_youtube(":eyes-purple-crying:", url);
    w.emotes.learn_youtube(":привет_мир:", "https://yt3.ggpht.com/x");
    w.emotes.learn_youtube(":привет_мир:", "https://yt3.ggpht.com/x");
    w.emotes.learn_youtube("", url);
    let apply = |e: &Emotes, s: &str| show(&e.apply_youtube_shortcodes(text(s)));

    assert_eq!(
        apply(&w.emotes, "a :eyes-purple-crying: b"),
        ["t:a ".to_string(), format!("e::eyes-purple-crying:={url}"), "t: b".into()]
    );
    assert_eq!(
        apply(&w.emotes, ":привет_мир::eyes-purple-crying:"),
        ["e::привет_мир:=https://yt3.ggpht.com/x".to_string(), format!("e::eyes-purple-crying:={url}")]
    );
    // Unknown codes, lone colons and a time like 12:30:45 stay text.
    assert_eq!(
        apply(&w.emotes, "12:30:45 :unknown: : :: ::eyes-purple-crying:"),
        ["t:12:30:45 :unknown: : :: :".to_string(), format!("e::eyes-purple-crying:={url}")]
    );

    // Saved on the 30 s timer, and again whenever flushed.
    w.pass(30).await;
    let file = w.dir.path().join("youtube-emoji.json");
    assert!(file.exists());
    w.emotes.learn_youtube(":late:", "https://yt3.ggpht.com/late");
    w.emotes.flush().await;

    let again = world_in(w.dir, FakeHttp::new());
    assert_eq!(apply(&again.emotes, ":late:"), ["e::late:=https://yt3.ggpht.com/late"]);
    assert_eq!(apply(&again.emotes, ":eyes-purple-crying:"), [format!("e::eyes-purple-crying:={url}")]);
}

#[tokio::test(start_paused = true)]
async fn lists_on_disk_are_used_at_start_and_replaced_when_the_network_returns() {
    let dir = temp_dir();
    let sets = dir.path().join("emotes");
    write(
        &sets.join("global__stv.json"),
        r#"{"OldGlobal":"https://cdn.7tv.app/emote/og/2x.webp","Bad":"http://insecure/x","Num":5}"#,
    );
    write(&sets.join("twitch_100__bttv.json"), r#"{"OldBttv":"https://cdn.betterttv.net/emote/ob/2x"}"#);
    write(&sets.join("twitch_100__stv.json"), "this is not json");
    let http = FakeHttp::new(); // every request fails: no connection
    let w = world_in(dir, http);

    // Global: from disk at once, without any request.
    assert_eq!(
        show(&w.emotes.apply(text("OldGlobal Bad"), None)),
        [format!("e:OldGlobal={}", stv_url("og")), "t: Bad".into()]
    );
    assert_eq!(w.http.total(), 0);

    w.emotes.load_twitch_channel("100");
    w.idle().await;
    // The channel list from disk works though nothing could be downloaded.
    assert_eq!(show(&w.emotes.apply(text("OldBttv"), Some("twitch:100"))), [format!("e:OldBttv={}", bttv_url("ob"))]);
    assert_eq!(w.emotes.global_len(), 1);

    // The network is back: the next minute tick refreshes everything and rewrites the files.
    serve_globals(&w.http);
    w.http.route(&twitch_ffz("100"), ffz(&[("NewFfz", "nf")]));
    w.http.route(&twitch_bttv("100"), bttv_channel(&[("NewBttv", "nb")], &[]));
    w.http.route(&twitch_stv("100"), stv_user(&[("NewStv", "ns")]));
    w.pass(60).await;
    let on_twitch = |s: &str| show(&w.emotes.apply(text(s), Some("twitch:100")));
    assert_eq!(on_twitch("OldBttv NewBttv NewFfz NewStv").iter().filter(|p| p.starts_with("e:")).count(), 3);
    assert!(on_twitch("OldBttv")[0].starts_with("t:"), "the stale list is replaced, not merged");
    assert_eq!(w.emotes.global_len(), 4);
    assert!(show(&w.emotes.apply(text("OldGlobal"), None))[0].starts_with("t:"));
    let rewritten = std::fs::read_to_string(sets.join("twitch_100__bttv.json")).unwrap();
    assert_eq!(rewritten, format!(r#"{{"NewBttv":"{}"}}"#, bttv_url("nb")));
    assert!(sets.join("twitch_100__stv.json").exists());
}

#[tokio::test(start_paused = true)]
async fn a_404_means_no_emotes_and_deletes_the_cached_copy() {
    let dir = temp_dir();
    let kick_file = dir.path().join("emotes").join("kick_42__stv.json");
    write(&kick_file, r#"{"Gone":"https://cdn.7tv.app/emote/g/2x.webp"}"#);
    let http = FakeHttp::new();
    http.route(&kick_stv("42"), Reply::Status(404));
    http.route(STV_GLOBAL, stv_set(&[]));
    http.route(FFZ_GLOBAL, Reply::Status(404));
    http.route(BTTV_GLOBAL, Reply::Status(404));
    let w = world_in(dir, http);
    w.emotes.load_kick_channel("42");
    w.idle().await;
    assert!(!kick_file.exists());
    assert_eq!(w.emotes.find("Gone"), None);
    assert_eq!(w.http.count(&kick_stv("42")), 1);
    // Not a failure: nobody asks again for minutes, and the global load is complete too.
    w.pass(5 * 60).await;
    assert_eq!(w.http.count(&kick_stv("42")), 1);
    assert_eq!(w.http.count(STV_GLOBAL), 1);
}

#[tokio::test(start_paused = true)]
async fn failures_keep_old_data_and_retry_every_minute() {
    let w = world();
    w.http.route(&twitch_ffz("5"), ffz(&[("FfzEmote", "f")]));
    w.http.route(&twitch_bttv("5"), Reply::Status(503));
    w.http.route(&twitch_stv("5"), Reply::Fail);
    w.http.route(STV_GLOBAL, Reply::Status(500));
    w.emotes.load_twitch_channel("5");
    w.idle().await;
    // What did arrive is usable right away.
    assert!(w.emotes.find("FfzEmote").is_some());
    assert_eq!(w.http.count(&twitch_bttv("5")), 1);
    assert_eq!(w.http.count(&twitch_ffz("5")), 1);

    w.pass(60).await;
    assert_eq!(w.http.count(&twitch_bttv("5")), 2);
    assert_eq!(w.http.count(&twitch_stv("5")), 2);
    // Providers that answered are not asked again until the set is complete.
    assert_eq!(w.http.count(&twitch_ffz("5")), 1);

    w.http.route(&twitch_bttv("5"), bttv_channel(&[("BttvEmote", "b")], &[]));
    w.http.route(&twitch_stv("5"), stv_user(&[("StvEmote", "s")]));
    w.pass(60).await;
    assert_eq!(w.http.count(&twitch_bttv("5")), 3);
    assert!(w.emotes.find("BttvEmote").is_some() && w.emotes.find("StvEmote").is_some());
    w.pass(120).await;
    assert_eq!(w.http.count(&twitch_bttv("5")), 3, "complete: no more retries");
    // The global set kept failing and is retried each minute, at least half a minute apart.
    assert!(w.http.count(STV_GLOBAL) >= 4);
}

#[tokio::test(start_paused = true)]
async fn a_failed_refresh_keeps_the_previous_set() {
    let w = world();
    w.http.route(&kick_stv("9"), stv_user(&[("Keep", "k")]));
    w.emotes.load_kick_channel("9");
    w.idle().await;
    w.http.route(&kick_stv("9"), Reply::Status(500));
    w.pass(11 * 60).await;
    assert!(w.http.count(&kick_stv("9")) >= 2);
    assert!(w.emotes.find("Keep").is_some());
}

#[tokio::test(start_paused = true)]
async fn sets_refresh_every_ten_minutes_until_unused_for_an_hour() {
    let w = world();
    w.http.route(&twitch_stv("1"), stv_user(&[("A", "a")]));
    w.http.route(&twitch_ffz("1"), Reply::Status(404));
    w.http.route(&twitch_bttv("1"), Reply::Status(404));
    w.emotes.load_twitch_channel("1");
    w.idle().await;
    let hits = || w.http.count(&twitch_stv("1"));
    assert_eq!(hits(), 1);
    w.pass(5 * 60).await;
    assert_eq!(hits(), 1);
    w.http.route(&twitch_stv("1"), stv_user(&[("A", "a"), ("Fresh", "f")]));
    w.pass(6 * 60).await;
    assert_eq!(hits(), 2);
    assert!(w.emotes.find("Fresh").is_some(), "new emotes appear without a restart");

    // Using the set (a message arrives) keeps it alive.
    w.pass(50 * 60).await;
    let _ = w.emotes.apply(text("A"), Some("twitch:1"));
    let busy = hits();
    w.pass(30 * 60).await;
    assert!(hits() > busy);
    // Nobody asks for it any more: it stops refreshing after an hour.
    w.pass(70 * 60).await;
    let idle = hits();
    w.pass(60 * 60).await;
    assert_eq!(hits(), idle);
}

#[tokio::test(start_paused = true)]
async fn global_sets_are_loaded_hourly_and_attempts_are_throttled() {
    let w = world();
    serve_globals(&w.http);
    w.emotes.ensure_global().wait().await;
    w.emotes.ensure_global().wait().await;
    assert_eq!(w.http.count(STV_GLOBAL), 1);
    w.pass(30 * 60).await;
    assert_eq!(w.http.count(STV_GLOBAL), 1);
    w.pass(31 * 60).await;
    assert_eq!(w.http.count(STV_GLOBAL), 2);

    // While one load is running a second call joins it instead of starting another.
    let slow = world();
    slow.http.route(STV_GLOBAL, Reply::After(Duration::from_secs(5), Box::new(stv_set(&[("X", "x")]))));
    slow.http.route(FFZ_GLOBAL, Reply::Status(404));
    slow.http.route(BTTV_GLOBAL, Reply::Status(404));
    let (a, b) = (slow.emotes.ensure_global(), slow.emotes.ensure_global());
    a.wait().await;
    b.wait().await;
    assert_eq!(slow.http.count(STV_GLOBAL), 1);
    assert!(slow.emotes.find("X").is_some());
}

#[tokio::test(start_paused = true)]
async fn without_a_channel_nothing_is_refreshed() {
    let w = world();
    serve_globals(&w.http);
    w.emotes.set_in_use(false);
    w.pass(3 * 60 * 60).await;
    assert_eq!(w.http.total(), 0);
    // The first channel: at once, then hourly.
    w.emotes.set_in_use(true);
    w.idle().await;
    assert_eq!(w.http.count(STV_GLOBAL), 1);
    w.emotes.set_in_use(true);
    w.pass(61 * 60).await;
    assert_eq!(w.http.count(STV_GLOBAL), 2);
    // The last one is removed.
    w.emotes.set_in_use(false);
    let before = w.http.total();
    w.pass(3 * 60 * 60).await;
    assert_eq!(w.http.total(), before);
    assert!(w.emotes.global_len() > 0, "what is loaded stays");
}

#[tokio::test(start_paused = true)]
async fn the_linked_set_waits_for_the_first_channel() {
    let w = world();
    serve_globals(&w.http);
    w.http.route(&set_url(SET_A), stv_set(&[("Linked", "l1")]));
    w.emotes.set_in_use(false);
    w.emotes.configure(SET_A, true);
    w.pass(60 * 60).await;
    assert_eq!(w.http.total(), 0);
    w.emotes.set_in_use(true);
    w.idle().await;
    assert!(w.emotes.find("Linked").is_some());
}

#[tokio::test(start_paused = true)]
async fn learned_youtube_emoji_are_limited_and_the_oldest_go_first() {
    let w = world();
    for i in 0..5000 {
        w.emotes.learn_youtube(&format!(":_e{i}:"), "https://yt3.ggpht.com/x");
    }
    let known = |i: usize| w.emotes.find(&format!(":_e{i}:")).is_some();
    assert!(known(0));
    w.emotes.learn_youtube(":_e0:", "https://yt3.ggpht.com/y");
    assert!(known(0) && known(4999), "a changed picture needs no room");
    w.emotes.learn_youtube(":_e5000:", "https://yt3.ggpht.com/x");
    assert!(!known(0) && !known(249) && known(250) && known(5000));
    let parts = w.emotes.apply_youtube_shortcodes(text("a :_e4999: b"));
    assert_eq!(show(&parts), ["t:a ", "e::_e4999:=https://yt3.ggpht.com/x", "t: b"]);
}

#[tokio::test(start_paused = true)]
async fn the_linked_set_follows_the_settings() {
    let w = world();
    w.http.route(&set_url(SET_A), stv_set(&[("FromA", "a")]));
    w.http.route(&set_url(SET_B), stv_set(&[("FromB", "b")]));
    let link = |id: &str| format!(" https://7tv.app/emote-sets/{id} ");
    assert_eq!(w.emotes.configure(&link(SET_A), true), None);
    w.idle().await;
    assert_eq!(show(&w.emotes.apply(text("FromA"), None)), [format!("e:FromA={}", stv_url("a"))]);
    // Switching forgets the old set entirely.
    w.emotes.configure(SET_B, true);
    w.idle().await;
    assert!(w.emotes.find("FromA").is_none());
    assert!(w.emotes.find("FromB").is_some());
    // Saving the same value again loads nothing.
    let before = w.http.total();
    w.emotes.configure(SET_B, true);
    w.idle().await;
    assert_eq!(w.http.total(), before);
    w.emotes.configure("", true);
    assert!(w.emotes.find("FromB").is_none());
}

#[tokio::test(start_paused = true)]
async fn unrecognised_links_come_back_as_a_translated_warning() {
    register_locales();
    let w = world();
    i18n::set_lang(Lang::En);
    let en = w.emotes.configure("https://example.com/whatever", true).unwrap();
    assert!(en.contains("7tv.app/emote-sets/") && en.contains("7tv.app/users/"), "{en}");
    // The settings page shows the warning as it is: it never echoes what was pasted.
    assert!(!en.contains("example.com"), "{en}");
    i18n::set_lang(Lang::Ru);
    let ru = w.emotes.configure("пусто", true).unwrap();
    assert_eq!(
        ru,
        "Ссылку 7TV не понял — нужна ссылка на набор (7tv.app/emote-sets/…) или на профиль (7tv.app/users/…)"
    );
    i18n::set_lang(Lang::En);
    // Blank is "no set", links to sets and profiles are fine.
    assert_eq!(w.emotes.configure("   ", true), None);
    assert_eq!(w.emotes.configure(SET_A, true), None);
    assert_eq!(w.emotes.configure(&format!("https://7tv.app/users/{USER}"), true), None);
}

#[tokio::test(start_paused = true)]
async fn a_profile_link_resolves_to_its_bound_set_and_is_rechecked_on_a_timer() {
    let w = world();
    let profile = format!("https://7tv.app/users/{USER}");
    w.http.route(&profile_url(USER), stv_profile(&[("TWITCH", SET_A), ("KICK", SET_B)]));
    w.http.route(&set_url(SET_A), stv_set(&[("FromA", "a")]));
    w.http.route(&set_url(SET_B), stv_set(&[("FromB", "b")]));
    w.http.route(&set_url(SET_C), stv_set(&[("FromC", "c")]));
    w.emotes.configure(&profile, true);
    w.idle().await;
    assert!(w.emotes.find("FromB").is_some(), "the Kick binding wins");
    assert!(w.emotes.find("FromA").is_none());
    let asked = || w.http.count(&profile_url(USER));
    assert_eq!(asked(), 1);

    // A good answer is trusted for ten minutes ...
    w.pass(8 * 60).await;
    assert_eq!(asked(), 1);
    // ... then the profile is asked again and a changed binding takes effect.
    w.http.route(&profile_url(USER), stv_profile(&[("KICK", SET_C)]));
    w.pass(3 * 60).await;
    assert_eq!(asked(), 2);
    assert!(w.emotes.find("FromC").is_some());
    assert!(w.emotes.find("FromB").is_none());

    // Saving the settings again checks at once.
    w.emotes.configure(&profile, true);
    w.idle().await;
    assert_eq!(asked(), 3);
}

#[tokio::test(start_paused = true)]
async fn an_unreachable_profile_is_retried_every_minute_and_a_missing_one_is_not() {
    let w = world();
    let profile = format!("https://7tv.app/users/{USER}");
    w.http.route(&profile_url(USER), Reply::Fail);
    w.emotes.configure(&profile, true);
    w.idle().await;
    w.pass(3 * 60).await;
    assert_eq!(w.http.count(&profile_url(USER)), 4);

    let gone = world();
    gone.http.route(&profile_url(USER), Reply::Status(404));
    gone.emotes.configure(&profile, true);
    gone.idle().await;
    gone.pass(5 * 60).await;
    assert_eq!(gone.http.count(&profile_url(USER)), 1);
    gone.pass(6 * 60).await;
    assert_eq!(gone.http.count(&profile_url(USER)), 2, "checked again after ten minutes");
}

#[tokio::test(start_paused = true)]
async fn the_set_found_for_a_profile_is_used_at_once_after_a_restart() {
    let w = world();
    let profile = format!("https://7tv.app/users/{USER}");
    w.http.route(&profile_url(USER), stv_profile(&[("KICK", SET_B)]));
    w.http.route(&set_url(SET_B), stv_set(&[("FromB", "b")]));
    w.emotes.configure(&profile, true);
    w.idle().await;
    assert!(w.sets_dir().join(format!("stv-user_{USER}.json")).exists());
    assert!(w.sets_dir().join(format!("stv-set_{SET_B}__stv.json")).exists());

    // Restart with no connection at all.
    let again = world_in(w.dir, FakeHttp::new());
    again.emotes.configure(&profile, true);
    again.idle().await;
    assert_eq!(show(&again.emotes.apply(text("FromB"), None)), [format!("e:FromB={}", stv_url("b"))]);
}

#[tokio::test(start_paused = true)]
async fn find_and_search_rank_exact_then_prefix_then_substring() {
    let w = world();
    w.http.route(
        STV_GLOBAL,
        stv_set(&[("OhKappa", "1"), ("KappaPride", "2"), ("Kappa", "3"), ("Unrelated", "4"), ("kappaclaus", "5")]),
    );
    w.http.route(&twitch_stv("1"), stv_user(&[("KappaChannel", "6"), ("Kappa", "7")]));
    w.http.route(FFZ_GLOBAL, Reply::Status(404));
    w.http.route(BTTV_GLOBAL, Reply::Status(404));
    w.http.route(&twitch_ffz("1"), Reply::Status(404));
    w.http.route(&twitch_bttv("1"), Reply::Status(404));
    w.emotes.load_twitch_channel("1");
    w.idle().await;
    w.emotes.learn_youtube(":kappa-yt:", "https://yt3.ggpht.com/k");

    // The channel's Kappa shadows the global one.
    assert_eq!(w.emotes.find("Kappa").unwrap().url, stv_url("7"));
    assert_eq!(w.emotes.find(":kappa-yt:").unwrap().url, "https://yt3.ggpht.com/k");

    let names = |q: &str, n: usize| w.emotes.search(q, n).into_iter().map(|h| h.name).collect::<Vec<_>>();
    // The same code with two different images is listed twice, channel first.
    assert_eq!(
        names(" KAPPA ", 60),
        ["Kappa", "Kappa", "KappaChannel", "KappaPride", "kappaclaus", "OhKappa", ":kappa-yt:"]
    );
    assert_eq!(names("kappa", 2), ["Kappa", "Kappa"]);
    assert_eq!(names("zzz", 10), Vec::<String>::new());
    // Without a query: everything in load order (channels, global, YouTube), same pair once.
    assert_eq!(names("", 3), ["KappaChannel", "Kappa", "OhKappa"]);
    let hit = &w.emotes.search("Unrelated", 5)[0];
    assert_eq!((hit.source, hit.url.as_str()), ("emote", stv_url("4").as_str()));
}

#[tokio::test(start_paused = true)]
async fn new_urls_go_to_the_image_cache_when_a_set_loads() {
    struct Spy(parking_lot::Mutex<Vec<(Vec<String>, bool)>>);
    impl Prefetch for Spy {
        fn prefetch(&self, urls: Vec<String>, urgent: bool) {
            self.0.lock().push((urls, urgent));
        }
    }
    let w = world();
    let spy = Arc::new(Spy(Default::default()));
    w.emotes.set_prefetch(spy.clone());
    w.http.route(&kick_stv("3"), stv_user(&[("One", "1")]));
    w.emotes.load_kick_channel("3");
    w.idle().await;
    w.http.route(&kick_stv("3"), stv_user(&[("One", "1"), ("Two", "2")]));
    w.pass(11 * 60).await;
    let calls = spy.0.lock().clone();
    assert_eq!(calls[0], (vec![stv_url("1")], false));
    assert!(calls.iter().any(|(urls, _)| *urls == vec![stv_url("2")]), "a refresh sends only what is new: {calls:?}");
}

#[tokio::test(start_paused = true)]
async fn ids_that_are_not_identifiers_never_reach_a_url() {
    let w = world();
    assert_eq!(w.emotes.load_twitch_channel("12/../x"), "twitch:12/../x");
    assert_eq!(w.emotes.load_kick_channel("a?b"), "kick:a?b");
    w.idle().await;
    assert_eq!(w.http.total(), 0);
}

#[tokio::test(start_paused = true)]
async fn dropping_the_book_stops_its_timers() {
    let w = world();
    serve_globals(&w.http);
    let http = w.http.clone();
    let clock = w.clock.clone();
    drop(w.emotes);
    clock.advance(3_600_000);
    tokio::time::sleep(Duration::from_secs(3600)).await;
    assert_eq!(http.total(), 0);
}

#[tokio::test(start_paused = true)]
async fn dropping_the_book_abandons_downloads_in_flight() {
    let w = world();
    w.http.route(FFZ_GLOBAL, Reply::Hang);
    w.http.route(BTTV_GLOBAL, Reply::Hang);
    w.http.route(STV_GLOBAL, Reply::Hang);
    let pending = w.emotes.ensure_global();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(w.http.total(), 3);
    let http = w.http.clone();
    drop(w.emotes);
    // The waiters are released and nothing keeps the network client alive.
    tokio::time::timeout(Duration::from_secs(1), pending.wait()).await.unwrap();
    tokio::task::yield_now().await;
    assert_eq!(Arc::strong_count(&http), 2, "only this test and the world still hold the client");
}
