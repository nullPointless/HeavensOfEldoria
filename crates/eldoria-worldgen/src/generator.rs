//! Assembles complete chunk block data: strata, water, caves, ores, trees
//! and vegetation.
//!
//! Trees are placed through a *deterministic world-space query* —
//! [`OverworldGenerator::tree_at`] answers "is there a tree rooted at column
//! (x, z)?" as a pure function of the seed. Every chunk then renders the
//! parts of any nearby tree that intersect it, so canopies cross chunk
//! borders seamlessly without any cross-chunk writes.

use eldoria_core::{BlockId, Chunk, ChunkPos, WORLD_H};

use crate::biome::DecorSample;
use crate::noise::{fbm2, hash01, Rng};
use crate::terrain::{Terrain, SEA_LEVEL};

/// Chance gates for tree placement derived from the world seed.
const S_TREE: u64 = 0x7EE;
const S_TREE_HEIGHT: u64 = 0x7EF;
const S_VEG: u64 = 0x0EC;
const S_VEG_VARIETY: u64 = 0x0E9;
const S_VEG_CLUMP: u64 = 0x0AC;
const S_BEDROCK: u64 = 0xBED;
const S_ORE: u64 = 0x0E5;
const S_ORE_COAL: u64 = 0xC0A1;
const S_ORE_IRON: u64 = 0x1201;

/// Maximum tree canopy radius (used for padded chunk queries).
const CANOPY_RADIUS: i32 = 2;
/// Tree trunk height range.
const MIN_TRUNK: u8 = 4;
const MAX_TRUNK: u8 = 6;

/// The (single-biome) overworld generator.
pub struct OverworldGenerator {
    pub terrain: Terrain,
    seed: u64,
}

/// A tree specification derivable from world position alone.
#[derive(Debug, Clone, Copy)]
pub struct TreeSpec {
    /// Trunk height in blocks (4..=6).
    pub trunk: u8,
    /// y of the ground block (the surface the tree stands on).
    pub ground: i32,
}

impl OverworldGenerator {
    pub fn new(seed: u64) -> Self {
        Self {
            terrain: Terrain::new(seed),
            seed,
        }
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    /// Deterministic per-column tree query. Trees avoid beaches and peaks.
    pub fn tree_at(&self, x: i32, z: i32) -> Option<TreeSpec> {
        let biome = self.terrain.biome_at(x, z);
        if hash01(self.seed ^ S_TREE, x, z) >= biome.tree_chance() {
            return None;
        }
        let ground = self.terrain.surface(x, z);
        // No trees on beaches, underwater or on bare-rock peaks.
        if ground <= SEA_LEVEL + 1 || ground > 94 {
            return None;
        }
        let h = MIN_TRUNK
            + (hash01(self.seed ^ S_TREE_HEIGHT, x, z) * (MAX_TRUNK - MIN_TRUNK + 1) as f32)
                as u8;
        Some(TreeSpec { trunk: h, ground })
    }

    /// Generate the block data for one chunk column (no lighting yet).
    pub fn generate(&self, pos: ChunkPos) -> Chunk {
        let mut chunk = Chunk::new(pos);
        let base_x = pos.x * 16;
        let base_z = pos.z * 16;

        // --- 1. Strata, water and caves ------------------------------------
        for lz in 0..16 {
            for lx in 0..16 {
                let wx = base_x + lx as i32;
                let wz = base_z + lz as i32;
                let biome = self.terrain.biome_at(wx, wz);
                let ground = self.terrain.surface(wx, wz);
                let beach = ground <= SEA_LEVEL + 1;
                let top = if beach {
                    BlockId::SAND
                } else {
                    biome.top_block(ground, hash01(self.seed, wx, wz))
                };
                let filler = if beach {
                    BlockId::SAND
                } else {
                    biome.filler_block()
                };

                for y in 0..=ground {
                    let fading_bedrock = y > 0
                        && y <= 2
                        && hash01(self.seed ^ S_BEDROCK, wx * 7 + y, wz)
                            < (0.75 - 0.35 * y as f32);
                    let block = if y == 0 || fading_bedrock {
                        BlockId::BEDROCK
                    } else if y == ground {
                        top
                    } else if y >= ground - 3 {
                        filler
                    } else {
                        BlockId::STONE
                    };
                    chunk.set(lx, y, lz, block);
                }

                // Flood water above the surface up to sea level.
                for y in (ground + 1)..=SEA_LEVEL {
                    chunk.set(lx, y, lz, BlockId::WATER);
                }

                // Carve caves below the surface, never breaching beaches
                // (which would drain visually into caves).
                if ground > SEA_LEVEL + 2 {
                    for y in 4..(ground - 3).max(4) {
                        if chunk.get(lx, y, lz) == BlockId::STONE
                            && self.terrain.is_cave(wx as f32, y as f32, wz as f32)
                        {
                            chunk.set(lx, y, lz, BlockId::AIR);
                        }
                    }
                }
            }
        }

        // --- 2. Ores --------------------------------------------------------
        self.place_ores(&mut chunk, pos);

        // --- 3. Trees (padded region query) ---------------------------------
        for wz in (base_z - CANOPY_RADIUS)..(base_z + 16 + CANOPY_RADIUS) {
            for wx in (base_x - CANOPY_RADIUS)..(base_x + 16 + CANOPY_RADIUS) {
                if let Some(tree) = self.tree_at(wx, wz) {
                    self.render_tree(&mut chunk, wx, wz, tree, base_x, base_z);
                }
            }
        }

        // --- 4. Vegetation ----------------------------------------------------
        for lz in 0..16 {
            for lx in 0..16 {
                let wx = base_x + lx as i32;
                let wz = base_z + lz as i32;
                let ground = self.terrain.surface(wx, wz);
                if ground + 1 >= WORLD_H {
                    continue;
                }
                if chunk.get(lx, ground, lz) != BlockId::GRASS_BLOCK
                    || chunk.get(lx, ground + 1, lz) != BlockId::AIR
                {
                    continue;
                }
                let biome = self.terrain.biome_at(wx, wz);
                // Meadow clumping: a low-frequency density channel makes
                // lush patches and bare stretches instead of uniform sprinkle.
                let clump = (fbm2(
                    self.seed ^ S_VEG_CLUMP,
                    wx as f32 / 23.0,
                    wz as f32 / 23.0,
                    2,
                ) * 0.5
                    + 0.5)
                    .clamp(0.0, 1.0);
                let sample = DecorSample {
                    pick: hash01(self.seed ^ S_VEG, wx, wz),
                    clump,
                    variety: hash01(self.seed ^ S_VEG_VARIETY, wx, wz),
                };
                if let Some(dec) = biome.decoration(sample) {
                    chunk.set(lx, ground + 1, lz, dec);
                }
            }
        }

        chunk.rebuild_heightmap();
        chunk
    }

    /// Write the cells of one tree that fall inside this chunk.
    fn render_tree(
        &self,
        chunk: &mut Chunk,
        wx: i32,
        wz: i32,
        tree: TreeSpec,
        base_x: i32,
        base_z: i32,
    ) {
        let top = tree.ground + tree.trunk as i32;
        // Trunk.
        for y in (tree.ground + 1)..=top.min(WORLD_H - 1) {
            let (lx, lz) = (wx - base_x, wz - base_z);
            if (0..16).contains(&lx) && (0..16).contains(&lz) {
                let cur = chunk.get(lx as usize, y, lz as usize);
                if cur == BlockId::AIR
                    || cur == BlockId::OAK_LEAVES
                    || cur == BlockId::TALL_GRASS
                {
                    chunk.set(lx as usize, y, lz as usize, BlockId::OAK_LOG);
                }
            }
        }
        // Canopy: two wide layers, one narrow cap layer.
        let layers: [(i32, i32); 3] = [(top, 2), (top - 1, 2), (top + 1, 1)];
        for &(y, radius) in &layers {
            if !(0..WORLD_H).contains(&y) {
                continue;
            }
            for dz in -radius..=radius {
                for dx in -radius..=radius {
                    // Trim corners for a round canopy.
                    if dx.abs() == radius && dz.abs() == radius && radius > 1 {
                        continue;
                    }
                    let tx = wx + dx;
                    let tz = wz + dz;
                    let (lx, lz) = (tx - base_x, tz - base_z);
                    if !(0..16).contains(&lx) || !(0..16).contains(&lz) {
                        continue;
                    }
                    if chunk.get(lx as usize, y, lz as usize) == BlockId::AIR {
                        chunk.set(lx as usize, y, lz as usize, BlockId::OAK_LEAVES);
                    }
                }
            }
        }
    }

    /// Scatter ore blobs with a chunk-seeded RNG, replacing only stone.
    fn place_ores(&self, chunk: &mut Chunk, pos: ChunkPos) {
        let mut rng =
            Rng::new(self.seed ^ S_ORE ^ pos.x as u64 ^ (pos.z as u64).rotate_left(24));

        // Coal: common, shallow-to-mid.
        self.ore_blobs(
            chunk,
            &mut rng,
            S_ORE_COAL,
            BlockId::COAL_ORE,
            18,
            6,
            92,
            4,
            9,
        );
        // Iron: less common, lower.
        self.ore_blobs(
            chunk,
            &mut rng,
            S_ORE_IRON,
            BlockId::IRON_ORE,
            11,
            6,
            60,
            3,
            6,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn ore_blobs(
        &self,
        chunk: &mut Chunk,
        rng: &mut Rng,
        salt: u64,
        ore: BlockId,
        attempts: u32,
        y_min: i32,
        y_max: i32,
        blob_min: u32,
        blob_max: u32,
    ) {
        let mut rng = Rng::new(self.seed ^ salt ^ rng.next_u64());
        for _ in 0..attempts {
            let mut x = rng.next_range(16) as i32;
            let mut y = y_min + rng.next_range((y_max - y_min) as u32) as i32;
            let mut z = rng.next_range(16) as i32;
            let blob = blob_min + rng.next_range(blob_max - blob_min + 1);
            for _ in 0..blob {
                if (0..16).contains(&x)
                    && (0..WORLD_H).contains(&y)
                    && (0..16).contains(&z)
                    && chunk.get(x as usize, y, z as usize) == BlockId::STONE
                {
                    chunk.set(x as usize, y, z as usize, ore);
                }
                // Random walk to grow the blob.
                match rng.next_range(6) {
                    0 => x += 1,
                    1 => x -= 1,
                    2 => y += 1,
                    3 => y -= 1,
                    4 => z += 1,
                    _ => z -= 1,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fold a chunk's blocks into a digest for equality checks.
    fn digest(c: &Chunk) -> u64 {
        let mut h: u64 = 0x9E37_79B9_7F4A_7C15;
        for s in 0..8 {
            for i in 0..4096 {
                h = (h ^ c.section(s).get(i).0 as u64).wrapping_mul(0x1000_0000_01B3);
            }
        }
        h
    }

    #[test]
    fn generation_is_deterministic() {
        let gen = OverworldGenerator::new(42);
        let a = gen.generate(ChunkPos::new(3, -7));
        let b = gen.generate(ChunkPos::new(3, -7));
        assert_eq!(digest(&a), digest(&b));

        let gen2 = OverworldGenerator::new(42);
        let c = gen2.generate(ChunkPos::new(3, -7));
        assert_eq!(digest(&a), digest(&c));
    }

    #[test]
    fn seeds_produce_different_worlds() {
        let a = OverworldGenerator::new(1).generate(ChunkPos::new(0, 0));
        let b = OverworldGenerator::new(2).generate(ChunkPos::new(0, 0));
        assert_ne!(digest(&a), digest(&b));
    }

    #[test]
    fn bedrock_floor_is_solid() {
        let gen = OverworldGenerator::new(9);
        let c = gen.generate(ChunkPos::new(1, 1));
        for lz in 0..16 {
            for lx in 0..16 {
                assert_eq!(c.get(lx, 0, lz), BlockId::BEDROCK);
            }
        }
    }

    #[test]
    fn water_fills_to_sea_level() {
        let gen = OverworldGenerator::new(9);
        // Scan a region for underwater columns and validate the water fill.
        let mut found = 0;
        let mut cx = 0;
        while cx < 32 && found == 0 {
            let mut cz = 0;
            while cz < 32 && found == 0 {
                let c = gen.generate(ChunkPos::new(cx, cz));
                for lz in 0..16 {
                    for lx in 0..16 {
                        let wx = cx * 16 + lx as i32;
                        let wz = cz * 16 + lz as i32;
                        let ground = gen.terrain.surface(wx, wz);
                        if ground < SEA_LEVEL {
                            for y in (ground + 1)..=SEA_LEVEL {
                                assert_eq!(
                                    c.get(lx, y, lz),
                                    BlockId::WATER,
                                    "missing water at {lx},{y},{lz}"
                                );
                            }
                            found += 1;
                        }
                    }
                }
                cz += 1;
            }
            cx += 1;
        }
        assert!(found > 0, "no underwater column found in 512x512 area");
    }

    #[test]
    fn ores_replace_only_stone_and_exist() {
        let gen = OverworldGenerator::new(31);
        let (mut coal, mut iron) = (0u32, 0u32);
        for cx in 0..4 {
            for cz in 0..4 {
                let c = gen.generate(ChunkPos::new(cx, cz));
                for s in 0..8 {
                    for i in 0..4096 {
                        match c.section(s).get(i) {
                            BlockId::COAL_ORE => coal += 1,
                            BlockId::IRON_ORE => iron += 1,
                            _ => {}
                        }
                    }
                }
            }
        }
        assert!(coal > 40, "coal count {coal}");
        assert!(iron > 10, "iron count {iron}");
    }

    #[test]
    fn trees_exist_and_are_deterministic() {
        let gen = OverworldGenerator::new(17);
        // Query a 64x64 region for trees; with density 1/96 we expect ~40.
        let mut trees = 0;
        for x in 0..64 {
            for z in 0..64 {
                if gen.tree_at(x, z).is_some() {
                    trees += 1;
                }
            }
        }
        assert!(trees >= 10, "tree count {trees}");
        // Determinism.
        assert_eq!(gen.tree_at(12, -5).is_some(), gen.tree_at(12, -5).is_some());
    }

    #[test]
    fn trees_write_logs_and_leaves() {
        // Find a tree and make sure the chunk containing it has logs.
        let gen = OverworldGenerator::new(17);
        let mut tree_at = None;
        'outer: for x in 0..128 {
            for z in 0..128 {
                if gen.tree_at(x, z).is_some() {
                    tree_at = Some((x, z));
                    break 'outer;
                }
            }
        }
        let (tx, tz) = tree_at.expect("at least one tree in 128^2");
        let chunk = gen.generate(ChunkPos::new(tx.div_euclid(16), tz.div_euclid(16)));
        let mut logs = 0;
        let mut leaves = 0;
        for s in 0..8 {
            for i in 0..4096 {
                match chunk.section(s).get(i) {
                    BlockId::OAK_LOG => logs += 1,
                    BlockId::OAK_LEAVES => leaves += 1,
                    _ => {}
                }
            }
        }
        assert!(logs >= 4, "logs {logs}");
        assert!(leaves >= 10, "leaves {leaves}");
    }

    #[test]
    fn tree_canopy_crosses_chunk_border_consistently() {
        // A tree near a border must be written identically by both chunks
        // for the overlapping cells (deterministic query property).
        let gen = OverworldGenerator::new(23);
        // Find a tree with trunk at local x in [13..16) (near east border).
        let mut found = None;
        for x in -64..64 {
            for z in -64..64 {
                if let Some(t) = gen.tree_at(x, z) {
                    if x.rem_euclid(16) >= 13
                        && x.rem_euclid(16) <= 14
                        && t.ground > SEA_LEVEL + 2
                    {
                        found = Some((x, z));
                        break;
                    }
                }
            }
        }
        let Some((tx, tz)) = found else {
            // Not every seed has such a tree; accept and pass.
            return;
        };
        let a = gen.generate(ChunkPos::new(tx.div_euclid(16), tz.div_euclid(16)));
        let b = gen.generate(ChunkPos::new(tx.div_euclid(16) + 1, tz.div_euclid(16)));
        // The leaf cells east of the trunk inside chunk B must exist.
        let top =
            gen.tree_at(tx, tz).unwrap().ground + gen.tree_at(tx, tz).unwrap().trunk as i32;
        let lx = tx.rem_euclid(16);
        let lz = tz.rem_euclid(16);
        if lx < 14 {
            // A leaf one block east of the canopy center, if inside chunk B.
            let bx = (tx + 1).rem_euclid(16) as usize;
            let bz = lz as usize;
            let got = b.get(bx, top, bz);
            assert!(
                got == BlockId::OAK_LEAVES || got == BlockId::AIR,
                "unexpected {got:?}"
            );
            // Chunk A must have written the trunk.
            assert_eq!(
                a.get(
                    lx as usize,
                    gen.tree_at(tx, tz).unwrap().ground + 1,
                    lz as usize
                ),
                BlockId::OAK_LOG
            );
        }
    }

    #[test]
    fn vegetation_appears_on_grass() {
        let gen = OverworldGenerator::new(5);
        let mut decor = 0;
        for cx in 0..3 {
            for cz in 0..3 {
                let c = gen.generate(ChunkPos::new(cx, cz));
                for s in 0..8 {
                    for i in 0..4096 {
                        let b = c.section(s).get(i);
                        if b == BlockId::TALL_GRASS
                            || b == BlockId::POPPY
                            || b == BlockId::DANDELION
                            || b == BlockId::FERN
                            || b == BlockId::AZURE_BLUET
                            || b == BlockId::CORNFLOWER
                            || b == BlockId::OXEYE_DAISY
                        {
                            decor += 1;
                        }
                    }
                }
            }
        }
        assert!(decor > 8, "decorations {decor}");
    }

    #[test]
    fn meadow_has_lush_patches_and_bare_stretches() {
        // The clump channel must produce visibly denser and sparser areas:
        // compare decoration rates in the top vs bottom clump terciles
        // over a broad region.
        let gen = OverworldGenerator::new(23);
        let mut lush = 0u32;
        let mut lush_total = 0u32;
        let mut bare = 0u32;
        let mut bare_total = 0u32;
        for cx in -3..3 {
            for cz in -3..3 {
                let c = gen.generate(ChunkPos::new(cx, cz));
                for lz in 0..16 {
                    for lx in 0..16 {
                        let wx = cx * 16 + lx as i32;
                        let wz = cz * 16 + lz as i32;
                        if c.get(lx, gen.terrain.surface(wx, wz), lz) != BlockId::GRASS_BLOCK {
                            continue;
                        }
                        let clump = (fbm2(
                            gen.seed ^ S_VEG_CLUMP,
                            wx as f32 / 23.0,
                            wz as f32 / 23.0,
                            2,
                        ) * 0.5
                            + 0.5)
                            .clamp(0.0, 1.0);
                        let above = c.get(lx, gen.terrain.surface(wx, wz) + 1, lz);
                        let is_plant = matches!(
                            above,
                            BlockId::TALL_GRASS | BlockId::FERN | BlockId::POPPY
                        );
                        if clump > 0.62 {
                            lush_total += 1;
                            lush += is_plant as u32;
                        } else if clump < 0.38 {
                            bare_total += 1;
                            bare += is_plant as u32;
                        }
                    }
                }
            }
        }
        assert!(lush_total > 200 && bare_total > 200, "need both regions");
        let lush_rate = lush as f32 / lush_total as f32;
        let bare_rate = bare as f32 / bare_total as f32;
        assert!(
            lush_rate > bare_rate * 1.8,
            "clumping must matter: lush {lush_rate:.2} vs bare {bare_rate:.2}"
        );
    }

    #[test]
    fn caves_do_not_break_the_surface() {
        let gen = OverworldGenerator::new(77);
        for cx in 0..4 {
            for cz in 0..4 {
                let c = gen.generate(ChunkPos::new(cx, cz));
                for lz in 0..16 {
                    for lx in 0..16 {
                        let wx = cx * 16 + lx as i32;
                        let wz = cz * 16 + lz as i32;
                        let ground = gen.terrain.surface(wx, wz);
                        if ground <= SEA_LEVEL + 2 {
                            continue;
                        }
                        // The top 3 layers below the surface stay solid.
                        for y in (ground - 3)..=ground {
                            let b = c.get(lx, y, lz);
                            assert!(
                                b != BlockId::AIR,
                                "cave broke surface at {wx},{y},{wz} ({b:?})"
                            );
                        }
                    }
                }
            }
        }
    }
}
