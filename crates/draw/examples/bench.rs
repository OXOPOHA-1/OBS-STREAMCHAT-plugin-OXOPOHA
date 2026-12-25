//! How long the software renderer takes for an ordinary chat picture:
//! `cargo run --release --example bench -p streamchat-draw`.

use std::time::Instant;
use streamchat_draw::soft::{Ground, Soft};
use streamchat_draw::*;

const SIZE: [u32; 2] = [420, 620];
const LETTERS: Tex = Tex(1);
const EMOTE: Tex = Tex(2);
const RAMPS: Tex = Tex(3);
/// Letters in the texture, 14 x 18 pixels each.
const KINDS: usize = 8;

fn bar(from: [f32; 2], to: [f32; 2]) -> Quad {
    let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
    let middle = Plane::shift((from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0);
    let turn = Plane::turn(dy.atan2(dx).to_degrees()).then(&middle);
    Quad { bend: 1.1, ..Quad::shape(0.0, 0.0, [dx.hypot(dy) / 2.0 + 1.1, 1.1], 1.0) }.moved(&turn)
}

fn alone(size: [u32; 2], quads: Vec<Quad>) -> Vec<u8> {
    let batches = vec![Batch { first: 0, end: quads.len() as u32, ..Batch::default() }];
    Soft::new().draw(&Frame { size, quads, batches, ..Frame::default() }).pixels.clone()
}

/// Strokes that cover about as much as letters do, a round picture and a rainbow.
fn textures() -> Vec<Load> {
    let mut strokes = Vec::new();
    for n in 0..KINDS {
        let x = n as f32 * 14.0;
        let at = |i: usize| [x + 2.5 + 9.0 * chance(n as u32, i as u32), [3.0, 14.5, 8.0][i % 3]];
        strokes.extend([bar(at(0), at(1)), bar(at(1), at(2)), bar(at(3), at(4))]);
    }
    let letters = alone([14 * KINDS as u32, 18], strokes).chunks(4).map(|px| px[3]).collect();
    let face = Quad { bend: 15.5, tint: [255, 200, 60, 255], ..Quad::shape(16.0, 16.0, [15.5; 2], 0.5) };
    let eyes = [11.0, 21.0].map(|x| Quad { bend: 2.5, tint: [40, 20, 0, 255], ..Quad::shape(x, 12.0, [2.5; 2], 1.0) });
    let ramp = (0..256u32).flat_map(|x| [x as u8, 255 - x as u8, 128, 255]).collect();
    vec![
        Load::New { tex: LETTERS, format: Format::Mask, size: [14 * KINDS as u32, 18] },
        Load::Part { tex: LETTERS, at: [0, 0], size: [14 * KINDS as u32, 18], bytes: letters },
        Load::New { tex: EMOTE, format: Format::Image, size: [32, 32] },
        Load::Part { tex: EMOTE, at: [0, 0], size: [32, 32], bytes: alone([32, 32], vec![face, eyes[0], eyes[1]]) },
        Load::New { tex: RAMPS, format: Format::Image, size: [256, 1] },
        Load::Part { tex: RAMPS, at: [0, 0], size: [256, 1], bytes: ramp },
    ]
}

/// 30 cards with shadows, 1500 letters painted twice (their shadow first), 60 emotes.
fn chat(letter: impl Fn(Quad) -> Quad) -> Frame {
    let mut quads = Vec::new();
    for i in 0..30 {
        let y = 10.0 + i as f32 * 20.6;
        let card = |room| Quad { bend: 8.0, ..Quad::shape(210.0, y, [200.0, 9.5], room) };
        quads.push(Quad { kind: Kind::Blur, line: 4.0, tint: [0, 0, 0, 200], ..card(12.0) });
        quads.push(Quad { tint: [24, 26, 34, 160], ..card(1.0) });
    }
    for (off, tint) in [(1.0, [0, 0, 0, 180]), (0.0, [255, 255, 255, 255])] {
        for i in 0..1500 {
            let (x, y) = (14.0 + (i % 50) as f32 * 7.0, (i / 50) as f32 * 20.0);
            let l = (i * 7 % KINDS) as f32 / KINDS as f32;
            let uv = [l, 0.0, l + 1.0 / KINDS as f32, 1.0];
            let q = Quad { kind: Kind::Mask, tint, uv, on: [0.0, 0.0, 14.0, 18.0], ..Quad::default() };
            quads.push(letter(q.spread(x + off, y + off)));
        }
    }
    for i in 0..60 {
        let (x, y) = (370.0 - (i % 2) as f32 * 36.0, 16.0 + (i / 2) as f32 * 20.0);
        let uv = [0.0, 0.0, 1.0, 1.0];
        quads.push(Quad { kind: Kind::Picture, uv, ..Quad::shape(x, y, [16.0; 2], 0.0) });
    }
    let end = quads.len() as u32;
    let batches = vec![Batch { first: 0, end, mask: Some(LETTERS), image: Some(EMOTE), ..Batch::default() }];
    Frame { size: SIZE, quads, batches, ramps: Some(RAMPS), ..Frame::default() }
}

/// Prints the best and the middle one of many runs, in milliseconds.
fn time(what: &str, mut run: impl FnMut()) {
    let mut took: Vec<f64> = (0..200)
        .map(|_| {
            let start = Instant::now();
            run();
            start.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    took.sort_by(f64::total_cmp);
    println!("{what:<44} best {:6.2} ms   middle {:6.2} ms", took[0], took[took.len() / 2]);
}

fn main() {
    let mut soft = Soft::new();
    soft.load(&textures());
    let around = |q: &Quad| (q.at[0][0] + 7.0, q.at[0][1] + 9.0);
    let plain = chat(|q| q);
    let part = |from: usize, to: usize| {
        let batches = vec![Batch { first: from as u32, end: to as u32, ..plain.batches[0].clone() }];
        Frame { batches, ..plain.clone() }
    };
    let turn = |q: Quad, by: f32| {
        let (x, y) = around(&q);
        q.moved(&Plane::turn(by).around(x, y))
    };
    let flip = |q: Quad| {
        let (x, y) = around(&q);
        q.moved(&Plane::flip(20.0, 40.0, 200.0).around(x, y))
    };
    let mut faded = plain.clone();
    (faded.fade, faded.batches[0].fade) = ([90.0, 0.0, 0.0, 0.0], true);
    let frames = [
        ("chat", plain.clone()),
        ("  nothing", part(0, 0)),
        ("  cards and shadows only", part(0, 60)),
        ("  letters only", part(60, 3060)),
        ("  emotes only", part(3060, 3120)),
        ("chat, fading out at the top", faded),
        ("chat, letters in between pixels", chat(|q| q.shifted(0.3, 0.6))),
        ("chat, letters with a gradient", chat(|q| Quad { row: 0.0, ramp: [0.0, 0.2, 0.3, 0.5], ..q })),
        ("chat, letters turned", chat(|q| turn(q, 7.0))),
        ("chat, letters in perspective", chat(flip)),
    ];
    for (what, frame) in &frames {
        time(what, || {
            soft.draw(frame);
        });
    }
    let tilt = Plane::flip(10.0, 25.0, 2.0).around(0.5, 0.5).back().unwrap_or_default();
    let none = Lens::default();
    let usual = Lens { tilt, wave: [4.0, 0.05, 0.0], lines: 0.3, ..none };
    let lenses = [
        ("chat + lens: tilt, wave, lines", usual),
        ("chat + lens: wave", Lens { wave: usual.wave, ..none }),
        ("chat + lens: curve", Lens { curve: 0.5, ..none }),
        ("chat + lens: split", Lens { split: 3.0, ..none }),
        ("chat + lens: glow", Lens { glow: 1.0, ..none }),
        ("chat + lens: hue", Lens { hue: 1.0, ..none }),
        ("chat + lens: noise", Lens { noise: 0.4, ..none }),
        (
            "chat + lens: everything",
            Lens { curve: 0.3, split: 2.0, glow: 1.0, hue: 1.0, noise: 0.3, glitch: 0.5, alpha: 0.9, ..usual },
        ),
    ];
    for (what, lens) in lenses {
        let frame = Frame { lens: Some(lens), ..plain.clone() };
        time(what, || {
            soft.draw(&frame);
        });
    }
    let mut out = Vec::new();
    time("over a checkerboard", || {
        soft.picture().over(&Ground::Checker { one: [60; 3], other: [90; 3], side: 8 }, &mut out)
    });
}
