//! Pictures out of focus. They are worked out in a much smaller size, which nobody can see.

use super::blend::Px;
use super::four::Light;

/// Memory that is kept from picture to picture, and the picture blurred last.
#[derive(Default)]
pub(super) struct Blur {
    /// Pixels of the picture per pixel of the small one, in each direction.
    side: usize,
    w: usize,
    h: usize,
    small: Vec<Light>,
    spare: Vec<Light>,
    weights: Vec<f32>,
    line: Vec<Light>,
}

/// Pixels around the small picture, for reading between its outermost ones and nothing.
const RIM: usize = 1;

impl Blur {
    /// Blurs a picture with nothing around it, `w` pixels wide and `h` high.
    pub fn prepare(&mut self, w: usize, h: usize, from: &[Px], sigma: f32) {
        let side = ((sigma * 0.5) as usize).clamp(1, 16);
        (self.side, self.w, self.h) = (side, w.div_ceil(side) + 2 * RIM, h.div_ceil(side) + 2 * RIM);
        self.shrink(w, from);
        self.weigh(sigma);
        let reach = self.weights.len() - 1;
        self.spare.clear();
        self.spare.resize(self.small.len(), Light::default());
        // Sideways, then down.
        for (from, to) in self.small.chunks_exact(self.w).zip(self.spare.chunks_exact_mut(self.w)) {
            for (x, out) in to.iter_mut().enumerate() {
                let first = x.saturating_sub(reach);
                for (i, cell) in from.iter().enumerate().take(x + reach + 1).skip(first) {
                    *out = out.plus(*cell, self.weights[i.abs_diff(x)]);
                }
            }
        }
        self.small.fill(Light::default());
        for (y, to) in self.small.chunks_exact_mut(self.w).enumerate() {
            for i in y.saturating_sub(reach)..(y + reach + 1).min(self.h) {
                let weight = self.weights[i.abs_diff(y)];
                for (out, from) in to.iter_mut().zip(&self.spare[i * self.w..]) {
                    *out = out.plus(*from, weight);
                }
            }
        }
    }

    fn shrink(&mut self, w: usize, from: &[Px]) {
        self.small.clear();
        self.small.resize(self.w * self.h, Light::default());
        let part = 1.0 / (self.side * self.side) as f32;
        for (y, row) in from.chunks_exact(w).enumerate() {
            let to = &mut self.small[(y / self.side + RIM) * self.w + RIM..][..self.w - RIM];
            for (cells, out) in row.chunks(self.side).zip(to) {
                let sum = cells.iter().fold(Light::default(), |sum, px| sum.plus(Light::of(*px), 1.0));
                *out = out.plus(sum, part);
            }
        }
    }

    /// Half of a bell curve. Shrinking and enlarging blur as well, that much less is left to do.
    fn weigh(&mut self, sigma: f32) {
        let side = (self.side * self.side) as f32;
        let done = if self.side > 1 { (side - 1.0) / 12.0 + side / 6.0 } else { 0.0 };
        let sigma = ((sigma * sigma - done) / side).max(0.05).sqrt();
        let reach = (sigma * 3.0).ceil() as usize;
        self.weights.clear();
        self.weights.extend((0..=reach).map(|i| (-0.5 * (i as f32 / sigma).powi(2)).exp()));
        let sum = 2.0 * self.weights.iter().sum::<f32>() - self.weights[0];
        self.weights.iter_mut().for_each(|w| *w /= sum);
    }

    /// Hands out the first `count` pixels of the row `y`, `times` as bright as they are.
    pub fn row(&mut self, y: usize, count: usize, times: f32, mut put: impl FnMut(usize, Light)) {
        let side = self.side as f32;
        let place = |at: usize| (at as f32 + 0.5) / side - 0.5 + RIM as f32;
        let (first, down) = (place(y) as usize, place(y).fract());
        self.line.clear();
        self.line.resize(self.w, Light::default());
        for (from, part) in [(first, 1.0 - down), (first + 1, down)] {
            for (out, from) in self.line.iter_mut().zip(&self.small[from * self.w..]) {
                *out = out.plus(*from, part * times);
            }
        }
        for x in 0..count {
            let at = place(x);
            let left = at as i32;
            let right = at - left as f32;
            let [a, b] = [self.line[left as usize], self.line[left as usize + 1]];
            put(x, Light::default().plus(a, 1.0 - right).plus(b, right));
        }
    }
}
