use serde_json::json;

use streamchat_draw::Load;

use super::*;
use crate::card::tests::fonts;
use crate::design::Node;

const T: Now = 1_790_000_000_000.0;

fn stage(design: Value) -> Stage {
    let mut s = Stage::new(fonts());
    s.set_size([400, 600]);
    s.set_design(Arc::new(Design::read(&design)), T);
    s.event("init", &json!({ "history": [] }), T);
    s
}

fn message(n: u32, text: &str) -> Value {
    json!({ "id": format!("m{n}"), "platform": "twitch", "channel": "c", "ts": T as u64,
            "user": { "id": format!("{}", n % 5), "name": format!("User{}", n % 5), "color": "#ff7a45", "badges": [] },
            "parts": [{ "t": "text", "v": text }] })
}

struct Film(Stage, Frame, Now);

impl Film {
    fn new(design: Value) -> Film {
        Film(stage(design), Frame::default(), T)
    }

    /// Runs for so many milliseconds. Returns how many pictures were drawn.
    fn run(&mut self, ms: f64) -> usize {
        let end = self.2 + ms;
        let mut drawn = 0;
        while self.2 < end {
            self.2 += 1000.0 / 60.0;
            drawn += usize::from(self.0.frame(self.2, &mut self.1));
            check(&self.1);
        }
        drawn
    }

    fn say(&mut self, n: u32, text: &str) {
        self.0.event("msg", &message(n, text), self.2);
    }
}

fn check(f: &Frame) {
    let mut end = 0;
    for b in &f.batches {
        assert_eq!(b.first, end);
        assert!(b.end > b.first);
        end = b.end;
    }
    assert_eq!(end as usize, f.quads.len());
    assert!(f.quads.iter().all(|q| q.at.iter().flatten().all(|v| v.is_finite())));
}

#[test]
fn a_chat_that_stands_still_draws_nothing() {
    let mut f = Film::new(json!({}));
    f.run(200.0);
    f.say(1, "hello");
    assert!(f.run(1000.0) > 5);
    assert!(!f.1.quads.is_empty());
    assert_eq!(f.run(2000.0), 0);
    assert_eq!(f.0.next_change(f.2), None);
    f.say(2, "again");
    assert!(f.run(100.0) > 0);
}

#[test]
fn newer_messages_push_older_ones_up() {
    let mut f = Film::new(json!({ "flow": { "max": 5 } }));
    for n in 0..8 {
        f.say(n, "a message");
        f.run(400.0);
    }
    f.run(1000.0);
    assert_eq!(f.0.count(), 5);
    let y: Vec<f32> = f.0.messages.iter().map(|a| a.body.y.at).collect();
    assert!(y.windows(2).all(|w| w[0] < w[1]), "{y:?}");
}

/// Everything that can be compared after the textures got new names and places.
fn seen(f: &Frame) -> Vec<[[f32; 3]; 4]> {
    f.quads.iter().map(|q| q.at).collect()
}

#[test]
fn what_was_drawn_can_be_drawn_again_after_the_textures_are_lost() {
    let mut f = Film::new(json!({ "colors": { "text": { "fade": ["#ff0000", "#0000ff"] } } }));
    let mut m = message(1, "hello ");
    let cat = json!({ "t": "emote", "name": "Cat", "url": "https://cdn.7tv.app/emote/1/2x.webp" });
    m["parts"].as_array_mut().unwrap().push(cat);
    f.0.event("msg", &m, f.2);
    f.run(50.0);
    let bring = |f: &mut Film| {
        let wants = f.0.take_wants();
        assert_eq!(wants.len(), 1, "{wants:?}");
        let Fit::Height(h) = wants[0].fit else { panic!("{wants:?}") };
        f.0.picture(wants[0].id, [h * 2, h], &[vec![200; (h * h * 8) as usize]], &[100]);
    };
    bring(&mut f);
    f.run(1000.0);
    let (before, old) = (seen(&f.1), f.1.batches.clone());
    assert!(!before.is_empty());

    f.0.lost(f.2);
    f.2 += 16.0;
    assert!(f.0.frame(f.2, &mut f.1), "the letters are drawn at once");
    let made = |l: &&Load| matches!(l, Load::New { .. });
    assert!(f.1.loads.iter().filter(made).count() >= 2, "{:?}", f.1.loads.len());
    let named = |f: &Frame| f.batches.iter().flat_map(|b| [b.mask, b.image]).flatten().collect::<HashSet<_>>();
    let before_names = named(&Frame { batches: old, ..Frame::default() });
    assert!(named(&f.1).is_disjoint(&before_names));
    bring(&mut f);
    f.run(1000.0);
    assert_eq!(seen(&f.1), before);
}

#[test]
fn whoever_looks_again_sees_what_there_is_and_no_coming_and_going() {
    let slow = json!({ "ms": 3000, "x": 200, "alpha": 0 });
    let mut f = Film::new(json!({ "motion": { "arrive": slow, "leave": slow } }));
    f.say(1, "gone in a moment");
    f.say(2, "it stays");
    f.run(4000.0);
    f.0.event("del", &json!({ "id": "m1" }), f.2);
    f.say(3, "it is new");
    f.2 += 60_000.0;
    f.0.wake(f.2);
    f.run(20.0);
    assert_eq!(f.0.messages.len(), 2);
    let left = f.1.quads.iter().map(|q| q.bounds()[0]).fold(f32::MAX, f32::min);
    assert!(left < 20.0, "{left}");
    assert_eq!(f.run(500.0), 0, "nothing moves");
}

#[test]
fn an_emote_that_comes_late_replaces_its_name() {
    let mut f = Film::new(json!({}));
    let mut m = message(1, "");
    m["parts"] = json!([{ "t": "emote", "name": "ALongNameOfAnEmote", "url": "https://cdn.7tv.app/emote/1/2x.webp" }]);
    f.0.event("msg", &m, f.2);
    f.run(50.0);
    let want = f.0.take_wants().remove(0);
    f.0.no_picture(want.id);
    f.run(1000.0);
    let words = f.1.quads.len();
    let Fit::Height(h) = want.fit else { panic!("{want:?}") };
    f.0.picture(want.id, [h, h], &[vec![200; (h * h * 4) as usize]], &[100]);
    f.run(1000.0);
    assert!(f.1.quads.len() + 10 < words, "{words} {}", f.1.quads.len());
    // A better version with another width moves what stands behind it.
    f.0.picture(want.id, [h * 3, h], &[vec![200; (h * h * 12) as usize]], &[100]);
    assert!(f.run(100.0) > 0);
    assert!(f.1.quads.iter().any(|q| q.at[1][0] - q.at[0][0] > (h * 3) as f32 - 1.0));
}

#[test]
fn moving_emotes_nobody_sees_do_not_wake_anybody() {
    let mut f = Film::new(json!({ "flow": { "whole": false } }));
    let mut m = message(1, "");
    m["parts"] = json!([{ "t": "emote", "name": "Dance", "url": "https://cdn.7tv.app/emote/1/2x.webp" }]);
    f.0.event("msg", &m, f.2);
    f.run(50.0);
    let want = f.0.take_wants().remove(0);
    let Fit::Height(h) = want.fit else { panic!("{want:?}") };
    let frame = vec![200; (h * h * 4) as usize];
    f.0.picture(want.id, [h, h], &[frame.clone(), frame], &[100, 200]);
    f.run(1000.0);
    assert!(f.run(1000.0) > 5);
    for n in 2..25 {
        f.say(n, "a message");
    }
    f.run(3000.0);
    assert_eq!(f.0.messages.len(), 24, "it is still there");
    assert_eq!(f.run(1000.0), 0);
}

#[test]
fn every_arrangement_and_movement_survives_a_busy_chat() {
    for kind in ["column", "row", "run", "lanes", "free", "fall", "single", "orbit", "walk"] {
        for (arrive, idle) in [("card", "float"), ("word", "jelly"), ("letter", "wave")] {
            let mut f = Film::new(json!({
                "flow": { "kind": kind, "max": 12, "life": 4 },
                "motion": { "arrive": { "unit": arrive, "each": 20, "x": "-W", "turn": [-20, 20] },
                            "leave": { "unit": arrive, "each": 10, "scale": 0 },
                            "idle": [{ "kind": idle, "unit": arrive }] },
                "special": [{ "when": { "words": ["gg"] }, "burst": { "kind": "confetti" } }],
                "scene": { "lens": { "wave": 20 }, "fadeTop": 20 }
            }));
            let mut most = 0;
            for n in 0..30 {
                f.say(n, if n % 7 == 0 { "gg" } else { "some words of a message 👋" });
                f.run(150.0);
                most = most.max(f.1.quads.len());
            }
            let enough = if kind == "single" { 20 } else { 40 };
            assert!(most > enough, "{kind} {arrive}: {most}");
            for _ in 0..12 {
                if f.0.count() > 0 {
                    f.run(3000.0);
                }
            }
            assert_eq!(f.0.count(), 0, "{kind} {arrive}");
        }
    }
}

#[test]
fn letters_hurry_when_many_messages_come() {
    let mut f = Film::new(json!({ "motion": { "arrive": { "unit": "letter", "each": 40, "ms": 100 } } }));
    let text = "a message that takes its time to be written down";
    f.say(0, text);
    f.run(3000.0);
    f.say(1, text);
    f.run(100.0);
    assert!(f.0.messages.iter().all(|a| a.haste == 1.0));
    for n in 2..12 {
        f.say(n, text);
        f.run(100.0);
    }
    let last = f.0.messages.last().unwrap();
    let long = last.card.as_ref().unwrap().length(&last.look.motion.arrive);
    assert!(long > 1500.0 && long / last.haste < 600.0, "{long} {}", last.haste);
    // The second one began when there was still time.
    f.run(900.0);
    assert_eq!(f.run(1000.0), 0);
}

/// To see what a movement looks like: they go, the chat is empty for a moment, and they are back in their places.
#[test]
fn a_farewell_is_only_shown() {
    for leave in [
        json!({ "ms": 300, "alpha": 100, "y": 40 }),
        json!({ "ms": 0 }),
        json!({ "ms": 200, "unit": "letter", "each": 20 }),
    ] {
        let mut f = Film::new(json!({ "motion": { "arrive": { "ms": 100 }, "leave": leave.clone() } }));
        for n in 0..4 {
            f.say(n, "some words of a message");
            f.run(400.0);
        }
        let seen = f.1.quads.len();
        let places = |f: &Film| f.0.messages.iter().map(|a| [a.body.x.at, a.body.y.at]).collect::<Vec<_>>();
        let before = places(&f);
        f.0.farewell(f.2);
        let mut least = usize::MAX;
        for _ in 0..40 {
            f.run(50.0);
            least = least.min(f.1.quads.len());
        }
        assert_eq!(least, 0, "{leave}");
        f.run(2000.0);
        assert_eq!(f.1.quads.len(), seen, "{leave}");
        assert_eq!(places(&f), before, "{leave}");
        assert!(f.0.messages.iter().all(|a| a.bows.is_none() && a.leaving.is_none()));
        assert_eq!(f.run(1000.0), 0, "nothing moves any more: {leave}");
    }
}

#[test]
fn whoever_goes_during_a_farewell_does_not_come_back_for_it() {
    let mut f = Film::new(json!({ "motion": { "arrive": { "ms": 0 }, "leave": { "ms": 200 } } }));
    f.say(0, "some words of a message");
    f.run(500.0);
    f.0.farewell(f.2);
    f.run(400.0);
    assert_eq!(f.1.quads.len(), 0);
    f.0.event("del", &json!({ "id": "m0" }), f.2);
    for _ in 0..20 {
        f.run(50.0);
        assert_eq!(f.1.quads.len(), 0);
    }
    // And whoever is asked to arrive does not go on leaving.
    f.say(1, "some words of a message");
    f.run(500.0);
    f.0.farewell(f.2);
    f.run(150.0);
    f.0.replay(f.2);
    f.run(1200.0);
    assert!(!f.1.quads.is_empty() && f.0.messages.iter().all(|a| a.bows.is_none()));
}

/// Something that somebody has written five times, from this moment on.
fn combo(f: &mut Film, key: u64) {
    let line = f.0.messages[0].line.clone();
    let combo = Combo { key, line, count: 5, tier: 1, since: f.2, hit: f.2, until: f.2 + 1000.0, version: 1 };
    let look = f.0.looks.of(&combo.line, Where::Combo);
    let actor = Actor::new(combo.key, &combo.line, look, key as u32, 0, false);
    f.0.combos.push((actor, combo));
    f.0.begun.push_back(f.2);
}

fn bottom(f: &Film) -> f32 {
    f.0.messages.iter().map(|a| a.body.y.at).fold(f32::MIN, f32::max)
}

#[test]
fn room_is_kept_longer_when_one_combo_follows_the_other() {
    let mut f = Film::new(json!({ "combo": { "secs": 1, "bar": false } }));
    f.say(1, "a message");
    f.run(800.0);
    let before = bottom(&f);
    for n in 0..3 {
        combo(&mut f, 9_000_000 + n);
        f.run(1500.0);
        assert!(bottom(&f) < before - 20.0);
        assert_eq!(f.run(100.0), 0, "a combo nobody adds to stands still");
        let now = f.2;
        f.0.combos[0].0.leaves(now, Gone::Expired);
        f.run(700.0);
    }
    let kept = bottom(&f);
    f.run(3500.0);
    assert_eq!(bottom(&f), kept);
    f.run(2500.0);
    assert_eq!(bottom(&f), before);
}

#[test]
fn a_combo_takes_its_room_and_gives_it_back_later() {
    let mut f = Film::new(json!({ "combo": { "secs": 1 } }));
    for n in 0..4 {
        f.say(n, &format!("message {n}"));
    }
    f.run(800.0);
    let before = bottom(&f);
    combo(&mut f, 9_000_000);
    f.run(900.0);
    let during = bottom(&f);
    assert!(during < before - 20.0, "{before} {during}");
    let now = f.2;
    f.0.combos[0].0.leaves(now, Gone::Expired);
    f.run(600.0);
    assert_eq!(bottom(&f), during, "it stays for a moment");
    f.run(2500.0);
    assert_eq!(bottom(&f), before);
}

#[test]
fn the_message_on_screen_comes_and_goes() {
    let mut f = Film::new(json!({ "spot": { "burst": { "kind": "stars" } } }));
    f.say(1, "look at this");
    f.run(600.0);
    f.0.event("feature", &json!({ "current": message(1, "look at this"), "queue": 0, "until": 0 }), f.2);
    f.run(100.0);
    assert_eq!(f.0.spots.len(), 1);
    f.run(3000.0);
    assert!(f.0.top.size.at > 30.0);
    f.0.event("feature", &json!({ "current": null, "queue": 0, "until": 0 }), f.2);
    f.run(4000.0);
    assert_eq!((f.0.spots.len(), f.0.top.size.at), (0, 0.0));
}

#[test]
fn messages_fade_out_where_they_can_be_seen() {
    // Nothing in the way: from the edge of the source.
    let mut f = Film::new(json!({ "scene": { "fadeTop": 20 } }));
    f.say(1, "a message");
    f.run(800.0);
    assert_eq!((f.1.window, f.1.fade), (None, [120.0, 0.0, 0.0, 0.0]));
    // Below the message on screen, all of the width.
    f.0.event("feature", &json!({ "current": message(1, "look"), "queue": 0, "until": 0 }), f.2);
    f.run(3000.0);
    let window = f.1.window.unwrap();
    let card = &f.0.spots[0];
    let end = card.body.y.at + card.card.as_ref().unwrap().size[1];
    assert_eq!((window.at[0], window.at[1], window.at[2], window.at[3]), (0.0, end.round(), 400.0, 600.0));
    assert_eq!(window.bend, [0.0; 4]);

    // In a box with round corners: inside of its border.
    let panel = json!({ "on": true, "radius": 24, "border": 2, "fit": "wide" });
    let mut f = Film::new(json!({ "scene": { "panel": panel }, "flow": { "pad": 10 } }));
    f.say(1, "a message");
    f.run(800.0);
    let window = f.1.window.unwrap();
    assert_eq!((window.at, window.bend), ([12.0, 12.0, 388.0, 588.0], [22.0; 4]));
    let through = |f: &Frame| f.batches.iter().filter(|b| b.fade).count();
    assert!(through(&f.1) > 0 && !f.1.batches[0].fade, "the messages, but not the box");
    // Under a big card in it the corners are square.
    f.0.event("feature", &json!({ "current": message(1, "look"), "queue": 0, "until": 0 }), f.2);
    f.run(3000.0);
    let window = f.1.window.unwrap();
    assert_eq!(window.bend, [0.0, 0.0, 22.0, 22.0]);
    assert!(window.at[1] > 50.0);
}

#[test]
fn the_editor_finds_what_was_clicked() {
    let mut f = Film::new(json!({}));
    f.0.set_marking(true);
    f.say(1, "hello there");
    f.run(1200.0);
    let a = &f.0.messages[0];
    let key = a.key;
    let card = a.card.as_ref().unwrap();
    let unit = card.letters.iter().rev().find(|u| u.group == crate::card::Group::Text).unwrap();
    let [x, y] = [unit.pivot[0] + a.body.x.at, unit.pivot[1] + a.body.y.at];
    let hit = f.0.hit(x, y).unwrap();
    assert_eq!((hit.owner, hit.part), (Owner::Message(key), Part::Text));
    let hit = f.0.hit(390.0 - 4.0, y).unwrap();
    assert_eq!(hit.part, Part::Frame);
    assert_eq!(f.0.hit(5.0, 5.0), None);
}

#[test]
fn the_editor_finds_a_part_again_and_what_makes_a_message_special() {
    let mut f = Film::new(json!({ "special": [
        { "id": "mods", "when": { "roles": ["moderator"] } },
        { "id": "cats", "when": { "words": ["cat"] }, "card": { "text": { "face": { "size": 30 } } } },
    ] }));
    f.0.set_marking(true);
    f.say(1, "a cat");
    f.say(2, "a dog");
    f.run(1200.0);
    let (first, last) = (Owner::Message(f.0.messages[0].key), Owner::Message(f.0.messages[1].key));
    let cat = f.0.find(Some(first), Part::Text, None).unwrap();
    assert_eq!((cat.owner, cat.special.clone()), (first, vec!["cats".to_string()]));
    let [l, t, r, b] = cat.around;
    assert_eq!(f.0.hit((l + r) / 2.0, b - 1.0).unwrap().owner, first);
    assert!(t < b && r < 400.0);
    let newest = f.0.find(None, Part::Text, None).unwrap();
    assert_eq!((newest.owner, newest.special.len()), (last, 0));
    f.0.event("del", &json!({ "id": "m1" }), f.2);
    f.run(1000.0);
    assert_eq!(f.0.find(Some(first), Part::Text, None).unwrap().owner, last, "that one is gone");
    assert_eq!(f.0.find(None, Part::Title, None), None);
}

#[test]
fn a_new_design_or_size_is_there_at_once() {
    let mut f = Film::new(json!({}));
    for n in 0..5 {
        f.say(n, "a message");
    }
    f.run(1500.0);
    f.0.set_size([300, 500]);
    f.run(17.0);
    let places: Vec<f32> = f.0.messages.iter().map(|a| a.body.y.at).collect();
    f.run(1000.0);
    assert_eq!(places, f.0.messages.iter().map(|a| a.body.y.at).collect::<Vec<_>>());
    let now = f.2;
    f.0.set_design(Arc::new(Design::read(&json!({ "card": { "text": { "face": { "size": 40 } } } }))), now);
    assert!(f.run(17.0) > 0);
    assert!(f.0.messages.iter().all(|a| !a.stale));
}

#[test]
fn the_box_behind_the_chat_is_as_long_as_the_chat() {
    let panel = json!({ "on": true, "padX": 20, "padY": 10 });
    let design =
        json!({ "flow": { "pad": 5, "max": 4 }, "card": { "frame": { "on": false } }, "scene": { "panel": panel } });
    let mut f = Film::new(design);
    f.run(300.0);
    // Nothing to stand behind.
    assert!(f.1.quads.is_empty());
    f.say(1, "one");
    f.run(1500.0);
    let one = f.0.panel.size;
    let high = f.0.messages[0].body.size[1];
    assert_eq!((one, f.0.panel.at[1] + one[1]), ([390.0, high + 20.0], 595.0));
    let b = f.1.quads[0].bounds();
    assert_eq!([b[0] + 1.0, b[3] - 1.0], [5.0, 595.0]);
    for n in 2..9 {
        f.say(n, "more");
        f.run(500.0);
    }
    f.run(1500.0);
    assert_eq!(f.0.panel.size[1], 4.0 * high + 3.0 * 4.0 + 20.0);
    assert_eq!(f.run(1000.0), 0);
    // It leaves with the last message.
    f.0.event("clear-all", &json!({}), f.2);
    f.run(2000.0);
    assert!(f.1.quads.is_empty(), "{}", f.1.quads.len());
    // One with a picture, and one somebody wants to be large, are as large as the source.
    let mut f = Film::new(json!({ "scene": { "panel": { "on": true, "fit": "wide" } } }));
    f.run(100.0);
    assert_eq!(f.0.panel.size, [384.0, 584.0]);
}

#[test]
fn a_message_may_stand_on_a_side_of_its_own() {
    let mut f = Film::new(json!({
        "card": { "frame": { "fit": "hug", "sharp": ["bottomLeft"] } },
        "special": [{ "when": { "words": ["right"] }, "card": { "stand": "end" } }]
    }));
    f.say(1, "left");
    f.say(2, "right");
    f.run(1000.0);
    let ends: Vec<[f32; 2]> = f.0.messages.iter().map(|a| [a.body.x.at, a.body.x.at + a.body.size[0]]).collect();
    assert_eq!((ends[0][0], ends[1][1]), (8.0, 392.0));
}

#[test]
fn only_the_last_of_a_group_is_the_end_of_it() {
    let mut f = Film::new(json!({ "card": { "join": true } }));
    for n in [1, 6, 11, 2] {
        f.say(n, "hi");
        f.run(200.0);
    }
    let groups: Vec<[bool; 2]> = f.0.messages.iter().map(|a| [a.joined, a.followed]).collect();
    assert_eq!(groups, [[false, true], [true, true], [true, false], [false, false]]);
}

#[test]
fn glass_is_there_only_for_those_who_can_see_through_it() {
    let design = json!({ "card": { "frame": { "frost": 14, "alpha": 50 } } });
    let mut f = Film::new(design.clone());
    f.say(1, "hi");
    f.run(1000.0);
    // More of what is behind it is covered instead.
    assert!(f.1.glass.is_empty() && f.1.quads[0].tint[3] == 179);
    f.0.set_glass(true);
    f.run(100.0);
    assert_eq!((f.1.glass.quads.len(), f.1.glass.sigma, f.1.quads[0].tint[3]), (1, 14.0, 128));
    // What bends the chat cannot bend the game behind it.
    f.0.set_design(Arc::new(Design::read(&json!({ "card": design["card"], "scene": { "lens": { "turn": 5 } } }))), f.2);
    f.run(100.0);
    assert!(f.1.glass.is_empty());
}

#[test]
fn nothing_is_left_when_nobody_writes() {
    let layers = json!([
        { "id": "mine", "kind": "frame", "w": 20, "h": 10, "frame": { "on": true, "paint": "#00ff00", "alpha": 100 } },
        { "id": "shade", "kind": "frame", "w": 20, "h": 10, "withChat": true,
          "frame": { "on": true, "paint": "#0000ff", "alpha": 100 } }
    ]);
    let mut design = json!({ "scene": { "panel": { "on": true, "fit": "wide", "paint": "#ff0000", "alpha": 100 }, "layers": layers } });
    let colours = |f: &Film| {
        let has = |c: [u8; 3]| f.1.quads.iter().any(|q| q.tint[..3] == c && q.tint[3] > 0);
        [has([255, 0, 0]), has([0, 255, 0]), has([0, 0, 255])]
    };
    let mut f = Film::new(design.clone());
    f.run(300.0);
    assert_eq!(colours(&f), [false, true, false], "only what is always there");
    f.say(1, "hi");
    f.run(1000.0);
    assert_eq!(colours(&f), [true; 3]);
    assert_eq!(f.run(1000.0), 0);
    f.0.event("clear-all", &json!({}), f.2);
    f.run(1500.0);
    assert_eq!(colours(&f), [false, true, false]);
    assert_eq!(f.run(1000.0), 0);
    design["scene"]["keep"] = json!(true);
    let mut f = Film::new(design);
    f.run(300.0);
    assert_eq!(colours(&f), [true, true, false]);
}

#[test]
fn big_cards_stand_outside_of_a_box_that_grows_with_the_chat() {
    let panel = json!({ "on": true, "padX": 20, "padY": 10 });
    let mut f =
        Film::new(json!({ "flow": { "pad": 10 }, "spot": { "size": 100, "card": { "frame": { "fit": "wide" } } },
        "scene": { "panel": panel } }));
    for n in 0..30 {
        f.say(n, "a message");
        f.run(50.0);
    }
    f.0.event("feature", &json!({ "current": message(1, "look at this"), "queue": 0, "until": 0 }), f.2);
    f.run(3000.0);
    let spot = &f.0.spots[0];
    let size = spot.card.as_ref().unwrap().size;
    let end = spot.body.y.at + size[1];
    assert_eq!((spot.body.x.at, size[0], spot.body.y.at), (10.0, 380.0, 10.0), "as wide as the box");
    assert!((f.0.panel.at[1] - (end + 8.0)).abs() <= 1.0, "{} {end}", f.0.panel.at[1]);
    // One as large as the source has them inside.
    let mut f =
        Film::new(json!({ "flow": { "pad": 10 }, "scene": { "panel": { "on": true, "fit": "wide", "padX": 20 } } }));
    f.say(1, "hi");
    f.0.event("feature", &json!({ "current": message(1, "look at this"), "queue": 0, "until": 0 }), f.2);
    f.run(3000.0);
    assert!(f.0.spots[0].body.x.at >= 30.0);
}

#[test]
fn neighbours_have_different_colours() {
    let palette: Vec<String> = (0..6).map(|i| format!("#{i}0{i}0{i}0")).collect();
    let paint = json!({ "any": palette, "by": "person" });
    let mut f = Film::new(json!({ "card": { "frame": { "paint": paint, "alpha": 100 } } }));
    for n in 0..5 {
        f.say(n, "hi");
    }
    f.run(1000.0);
    let mut seen: Vec<u32> = f.0.messages.iter().map(|a| a.who % 6).collect();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen.len(), 5);
    // The same person has the same one again.
    let first = f.0.messages[0].who;
    f.say(5, "me again");
    f.run(500.0);
    assert_eq!(f.0.messages[5].who, first);
}

#[test]
fn what_bursts_out_of_a_message_stays_behind_it() {
    for behind in [true, false] {
        let burst = json!({ "kind": "bubbles", "count": 30, "secs": 5, "behind": behind, "paint": "#ff0000" });
        let mut f = Film::new(json!({
            "card": { "frame": { "paint": "#0000ff", "alpha": 100 } },
            "special": [{ "when": { "words": ["gg"] }, "burst": burst }]
        }));
        f.say(1, "gg");
        f.run(400.0);
        let of = |c: [u8; 3]| f.1.quads.iter().position(|q| q.tint[..3] == c);
        let (card, piece) = (of([0, 0, 255]).unwrap(), of([255, 0, 0]).unwrap());
        assert_eq!(piece < card, behind);
        // It goes on without the message.
        f.0.event("clear-all", &json!({}), f.2);
        f.run(2000.0);
        assert!(f.0.messages.is_empty() && f.1.quads.iter().any(|q| q.tint[..3] == [255, 0, 0]));
    }
}

#[test]
fn a_design_can_be_turned_round_for_the_other_edge_of_the_screen() {
    let mut design = json!({
        "flow": { "mirror": true, "pad": 10 },
        "card": { "plan": "side", "frame": { "fit": "hug", "stripe": "left" }, "avatar": { "size": 30 } },
        "spot": { "at": "topLeft", "card": { "frame": { "fit": "hug" } } },
        "scene": { "fadeLeft": 20, "layers": [{ "id": "a", "kind": "text", "text": "me", "x": 20, "y": 50 }] }
    });
    let places = |design: &Value| {
        let mut f = Film::new(design.clone());
        f.0.set_marking(true);
        f.say(1, "hello");
        f.0.event("feature", &json!({ "current": message(1, "look"), "queue": 0, "until": 0 }), f.2);
        f.run(3000.0);
        let key = Owner::Message(f.0.messages[0].key);
        let of = |owner, part| {
            let [l, _, r, _] = f.0.find(Some(owner), part, None).unwrap().around;
            [l.round(), r.round()]
        };
        let all = [
            of(key, Part::Frame),
            of(key, Part::Avatar),
            of(Owner::Spot, Part::Frame),
            of(Owner::Layer(0), Part::Layer),
        ];
        (all, f.1.fade)
    };
    let (turned, fade) = places(&design);
    design["flow"]["mirror"] = json!(false);
    let (plain, before) = places(&design);
    for (a, b) in turned.iter().zip(plain) {
        assert!((a[0] - (400.0 - b[1])).abs() <= 2.0 && (a[1] - (400.0 - b[0])).abs() <= 2.0, "{a:?} {b:?}");
    }
    assert_eq!((fade[2], fade[3]), (before[3], before[2]));
    assert!((9.0..=10.0).contains(&plain[0][0]), "{}", plain[0][0]);
}

#[test]
fn something_drifts_through_the_picture_all_the_time() {
    let kinds =
        ["snow", "rain", "petals", "leaves", "confetti", "bubbles", "hearts", "embers", "fireflies", "stars", "bats"];
    for kind in kinds {
        let mut f = Film::new(json!({ "scene": { "air": { "kind": kind, "count": 60, "size": 20 } } }));
        assert!(f.run(200.0) >= 11, "{kind} never stands still");
        let before = seen(&f.1);
        assert!(before.len() > 20, "{kind}: {}", before.len());
        f.run(50.0);
        assert_ne!(seen(&f.1), before, "{kind}");
        // It is all there again after the textures are lost.
        let now = f.2;
        f.0.lost(now);
        f.run(50.0);
        assert!(f.1.quads.len() > 20, "{kind}");
    }
    // Not where only the big cards are, and if wanted only while somebody writes.
    let mut f = Film::new(json!({ "scene": { "air": { "kind": "snow", "withChat": true } } }));
    f.run(200.0);
    assert!(f.1.quads.is_empty());
    f.say(1, "hi");
    f.run(1000.0);
    let all = f.1.quads.len();
    f.0.set_parts(Parts::Cards);
    f.run(1000.0);
    assert!(all > 30 && f.1.quads.is_empty());
}

#[test]
fn a_big_card_on_the_place_of_the_only_message_hides_it() {
    let mut f = Film::new(json!({
        "flow": { "kind": "single", "at": "center" }, "spot": { "at": "center", "room": "over", "size": 100 }
    }));
    f.0.set_size([760, 64]);
    f.say(1, "the only message there is");
    f.run(1000.0);
    f.0.set_marking(true);
    let there = |f: &Film| f.0.tags.iter().any(|t| matches!(t.0, Owner::Message(_)));
    f.run(20.0);
    f.0.event("feature", &json!({ "current": message(2, "look at this one"), "queue": 0, "until": 0 }), f.2);
    f.run(1000.0);
    let card = f.0.spots[0].card.as_ref().unwrap();
    assert!(card.size[1] <= 64.0, "{:?}", card.size);
    assert!(!there(&f));
    // It comes back when the place is free again.
    f.0.event("feature", &json!({ "current": null, "queue": 0, "until": 0 }), f.2);
    f.run(1500.0);
    assert!(there(&f));
}

#[test]
fn a_running_line_nobody_has_seen_for_a_while_is_no_pile_of_words() {
    let mut f = Film::new(json!({ "flow": { "kind": "run", "from": "right" } }));
    (0..3).for_each(|n| f.say(n, "seen by everybody"));
    f.run(1000.0);
    for n in 3..9 {
        f.say(n, "while nobody looks");
        f.2 += 1000.0;
        f.0.wake(f.2);
        f.run(17.0);
    }
    f.run(100.0);
    let mut ways: Vec<[f32; 2]> =
        f.0.messages.iter().filter(|a| a.body.placed).map(|a| [a.body.x.at, a.body.size[0]]).collect();
    ways.sort_by(|a, b| a[0].total_cmp(&b[0]));
    assert!(ways.len() >= 2, "{ways:?}");
    assert!(ways.windows(2).all(|w| w[0][0] + w[0][1] <= w[1][0] + 0.5), "{ways:?}");
    let newest = f.0.messages.last().unwrap();
    assert!(newest.line.id.ends_with('8') && newest.body.x.at < 400.0, "the newest one is in the picture");
}

#[test]
fn a_moderator_takes_away_what_the_chat_has_already_forgotten() {
    let mut f = Film::new(json!({ "flow": { "kind": "run", "from": "right", "speed": 40 } }));
    f.say(0, "something bad");
    f.run(200.0);
    for n in 1..200 {
        f.say(n, "x");
    }
    f.run(50.0);
    assert!(f.0.messages.iter().any(|a| &*a.line.id == "m0" && a.loose));
    f.0.event("del", &json!({ "id": "m0" }), f.2);
    f.run(2000.0);
    assert!(f.0.messages.iter().all(|a| &*a.line.id != "m0"));
}

#[test]
fn messages_with_unknown_emotes_wait_together() {
    let mut f = Film::new(json!({}));
    for n in 0..5 {
        let mut m = message(n, "look ");
        m["parts"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "t": "emote", "name": "Cat", "url": format!("https://cdn.7tv.app/emote/{n}/2x.webp") }));
        f.0.event("msg", &m, f.2);
    }
    f.run(20.0);
    assert_eq!(f.0.take_wants().len(), 5);
    f.run(600.0);
    assert!(f.0.messages.iter().all(|a| a.card.is_some()));
}

#[test]
fn switches_of_the_editor_work_without_a_new_message() {
    let mut f = Film::new(json!({}));
    f.0.event("feature", &json!({ "current": message(1, "on screen"), "queue": 0, "until": 0 }), f.2);
    f.run(500.0);
    assert_eq!(f.0.spots.len(), 1);
    f.0.set_design(Arc::new(Design::read(&json!({ "spot": { "on": false } }))), f.2);
    f.run(3000.0);
    assert!(f.0.spots.is_empty());
    f.0.set_design(Arc::new(Design::read(&json!({}))), f.2);
    f.run(100.0);
    assert_eq!(f.0.spots.len(), 1);
}

#[test]
fn nothing_is_drawn_again_and_again_for_a_layer_that_waits_for_the_chat() {
    let layer = json!({ "id": "next", "kind": "text", "text": ">", "withChat": true, "idle": [{ "y": "sin(t*4)*3" }] });
    let mut f = Film::new(json!({ "scene": { "layers": [layer] } }));
    f.run(1000.0);
    assert_eq!(f.run(1000.0), 0);
    f.say(1, "hello");
    f.run(1000.0);
    assert!(f.run(1000.0) > 50);
}

#[test]
fn one_at_a_time_and_then_only_the_cards_leaves_nothing_to_wait_for() {
    let mut f = Film::new(json!({ "flow": { "kind": "single", "life": 1 } }));
    f.say(1, "first");
    f.say(2, "second");
    f.run(100.0);
    f.0.set_parts(Parts::Cards);
    f.run(5000.0);
    assert!(f.0.next_change(f.2).is_none_or(|next| next > f.2));
}

#[test]
fn the_message_on_screen_can_stand_alone() {
    let mut f = Film::new(json!({}));
    f.0.set_parts(Parts::Spot);
    f.0.set_marking(true);
    f.say(1, "hello");
    f.run(50.0);
    combo(&mut f, 1);
    f.0.event("feature", &json!({ "current": message(9, "on screen"), "queue": 0, "until": 0 }), f.2);
    f.run(3000.0);
    assert!(f.0.combos.is_empty() && f.0.spots.len() == 1);
    let all = f.0.find(Some(Owner::Spot), Part::All, None).unwrap();
    let text = f.0.find(Some(Owner::Spot), Part::Text, None).unwrap();
    assert_eq!((all.owner, all.part), (Owner::Spot, Part::All));
    assert!(all.around[1] < text.around[1] && all.around[3] >= text.around[3], "{all:?} {text:?}");
}

#[test]
fn in_a_small_box_around_the_chat_hardly_anything_fades_out() {
    let mut f = Film::new(json!({ "scene": { "fadeTop": 40, "panel": { "on": true, "fit": "hug" } } }));
    f.say(1, "the only one");
    f.run(3000.0);
    let few = f.1.fade[0];
    for i in 2..40 {
        f.say(i, "one of many");
    }
    f.run(3000.0);
    assert!(few < 5.0 && f.1.fade[0] > 100.0, "{few} {:?}", f.1.fade);
}

#[test]
fn the_box_of_one_message_at_a_time_stays_when_only_letters_come_and_go() {
    let mut f = Film::new(json!({
        "flow": { "kind": "single" },
        "card": { "frame": { "alpha": 100 } },
        "motion": { "arrive": { "unit": "letter", "what": "text", "ms": 60, "each": 20 },
                    "leave": { "unit": "letter", "what": "text", "ms": 200 } }
    }));
    f.0.set_marking(true);
    let solid = |f: &Film| {
        let boxes = f.1.quads.iter().zip(&f.0.tags).filter(|(_, t)| t.1 == Part::Frame);
        boxes.map(|(q, _)| q.tint[3]).max().unwrap_or(0)
    };
    f.say(1, "the first of them");
    f.run(40.0);
    assert!(solid(&f) < 255, "the first one brings its box with it");
    f.run(1000.0);
    f.say(2, "and another one");
    let mut seen = HashSet::new();
    for _ in 0..240 {
        f.run(16.0);
        assert_eq!(solid(&f), 255);
        seen.extend(f.0.messages.iter().filter(|a| a.body.placed).map(|a| a.key));
    }
    assert_eq!(seen.len(), 2, "both had their turn");
}

/// Its mark says nothing while everybody comes from the same platform, unless somebody wants it all the same.
#[test]
fn the_mark_of_the_only_platform_is_not_shown() {
    let marks = |f: &Film| {
        let all = f.0.messages.iter().filter_map(|a| a.card.as_ref());
        all.flat_map(|c| &c.sprites).filter(|s| s.part == Part::Icon).count()
    };
    let status = |key: &str, platform: &str| json!({ "key": key, "platform": platform, "state": "ok" });
    let mut f = Film::new(json!({}));
    f.say(1, "hello");
    f.run(300.0);
    let shown = marks(&f);
    assert!(shown > 0, "nothing is known about the channels");
    f.0.event(
        "init",
        &json!({ "statuses": [status("twitch:a", "twitch"), status("twitch:b", "twitch"), status("app:x", "kick")] }),
        f.2,
    );
    f.run(300.0);
    assert_eq!(marks(&f), 0);
    f.0.event("status", &status("kick:c", "kick"), f.2);
    f.run(300.0);
    assert_eq!(marks(&f), shown);
    f.0.event("status-drop", &json!({ "key": "kick:c" }), f.2);
    f.run(300.0);
    assert_eq!(marks(&f), 0);
    f.0.set_design(Arc::new(Design::read(&json!({ "card": { "marks": "always" } }))), f.2);
    f.run(300.0);
    assert_eq!(marks(&f), shown);
}
