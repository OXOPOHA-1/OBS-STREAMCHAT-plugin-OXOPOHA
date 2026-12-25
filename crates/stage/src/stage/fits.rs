//! Every ready style in sources of all shapes: whatever size somebody gives the chat, what people write
//! can be read, stands in its box and is nowhere cut off.

use serde::Deserialize;
use serde_json::json;
use streamchat_text::Fonts;

use super::*;
use crate::design::Frame as Box;
use crate::flow::is_upright;
use crate::pictures::Fit;
use crate::presets;

const T: Now = 1_790_000_000_000.0;

/// Columns, thin strips, a camera, a whole screen.
const SIZES: [[u32; 2]; 8] =
    [[450, 700], [300, 800], [900, 220], [1764, 133], [1920, 145], [957, 274], [1920, 1080], [400, 300]];

/// How far a letter may reach over an edge, in pixels: some have tails, and outlines have soft ends.
const TOLERANCE: f32 = 4.0;

type Rect = [f32; 4];

/// The kinds of messages every style is tried with. The last one of each list is judged.
fn kinds() -> Vec<(&'static str, Vec<Value>)> {
    let long = "this one tells the whole story of how the last boss was beaten with a wooden sword, twice, \
                while the cat was asleep on the keyboard and nobody believed a single word of it";
    let text = |text: &str| json!([{ "t": "text", "v": text }]);
    let before = [("Ann", text("hello there")), ("Bob_the_builder", text("what a nice evening, isn't it"))];
    let event = |kind: &str, label: &str| json!({ "type": kind, "label": label, "value": 500 });
    let emote = json!({ "t": "emote", "name": "Wave", "url": "https://cdn.7tv.app/emote/wave/4x.webp" });
    let of = |name: &str, parts: Value, event: Value| {
        let mut all: Vec<Value> = before.iter().map(|(name, parts)| said(name, parts.clone(), Value::Null)).collect();
        all.push(said(name, parts, event));
        for (i, m) in all.iter_mut().enumerate() {
            m["id"] = json!(format!("m{i}"));
        }
        all
    };
    vec![
        ("an ordinary one", of("Carla", text("good luck with the boss"), Value::Null)),
        ("a long one", of("TheVeryLongNameOfSomebody", text(long), Value::Null)),
        ("a raid without a word", of("Diana", json!([]), event("raid", "Raid · 120 viewers"))),
        ("a donation", of("Generous_Eugene", text("for a new keyboard, this one is done"), event("donation", "$500"))),
        ("emotes only", of("Fred", json!([emote.clone(), emote.clone(), emote]), Value::Null)),
    ]
}

fn said(name: &str, parts: Value, event: Value) -> Value {
    let mut m = json!({ "platform": "twitch", "channel": "c", "ts": T as u64, "parts": parts,
                        "user": { "id": name, "name": name, "color": "#ff7a45", "badges": [] } });
    if !event.is_null() {
        m["event"] = event;
    }
    m
}

/// Draws one picture and brings what it asks for.
fn picture(s: &mut Stage, frame: &mut Frame, now: Now) {
    s.frame(now, frame);
    for want in s.take_wants() {
        let [w, h] = match want.fit {
            Fit::Height(h) => [h, h],
            Fit::Cover(w, h) | Fit::Inside(w, h) => [w, h],
        };
        s.picture(want.id, [w, h], &[vec![200; (w * h * 4) as usize]], &[100]);
    }
}

/// What is wrong with the newest message of a chat.
fn faults(s: &mut Stage, messages: &[Value], now: &mut Now) -> Vec<String> {
    let design = s.design.clone();
    let flow = &design.flow;
    let mut frame = Frame::default();
    let read = |m: &Value| Message::deserialize(m).unwrap();
    s.event("init", &json!({ "history": [] }), *now);
    // What moves by itself is watched on its way, everything else is there at once and only has to wait for
    // its pictures.
    let (watched, steps, each) = match flow.kind {
        FlowKind::Run | FlowKind::Lanes => (true, 400, 50.0),
        FlowKind::Fall => (true, 300, 33.0),
        _ => (false, 40, 100.0),
    };
    if watched {
        s.set_samples(Vec::new(), *now);
        for (i, m) in messages.iter().enumerate() {
            let mut m = m.clone();
            m["id"] = json!(format!("{now}-{i}"));
            s.event("msg", &m, *now);
        }
    } else {
        s.set_samples(messages.iter().map(read).collect(), *now);
    }
    let mut last = vec!["the newest message cannot be seen".to_string()];
    // For so many steps in a row nothing was wrong: a pile may need a moment until it has room.
    let mut good = 0;
    for _ in 0..steps {
        *now += each;
        picture(s, &mut frame, *now);
        let Some(newest) = s.messages.last().filter(|a| a.leaving.is_none() && a.body.shown() > 0.5) else { continue };
        let key = newest.key;
        if s.find(Some(Owner::Message(key)), Part::All, None).is_none_or(|hit| hit.owner != Owner::Message(key)) {
            continue;
        }
        let passes = passes_by(flow).then(|| usize::from(is_upright(flow)));
        let found = judge(s, key, passes);
        if passes.is_some() {
            // It is never all there at once: every moment counts, and one is enough to see it.
            if !found.is_empty() {
                return found;
            }
            last.clear();
            let gone = s.messages.last().is_none_or(|a| a.body.x.at + a.body.size[0] < s.size[0] as f32 * 0.6);
            if gone {
                break;
            }
        } else {
            last = found;
            good = if last.is_empty() { good + 1 } else { 0 };
            if good > if watched { 30 } else { 8 } {
                break;
            }
        }
    }
    last
}

/// Where a part of this message is, if it has one.
fn place(s: &Stage, owner: Owner, parts: &[Part]) -> Option<Rect> {
    let mut all: Option<Rect> = None;
    for (at, _) in s.drawn.iter().zip(&s.tags).filter(|(_, tag)| tag.0 == owner && parts.contains(&tag.1)) {
        for [x, y, _] in at {
            let r = all.get_or_insert([*x, *y, *x, *y]);
            *r = [r[0].min(*x), r[1].min(*y), r[2].max(*x), r[3].max(*y)];
        }
    }
    all
}

fn inside(r: Rect, around: Rect) -> bool {
    r[0] >= around[0] - TOLERANCE
        && r[1] >= around[1] - TOLERANCE
        && r[2] <= around[2] + TOLERANCE
        && r[3] <= around[3] + TOLERANCE
}

fn apart(a: Rect, b: Rect) -> bool {
    a[2] <= b[0] + TOLERANCE || b[2] <= a[0] + TOLERANCE || a[3] <= b[1] + TOLERANCE || b[3] <= a[1] + TOLERANCE
}

/// `passes`: the axis it goes by along, where it is cut off on its way in and out.
fn judge(s: &Stage, key: u64, passes: Option<usize>) -> Vec<String> {
    let mut wrong = Vec::new();
    let owner = Owner::Message(key);
    let [w, h] = s.size.map(|v| v as f32);
    let mut picture = [0.0, 0.0, w, h];
    if let Some(axis) = passes {
        (picture[axis], picture[axis + 2]) = (f32::MIN, f32::MAX);
    }
    let say = |what: &str, r: Rect| format!("{what} at {:?}", r.map(f32::round));
    let actor = s.messages.iter().find(|a| a.key == key).unwrap();
    let card = &actor.look.card;
    let written = [Part::Text, Part::Emote, Part::Title, Part::Name, Part::Value];
    let Some(all) = place(s, owner, &written) else { return vec!["nothing is written".into()] };
    if !inside(all, picture) {
        wrong.push(say("cut off by the edge of the picture:", all));
    }
    let rect = |a: &Actor| {
        let ([x, y], [w, h]) = ([a.body.x.at, a.body.y.at], a.body.size);
        [x, y, x + w, y + h]
    };
    let alone = matches!(s.design.flow.kind, FlowKind::Free | FlowKind::Orbit | FlowKind::Walk | FlowKind::Single);
    if alone && !inside(rect(actor), picture) {
        wrong.push(say("its box is cut off by the edge of the picture:", rect(actor)));
    }
    // In a pile and in a heap of stickers they may touch each other.
    if matches!(s.design.flow.kind, FlowKind::Free | FlowKind::Orbit | FlowKind::Lanes | FlowKind::Walk) {
        let here = |a: &&Actor| a.leaving.is_none() && a.body.placed && !a.body.out;
        for other in s.messages.iter().filter(here).filter(|a| a.key != key && !apart(rect(a), rect(actor))) {
            wrong.push(say("it lies on another message", rect(actor)) + &say(",", rect(other)));
        }
    }
    let text = place(s, owner, &[Part::Text, Part::Emote]);
    let name = place(s, owner, &[Part::Name]).filter(|_| !card.name.tag.on);
    let shows = |f: &Box| f.on && f.soft == 0.0 && f.alpha >= 30.0;
    let mut own = false;
    for (part, frame) in [(Part::Frame, &card.frame), (Part::Bubble, &card.bubble)] {
        let Some(around) = place(s, owner, &[part]).filter(|_| shows(frame)) else { continue };
        own = true;
        if let Some(text) = text.filter(|text| !inside(*text, around)) {
            wrong.push(say("the text", text) + &say(" is not in its box", around));
        }
        if let Some(name) = name.filter(|name| !inside(*name, around) && !apart(*name, around)) {
            wrong.push(say("the name", name) + &say(" lies across the edge of the box", around));
        }
    }
    // A box of the design that stands in the picture is there for the messages, unless these bring their own.
    for (i, layer) in s.design.scene.layers.iter().enumerate().filter(|_| !own) {
        if let (LayerKind::Frame, true) = (layer.kind, layer.on && shows(&layer.frame)) {
            let around = place(s, Owner::Layer(i), &[Part::Frame, Part::Layer]);
            let mut around = around.unwrap_or_else(|| panic!("no layer {}", layer.id));
            if let Some(axis) = passes {
                (around[axis], around[axis + 2]) = (f32::MIN, f32::MAX);
            }
            if !inside(all, around) {
                wrong.push(say("the message", all) + &say(&format!(" is not in the layer \"{}\"", layer.id), around));
            }
        }
    }
    if let Some(panel) = place(s, Owner::Panel, &[Part::Frame]).filter(|_| shows(&s.design.scene.panel))
        && !inside(all, panel)
    {
        wrong.push(say("the message", all) + &say(" is not in the box around the chat", panel));
    }
    wrong
}

#[test]
fn every_style_fits_into_sources_of_all_shapes() {
    // The style as it is, and the themes that change more than its colours.
    let mut designs: Vec<(String, Arc<Design>)> = Vec::new();
    for preset in presets::all() {
        let themes = preset.themes.iter().map(|t| format!("{}/{}", preset.id, t.id));
        for reference in std::iter::once(preset.id.to_string()).chain(themes) {
            let plain = |mut d: Design| {
                d.colors = Default::default();
                d
            };
            let design = plain(Design::read(&presets::find(&reference).unwrap().design()));
            let own = design.scene.emotes.alone;
            if !own && !designs.iter().any(|(_, d)| **d == design) {
                designs.push((reference, Arc::new(design)));
            }
        }
    }
    let kinds = kinds();
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get().clamp(2, 12));
    let some = |nth: usize| {
        let fonts = Arc::new(Mutex::new(Fonts::new()));
        let mut wrong = Vec::new();
        for (reference, design) in designs.iter().skip(nth).step_by(threads) {
            // One for all sizes: it knows the letters already.
            let mut s = Stage::new(fonts.clone());
            s.set_design(design.clone(), T);
            s.set_marking(true);
            let mut now = T;
            for size in SIZES {
                s.set_size(size);
                for (kind, messages) in &kinds {
                    for fault in faults(&mut s, messages, &mut now) {
                        wrong.push(format!("{reference} in {}x{}, {kind}: {fault}", size[0], size[1]));
                    }
                }
            }
        }
        wrong
    };
    let wrong: Vec<String> = std::thread::scope(|scope| {
        let parts: Vec<_> = (0..threads).map(|nth| scope.spawn(move || some(nth))).collect();
        parts.into_iter().flat_map(|part| part.join().unwrap()).collect()
    });
    assert!(wrong.is_empty(), "{} things are wrong:\n{}", wrong.len(), wrong.join("\n"));
}
