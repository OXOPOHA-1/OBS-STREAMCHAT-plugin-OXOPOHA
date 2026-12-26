//! What the graphics card has to know about a [`Lens`].

use streamchat_draw::{Lens, chance};

use super::blur::{Sum, left};
use crate::sys::vec4;

/// The numbers of the second half of `paint.effect`.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Glass {
    /// From pixels of the screen to pixels of the picture, row by row.
    pub tilt: [vec4; 3],
    pub curve: f32,
    pub wave: vec4,
    pub torn: vec4,
    pub torn_beat: i32,
    pub blocks: f32,
    pub split: f32,
    pub turn: [vec4; 3],
    pub finish: vec4,
    pub grain_beat: i32,
    pub glow: Option<Glow>,
}

/// The picture out of focus.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Glow {
    pub times: f32,
    /// Pixels of the picture per pixel of the small one, in each direction.
    pub side: u32,
    /// With an empty pixel on each side.
    pub size: [u32; 2],
    pub steps: [Sum; 4],
}

fn real(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

fn row([x, y, z]: [f32; 3]) -> vec4 {
    vec4 { x, y, z, w: 0.0 }
}

impl Glass {
    pub fn new(lens: &Lens, size: [u32; 2]) -> Glass {
        let full = [size[0] as f32, size[1] as f32, 1.0];
        // Nothing is seen through a lens of zeros.
        let sane = lens.tilt.0.iter().flatten().all(|v| v.is_finite());
        let tilt = std::array::from_fn(|r| {
            row(std::array::from_fn(|c| if sane { lens.tilt.0[r][c] * full[r] / full[c] } else { 0.0 }))
        });
        let [far, tight, at] = lens.wave.map(real);
        let (glitch, time) = (real(lens.glitch).max(0.0), real(lens.time));
        let beat = lens.beat();
        Glass {
            tilt,
            curve: real(lens.curve),
            wave: vec4 { x: far, y: tight, z: at, w: 0.0 },
            torn: vec4 {
                x: if glitch > 0.0 { real(lens.glitch_share) } else { 0.0 },
                y: glitch * 80.0 * real(lens.glitch_pull),
                z: 6.0 + 26.0 * chance(beat, 7),
                w: 0.0,
            },
            torn_beat: beat as i32,
            blocks: real(lens.pixels).max(0.0),
            split: real(lens.split),
            turn: turned(real(lens.hue), real(lens.gray)).map(row),
            finish: vec4 {
                x: 1.0 - real(lens.lines).clamp(0.0, 1.0),
                y: real(lens.noise).max(0.0),
                z: real(lens.alpha).clamp(0.0, 1.0),
                w: 0.0,
            },
            grain_beat: (time * 24.0).floor() as u32 as i32,
            glow: (lens.glow > 0.0).then(|| Glow::new(lens.glow, size)),
        }
    }
}

/// The hue-rotate and grayscale filters of CSS, one after the other.
fn turned(hue: f32, gray: f32) -> [[f32; 3]; 3] {
    const LIGHT: [f32; 3] = [0.213, 0.715, 0.072];
    const SIN: [[f32; 3]; 3] = [[-0.213, -0.715, 0.928], [0.143, 0.140, -0.283], [-0.787, 0.715, 0.072]];
    const GRAY: [f32; 3] = [0.2126, 0.7152, 0.0722];
    let (s, c) = hue.sin_cos();
    let same = |r: usize, col: usize| if r == col { 1.0 } else { 0.0 };
    let hue = |r: usize, col: usize| LIGHT[col] + (same(r, col) - LIGHT[col]) * c + SIN[r][col] * s;
    let gray = gray.clamp(0.0, 1.0);
    std::array::from_fn(|r| {
        std::array::from_fn(|col| {
            let light: f32 = (0..3).map(|k| GRAY[k] * hue(k, col)).sum();
            hue(r, col) * (1.0 - gray) + light * gray
        })
    })
}

impl Glow {
    fn new(times: f32, [w, h]: [u32; 2]) -> Glow {
        let sigma = (h as f32 * 0.012).max(4.0);
        let side = ((sigma * 0.5) as u32).clamp(2, 8);
        let size = [w.div_ceil(side) + 2, h.div_ceil(side) + 2];
        let left = left(sigma, side);
        let steps = [
            Sum::shrink([size[0], h], side, [1.0, 0.0], 1, w),
            Sum::shrink(size, side, [0.0, 1.0], 1, h),
            Sum::blur(size, left, [1.0, 0.0], [0.0, size[0] as f32]),
            Sum::blur(size, left, [0.0, 1.0], [0.0, size[1] as f32]),
        ];
        Glow { times: times.min(1000.0), side, size, steps }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use streamchat_draw::Plane;

    fn times(m: &[vec4; 3], [x, y]: [f32; 2]) -> [f32; 3] {
        std::array::from_fn(|r| m[r].x * x + m[r].y * y + m[r].z)
    }

    #[test]
    fn a_lens_that_does_nothing_changes_nothing() {
        let glass = Glass::new(&Lens::default(), [400, 200]);
        assert_eq!(times(&glass.tilt, [30.5, 7.5]), [30.5, 7.5, 1.0]);
        for (r, m) in glass.turn.iter().enumerate() {
            for (col, v) in [m.x, m.y, m.z].into_iter().enumerate() {
                assert!((v - if r == col { 1.0 } else { 0.0 }).abs() < 1e-6, "{:?}", glass.turn);
            }
        }
        assert_eq!((glass.finish.x, glass.finish.z, glass.glow, glass.blocks), (1.0, 1.0, None, 0.0));
    }

    #[test]
    fn a_tilt_is_the_same_in_pixels() {
        let tilt = Plane::flip(30.0, -20.0, 2.0).around(0.5, 0.5);
        let glass = Glass::new(&Lens { tilt, ..Lens::default() }, [400, 200]);
        let [u, v] = tilt.point(0.3, 0.9);
        let [x, y, w] = times(&glass.tilt, [120.0, 180.0]);
        assert!((x / w - u * 400.0).abs() < 0.01 && (y / w - v * 200.0).abs() < 0.01);
    }

    #[test]
    fn gray_leaves_only_the_brightness() {
        let glass = Glass::new(&Lens { gray: 1.0, hue: 0.7, ..Lens::default() }, [10, 10]);
        assert!(glass.turn.iter().all(|r| (r.x - glass.turn[0].x).abs() < 1e-6));
    }

    #[test]
    fn a_glow_is_as_wide_as_the_picture_is_high() {
        let glow = Glow::new(1.0, [1920, 1080]);
        assert_eq!((glow.side, glow.size), (6, [322, 182]));
        assert_eq!(glow.steps.map(|s| s.size), [[322, 1080], [322, 182], [322, 182], [322, 182]]);
        assert_eq!(Glow::new(1.0, [16, 16]).side, 2);
        assert_eq!(Glow::new(1.0, [8192, 8192]).side, 8);
        // The second pixel of the small one begins with the first of the picture.
        assert_eq!(glow.steps[0].first[0] + glow.steps[0].scale[0], 0.0);
        assert_eq!((glow.steps[1].scale, glow.steps[2].first[1]), ([1.0, 6.0], 0.0));
    }

    #[test]
    fn nonsense_does_no_harm() {
        let nan = f32::NAN;
        let odd = Lens {
            tilt: Plane([[nan; 3]; 3]),
            curve: nan,
            wave: [nan; 3],
            glitch: nan,
            glitch_share: nan,
            glitch_rate: nan,
            glitch_pull: nan,
            pixels: nan,
            split: f32::INFINITY,
            glow: 1e30,
            hue: nan,
            gray: nan,
            lines: nan,
            noise: nan,
            alpha: nan,
            time: nan,
        };
        let glass = Glass::new(&odd, [30, 20]);
        let rows = glass.tilt.iter().chain(&glass.turn).chain([&glass.wave, &glass.torn, &glass.finish]);
        assert!(rows.flat_map(|v| [v.x, v.y, v.z]).all(f32::is_finite));
        assert!(glass.curve == 0.0 && glass.split == 0.0 && glass.blocks == 0.0);
    }
}
