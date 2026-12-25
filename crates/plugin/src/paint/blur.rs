//! The steps that put a picture out of focus.
//!
//! That is worked out in a much smaller size, which nobody can see: the picture is made smaller
//! sideways and downwards, then blurred in both directions. In every step a pixel is the sum of
//! some that lie next to each other.

use crate::sys::vec4;

/// One of these steps, for the technique `Sum` of `paint.effect`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Sum {
    /// The size of the result.
    pub size: [u32; 2],
    /// Where the first pixel is, and how much further for every pixel of the result.
    pub first: [f32; 2],
    pub scale: [f32; 2],
    pub step: [f32; 2],
    pub count: i32,
    /// From where to where there is a picture, along the way. A pixel that is there only in part
    /// counts that much less.
    pub within: [f32; 2],
    /// How fast they count less, where the middle is, and a factor. Without a factor the result is
    /// the average of those that lie in the picture: around it nobody knows what there is.
    pub bell: vec4,
}

impl Sum {
    /// The average of `side` pixels, one after the other. The picture has `large` of them along the
    /// way; `rim` pixels of the result come before it.
    pub fn shrink(size: [u32; 2], side: u32, step: [f32; 2], rim: u32, large: u32) -> Sum {
        let far = side as f32;
        Sum {
            size,
            first: step.map(|v| v * -((rim * side) as f32)),
            scale: step.map(|v| 1.0 + v * (far - 1.0)),
            step,
            count: side as i32,
            within: [0.0, large as f32],
            bell: vec4 { x: 0.0, y: 0.0, z: 1.0 / far, w: 0.0 },
        }
    }

    /// `square` is the square of sigma.
    pub fn blur(size: [u32; 2], square: f32, step: [f32; 2], within: [f32; 2]) -> Sum {
        let reach = reach(square);
        let fall = -0.5 / square;
        let count = reach as i32 * 2 + 1;
        let all: f32 = (0..count).map(|i| (fall * (i as f32 - reach).powi(2)).exp()).sum();
        Sum {
            size,
            first: step.map(|v| -v * reach),
            scale: [1.0; 2],
            step,
            count,
            within,
            bell: vec4 { x: fall, y: reach, z: 1.0 / all, w: 0.0 },
        }
    }

    /// Only what lies in the picture counts.
    pub fn of_known(mut self) -> Sum {
        self.bell.z = 0.0;
        self
    }
}

/// How far a pixel is seen in a blur with the square of this sigma, to each side.
pub(super) fn reach(square: f32) -> f32 {
    (square.sqrt() * 3.0).ceil()
}

/// The square of the sigma that is left to do, in pixels of the small picture: making it smaller
/// and larger again blurs as well.
pub(super) fn left(sigma: f32, side: u32) -> f32 {
    let square = (side * side) as f32;
    let done = if side > 1 { (square - 1.0) / 12.0 + square / 6.0 } else { 0.0 };
    ((sigma * sigma - done) / square).max(0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_gets_brighter_or_darker() {
        for sum in [Sum::shrink([9, 9], 7, [1.0, 0.0], 0, 63), Sum::blur([9, 9], 3.7, [0.0, 1.0], [0.0, 9.0])] {
            let all: f32 = (0..sum.count).map(|i| (sum.bell.x * (i as f32 - sum.bell.y).powi(2)).exp()).sum();
            assert!((all * sum.bell.z - 1.0).abs() < 1e-5, "{sum:?}");
            assert_eq!(sum.of_known(), Sum { bell: vec4 { z: 0.0, ..sum.bell }, ..sum });
        }
    }

    #[test]
    fn a_blur_reaches_as_far_to_both_sides() {
        let sum = Sum::blur([5, 5], 4.0, [1.0, 0.0], [0.0, 5.0]);
        assert_eq!((sum.count, sum.first, sum.bell.y), (13, [-6.0, 0.0], 6.0));
    }

    #[test]
    fn the_first_pixel_is_before_the_picture_if_that_is_wanted() {
        let sum = Sum::shrink([7, 5], 4, [0.0, 1.0], 1, 10);
        assert_eq!((sum.first, sum.scale, sum.within), ([0.0, -4.0], [1.0, 4.0], [0.0, 10.0]));
        assert_eq!(Sum::shrink([7, 3], 4, [0.0, 1.0], 0, 10).first, [0.0, 0.0]);
    }

    #[test]
    fn what_is_done_already_is_left_out() {
        assert_eq!(left(3.0, 1), 9.0);
        assert!((left(14.0, 7) - (196.0 - 4.0 - 49.0 / 6.0) / 49.0).abs() < 1e-5);
        assert_eq!(left(0.1, 1), 0.05);
    }
}
