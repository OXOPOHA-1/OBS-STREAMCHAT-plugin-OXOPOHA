//! The software renderer against the rules, formula by formula.

mod reference;

use reference::Reference;
use streamchat_draw::soft::{Backdrop, Ground, Soft};
use streamchat_draw::*;

const SIZE: [u32; 2] = [72, 56];
const MASK: Tex = Tex(1);
const IMAGE: Tex = Tex(2);
const RAMPS: Tex = Tex(3);

/// Numbers that look like chance and are the same in every run.
struct Dice(u32);

impl Dice {
    fn roll(&mut self) -> f32 {
        self.0 += 1;
        chance(self.0, 77)
    }

    fn between(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.roll()
    }

    fn byte(&mut self) -> u8 {
        (self.roll() * 255.99) as u8
    }

    fn one<T: Copy>(&mut self, of: &[T]) -> T {
        of[(self.roll() * of.len() as f32) as usize]
    }
}

/// A mask, a picture and four gradients: a smooth one, hard stripes, one that vanishes and noise.
fn textures() -> Vec<Load> {
    let mut dice = Dice(9000);
    let mask = (0..32 * 32).map(|_| if dice.roll() < 0.3 { 255 } else { dice.byte() }).collect();
    let mut image = Vec::new();
    for _ in 0..32 * 32 {
        let a = dice.one(&[0, 255, 255, 140]);
        image.extend((0..3).map(|_| (dice.byte() as u32 * a / 255) as u8));
        image.push(a as u8);
    }
    let mut ramps = Vec::new();
    for x in 0..256 {
        ramps.extend([x as u8, 255 - x as u8, (x - 128i32).unsigned_abs().min(127) as u8 * 2, 255]);
    }
    for x in 0..256 {
        ramps.extend(if x / 32 % 2 == 0 { [255, 40, 0, 255] } else { [0, 90, 255, 255] });
    }
    for x in 0..256 {
        ramps.extend([200, 220, 40, (255 - x) as u8]);
    }
    ramps.extend((0..256 * 4).map(|_| dice.byte()));
    vec![
        Load::New { tex: MASK, format: Format::Mask, size: [32, 32] },
        Load::Part { tex: MASK, at: [0, 0], size: [32, 32], bytes: mask },
        Load::New { tex: IMAGE, format: Format::Image, size: [32, 32] },
        Load::Part { tex: IMAGE, at: [0, 0], size: [32, 32], bytes: image },
        Load::New { tex: RAMPS, format: Format::Image, size: [256, 4] },
        Load::Part { tex: RAMPS, at: [0, 0], size: [256, 4], bytes: ramps },
    ]
}

/// The quads in one batch, over a ground that is partly empty and partly see-through.
fn frame(quads: Vec<Quad>) -> Frame {
    let mut all = vec![
        Quad { tint: [30, 90, 160, 255], ..Quad::shape(20.0, 28.0, [20.0, 28.0], 0.0) },
        Quad { tint: [250, 200, 90, 120], ..Quad::shape(48.0, 28.0, [16.0, 28.0], 0.0) },
    ];
    all.extend(quads);
    let batch = Batch { first: 0, end: all.len() as u32, mask: Some(MASK), image: Some(IMAGE), ..Batch::default() };
    Frame { size: SIZE, loads: textures(), quads: all, batches: vec![batch], ramps: Some(RAMPS), ..Frame::default() }
}

/// Fails when a pixel is further from the rules than `most` of 255.
fn check(frame: &Frame, most: f64, what: &str) {
    let mut soft = Soft::new();
    let picture = soft.draw(frame);
    let mut wrong: Vec<usize> = (0..picture.pixels.len() / 4).collect();
    let mut last = String::new();
    // Where two sides of a shape are equally far, either may say how large a pixel is.
    for aside in [[0.0013, 0.0021], [-0.0017, 0.0009], [-0.0011, -0.0019], [0.0015, -0.0008]] {
        let right = Reference::default().draw(frame, aside);
        let far = |i: usize| {
            let is = &picture.pixels[i * 4..][..4];
            (0..4).map(|k| (is[k] as f64 - right[i][k] * 255.0).abs()).fold(0.0, f64::max)
        };
        wrong.retain(|&i| far(i) > most);
        let Some(&i) = wrong.first() else { return };
        let (place, should) = ([i as u32 % frame.size[0], i as u32 / frame.size[0]], right[i].map(|v| v * 255.0));
        last = format!("{:?} instead of {should:.1?} at {place:?}", &picture.pixels[i * 4..][..4]);
    }
    panic!("{what}: {last}\n{:#?}", frame.quads.last());
}

const SHAPES: [Shape; 5] = [Shape::Round, Shape::Cut, Shape::Slant, Shape::Hexagon, Shape::Bubble];
const SOLID: [Kind; 6] = [Kind::Fill, Kind::Ring, Kind::Blur, Kind::Picture, Kind::Halo, Kind::Inset];

/// Some quad of this kind and shape in the middle of the picture.
fn some(dice: &mut Dice, kind: Kind, shape: Shape) -> Quad {
    let half = [dice.between(9.0, 24.0), dice.between(8.0, 18.0)];
    let bend = dice.one(&[0.0, 1.0, 3.0, 5.5]);
    let shadow = matches!(kind, Kind::Blur | Kind::Halo | Kind::Inset);
    let line = if shadow { dice.between(1.0, 7.0) } else { dice.between(0.7, 5.0) };
    let room = if shadow { line * 3.0 } else { 1.5 };
    let mut q = Quad::shape(36.0 + dice.between(-6.0, 6.0), 28.0 + dice.between(-5.0, 5.0), half, room);
    q = Quad { kind, shape, bend, line, tint: [dice.byte(), dice.byte(), dice.byte(), 255], ..q };
    q.tint[3] = dice.one(&[255, 255, 128, 60]);
    q.add = dice.one(&[0.0, 0.0, 0.5, 1.0]);
    if dice.roll() < 0.4 {
        q.row = dice.one(&[0.0, 1.0, 2.0]);
        let (a, across, down) = (dice.between(-2.0, 2.0), dice.between(-1.5, 1.5), dice.between(-1.5, 1.5));
        let (across, down) = dice.one(&[(across, down), (across, 0.0), (0.0, down)]);
        q.ramp = [a, a + across, a + down, a + across + down];
    }
    if shape == Shape::Hexagon {
        // Larger corners than fit are made smaller; the rules leave open how.
        q.bend = bend.min(half[1] * 0.4);
    }
    if shape == Shape::Bubble {
        let (x, side) = (dice.between(-0.4, 0.4) * half[0], dice.one(&[-1.0, 1.0]));
        q.uv = [x + dice.between(-4.0, 4.0), (half[1] + 7.0) * side, x, (half[1] - 1.0) * side];
        q.on[1] -= 7.0;
        q.on[3] += 7.0;
        q = q.spread(36.0, 28.0);
    } else if kind == Kind::Picture {
        q.uv = [dice.roll() * 0.3, dice.roll() * 0.3, 0.7 + dice.roll() * 0.3, 0.7 + dice.roll() * 0.3];
    }
    if matches!(kind, Kind::Halo | Kind::Inset) {
        let less = dice.one(&[0.0, 2.0, -1.5]);
        let bend = if shape == Shape::Slant { bend } else { (q.bend - less).max(0.0) };
        q.cut = [dice.one(&[0.0, 1.0, -3.4]), dice.one(&[0.0, 2.0, 4.3]), less, bend];
    }
    q
}

fn each_kind(times: u32, mut test: impl FnMut(&mut Dice, Quad, String)) {
    for (k, kind) in SOLID.into_iter().enumerate() {
        for (s, shape) in SHAPES.into_iter().enumerate() {
            if kind == Kind::Picture && shape == Shape::Bubble {
                continue;
            }
            for n in 0..times {
                let mut dice = Dice(100_000 * (k * 10 + s) as u32 + 1000 * n);
                let q = some(&mut dice, kind, shape);
                test(&mut dice, q, format!("{kind:?} {shape:?} {n}"));
            }
        }
    }
}

#[test]
fn unturned_shapes() {
    each_kind(16, |_, q, what| check(&frame(vec![q]), 2.5, &what));
}

#[test]
fn boxes_at_whole_pixels() {
    each_kind(6, |_, mut q, what| {
        q.half = q.half.map(f32::round);
        (q.bend, q.on) = (q.bend.round(), [-q.half[0], -q.half[1], q.half[0], q.half[1]]);
        check(&frame(vec![q.spread(36.0, 28.0)]), 2.5, &what);
    });
}

#[test]
fn stretched_and_mirrored_shapes() {
    each_kind(6, |dice, q, what| {
        let plane = Plane::scale(dice.one(&[0.5, -0.8, 1.3]), dice.one(&[0.7, -1.0, 1.0])).around(36.0, 28.0);
        // Pictures of nothing but noise, enlarged: the places between texels are rounded as well.
        check(&frame(vec![q.moved(&plane)]), 3.0, &what);
    });
}

#[test]
fn turned_shapes() {
    each_kind(10, |dice, q, what| {
        let plane = Plane::scale(0.8, dice.between(0.6, 1.0)).then(&Plane::turn(dice.between(0.0, 360.0)));
        let plane = plane.then(&Plane::skew(dice.one(&[0.0, 15.0])));
        check(&frame(vec![q.moved(&plane.around(36.0, 28.0))]), 6.0, &what);
    });
}

#[test]
fn shapes_in_perspective() {
    each_kind(10, |dice, q, what| {
        let plane = Plane::flip(dice.between(-60.0, 60.0), dice.between(-60.0, 60.0), 150.0);
        let plane = plane.then(&Plane::turn(dice.one(&[0.0, 25.0])));
        check(&frame(vec![q.moved(&plane.around(36.0, 28.0))]), 6.0, &what);
    });
}

/// A part of the mask at a place in the picture, `scale` times as large.
fn letter(x: f32, y: f32, scale: [f32; 2]) -> Quad {
    let (w, h) = (14.0, 18.0);
    let (l, t) = (5.0 / 32.0, 7.0 / 32.0);
    let on = [0.0, 0.0, w * scale[0], h * scale[1]];
    let uv = [l, t, l + w / 32.0, t + h / 32.0];
    Quad { kind: Kind::Mask, on, uv, ..Quad::default() }.spread(x, y)
}

#[test]
fn letters_in_every_place_and_size() {
    let mut dice = Dice(5);
    for scale in [[1.0, 1.0], [1.7, 1.7], [0.6, 1.2]] {
        for [x, y] in [[20.0, 15.0], [20.25, 15.0], [20.0, 15.6], [-4.0, 41.0], [-3.7, -6.2], [65.0, 50.5]] {
            for (row, tint) in
                [(-1.0, [255; 4]), (-1.0, [200, 10, 90, 130]), (0.0, [255; 4]), (1.0, [200, 255, 90, 130])]
            {
                let ramp = [0.1, dice.between(0.0, 3.0), 0.1, 0.4];
                let q = Quad { row, tint, ramp, ..letter(x, y, scale) };
                check(&frame(vec![q]), 2.0, &format!("scale {scale:?} at {x} {y}"));
                let turn = Plane::turn(dice.between(5.0, 350.0)).around(30.0, 25.0);
                check(&frame(vec![q.moved(&turn)]), 6.0, &format!("turned, scale {scale:?} at {x} {y}"));
                let flip = Plane::flip(30.0, 50.0, 100.0).around(30.0, 25.0);
                check(&frame(vec![q.moved(&flip)]), 6.0, &format!("tilted, scale {scale:?} at {x} {y}"));
            }
        }
    }
}

#[test]
fn a_quad_that_fits_no_plane_is_two_triangles() {
    let mut q = Quad { row: 0.0, ramp: [0.0, 1.0, 0.0, 1.0], ..letter(20.2, 10.3, [2.0, 2.0]) };
    q.at[1][0] += 9.0;
    q.at[3][1] -= 7.0;
    check(&frame(vec![q]), 6.0, "bent");
}

#[test]
fn nothing_outside_the_clip_and_less_towards_the_edges() {
    let mut dice = Dice(31);
    for kind in [Kind::Fill, Kind::Blur, Kind::Picture, Kind::Mask] {
        for turn in [0.0, 31.0] {
            let q = if kind == Kind::Mask { letter(3.0, 4.0, [3.0, 2.0]) } else { some(&mut dice, kind, Shape::Round) };
            let mut frame = frame(vec![q.moved(&Plane::turn(turn).around(36.0, 28.0)), letter(1.0, 1.0, [1.0, 1.0])]);
            frame.batches[0].clip = Some([3.0, 2.0, 61.0, 50.0]);
            check(&frame, if turn == 0.0 { 2.0 } else { 6.0 }, &format!("clip, {kind:?}, {turn}"));
            frame.batches[0].clip = Some([-40.0, 20.4, 30.0, 900.0]);
            frame.batches[0].fade = true;
            for fade in [[20.0, 0.0, 0.0, 0.0], [10.0, 30.0, 25.0, 9.0], [0.0, 0.0, 80.0, 80.0]] {
                check(
                    &Frame { fade, ..frame.clone() },
                    if turn == 0.0 { 2.5 } else { 6.0 },
                    &format!("{fade:?}, {kind:?}, {turn}"),
                );
            }
            // Through a window with different corners, and through one that is half outside.
            for (at, bend) in [([9.0, 6.0, 60.0, 47.0], [12.5, 0.0, 6.0, 20.0]), ([-8.0, 4.0, 40.0, 90.0], [15.0; 4])] {
                for fade in [[0.0; 4], [12.0, 0.0, 0.0, 20.0]] {
                    for clip in [None, Some([20.0, 0.0, 70.0, 30.0])] {
                        let mut frame = Frame { fade, window: Some(Window { at, bend }), ..frame.clone() };
                        frame.batches[0].clip = clip;
                        check(
                            &frame,
                            if turn == 0.0 { 3.0 } else { 6.5 },
                            &format!("window {at:?} {bend:?}, {fade:?}, {clip:?}, {kind:?}, {turn}"),
                        );
                    }
                }
            }
        }
    }
}

/// A picture with something of everything to look at through a lens.
fn scenery() -> Frame {
    let mut dice = Dice(400);
    let quads = SHAPES.map(|shape| Quad { add: 0.0, ..some(&mut dice, Kind::Fill, shape) });
    let mut quads: Vec<Quad> =
        quads.into_iter().enumerate().map(|(i, q)| q.shifted(i as f32 * 14.0 - 30.0, i as f32 * 11.0 - 22.0)).collect();
    quads.push(Quad { add: 1.0, tint: [90, 200, 60, 200], ..letter(30.0, 20.0, [2.0, 1.0]) });
    frame(quads)
}

#[test]
fn every_step_of_the_lens() {
    let tilt = Plane::flip(35.0, -25.0, 2.0).around(0.5, 0.5);
    let tilt = tilt.back().unwrap();
    let steps: [(&str, Lens); 17] = [
        ("nothing", Lens::default()),
        ("tilt", Lens { tilt, ..Lens::default() }),
        ("turn", Lens { tilt: Plane::turn(20.0).around(0.5, 0.5), ..Lens::default() }),
        ("curve in", Lens { curve: 0.8, ..Lens::default() }),
        ("curve out", Lens { curve: -0.5, ..Lens::default() }),
        ("wave", Lens { wave: [5.3, 0.21, 1.0], ..Lens::default() }),
        ("glitch", Lens { glitch: 1.0, time: 2.4, ..Lens::default() }),
        ("blocks", Lens { pixels: 5.0, ..Lens::default() }),
        ("a touch of blocks", Lens { pixels: 1.3, ..Lens::default() }),
        ("odd blocks", Lens { pixels: 7.4, wave: [3.0, 0.3, 0.0], ..Lens::default() }),
        ("split", Lens { split: 3.0, ..Lens::default() }),
        ("odd split", Lens { split: 2.6, pixels: 3.0, ..Lens::default() }),
        ("hue", Lens { hue: 2.0, ..Lens::default() }),
        ("gray", Lens { gray: 0.6, hue: -0.7, ..Lens::default() }),
        ("lines", Lens { lines: 0.5, ..Lens::default() }),
        ("noise", Lens { noise: 0.8, time: 1.7, ..Lens::default() }),
        ("alpha", Lens { alpha: 0.4, ..Lens::default() }),
    ];
    for (what, lens) in steps {
        // Turning the hue enlarges what was rounded before.
        let most = if lens.hue != 0.0 { 4.0 } else { 2.5 };
        check(&Frame { lens: Some(lens), ..scenery() }, most, what);
    }
    let all = Lens {
        tilt,
        curve: 0.4,
        wave: [3.0, 0.2, 0.5],
        glitch: 0.7,
        split: 1.5,
        hue: 1.0,
        gray: 0.2,
        lines: 0.3,
        noise: 0.2,
        alpha: 0.9,
        time: 3.1,
        ..Lens::default()
    };
    check(&Frame { lens: Some(all), ..scenery() }, 6.0, "everything at once");
}

#[test]
fn glow_is_the_picture_out_of_focus() {
    check(&Frame { lens: Some(Lens { glow: 0.7, ..Lens::default() }), ..scenery() }, 3.0, "glow");
    // The same in a size where the blur is larger than its least.
    let mut large = scenery();
    large.size = [90, 700];
    large.quads.push(Quad { tint: [255, 80, 80, 255], ..Quad::shape(50.0, 400.0, [21.3, 90.0], 1.0) });
    large.batches[0].end += 1;
    check(&Frame { lens: Some(Lens { glow: 1.0, ..Lens::default() }), ..large }, 3.0, "large glow");
}

/// What frosted glass makes of the things behind it, by the letter of the rules.
#[test]
fn glass_puts_what_is_behind_it_out_of_focus() {
    let mut dice = Dice(52);
    let size = [96, 80];
    let ground: Vec<u8> = (0..size[0] * size[1] * 3).map(|i| if i / 3 % 96 < 40 { 200 } else { dice.byte() }).collect();
    for sigma in [1.5, 4.0, 11.0] {
        let pane = Quad { bend: 9.0, tint: [255; 4], ..Quad::shape(50.0, 41.0, [31.0, 24.0], 1.0) };
        let half = Quad { tint: [255, 255, 255, 128], ..pane.shifted(0.0, 30.0) };
        let mut glass = Glass { sigma, quads: vec![pane, half], batches: Vec::new() };
        glass.batches = vec![Batch { first: 0, end: 2, ..Batch::default() }];
        let front = Quad { tint: [20, 20, 30, 120], ..pane };
        let batches = vec![Batch { first: 0, end: 1, ..Batch::default() }];
        let frame = Frame { size, quads: vec![front], batches, glass, ..Frame::default() };

        let mut soft = Soft::new();
        let mut is = Vec::new();
        soft.draw_over(&frame, &mut Backdrop::new(&Ground::Picture { size, rgb: &ground }, size), &mut is);

        let draw = |frame: &Frame| Reference::default().draw(frame, [0.0013, 0.0021]);
        let panes = Frame { quads: frame.glass.quads.clone(), batches: frame.glass.batches.clone(), ..frame.clone() };
        let (panes, front) = (draw(&panes), draw(&frame));
        let sharp: Vec<reference::Colour> =
            ground.chunks(3).map(|c| [c[0], c[1], c[2], 255].map(|v| v as f64 / 255.0)).collect();
        let soft = reference::blurred(&sharp, size[0] as usize, size[1] as usize, sigma as f64);
        for i in 0..sharp.len() {
            let c: [f64; 3] = std::array::from_fn(|k| soft[i][k] / soft[i][3]);
            let grey = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
            let vivid = c.map(|v| (grey + (v - grey) * VIVID as f64).clamp(0.0, 1.0));
            for k in 0..3 {
                let behind = sharp[i][k] + (vivid[k] - sharp[i][k]) * panes[i][3];
                let should = (front[i][k] + behind * (1.0 - front[i][3])) * 255.0;
                let off = (is[i * 4 + k] as f64 - should).abs();
                // Noise shows how small the picture is in which it is blurred.
                assert!(off < 7.0, "{sigma}: {off:.1} at {:?}, {k}", [i % 96, i / 96]);
            }
        }
    }
}

#[test]
fn neighbours_leave_no_holes_and_no_seams() {
    // A picture cut into tiles must look like the picture in one piece, however it is turned.
    for degrees in [0.0, 3.0, 45.0, 77.7, 200.0] {
        let plane = Plane::turn(degrees).then(&Plane::flip(20.0, 30.0, 300.0)).around(36.0, 28.0);
        let mut tiles = Vec::new();
        for i in 0..63 {
            let (x, y) = ((i % 9) as f32 * 5.3 + 12.1, (i / 9) as f32 * 5.7 + 8.3);
            let tile =
                Quad { half: [90.0; 2], on: [0.0, 0.0, 5.3, 5.7], tint: [255, 255, 255, 128], ..Quad::default() };
            let mut tile = tile.spread(x, y);
            // The very same corners as those of the neighbour.
            for (k, c) in tile.at.iter_mut().enumerate() {
                let (col, row) = (i % 9 + k % 2, i / 9 + k / 2);
                *c = plane.corner([col as f32 * 5.3 + 12.1, row as f32 * 5.7 + 8.3, 1.0]);
            }
            tiles.push(tile);
        }
        let batch = Batch { first: 0, end: 63, ..Batch::default() };
        let mut soft = Soft::new();
        let picture = soft.draw(&Frame { size: SIZE, quads: tiles, batches: vec![batch], ..Frame::default() });
        let middle = |x: usize, y: usize| picture.pixels[(y * SIZE[0] as usize + x) * 4 + 3];
        for y in 0..SIZE[1] as usize {
            for x in 0..SIZE[0] as usize {
                let a = middle(x, y);
                assert!(a == 0 || a == 128, "{degrees}: {a} at {x} {y}");
                let p = plane.back().unwrap().point(x as f32 + 0.5, y as f32 + 0.5);
                let deep = (p[0] - 12.1).min(59.8 - p[0]).min(p[1] - 8.3).min(48.2 - p[1]);
                assert!(deep < 0.01 || a == 128, "{degrees}: a hole at {x} {y}");
            }
        }
    }
}

#[test]
fn textures_stay_and_go() {
    let mut soft = Soft::new();
    let mut frame = frame(vec![letter(20.0, 15.0, [1.0, 1.0])]);
    let full = soft.draw(&frame).clone();
    frame.loads.clear();
    assert_eq!(soft.draw(&frame), &full);
    // Without its texture a letter is not there, and nothing else happens.
    frame.loads = vec![Load::Drop(MASK)];
    let without = soft.draw(&frame).clone();
    assert_ne!(without, full);
    frame.quads.pop();
    assert_eq!(soft.draw(&frame), &without);
}

#[test]
fn nonsense_does_no_harm() {
    let nan = f32::NAN;
    let mut quads = vec![
        Quad::shape(nan, 3.0, [4.0, 4.0], 1.0),
        Quad::shape(1e30, 3.0, [f32::MAX, 4.0], 1.0),
        Quad { half: [nan; 2], bend: nan, ..Quad::shape(30.0, 30.0, [9.0, 9.0], 1.0) },
        Quad { kind: Kind::Blur, line: 0.0, ..Quad::shape(30.0, 30.0, [9.0, 9.0], 1.0) },
        Quad { row: 1e9, ramp: [1e30; 4], ..Quad::shape(30.0, 30.0, [9.0, 9.0], 1.0) },
        Quad { uv: [1e20, nan, -1e20, 5.0], ..letter(3.0, 3.0, [1.0, 1.0]) },
        Quad { uv: [1e20, nan, -1e20, 5.0], kind: Kind::Picture, ..Quad::shape(30.0, 30.0, [9.0, 9.0], 1.0) },
        Quad { shape: Shape::Bubble, uv: [0.0; 4], ..Quad::shape(30.0, 30.0, [0.0, 0.0], 1.0) },
        Quad { shape: Shape::Hexagon, bend: 900.0, ..Quad::shape(30.0, 30.0, [0.0, 7.0], 1.0) },
        Quad { shape: Shape::Cut, bend: 900.0, ..Quad::shape(30.0, 30.0, [0.0, 7.0], 1.0) },
    ];
    let turned: Vec<Quad> = quads.iter().map(|q| q.moved(&Plane::flip(89.9, 80.0, 1.0))).collect();
    quads.extend(turned);
    let mut frame = frame(quads);
    frame.batches.push(Batch {
        first: 5,
        end: 9000,
        clip: Some([nan, 5.0, -3.0, 1e30]),
        fade: true,
        ..Batch::default()
    });
    frame.batches.push(Batch { first: 9, end: 2, ..Batch::default() });
    frame.loads.push(Load::Part { tex: MASK, at: [30, 30], size: [9, 9], bytes: vec![1; 81] });
    frame.loads.push(Load::Part { tex: MASK, at: [90, 30], size: [9, 9], bytes: vec![1; 3] });
    frame.loads.push(Load::New { tex: Tex(9), format: Format::Mask, size: [0, 5] });
    let odd =
        Lens { tilt: Plane([[nan; 3]; 3]), curve: nan, wave: [nan; 3], pixels: nan, split: 1e30, ..Lens::default() };
    for lens in [None, Some(odd), Some(Lens { split: nan, glow: 1e30, pixels: 1e30, ..Lens::default() })] {
        for size in [SIZE, [0, 0], [1, 1], [3, 0]] {
            let mut soft = Soft::new();
            let picture = soft.draw(&Frame { size, lens, ..frame.clone() });
            assert_eq!(picture.pixels.len(), (size[0] * size[1] * 4) as usize);
        }
    }
}
