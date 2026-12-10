//! The biome abstraction. v1 ships exactly one biome ([`Plains`]); the trait
//! is the extension point for the future biome palette. Terrain *shape* is
//! shared across biomes (see `terrain`); biomes own surface materials,
//! vegetation and decoration.

use eldoria_core::BlockId;

/// A vertical material recipe plus vegetation rules for a region.
pub trait Biome: Send + Sync {
    fn name(&self) -> &'static str;

    /// Surface block for a column whose top solid block sits at `height`.
    fn top_block(&self, height: i32, sample: f32) -> BlockId;

    /// Block used for the few layers under the surface.
    fn filler_block(&self) -> BlockId;

    /// Chance per column of hosting a tree (0..1).
    fn tree_chance(&self) -> f32;

    /// Decoration (tall grass, flowers) for a column given a uniform sample
    /// in [0, 1). Returns the cross block to place, if any.
    fn decoration(&self, sample: f32) -> Option<BlockId>;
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

    fn decoration(&self, sample: f32) -> Option<BlockId> {
        if sample < 0.10 {
            Some(BlockId::TALL_GRASS)
        } else if sample < 0.115 {
            Some(BlockId::POPPY)
        } else if sample < 0.13 {
            Some(BlockId::DANDELION)
        } else {
            None
        }
    }
}
