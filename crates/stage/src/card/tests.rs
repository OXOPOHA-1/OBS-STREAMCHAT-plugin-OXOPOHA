use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use serde_json::{Value, json};
use streamchat_core::model::Platform;
use streamchat_text::Fonts;

use super::*;
use crate::atlas::Atlas;
use crate::chat::{Badge, Event, Line, Picture, Piece, Size};
use crate::colors::Ramps;
use crate::design::{Card, EventClass, Node};
use crate::glyphs::Glyphs;
use crate::pictures::Pictures;

/// The fonts of this computer and those that come with the plugin.
pub(crate) fn all_fonts() -> Fonts {
    let mut fonts = Fonts::new();
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/fonts");
    for file in std::fs::read_dir(folder).unwrap().map(|f| f.unwrap().path()) {
        if file.extension().is_some_and(|e| e == "ttf") {
            assert!(!fonts.add(std::fs::read(&file).unwrap()).is_empty(), "{file:?}");
        }
    }
    fonts
}

/// All of them, looked for once.
pub(crate) fn fonts() -> Arc<Mutex<Fonts>> {
    static FONTS: OnceLock<Arc<Mutex<Fonts>>> = OnceLock::new();
    FONTS.get_or_init(|| Arc::new(Mutex::new(all_fonts()))).clone()
}

pub(crate) fn line(name: &str, text: &str) -> Line {
    Line {
        id: "1".into(),
        platform: Platform::Twitch,
        name: name.into(),
        person: 7,
        color: [120, 200, 255],
        color_on_light: [20, 60, 120],
        roles: Vec::new(),
        badges: Vec::new(),
        avatar: None,
        pieces: vec![Piece::Text(text.into())],
        reply: None,
        via: None,
        event: None,
        action: false,
        time: "18:05".into(),
        mention: None,
        low: text.to_lowercase(),
        letters: text.chars().count() as u32,
        emotes_only: false,
        loud: false,
    }
}

fn emote(name: &str) -> Piece {
    let url = format!("https://cdn.7tv.app/emote/{name}/4x.webp").into();
    Piece::Picture(Picture { url, name: name.into(), char: None, size: Size::Emote })
}

struct Bench {
    fonts: Arc<Mutex<Fonts>>,
    glyphs: Glyphs,
    atlas: Atlas,
    pictures: Pictures,
    ramps: Ramps,
    now: f64,
}

impl Bench {
    fn new() -> Bench {
        Bench {
            fonts: fonts(),
            glyphs: Glyphs::default(),
            atlas: Atlas::default(),
            pictures: Pictures::default(),
            ramps: Ramps::default(),
            now: 0.0,
        }
    }

    fn build(&mut self, line: &Line, card: Value, width: f32) -> Result<Built, NotYet> {
        self.ordered(line, card, |o| o.width = width)
    }

    fn ordered<'a>(&mut self, line: &'a Line, card: Value, with: impl FnOnce(&mut Order<'a>)) -> Result<Built, NotYet> {
        // A test's card may live for ever.
        let card: &'a Card = Box::leak(Box::new(Card::read(&card)));
        let fonts = self.fonts.clone();
        let mut fonts: MutexGuard<'_, Fonts> = fonts.lock().unwrap();
        let mut order = Order {
            line,
            card,
            count: 1,
            number: 1,
            who: 1,
            scale: 1.0,
            width: 400.0,
            high: f32::MAX,
            hug: false,
            apart: false,
            patient: true,
            right: false,
            joined: false,
            followed: false,
            sole: false,
            open: true,
            panel: None,
            free: 1000.0,
            counter: None,
        };
        with(&mut order);
        let mut tools = Tools {
            fonts: &mut fonts,
            glyphs: &mut self.glyphs,
            atlas: &mut self.atlas,
            pictures: &mut self.pictures,
            ramps: &mut self.ramps,
            glass: true,
            now: self.now,
        };
        build(&mut tools, &order)
    }
}

/// The box around everything that belongs to a part.
fn around(b: &Built, part: Part) -> [f32; 4] {
    let mut all = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for s in b.sprites.iter().filter(|s| s.part == part) {
        let r = s.quad.bounds();
        all = [all[0].min(r[0]), all[1].min(r[1]), all[2].max(r[2]), all[3].max(r[3])];
    }
    all
}

#[test]
fn a_message_fills_the_width_or_hugs_its_text() {
    let mut b = Bench::new();
    let wide = b.build(&line("Ann", "hi"), json!({}), 400.0).unwrap();
    assert_eq!(wide.size[0], 400.0);
    let slim = b.build(&line("Ann", "hi"), json!({ "frame": { "fit": "hug" } }), 400.0).unwrap();
    assert!(slim.size[0] < 120.0, "{:?}", slim.size);
    assert_eq!(slim.size[1], wide.size[1]);
    // Name above, text below, both inside the box.
    let (name, text) = (around(&slim, Part::Name), around(&slim, Part::Text));
    assert!(name[3] < text[3] && name[1] < text[1]);
    assert!(text[0] >= 0.0 && text[2] <= slim.size[0] && text[3] <= slim.size[1]);
    let long = b.build(&line("Ann", &"many words ".repeat(30)), json!({ "frame": { "fit": "hug" } }), 400.0).unwrap();
    assert!(long.size[0] <= 400.0 && long.size[1] > 100.0);
}

#[test]
fn every_plan_puts_the_name_where_it_belongs() {
    let mut b = Bench::new();
    let text = "a longer message that needs more than one line in a narrow source";
    let of = |b: &mut Bench, plan: &str| b.build(&line("Ann", text), json!({ "plan": plan }), 300.0).unwrap();
    let one = of(&mut b, "line");
    assert!(around(&one, Part::Text)[1] < around(&one, Part::Name)[3], "in the same line");
    let columns = of(&mut b, "columns");
    let (name, words) = (around(&columns, Part::Name), around(&columns, Part::Text));
    assert!(name[2] <= words[0], "{name:?} {words:?}");
    let side = of(&mut b, "side");
    let (face, name) = (around(&side, Part::Avatar), around(&side, Part::Name));
    assert!(face[2] <= name[0], "{face:?} {name:?}");
    for c in [one, columns, side] {
        let t = around(&c, Part::Text);
        assert!(t[2] <= 300.0 && t[3] <= c.size[1], "{t:?} {:?}", c.size);
    }
}

#[test]
fn letters_and_words_are_numbered_through() {
    let mut b = Bench::new();
    let c = b.build(&line("Ann", "one two"), json!({ "parts": ["icon", "name"] }), 400.0).unwrap();
    // The platform, three letters of the name, six of the text.
    assert_eq!((c.letter_count.all, c.letter_count.name, c.letter_count.text), (10, 3, 6));
    assert_eq!((c.word_count.all, c.word_count.name, c.word_count.text), (4, 1, 2));
    let numbers: Vec<u32> = c.letters.iter().map(|l| l.number).collect();
    assert_eq!(numbers, (0..10).collect::<Vec<_>>());
    assert!(c.sprites.iter().filter(|s| s.part == Part::Text).all(|s| (s.letter as usize) < c.letters.len()));
    assert!(c.sprites.iter().filter(|s| s.part == Part::Frame).all(|s| s.letter == ALONE));
}

#[test]
fn a_message_waits_for_its_emotes_but_not_for_ever() {
    let mut b = Bench::new();
    let mut l = line("Ann", "look");
    l.pieces.push(emote("cat"));
    l.pieces.push(emote("lost"));
    assert!(b.build(&l, json!({}), 400.0).is_err());
    let wants = b.pictures.take_wants();
    assert_eq!(wants.len(), 2);
    b.now = 500.0;
    let c = b.build(&l, json!({}), 400.0).unwrap();
    assert_eq!(c.open.len(), 2);
    let crate::pictures::Fit::Height(high) = wants[0].fit else { panic!() };
    assert_eq!(high, 31);
    b.pictures.here(wants[0].id, [62, 31], &[vec![9; 62 * 31 * 4]], &[100], &mut b.atlas);
    b.pictures.failed(wants[1].id);
    let c = b.build(&l, json!({}), 400.0).unwrap();
    assert_eq!(c.open, [wants[1].id], "it may still come");
    let film: Vec<_> = c.sprites.iter().filter(|s| matches!(s.skin, Skin::Film(_))).collect();
    assert_eq!(film.len(), 1);
    let r = film[0].quad.bounds();
    assert_eq!((r[2] - r[0], r[3] - r[1]), (64.0, 33.0), "one pixel of room on every side");
    // What cannot be shown is written.
    assert_eq!(c.letter_count.text, 4 + 1 + 4);
}

#[test]
fn emotes_do_not_push_the_lines_apart() {
    let mut b = Bench::new();
    let plain = b.build(&line("Ann", "look"), json!({}), 400.0).unwrap();
    let mut l = line("Ann", "look");
    l.pieces.push(emote("cat"));
    let _ = b.build(&l, json!({}), 400.0);
    for w in b.pictures.take_wants() {
        b.pictures.here(w.id, [31, 31], &[vec![9; 31 * 31 * 4]], &[100], &mut b.atlas);
    }
    let with = b.build(&l, json!({}), 400.0).unwrap();
    assert!(with.size[1] - plain.size[1] <= 2.0, "{:?} {:?}", with.size, plain.size);
}

#[test]
fn donations_have_a_title_and_repeats_have_no_name() {
    let mut b = Bench::new();
    let mut l = line("Ann", "hi");
    l.event =
        Some(Event { class: EventClass::Paid, label: "Super Chat · 500 ₽".into(), color: Some([255, 202, 40]) });
    let c = b.build(&l, json!({}), 400.0).unwrap();
    let (title, name) = (around(&c, Part::Title), around(&c, Part::Name));
    assert!(title[1] < name[1] && title[0] < title[2]);
    let c = b.ordered(&line("Ann", "gg"), json!({}), |o| o.count = 12).unwrap();
    assert!(!c.sprites.iter().any(|s| s.part == Part::Name));
    assert!(c.sprites.iter().any(|s| s.part == Part::Count));
}

#[test]
fn a_combo_keeps_its_number_together() {
    let mut b = Bench::new();
    let face = crate::design::Face { size: 30.0, ..Default::default() };
    let l = line("Ann", &"the same words again and again ".repeat(6));
    let card = json!({ "parts": [], "plan": "line", "maxLines": 2 });
    let c = b
        .ordered(&l, card, |o| {
            o.counter = Some(Counter { count: 128, face: &face, color: Some([255, 0, 0, 255]), bar: true })
        })
        .unwrap();
    let number = c.counter.unwrap();
    let digits: Vec<_> = c.sprites.iter().filter(|s| s.part == Part::Count).collect();
    assert_eq!(digits.len(), 4);
    assert!(digits.iter().all(|s| s.letter == number && s.quad.tint == [255, 0, 0, 255]));
    let (text, count) = (around(&c, Part::Text), around(&c, Part::Count));
    assert!(text[2] <= count[0] && count[2] <= 400.0, "{text:?} {count:?}");
    assert!(c.bar.is_some());
}

#[test]
fn the_edge_of_a_combo_has_the_colour_of_its_number() {
    let mut b = Bench::new();
    let green = crate::design::Face { paint: crate::design::Paint::hex("#7dfc8a"), ..Default::default() };
    let card = json!({ "parts": [], "frame": { "on": true, "border": 2, "borderPaint": "event", "borderAlpha": 100 } });
    for (hotter, wanted) in [(None, [125, 252, 138]), (Some([255, 77, 77, 255]), [255, 77, 77])] {
        let c = b
            .ordered(&line("Ann", "gg"), card.clone(), |o| {
                o.counter = Some(Counter { count: 3, face: &green, color: hotter, bar: false })
            })
            .unwrap();
        let edge = c.sprites.iter().find(|s| s.part == Part::Frame && s.quad.line > 0.0).expect("there is an edge");
        assert_eq!(edge.quad.tint[..3], wanted);
    }
}

#[test]
fn the_number_of_a_combo_is_never_on_a_box_of_its_own_colour() {
    let mut b = Bench::new();
    let number = [125, 252, 138, 255];
    let face = crate::design::Face { paint: crate::design::Paint::hex("#7dfc8a"), ..Default::default() };
    let card = json!({ "parts": [], "frame": { "on": true, "alpha": 100, "paint": "event" } });
    for hotter in [None, Some(number)] {
        let counter = Counter { count: 3, face: &face, color: hotter, bar: false };
        let c = b.ordered(&line("Ann", "gg"), card.clone(), |o| o.counter = Some(counter)).unwrap();
        let of = c.sprites.iter().find(|s| s.part == Part::Frame).expect("there is a box");
        assert_ne!(of.quad.tint[..3], number[..3]);
    }
}

#[test]
fn badges_come_as_pictures_or_as_own_marks() {
    let mut b = Bench::new();
    let mut l = line("Ann", "hi");
    l.badges = vec![
        Badge { kind: "moderator".into(), picture: None },
        Badge { kind: "subscriber".into(), picture: Some("https://static-cdn.jtvnw.net/badges/v1/x/3".into()) },
        Badge { kind: "unheard-of".into(), picture: None },
    ];
    let c = b.build(&l, json!({ "parts": ["badges", "name"] }), 400.0).unwrap();
    let badges: Vec<_> = c.sprites.iter().filter(|s| s.part == Part::Badge).collect();
    assert_eq!(badges.len(), 2);
    assert_eq!(badges.iter().filter(|s| matches!(s.skin, Skin::Film(_))).count(), 1);
    let c = b.build(&l, json!({ "parts": ["badges", "name"], "badge": { "ink": "paint" } }), 400.0).unwrap();
    assert_eq!(c.sprites.iter().filter(|s| s.part == Part::Badge && matches!(s.skin, Skin::Mask(_))).count(), 2);
}

#[test]
fn boxes_of_all_kinds_stay_around_their_content() {
    let mut b = Bench::new();
    for tail in ["none", "left", "right", "topLeft", "top", "topRight", "bottomLeft", "bottom", "bottomRight"] {
        for sharp in [json!([]), json!(["bottomLeft"])] {
            let card = json!({ "frame": { "fit": "hug", "tail": tail, "sharp": sharp, "border": 2, "stripe": "left",
                "shadow": { "alpha": 50, "spread": 4 }, "glow": { "size": 10 }, "edge": "double", "washAlpha": 20 } });
            let c = b.build(&line("Ann", "a few words"), card, 400.0).unwrap();
            let t = around(&c, Part::Text);
            assert!(t[0] > 0.0 && t[1] > 0.0 && t[2] < c.size[0] && t[3] < c.size[1], "{tail} {t:?} {:?}", c.size);
            assert!(c.reach[0] < 0.0 && c.reach[3] > c.size[1]);
            assert!(c.sprites.iter().all(|s| s.quad.at.iter().flatten().all(|v| v.is_finite())));
        }
    }
}

#[test]
fn shadows_stay_out_of_boxes_one_can_see_through() {
    use streamchat_draw::Kind;
    let mut b = Bench::new();
    let mut kinds = |alpha: u32, sharp: Value| {
        let shadow = json!({ "alpha": 50, "x": 3, "y": 4, "spread": 2 });
        let card = json!({ "frame": { "alpha": alpha, "radius": 9, "sharp": sharp, "sharpRadius": 2, "shadow": shadow,
            "inner": { "alpha": 30, "y": 1, "spread": 1 } } });
        let c = b.build(&line("Ann", "hi"), card, 400.0).unwrap();
        let of = |kind: Kind| c.sprites.iter().filter(|s| s.quad.kind == kind).map(|s| s.quad.cut).collect::<Vec<_>>();
        [of(Kind::Blur), of(Kind::Halo), of(Kind::Inset)]
    };
    let [blur, halo, inset] = kinds(60, json!([]));
    assert_eq!((blur.len(), halo, inset), (0, vec![[-3.0, -4.0, 2.0, 9.0]], vec![[0.0, -1.0, -1.0, 9.0]]));
    let [blur, halo, _] = kinds(100, json!([]));
    assert_eq!((blur.len(), halo.len()), (1, 0));
    // A corner of its own: four quarters, each with the corner of the box.
    let [_, halo, inset] = kinds(60, json!(["topRight"]));
    assert_eq!(halo.iter().map(|c| c[3]).collect::<Vec<_>>(), [9.0, 2.0, 9.0, 9.0]);
    assert_eq!(inset.len(), 4);
}

#[test]
fn boxes_of_signs_are_as_high_as_those_of_words() {
    let mut b = Bench::new();
    let card = json!({ "frame": { "on": false }, "text": { "cell": { "on": true }, "cellBy": "word" } });
    let c = b.build(&line("Ann", "привет 👋 всем"), card, 400.0).unwrap();
    let high = |s: &Sprite| s.quad.half[1];
    let boxes: Vec<f32> = c.sprites.iter().filter(|s| s.part == Part::Text && s.skin == Skin::None).map(high).collect();
    assert_eq!(boxes.len(), 3);
    assert!(boxes.iter().all(|h| (h - boxes[0]).abs() <= 1.0), "{boxes:?}");
}

#[test]
fn a_label_with_a_box_is_one_thing_in_the_line() {
    let mut b = Bench::new();
    let card = json!({ "plan": "line", "name": { "tag": { "on": true, "paint": "#333333" }, "turn": -4 } });
    let c = b.build(&line("Ann", "hi there"), card, 400.0).unwrap();
    let boxes = c.sprites.iter().filter(|s| s.part == Part::Name && s.skin == Skin::None).count();
    assert_eq!(boxes, 1);
    assert_eq!(c.letter_count.name, 3);
    assert!(around(&c, Part::Name)[2] < around(&c, Part::Text)[2]);
}

#[test]
fn nothing_makes_a_card_impossible() {
    let mut b = Bench::new();
    let texts = ["", " ", "\u{200b}", "\n\n\n", "a\u{fffc}b", "🏳️‍🌈".repeat(80).as_str(), "م".repeat(300).as_str()]
        .map(String::from);
    let cards: HashMap<&str, Value> = HashMap::from([
        ("line", json!({ "plan": "line" })),
        ("columns", json!({ "plan": "columns", "nameWidth": 80 })),
        ("side", json!({ "plan": "side", "avatar": { "size": 400 } })),
        ("huge", json!({ "text": { "face": { "size": 300, "outline": 24, "bend": 100 } } })),
        ("bubble", json!({ "bubble": { "on": true, "tail": "topRight" }, "lines": "end" })),
        ("over", json!({ "plan": "over", "avatar": { "size": 400 }, "head": { "on": true } })),
        (
            "cells",
            json!({ "text": { "cell": { "on": true }, "cellBy": "letter" }, "parts": ["name", "space", "time"] }),
        ),
    ]);
    for text in &texts {
        for (name, card) in &cards {
            for width in [16.0, 90.0, 500.0] {
                let c = b.build(&line("Ann", text), card.clone(), width).unwrap();
                assert!(c.size[0] >= 1.0 && c.size[1] >= 1.0 && c.size[1] < 200_000.0, "{name} {width} {:?}", c.size);
                assert!(c.sprites.iter().all(|s| s.quad.at.iter().flatten().all(|v| v.is_finite())), "{name}");
            }
        }
    }
}

#[test]
fn several_in_a_row_show_the_name_once() {
    let mut b = Bench::new();
    let of = |b: &mut Bench, card: Value, joined| b.ordered(&line("Ann", "hi"), card, |o| o.joined = joined).unwrap();
    let first = of(&mut b, json!({ "join": true }), false);
    let next = of(&mut b, json!({ "join": true }), true);
    assert!(!next.sprites.iter().any(|s| s.part == Part::Name) && next.size[1] < first.size[1] * 0.8);
    assert_eq!(of(&mut b, json!({}), true).size, first.size, "only where it is wanted");
    // Next to the picture of the writer the text stays where it was.
    let side = json!({ "plan": "side", "join": true });
    let (first, next) = (of(&mut b, side.clone(), false), of(&mut b, side, true));
    assert_eq!(around(&first, Part::Text)[0], around(&next, Part::Text)[0]);
    assert!(!next.sprites.iter().any(|s| s.part == Part::Avatar) && next.size[1] < first.size[1]);
}

#[test]
fn the_other_side_is_a_mirror() {
    let mut b = Bench::new();
    let card = json!({ "plan": "side", "frame": { "fit": "hug", "tail": "left", "stripe": "left" } });
    let left = b.build(&line("Ann", "hi there"), card.clone(), 400.0).unwrap();
    let right = b.ordered(&line("Ann", "hi there"), card.clone(), |o| o.right = true).unwrap();
    assert_eq!(left.size, right.size);
    assert!(around(&left, Part::Avatar)[2] <= around(&left, Part::Text)[0]);
    assert!(around(&right, Part::Avatar)[0] >= around(&right, Part::Text)[2]);
    let mut same = card;
    same["mirror"] = json!(false);
    let same = b.ordered(&line("Ann", "hi there"), same, |o| o.right = true).unwrap();
    assert_eq!(around(&same, Part::Avatar), around(&left, Part::Avatar));
}

#[test]
fn free_space_sends_the_rest_to_the_far_end() {
    let mut b = Bench::new();
    let of = |b: &mut Bench, parts: Value| b.build(&line("Ann", "hi"), json!({ "parts": parts }), 400.0).unwrap();
    let near = of(&mut b, json!(["name", "time"]));
    let far = of(&mut b, json!(["name", "space", "time"]));
    assert_eq!(around(&near, Part::Name), around(&far, Part::Name));
    assert!(around(&near, Part::Time)[2] < 120.0);
    let end = around(&far, Part::Time)[2];
    assert!(end > 384.0 && end <= 392.0, "{end}");
}

#[test]
fn lines_words_and_letters_have_boxes_of_their_own() {
    let mut b = Bench::new();
    let text = "some words that need a second line";
    for (by, least, most) in [("line", 2, 2), ("word", 7, 7), ("letter", 28, 28)] {
        let card =
            json!({ "text": { "cell": { "on": true, "paint": "#000000", "padX": 5, "padY": 3 }, "cellBy": by } });
        let c = b.build(&line("Ann", text), card, 240.0).unwrap();
        let boxes: Vec<_> = c.sprites.iter().filter(|s| s.part == Part::Text && s.skin == Skin::None).collect();
        assert!((least..=most).contains(&boxes.len()), "{by}: {}", boxes.len());
        assert_eq!(boxes.iter().all(|s| s.letter == ALONE), by == "line");
        for (i, x) in boxes.iter().enumerate() {
            for y in boxes[i + 1..].iter().filter(|_| by == "line") {
                let (x, y) = (x.quad.bounds(), y.quad.bounds());
                assert!(x[3] <= y[1] + 2.01, "two layers of one colour: {x:?} {y:?}");
            }
        }
    }
}

#[test]
fn decorations_belong_to_the_box_and_not_to_the_text() {
    let mut b = Bench::new();
    let plain = b.build(&line("Ann", "hi"), json!({}), 400.0).unwrap();
    let decor = json!({ "decor": [
        { "id": "a", "text": "★", "at": "topRight", "turn": 20 },
        { "id": "b", "text": "♥", "at": "bottomLeft", "behind": true },
        { "id": "c", "image": "https://example.test/ears.png", "at": "top" },
        { "id": "d", "text": "x", "on": false }
    ] });
    let c = b.build(&line("Ann", "hi"), decor, 400.0).unwrap();
    assert_eq!((c.size, c.letter_count.all), (plain.size, plain.letter_count.all));
    let own: Vec<usize> = (0..c.sprites.len()).filter(|i| c.sprites[*i].part == Part::Decor).collect();
    assert_eq!(own.len(), 2);
    assert!(own[0] == 0 && own[1] == c.sprites.len() - 1, "one behind the box, one on it: {own:?}");
    let star = c.sprites[own[1]].quad.bounds();
    assert!(star[0] < 400.0 && star[2] > 400.0 && star[1] < 0.0 && star[3] > 0.0, "on the corner: {star:?}");
    assert_eq!(c.open.len(), 1);
    b.pictures.take_wants().iter().for_each(|w| {
        b.pictures.here(w.id, [64, 32], &[vec![9; 64 * 32 * 4]], &[100], &mut b.atlas);
    });
}

#[test]
fn the_line_with_the_name_can_have_a_box_and_the_title() {
    let mut b = Bench::new();
    let mut l = line("Ann", "hi there");
    l.event = Some(Event { class: EventClass::Paid, label: "500 ₽".into(), color: None });
    let card = |fit: &str| json!({ "parts": ["name", "space", "title"], "head": { "on": true, "fit": fit, "paint": "#222222" } });
    let c = b.build(&l, card("wide"), 400.0).unwrap();
    let (head, name, title) = (around(&c, Part::Head), around(&c, Part::Name), around(&c, Part::Title));
    assert!(head[0] < name[0] && head[1] < name[1] && head[3] > name[3] && head[2] > title[2]);
    assert!(title[1] < name[3] && title[0] > name[2], "in one line");
    assert!(around(&c, Part::Text)[1] > name[3]);
    let slim = b.build(&line("Ann", "hi there"), card("hug"), 400.0).unwrap();
    assert!(around(&slim, Part::Head)[2] < 120.0);
}

#[test]
fn the_writer_can_stand_below_what_they_say() {
    let mut b = Bench::new();
    let card = json!({ "plan": "over", "lines": "center", "avatar": { "size": 60 }, "frame": { "on": false, "fit": "hug" },
                       "bubble": { "on": true, "tail": "bottom" } });
    let c = b.build(&line("Ann", "a few words"), card, 400.0).unwrap();
    let (text, face, name) = (around(&c, Part::Text), around(&c, Part::Avatar), around(&c, Part::Name));
    assert!(text[3] < face[1] && face[3] <= name[3] && face[1] < name[1], "{text:?} {face:?} {name:?}");
    let middle = |r: [f32; 4]| (r[0] + r[2]) / 2.0;
    assert!((middle(face) - c.size[0] / 2.0).abs() < 1.5 && (middle(text) - c.size[0] / 2.0).abs() < 3.0);
}

fn donation(label: &str, text: &str) -> Line {
    let mut l = line("Ann", text);
    l.event = Some(Event { class: EventClass::Paid, label: label.into(), color: None });
    if text.is_empty() {
        l.pieces.clear();
    }
    l
}

#[test]
fn what_happened_can_stand_in_three_places_or_nowhere() {
    let mut b = Bench::new();
    let l = donation("Super Chat · 500 ₽", "спасибо");
    let of = |c: &Built, part: Part| c.sprites.iter().filter(|s| s.part == part).count();
    let above = b.build(&l, json!({}), 400.0).unwrap();
    assert!(around(&above, Part::Title)[3] <= around(&above, Part::Name)[1] + 6.0);
    // In the line of the text, before it; without a text it is the text.
    let inside = b.build(&l, json!({ "titleAt": "text", "title": { "before": "" } }), 400.0).unwrap();
    assert!(around(&inside, Part::Title)[2] < around(&inside, Part::Text)[0]);
    assert!(around(&inside, Part::Title)[1] > around(&inside, Part::Name)[1] + 10.0);
    let alone = b.build(&donation("Подписка · 7 мес.", ""), json!({ "titleAt": "text" }), 400.0).unwrap();
    assert!(of(&alone, Part::Title) > 5 && of(&alone, Part::Text) == 0);
    let none = b.build(&l, json!({ "titleAt": "none" }), 400.0).unwrap();
    assert_eq!(of(&none, Part::Title), 0);
    // How much of it has a place of its own at the end of the line with the name.
    let card = json!({ "parts": ["sign", "name", "space", "value"], "title": { "before": "" } });
    let apart = b.build(&l, card.clone(), 400.0).unwrap();
    assert_eq!((of(&apart, Part::Title), of(&apart, Part::Value), of(&apart, Part::Sign)), (9, 4, 1));
    assert!(around(&apart, Part::Value)[2] > 380.0 && around(&apart, Part::Sign)[0] < around(&apart, Part::Name)[0]);
    // An ordinary message has neither.
    let plain = b.build(&line("Ann", "hi"), card, 400.0).unwrap();
    assert_eq!(of(&plain, Part::Value) + of(&plain, Part::Sign), 0);
}

#[test]
fn marks_can_stand_in_discs_or_be_dots() {
    let mut b = Bench::new();
    let l = line("Ann", "hi");
    let card = json!({ "icon": { "ink": "paint", "size": 80, "tag": { "on": true, "padX": 6, "padY": 6 } } });
    let c = b.build(&l, card, 400.0).unwrap();
    let icon: Vec<_> = c.sprites.iter().filter(|s| s.part == Part::Icon).collect();
    assert_eq!(icon.len(), 2);
    // Twitch purple below, white above it, both move together.
    assert_eq!((icon[0].quad.tint, icon[0].quad.half, icon[0].quad.bend), ([145, 70, 255, 255], [14.0, 14.0], 14.0));
    assert!(matches!(icon[1].skin, Skin::Mask(_)) && icon[1].quad.tint == [255; 4]);
    assert!(icon[0].letter == icon[1].letter && icon[0].letter != ALONE);
    let c = b.build(&l, json!({ "icon": { "ink": "dot", "paint": "platform", "size": 50 } }), 400.0).unwrap();
    let dot: Vec<_> = c.sprites.iter().filter(|s| s.part == Part::Icon).collect();
    assert_eq!((dot.len(), dot[0].quad.tint, dot[0].quad.half), (1, [145, 70, 255, 255], [5.0, 5.0]));
}

#[test]
fn a_group_points_only_at_its_end() {
    let mut b = Bench::new();
    let l = line("Ann", "a few words");
    let card = json!({ "plan": "side", "join": true, "avatar": { "low": true, "size": 40 },
                       "frame": { "on": false }, "bubble": { "on": true, "radius": 20, "sharp": ["bottomLeft"] } });
    let mut build = |joined: bool, followed: bool| {
        b.ordered(&l, card.clone(), |o| (o.joined, o.followed) = (joined, followed)).unwrap()
    };
    let sharp = |c: &Built| c.sprites.iter().filter(|s| s.part == Part::Bubble).any(|s| s.quad.bend == 3.0);
    let faces = |c: &Built| c.sprites.iter().any(|s| s.part == Part::Avatar);
    let names = |c: &Built| c.letter_count.name;
    let (first, middle, last) = (build(false, true), build(true, true), build(true, false));
    assert_eq!(
        [&first, &middle, &last].map(|c| (names(c), faces(c), sharp(c))),
        [(3, false, false), (0, false, false), (0, true, true)]
    );
    // Their boxes begin at the same edge.
    let left = [&first, &middle, &last].map(|c| around(c, Part::Bubble)[0]);
    assert!(left.iter().all(|x| *x == left[0]), "{left:?}");
}

#[test]
fn the_picture_of_the_writer_can_stand_outside_the_box() {
    let mut b = Bench::new();
    let l = line("Ann", "a few words");
    // Without the pixel of air for soft edges.
    let around = |c: &Built, part: Part| {
        let [l, t, r, b] = around(c, part);
        [l + 1.0, t + 1.0, r - 1.0, b - 1.0]
    };
    let mut build = |avatar: Value, right: bool| {
        let frame = json!({ "fit": "hug", "alpha": 100, "padX": 10, "padY": 5 });
        let card =
            json!({ "plan": "side", "avatar": avatar, "frame": frame, "decor": [{ "text": "x", "at": "topLeft" }] });
        b.ordered(&l, card, |o| (o.width, o.right) = (400.0, right)).unwrap()
    };
    let inside = build(json!({ "size": 40, "gap": 8 }), false);
    assert_eq!((around(&inside, Part::Avatar)[0], around(&inside, Part::Frame)[0]), (10.0, 0.0));
    let out = build(json!({ "size": 40, "gap": 8, "out": true }), false);
    assert_eq!((around(&out, Part::Avatar)[0], around(&out, Part::Frame)[0]), (0.0, 48.0));
    assert_eq!((out.size[0], around(&out, Part::Text)[0]), (inside.size[0], around(&inside, Part::Text)[0]));
    // What is pinned to the message is pinned to the box.
    let pinned = around(&out, Part::Decor);
    assert!(pinned[0] < 48.0 && pinned[2] > 48.0, "{pinned:?}");
    // One larger than the box: they end at the same line, or begin at the same one.
    let low = build(json!({ "size": 90, "gap": 8, "out": true, "low": true }), false);
    let ends = [Part::Avatar, Part::Frame].map(|p| around(&low, p));
    assert_eq!((low.size[1], ends[0][1], ends[0][3], ends[1][3]), (90.0, 0.0, 90.0, 90.0));
    assert!(ends[1][1] > 20.0);
    let high = build(json!({ "size": 90, "gap": 8, "out": true }), false);
    assert_eq!((around(&high, Part::Frame)[1], around(&high, Part::Avatar)[1]), (0.0, 0.0));
    // On the other side of the chat all of it is the other way round.
    let right = build(json!({ "size": 40, "gap": 8, "out": true }), true);
    let [avatar, frame] = [Part::Avatar, Part::Frame].map(|p| around(&right, p));
    assert_eq!((avatar[2], frame[0], frame[2]), (right.size[0], 0.0, right.size[0] - 48.0));
}

#[test]
fn free_space_is_left_out_where_a_line_begins() {
    let mut b = Bench::new();
    let l = line("Somebody", "wwwwwwwwwwwwwwwwwwwwww and more");
    let card = json!({ "plan": "line", "partGap": 30, "frame": { "on": false }, "parts": ["name"] });
    let c = b.build(&l, card, 330.0).unwrap();
    // The text begins in the second line, at the edge and not 30 pixels further to the right.
    assert!(around(&c, Part::Text)[1] > around(&c, Part::Name)[1] + 10.0);
    assert!(around(&c, Part::Text)[0] < 4.0, "{:?}", around(&c, Part::Text));
}

#[test]
fn boxes_behind_lines_touch_whatever_the_font() {
    let mut b = Bench::new();
    let l = line("Ann", "one two three four five six seven eight nine ten");
    let mut boxes = |line: u32, pad: u32| {
        let text = json!({ "face": { "size": 40, "line": line }, "cell": { "on": true, "alpha": 60, "padY": pad } });
        let c = b.build(&l, json!({ "text": text, "frame": { "on": false } }), 400.0).unwrap();
        let all = c.sprites.iter().filter(|s| s.part == Part::Text && matches!(s.skin, Skin::None));
        // Shapes have a pixel of air around them for their soft edges.
        all.map(|s| s.quad.bounds()).map(|b| [b[1] + 1.0, b[3] - 1.0]).collect::<Vec<_>>()
    };
    for (line, pad) in [(130, 0), (140, 0), (140, 8)] {
        let all = boxes(line, pad);
        assert!(all.len() > 1 && all.windows(2).all(|w| w[0][1] == w[1][0]), "{line} {pad}: {all:?}");
    }
    let apart = boxes(200, 0);
    assert!(apart.windows(2).all(|w| w[1][0] - w[0][1] > 6.0), "{apart:?}");
}

#[test]
fn boxes_can_reach_out_be_soft_and_put_things_out_of_focus() {
    use streamchat_draw::Kind;
    let mut b = Bench::new();
    let l = line("Ann", "a few words");
    let bare = b.build(&l, json!({ "frame": { "on": false } }), 400.0).unwrap();
    let out = b.build(&l, json!({ "frame": { "padX": 12, "out": 12 } }), 400.0).unwrap();
    // The letters stand where they stand without a box.
    assert_eq!(around(&bare, Part::Text)[0], around(&out, Part::Text)[0]);
    assert_eq!((out.size[0], around(&out, Part::Frame)[0], around(&out, Part::Frame)[2]), (400.0, -13.0, 413.0));
    let soft = b.build(&l, json!({ "frame": { "soft": 30 } }), 400.0).unwrap();
    assert_eq!(soft.sprites[0].quad.kind, Kind::Blur);
    let glass = b.build(&l, json!({ "frame": { "frost": 16, "alpha": 50 } }), 400.0).unwrap();
    assert_eq!((glass.sprites[0].skin, glass.sprites[1].quad.tint[3]), (Skin::Glass(16.0), 128));
}

#[test]
fn letters_can_have_two_shadows() {
    let mut b = Bench::new();
    let face = json!({ "shadow": { "alpha": 90, "blur": 2 }, "haze": { "alpha": 50, "blur": 14 } });
    let c = b.build(&line("Ann", "abc"), json!({ "text": { "face": face } }), 400.0).unwrap();
    let of = |s: &&Sprite| matches!(s.part, Part::Text | Part::Shade);
    let text: Vec<u8> = c.sprites.iter().filter(of).map(|s| s.quad.tint[3]).collect();
    // All of the haze, then all of the shadow, then the letters.
    assert_eq!(text, [128, 128, 128, 230, 230, 230, 255, 255, 255]);
}

#[test]
fn lines_without_a_box_are_even() {
    let mut b = Bench::new();
    let l = line("Ann", "не спеши, у него ещё две дымовые остались в запасе");
    let wide = |c: &Built| around(c, Part::Text)[2] - around(c, Part::Text)[0];
    let width = 345.0;
    let bare = b.build(&l, json!({ "frame": { "on": false } }), width).unwrap();
    let boxed = b.build(&l, json!({ "frame": { "padX": 0 } }), width).unwrap();
    assert!(wide(&bare) < wide(&boxed) - 60.0, "{} {}", wide(&bare), wide(&boxed));
    // A box around the whole chat shows how much room there would have been.
    let in_panel = b.ordered(&l, json!({ "frame": { "on": false } }), |o| (o.width, o.open) = (width, false)).unwrap();
    assert_eq!(wide(&in_panel), wide(&boxed));
}

/// The place of a part without the pixel of air that soft edges have around them.
fn exactly(b: &Built, part: Part) -> [f32; 4] {
    let [l, t, r, b] = around(b, part);
    [l + 1.0, t + 1.0, r - 1.0, b - 1.0]
}

#[test]
fn long_names_give_way_to_what_stands_next_to_them() {
    let mut b = Bench::new();
    let mut l = donation("Super Chat · 12 500 ₽", "спасибо");
    l.name = "Очень_длинное_имя_зрителя_123".into();
    let card = json!({ "parts": ["name", "space", "value"], "titleAt": "none", "text": { "face": { "size": 22 } } });
    for width in [240.0, 300.0, 800.0] {
        let c = b.build(&l, card.clone(), width).unwrap();
        let (name, value) = (around(&c, Part::Name), around(&c, Part::Value));
        assert!(value[1] < name[3] && name[2] <= value[0] + 2.0 && value[2] <= width, "{width}: {name:?} {value:?}");
        assert_eq!(c.letter_count.name < 28, width < 700.0, "{width}: {}", c.letter_count.name);
        // Names have one line, amounts are never broken.
        assert!(name[3] - name[1] < 40.0 && value[3] - value[1] < 40.0, "{width}");
    }
}

#[test]
fn amounts_can_be_all_there_is_to_say() {
    let mut b = Bench::new();
    let card = json!({ "titleAt": "amount" });
    let of = |c: &Built, part: Part| c.sprites.iter().filter(|s| s.part == part).count();
    let paid = b.build(&donation("Super Chat · 500 ₽", "hi"), card.clone(), 400.0).unwrap();
    assert_eq!((of(&paid, Part::Title), of(&paid, Part::Value)), (0, 4), "500₽");
    assert!(around(&paid, Part::Value)[2] < around(&paid, Part::Text)[0], "in front of what they wrote");
    // Where nothing is counted the whole of it is said.
    let news = b.build(&donation("Объявление", "hi"), card, 400.0).unwrap();
    assert_eq!((of(&news, Part::Title), of(&news, Part::Value)), (0, 10));
}

#[test]
fn boxes_and_lines_lie_on_whole_pixels() {
    let mut b = Bench::new();
    for (scale, width) in [(1.0, 400.0), (1.1, 411.0), (0.75, 333.0), (1.37, 512.0)] {
        for plan in ["stack", "side", "columns", "over"] {
            let card = json!({ "plan": plan, "lines": "center", "frame": { "fit": "hug", "border": 1 },
                "head": { "on": true, "fit": "hug" }, "bubble": { "on": true, "tail": "bottomLeft" } });
            let l = donation("Super Chat · 500 ₽", "несколько слов подряд");
            let c = b.ordered(&l, card, |o| (o.scale, o.width) = (scale, width)).unwrap();
            assert!(c.size.iter().all(|v| v.fract() == 0.0), "{scale} {plan}: {:?}", c.size);
            for part in [Part::Frame, Part::Head] {
                let place = exactly(&c, part);
                assert!(place.iter().all(|v| (v - v.round()).abs() < 0.01), "{scale} {plan} {part:?}: {place:?}");
            }
        }
    }
}

#[test]
fn everything_in_a_line_has_the_same_middle() {
    let mut b = Bench::new();
    let mut l = donation("Super Chat · 500 ₽", "hi");
    l.name = "HHH".into();
    l.badges = vec![Badge { kind: "moderator".into(), picture: None }];
    let tag = json!({ "on": true, "paint": "#333333", "padX": 6, "padY": 2 });
    let card = json!({ "parts": ["icon", "badges", "name", "value"], "titleAt": "none",
        "name": { "tag": tag }, "value": { "tag": tag, "face": { "size": 15 } }, "text": { "face": { "size": 26 } } });
    let c = b.build(&l, card, 600.0).unwrap();
    let middle = |r: [f32; 4]| (r[1] + r[3]) / 2.0;
    let boxes = |part: Part| {
        let own = c.sprites.iter().find(|s| s.part == part && s.skin == Skin::None).unwrap().quad.bounds();
        middle(own)
    };
    let all = [middle(around(&c, Part::Badge)), boxes(Part::Name), boxes(Part::Value)];
    assert!(all.iter().all(|m| (m - all[0]).abs() <= 1.0), "{all:?}");
}

#[test]
fn a_border_covers_the_edge_of_what_is_below_it() {
    use streamchat_draw::Kind;
    let mut b = Bench::new();
    let mut of = |frame: Value| {
        let c = b.build(&line("Ann", "hi"), json!({ "frame": frame }), 400.0).unwrap();
        c.sprites.iter().filter(|s| s.part == Part::Frame).map(|s| (s.quad.kind, s.quad.half[0])).collect::<Vec<_>>()
    };
    let half = |all: &[(Kind, f32)], kind: Kind| all.iter().filter(|q| q.0 == kind).map(|q| q.1).collect::<Vec<_>>();
    let full = of(json!({ "alpha": 60, "border": 3, "borderAlpha": 100 }));
    assert_eq!((half(&full, Kind::Fill), half(&full, Kind::Ring)), (vec![199.0], vec![200.0]));
    // One that can be seen through stands on the edge of the box, as ever.
    let thin = of(json!({ "alpha": 60, "border": 3, "borderAlpha": 40 }));
    assert_eq!((half(&thin, Kind::Fill), half(&thin, Kind::Ring)), (vec![200.0], vec![200.0]));
    // A second colour that hides the first one is the only one.
    let washed = of(json!({ "alpha": 60, "wash": "#ff0000", "washAlpha": 100 }));
    assert_eq!(half(&washed, Kind::Fill), [200.0]);
}

#[test]
fn a_haze_points_at_nobody() {
    use streamchat_draw::{Kind, Shape};
    let mut b = Bench::new();
    let of = |b: &mut Bench, soft: u32| {
        let frame = json!({ "fit": "hug", "tail": "left", "soft": soft, "shadow": { "alpha": 50 } });
        b.build(&line("Ann", "hi"), json!({ "frame": frame }), 400.0).unwrap()
    };
    let (sharp, soft) = (of(&mut b, 0), of(&mut b, 20));
    assert!(sharp.sprites.iter().any(|s| s.quad.shape == Shape::Bubble));
    assert!(soft.sprites.iter().all(|s| s.quad.shape != Shape::Bubble && s.quad.kind != Kind::Halo));
    assert!(soft.size[0] < sharp.size[0], "no room for a pointer: {:?} {:?}", soft.size, sharp.size);
}

#[test]
fn boxes_in_a_box_keep_to_its_corners_and_its_border() {
    let mut b = Bench::new();
    let card = json!({
        "frame": { "radius": 20, "border": 2, "padX": 0, "padY": 0 },
        "head": { "on": true, "fit": "wide", "radius": 0, "padX": 12, "padY": 6 }
    });
    let c = b.build(&line("Ann", "hi"), card.clone(), 400.0).unwrap();
    let head: Vec<_> = c.sprites.iter().filter(|s| s.part == Part::Head).collect();
    let place = exactly(&c, Part::Head);
    assert_eq!((place[0], place[1], place[2]), (2.0, 2.0, 398.0));
    let bends: Vec<f32> = head.iter().map(|s| s.quad.bend).collect();
    // Four quarters: round at the top, square where the text begins.
    assert_eq!(bends, [18.0, 18.0, 0.0, 0.0]);
    // A bubble well inside of the box keeps its own form.
    let mut inner = card;
    inner["head"]["on"] = json!(false);
    inner["frame"]["padX"] = json!(24);
    inner["frame"]["padY"] = json!(24);
    inner["bubble"] = json!({ "on": true, "radius": 4 });
    let c = b.build(&line("Ann", "hi"), inner, 400.0).unwrap();
    assert!(c.sprites.iter().filter(|s| s.part == Part::Bubble).all(|s| s.quad.bend == 4.0));
}

#[test]
fn whatever_is_written_stands_on_the_bubble() {
    let mut b = Bench::new();
    let card = json!({ "bodyGap": -14, "bubble": { "on": true, "alpha": 100 }, "plan": "stack" });
    let c = b.build(&line("Ann", "hi"), card, 400.0).unwrap();
    let last = |part: Part| c.sprites.iter().rposition(|s| s.part == part).unwrap();
    let first = |part: Part| c.sprites.iter().position(|s| s.part == part).unwrap();
    assert!(last(Part::Bubble) < first(Part::Name) && first(Part::Name) < first(Part::Text));
}

#[test]
fn boxes_side_by_side_are_equally_high() {
    let mut b = Bench::new();
    let card = json!({ "plan": "columns", "nameWidth": 30, "frame": { "on": false },
        "head": { "on": true, "fit": "wide" }, "bubble": { "on": true, "fit": "wide" } });
    let text = "a message that needs more than a single line of the chat";
    let c = b.build(&line("Ann", text), card.clone(), 400.0).unwrap();
    let (head, bubble) = (exactly(&c, Part::Head), exactly(&c, Part::Bubble));
    assert_eq!(([head[1], head[3]], bubble[2]), ([bubble[1], bubble[3]], 400.0));
    assert!(head[2] <= bubble[0] && bubble[3] > 50.0, "{head:?} {bubble:?}");
    // As wide as its content: the column is as wide as the name, the bubble ends with the card.
    let c = b.ordered(&line("Ann", "hi"), card, |o| o.hug = true).unwrap();
    let (head, bubble) = (exactly(&c, Part::Head), exactly(&c, Part::Bubble));
    assert!(c.size[0] < 140.0 && bubble[2] == c.size[0] && head[2] < 90.0, "{head:?} {bubble:?} {:?}", c.size);
}

#[test]
fn there_can_be_more_room_at_one_side_and_a_least_height() {
    let mut b = Bench::new();
    let plain = b.build(&line("Ann", "hi"), json!({}), 400.0).unwrap();
    let card = json!({ "minHigh": 90, "frame": { "moreLeft": 30 } });
    let more = b.build(&line("Ann", "hi"), card.clone(), 400.0).unwrap();
    assert_eq!(around(&more, Part::Text)[0], around(&plain, Part::Text)[0] + 30.0);
    assert_eq!((more.size[1], more.size[0]), (90.0, 400.0));
    let other = b.ordered(&line("Ann", "hi"), card, |o| o.right = true).unwrap();
    assert_eq!(around(&other, Part::Text)[0], around(&plain, Part::Text)[0], "the room is at the other side");
}

#[test]
fn the_box_around_the_text_takes_the_least_height_when_it_is_the_only_one() {
    let mut b = Bench::new();
    let card = json!({ "plan": "stack", "minHigh": 160, "bodyGap": -10, "frame": { "on": false },
                       "bubble": { "on": true, "fit": "wide", "padY": 20 } });
    let c = b.build(&line("Ann", "hi"), card.clone(), 400.0).unwrap();
    let (bubble, name, text) = (exactly(&c, Part::Bubble), around(&c, Part::Name), around(&c, Part::Text));
    assert_eq!((c.size[1], bubble[3], bubble[2]), (160.0, 160.0, 400.0));
    assert!(bubble[1] > 0.0 && name[1] < bubble[1] + 10.0, "the name stands on its edge: {name:?} {bubble:?}");
    assert!(text[1] - bubble[1] < 40.0, "the text begins at the top of it: {text:?} {bubble:?}");
    // Without a word the box is there all the same, and in a flat source it is as high as that allows.
    let empty = b.build(&line("Ann", ""), card.clone(), 400.0).unwrap();
    assert_eq!(exactly(&empty, Part::Bubble), bubble);
    let flat = b.ordered(&line("Ann", "hi"), card, |o| o.high = 100.0).unwrap();
    assert_eq!((flat.size[1], flat.em), (100.0, c.em), "nothing had to get smaller for it");
}

#[test]
fn names_are_dark_on_light_boxes_and_the_other_way_round() {
    let mut b = Bench::new();
    let mut name = |card: Value, panel: Option<bool>| {
        let c = b.ordered(&line("Ann", "hi"), card, |o| (o.panel, o.open) = (panel, panel.is_none())).unwrap();
        let of = |part: Part| c.sprites.iter().find(|s| s.part == part && s.skin != Skin::None).unwrap().quad.tint;
        of(Part::Name)
    };
    let (dark, light) = ([20, 60, 120, 255], [120, 200, 255, 255]);
    let user = |frame: Value| json!({ "frame": frame, "name": { "face": { "paint": "user" } } });
    assert_eq!(name(user(json!({ "paint": "#ffffff", "alpha": 100 })), None), dark);
    assert_eq!(name(user(json!({ "paint": "#101010", "alpha": 100 })), None), light);
    // Dark, but washed over with something light.
    assert_eq!(name(user(json!({ "paint": "#101010", "wash": "#ffffff", "washAlpha": 90 })), None), dark);
    // The box takes the colour of the platform, and that is dark enough for light letters.
    assert_eq!(name(user(json!({ "paint": "platform", "alpha": 100 })), Some(true)), light);
    // Without a box of its own it stands on that of the chat.
    assert_eq!(name(user(json!({ "on": false })), Some(true)), dark);
    assert_eq!(name(user(json!({ "on": false })), Some(false)), light);
}

#[test]
fn letters_can_take_what_can_be_read_on_the_colour_of_a_box() {
    let mut b = Bench::new();
    let mut l = line("Ann", "hi");
    let card = json!({ "frame": { "paint": "user", "alpha": 100 }, "text": { "face": { "paint": "onUser" } } });
    let mut text = |l: &Line| {
        let c = b.build(l, card.clone(), 400.0).unwrap();
        c.sprites.iter().find(|s| s.part == Part::Text).unwrap().quad.tint
    };
    assert!(text(&l)[0] < 40, "dark on light blue");
    l.color = [30, 30, 160];
    assert_eq!(text(&l), [255; 4]);
}

#[test]
fn what_is_too_long_gets_smaller_before_it_is_cut() {
    let mut b = Bench::new();
    let text = "a message that is a little longer than the two lines there are for it here";
    let (l, two) = (line("Ann", text), json!({ "maxLines": 2 }));
    let letters = |c: &Built| c.letter_count.text as usize;
    let high = |c: &Built| c.letters.iter().filter(|u| u.group == Group::Text).map(|u| u.size[1]).fold(0.0, f32::max);
    let all = letters(&b.build(&l, json!({}), 300.0).unwrap());
    let cut = b.build(&l, two.clone(), 300.0).unwrap();
    assert!(letters(&cut) < all, "{} {all}", letters(&cut));
    let mut smaller = two.clone();
    smaller["shrink"] = json!(40);
    let whole = b.build(&l, smaller.clone(), 300.0).unwrap();
    assert_eq!(letters(&whole), all);
    assert!(high(&whole) < high(&cut) && high(&whole) >= high(&cut) * 0.6);
    // Not more than that: a much longer one is cut all the same.
    let long = line("Ann", &[text; 6].join(" "));
    assert!(letters(&b.build(&long, smaller, 300.0).unwrap()) < all * 6);
    // Whoever has paid is always read to the end.
    let paid = b.build(&donation("Super Chat · 500 ₽", &[text; 6].join(" ")), two, 300.0).unwrap();
    assert_eq!(letters(&paid), all * 6);
}

#[test]
fn nothing_is_higher_than_the_source() {
    let mut b = Bench::new();
    let l = line("Ann", &["word"; 60].join(" "));
    let free = b.build(&l, json!({}), 300.0).unwrap().size[1];
    let c = b.ordered(&l, json!({}), |o| (o.width, o.high) = (300.0, free * 0.7)).unwrap();
    assert!(c.size[1] <= free * 0.7, "{} {free}", c.size[1]);
    assert_eq!(c.letter_count.text, 240, "all of it is there");
    // The name gets smaller with it.
    let high = |c: &Built, g: Group| c.letters.iter().filter(|u| u.group == g).map(|u| u.size[1]).fold(0.0, f32::max);
    let whole = b.build(&l, json!({}), 300.0).unwrap();
    let part = |g: Group| high(&c, g) / high(&whole, g);
    assert!(part(Group::Name) < 0.95 && (part(Group::Name) - part(Group::Text)).abs() < 0.08);
}

#[test]
fn what_is_still_too_high_says_less() {
    let mut b = Bench::new();
    let long = line("Ann", &"many words ".repeat(30));
    let card = json!({ "plan": "stack", "maxLines": 4 });
    let mut high = |most: f32| b.ordered(&long, card.clone(), |o| o.high = most).unwrap().size[1];
    let whole = high(f32::MAX);
    assert!(high(whole * 0.4) <= whole * 0.4, "fewer lines, and the source does not cut them");
}

#[test]
fn a_name_leaves_half_of_the_only_line_to_the_text() {
    let mut b = Bench::new();
    let card = json!({ "plan": "line", "maxLines": 1 });
    let mut name = |text: &str, card: &Value| {
        let c = b.build(&line("A_Very_Long_Name_Indeed", text), card.clone(), 240.0).unwrap();
        (around(&c, Part::Name)[2], around(&c, Part::Text))
    };
    let (end, text) = name("what they said", &card);
    assert!(end <= 130.0 && text[2] - text[0] > 60.0, "{end} {text:?}");
    assert!(name("", &card).0 > 150.0, "with nothing to say the name has all of it");
    assert!(name("what they said", &json!({ "plan": "line" })).0 > 150.0, "or with more lines");
}

#[test]
fn a_column_of_names_can_be_as_wide_as_the_name() {
    let mut b = Bench::new();
    let l = line("Ann", "a message that needs more than a single line of the chat, and then one more");
    let card =
        |wide: u32| json!({ "plan": "columns", "parts": ["name"], "nameWidth": wide, "frame": { "fit": "wide" } });
    let left =
        |c: &Built| c.letters.iter().filter(|u| u.group == Group::Text).map(|u| u.pivot[0]).fold(f32::MAX, f32::min);
    let (fixed, own) = (b.build(&l, card(40), 300.0).unwrap(), b.build(&l, card(0), 300.0).unwrap());
    assert!(left(&own) + 40.0 < left(&fixed), "{} {}", left(&own), left(&fixed));
    assert!(own.size[1] < fixed.size[1] && own.size[0] == fixed.size[0]);
    // All lines begin beside the name, none below it.
    let name = own.letters.iter().filter(|u| u.group == Group::Name).map(|u| u.pivot[0]).fold(0.0, f32::max);
    assert!(left(&own) > name);
    // It may stand beside the middle of them.
    let level = |c: &Built, g: Group| {
        let all: Vec<f32> = c.letters.iter().filter(|u| u.group == g).map(|u| u.pivot[1]).collect();
        all.iter().fold((f32::MAX, 0.0f32), |(a, b), y| (a.min(*y), b.max(*y)))
    };
    let mut middle = card(0);
    middle["nameMiddle"] = json!(true);
    let c = b.build(&l, middle, 300.0).unwrap();
    let ((top, end), (name, _)) = (level(&c, Group::Text), level(&c, Group::Name));
    assert!(((top + end) / 2.0 - name).abs() <= 2.0, "{top} {end} {name}");
    assert!((level(&own, Group::Name).0 - level(&own, Group::Text).0).abs() <= 2.0);
}

#[test]
fn a_long_name_with_no_text_beside_it_is_not_cut() {
    let mut b = Bench::new();
    let card = || json!({ "plan": "columns", "parts": ["name"], "nameWidth": 30, "frame": { "fit": "wide" } });
    let name = "SoyGameMaestro_the_9th";
    let shown = |c: &Built| c.letters.iter().filter(|u| u.group == Group::Name).count();
    let beside = b.build(&line(name, "hello"), card(), 300.0).unwrap();
    let mut raid = line(name, "");
    raid.event = Some(Event { class: EventClass::Raids, label: "Raid · 12 viewers".into(), color: None });
    let alone = b.build(&raid, card(), 300.0).unwrap();
    assert!(shown(&beside) < name.len() && shown(&alone) == name.len(), "{} {}", shown(&beside), shown(&alone));
    assert_eq!(alone.size[0], 300.0);
}

#[test]
fn a_name_with_no_text_behind_it_has_no_colon() {
    let mut b = Bench::new();
    let card = || json!({ "plan": "line", "parts": ["name"], "name": { "after": ":" } });
    let shown = |c: &Built| c.letters.iter().filter(|u| u.group == Group::Name).count();
    let says = b.build(&line("Ann", "hello"), card(), 300.0).unwrap();
    let mut raid = line("Ann", "");
    raid.event = Some(Event { class: EventClass::Raids, label: "Raid · 12 viewers".into(), color: None });
    let silent = b.build(&raid, card(), 300.0).unwrap();
    assert_eq!((shown(&says), shown(&silent)), (4, 3));
}

#[test]
fn a_picture_can_be_as_high_as_the_message() {
    let mut b = Bench::new();
    let l = line("Ann", "a message that needs more than a single line of the chat, and then one more");
    let card = |tall: bool| json!({ "plan": "side", "frame": { "fit": "wide", "padX": 0, "padY": 0 }, "avatar": { "size": 40, "tall": tall, "shape": "square" } });
    let (small, tall) = (b.build(&l, card(false), 300.0).unwrap(), b.build(&l, card(true), 300.0).unwrap());
    let place = |c: &Built| exactly(c, Part::Avatar);
    assert_eq!((place(&small)[3] - place(&small)[1], small.size), (40.0, tall.size));
    let p = place(&tall);
    assert_eq!((p[1], p[3], p[2] - p[0]), (0.0, tall.size[1], 40.0));
}

#[test]
fn the_longest_word_of_a_line_can_have_a_colour_of_its_own() {
    let mut b = Bench::new();
    let paint = json!({ "any": ["#ffffff", "#ff0000"], "by": "key" });
    let card = json!({ "parts": [], "text": { "face": { "paint": paint } } });
    let red = |c: &Built| {
        let all = c.sprites.iter().filter(|s| s.part == Part::Text && s.skin != Skin::None);
        all.filter(|s| s.quad.tint[1] == 0).count()
    };
    assert_eq!(red(&b.build(&line("Ann", "it is wonderful to see"), card.clone(), 400.0).unwrap()), 9);
    // A word alone, or none that is long: nothing to point out.
    assert_eq!(red(&b.build(&line("Ann", "wonderful"), card.clone(), 400.0).unwrap()), 0);
    assert_eq!(red(&b.build(&line("Ann", "oh no it is"), card, 400.0).unwrap()), 0);
}

#[test]
fn a_style_can_have_heads_of_its_own() {
    let mut b = Bench::new();
    let own = ["/img/cat.png", "/img/dog.png", "/img/owl.png"];
    let mut head = |person: u64, avatar: Option<&str>, pictures: &[&str]| {
        let l = Line { person, avatar: avatar.map(Into::into), ..line("Ann", "hello") };
        let c = b.build(&l, json!({ "plan": "side", "avatar": { "pictures": pictures } }), 400.0).unwrap();
        b.pictures.take_wants().last().map(|want| want.url.to_string()).or_else(|| {
            // It has been asked for before.
            c.pictures.first().map(|_| String::new())
        })
    };
    let first = head(7, Some("/avatar/ann"), &own).unwrap();
    assert!(own.contains(&&*first), "{first}");
    assert_eq!(head(7, None, &own).as_deref(), Some(""), "the same one for the same person, with or without one");
    let more: HashSet<String> = (8..40).filter_map(|person| head(person, None, &own)).collect();
    assert!(own.iter().all(|url| *url == first || more.contains(*url)), "all of them are used: {more:?}");
    assert_eq!(head(7, Some("/avatar/ann"), &[]).as_deref(), Some("/avatar/ann"));
}

/// The styles name the fonts of the plugin first and one of Windows behind them. A wrong name would
/// only show as other letters.
#[test]
fn the_fonts_of_the_styles_come_with_the_plugin() {
    const WINDOWS: [&str; 4] = ["Segoe UI", "Segoe UI Symbol", "Nirmala UI", "Consolas"];
    fn look(node: &Value, found: &mut Vec<String>) {
        match node {
            Value::Object(all) => {
                found.extend(all.get("font").and_then(Value::as_str).filter(|f| !f.is_empty()).map(String::from));
                all.values().for_each(|v| look(v, found));
            }
            Value::Array(all) => all.iter().for_each(|v| look(v, found)),
            _ => {}
        }
    }
    let own = all_fonts().own().to_vec();
    let mut used = Vec::new();
    for preset in crate::presets::all() {
        let themes = preset.themes.iter().map(|t| format!("{}/{}", preset.id, t.id));
        for reference in std::iter::once(preset.id.to_string()).chain(themes) {
            let mut found = Vec::new();
            look(&crate::presets::find(&reference).unwrap().design(), &mut found);
            for names in found {
                let first = names.split(',').next().unwrap().trim().to_string();
                assert!(own.contains(&first) || WINDOWS.contains(&first.as_str()), "{reference}: {names}");
                used.push(first);
            }
        }
    }
    assert!(used.iter().any(|f| f == "Monocraft") && used.iter().any(|f| f == "Onest"));
}
