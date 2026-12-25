//! Somebody works on the design while messages are there: every little step of a slider is a design of its
//! own. Whatever they do, the chat has to look as if it had been opened with the last one.

use serde_json::json;

use super::*;
use crate::pictures::Fit;

const T: Now = 1_790_000_000_000.0;
const FLOWS: [&str; 9] = ["column", "row", "single", "free", "orbit", "run", "lanes", "walk", "fall"];
const SOURCE: [f32; 2] = [900.0, 640.0];

struct Desk {
    stage: Stage,
    frame: Frame,
    now: Now,
    said: u32,
}

impl Desk {
    fn new(design: &Value) -> Desk {
        let mut stage = Stage::new(crate::card::tests::fonts());
        stage.set_size(SOURCE.map(|v| v as u32));
        stage.set_design(Arc::new(Design::read(design)), T);
        stage.set_marking(true);
        stage.event("init", &json!({ "history": [] }), T);
        Desk { stage, frame: Frame::default(), now: T, said: 0 }
    }

    fn say(&mut self, text: &str) {
        self.said += 1;
        let (n, who) = (self.said, self.said % 7);
        let m = json!({ "id": format!("m{n}"), "platform": "twitch", "channel": "c", "ts": self.now as u64,
                        "user": { "id": format!("{who}"), "name": format!("User{who}"), "color": "#ff7a45", "badges": [] },
                        "parts": [{ "t": "text", "v": text }] });
        self.stage.event("msg", &m, self.now);
    }

    fn run(&mut self, ms: f64) {
        let end = self.now + ms;
        while self.now < end {
            self.now += 1000.0 / 60.0;
            self.stage.frame(self.now, &mut self.frame);
            for want in self.stage.take_wants() {
                let (Fit::Height(h) | Fit::Cover(_, h) | Fit::Inside(_, h)) = want.fit;
                self.stage.picture(want.id, [h, h], &[vec![200; (h * h * 4) as usize]], &[100]);
            }
        }
    }

    fn draft(&mut self, design: &Value) {
        self.stage.set_design(Arc::new(Design::read(design)), self.now);
    }

    fn there(&self) -> Vec<&Actor> {
        let there = |a: &&Actor| a.body.placed && a.leaving.is_none() && !a.body.dismissed && a.body.shown() > 0.5;
        self.stage.messages.iter().filter(there).collect()
    }

    fn body(&self, key: u64) -> &Body {
        &self.stage.messages.iter().find(|a| a.key == key).expect("it is still there").body
    }

    /// What must never be seen: messages on top of each other, or outside of the picture for good.
    fn check(&self, kind: &str, what: &str) {
        let there = self.there();
        assert!(!there.is_empty(), "{kind}, {what}: nobody is there");
        for (i, a) in there.iter().enumerate() {
            let [x, y] = [0.0, 90.0].map(|turn| extent(&corners(&a.body), turn));
            // Long strips go by, and what hangs in a column may be cut off at its far end.
            if !matches!(kind, "run" | "lanes" | "column" | "row") {
                let [w, h] = SOURCE;
                let inside = x[0] > -3.0 && x[1] < w + 3.0 && y[0] > -3.0 && y[1] < h + 3.0;
                assert!(inside, "{kind}, {what}: outside of the picture: {x:?} {y:?} {:?}", a.body);
            }
            for b in &there[i + 1..] {
                // Those that stand anywhere may cover a little of each other.
                let fine = if kind == "free" { share(&a.body, &b.body) < 0.21 } else { deep(&a.body, &b.body) < 3.0 };
                assert!(fine, "{kind}, {what}: one covers the other: {:?} {:?}", a.body, b.body);
            }
        }
    }
}

/// Upper left, upper right, lower left, lower right; a message is turned around its middle.
fn corners(b: &Body) -> [[f32; 2]; 4] {
    let (s, c) = b.turn.to_radians().sin_cos();
    let [w, h] = b.size.map(|v| v / 2.0);
    [(-w, -h), (w, -h), (-w, h), (w, h)].map(|(x, y)| [b.x.at + w + x * c - y * s, b.y.at + h + x * s + y * c])
}

/// Where it begins and ends when it is looked at from this direction.
fn extent(corners: &[[f32; 2]; 4], turn: f32) -> [f32; 2] {
    let (s, c) = turn.to_radians().sin_cos();
    let at = corners.map(|[x, y]| x * c + y * s);
    [at.into_iter().fold(f32::MAX, f32::min), at.into_iter().fold(f32::MIN, f32::max)]
}

/// How deep two messages are in each other.
fn deep(a: &Body, b: &Body) -> f32 {
    let (own, other) = (corners(a), corners(b));
    let along = |turn: f32| {
        let (p, q) = (extent(&own, turn), extent(&other, turn));
        p[1].min(q[1]) - p[0].max(q[0])
    };
    [a.turn, a.turn + 90.0, b.turn, b.turn + 90.0].into_iter().map(along).fold(f32::MAX, f32::min).max(0.0)
}

/// How much of the smaller one the other one covers when both are upright.
fn share(a: &Body, b: &Body) -> f32 {
    let [x, y] = [0.0, 90.0].map(|turn| {
        let (p, q) = (extent(&corners(a), turn), extent(&corners(b), turn));
        (p[1].min(q[1]) - p[0].max(q[0])).max(0.0)
    });
    x * y / (a.size[0] * a.size[1]).min(b.size[0] * b.size[1])
}

/// A design in which every message is a box around its text.
fn design(kind: &str, size: f32, pad: f32, width: f32, gap: f32) -> Value {
    json!({
        "flow": { "kind": kind, "gap": gap, "width": width, "max": 8, "life": 0, "speed": 60, "pad": 20, "spread": 100,
                  "from": if matches!(kind, "run" | "lanes") { "right" } else if kind == "fall" { "top" } else { "bottom" } },
        "card": { "bubble": { "on": true, "padX": pad, "padY": pad }, "text": { "face": { "size": size } } }
    })
}

/// Steps of a hand that drags an edge, there and back.
fn drags() -> Vec<[f32; 4]> {
    let steps = 24;
    let there = |k: u32| k as f32 / steps as f32;
    let mut all = Vec::new();
    all.extend((0..=steps).map(|k| [18.0 + 26.0 * there(k), 8.0, 40.0, 8.0]));
    all.extend((0..=steps).map(|k| [44.0, 8.0 + 24.0 * there(k), 40.0, 8.0]));
    all.extend((0..=steps).map(|k| [44.0, 32.0, 40.0 + 40.0 * there(k), 8.0]));
    all.extend((0..=steps).map(|k| [44.0, 32.0, 80.0 - 50.0 * there(k), 8.0 + 30.0 * there(k)]));
    all.extend((0..=steps).map(|k| [44.0 - 26.0 * there(k), 32.0 - 24.0 * there(k), 30.0 + 10.0 * there(k), 38.0]));
    all.extend((0..=steps).map(|k| [18.0, 8.0, 40.0, 38.0 - 30.0 * there(k)]));
    all
}

const WORDS: [&str; 5] = [
    "hello there",
    "what a nice evening, isn't it",
    "ha",
    "this one tells the whole story of how the last boss was beaten with a wooden sword",
    "good luck with the boss",
];

/// A chat in which a few people have written something.
fn busy(kind: &str) -> Desk {
    let mut desk = Desk::new(&design(kind, 18.0, 8.0, 40.0, 8.0));
    for text in WORDS.iter().chain(&WORDS[..3]) {
        desk.say(text);
        desk.run(if kind == "single" { 3000.0 } else { 700.0 });
    }
    if kind == "fall" {
        desk.run(3000.0);
    }
    desk
}

#[test]
fn a_design_that_changes_all_the_time_leaves_nothing_behind() {
    for kind in FLOWS {
        let mut desk = busy(kind);
        desk.check(kind, "before anything");
        for (k, [size, pad, width, gap]) in drags().into_iter().enumerate() {
            desk.draft(&design(kind, size, pad, width, gap));
            desk.run(33.0);
            if k % 25 == 24 {
                if kind == "fall" {
                    // It takes a while until things that have grown lie well again.
                    desk.run(6000.0);
                } else {
                    // What had no room has faded away, and what was pushed aside has got there.
                    desk.run(600.0);
                }
                desk.check(kind, &format!("after drag {}", k / 25));
            }
            if matches!(kind, "run" | "lanes") && k % 20 == 0 {
                desk.say("somebody else");
            }
        }
    }
}

#[test]
fn whoever_had_no_room_in_a_large_design_is_back_in_a_small_one() {
    for (kind, held) in ["free", "orbit", "fall", "walk"].into_iter().flat_map(|kind| [(kind, false), (kind, true)]) {
        let mut desk = busy(kind);
        let before = desk.there().len();
        let owner = Some(Owner::Message(desk.there().last().unwrap().key));
        desk.stage.set_watch(Some(Watch { owner, part: Part::Bubble, tell: Box::new(|_| {}) }));
        desk.stage.set_hold(held, desk.now);
        for size in [30.0, 45.0, 60.0] {
            desk.draft(&design(kind, size, 60.0, 80.0, 8.0));
            desk.run(4000.0);
            desk.check(kind, "large");
        }
        let large = desk.there().len();
        assert!(large < before || kind != "free", "{large} of {before}");
        desk.draft(&design(kind, 18.0, 8.0, 40.0, 8.0));
        desk.run(4000.0);
        let back = desk.there().len();
        assert!(back >= before - 1, "{kind}, held: {held}: {large} of {before}, then {back}");
        desk.check(kind, "small again");
    }
}

#[test]
fn a_pile_lies_as_before_when_what_was_pulled_is_put_back() {
    let of = |pad: f32| {
        let mut d = design("fall", 18.0, pad, 70.0, 8.0);
        d["flow"]["max"] = json!(30);
        d
    };
    let mut desk = Desk::new(&of(12.0));
    for text in WORDS.iter().cycle().take(14) {
        desk.say(text);
        desk.run(900.0);
    }
    desk.run(3000.0);
    let places = |desk: &Desk| {
        // The number decides which of several colours it has.
        let place = |a: &&Actor| ((a.line.id.clone(), a.number), corners(&a.body));
        desk.there().iter().map(place).collect::<Vec<_>>()
    };
    let before = places(&desk);
    let owner = Some(Owner::Message(desk.there().last().unwrap().key));
    desk.stage.set_watch(Some(Watch { owner, part: Part::Bubble, tell: Box::new(|_| {}) }));
    desk.stage.set_hold(true, desk.now);
    let mut fewest = usize::MAX;
    for k in 1..=30 {
        desk.draft(&of(12.0 + 2.0 * k as f32));
        desk.run(34.0);
        fewest = fewest.min(desk.there().len());
        desk.check("fall", "pulled");
    }
    assert!(fewest + 3 < before.len(), "{fewest} of {}: there was no room for all of them", before.len());
    desk.draft(&of(12.0));
    desk.run(34.0);
    let after = places(&desk);
    assert_eq!(after.iter().map(|a| &a.0).collect::<Vec<_>>(), before.iter().map(|a| &a.0).collect::<Vec<_>>());
    for ((id, now), (_, was)) in after.iter().zip(&before) {
        let off = now.iter().zip(was).map(|(p, q)| (p[0] - q[0]).hypot(p[1] - q[1])).fold(0.0, f32::max);
        assert!(off < 1.0, "{id:?} is {off} away from its place");
    }
    desk.stage.set_hold(false, desk.now);
    desk.run(3000.0);
    assert!(desk.there().len() + 1 >= before.len(), "they stay: {} of {}", desk.there().len(), before.len());
    desk.check("fall", "let go");
}

#[test]
fn a_chat_that_is_held_stands_still_and_shows_every_change_at_once() {
    for kind in FLOWS {
        let mut desk = busy(kind);
        desk.run(400.0);
        let key = {
            let there = desk.there();
            // One that has room to grow wherever it is.
            there.iter().min_by(|a, b| a.body.size[0].total_cmp(&b.body.size[0])).unwrap().key
        };
        let owner = Owner::Message(key);
        let told = Arc::new(Mutex::new(None::<Hit>));
        let tell = {
            let told = told.clone();
            Box::new(move |hit| *told.lock().unwrap() = hit)
        };
        desk.stage.set_watch(Some(Watch { owner: Some(owner), part: Part::Bubble, tell }));
        desk.stage.set_hold(true, desk.now);
        desk.run(50.0);
        let start = desk.body(key).clone();
        desk.run(3000.0);
        assert_eq!(corners(desk.body(key)), corners(&start), "{kind}: time goes by");
        // The corners that have not moved since the beginning.
        let mut same = [true; 4];
        let mut pinned = 0;
        for (k, [size, pad, width, _]) in drags().into_iter().enumerate() {
            desk.draft(&design(kind, size, pad, width, 8.0));
            desk.run(17.0);
            let now = corners(desk.body(key));
            if kind != "single" {
                for i in 0..4 {
                    let off = (0..2).map(|a| (now[i][a] - corners(&start)[i][a]).abs()).fold(0.0, f32::max);
                    same[i] &= off < 1.6;
                }
                pinned += 1;
            }
            let hit = told.lock().unwrap().clone().expect("the frame of the part goes with it");
            assert_eq!(hit.owner, owner, "{kind}");
            if kind != "fall" {
                let b = desk.body(key);
                let [l, t, r, d] = hit.around;
                let inside = l >= b.x.at - 2.0
                    && t >= b.y.at - 2.0
                    && r <= b.x.at + b.size[0] + 2.0
                    && d <= b.y.at + b.size[1] + 2.0;
                assert!(inside, "{kind} {k}: the frame {:?} is not where the message is: {b:?}", hit.around);
            }
            if k % 8 == 0 {
                desk.check(kind, &format!("held, step {k}"));
            }
        }
        assert!(kind == "single" || same.iter().any(|same| *same), "{kind}: no corner has kept its place in {pinned}");
        // New messages wait until the hand lets go, and nothing jumps then.
        let held = desk.body(key).clone();
        let count = desk.there().len();
        desk.say("somebody writes meanwhile");
        desk.run(20_000.0);
        assert_eq!(desk.there().len(), count, "{kind}");
        assert_eq!(desk.stage.next_change(desk.now), None, "{kind}: nothing is going to happen");
        desk.stage.set_hold(false, desk.now);
        desk.now += 17.0;
        desk.stage.frame(desk.now, &mut desk.frame);
        let b = desk.body(key);
        let jump = (b.x.at - held.x.at).hypot(b.y.at - held.y.at);
        // It may set out for another place, but it is not there at once.
        assert!(jump < 45.0, "{kind}: it jumps by {jump}");
        desk.run(4500.0);
        // What was said meanwhile has gone by where messages go by, and has been read where there is one at a time.
        let missed = matches!(kind, "run" | "lanes" | "single");
        assert!(missed || desk.stage.messages.iter().any(|a| a.line.id == "m9"), "{kind}: it is lost");
        desk.run(2000.0);
        desk.check(kind, "let go");
    }
}

#[test]
fn a_message_that_is_held_on_its_way_into_the_pile_chases_nobody_away() {
    let mut desk = busy("fall");
    let before = desk.there().len();
    desk.say("just coming in");
    desk.run(100.0);
    let newest = desk.there().last().unwrap().key;
    assert!(desk.body(newest).y.at < 0.0, "it is not in the picture yet");
    let owner = Some(Owner::Message(newest));
    desk.stage.set_watch(Some(Watch { owner, part: Part::Bubble, tell: Box::new(|_| {}) }));
    desk.stage.set_hold(true, desk.now);
    for k in 0..12 {
        desk.draft(&design("fall", 18.0, 8.0 + k as f32 / 4.0, 40.0, 8.0));
        desk.run(17.0);
    }
    assert!(desk.there().len() >= before, "{} of {before}", desk.there().len());
}

#[test]
fn a_message_that_somebody_is_at_work_on_does_not_run_out_of_time() {
    let of = |size: f32| {
        json!({ "flow": { "kind": "free", "life": 8 }, "motion": { "leave": { "ms": 300, "alpha": 0 } },
                "card": { "bubble": { "on": true }, "text": { "face": { "size": size } } } })
    };
    let mut desk = Desk::new(&of(20.0));
    desk.say("in eight seconds it is gone");
    desk.run(6000.0);
    let key = desk.there()[0].key;
    desk.stage.set_watch(Some(Watch { owner: Some(Owner::Message(key)), part: Part::Bubble, tell: Box::new(|_| {}) }));
    desk.stage.set_hold(true, desk.now);
    for k in 0..60 {
        desk.draft(&of(20.0 + k as f32));
        desk.run(1000.0);
        assert_eq!(desk.there().len(), 1, "{k}");
    }
    desk.stage.set_hold(false, desk.now);
    desk.run(1500.0);
    assert_eq!(desk.there().len(), 1, "it has the rest of its time");
    desk.run(1500.0);
    assert!(desk.there().is_empty());
}

#[test]
fn a_message_that_is_held_stays_alive_whatever_the_design_does() {
    for kind in FLOWS {
        let mut desk = busy(kind);
        let key = desk.there()[0].key;
        let owner = Some(Owner::Message(key));
        desk.stage.set_watch(Some(Watch { owner, part: Part::Bubble, tell: Box::new(|_| {}) }));
        desk.stage.set_hold(true, desk.now);
        for other in FLOWS {
            for max in [8, 1, 3] {
                let mut d = design(other, 60.0, 30.0, 40.0, 8.0);
                d["flow"]["max"] = json!(max);
                desk.draft(&d);
                desk.run(34.0);
                let b = desk
                    .stage
                    .messages
                    .iter()
                    .find(|a| a.key == key)
                    .map(|a| (a.leaving.is_some(), a.kept, a.body.clone()));
                assert!(desk.there().iter().any(|a| a.key == key), "from {kind} to {other}, {max} at most {b:?}");
            }
        }
        desk.draft(&design(kind, 18.0, 8.0, 40.0, 8.0));
        desk.run(34.0);
        desk.stage.set_hold(false, desk.now);
        desk.run(4000.0);
        desk.say("life goes on");
        desk.run(3500.0);
        desk.check(kind, "let go");
    }
}
