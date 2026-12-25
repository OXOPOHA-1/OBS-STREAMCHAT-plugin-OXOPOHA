//! The numbers of frosted glass ([`streamchat_draw::Glass`]): which part of the scene is behind it,
//! and how that is put out of focus.
//!
//! The scene is made smaller in cells of a few pixels, and these always begin at the edge of the
//! picture OBS draws to: if they moved along with the chat, what is behind it would tremble.

use super::blur::{Sum, left, reach};
use crate::sys::matrix4;

/// The glass in a picture of the chat.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Panes {
    /// The size of the picture.
    pub size: [u32; 2],
    /// How much the glass blurs, in pixels of the picture.
    pub sigma: f32,
    /// All of it lies in here: left, top, right, bottom.
    pub around: [f32; 4],
}

/// How a source lies in the picture OBS draws to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Place {
    /// The size of that picture.
    pub scene: [u32; 2],
    /// Whether the numbers below are pixels of it. OBS stretches what it draws into the texture of
    /// an item that is cropped, and says nothing about that.
    pub exact: bool,
    /// The way for one pixel of the source to the right, for one down, and where the first one is.
    right: [f32; 2],
    down: [f32; 2],
    start: [f32; 2],
}

/// How the scene behind a part of the source is put out of focus.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Frost {
    /// The part of the source with the glass: left, top, width, height.
    pub part: [u32; 4],
    /// What is needed of the scene: where it begins and its size.
    pub from: [u32; 2],
    pub size: [u32; 2],
    /// Pixels of the scene per cell, in each direction.
    pub side: u32,
    /// How many cells come before what is needed: one at an edge of the scene, else none.
    pub rim: [u32; 2],
    steps: [Sum; 4],
}

/// More than this nobody can tell from an even colour; it only takes longer.
const MOST: f32 = 200.0;

impl Place {
    /// `m` is the matrix a source is drawn with.
    pub fn new(scene: [u32; 2], m: &matrix4, exact: bool) -> Place {
        Place { scene, exact, right: [m.x.x, m.x.y], down: [m.y.x, m.y.y], start: [m.t.x, m.t.y] }
    }

    /// The upright rectangle around a part of the source, both as left, top, right, bottom.
    fn around(&self, [l, t, r, b]: [f32; 4]) -> [f32; 4] {
        let at = |x: f32, y: f32| [0, 1].map(|k| self.start[k] + self.right[k] * x + self.down[k] * y);
        let corners = [at(l, t), at(r, t), at(l, b), at(r, b)];
        let least = |k: usize| corners.iter().map(|c| c[k]).fold(f32::MAX, f32::min);
        let most = |k: usize| corners.iter().map(|c| c[k]).fold(f32::MIN, f32::max);
        [least(0), least(1), most(0), most(1)]
    }

    /// Whether the source has the picture to itself, so that nothing is behind it. OBS draws a
    /// source into a texture of its own when it has filters, and when its item is cropped, blended
    /// or scaled in a special way. There it is upright and reaches from edge to edge.
    pub fn alone(&self, size: [u32; 2]) -> bool {
        let upright = self.right[0] > 0.0 && self.down[1] > 0.0 && self.right[1] == 0.0 && self.down[0] == 0.0;
        let [l, t, r, b] = self.around([0.0, 0.0, size[0] as f32, size[1] as f32]);
        let [w, h] = self.scene.map(|v| v as f32);
        upright && l < 0.5 && t < 0.5 && r > w - 0.5 && b > h - 0.5
    }
}

impl Frost {
    /// For a source of this size. Nothing if none of the glass can be seen.
    pub fn new(place: &Place, size: [u32; 2], panes: &Panes) -> Option<Frost> {
        // Pixels of the source per pixel of the picture, which is read between its pixels: the
        // glass reaches one further than it is large.
        let times: [f32; 2] = std::array::from_fn(|k| size[k] as f32 / panes.size[k] as f32);
        let from = |k: usize| ((panes.around[k] - 1.0) * times[k]).floor().max(0.0);
        let to = |k: usize| ((panes.around[k + 2] + 1.0) * times[k]).ceil().min(size[k] as f32);
        let part = [from(0), from(1), to(0), to(1)];
        if !(part[0] < part[2] && part[1] < part[3]) {
            return None;
        }
        let scale = |way: [f32; 2], k: usize| way[0].hypot(way[1]) * times[k];
        let scale = (scale(place.right, 0) + scale(place.down, 1)) * 0.5;
        let sigma = (panes.sigma.max(0.5) * scale).clamp(0.5, MOST);
        let side = ((sigma * 0.5) as u32).clamp(1, 16);
        let square = left(sigma, side);

        let seen =
            if place.exact { place.around(part) } else { [0.0, 0.0, place.scene[0] as f32, place.scene[1] as f32] };
        // One cell more on each side than the blur reaches: it is read between the cells. For the
        // same reason there is one beyond the edges of the scene, with what is known around it.
        let (more, beyond) = (reach(square) as i32 + 1, i32::from(side > 1));
        let ([mut from, mut size, mut small, mut rim], mut within) = ([[0; 2]; 4], [[0.0; 2]; 2]);
        for k in 0..2 {
            let (first, last, most) = (seen[k], seen[k + 2], place.scene[k]);
            if !(first < last && last > 0.0 && first < most as f32) {
                return None;
            }
            let cell = |at: f32| at.clamp(0.0, most as f32) / side as f32;
            let first = (cell(first).floor() as i32 - more).max(-beyond);
            let last = (cell(last).ceil() as i32 + more).min(most.div_ceil(side) as i32 + beyond);
            from[k] = first.max(0) as u32 * side;
            size[k] = (last as u32 * side).min(most) - from[k];
            (small[k], rim[k]) = ((last - first) as u32, u32::from(first < 0));
            within[k] = [rim[k] as f32, rim[k] as f32 + size[k] as f32 / side as f32];
        }
        let steps = [
            Sum::shrink([small[0], size[1]], side, [1.0, 0.0], rim[0], size[0]),
            Sum::shrink(small, side, [0.0, 1.0], rim[1], size[1]),
            Sum::blur(small, square, [1.0, 0.0], within[0]),
            Sum::blur(small, square, [0.0, 1.0], within[1]),
        ];
        let part = [part[0], part[1], part[2] - part[0], part[3] - part[1]].map(|v| v as u32);
        Some(Frost { part, from, size, side, rim, steps: steps.map(Sum::of_known) })
    }

    /// What has to be done one after the other. Cells of one pixel are there already.
    pub fn steps(&self) -> &[Sum] {
        if self.side > 1 { &self.steps } else { &self.steps[2..] }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::vec4;

    const CHAT: [u32; 2] = [480, 900];

    /// A source with its corner at `x`, `y`, scaled and then turned by `angle` degrees.
    fn place(scene: [u32; 2], [x, y]: [f32; 2], [right, down]: [f32; 2], angle: f32) -> Place {
        let (s, c) = angle.to_radians().sin_cos();
        let m = matrix4 {
            x: vec4 { x: c * right, y: s * right, ..vec4::default() },
            y: vec4 { x: -s * down, y: c * down, ..vec4::default() },
            t: vec4 { x, y, z: 0.0, w: 1.0 },
            ..matrix4::default()
        };
        Place::new(scene, &m, true)
    }

    fn panes(sigma: f32) -> Panes {
        Panes { size: CHAT, sigma, around: [0.0, 0.0, 480.0, 900.0] }
    }

    fn steps(frost: &Frost) -> Vec<[u32; 2]> {
        frost.steps().iter().map(|s| s.size).collect()
    }

    #[test]
    fn as_much_of_the_scene_as_the_blur_reaches() {
        let place = place([1920, 1080], [1400.0, 100.0], [1.0, 1.0], 0.0);
        let frost = Frost::new(&place, CHAT, &panes(14.0)).unwrap();
        assert_eq!((frost.side, frost.part), (7, [0, 0, 480, 900]));
        // 6 cells of blur and one more, except to the right: there the scene ends.
        assert_eq!((frost.from, frost.size), ([1351, 49], [569, 1001]));
        assert!(frost.from.iter().all(|v| v % 7 == 0));
        // One cell is beyond that edge.
        assert_eq!(steps(&frost), [[83, 1001], [83, 143], [83, 143], [83, 143]]);
        assert!(frost.steps().iter().all(|s| s.bell.z == 0.0), "only what is known counts");
    }

    #[test]
    fn cells_at_the_edges_of_the_scene() {
        let place = place([1920, 1080], [0.0, 100.0], [1.0, 1.0], 0.0);
        let frost = Frost::new(&place, [480, 980], &Panes { size: [480, 980], ..panes(40.0) }).unwrap();
        // Cells of 16 pixels: 30 behind the glass, 8 the blur reaches and one more.
        assert_eq!((frost.side, frost.from, frost.size), (16, [0, 0], [624, 1080]));
        // One before the first pixel and one after the last one. 1080 pixels are 67 cells and a half.
        assert_eq!((frost.rim, steps(&frost)[3]), ([1, 1], [40, 70]));
        assert_eq!(frost.steps[0].first, [-16.0, 0.0]);
        assert_eq!(frost.steps.map(|s| s.within), [[0.0, 624.0], [0.0, 1080.0], [1.0, 40.0], [1.0, 68.5]]);
    }

    #[test]
    fn only_what_is_behind_the_glass() {
        let place = place([1920, 4000], [100.0, 50.0], [2.0, 2.0], 0.0);
        let some = Panes { around: [10.0, 700.4, 200.0, 760.0], ..panes(4.0) };
        // The picture is half as large as the source.
        let frost = Frost::new(&place, CHAT.map(|v| v * 2), &some).unwrap();
        assert_eq!(frost.part, [18, 1398, 384, 124]);
        assert_eq!(frost.side, 8, "4 pixels of the picture are 16 of the scene");
        // From 136, 2846 to 904, 3094, and 7 cells more.
        assert_eq!((frost.from, frost.size, frost.rim), ([80, 2784], [880, 368], [0, 0]));
        assert_eq!(steps(&frost)[3], [110, 46]);
    }

    #[test]
    fn turned_and_mirrored_sources_have_a_rectangle_around_them() {
        let turned = place([1920, 1080], [900.0, 200.0], [1.0, 1.0], 90.0);
        assert!(
            turned
                .around([0.0, 0.0, 480.0, 900.0])
                .iter()
                .zip([0.0, 200.0, 900.0, 680.0])
                .all(|(a, b)| (a - b).abs() < 1e-3)
        );
        let mirrored = place([1920, 1080], [900.0, 200.0], [-1.0, 1.0], 0.0);
        assert_eq!(mirrored.around([0.0, 0.0, 480.0, 900.0]), [420.0, 200.0, 900.0, 1100.0]);
        let frost = Frost::new(&mirrored, CHAT, &panes(2.0)).unwrap();
        assert_eq!((frost.from, frost.size), ([413, 193], [494, 887]));
        // Cells of one pixel are the scene itself.
        assert_eq!((frost.side, frost.rim, steps(&frost)), (1, [0, 0], vec![frost.size; 2]));
    }

    #[test]
    fn nothing_to_do_where_nothing_can_be_seen() {
        let scene = [1920, 1080];
        for at in [[1920.0, 0.0], [-480.0, 0.0], [0.0, 1080.0], [0.0, -900.0], [f32::NAN, 0.0]] {
            assert_eq!(Frost::new(&place(scene, at, [1.0, 1.0], 0.0), CHAT, &panes(9.0)), None, "{at:?}");
        }
        assert_eq!(Frost::new(&place(scene, [0.0, 0.0], [0.0, 0.0], 0.0), CHAT, &panes(9.0)), None);
        let away = Panes { around: [600.0, 0.0, 700.0, 10.0], ..panes(9.0) };
        assert_eq!(Frost::new(&place(scene, [0.0, 0.0], [1.0, 1.0], 0.0), CHAT, &away), None);
        // As much as makes sense, however much is wanted.
        let much = Frost::new(&place(scene, [0.0, 0.0], [1.0, 1.0], 0.0), CHAT, &panes(1e30)).unwrap();
        assert_eq!((much.side, much.from, much.size), (16, [0, 0], [1104, 1080]));
        let nonsense = Frost::new(&place(scene, [0.0, 0.0], [1.0, 1.0], 0.0), CHAT, &panes(f32::NAN)).unwrap();
        assert_eq!(nonsense.side, 1);
    }

    #[test]
    fn everything_where_nobody_knows_the_place() {
        let unsure = Place { exact: false, ..place([1000, 703], [600.0, 50.0], [1.2, 1.2], 0.0) };
        let frost = Frost::new(&unsure, CHAT, &panes(10.0)).unwrap();
        assert_eq!((frost.from, frost.size, frost.side), ([0, 0], [1000, 703], 6));
        assert_eq!(steps(&frost)[3], [169, 120]);
    }

    #[test]
    fn a_texture_of_its_own_is_recognised() {
        let same = place(CHAT, [0.0, 0.0], [1.0, 1.0], 0.0);
        assert!(same.alone(CHAT), "a source with a filter");
        // Cropped by 100 on the left and 50 at the bottom: OBS stretches it.
        let (right, down) = (480.0 / 380.0, 900.0 / 850.0);
        assert!(place([380, 850], [-100.0 * right, 0.0], [right, down], 0.0).alone(CHAT));
        // In a scene of its own, in another one.
        let scene = [1920, 1080];
        assert!(!place(scene, [0.0, 0.0], [1.0, 1.0], 0.0).alone(CHAT));
        assert!(!place(CHAT, [3.0, 0.0], [1.0, 1.0], 0.0).alone(CHAT));
        assert!(!place([400, 400], [480.0, 0.0], [-1.0, 1.0], 0.0).alone(CHAT), "nothing mirrors it there");
        assert!(!place([100, 100], [300.0, -300.0], [1.0, 1.0], 45.0).alone(CHAT));
    }
}
