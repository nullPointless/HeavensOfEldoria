//! Deterministic hash-based value noise.
//!
//! Everything derives from a single `u64` seed, making generation fully
//! reproducible across runs and machines. Value noise is used instead of
//! gradient (Perlin-style) noise because it is branch-free, cache friendly,
//! and — combined with fractal summation, ridges and domain warping —
//! produces convincing terrain at a fraction of the cost.

/// SplitMix64 finalizer: cheap, high-quality avalanche.
#[inline]
fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Hash two integers and a seed into [0, 1).
#[inline]
pub fn hash01(seed: u64, x: i32, y: i32) -> f32 {
    let h = mix(seed ^ mix(x as u64) ^ (y as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    (h >> 40) as f32 / (1u64 << 24) as f32
}

/// Hash three integers and a seed into [0, 1).
#[inline]
pub fn hash01_3(seed: u64, x: i32, y: i32, z: i32) -> f32 {
    let h = mix(seed
        ^ mix(x as u64)
        ^ mix(y as u64).rotate_left(17)
        ^ (z as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    (h >> 40) as f32 / (1u64 << 24) as f32
}

/// A tiny seedable RNG for feature placement (ores, tree variants).
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    #[inline]
    pub fn next_u64(&mut self) -> u64 {
        self.0 = mix(self.0);
        self.0
    }

    /// Uniform [0, 1).
    #[inline]
    pub fn next_f32(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }

    /// Uniform integer in [0, n).
    #[inline]
    pub fn next_range(&mut self, n: u32) -> u32 {
        ((self.next_f32() * n as f32) as u32).min(n - 1)
    }
}

/// Quintic fade curve for smooth interpolation.
#[inline]
fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// 2D value noise in [-1, 1].
pub fn value2(seed: u64, x: f32, z: f32) -> f32 {
    let ix = x.floor();
    let iz = z.floor();
    let fx = fade(x - ix);
    let fz = fade(z - iz);
    let x0 = ix as i32;
    let z0 = iz as i32;
    let x1 = x0 + 1;
    let z1 = z0 + 1;

    let n00 = hash01(seed, x0, z0) * 2.0 - 1.0;
    let n10 = hash01(seed, x1, z0) * 2.0 - 1.0;
    let n01 = hash01(seed, x0, z1) * 2.0 - 1.0;
    let n11 = hash01(seed, x1, z1) * 2.0 - 1.0;

    let a = n00 + (n10 - n00) * fx;
    let b = n01 + (n11 - n01) * fx;
    a + (b - a) * fz
}

/// 3D value noise in [-1, 1].
pub fn value3(seed: u64, x: f32, y: f32, z: f32) -> f32 {
    let ix = x.floor();
    let iy = y.floor();
    let iz = z.floor();
    let fx = fade(x - ix);
    let fy = fade(y - iy);
    let fz = fade(z - iz);
    let x0 = ix as i32;
    let y0 = iy as i32;
    let z0 = iz as i32;
    let x1 = x0 + 1;
    let y1 = y0 + 1;
    let z1 = z0 + 1;

    let c000 = hash01_3(seed, x0, y0, z0) * 2.0 - 1.0;
    let c100 = hash01_3(seed, x1, y0, z0) * 2.0 - 1.0;
    let c010 = hash01_3(seed, x0, y1, z0) * 2.0 - 1.0;
    let c110 = hash01_3(seed, x1, y1, z0) * 2.0 - 1.0;
    let c001 = hash01_3(seed, x0, y0, z1) * 2.0 - 1.0;
    let c101 = hash01_3(seed, x1, y0, z1) * 2.0 - 1.0;
    let c011 = hash01_3(seed, x0, y1, z1) * 2.0 - 1.0;
    let c111 = hash01_3(seed, x1, y1, z1) * 2.0 - 1.0;

    let x00 = c000 + (c100 - c000) * fx;
    let x10 = c010 + (c110 - c010) * fx;
    let x01 = c001 + (c101 - c001) * fx;
    let x11 = c011 + (c111 - c011) * fx;

    let y0i = x00 + (x10 - x00) * fy;
    let y1i = x01 + (x11 - x01) * fy;

    y0i + (y1i - y0i) * fz
}

/// Fractal Brownian motion over 2D value noise. Output in [-1, 1].
pub fn fbm2(mut seed: u64, x: f32, z: f32, octaves: u32) -> f32 {
    let mut sum = 0.0;
    let mut amp = 1.0;
    let mut norm = 0.0;
    let mut fx = x;
    let mut fz = z;
    for _ in 0..octaves {
        sum += value2(seed, fx, fz) * amp;
        norm += amp;
        amp *= 0.5;
        fx *= 2.0;
        fz *= 2.0;
        // Decorrelate octaves.
        seed = seed.wrapping_mul(0x853C_49E6_748F_EA9B).rotate_left(13);
    }
    sum / norm
}

/// Fractal Brownian motion over 3D value noise. Output in [-1, 1].
pub fn fbm3(mut seed: u64, x: f32, y: f32, z: f32, octaves: u32) -> f32 {
    let mut sum = 0.0;
    let mut amp = 1.0;
    let mut norm = 0.0;
    let mut fx = x;
    let mut fy = y;
    let mut fz = z;
    for _ in 0..octaves {
        sum += value3(seed, fx, fy, fz) * amp;
        norm += amp;
        amp *= 0.5;
        fx *= 2.0;
        fy *= 2.0;
        fz *= 2.0;
        seed = seed.wrapping_mul(0x853C_49E6_748F_EA9B).rotate_left(13);
    }
    sum / norm
}

/// Ridged FBM over 2D value noise: sharp mountain crests, output in [0, 1].
pub fn ridged2(mut seed: u64, x: f32, z: f32, octaves: u32) -> f32 {
    let mut sum = 0.0;
    let mut amp = 1.0;
    let mut norm = 0.0;
    let mut fx = x;
    let mut fz = z;
    for _ in 0..octaves {
        let n = 1.0 - value2(seed, fx, fz).abs();
        sum += n * n * amp;
        norm += amp;
        amp *= 0.55;
        fx *= 2.1;
        fz *= 2.1;
        seed = seed.wrapping_mul(0xC2B2_AE3D_27D4_EB4F).rotate_left(19);
    }
    sum / norm
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_noise_is_bounded_and_smooth() {
        for i in 0..200 {
            let x = i as f32 * 0.137;
            let z = i as f32 * -0.311;
            let n = value2(42, x, z);
            assert!((-1.0..=1.0).contains(&n), "out of range: {n}");
            let n3 = value3(42, x, z, x + z);
            assert!((-1.0..=1.0).contains(&n3));
        }
    }

    #[test]
    fn identical_calls_are_deterministic() {
        assert_eq!(value2(7, 12.5, -3.25), value2(7, 12.5, -3.25));
        assert_eq!(fbm2(7, 100.0, 200.0, 5), fbm2(7, 100.0, 200.0, 5));
        assert_eq!(ridged2(7, 100.0, 200.0, 4), ridged2(7, 100.0, 200.0, 4));
    }

    #[test]
    fn different_seeds_differ() {
        let a: Vec<_> = (0..64)
            .map(|i| value2(1, i as f32 * 0.3, i as f32 * 0.7))
            .collect();
        let b: Vec<_> = (0..64)
            .map(|i| value2(2, i as f32 * 0.3, i as f32 * 0.7))
            .collect();
        assert_ne!(a, b);
    }

    #[test]
    fn fbm_stays_in_range() {
        for i in 0..200 {
            let x = i as f32 * 3.7;
            let z = i as f32 * -1.9;
            assert!((-1.0..=1.0).contains(&fbm2(99, x, z, 5)));
            assert!((0.0..=1.0).contains(&ridged2(99, x, z, 4)));
        }
    }

    #[test]
    fn rng_is_deterministic_and_varied() {
        let mut a = Rng::new(123);
        let mut b = Rng::new(123);
        let mut c = Rng::new(124);
        let sa: Vec<_> = (0..8).map(|_| a.next_f32()).collect();
        let sb: Vec<_> = (0..8).map(|_| b.next_f32()).collect();
        let sc: Vec<_> = (0..8).map(|_| c.next_f32()).collect();
        assert_eq!(sa, sb);
        assert_ne!(sa, sc);
        assert!(sa.iter().any(|v| *v != sa[0]), "rng stuck");
    }
}
