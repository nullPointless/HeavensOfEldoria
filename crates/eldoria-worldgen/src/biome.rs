//! The biome abstraction. v1 ships exactly one biome ([`Plains`]); the trait
//! is the extension point for the future biome palette. Terrain *shape* is
//! shared across biomes (see `terrain`); biomes own surface materials,
//! vegetation and decoration.

use eldoria_core::BlockId;

/// Inputs to a biome's decoration decision.
#[derive(Debug, Clone, Copy)]
pub struct DecorSample {
    /// Uniform per-column hash [0, 1) — picks presence.
    pub pick: f32,
    /// Low-frequency meadow density [0, 1): high = lush patch.
    pub clump: f32,
    /// Independent per-column hash [0, 1) — picks variety inside a patch.
    pub variety: f32,
}

/// A vertical material recipe plus vegetation rules for a region.
pub trait Biome: Send + Sync {
    fn name(&self) -> &'static str;

    /// Surface block for a column whose top solid block sits at `height`.
    fn top_block(&self, height: i32, sample: f32) -> BlockId;

    /// Block used for the few layers under the surface.
    fn filler_block(&self) -> BlockId;

    /// Chance per column of hosting a tree (0..1).
    fn tree_chance(&self) -> f32;

    /// Decoration (tall grass, flowers) for a column given a set of
    /// deterministic samples. Returns the cross block to place, if any.
    fn decoration(&self, sample: DecorSample) -> Option<BlockId>;
}

/// Rolling grasslands with sparse oaks — the single v1 biome.
pub struct Plains;

impl Biome for Plains {
    fn name(&self) -> &'static str {
        "plains"
    }

    fn top_block(&self, height: i32, _sample: f32) -> BlockId {
        // High peaks lose their soil and show bare rock.
        if height > 96 {
            BlockId::STONE
        } else {
            BlockId::GRASS_BLOCK
        }
    }

    fn filler_block(&self) -> BlockId {
        BlockId::DIRT
    }

    fn tree_chance(&self) -> f32 {
        1.0 / 96.0
    }

    fn decoration(&self, s: DecorSample) -> Option<BlockId> {
        // Meadow patchiness: the clump channel decides how lush a spot is —
        // from sparse tufts (5%) on poor ground to thick meadows (~57%).
        let grass = 0.05 + s.clump * s.clump * 0.52;
        if s.pick < grass {
            // Ferns claim a share of the lushest patches.
            if s.variety < 0.18 {
                Some(BlockId::FERN)
            } else {
                Some(BlockId::TALL_GRASS)
            }
        } else if s.pick < grass + 0.014 {
            // A small bouquet of flowers.
            match (s.variety * 5.0) as u32 {
                0 => Some(BlockId::POPPY),
                1 => Some(BlockId::DANDELION),
                2 => Some(BlockId::CORNFLOWER),
                3 => Some(BlockId::AZURE_BLUET),
                _ => Some(BlockId::OXEYE_DAISY),
            }
        } else {
            None
        }
    }
}
