//! Read-only view of voxel data, shared by meshing and debug tooling.
//!
//! The trait lives in core (which has no dependencies) so that `eldoria-mesh`
//! can consume voxel data without depending on `eldoria-world`.

use crate::blocks::BlockId;
use crate::coords::{BlockPos, ChunkPos};

/// Random-access reads over blocks and light.
pub trait VoxelView {
    /// Block at a position (unloaded reads as air).
    fn block(&self, pos: BlockPos) -> BlockId;

    /// Sky light at a position (0..=15; unloaded reads as full).
    fn sky_light(&self, pos: BlockPos) -> u8;

    /// Block light at a position (0..=15).
    fn block_light(&self, pos: BlockPos) -> u8;

    /// Whether the chunk column is loaded. Meshing uses this to hide faces
    /// at the streaming edge instead of showing the void.
    fn is_loaded(&self, chunk: ChunkPos) -> bool;
}
