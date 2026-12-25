//! Sheets with everything the renderer can draw, to be looked at: `target/tmp/soft-*.png`.

use std::path::Path;
use streamchat_draw::soft::{Ground, Soft};
use streamchat_draw::*;

const LETTERS: Tex = Tex(1);
const EMOTE: Tex = Tex(2);
const RAMPS: Tex = Tex(3);

/// A bar from one place to another, as thick as `wide`.
fn bar(from: [f32; 2], to: [f32; 2], wide: f32) -> Quad {
    let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
    let half = [dx.hypot(dy) / 2.0 + wide / 2.0, wide / 2.0];
    let turn = Plane::turn(dy.atan2(dx).to_degrees());
    let middle = Plane::shift((from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0);
    Quad { bend: wide / 2.0, ..Quad::shape(0.0, 0.0, half, 1.0) }.moved(&turn.then(&middle))
}

fn draw(size: [u32; 2], quads: Vec<Quad>) -> Vec<u8> {
    let batch = Batch { first: 0, end: quads.len() as u32, ..Batch::default() };
    Soft::new().draw(&Frame { size, quads, batches: vec![batch], ..Frame::default() }).pixels.clone()
}

/// Three letters of 24 x 28 pixels next to each other, a face of 48 x 48 and some gradients.
fn textures() -> Vec<Load> {
    let ring = |x: f32, y: f32, half: [f32; 2]| Quad {
        kind: Kind::Ring,
        line: 3.6,
        bend: 20.0,
        ..Quad::shape(x, y, half, 1.0)
    };
    let letters = vec![
        bar([4.0, 24.0], [12.0, 4.0], 3.6),
        bar([12.0, 4.0], [20.0, 24.0], 3.6),
        bar([7.5, 17.0], [16.5, 17.0], 3.6),
        ring(36.0, 14.0, [9.5, 12.0]),
        bar([54.0, 4.0], [54.0, 24.0], 3.6),
        bar([54.0, 14.0], [66.0, 4.0], 3.6),
        bar([57.0, 12.0], [67.0, 24.0], 3.6),
    ];
    let letters = draw([72, 28], letters).chunks(4).map(|px| px[3]).collect();
    let dot = |x: f32, y: f32, r: f32, tint| Quad { bend: r, tint, ..Quad::shape(x, y, [r, r], 1.0) };
    let mut face = vec![dot(24.0, 24.0, 23.0, [255, 205, 60, 255])];
    face.extend([dot(16.0, 18.0, 4.0, [60, 30, 10, 255]), dot(32.0, 18.0, 4.0, [60, 30, 10, 255])]);
    for (from, to) in [([13.0, 30.0], [19.0, 36.0]), ([19.0, 36.0], [29.0, 36.0]), ([29.0, 36.0], [35.0, 30.0])] {
        face.push(Quad { tint: [60, 30, 10, 255], ..bar(from, to, 4.0) });
    }
    let mut ramps = Vec::new();
    let wheel = |t: f32| (((t * 6.0).rem_euclid(6.0) - 3.0).abs() - 1.0).clamp(0.0, 1.0) * 255.0;
    for x in 0..256 {
        let t = x as f32 / 256.0;
        ramps.extend([wheel(t) as u8, wheel(t - 1.0 / 3.0) as u8, wheel(t - 2.0 / 3.0) as u8, 255]);
    }
    for x in 0..256 {
        let t = (x as f32 - 128.0).abs() / 128.0;
        ramps.extend([(255.0 - 120.0 * t) as u8, (60.0 + 120.0 * t) as u8, 255, 255]);
    }
    for x in 0..256u32 {
        ramps.extend([90, 220, 255, 255 - x as u8]);
    }
    vec![
        Load::New { tex: LETTERS, format: Format::Mask, size: [72, 28] },
        Load::Part { tex: LETTERS, at: [0, 0], size: [72, 28], bytes: letters },
        Load::New { tex: EMOTE, format: Format::Image, size: [48, 48] },
        Load::Part { tex: EMOTE, at: [0, 0], size: [48, 48], bytes: draw([48, 48], face) },
        Load::New { tex: RAMPS, format: Format::Image, size: [256, 3] },
        Load::Part { tex: RAMPS, at: [0, 0], size: [256, 3], bytes: ramps },
    ]
}

fn letter(n: usize, x: f32, y: f32, scale: f32) -> Quad {
    let uv = [n as f32 / 3.0, 0.0, (n + 1) as f32 / 3.0, 1.0];
    let on = [0.0, 0.0, 24.0 * scale, 28.0 * scale];
    Quad { kind: Kind::Mask, uv, on, ..Quad::default() }.spread(x, y)
}

fn emote(x: f32, y: f32, half: f32) -> Quad {
    Quad { kind: Kind::Picture, uv: [0.0, 0.0, 1.0, 1.0], ..Quad::shape(x, y, [half; 2], 0.0) }
}

fn frame(size: [u32; 2], quads: Vec<Quad>) -> Frame {
    let end = quads.len() as u32;
    let batch = Batch { first: 0, end, mask: Some(LETTERS), image: Some(EMOTE), ..Batch::default() };
    Frame { size, loads: textures(), quads, batches: vec![batch], ramps: Some(RAMPS), ..Frame::default() }
}

/// Writes the pictures under one another, each pixel `large` times as large.
fn save(name: &str, frames: &[Frame], ground: Ground, large: usize) {
    let (mut all, mut one) = (Vec::new(), Vec::new());
    let w = frames[0].size[0] as usize;
    let mut soft = Soft::new();
    for frame in frames {
        soft.draw(frame).over(&ground, &mut one);
        assert!(one.chunks(4).all(|px| px[3] == 255));
        all.extend_from_slice(&one);
    }
    let mut out = Vec::new();
    for row in all.chunks(w * 4) {
        let row: Vec<u8> = row.chunks(4).flat_map(|px| px.repeat(large)).collect();
        (0..large).for_each(|_| out.extend_from_slice(&row));
    }
    let file = std::fs::File::create(Path::new(env!("CARGO_TARGET_TMPDIR")).join(name)).unwrap();
    let (w, h) = (w * large, all.len() / 4 / w * large);
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), w as u32, h as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.write_header().unwrap().write_image_data(&out).unwrap();
}

const SHAPES: [Shape; 5] = [Shape::Round, Shape::Cut, Shape::Slant, Shape::Hexagon, Shape::Bubble];
const CHECKER: Ground = Ground::Checker { one: [70, 74, 84], other: [92, 97, 108], side: 8 };

/// Every shape as a filling, a ring, a blur and one of these painted over another.
fn shapes(change: impl Fn(Quad, f32, f32) -> Quad) -> Vec<Quad> {
    let mut quads = Vec::new();
    for (row, shape) in SHAPES.into_iter().enumerate() {
        for (col, kind) in [Kind::Fill, Kind::Ring, Kind::Blur, Kind::Fill].into_iter().enumerate() {
            let (x, y) = (col as f32 * 84.0 + 42.0, row as f32 * 60.0 + 30.0);
            let line = if kind == Kind::Blur { 4.0 } else { 2.0 };
            let bend = if shape == Shape::Slant { 14.0 } else { 7.0 };
            let q = |half: [f32; 2], room| Quad {
                shape,
                bend,
                uv: [-22.0, 23.0, -12.0, 13.0],
                ..Quad::shape(x, y, half, room)
            };
            let q = |half, room| change(q(half, room), x, y);
            if col == 3 {
                let shadow = Quad { kind: Kind::Blur, line: 5.0, tint: [0, 0, 0, 220], ..q([28.0, 16.0], 15.0) };
                let edge = Quad { kind: Kind::Ring, line: 1.5, tint: [255; 4], ..q([28.0, 16.0], 9.0) };
                quads.extend([shadow, Quad { tint: [120, 60, 200, 170], ..q([28.0, 16.0], 9.0) }, edge]);
            } else {
                quads.push(Quad { kind, line, tint: [255, 230, 120, 255], ..q([28.0, 16.0], 14.0) });
            }
        }
    }
    quads
}

#[test]
fn shapes_and_kinds() {
    let straight = frame([336, 300], shapes(|q, _, _| q));
    let turned = frame([336, 300], shapes(|q, x, y| q.moved(&Plane::turn(17.0).around(x, y))));
    let flat = frame([336, 300], shapes(|q, x, y| q.moved(&Plane::flip(35.0, 50.0, 160.0).around(x, y))));
    save("soft-shapes.png", &[straight], CHECKER, 3);
    save("soft-shapes-turned.png", &[turned], CHECKER, 3);
    save("soft-shapes-tilted.png", &[flat], CHECKER, 3);
}

#[test]
fn colours_letters_and_light() {
    let mut quads = Vec::new();
    // Gradients: across, down, aslant, several turns, vanishing, on a ring and on a blur.
    let ramps = [[0.0, 1.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0], [0.0, 0.5, 0.5, 1.0], [0.0, 3.0, 0.3, 3.3]];
    for (i, ramp) in ramps.into_iter().enumerate() {
        let x = 45.0 + i as f32 * 85.0;
        quads.push(Quad { row: 0.0, ramp, bend: 8.0, ..Quad::shape(x, 24.0, [38.0, 18.0], 1.0) });
        quads.push(Quad {
            row: 1.0,
            ramp,
            bend: 8.0,
            kind: Kind::Ring,
            line: 3.0,
            ..Quad::shape(x, 68.0, [38.0, 18.0], 1.0)
        });
        let blur = Quad {
            row: 0.0,
            ramp,
            bend: 8.0,
            kind: Kind::Blur,
            line: 4.0,
            ..Quad::shape(x, 112.0, [30.0, 10.0], 12.0)
        };
        quads.push(blur);
        quads.push(
            Quad { row: 2.0, ramp, ..Quad::shape(x, 150.0, [38.0, 10.0], 1.0) }
                .moved(&Plane::turn(4.0).around(x, 150.0)),
        );
    }
    // Letters: as they are, in between pixels, larger, turned, tilted, with a gradient, as light.
    for n in 0..3 {
        let x = n as f32 * 22.0;
        let ramp = [0.0, 0.33, 0.0, 0.33].map(|v| v + n as f32 * 0.33);
        quads.push(letter(n, 8.0 + x, 175.0, 1.0));
        quads.push(letter(n, 80.4 + x, 175.3, 1.0));
        quads.push(Quad { row: 0.0, ramp, ..letter(n, 8.0 + x * 2.0, 210.0, 2.0) });
        quads.push(letter(n, 160.0 + x, 175.0, 1.0).moved(&Plane::turn(-12.0).around(190.0, 190.0)));
        quads.push(letter(n, 160.0 + x, 215.0, 1.4).moved(&Plane::flip(0.0, 55.0, 90.0).around(190.0, 235.0)));
        quads.push(
            Quad { row: 0.0, ramp, ..letter(n, 250.0 + x, 215.0, 1.0) }.moved(&Plane::skew(20.0).around(270.0, 230.0)),
        );
        quads.push(Quad { add: 1.0, tint: [80, 160, 255, 255], ..letter(n, 250.0 + x, 180.0, 1.0) });
        quads.push(Quad { add: 1.0, tint: [255, 90, 60, 255], ..letter(n, 253.0 + x, 183.0, 1.0) });
    }
    // Pictures: smaller, as they are, round, coloured, half there, as light, turned.
    let row = |i: f32| emote(26.0 + i * 47.0, 290.0, 20.0);
    quads.extend([emote(26.0, 290.0, 12.0), row(1.0), Quad { bend: 20.0, half: [14.0; 2], ..row(2.0) }]);
    quads.extend([Quad { tint: [120, 255, 255, 255], ..row(3.0) }, Quad { tint: [255, 255, 255, 128], ..row(4.0) }]);
    quads.extend([Quad { add: 1.0, ..row(5.0) }, row(6.0).moved(&Plane::turn(30.0).around(308.0, 290.0))]);
    let frame = frame([340, 320], quads);
    save("soft-colours.png", std::slice::from_ref(&frame), CHECKER, 3);
    save("soft-colours-white.png", &[frame], Ground::Colour([255; 3]), 3);
}

#[test]
fn every_step_of_the_lens() {
    let mut quads = Vec::new();
    for i in 0..3 {
        let y = 24.0 + i as f32 * 36.0;
        quads.push(Quad { tint: [20, 22, 40, 210], bend: 8.0, ..Quad::shape(75.0, y, [68.0, 15.0], 1.0) });
        quads.push(Quad {
            kind: Kind::Ring,
            line: 1.0,
            bend: 8.0,
            tint: [255, 160, 60, 255],
            ..Quad::shape(75.0, y, [68.0, 15.0], 1.0)
        });
        quads.push(emote(24.0, y, 11.0));
        for n in 0..3 {
            quads.push(Quad {
                tint: [[255, 90, 90, 255], [255; 4], [120, 230, 160, 255]][i],
                ..letter(n, 42.0 + n as f32 * 22.0, y - 14.0, 1.0)
            });
        }
    }
    let plain = frame([150, 120], quads);
    let tilt = |p: Plane| p.around(0.5, 0.5).back().unwrap();
    let none = Lens::default();
    let steps = [
        none,
        Lens { tilt: tilt(Plane::flip(0.0, 50.0, 1.6)), ..none },
        Lens { tilt: tilt(Plane::scale(0.8, 0.8).then(&Plane::turn(15.0))), ..none },
        Lens { curve: 0.7, ..none },
        Lens { curve: -0.7, ..none },
        Lens { wave: [5.0, 0.12, 0.0], ..none },
        Lens { glitch: 0.9, time: 1.3, ..none },
        Lens { pixels: 4.0, ..none },
        Lens { split: 2.5, ..none },
        Lens { glow: 1.0, ..none },
        Lens { hue: 2.1, ..none },
        Lens { gray: 1.0, ..none },
        Lens { lines: 0.5, ..none },
        Lens { noise: 0.8, ..none },
        Lens { alpha: 0.4, ..none },
        Lens { curve: 0.5, wave: [2.0, 0.2, 0.0], split: 1.5, glow: 0.6, lines: 0.4, noise: 0.3, ..none },
    ];
    // Four in a row: the pictures of a row become one, column by column.
    let mut out = Vec::new();
    let mut soft = Soft::new();
    for four in steps.chunks(4) {
        let mut cells = vec![Vec::new(); 4];
        for (cell, lens) in cells.iter_mut().zip(four) {
            soft.draw(&Frame { lens: Some(*lens), ..plain.clone() }).over(&CHECKER, cell);
        }
        for y in 0..120 {
            cells.iter().for_each(|cell| out.extend_from_slice(&cell[y * 600..][..600]));
        }
    }
    let show = Load::Part { tex: Tex(9), at: [0, 0], size: [600, 480], bytes: out };
    let q = Quad { kind: Kind::Picture, uv: [0.0, 0.0, 1.0, 1.0], ..Quad::shape(300.0, 240.0, [300.0, 240.0], 0.0) };
    let batch = Batch { first: 0, end: 1, image: Some(Tex(9)), ..Batch::default() };
    let loads = vec![Load::New { tex: Tex(9), format: Format::Image, size: [600, 480] }, show];
    let sheet = Frame { size: [600, 480], loads, quads: vec![q], batches: vec![batch], ..Frame::default() };
    save("soft-lens.png", &[sheet], CHECKER, 2);
}
