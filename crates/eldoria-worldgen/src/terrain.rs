//! Terrain shape sampling: continents, hills, ridged mountains, erosion and
//! domain warping combined into a single height field.

use crate::noise::{fbm2, ridged2};

use super::biome::Biome;
use super::biome::Plains;

/// Water level; columns below it flood.
pub const SEA_LEVEL: i32 = 50;
/// Hard floor of the height field (bedrock protection zone).
const MIN_HEIGHT: f32 = 6.0;
/// Highest terrain block allowed (leave headroom for trees).
const MAX_HEIGHT: f32 = 116.0;

// Channel seeds (mixed into the world seed).
const S_WARP_X: u64 = 0x11;
const S_WARP_Z: u64 = 0x22;
const S_CONTINENT: u64 = 0xC0;
const S_EROSION: u64 = 0xE0;
const S_HILLS: u64 = 0x77;
const S_MOUNTAIN: u64 = 0x4D;
const S_RIDGE: u64 = 0x5D;
const S_CAVE_A: u64 = 0xCA;
const S_CAVE_B: u64 = 0xCB;

/// Smooth hermite interpolation between edges.
pub fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Samples the world's height field. `height()` returns the y of the topmost
/// solid block (float; callers round).
#[derive(Debug, Clone)]
pub struct Terrain {
    pub seed: u64,
}

impl Terrain {
    pub fn new(seed: u64) -> Self {
        Self { seed }
    }

    pub fn height(&self, x: f32, z: f32) -> f32 {
        // Domain warp: stretch and bend the underlying fields for organic
        // coastlines and ridges.
        let wx = x + fbm2(self.seed ^ S_WARP_X, x / 410.0, z / 410.0, 3) * 58.0;
        let wz = z + fbm2(self.seed ^ S_WARP_Z, x / 410.0, z / 410.0, 3) * 58.0;

        // Continents: slow, broad elevation swings. FBM value noise rarely
        // exceeds ~±0.6 in practice, so amplitudes are calibrated to the
        // statistical range rather than the theoretical one.
        let continents = fbm2(self.seed ^ S_CONTINENT, wx / 850.0, wz / 850.0, 4);
        // Erosion: high values flatten terrain.
        let erosion = fbm2(self.seed ^ S_EROSION, wx / 390.0, wz / 390.0, 3);
        // Hills: local relief, muted where erosion is high.
        let hills = fbm2(self.seed ^ S_HILLS, wx / 74.0, wz / 74.0, 4);

        // Mountains: ridged noise gated by a low-frequency mask, suppressed
        // in highly eroded (flat) regions.
        let mask = smoothstep(
            0.08,
            0.42,
            fbm2(self.seed ^ S_MOUNTAIN, wx / 380.0, wz / 380.0, 3),
        );
        let ridge = ridged2(self.seed ^ S_RIDGE, wx / 235.0, wz / 235.0, 4);
        let erosion01 = erosion * 0.5 + 0.5;

        let mut h = 58.0 + continents * 26.0;
        h += hills * (14.0 - 10.0 * erosion01);
        h += mask * ridge * ridge * 95.0 * (1.0 - 0.75 * erosion01);

        h.clamp(MIN_HEIGHT, MAX_HEIGHT)
    }

    /// Integer surface height for a world column.
    pub fn surface(&self, x: i32, z: i32) -> i32 {
        self.height(x as f32, z as f32).round() as i32
    }

    /// True if the column at (x, y, z) should be carved into a cave.
    /// Only called for underground cells (`y < surface - 3`).
    pub fn is_cave(&self, x: f32, y: f32, z: f32) -> bool {
        // Spaghetti caves: intersection of two low-frequency noise tubes.
        let a = fbm3(self.seed ^ S_CAVE_A, x / 78.0, y / 46.0, z / 78.0, 2);
        let b = fbm3(self.seed ^ S_CAVE_B, x / 78.0, y / 46.0, z / 78.0, 2);
        a * a + b * b < 0.0055
    }

    /// The biome active at a world column (single-biome v1).
    pub fn biome_at(&self, _x: i32, _z: i32) -> &dyn Biome {
        &Plains
    }
}

use crate::noise::fbm3;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heights_are_within_world_bounds() {
        let t = Terrain::new(7);
        for x in -200..200 {
            for z in -200..200 {
                let h = t.height(x as f32 * 1.7, z as f32 * 2.3);
                assert!((MIN_HEIGHT..=MAX_HEIGHT).contains(&h), "h={h}");
            }
        }
    }

    #[test]
    fn mountains_and_valleys_exist() {
        // A 1 km^2 sample should contain both lakes and peaks.
        let t = Terrain::new(1234);
        let mut min = f32::MAX;
        let mut max = f32::MIN;
        for x in 0..100 {
            for z in 0..100 {
                let h = t.height(x as f32 * 10.0, z as f32 * 10.0);
                min = min.min(h);
                max = max.max(h);
            }
        }
        assert!(min < SEA_LEVEL as f32, "no water: min {min}");
        assert!(max > 90.0, "no mountains: max {max}");
    }

    #[test]
    fn heights_are_deterministic() {
        let t = Terrain::new(99);
        for x in -50..50 {
            for z in -50..50 {
                assert_eq!(t.height(x as f32, z as f32), t.height(x as f32, z as f32));
            }
        }
        let t2 = Terrain::new(99);
        assert_eq!(t.height(12.5, -7.25), t2.height(12.5, -7.25));
    }

    #[test]
    fn caves_are_sparse_underground() {
        let t = Terrain::new(55);
        let mut carved = 0u32;
        let mut total = 0u32;
        for x in 0..48 {
            for z in 0..48 {
                for y in 10..50 {
                    total += 1;
                    if t.is_cave(x as f32, y as f32, z as f32) {
                        carved += 1;
                    }
                }
            }
        }
        let frac = carved as f32 / total as f32;
        assert!(frac > 0.002 && frac < 0.15, "cave fraction {frac}");
    }
}
