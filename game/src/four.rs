//! Four numbers at once, as the vector units count: nothing is infinite, and nothing is no number.
#[cfg(target_arch = "wasm32")]
use std::arch::wasm32::*;

/// A number from its bits: what would be infinite or no number here is a large one there.
#[inline(always)]
pub fn real(bits: u32) -> f32 {
    if bits >> 23 & 255 == 255 { f32::from_bits(bits & 0x8000_0000 | 0x7f7f_ffff) } else { f32::from_bits(bits) }
}

#[cfg(target_arch = "wasm32")]
#[derive(Clone, Copy)]
#[repr(transparent)]
pub struct F4(v128);
#[cfg(target_arch = "wasm32")]
impl F4 {
    #[inline(always)]
    pub fn from_bits(v: [u32; 4]) -> Self {
        Self(u32x4(v[0], v[1], v[2], v[3]))
    }
    #[inline(always)]
    pub fn bits(self) -> [u32; 4] {
        let v = self.0;
        [u32x4_extract_lane::<0>(v), u32x4_extract_lane::<1>(v), u32x4_extract_lane::<2>(v), u32x4_extract_lane::<3>(v)]
    }
    #[inline(always)]
    pub fn all(bits: u32) -> Self {
        Self(u32x4_splat(bits))
    }
    #[inline(always)]
    pub fn add(self, o: Self) -> Self {
        Self(f32x4_add(self.0, o.0))
    }
    #[inline(always)]
    pub fn sub(self, o: Self) -> Self {
        Self(f32x4_sub(self.0, o.0))
    }
    #[inline(always)]
    pub fn mul(self, o: Self) -> Self {
        Self(f32x4_mul(self.0, o.0))
    }
    #[inline(always)]
    pub fn max(self, o: Self) -> Self {
        Self(f32x4_pmax(self.0, o.0))
    }
    #[inline(always)]
    pub fn min(self, o: Self) -> Self {
        Self(f32x4_pmin(self.0, o.0))
    }
    /// Within what the console can count to.
    #[inline(always)]
    pub fn kept(self) -> Self {
        // (as whole numbers the bits of what is too large are beyond those of the largest number, on either side of zero)
        Self(u32x4_min(i32x4_min(self.0, f32x4_splat(f32::MAX)), f32x4_splat(-f32::MAX)))
    }
    /// One of its parts, four times.
    #[inline(always)]
    pub fn lane(self, k: u32) -> Self {
        let v = self.0;
        Self(match k & 3 {
            0 => u32x4_shuffle::<0, 0, 0, 0>(v, v),
            1 => u32x4_shuffle::<1, 1, 1, 1>(v, v),
            2 => u32x4_shuffle::<2, 2, 2, 2>(v, v),
            _ => u32x4_shuffle::<3, 3, 3, 3>(v, v),
        })
    }
    /// Cut to whole numbers, and back.
    #[inline(always)]
    pub fn whole(self, by: f32) -> Self {
        Self(i32x4_trunc_sat_f32x4(f32x4_mul(self.kept().0, f32x4_splat(by))))
    }
    #[inline(always)]
    pub fn unwhole(self, by: f32) -> Self {
        Self(f32x4_mul(f32x4_convert_i32x4(self.0), f32x4_splat(by)))
    }
    /// Which parts are zero, negative and too large: a bit for each, the first part's is the lowest.
    #[inline(always)]
    pub fn signs(self) -> [u8; 3] {
        let v = self.0;
        [f32x4_eq(v, f32x4_splat(0.)), v, f32x4_eq(f32x4_abs(v), f32x4_splat(f32::MAX))].map(|v| u32x4_bitmask(v))
    }
    /// y z x, or z x y.
    #[inline(always)]
    pub fn turned(self, by: u8) -> Self {
        Self(if by == 1 {
            u32x4_shuffle::<1, 2, 0, 3>(self.0, self.0)
        } else {
            u32x4_shuffle::<2, 0, 1, 3>(self.0, self.0)
        })
    }
    /// Its parts `m`, the others from `o`.
    #[inline(always)]
    pub fn over(self, o: Self, m: u8) -> Self {
        let m = MASKS[usize::from(m & 15)];
        Self(v128_bitselect(self.0, o.0, u32x4(m[0], m[1], m[2], m[3])))
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy)]
#[repr(C, align(16))]
pub struct F4([f32; 4]);
#[cfg(not(target_arch = "wasm32"))]
impl F4 {
    #[inline(always)]
    pub fn from_bits(v: [u32; 4]) -> Self {
        Self(v.map(f32::from_bits))
    }
    #[inline(always)]
    pub fn bits(self) -> [u32; 4] {
        self.0.map(f32::to_bits)
    }
    #[inline(always)]
    pub fn all(bits: u32) -> Self {
        Self([f32::from_bits(bits); 4])
    }
    #[inline(always)]
    fn each(self, o: Self, f: impl Fn(f32, f32) -> f32) -> Self {
        let (a, b) = (self.0, o.0);
        Self([f(a[0], b[0]), f(a[1], b[1]), f(a[2], b[2]), f(a[3], b[3])])
    }
    #[inline(always)]
    pub fn add(self, o: Self) -> Self {
        self.each(o, |a, b| a + b)
    }
    #[inline(always)]
    pub fn sub(self, o: Self) -> Self {
        self.each(o, |a, b| a - b)
    }
    #[inline(always)]
    pub fn mul(self, o: Self) -> Self {
        self.each(o, |a, b| a * b)
    }
    #[inline(always)]
    pub fn max(self, o: Self) -> Self {
        self.each(o, |a, b| if a < b { b } else { a })
    }
    #[inline(always)]
    pub fn min(self, o: Self) -> Self {
        self.each(o, |a, b| if b < a { b } else { a })
    }
    /// Within what the console can count to.
    #[inline(always)]
    pub fn kept(self) -> Self {
        Self(self.0.map(|v| if v.is_finite() { v } else { f32::MAX.copysign(v) }))
    }
    /// One of its parts, four times.
    #[inline(always)]
    pub fn lane(self, k: u32) -> Self {
        Self([self.0[(k & 3) as usize]; 4])
    }
    /// Cut to whole numbers, and back.
    #[inline(always)]
    pub fn whole(self, by: f32) -> Self {
        Self(self.kept().0.map(|v| f32::from_bits((v * by) as i32 as u32)))
    }
    #[inline(always)]
    pub fn unwhole(self, by: f32) -> Self {
        Self(self.0.map(|v| v.to_bits() as i32 as f32 * by))
    }
    /// Which parts are zero, negative and too large: a bit for each, the first part's is the lowest.
    #[inline(always)]
    pub fn signs(self) -> [u8; 3] {
        let bits = |f: fn(f32) -> bool| (0..4).fold(0, |b, k: usize| b | u8::from(f(self.0[k])) << k);
        [bits(|v| v == 0.), bits(f32::is_sign_negative), bits(|v| v.abs() == f32::MAX)]
    }
    /// y z x, or z x y.
    #[inline(always)]
    pub fn turned(self, by: u8) -> Self {
        let v = self.0;
        Self(if by == 1 { [v[1], v[2], v[0], v[3]] } else { [v[2], v[0], v[1], v[3]] })
    }
    /// Its parts `m`, the others from `o`.
    #[inline(always)]
    pub fn over(self, o: Self, m: u8) -> Self {
        let (a, b, m) = (self.bits(), o.bits(), MASKS[usize::from(m & 15)]);
        Self::from_bits([0, 1, 2, 3].map(|k: usize| a[k] & m[k] | b[k] & !m[k]))
    }
}
impl F4 {
    #[inline(always)]
    pub fn load(b: &[u8; 16]) -> Self {
        let w = |k: usize| u32::from_le_bytes([b[k], b[k + 1], b[k + 2], b[k + 3]]);
        Self::from_bits([w(0), w(4), w(8), w(12)])
    }
    #[inline(always)]
    pub fn store(self, to: &mut [u8; 16]) {
        for (to, v) in to.as_chunks_mut::<4>().0.iter_mut().zip(self.bits()) {
            *to = v.to_le_bytes();
        }
    }
}

const MASKS: [[u32; 4]; 16] = {
    let mut m = [[0; 4]; 16];
    let mut k = 0;
    while k < 16 {
        let mut i = 0;
        while i < 4 {
            if k & 8 >> i != 0 {
                m[k][i] = u32::MAX;
            }
            i += 1;
        }
        k += 1;
    }
    m
};
