//! `VoxelView` implementation for the world.

use eldoria_core::{BlockPos, ChunkPos, VoxelView};

use crate::World;

impl VoxelView for World {
    fn block(&self, pos: BlockPos) -> eldoria_core::BlockId {
        self.block(pos)
    }

    fn sky_light(&self, pos: BlockPos) -> u8 {
        self.light(pos).0
    }

    fn block_light(&self, pos: BlockPos) -> u8 {
        self.light(pos).1
    }

    fn is_loaded(&self, chunk: ChunkPos) -> bool {
        self.contains_chunk(chunk)
    }
}
