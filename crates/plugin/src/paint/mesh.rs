//! Quads as the corners a graphics card gets.
//!
//! Every quad has four corners, and what is the same for all of it is written to each of them:
//! no buffer has to be changed between two quads, so thousands of them are drawn in one go.
//! `paint.effect` says what the numbers mean.

use streamchat_draw::{Batch, Format, Frame, Kind, Quad, Shape, Tex};

use crate::sys;

/// How many groups of four numbers a corner has besides its place and its colour.
pub(super) const SETS: usize = 4;

/// Which corners make up the two triangles of a quad: 0 1 2 and 2 1 3.
pub(super) const TRIANGLES: [u32; 6] = [0, 1, 2, 2, 1, 3];

/// Room for the corners, four per quad.
pub(super) struct Corners<'a> {
    pub points: &'a mut [sys::vec4],
    pub colors: &'a mut [u32],
    pub sets: [&'a mut [[f32; 4]]; SETS],
    /// How many quads are written down.
    pub count: usize,
}

/// Quads that make up one picture: those of a frame, or those of its glass.
#[derive(Clone, Copy)]
pub(super) struct List<'a> {
    pub quads: &'a [Quad],
    pub batches: &'a [Batch],
}

impl<'a> List<'a> {
    pub fn of(frame: &'a Frame) -> List<'a> {
        List { quads: &frame.quads, batches: &frame.batches }
    }

    /// A lens and glass do not go together.
    pub fn of_glass(frame: &'a Frame) -> List<'a> {
        let (quads, batches): (&[Quad], &[Batch]) =
            if frame.lens.is_some() { (&[], &[]) } else { (&frame.glass.quads, &frame.glass.batches) };
        List { quads, batches }
    }

    fn part(&self, batch: &Batch) -> &'a [Quad] {
        self.quads.get(batch.first as usize..(batch.end as usize).min(self.quads.len())).unwrap_or(&[])
    }

    /// Room for so many is enough. A batch may use quads that another one has used already.
    pub fn most(&self) -> usize {
        self.batches.iter().map(|b| self.part(b).len()).sum()
    }
}

/// What a renderer has to know about the textures.
pub(super) trait Known {
    fn format(&self, tex: Tex) -> Option<Format>;
    fn rows(&self, tex: Tex) -> u32;
}

/// Quads that are drawn in one go, counted in those that were written down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Run {
    pub first: u32,
    pub count: u32,
    pub mask: Option<Tex>,
    pub image: Option<Tex>,
    pub clip: Option<sys::gs_rect>,
}

/// The first pixel whose centre is at or behind this place.
fn first(place: f32) -> i32 {
    (place - 0.5).ceil() as i32
}

/// The pixels a batch may paint: left, top, right, bottom. Nothing if there are none.
fn limits(batch: &Batch, frame: &Frame) -> Option<[i32; 4]> {
    let [w, h] = frame.size.map(|v| i32::try_from(v).unwrap_or(i32::MAX));
    let all = [0.0, 0.0, f32::MAX, f32::MAX];
    let [l, t, r, b] = batch.clip.unwrap_or(all).map(first);
    let window = frame.window.filter(|_| batch.fade).map_or(all, |w| w.at).map(first);
    let [l, t, r, b] = [l.max(window[0]), t.max(window[1]), r.min(window[2]), b.min(window[3])];
    let [l, t, r, b] = [l.max(0), t.max(0), r.min(w), b.min(h)];
    (l < r && t < b).then_some([l, t, r, b])
}

/// Writes down all quads of a list that can be seen, behind those that are there already, and says
/// which of them go together. Quads whose texture is missing are left out, as if they were not
/// there. The result is what they lie in: left, top, right, bottom.
pub(super) fn write(
    frame: &Frame,
    list: List,
    known: &impl Known,
    corners: &mut Corners,
    runs: &mut Vec<Run>,
) -> Option<[f32; 4]> {
    runs.clear();
    let mut around: Option<[f32; 4]> = None;
    let ramps = frame.ramps.filter(|t| known.format(*t) == Some(Format::Image)).map_or(0, |t| known.rows(t));
    // The straight edges of the window are limits like any others.
    let fades = frame.fade.iter().chain(frame.window.iter().flat_map(|w| &w.bend)).any(|v| *v > 0.0);
    for batch in list.batches {
        let Some(limits) = limits(batch, frame) else { continue };
        let mask = batch.mask.filter(|t| known.format(*t) == Some(Format::Mask));
        let image = batch.image.filter(|t| known.format(*t) == Some(Format::Image));
        let first = corners.count;
        for q in list.part(batch) {
            let there = match q.kind {
                Kind::Mask => mask.is_some(),
                Kind::Picture => image.is_some(),
                _ => true,
            };
            if !there || corners.count * 4 >= corners.points.len() {
                continue;
            }
            if let Some([l, t, r, b]) = seen(q, limits) {
                put(q, batch.fade && fades, ramps, corners, corners.count * 4);
                corners.count += 1;
                let [left, top, right, bottom] = around.unwrap_or([l, t, r, b]);
                around = Some([left.min(l), top.min(t), right.max(r), bottom.max(b)]);
            }
        }
        let [l, t, r, b] = limits;
        let all = [0, 0, frame.size[0] as i32, frame.size[1] as i32];
        let clip = (limits != all).then_some(sys::gs_rect { x: l, y: t, cx: r - l, cy: b - t });
        if corners.count > first {
            join(runs, Run { first: first as u32, count: (corners.count - first) as u32, mask, image, clip });
        }
    }
    around
}

/// Adds quads to the ones before them, if they can share a draw call. Every one of these costs
/// far more than a quad.
fn join(runs: &mut Vec<Run>, next: Run) {
    let same = |a: Option<Tex>, b: Option<Tex>| a.is_none() || b.is_none() || a == b;
    match runs.last_mut() {
        Some(run) if run.clip == next.clip && same(run.mask, next.mask) && same(run.image, next.image) => {
            run.count += next.count;
            run.mask = run.mask.or(next.mask);
            run.image = run.image.or(next.image);
        }
        _ => runs.push(next),
    }
}

/// What can be seen of a quad lies in here, if there is anything.
fn seen(q: &Quad, limits: [i32; 4]) -> Option<[f32; 4]> {
    if q.tint[3] == 0 || !q.at.iter().flatten().all(|v| v.is_finite()) || q.at.iter().any(|c| c[2] <= 0.0) {
        return None;
    }
    let ([l, t, r, b], [from_x, from_y, to_x, to_y]) = (q.bounds(), limits.map(|v| v as f32));
    let [l, t, r, b] = [l.max(from_x), t.max(from_y), r.min(to_x), b.min(to_y)];
    (l < r && t < b).then_some([l, t, r, b])
}

fn put(q: &Quad, fade: bool, ramps: u32, corners: &mut Corners, at: usize) {
    let half = q.half.map(|v| v.max(0.0));
    let [tx, ty, bx, by] = q.uv;
    let shape = match q.shape {
        // Neither letters nor pictures have a pointer: their `uv` is the place in the texture.
        Shape::Bubble if matches!(q.kind, Kind::Mask | Kind::Picture) => Shape::Round,
        Shape::Bubble if (tx - bx).hypot(ty - by) >= 0.01 => Shape::Bubble,
        Shape::Bubble => Shape::Round,
        shape => shape,
    };
    let shadow = matches!(q.kind, Kind::Halo | Kind::Inset);
    let line = if shadow || q.kind == Kind::Blur { q.line.max(0.001) } else { q.line };
    let form = [half[0], half[1], bend(shape, half, q.bend), line];
    let hole = if shadow {
        let [x, y, less, round] = q.cut;
        [x, y, less, bend(shape, half.map(|v| (v - less).max(0.0)), round)]
    } else {
        [0.0; 4]
    };
    let light = (q.add.clamp(0.0, 1.0) * 255.0).round();
    let sort = (q.kind as u8 + 8 * shape as u8 + 64 * u8::from(fade)) as f32 + 128.0 * light;
    let row = if q.row >= 0.0 && ramps > 0 {
        (((q.row + 0.5) as u32).min(ramps - 1) as f32 + 0.5) / ramps as f32
    } else {
        -1.0
    };
    // Full turns are left out: small numbers are more exact. The corners of a triangle can only
    // carry a gradient that is even across the quad; what is missing to its fourth corner grows
    // with the product of both directions, and that is worked out for every pixel.
    let turns = q.ramp.into_iter().fold(f32::MAX, f32::min).floor();
    let [a, b, c, d] = q.ramp.map(|g| g - turns);
    let uneven = a + d - b - c;
    let tint = u32::from_le_bytes(q.tint);
    for (k, [x, y, w]) in q.at.into_iter().enumerate() {
        let (right, down) = (k % 2, k / 2);
        let (u, v) = (right as f32, down as f32);
        let on = [q.on[right * 2], q.on[down * 2 + 1]];
        let (spot, pair) = if shape == Shape::Bubble {
            ([tx, ty, on[0], on[1]], [bx, by])
        } else {
            ([q.uv[right * 2], q.uv[down * 2 + 1], on[0], on[1]], [uneven * u, v])
        };
        let i = at + k;
        corners.points[i] = sys::vec4 { x, y, z: pair[1], w };
        corners.colors[i] = tint;
        corners.sets[0][i] = spot;
        corners.sets[1][i] = form;
        corners.sets[2][i] = [sort, a + (b - a) * u + (c - a) * v, row, pair[0]];
        corners.sets[3][i] = hole;
    }
}

/// How round the corners are or how much is cut off: not more than fits.
fn bend(shape: Shape, [w, h]: [f32; 2], bend: f32) -> f32 {
    let bend = if bend.is_finite() { bend } else { 0.0 };
    match shape {
        Shape::Slant => bend,
        _ if w <= 0.0 || h <= 0.0 => 0.0,
        Shape::Hexagon => {
            // The upright sides are half as high as the shape. When everything moves in by one, a
            // side gets shorter at both ends, depending on how sharp the corner there is.
            let long = w.hypot(h * 0.5);
            let normal = [h * 0.5 / long, w / long];
            let (top, side) = (normal[0] / normal[1], normal[1] / (1.0 + normal[0]));
            bend.min(long / (top + side)).min(h / (2.0 * side)).max(0.0)
        }
        _ => bend.min(w).min(h).max(0.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use streamchat_draw::Glass;

    const MASK: Tex = Tex(1);
    const IMAGE: Tex = Tex(2);

    struct Two;

    impl Known for Two {
        fn format(&self, tex: Tex) -> Option<Format> {
            match tex {
                MASK => Some(Format::Mask),
                IMAGE => Some(Format::Image),
                _ => None,
            }
        }

        fn rows(&self, _: Tex) -> u32 {
            4
        }
    }

    #[derive(Default)]
    struct Written {
        points: Vec<sys::vec4>,
        colors: Vec<u32>,
        sets: [Vec<[f32; 4]>; SETS],
        runs: Vec<Run>,
        panes: Vec<Run>,
        count: usize,
        around: [Option<[f32; 4]>; 2],
    }

    fn written(frame: &Frame) -> Written {
        let (own, glass) = (List::of(frame), List::of_glass(frame));
        let n = (own.most() + glass.most()) * 4;
        let mut to = Written {
            points: vec![Default::default(); n],
            colors: vec![0; n],
            sets: std::array::from_fn(|_| vec![[0.0; 4]; n]),
            ..Written::default()
        };
        let sets = to.sets.each_mut().map(|s| s.as_mut_slice());
        let mut corners = Corners { points: &mut to.points, colors: &mut to.colors, sets, count: 0 };
        to.around[0] = write(frame, own, &Two, &mut corners, &mut to.runs);
        to.around[1] = write(frame, glass, &Two, &mut corners, &mut to.panes);
        to.count = corners.count;
        to
    }

    fn batch(first: u32, end: u32) -> Batch {
        Batch { first, end, ..Batch::default() }
    }

    fn frame(quads: Vec<Quad>, batches: Vec<Batch>) -> Frame {
        Frame { size: [200, 100], quads, batches, ramps: Some(IMAGE), ..Frame::default() }
    }

    fn some_box() -> Quad {
        Quad::shape(50.0, 50.0, [20.0, 10.0], 1.0)
    }

    #[test]
    fn every_corner_gets_its_place() {
        let q = Quad { kind: Kind::Mask, uv: [0.1, 0.2, 0.3, 0.4], tint: [1, 2, 3, 4], ..some_box() };
        let to = written(&frame(vec![q], vec![Batch { mask: Some(MASK), ..batch(0, 1) }]));
        assert_eq!(to.count, 1);
        let spots =
            [[0.1, 0.2, -21.0, -11.0], [0.3, 0.2, 21.0, -11.0], [0.1, 0.4, -21.0, 11.0], [0.3, 0.4, 21.0, 11.0]];
        assert_eq!(to.sets[0], spots);
        assert_eq!(to.points[1], sys::vec4 { x: 71.0, y: 39.0, z: 0.0, w: 1.0 });
        assert_eq!(to.colors[0].to_le_bytes(), [1, 2, 3, 4]);
    }

    #[test]
    fn what_cannot_be_seen_is_not_drawn() {
        let nan = Quad { at: [[f32::NAN; 3]; 4], ..some_box() };
        let behind = Quad { at: [[1.0, 1.0, 0.0]; 4], ..some_box() };
        let quads = vec![
            some_box().shifted(500.0, 0.0),
            some_box().shifted(0.0, -80.0),
            Quad { tint: [255, 255, 255, 0], ..some_box() },
            nan,
            behind,
            Quad { kind: Kind::Mask, ..some_box() },
            Quad { kind: Kind::Picture, ..some_box() },
            some_box(),
        ];
        // The second texture is there, but is no picture.
        let one = Batch { mask: Some(Tex(9)), image: Some(MASK), ..batch(0, 8) };
        let to = written(&frame(quads.clone(), vec![one, batch(3, 90), batch(7, 2), batch(80, 90)]));
        assert_eq!(to.count, 2);
        assert_eq!(to.runs, [Run { first: 0, count: 2, mask: None, image: None, clip: None }]);
        let empty = Batch { clip: Some([30.0, 0.0, 30.4, 100.0]), ..batch(0, 8) };
        assert_eq!(written(&frame(quads, vec![empty])).count, 0);
    }

    #[test]
    fn the_quads_of_the_glass_come_after_the_others() {
        let mut both = frame(vec![some_box(); 3], vec![batch(0, 3)]);
        let clip = Batch { clip: Some([10.0, 45.0, 60.0, 100.0]), ..batch(0, 1) };
        both.glass = Glass {
            sigma: 8.0,
            quads: vec![some_box(), some_box().shifted(30.0, 5.0), some_box().shifted(-900.0, 0.0)],
            batches: vec![clip, batch(1, 3)],
        };
        let to = written(&both);
        let rect = sys::gs_rect { x: 10, y: 45, cx: 50, cy: 55 };
        let run = Run { first: 3, count: 1, mask: None, image: None, clip: Some(rect) };
        assert_eq!((to.count, to.runs[0].count), (5, 3));
        assert_eq!(to.panes, [run, Run { first: 4, clip: None, ..run }]);
        // Where they are, without what a clip takes away.
        assert_eq!(to.around, [Some([29.0, 39.0, 71.0, 61.0]), Some([29.0, 44.0, 101.0, 66.0])]);
        let to = written(&Frame { lens: Some(Default::default()), ..both });
        assert_eq!((to.count, to.around[1]), (3, None), "there is no glass behind a lens");
    }

    #[test]
    fn batches_that_need_the_same_are_drawn_together() {
        let clip = Some([10.0, 0.0, 60.4, 100.0]);
        let with = |mask, image, clip, first| Batch { mask, image, clip, ..batch(first, first + 1) };
        let batches = vec![
            with(None, None, None, 0),
            with(Some(MASK), None, None, 1),
            Batch { fade: true, ..with(None, Some(IMAGE), None, 2) },
            with(None, None, clip, 3),
            with(Some(MASK), None, clip, 4),
        ];
        let mut frame = frame(vec![some_box(); 5], batches);
        frame.fade[0] = 10.0;
        let to = written(&frame);
        let rect = sys::gs_rect { x: 10, y: 0, cx: 50, cy: 100 };
        let runs = [
            Run { first: 0, count: 3, mask: Some(MASK), image: Some(IMAGE), clip: None },
            Run { first: 3, count: 2, mask: Some(MASK), image: None, clip: Some(rect) },
        ];
        assert_eq!(to.runs, runs);
        let fades = |n: usize| (to.sets[2][n * 4][0] / 64.0) as u32 % 2 == 1;
        assert_eq!([fades(1), fades(2), fades(3)], [false, true, false]);
    }

    #[test]
    fn kind_shape_and_light_fit_into_one_number() {
        let q = Quad { kind: Kind::Blur, shape: Shape::Bubble, uv: [0.0, 20.0, 0.0, 8.0], add: 0.5, ..some_box() };
        let to = written(&frame(vec![q], vec![batch(0, 1)]));
        assert_eq!(to.sets[2][0][0], 2.0 + 8.0 * 4.0 + 128.0 * 128.0);
        // Its pointer: the tip, and the base in two places.
        assert_eq!((to.sets[0][3][..2].to_vec(), to.sets[2][3][3], to.points[3].z), (vec![0.0, 20.0], 0.0, 8.0));
        let most = 6.0 + 8.0 * 4.0 + 64.0 + 128.0 * 255.0;
        assert_eq!(most as f32 as u32, 32742, "a float holds every one of them exactly");
    }

    #[test]
    fn a_shadow_knows_the_box_it_belongs_to() {
        let shadow = Quad { kind: Kind::Halo, line: 0.0, bend: 4.0, cut: [1.0, -2.0, 3.0, 90.0], ..some_box() };
        let quads = vec![shadow, Quad { kind: Kind::Inset, ..shadow }, Quad { kind: Kind::Blur, ..shadow }];
        let to = written(&frame(quads, vec![batch(0, 3)]));
        assert!((0..12).all(|i| to.sets[1][i] == [20.0, 10.0, 4.0, 0.001]), "nothing is divided by zero");
        // Its corners are rounder than fits: the box is 7 high to each side.
        assert_eq!(
            (to.sets[3][0], to.sets[3][7], to.sets[3][8]),
            ([1.0, -2.0, 3.0, 7.0], [1.0, -2.0, 3.0, 7.0], [0.0; 4])
        );
        // The box is larger than the shadow, or there is nothing left of it.
        let with = |shape, less, round| {
            let q = Quad { shape, cut: [0.0, 0.0, less, round], ..shadow };
            written(&frame(vec![q], vec![batch(0, 1)])).sets[3][0]
        };
        assert_eq!(with(Shape::Cut, -4.0, 90.0), [0.0, 0.0, -4.0, 14.0]);
        assert_eq!(with(Shape::Slant, 2.0, -9.0), [0.0, 0.0, 2.0, -9.0]);
        assert_eq!(with(Shape::Hexagon, 50.0, 5.0), [0.0, 0.0, 50.0, 0.0]);
    }

    #[test]
    fn gradients_reach_all_four_corners() {
        let ramp = [5.25, 6.0, 5.5, 7.5];
        let q = Quad { row: 2.0, ramp, ..some_box() };
        let to = written(&frame(vec![q], vec![batch(0, 1)]));
        for (k, want) in ramp.into_iter().enumerate() {
            let [_, at, row, u] = to.sets[2][k];
            assert!((at + u * to.points[k].z + 5.0 - want).abs() < 1e-6, "corner {k}");
            assert_eq!(row, 0.625);
        }
        let far = Quad { row: 90.0, ..q };
        let to = written(&frame(vec![far, Quad { row: -1.0, ..q }], vec![batch(0, 2)]));
        assert_eq!((to.sets[2][0][2], to.sets[2][4][2]), (0.875, -1.0));
        let to = written(&Frame { ramps: Some(MASK), ..frame(vec![q], vec![batch(0, 1)]) });
        assert_eq!(to.sets[2][0][2], -1.0, "a mask is no gradient");
    }

    #[test]
    fn corners_are_never_rounder_than_fits() {
        assert_eq!(bend(Shape::Round, [20.0, 8.0], 100.0), 8.0);
        assert_eq!(bend(Shape::Cut, [20.0, 8.0], -3.0), 0.0);
        assert_eq!(bend(Shape::Round, [20.0, 8.0], f32::NAN), 0.0);
        // An even hexagon turns into the circle inside it.
        let side = 10.0f32;
        let half = [side * 0.75f32.sqrt(), side];
        assert!((bend(Shape::Hexagon, half, 99.0) - half[0]).abs() < 1e-4);
        assert_eq!(bend(Shape::Hexagon, [0.0, 7.0], 5.0), 0.0);
        assert_eq!(bend(Shape::Hexagon, [0.0, 0.0], 5.0), 0.0);
    }
}
