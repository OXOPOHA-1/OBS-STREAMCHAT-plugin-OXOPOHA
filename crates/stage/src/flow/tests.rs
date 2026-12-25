use super::*;
use crate::design::{Ease, Place};

fn space() -> Space {
    let pull = Pull::new(200.0, Ease::Smooth);
    Space {
        area: [10.0, 10.0, 410.0, 610.0],
        scale: 1.0,
        dt: 1.0 / 60.0,
        pull,
        whole: true,
        paused: false,
        still: false,
        held: None,
    }
}

fn flow(kind: FlowKind) -> Flow {
    let from = if kind == FlowKind::Fall { Side::Top } else { Flow::default().from };
    Flow { kind, from, gap: 4.0, ..Flow::default() }
}

fn bodies(n: u32, size: [f32; 2]) -> Vec<Body> {
    (0..n).map(|i| Body { who: i, ..Body::new(u64::from(i) + 1, size, i, u64::from(i), false) }).collect()
}

/// The same, there before anybody looked.
fn standing(n: u32, size: [f32; 2]) -> Vec<Body> {
    let mut all = bodies(n, size);
    all.iter_mut().for_each(|b| b.old = true);
    all
}

fn run(a: &mut Arranger, b: &mut [Body], f: &Flow, seconds: f32) {
    let s = space();
    for _ in 0..(seconds * 60.0) as u32 {
        b.iter_mut().filter(|b| b.placed).for_each(|b| b.age += s.dt);
        a.arrange(b, f, &s);
    }
}

/// Whether two of them come closer to each other than this.
fn touch(all: &[Body], gap: f32) -> bool {
    let here: Vec<&Body> = all.iter().filter(|b| b.here()).collect();
    let close = |a: &Body, b: &Body, i: usize| {
        let (p, q) = (a.side(i).at, b.side(i).at);
        p < q + b.size[i] + gap && q < p + a.size[i] + gap
    };
    here.iter().enumerate().any(|(i, a)| here[i + 1..].iter().any(|b| close(a, b, 0) && close(a, b, 1)))
}

fn heights(b: &[Body]) -> Vec<f32> {
    b.iter().map(|b| b.y.at).collect()
}

#[test]
fn a_column_moves_as_one_strip() {
    let f = flow(FlowKind::Column);
    let (mut a, mut b) = (Arranger::default(), standing(3, [100.0, 30.0]));
    assert!(!a.arrange(&mut b, &f, &space()), "everything is in its place at once");
    assert_eq!(heights(&b), [512.0, 546.0, 580.0]);

    // New ones come in with the others, and nobody covers anybody on the way.
    let glued = |b: &[Body]| b.windows(2).all(|w| (w[1].y.at - w[0].y.at - w[0].size[1] - 4.0).abs() < 0.01);
    b.push(Body::new(9, [100.0, 50.0], 9, 9, false));
    for tick in 0..80 {
        if tick == 5 {
            b.extend([10, 11].map(|n| Body::new(n, [100.0, 40.0], n as u32, n, false)));
        }
        let there = !a.arrange(&mut b, &f, &space());
        assert!(!there || tick > 5 && b[3].y.at == 472.0, "{tick}");
        assert!(there || tick < 40, "{tick}");
        assert!(glued(&b), "{tick}: {:?}", heights(&b));
        if tick == 0 {
            assert!(b[3].y.at > 590.0 && b[3].y.at < 614.0, "it begins below the edge: {}", b[3].y.at);
        }
    }
    assert_eq!(heights(&b)[2..], [438.0, 472.0, 526.0, 570.0]);

    // So does the first one of all.
    let mut b = bodies(1, [100.0, 30.0]);
    let mut a = Arranger::default();
    a.arrange(&mut b, &f, &space());
    assert!(b[0].y.at > 590.0);

    let top = Flow { from: Side::Top, ..f };
    let (mut a, mut b) = (Arranger::default(), standing(2, [100.0, 30.0]));
    a.arrange(&mut b, &top, &space());
    assert_eq!((b[0].y.at, b[1].y.at), (44.0, 10.0));
    b.push(Body::new(8, [100.0, 20.0], 8, 8, false));
    a.arrange(&mut b, &top, &space());
    assert!(b[2].y.at < 0.0 && b[2].y.at > -14.0, "{}", b[2].y.at);
}

#[test]
fn what_grows_keeps_its_end_and_its_side() {
    let f = Flow { align: Align::End, ..flow(FlowKind::Column) };
    let (mut a, mut b) = (Arranger::default(), standing(3, [100.0, 30.0]));
    a.arrange(&mut b, &f, &space());
    b[2].size = [160.0, 50.0];
    assert!(a.arrange(&mut b, &f, &space()), "the others make room");
    assert_eq!((b[2].x.at, b[2].y.at), (250.0, 560.0));
    assert!(b[1].y.at < 546.0 && b[1].y.at > 526.0);
    let top = Flow { from: Side::Top, align: Align::Center, ..f };
    let (mut a, mut b) = (Arranger::default(), standing(2, [100.0, 30.0]));
    a.arrange(&mut b, &top, &space());
    b[1].size = [200.0, 60.0];
    a.arrange(&mut b, &top, &space());
    assert_eq!((b[1].x.at, b[1].y.at), (110.0, 10.0));
}

#[test]
fn what_does_not_fit_fades_away_as_a_whole() {
    let f = flow(FlowKind::Column);
    let (mut a, mut b) = (Arranger::default(), bodies(3, [100.0, 250.0]));
    a.arrange(&mut b, &f, &space());
    let shown = |b: &[Body]| b.iter().map(Body::shown).collect::<Vec<_>>();
    assert_eq!((shown(&b), a.extent), (vec![0.0, 1.0, 1.0], Some([106.0, 610.0])));
    // One more: the one that has to make room for it fades on its way out.
    b.push(Body::new(9, [100.0, 250.0], 9, 9, false));
    assert!(a.arrange(&mut b, &f, &space()));
    assert!(b[1].shown() < 1.0 && b[1].shown() > 0.5, "{}", b[1].shown());
    run(&mut a, &mut b, &f, 1.0);
    assert_eq!(shown(&b), [0.0, 0.0, 1.0, 1.0]);
    // It is there again as soon as there is room.
    b[3].leaving = true;
    run(&mut a, &mut b, &f, 1.0);
    assert_eq!(shown(&b), [0.0, 1.0, 1.0, 1.0]);
    // The newest is shown however large it is, and nothing is hidden where edges may cut.
    let mut b = bodies(2, [100.0, 900.0]);
    Arranger::default().arrange(&mut b, &f, &space());
    assert_eq!(shown(&b), [0.0, 1.0]);
    let mut b = bodies(2, [100.0, 900.0]);
    Arranger::default().arrange(&mut b, &f, &Space { whole: false, ..space() });
    assert_eq!(shown(&b), [1.0, 1.0]);
}

#[test]
fn sides_and_middles() {
    let f = |align| Flow { align, ..flow(FlowKind::Column) };
    for (align, want) in [
        (Align::Start, [10.0, 10.0]),
        (Align::Center, [160.0, 160.0]),
        (Align::End, [310.0, 310.0]),
        (Align::Zigzag, [10.0, 310.0]),
        (Align::Sides, [10.0, 310.0]),
    ] {
        let mut b = bodies(2, [100.0, 30.0]);
        Arranger::default().arrange(&mut b, &f(align), &space());
        assert_eq!([b[0].x.at, b[1].x.at], want, "{align:?}");
        // The same in a mirror.
        let mut b = bodies(2, [100.0, 30.0]);
        Arranger::default().arrange(&mut b, &Flow { mirror: true, ..f(align) }, &space());
        assert_eq!([b[0].x.at, b[1].x.at], want.map(|x| 320.0 - x), "{align:?}");
        for (b, x) in b.iter().zip(want) {
            let f = Flow { mirror: true, ..f(align) };
            assert_eq!(stands_right(&f, b.align, b.number, b.who), align != Align::Center && x < 100.0, "{align:?}");
        }
    }
}

#[test]
fn one_that_leaves_in_the_middle_gives_its_room_away() {
    let f = flow(FlowKind::Column);
    let (mut a, mut b) = (Arranger::default(), standing(3, [100.0, 30.0]));
    a.arrange(&mut b, &f, &space());
    b[1].leaving = true;
    run(&mut a, &mut b, &f, 1.0);
    assert_eq!((b[0].y.at, b[1].y.at, b[2].y.at), (546.0, 546.0, 580.0));
    // The oldest one that is pushed out moves on with the others.
    let mut b = standing(3, [100.0, 30.0]);
    let mut a = Arranger::default();
    a.arrange(&mut b, &f, &space());
    b[0].leaving = true;
    b.push(Body::new(8, [100.0, 30.0], 8, 8, false));
    run(&mut a, &mut b, &f, 1.0);
    assert_eq!(b[0].y.at, 478.0);
}

#[test]
fn a_running_line_keeps_its_distances_and_empties_itself() {
    let f = Flow { from: Side::Right, speed: 300.0, ..flow(FlowKind::Run) };
    let (mut a, mut b) = (Arranger::default(), bodies(4, [150.0, 30.0]));
    for _ in 0..90 {
        a.arrange(&mut b, &f, &space());
        for w in b.windows(2).filter(|w| w[1].placed && !w[0].out) {
            assert!((w[1].x.at - w[0].x.at - 154.0).abs() < 0.01);
        }
    }
    assert!(b[0].x.at < 410.0);
    run(&mut a, &mut b, &f, 6.0);
    assert!(b.iter().all(|b| b.out));
    // The history fills the line from the start.
    let mut b = bodies(5, [150.0, 30.0]);
    b.iter_mut().for_each(|b| b.old = true);
    Arranger::default().arrange(&mut b, &f, &space());
    assert!((b[4].x.at + 150.0 + 4.0 - 410.0).abs() < 6.0, "{}", b[4].x.at);
}

#[test]
fn lanes_do_not_cross() {
    let f = Flow { from: Side::Right, speed: 200.0, spread: 100.0, ..flow(FlowKind::Lanes) };
    let mut a = Arranger::default();
    let mut b: Vec<Body> = Vec::new();
    for tick in 0..900u32 {
        if tick % 20 == 0 && tick < 600 {
            let n = tick / 20;
            b.push(Body::new(u64::from(n) + 1, [80.0 + (n % 5) as f32 * 40.0, 36.0], n, 0, false));
        }
        a.arrange(&mut b, &f, &space());
        let here: Vec<&Body> = b.iter().filter(|b| b.here()).collect();
        for (i, x) in here.iter().enumerate() {
            for y in &here[i + 1..] {
                let apart = x.x.at >= y.x.at + y.size[0]
                    || y.x.at >= x.x.at + x.size[0]
                    || x.y.at >= y.y.at + y.size[1]
                    || y.y.at >= x.y.at + x.size[1];
                assert!(apart, "tick {tick}: {:?} {:?}", (x.x.at, x.y.at, x.size), (y.x.at, y.y.at, y.size));
            }
        }
    }
    run(&mut a, &mut b, &f, 8.0);
    assert!(b.iter().all(|b| b.out));
}

#[test]
fn free_places_avoid_one_another_and_stay_inside() {
    let f = Flow { spread: 100.0, ..flow(FlowKind::Free) };
    let inside = |b: &Body| b.x.at >= 10.0 && b.x.at + 120.0 <= 410.0 && b.y.at >= 10.0 && b.y.at + 40.0 <= 610.0;
    for seed in 0..12u32 {
        let new = |n: u32| Body::new(u64::from(n) + 1, [120.0, 40.0], seed * 100 + n, u64::from(n), false);
        let mut b: Vec<Body> = (0..14).map(new).collect();
        run(&mut Arranger::default(), &mut b, &f, 0.1);
        assert!(b.iter().all(inside) && !touch(&b, f.gap - 0.1), "{seed}");
        // When there is no room left, whoever is covered goes.
        b.extend((14..40).map(new));
        run(&mut Arranger::default(), &mut b, &f, 0.1);
        assert!(b.iter().any(|b| b.dismissed) && b.iter().filter(|b| !b.dismissed).count() > 12);
    }
}

#[test]
fn one_at_a_time_and_everyone_gets_a_moment() {
    let f = Flow { at: Place::Bottom, ..flow(FlowKind::Single) };
    let (mut a, mut b) = (Arranger::default(), bodies(1, [200.0, 100.0]));
    b[0].need = 1.5;
    a.arrange(&mut b, &f, &space());
    assert_eq!((b[0].x.at, b[0].y.at), (110.0, 510.0));
    assert!(!a.arrange(&mut b, &f, &space()) && a.until.is_none(), "it stays until somebody else comes");
    b.extend((2..5).map(|i| Body::new(i, [200.0, 100.0], i as u32, 0, false)));
    run(&mut a, &mut b, &f, 1.2);
    assert!(!b[0].dismissed && b[3].waiting && b[1].out && b[2].out);
    assert!(a.until.is_some_and(|s| s > 0.1 && s < 0.4), "{:?}", a.until);
    run(&mut a, &mut b, &f, 0.5);
    assert!(b[0].dismissed && !b[3].placed);
    // Its place is free only when it is gone.
    b[0].leaving = true;
    run(&mut a, &mut b, &f, 0.1);
    assert!(b[3].waiting);
    b.remove(0);
    run(&mut a, &mut b, &f, 0.1);
    assert!(b[2].placed && !b[2].waiting);
    // One of a kind that shows each message for some time only goes by itself.
    let short = Flow { life: 2.0, ..f };
    b[2].age = 0.0;
    run(&mut a, &mut b, &short, 1.0);
    assert!(!b[2].dismissed && a.until.is_some_and(|s| s < 1.1));
    a.arrange(&mut b, &short, &Space { paused: true, ..space() });
    run(&mut a, &mut b, &short, 1.2);
    assert!(b[2].dismissed);
}

#[test]
fn every_donation_gets_its_turn_when_one_message_is_shown_at_a_time() {
    let f = Flow { at: Place::Bottom, ..flow(FlowKind::Single) };
    let (mut a, mut b) = (Arranger::default(), bodies(1, [200.0, 100.0]));
    b[0].need = 2.0;
    run(&mut a, &mut b, &f, 0.1);
    for (key, precious) in [(2, false), (3, true), (4, false), (5, true)] {
        b.push(Body { precious, need: if precious { 4.0 } else { 1.0 }, ..Body::new(key, [200.0, 50.0], 0, 0, false) });
    }
    let mut seen: Vec<(u64, f32)> = Vec::new();
    for _ in 0..60 * 14 {
        run(&mut a, &mut b, &f, 0.017);
        b.retain(|b| !b.dismissed && !b.out);
        assert!(b.iter().filter(|b| b.placed).count() <= 1);
        if let Some(b) = b.iter().find(|b| b.placed) {
            if seen.last().is_none_or(|s| s.0 != b.key) {
                seen.push((b.key, 0.0));
            }
            seen.last_mut().unwrap().1 += 1.0 / 60.0;
        }
    }
    assert_eq!(seen.iter().map(|s| s.0).collect::<Vec<_>>(), [1, 3, 5, 4]);
    assert!(seen[0].1 < 1.3 && (seen[1].1 - 4.0).abs() < 0.1 && (seen[2].1 - 4.0).abs() < 0.1, "{seen:?}");
}

#[test]
fn falling_messages_come_to_rest_on_top_of_one_another() {
    let f = Flow { spread: 60.0, ..flow(FlowKind::Fall) };
    let mut a = Arranger::default();
    let mut b: Vec<Body> = Vec::new();
    let s = space();
    let mut moving = true;
    for tick in 0..1200u32 {
        if tick % 30 == 0 && b.len() < 12 {
            let n = tick / 30;
            b.push(Body::new(u64::from(n) + 1, [90.0 + (n % 4) as f32 * 30.0, 36.0], n, 0, false));
        }
        moving = a.arrange(&mut b, &f, &s);
        assert!(b.iter().all(|b| b.x.at.is_finite() && b.y.at.is_finite() && b.turn.is_finite()));
    }
    assert!(!moving, "it comes to rest");
    for b in &b {
        let middle = [b.x.at + b.size[0] / 2.0, b.y.at + b.size[1] / 2.0];
        assert!(middle[0] > 10.0 && middle[0] < 410.0 && middle[1] < 600.0 && middle[1] > 200.0, "{middle:?}");
    }
    assert!(sunk(&b) < 2.0, "{}", sunk(&b));
    // Most of them can be read without turning one's head.
    let readable = b.iter().filter(|b| b.turn.to_radians().cos() > 0.75).count();
    assert!(readable >= 8, "{readable} of {}: {:?}", b.len(), b.iter().map(|b| b.turn).collect::<Vec<_>>());
    // Without the ones at the bottom the others come down.
    let top = b.iter().map(|b| b.y.at).fold(f32::MAX, f32::min);
    b.iter_mut().take(5).for_each(|b| b.leaving = true);
    run(&mut a, &mut b, &f, 4.0);
    let after = b.iter().filter(|b| !b.leaving).map(|b| b.y.at).fold(f32::MAX, f32::min);
    assert!(after > top + 10.0, "{top} {after}");
}

/// How deep any two of them are in each other or in the floor, in pixels.
fn sunk(all: &[Body]) -> f32 {
    let corners = |b: &Body| {
        let (s, c) = b.turn.to_radians().sin_cos();
        let [w, h] = b.size.map(|v| v / 2.0);
        let middle = [b.x.at + w, b.y.at + h];
        [[-w, -h], [w, -h], [w, h], [-w, h]].map(|[x, y]| [middle[0] + x * c - y * s, middle[1] + x * s + y * c])
    };
    let here: Vec<_> = all.iter().filter(|b| b.here()).collect();
    let mut deepest = here.iter().flat_map(|b| corners(b)).map(|c| c[1] - 610.0).fold(0.0, f32::max);
    for (i, a) in here.iter().enumerate() {
        for b in &here[i + 1..] {
            // The direction in which they are apart the most.
            let sides = [a.turn, b.turn].into_iter().flat_map(|turn| {
                let (s, c) = turn.to_radians().sin_cos();
                [[c, s], [-s, c]]
            });
            let apart = sides.map(|n| {
                let ends = |b: &Body| {
                    let along = corners(b).map(|p| p[0] * n[0] + p[1] * n[1]);
                    [along.into_iter().fold(f32::MAX, f32::min), along.into_iter().fold(f32::MIN, f32::max)]
                };
                let (p, q) = (ends(a), ends(b));
                (q[0] - p[1]).max(p[0] - q[1])
            });
            deepest = deepest.max(-apart.fold(f32::MIN, f32::max));
        }
    }
    deepest
}

#[test]
fn solid_messages_do_not_sink_into_each_other() {
    let f = Flow { spread: 90.0, bounce: 30.0, ..flow(FlowKind::Fall) };
    for seed in 0..10u32 {
        let (mut a, mut b): (Arranger, Vec<Body>) = Default::default();
        let mut worst = 0.0f32;
        for tick in 0..600u32 {
            // Many at once.
            if tick % 7 == 0 && b.len() < 16 {
                let n = seed * 100 + tick / 7;
                b.push(Body::new(u64::from(n) + 1, [80.0 + (n % 5) as f32 * 35.0, 38.0], n, 0, false));
            }
            a.arrange(&mut b, &f, &space());
            worst = worst.max(sunk(&b));
        }
        assert!(worst < 6.0, "{seed}: {worst}");
    }
}

#[test]
fn nothing_hangs_on_the_sides_of_the_picture() {
    // One that is almost as wide as the picture, and others beside and above it that lose their hold.
    let f = Flow { spread: 100.0, ..flow(FlowKind::Fall) };
    for seed in 0..12u32 {
        let (mut a, mut b): (Arranger, Vec<Body>) = Default::default();
        for n in 0..9 {
            let wide = if n % 3 == 0 { 330.0 } else { 120.0 };
            b.push(Body::new(n + 1, [wide, 40.0], seed * 50 + n as u32, 0, false));
            run(&mut a, &mut b, &f, 0.5);
        }
        run(&mut a, &mut b, &f, 8.0);
        b.iter_mut().take(4).for_each(|b| b.leaving = true);
        run(&mut a, &mut b, &f, 9.0);
        for x in b.iter().filter(|b| b.here()) {
            // Whatever lies there lies on something: pushed down a little it would touch it.
            let mut lower = b.clone();
            lower.iter_mut().filter(|o| o.key == x.key).for_each(|o| o.y = o.y.shifted(4.0));
            assert!(sunk(&lower) > 1.5, "{seed}: {} hangs at {} {}", x.key, x.x.at, x.y.at);
        }
    }
}

#[test]
fn a_full_pile_and_a_full_circle_ask_the_oldest_to_go() {
    for kind in [FlowKind::Fall, FlowKind::Orbit] {
        let f = Flow { speed: 100.0, ..flow(kind) };
        let mut a = Arranger::default();
        let mut b: Vec<Body> = Vec::new();
        let mut gone = 0;
        for tick in 0..6000u32 {
            if tick % 12 == 0 && b.len() < 70 {
                b.push(Body::new(u64::from(tick) + 1, [180.0, 60.0], tick, 0, false));
            }
            a.arrange(&mut b, &f, &space());
            gone += b.iter().filter(|b| b.dismissed).count();
            b.retain(|b| !b.dismissed && !b.out);
        }
        assert!(gone > 10, "{kind:?} {gone}");
    }
}

#[test]
fn the_way_around_stays_inside() {
    let f = Flow { from: Side::Bottom, speed: 400.0, ..flow(FlowKind::Orbit) };
    let (mut a, mut b) = (Arranger::default(), bodies(3, [120.0, 40.0]));
    for _ in 0..900 {
        a.arrange(&mut b, &f, &space());
        for b in b.iter().filter(|b| b.here()) {
            assert!(b.x.at >= 9.9 && b.x.at <= 290.1 && b.y.at >= 9.9 && b.y.at <= 570.1);
        }
    }
    assert!(b.iter().all(Body::here));
}

#[test]
fn on_the_way_around_everybody_keeps_the_distance() {
    let f = Flow { from: Side::Top, speed: 300.0, gap: 14.0, ..flow(FlowKind::Orbit) };
    let mut a = Arranger::default();
    let mut b: Vec<Body> = Vec::new();
    let mut most = 0;
    for tick in 0..3000u32 {
        if tick % 25 == 0 {
            let n = tick / 25;
            let size = [70.0 + (n % 4) as f32 * 40.0, 30.0 + (n % 3) as f32 * 18.0];
            b.push(Body::new(u64::from(n) + 1, size, n, 0, false));
        }
        a.arrange(&mut b, &f, &space());
        // A little less at the corners, which are rounded.
        assert!(!touch(&b, 4.0), "{tick}");
        most = most.max(b.iter().filter(|b| b.here()).count());
        b.retain(|b| !b.dismissed && !b.out);
    }
    assert!(most >= 7, "{most}");
}

/// How far each of them is behind the next one on the way around, in parts of the whole way.
fn apart(all: &[Body]) -> Vec<f32> {
    let around = 2.0 * (400.0 + 600.0);
    let mut ways: Vec<f32> = all.iter().filter(|b| b.here()).map(|b| b.way / around).collect();
    ways.sort_by(f32::total_cmp);
    let next = ways.iter().skip(1).copied().chain(ways.first().map(|w| w + 1.0));
    ways.iter().zip(next).map(|(a, b)| b - a).collect()
}

#[test]
fn on_the_way_around_everybody_has_the_same_room() {
    let f = Flow { from: Side::Top, speed: 60.0, gap: 10.0, ..flow(FlowKind::Orbit) };
    let even = |b: &[Body], n: f32| apart(b).iter().all(|part| (part - 1.0 / n).abs() < 0.01);
    // At once when the chat is opened, and the newest one is where all of them come from.
    let (mut a, mut b) = (Arranger::default(), standing(4, [100.0, 40.0]));
    a.arrange(&mut b, &f, &space());
    assert!(even(&b, 4.0) && b.iter().all(Body::here), "{:?}", apart(&b));
    assert!((b[3].x.at - 160.0).abs() < 2.0 && b[3].y.at == 10.0, "{} {}", b[3].x.at, b[3].y.at);
    // Little by little when somebody comes.
    b.push(Body::new(9, [100.0, 40.0], 9, 9, false));
    for tick in 0..1800 {
        let before = b.clone();
        a.arrange(&mut b, &f, &space());
        assert!(b[4].here() && !touch(&b, 4.0), "{tick}");
        for (o, n) in before.iter().zip(&b).filter(|(o, _)| o.here()) {
            let far = (o.x.at - n.x.at).hypot(o.y.at - n.y.at);
            assert!(far < 2.5, "nobody hurries: {far} at {tick}");
        }
    }
    assert!(even(&b, 5.0), "{:?}", apart(&b));
}

#[test]
fn as_many_go_around_as_have_room() {
    let f = Flow { gap: 10.0, ..flow(FlowKind::Orbit) };
    // Those who come back on the other side of a flat picture meet nobody.
    for area in [[10.0, 10.0, 410.0, 610.0], [6.0, 6.0, 806.0, 486.0], [6.0, 6.0, 1750.0, 127.0]] {
        let space = Space { area, ..space() };
        let mut b = standing(40, [130.0, 50.0]);
        let mut a = Arranger::default();
        for tick in 0..1500 {
            a.arrange(&mut b, &f, &space);
            assert!(!touch(&b, 2.0), "{area:?} {tick}");
        }
        let here = b.iter().filter(|b| b.here()).count();
        assert!(here >= 5 && b[39].here(), "{area:?} {here}");
    }
}

#[test]
fn another_arrangement_places_everyone_anew() {
    let mut a = Arranger::default();
    let mut b = bodies(4, [100.0, 30.0]);
    for kind in [FlowKind::Column, FlowKind::Row, FlowKind::Fall, FlowKind::Orbit, FlowKind::Free, FlowKind::Column] {
        run(&mut a, &mut b, &flow(kind), 0.2);
        assert!(b.iter().filter(|b| b.placed).count() >= 1, "{kind:?}");
    }
    assert_eq!(b[3].y.at, 580.0);
    assert_eq!(b[0].turn, 0.0);
}

#[test]
fn messages_of_one_person_stand_close_together() {
    let f = flow(FlowKind::Column);
    let mut b = standing(3, [100.0, 30.0]);
    b[2].joined = true;
    Arranger::default().arrange(&mut b, &Flow { gap: 10.0, ..f.clone() }, &space());
    assert_eq!(b.iter().map(|b| b.y.at).collect::<Vec<_>>(), [507.0, 547.0, 580.0]);
    // With the newest at the top the name stands on the newer one.
    let mut b = standing(3, [100.0, 30.0]);
    b[1].joined = true;
    Arranger::default().arrange(&mut b, &Flow { gap: 10.0, from: Side::Top, ..f }, &space());
    assert_eq!(b.iter().map(|b| b.y.at).collect::<Vec<_>>(), [83.0, 43.0, 10.0]);
}

#[test]
fn free_places_leave_the_middle_alone() {
    let f = Flow { spread: 100.0, clear: 60.0, ..flow(FlowKind::Free) };
    let mut b = bodies(10, [90.0, 40.0]);
    run(&mut Arranger::default(), &mut b, &f, 0.1);
    for b in &b {
        let (x, y) = (b.x.at, b.y.at);
        assert!(x + 90.0 <= 91.0 || x >= 329.0 || y + 40.0 <= 131.0 || y >= 489.0, "{x} {y}");
    }
}

#[test]
fn everybody_walks_about_with_what_they_said_last() {
    let f = Flow { speed: 200.0, max: 4.0, ..flow(FlowKind::Walk) };
    let mut a = Arranger::default();
    let mut b: Vec<Body> = Vec::new();
    let mut seen = [f32::MAX, f32::MIN];
    for tick in 0..1800u32 {
        if tick % 90 == 0 {
            let n = tick / 90;
            let before = b.iter().rposition(|o| o.person == u64::from(n % 3)).map(|i| b[i].x.at);
            b.push(Body::new(u64::from(n) + 1, [100.0, 50.0], n, u64::from(n % 3), false));
            a.arrange(&mut b, &f, &space());
            if let Some(x) = before {
                assert!((b.last().unwrap().x.at - x).abs() < 8.0, "goes on from where they were");
            }
        }
        assert!(a.arrange(&mut b, &f, &space()));
        b.retain(|b| !b.out);
        for b in b.iter().filter(|b| b.here()) {
            assert!(b.x.at >= 10.0 && b.x.at + 100.0 <= 410.0 && b.y.at + 50.0 <= 610.0 && b.y.at > 540.0);
            seen = [seen[0].min(b.x.at), seen[1].max(b.x.at)];
        }
        assert!(!touch(&b, 0.0), "{tick}");
        let mut people: Vec<u64> = b.iter().map(|b| b.person).collect();
        people.sort_unstable();
        people.dedup();
        assert_eq!(people.len(), b.len(), "nobody is there twice");
    }
    assert_eq!(b.len(), 3);
    assert!(seen[1] - seen[0] > 150.0, "they do walk: {seen:?}");
    // More of them than have room: the first ones go, one after another, and a donation does not wait.
    b.extend((0..3).map(|i| Body::new(100 + i, [100.0, 50.0], 50, 50 + i, false)));
    b.push(Body { precious: true, ..Body::new(200, [150.0, 60.0], 60, 60, false) });
    let mut came = 0;
    for tick in 0..60 * 12 {
        a.arrange(&mut b, &f, &space());
        assert!(!touch(&b, 0.0), "{tick}");
        b.retain(|b| !b.out && !b.dismissed);
        if came == 0 && b.iter().any(|b| b.key == 200 && b.placed) {
            came = tick;
        }
    }
    assert!(came < 60, "{came}");
    assert!(b.iter().any(|b| b.key == 200 && b.here()), "nobody pushes a donation out while others are there");
    assert!(b.iter().filter(|b| b.key >= 100).count() >= 2 && b.iter().all(|b| b.key >= 100 || b.here()));
}

#[test]
fn whoever_needs_more_room_gets_it() {
    let f = Flow { speed: 200.0, max: 4.0, ..flow(FlowKind::Walk) };
    for seed in 0..20u64 {
        let mut a = Arranger::default();
        let new = |key: u64, wide: f32, who: u64| Body::new(key, [wide, 50.0], (seed * 7 + key) as u32, who, false);
        let mut b: Vec<Body> = (0..3).map(|i| new(i + 1, 80.0, i)).collect();
        run(&mut a, &mut b, &f, 3.0);
        b.push(new(9, 190.0, 1));
        run(&mut a, &mut b, &f, 4.0);
        b.retain(|b| !b.out);
        assert!(
            b.len() == 3 && !touch(&b, 0.0),
            "{seed}: {:?}",
            b.iter().map(|b| (b.x.at, b.size[0])).collect::<Vec<_>>()
        );
    }
}

#[test]
fn a_donation_does_not_wait_for_two_free_lanes_for_long() {
    let f = Flow { from: Side::Right, speed: 160.0, gap: 10.0, max: 40.0, ..flow(FlowKind::Lanes) };
    for seed in 0..6u32 {
        let mut a = Arranger::default();
        let mut b: Vec<Body> = Vec::new();
        for tick in 0..1200u32 {
            if tick % 6 == 0 {
                let n = seed * 1000 + tick / 6;
                b.push(Body::new(u64::from(n) + 1, [160.0, 36.0], n, 0, false));
            }
            if tick == 500 {
                let donation = Body::new(999_999, [220.0, 100.0], 77 + seed, 0, false);
                b.push(Body { precious: true, ..donation });
            }
            a.arrange(&mut b, &f, &space());
            let seen: Vec<Body> = b.iter().filter(|b| b.x.at + b.size[0] > -10.0).cloned().collect();
            assert!(!touch(&seen, 0.0), "{seed} {tick}");
            b.retain(|b| !b.out);
            if tick == 500 + 130 {
                let here = b.iter().any(|b| b.key == 999_999 && b.placed);
                assert!(here, "{seed}: it still waits after two seconds");
            }
        }
    }
}

#[test]
fn a_waiting_line_leaves_out_what_would_come_too_late_except_donations() {
    for kind in [FlowKind::Run, FlowKind::Lanes] {
        let f = Flow { from: Side::Right, speed: 60.0, max: 8.0, ..flow(kind) };
        let (mut a, mut b) = (Arranger::default(), bodies(60, [300.0, 200.0]));
        b[55].precious = true;
        let mut shown = 0;
        for _ in 0..60 * 60 {
            a.arrange(&mut b, &f, &space());
            shown = shown.max(b.iter().filter(|b| b.here()).count());
        }
        let seen = b.iter().filter(|b| b.placed).count();
        assert!(seen < 30 && b[55].placed, "{kind:?} {seen}");
        assert!(shown <= 8);
    }
}

#[test]
fn every_pile_comes_to_rest() {
    let f = Flow { spread: 80.0, bounce: 50.0, ..flow(FlowKind::Fall) };
    let mut restless = Vec::new();
    for seed in 0..32u32 {
        let (mut a, mut b): (Arranger, Vec<Body>) = Default::default();
        let mut rest = 0;
        for tick in 0..1500u32 {
            if tick % 30 == 0 && b.len() < 12 {
                let n = seed * 100 + tick / 30;
                b.push(Body::new(u64::from(n) + 1, [90.0 + (n % 5) as f32 * 40.0, 36.0], n, 0, false));
            }
            rest = if a.arrange(&mut b, &f, &space()) { 0 } else { rest + 1 };
        }
        if rest < 300 {
            restless.push(seed);
        }
    }
    assert!(restless.is_empty(), "still trembling after 14 seconds: {restless:?}");
}

#[test]
fn what_is_thrown_in_flies_and_falls_and_lies_like_everything_else() {
    for from in [Side::Bottom, Side::Left, Side::Right] {
        let f = Flow { from, spread: 90.0, ..flow(FlowKind::Fall) };
        for seed in 0..12u32 {
            let (mut a, mut b): (Arranger, Vec<Body>) = Default::default();
            // One alone: where it begins, how high it gets.
            b.push(Body::new(1, [120.0, 40.0], seed * 100, 0, false));
            a.arrange(&mut b, &f, &space());
            let start = [b[0].x.at, b[0].y.at];
            match from {
                Side::Bottom => assert!(start[1] > 590.0 && (120.0..180.0).contains(&start[0]), "{start:?}"),
                Side::Left => assert!(start[0] < -90.0 && start[1] < 330.0, "{start:?}"),
                _ => assert!(start[0] > 390.0 && start[1] < 330.0, "{start:?}"),
            }
            let mut highest = f32::MAX;
            for _ in 0..90 {
                a.arrange(&mut b, &f, &space());
                highest = highest.min(b[0].y.at);
            }
            assert!(highest > 5.0, "{from:?} {seed}: it stays in the picture: {highest}");
            assert!(from != Side::Bottom || highest < 230.0, "{seed}: a fountain is high: {highest}");
            // Then many of them.
            for tick in 0..900u32 {
                if tick % 12 == 0 && b.len() < 14 {
                    let n = seed * 100 + tick / 12 + 1;
                    b.push(Body::new(u64::from(n) + 1000, [80.0 + (n % 5) as f32 * 30.0, 38.0], n, 0, false));
                }
                a.arrange(&mut b, &f, &space());
            }
            assert!(b.iter().all(Body::stands), "{from:?} {seed}: all of them have come");
            assert!(sunk(&b) < 3.0, "{from:?} {seed}: {}", sunk(&b));
            for b in &b {
                let middle = [b.x.at + b.size[0] / 2.0, b.y.at + b.size[1] / 2.0];
                assert!(middle[0] > 10.0 && middle[0] < 410.0 && middle[1] < 610.0, "{from:?} {seed}: {middle:?}");
            }
        }
    }
}

#[test]
fn a_flooded_pile_stays_whole_and_small() {
    for from in [Side::Top, Side::Bottom, Side::Right] {
        let f = Flow { from, spread: 90.0, bounce: 26.0, gap: 2.0, ..flow(FlowKind::Fall) };
        let (mut a, mut b): (Arranger, Vec<Body>) = Default::default();
        let (mut worst, mut most) = (0.0f32, 0);
        for tick in 0..60 * 20u32 {
            // Ten a second, and whatever has to go fades for a third of a second.
            if tick % 6 == 0 {
                b.push(Body::new(u64::from(tick) + 1, [44.0 + (tick % 5) as f32 * 40.0, 44.0], tick, 0, false));
            }
            a.arrange(&mut b, &f, &space());
            for b in &mut b {
                assert!(b.x.at.is_finite() && b.y.at.is_finite() && b.turn.is_finite(), "{from:?} {tick}");
                b.waited += if b.dismissed { space().dt } else { 0.0 };
                b.leaving |= b.dismissed;
            }
            b.retain(|b| !b.out && !(b.leaving && b.waited > 0.33));
            if tick % 60 == 0 {
                worst = worst.max(sunk(&b));
            }
            most = most.max(b.len());
        }
        assert!(most < 80, "{from:?}: {most} at once");
        // What is thrown in goes through the others.
        assert!(worst < 25.0 || from != Side::Top, "{from:?}: {worst}");
        // The flood is over: it comes to rest, and nothing is left above the picture.
        run(&mut a, &mut b, &f, 12.0);
        b.retain(|b| !b.out && !b.dismissed);
        run(&mut a, &mut b, &f, 8.0);
        assert!(!a.arrange(&mut b, &f, &space()), "{from:?}: it comes to rest");
        assert!(sunk(&b) < 3.0, "{from:?}: {}", sunk(&b));
    }
}

#[test]
fn what_is_thrown_into_a_lively_chat_does_not_hide_the_others() {
    let s = Space { area: [0.0, 0.0, 840.0, 520.0], ..space() };
    for (from, seed) in [Side::Bottom, Side::Left, Side::Right].into_iter().flat_map(|from| [(from, 0), (from, 1)]) {
        let f = Flow { from, spread: 90.0, bounce: 26.0, gap: 2.0, ..flow(FlowKind::Fall) };
        let (mut a, mut b): (Arranger, Vec<Body>) = Default::default();
        let (mut covered, mut longest, mut now, mut lost) = (0, 0, 0, 0);
        for tick in 0..60 * 40u32 {
            // Two a second.
            if tick % 30 == 0 {
                let n = seed * 1000 + tick / 30;
                b.push(Body::new(u64::from(n) + 1, [120.0 + (n % 6) as f32 * 65.0, 44.0], n, 0, false));
            }
            a.arrange(&mut b, &f, &s);
            for b in &mut b {
                b.waited += if b.dismissed { s.dt } else { 0.0 };
                b.leaving |= b.dismissed;
            }
            lost += b.iter().filter(|b| b.out && !b.placed).count();
            b.retain(|b| !b.out && !(b.leaving && b.waited > 0.33));
            // Whoever is on the way in is behind the others, and those lie side by side.
            let before: Vec<Body> = b.iter().filter(|b| !b.behind).cloned().collect();
            now = if sunk(&before) > 8.0 { now + 1 } else { 0 };
            (covered, longest) = (covered + now.min(1), longest.max(now));
        }
        assert!(covered < 200, "{from:?} {seed}: somebody covers somebody in {covered} of 2400 pictures");
        assert!(longest < 90, "{from:?} {seed}: for {longest} pictures at a time");
        assert!(lost < 22, "{from:?} {seed}: {lost} of 80 have never come");
    }
}
