//! `eldoria-world` — voxel world storage and the incremental lighting engine.
//!
//! The [`World`] owns loaded chunk columns and provides global-coordinate
//! access to blocks and light. Lighting uses the classic Minecraft-style
//! algorithm: two channels (sky, block) stored per voxel in 0..=15, seeded
//! on chunk insert and updated incrementally with add/remove breadth-first
//! searches on every block edit.

#![forbid(unsafe_code)]

pub mod lighting;
pub mod view;

#[cfg(test)]
mod tests;

use std::collections::HashMap;

use eldoria_core::{blocks, BlockId, BlockPos, Chunk, ChunkPos, Face, MAX_LIGHT, WORLD_H};

pub use eldoria_core::VoxelView;

/// The set of loaded chunk columns.
#[derive(Debug, Default)]
pub struct World {
    chunks: HashMap<ChunkPos, Chunk>,
}

impl World {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn chunk_count(&self) -> usize {
        self.chunks.len()
    }

    pub fn chunk(&self, pos: ChunkPos) -> Option<&Chunk> {
        self.chunks.get(&pos)
    }

    pub fn contains_chunk(&self, pos: ChunkPos) -> bool {
        self.chunks.contains_key(&pos)
    }

    pub fn chunk_positions(&self) -> impl Iterator<Item = ChunkPos> + '_ {
        self.chunks.keys().copied()
    }

    /// Insert a freshly generated chunk and integrate it into the lighting
    /// simulation (seed its sky columns, import/export light at borders).
    pub fn insert_chunk(&mut self, chunk: Chunk) {
        let pos = chunk.pos;
        if self.chunks.insert(pos, chunk).is_some() {
            log::warn!("chunk {pos:?} was inserted twice; replacing");
        }
        self.lighting_on_chunk_inserted(pos);
    }

    /// Remove a chunk (streaming out). Returns it if present.
    pub fn remove_chunk(&mut self, pos: ChunkPos) -> Option<Chunk> {
        self.chunks.remove(&pos)
    }

    /// Block at a world position. Unloaded chunks and out-of-range y read
    /// as air.
    pub fn block(&self, pos: BlockPos) -> BlockId {
        match self.chunks.get(&pos.chunk()) {
            Some(chunk) => {
                let (lx, lz) = pos.local_xz();
                chunk.get(lx, pos.y, lz)
            }
            None => BlockId::AIR,
        }
    }

    /// Sky / block light at a world position (unloaded reads as full sky).
    pub fn light(&self, pos: BlockPos) -> (u8, u8) {
        match self.chunks.get(&pos.chunk()) {
            Some(chunk) => {
                let (lx, lz) = pos.local_xz();
                if pos.y >= WORLD_H {
                    return (MAX_LIGHT, 0);
                }
                (
                    chunk.sky_light(lx, pos.y, lz),
                    chunk.block_light(lx, pos.y, lz),
                )
            }
            None => (MAX_LIGHT, 0),
        }
    }

    /// Whether the block at `pos` stops movement.
    pub fn collidable(&self, pos: BlockPos) -> bool {
        blocks().get(self.block(pos)).collidable
    }

    /// Edit a block, updating heightmaps and both light channels.
    /// Returns false if nothing changed or the chunk is not loaded.
    pub fn set_block(&mut self, pos: BlockPos, id: BlockId) -> bool {
        if !(0..WORLD_H).contains(&pos.y) {
            return false;
        }
        let Some(chunk) = self.chunks.get_mut(&pos.chunk()) else {
            return false;
        };
        let (lx, lz) = pos.local_xz();
        let old = chunk.get(lx, pos.y, lz);
        if old == id {
            return false;
        }

        let (old_sky, old_block_light) = (
            chunk.sky_light(lx, pos.y, lz),
            chunk.block_light(lx, pos.y, lz),
        );
        chunk.set(lx, pos.y, lz, id);

        // Heightmap maintenance.
        let reg = blocks();
        let new_def = reg.get(id);
        let old_def = reg.get(old);
        let h = chunk.height(lx, lz);
        if new_def.blocks_light() && (pos.y + 1) as u16 > h {
            chunk.set_height(lx, lz, (pos.y + 1) as u16);
        } else if !new_def.blocks_light() && h == (pos.y + 1) as u16 {
            // The top blocker was removed; rescan the column.
            let mut new_h = 0u16;
            for yy in (0..=pos.y).rev() {
                if reg.get(chunk.get(lx, yy, lz)).blocks_light() {
                    new_h = (yy + 1) as u16;
                    break;
                }
            }
            chunk.set_height(lx, lz, new_h);
        }

        self.mark_dirty_at(pos);
        self.relight_after_edit(pos, old_def, new_def, old_sky, old_block_light);
        true
    }

    /// Clear all dirty flags of a chunk (after remeshing has been scheduled).
    pub fn clear_dirty(&mut self, pos: ChunkPos) {
        if let Some(chunk) = self.chunks.get_mut(&pos) {
            chunk.dirty_mask = 0;
        }
    }

    /// Mutable access to a chunk (streaming and meshing bookkeeping).
    pub fn chunk_mut(&mut self, pos: ChunkPos) -> Option<&mut Chunk> {
        self.chunks.get_mut(&pos)
    }

    /// Mark every mesh section whose 1-block neighborhood contains `pos`.
    fn mark_dirty_at(&mut self, pos: BlockPos) {
        let sec = (pos.y / 16) as usize;
        let mut marks: Vec<(ChunkPos, usize)> = Vec::with_capacity(12);
        let (lx, lz) = pos.local_xz();

        let mut push = |cp: ChunkPos, s: usize| {
            if s < 8 {
                marks.push((cp, s));
            }
        };
        let base = pos.chunk();
        let x_neighbors = [
            (lx == 0).then_some(Face::West),
            (lx == 15).then_some(Face::East),
        ];
        let z_neighbors = [
            (lz == 0).then_some(Face::North),
            (lz == 15).then_some(Face::South),
        ];

        let mut chunks_to_mark = vec![base];
        for dir in x_neighbors.into_iter().flatten() {
            let n = dir.normal();
            chunks_to_mark.push(ChunkPos::new(base.x + n.x, base.z + n.z));
        }
        for dir in z_neighbors.into_iter().flatten() {
            let n = dir.normal();
            chunks_to_mark.push(ChunkPos::new(base.x + n.x, base.z + n.z));
        }

        for cp in chunks_to_mark {
            for s in [sec.wrapping_sub(1), sec, sec + 1] {
                // wrapping handles sec == 0 (usize underflow guard).
                if s != usize::MAX {
                    push(cp, s);
                }
            }
        }

        for (cp, s) in marks {
            if let Some(chunk) = self.chunks.get_mut(&cp) {
                chunk.mark_dirty(s);
            }
        }
    }
}
