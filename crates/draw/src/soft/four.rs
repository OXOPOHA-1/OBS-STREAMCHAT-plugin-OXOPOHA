//! Four pixels at a time: what [`super::blend::Wide`] does, for stretches of pixels.
//!
//! On x86-64 with SSE2, which every such processor has; elsewhere with plain numbers, which the
//! compiler turns into the vector instructions of the machine if it can.

use super::blend::Px;

#[cfg(not(target_arch = "x86_64"))]
pub(super) use plain::{Four, Light, Reals, among, eight};
#[cfg(target_arch = "x86_64")]
pub(super) use sse2::{Four, Light, Reals, among, eight};

#[cfg(target_arch = "x86_64")]
mod sse2 {
    use super::Px;
    use std::arch::x86_64::*;

    /// The four numbers of a pixel in floating point, 255 being full.
    #[derive(Clone, Copy)]
    pub struct Light(__m128);

    impl Light {
        #[inline(always)]
        pub fn of(px: Px) -> Light {
            unsafe {
                let v = _mm_unpacklo_epi8(_mm_cvtsi32_si128(i32::from_le_bytes(px)), _mm_setzero_si128());
                Light(_mm_cvtepi32_ps(_mm_unpacklo_epi16(v, _mm_setzero_si128())))
            }
        }

        #[inline(always)]
        pub fn plus(self, more: Light, times: f32) -> Light {
            Light(unsafe { _mm_add_ps(self.0, _mm_mul_ps(more.0, _mm_set1_ps(times))) })
        }

        #[inline(always)]
        pub fn numbers(self) -> [f32; 4] {
            let mut out = [0.0; 4];
            unsafe { _mm_storeu_ps(out.as_mut_ptr(), self.0) };
            out
        }

        /// Rounded and cut to what fits.
        #[inline(always)]
        pub fn px(self) -> Px {
            unsafe {
                // Far too large numbers would turn into the smallest one.
                let v = _mm_cvtps_epi32(_mm_min_ps(self.0, _mm_set1_ps(255.0)));
                let v = _mm_packs_epi32(v, v);
                _mm_cvtsi128_si32(_mm_packus_epi16(v, v))
            }
            .to_le_bytes()
        }
    }

    impl Default for Light {
        fn default() -> Light {
            Light(unsafe { _mm_setzero_ps() })
        }
    }

    /// The same calculation for four places at once.
    #[derive(Clone, Copy)]
    pub struct Reals(__m128);

    impl Reals {
        #[inline(always)]
        pub fn all(v: f32) -> Reals {
            Reals(unsafe { _mm_set1_ps(v) })
        }

        #[inline(always)]
        pub fn of([a, b, c, d]: [f32; 4]) -> Reals {
            Reals(unsafe { _mm_set_ps(d, c, b, a) })
        }

        #[inline(always)]
        pub fn plus(self, other: Reals) -> Reals {
            Reals(unsafe { _mm_add_ps(self.0, other.0) })
        }

        #[inline(always)]
        pub fn minus(self, other: Reals) -> Reals {
            Reals(unsafe { _mm_sub_ps(self.0, other.0) })
        }

        #[inline(always)]
        pub fn times(self, other: Reals) -> Reals {
            Reals(unsafe { _mm_mul_ps(self.0, other.0) })
        }

        #[inline(always)]
        pub fn most(self, other: Reals) -> Reals {
            Reals(unsafe { _mm_max_ps(self.0, other.0) })
        }

        #[inline(always)]
        pub fn least(self, other: Reals) -> Reals {
            Reals(unsafe { _mm_min_ps(self.0, other.0) })
        }

        #[inline(always)]
        pub fn root(self) -> Reals {
            Reals(unsafe { _mm_sqrt_ps(self.0) })
        }

        /// Without the sign.
        #[inline(always)]
        pub fn size(self) -> Reals {
            Reals(unsafe { _mm_andnot_ps(_mm_set1_ps(-0.0), self.0) })
        }

        /// `yes` where this is above 0.
        #[inline(always)]
        pub fn choose(self, yes: Reals, no: Reals) -> Reals {
            unsafe {
                let above = _mm_cmpgt_ps(self.0, _mm_setzero_ps());
                Reals(_mm_or_ps(_mm_and_ps(above, yes.0), _mm_andnot_ps(above, no.0)))
            }
        }

        /// Without the part behind the point; only for numbers from 0 to 32767.
        #[inline(always)]
        pub fn whole(self) -> [u16; 4] {
            let v = unsafe {
                let v = _mm_cvttps_epi32(self.0);
                _mm_cvtsi128_si64(_mm_packs_epi32(v, v))
            } as u64;
            [v as u16, (v >> 16) as u16, (v >> 32) as u16, (v >> 48) as u16]
        }
    }

    /// Two pixels in each half, 16 bits for every number.
    #[derive(Clone, Copy)]
    pub struct Four(__m128i, __m128i);

    // SAFETY, for every block in here: the instructions need nothing but SSE2, which is part of
    // x86-64 itself. Those that touch memory need no alignment and get references to arrays of
    // exactly as many bytes as they read or write.

    /// Between two rows of eight numbers, `at` of 256.
    #[inline(always)]
    fn between(a: __m128i, b: __m128i, from: __m128i, to: __m128i) -> __m128i {
        unsafe {
            let sum = _mm_add_epi16(_mm_mullo_epi16(a, from), _mm_mullo_epi16(b, to));
            _mm_srli_epi16::<8>(_mm_add_epi16(sum, _mm_set1_epi16(128)))
        }
    }

    #[inline(always)]
    fn load(v: &[u8; 8]) -> __m128i {
        unsafe { _mm_unpacklo_epi8(_mm_loadl_epi64(v.as_ptr().cast()), _mm_setzero_si128()) }
    }

    #[inline(always)]
    fn same(v: u32) -> __m128i {
        unsafe { _mm_set1_epi16(v as i16) }
    }

    /// Eight bytes, each of them between four: upper and lower left, upper and lower right.
    #[inline(always)]
    pub fn eight(left: [&[u8; 8]; 2], next: [&[u8; 8]; 2], right: u32, down: u32) -> [u8; 8] {
        let (from, to) = (same(256 - down), same(down));
        let a = between(load(left[0]), load(left[1]), from, to);
        let b = between(load(next[0]), load(next[1]), from, to);
        let v = between(a, b, same(256 - right), same(right));
        unsafe { _mm_cvtsi128_si64(_mm_packus_epi16(v, v)) }.to_le_bytes()
    }

    /// A pixel between two above and two below.
    #[inline(always)]
    pub fn among(above: &[Px; 2], below: &[Px; 2], right: u32, down: u32) -> Px {
        let two = |px: &[Px; 2]| unsafe { _mm_unpacklo_epi8(_mm_loadl_epi64(px.as_ptr().cast()), _mm_setzero_si128()) };
        let v = between(two(above), two(below), same(256 - down), same(down));
        let v = between(v, unsafe { _mm_unpackhi_epi64(v, v) }, same(256 - right), same(right));
        unsafe { _mm_cvtsi128_si32(_mm_packus_epi16(v, v)) }.to_le_bytes()
    }

    impl Four {
        #[inline(always)]
        fn spread(v: __m128i) -> Four {
            unsafe {
                let zero = _mm_setzero_si128();
                Four(_mm_unpacklo_epi8(v, zero), _mm_unpackhi_epi8(v, zero))
            }
        }

        #[inline(always)]
        pub fn of(px: &[Px; 4]) -> Four {
            Four::spread(unsafe { _mm_loadu_si128(px.as_ptr().cast()) })
        }

        #[inline(always)]
        pub fn all(px: Px) -> Four {
            Four::spread(unsafe { _mm_set1_epi32(i32::from_le_bytes(px)) })
        }

        /// One number for each pixel.
        #[inline(always)]
        pub fn each(by: [u8; 4]) -> Four {
            unsafe {
                let v = _mm_cvtsi32_si128(i32::from_le_bytes(by));
                let v = _mm_unpacklo_epi8(v, v);
                Four::spread(_mm_unpacklo_epi16(v, v))
            }
        }

        /// Cuts everything down to a byte.
        #[inline(always)]
        pub fn px(self) -> [Px; 4] {
            let mut px = [[0; 4]; 4];
            unsafe { _mm_storeu_si128(px.as_mut_ptr().cast(), _mm_packus_epi16(self.0, self.1)) };
            px
        }

        /// Number by number, `self * by / 255`.
        #[inline(always)]
        pub fn times(self, by: Four) -> Four {
            let one = |a, b| unsafe {
                // Times 257 / 65536 is divided by 255, once 128 has been added for rounding.
                _mm_mulhi_epu16(_mm_add_epi16(_mm_mullo_epi16(a, b), _mm_set1_epi16(128)), _mm_set1_epi16(257))
            };
            Four(one(self.0, by.0), one(self.1, by.1))
        }

        #[inline(always)]
        pub fn plus(self, other: Four) -> Four {
            unsafe { Four(_mm_add_epi16(self.0, other.0), _mm_add_epi16(self.1, other.1)) }
        }

        /// For every pixel four times what its alpha leaves of what is below.
        #[inline(always)]
        pub fn left(self) -> Four {
            let one = |v| unsafe {
                let alpha = _mm_shufflehi_epi16::<0xff>(_mm_shufflelo_epi16::<0xff>(v));
                _mm_sub_epi16(_mm_set1_epi16(255), alpha)
            };
            Four(one(self.0), one(self.1))
        }
    }
}

#[cfg(any(test, not(target_arch = "x86_64")))]
mod plain {
    use super::Px;

    #[derive(Clone, Copy, Default)]
    pub struct Light([f32; 4]);

    impl Light {
        #[inline(always)]
        pub fn of(px: Px) -> Light {
            Light(px.map(|v| v as f32))
        }

        #[inline(always)]
        pub fn plus(self, more: Light, times: f32) -> Light {
            Light(std::array::from_fn(|k| self.0[k] + more.0[k] * times))
        }

        #[inline(always)]
        pub fn numbers(self) -> [f32; 4] {
            self.0
        }

        #[inline(always)]
        pub fn px(self) -> Px {
            self.0.map(|v| v.round_ties_even() as u8)
        }
    }

    #[derive(Clone, Copy)]
    pub struct Reals([f32; 4]);

    impl Reals {
        #[inline(always)]
        pub fn all(v: f32) -> Reals {
            Reals([v; 4])
        }

        #[inline(always)]
        pub fn of(v: [f32; 4]) -> Reals {
            Reals(v)
        }

        #[inline(always)]
        fn both(self, other: Reals, f: impl Fn(f32, f32) -> f32) -> Reals {
            Reals(std::array::from_fn(|i| f(self.0[i], other.0[i])))
        }

        #[inline(always)]
        pub fn plus(self, other: Reals) -> Reals {
            self.both(other, |a, b| a + b)
        }

        #[inline(always)]
        pub fn minus(self, other: Reals) -> Reals {
            self.both(other, |a, b| a - b)
        }

        #[inline(always)]
        pub fn times(self, other: Reals) -> Reals {
            self.both(other, |a, b| a * b)
        }

        #[inline(always)]
        pub fn most(self, other: Reals) -> Reals {
            self.both(other, f32::max)
        }

        #[inline(always)]
        pub fn least(self, other: Reals) -> Reals {
            self.both(other, f32::min)
        }

        #[inline(always)]
        pub fn root(self) -> Reals {
            Reals(self.0.map(f32::sqrt))
        }

        #[inline(always)]
        pub fn size(self) -> Reals {
            Reals(self.0.map(f32::abs))
        }

        #[inline(always)]
        pub fn choose(self, yes: Reals, no: Reals) -> Reals {
            Reals(std::array::from_fn(|i| if self.0[i] > 0.0 { yes.0[i] } else { no.0[i] }))
        }

        #[inline(always)]
        pub fn whole(self) -> [u16; 4] {
            self.0.map(|v| v as u16)
        }
    }

    #[derive(Clone, Copy)]
    pub struct Four([u16; 16]);

    #[inline(always)]
    fn between(a: u8, b: u8, at: u32) -> u8 {
        ((a as u32 * (256 - at) + b as u32 * at + 128) >> 8) as u8
    }

    #[inline(always)]
    pub fn eight(left: [&[u8; 8]; 2], next: [&[u8; 8]; 2], right: u32, down: u32) -> [u8; 8] {
        std::array::from_fn(|i| {
            let [a, b] = [left, next].map(|[above, below]| between(above[i], below[i], down));
            between(a, b, right)
        })
    }

    #[inline(always)]
    pub fn among(above: &[Px; 2], below: &[Px; 2], right: u32, down: u32) -> Px {
        std::array::from_fn(|k| {
            let [a, b] = [0, 1].map(|i| between(above[i][k], below[i][k], down));
            between(a, b, right)
        })
    }

    impl Four {
        #[inline(always)]
        pub fn of(px: &[Px; 4]) -> Four {
            Four(std::array::from_fn(|i| px[i / 4][i % 4] as u16))
        }

        #[inline(always)]
        pub fn all(px: Px) -> Four {
            Four::of(&[px; 4])
        }

        #[inline(always)]
        pub fn each(by: [u8; 4]) -> Four {
            Four(std::array::from_fn(|i| by[i / 4] as u16))
        }

        #[inline(always)]
        pub fn px(self) -> [Px; 4] {
            std::array::from_fn(|i| std::array::from_fn(|k| self.0[i * 4 + k].min(255) as u8))
        }

        #[inline(always)]
        pub fn times(self, by: Four) -> Four {
            Four(std::array::from_fn(|i| {
                let v = self.0[i] * by.0[i] + 128;
                (v + (v >> 8)) >> 8
            }))
        }

        #[inline(always)]
        pub fn plus(self, other: Four) -> Four {
            Four(std::array::from_fn(|i| self.0[i] + other.0[i]))
        }

        #[inline(always)]
        pub fn left(self) -> Four {
            Four(std::array::from_fn(|i| 255 - self.0[i / 4 * 4 + 3]))
        }
    }
}

impl Four {
    /// `self` painted over `under`; `left` is [`Four::left`] of `self`.
    #[inline(always)]
    pub fn over(self, left: Four, under: &mut [Px; 4]) {
        *under = Four::of(under).times(left).plus(self).px();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_kinds_calculate_the_same() {
        let bytes = |n: u32| -> [Px; 4] {
            std::array::from_fn(|i| crate::chance(n, i as u32).to_bits().wrapping_mul(0x9E37_79B1).to_le_bytes())
        };
        for n in 0..2000 {
            let (a, b, c) = (bytes(n), bytes(n + 5000), bytes(n + 9000)[0]);
            let fast = Four::of(&a).times(Four::each(c)).plus(Four::all(b[0]).times(Four::of(&a).left()));
            let (pa, pb) = (plain::Four::of(&a), plain::Four::all(b[0]));
            let slow = pa.times(plain::Four::each(c)).plus(pb.times(pa.left()));
            assert_eq!(fast.px(), slow.px());

            let times = [0.37, 2.5, -1.0][n as usize % 3];
            let light = Light::of(a[0]).plus(Light::default(), 3.0).plus(Light::of(b[0]), times);
            let slow = plain::Light::of(a[0]).plus(plain::Light::default(), 3.0).plus(plain::Light::of(b[0]), times);
            assert_eq!(light.numbers(), slow.numbers());
            assert_eq!(light.px(), slow.px());

            let [e, f, g, h] = [n, n + 1, n + 2, n + 3].map(|n| bytes(n)[1..3].as_flattened().try_into().unwrap());
            let (right, down) = (c[0] as u32 + (n & 1), c[1] as u32);
            assert_eq!(eight([&e, &f], [&g, &h], right, down), plain::eight([&e, &f], [&g, &h], right, down));
            let (above, below) = ([a[0], a[1]], [b[0], b[1]]);
            assert_eq!(among(&above, &below, right, down), plain::among(&above, &below, right, down));
        }
    }

    #[test]
    fn both_kinds_of_reals_calculate_the_same() {
        let at = |n: u32| -> [f32; 4] { std::array::from_fn(|i| crate::chance(n, i as u32) * 200.0 - 100.0) };
        for n in 0..500 {
            let (a, b) = (Reals::of(at(n)), Reals::of(at(n + 700)));
            let v = a.minus(b).most(a.times(b)).size().root().plus(Reals::all(3.0));
            let fast = a.choose(v, b.size()).least(Reals::all(70.0)).whole();
            let (a, b) = (plain::Reals::of(at(n)), plain::Reals::of(at(n + 700)));
            let v = a.minus(b).most(a.times(b)).size().root().plus(plain::Reals::all(3.0));
            assert_eq!(fast, a.choose(v, b.size()).least(plain::Reals::all(70.0)).whole());
        }
    }

    #[test]
    fn every_product_is_right() {
        for a in 0..=255u8 {
            for b in 0..=255u8 {
                let right = (a as f32 * b as f32 / 255.0).round() as u8;
                assert_eq!(Four::all([a; 4]).times(Four::each([b; 4])).px(), [[right; 4]; 4]);
            }
        }
    }
}
