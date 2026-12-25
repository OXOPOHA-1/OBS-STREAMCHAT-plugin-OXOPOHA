//! Making a silhouette thicker and taking it out of focus.

/// A picture of coverage: one byte per pixel.
#[derive(Clone, Debug)]
pub(crate) struct Mask {
    pub size: [usize; 2],
    pub bytes: Vec<u8>,
}

impl Mask {
    /// The same with `room` empty pixels on every side.
    pub fn with_room(&self, room: usize) -> Mask {
        let [w, h] = self.size;
        let size = [w + room * 2, h + room * 2];
        let mut bytes = vec![0; size[0] * size[1]];
        for (row, line) in self.bytes.chunks_exact(w.max(1)).enumerate() {
            bytes[(row + room) * size[0] + room..][..w].copy_from_slice(line);
        }
        Mask { size, bytes }
    }

    /// Grown by `r` pixels in every direction, with a smooth edge.
    pub fn grown(&self, r: f32) -> Mask {
        let [w, h] = self.size;
        let n = r.ceil() as i32;
        let mut disc = Vec::new();
        for dy in -n..=n {
            for dx in -n..=n {
                let cover = (r + 0.5 - ((dx * dx + dy * dy) as f32).sqrt()).clamp(0.0, 1.0);
                if cover > 0.0 {
                    disc.push((dx, dy, (cover * 255.0) as u32));
                }
            }
        }
        let mut bytes = vec![0u8; w * h];
        for y in 0..h as i32 {
            for x in 0..w as i32 {
                let a = u32::from(self.bytes[y as usize * w + x as usize]);
                if a == 0 {
                    continue;
                }
                for &(dx, dy, cover) in &disc {
                    let (tx, ty) = (x + dx, y + dy);
                    if tx >= 0 && ty >= 0 && tx < w as i32 && ty < h as i32 {
                        let to = &mut bytes[ty as usize * w + tx as usize];
                        *to = (*to).max((a * cover / 255) as u8);
                    }
                }
            }
        }
        Mask { size: self.size, bytes }
    }

    /// Out of focus; `sigma` says how much.
    pub fn blurred(&self, sigma: f32) -> Mask {
        if sigma <= 0.0 {
            return self.clone();
        }
        let [w, h] = self.size;
        let mut now: Vec<f32> = self.bytes.iter().map(|b| f32::from(*b)).collect();
        let mut line = Vec::new();
        for (count, length, step, next) in [(h, w, 1, w), (w, h, w, 1)] {
            for l in 0..count {
                line.clear();
                line.extend((0..length).map(|i| now[l * next + i * step]));
                blur_line(&mut line, sigma);
                for (i, v) in line.iter().enumerate() {
                    now[l * next + i * step] = *v;
                }
            }
        }
        Mask { size: self.size, bytes: now.into_iter().map(|v| (v + 0.5) as u8).collect() }
    }

    /// Every `k` by `k` pixels become one. `[ox, oy]`: how many pixels are missing at the left and
    /// at the top of the first block.
    pub fn shrunk(&self, k: usize, [ox, oy]: [usize; 2]) -> Mask {
        let [w, h] = self.size;
        let size = [(w + ox).div_ceil(k), (h + oy).div_ceil(k)];
        let mut sums = vec![0u32; size[0] * size[1]];
        for (y, line) in self.bytes.chunks_exact(w.max(1)).enumerate() {
            for (x, b) in line.iter().enumerate() {
                sums[(y + oy) / k * size[0] + (x + ox) / k] += u32::from(*b);
            }
        }
        let all = (k * k) as u32;
        Mask { size, bytes: sums.into_iter().map(|s| ((s + all / 2) / all) as u8).collect() }
    }
}

fn blur_line(line: &mut [f32], sigma: f32) {
    if sigma < 2.0 {
        let reach = (sigma * 3.0).ceil() as usize;
        let mut weights: Vec<f32> = (0..=reach).map(|i| (-((i * i) as f32) / (2.0 * sigma * sigma)).exp()).collect();
        let sum = weights[0] + 2.0 * weights[1..].iter().sum::<f32>();
        weights.iter_mut().for_each(|v| *v /= sum);
        let from = line.to_vec();
        let get = |i: isize| if i < 0 { 0.0 } else { from.get(i as usize).copied().unwrap_or(0.0) };
        for (i, out) in line.iter_mut().enumerate() {
            let i = i as isize;
            *out = get(i) * weights[0]
                + (1..=reach as isize).map(|k| (get(i - k) + get(i + k)) * weights[k as usize]).sum::<f32>();
        }
        return;
    }
    // Three averages in a row look the same and take the same time for any sigma. The widths are
    // the odd numbers that together come closest to it.
    let ideal = (12.0 * sigma * sigma / 3.0 + 1.0).sqrt();
    let low = {
        let w = ideal.floor() as i32;
        if w % 2 == 0 { w - 1 } else { w }
    };
    let lows = ((12.0 * sigma * sigma - 3.0 * (low * low + 4 * low + 3) as f32) / (-4.0 * (low + 1) as f32)).round();
    let mut from = line.to_vec();
    for pass in 0..3 {
        let width = if (pass as f32) < lows { low } else { low + 2 };
        let half = (width / 2) as usize;
        let n = line.len();
        let mut sum: f32 = from.iter().take(half).sum();
        for i in 0..n {
            sum += from.get(i + half).copied().unwrap_or(0.0);
            line[i] = (sum / width as f32).max(0.0);
            if i >= half {
                sum -= from[i - half];
            }
        }
        from.copy_from_slice(line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dot(size: usize) -> Mask {
        let mut m = Mask { size: [size, size], bytes: vec![0; size * size] };
        for y in size / 2 - 4..size / 2 + 4 {
            for x in size / 2 - 4..size / 2 + 4 {
                m.bytes[y * size + x] = 255;
            }
        }
        m
    }

    fn weight(m: &Mask) -> f32 {
        m.bytes.iter().map(|b| f32::from(*b)).sum()
    }

    #[test]
    fn a_blur_keeps_the_light_and_spreads_it_as_asked() {
        for sigma in [0.8, 1.9, 2.1, 5.0, 9.0] {
            let m = dot(96);
            let b = m.blurred(sigma);
            assert!((weight(&b) / weight(&m) - 1.0).abs() < 0.06, "{sigma}: {}", weight(&b) / weight(&m));
            // The spread of the result is the one of the square (64 / 12) and the blur together.
            let (mut sum, mut far) = (0.0, 0.0);
            for (i, v) in b.bytes.iter().enumerate() {
                let x = (i % 96) as f32 - 47.5;
                sum += f32::from(*v);
                far += f32::from(*v) * x * x;
            }
            let got = (far / sum).sqrt();
            let want = (sigma * sigma + 64.0 / 12.0).sqrt();
            assert!((got / want - 1.0).abs() < 0.08, "{sigma}: {got} instead of {want}");
        }
    }

    #[test]
    fn growing_reaches_as_far_as_asked() {
        let m = dot(48).grown(3.0);
        let row = &m.bytes[24 * 48..25 * 48];
        assert_eq!(row.iter().filter(|b| **b >= 127).count(), 14);
    }

    #[test]
    fn smaller_copies_stay_in_place() {
        let m = Mask { size: [4, 2], bytes: vec![0, 0, 255, 255, 0, 0, 255, 255] };
        let s = m.shrunk(2, [0, 0]);
        assert_eq!((s.size, s.bytes), ([2, 1], vec![0, 255]));
        let s = m.shrunk(2, [1, 0]);
        assert_eq!((s.size, s.bytes), ([3, 1], vec![0, 128, 128]));
    }
}
