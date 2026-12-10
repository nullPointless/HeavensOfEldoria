//! Chunk column storage with per-section block and light arrays.
//!
//! Memory strategy: most sections in the world are uniform (all air above
//! the surface, deep stone below), so sections start as a single-block
//! variant and only allocate a dense 4096-entry array on first differing
//! write. Light uses the same trick, defaulting to "sky = 15, block = 0".

use crate::blocks::{blocks, BlockId};
use crate::coords::{
    section_index, ChunkPos, CHUNK_W, MAX_LIGHT, SECTION_COUNT, SECTION_H, SECTION_VOLUME,
    WORLD_H,
};

/// Section block storage: uniform fast-path or dense array.
#[derive(Debug, Clone)]
pub enum SectionBlocks {
    Uniform(BlockId),
    Dense(Box<[BlockId; SECTION_VOLUME]>),
}

/// Light channel storage. `Uniform` covers unlit sky (15) and unlit block
/// light (0) without allocation.
#[derive(Debug, Clone)]
pub enum SectionLight {
    Uniform(u8),
    Dense(Box<[u8; SECTION_VOLUME]>),
}

impl SectionLight {
    fn uniform_sky() -> Self {
        Self::Uniform(MAX_LIGHT)
    }

    fn uniform_block() -> Self {
        Self::Uniform(0)
    }

    #[inline]
    pub fn get(&self, index: usize) -> u8 {
        match self {
            SectionLight::Uniform(v) => *v,
            SectionLight::Dense(a) => a[index],
        }
    }

    #[inline]
    pub fn set(&mut self, index: usize, value: u8) {
        match self {
            SectionLight::Uniform(v) => {
                if *v != value {
                    let mut dense = vec![*v; SECTION_VOLUME].into_boxed_slice();
                    dense[index] = value;
                    *self = SectionLight::Dense(dense.try_into().expect("size"));
                }
            }
            SectionLight::Dense(a) => a[index] = value,
        }
    }

    /// Demote a dense array back to uniform when all values are equal.
    pub fn collapse(&mut self) {
        if let SectionLight::Dense(a) = self {
            let v0 = a[0];
            if a.iter().all(|v| *v == v0) {
                *self = SectionLight::Uniform(v0);
            }
        }
    }
}

/// One 16³ vertical slice of a chunk.
#[derive(Debug, Clone)]
pub struct Section {
    blocks: SectionBlocks,
    sky_light: SectionLight,
    block_light: SectionLight,
}

impl Section {
    pub fn uniform(id: BlockId) -> Self {
        Self {
            blocks: SectionBlocks::Uniform(id),
            sky_light: SectionLight::uniform_sky(),
            block_light: SectionLight::uniform_block(),
        }
    }

    pub fn uniform_air() -> Self {
        Self::uniform(BlockId::AIR)
    }

    /// The single block type if the section is uniform.
    pub fn as_uniform(&self) -> Option<BlockId> {
        match &self.blocks {
            SectionBlocks::Uniform(id) => Some(*id),
            SectionBlocks::Dense(_) => None,
        }
    }

    #[inline]
    pub fn get(&self, index: usize) -> BlockId {
        match &self.blocks {
            SectionBlocks::Uniform(id) => *id,
            SectionBlocks::Dense(a) => a[index],
        }
    }

    /// Set a block; returns true if the value changed (promoting to dense
    /// storage when necessary).
    #[inline]
    pub fn set(&mut self, index: usize, id: BlockId) -> bool {
        match &mut self.blocks {
            SectionBlocks::Uniform(cur) => {
                if *cur == id {
                    return false;
                }
                let mut dense = vec![*cur; SECTION_VOLUME].into_boxed_slice();
                dense[index] = id;
                self.blocks = SectionBlocks::Dense(dense.try_into().expect("size"));
                true
            }
            SectionBlocks::Dense(a) => {
                if a[index] == id {
                    return false;
                }
                a[index] = id;
                true
            }
        }
    }

    #[inline]
    pub fn sky_light(&self, index: usize) -> u8 {
        self.sky_light.get(index)
    }

    #[inline]
    pub fn block_light(&self, index: usize) -> u8 {
        self.block_light.get(index)
    }

    #[inline]
    pub fn set_sky_light(&mut self, index: usize, value: u8) {
        self.sky_light.set(index, value);
    }

    #[inline]
    pub fn set_block_light(&mut self, index: usize, value: u8) {
        self.block_light.set(index, value);
    }

    /// Collapse both light channels back to uniform storage if possible.
    pub fn collapse_light(&mut self) {
        self.sky_light.collapse();
        self.block_light.collapse();
    }
}

/// A full 16×128×16 chunk column.
#[derive(Debug, Clone)]
pub struct Chunk {
    pub pos: ChunkPos,
    sections: Vec<Section>,
    /// For each column: y of the highest sky-attenuating block + 1
    /// (maintained by the world layer, which knows block properties).
    pub heightmap: Box<[u16; CHUNK_W as usize * CHUNK_W as usize]>,
    /// Bitmask of sections that need remeshing (set by world mutations).
    pub dirty_mask: u8,
}

impl Chunk {
    pub fn new(pos: ChunkPos) -> Self {
        Self {
            pos,
            sections: (0..SECTION_COUNT).map(|_| Section::uniform_air()).collect(),
            heightmap: Box::new([0; CHUNK_W as usize * CHUNK_W as usize]),
            dirty_mask: 0,
        }
    }

    #[inline]
    pub fn section_index(y: i32) -> usize {
        debug_assert!((0..WORLD_H).contains(&y));
        (y / SECTION_H) as usize
    }

    #[inline]
    pub fn section(&self, index: usize) -> &Section {
        &self.sections[index]
    }

    #[inline]
    pub fn section_mut(&mut self, index: usize) -> &mut Section {
        &mut self.sections[index]
    }

    #[inline]
    pub fn sections(&self) -> &[Section] {
        &self.sections
    }

    /// Get a block by local coordinates (y must be in 0..WORLD_H).
    #[inline]
    pub fn get(&self, lx: usize, y: i32, lz: usize) -> BlockId {
        if !(0..WORLD_H).contains(&y) {
            return BlockId::AIR;
        }
        self.sections[y as usize / SECTION_H as usize].get(section_index(
            lx,
            (y as usize) % SECTION_H as usize,
            lz,
        ))
    }

    /// Set a block by local coordinates. Returns true if it changed.
    #[inline]
    pub fn set(&mut self, lx: usize, y: i32, lz: usize, id: BlockId) -> bool {
        if !(0..WORLD_H).contains(&y) {
            return false;
        }
        self.sections[y as usize / SECTION_H as usize]
            .set(section_index(lx, (y as usize) % SECTION_H as usize, lz), id)
    }

    #[inline]
    pub fn sky_light(&self, lx: usize, y: i32, lz: usize) -> u8 {
        if y >= WORLD_H {
            return MAX_LIGHT;
        }
        if y < 0 {
            return 0;
        }
        self.sections[y as usize / SECTION_H as usize].sky_light(section_index(
            lx,
            (y as usize) % SECTION_H as usize,
            lz,
        ))
    }

    #[inline]
    pub fn block_light(&self, lx: usize, y: i32, lz: usize) -> u8 {
        if !(0..WORLD_H).contains(&y) {
            return 0;
        }
        self.sections[y as usize / SECTION_H as usize].block_light(section_index(
            lx,
            (y as usize) % SECTION_H as usize,
            lz,
        ))
    }

    #[inline]
    pub fn set_sky_light(&mut self, lx: usize, y: i32, lz: usize, v: u8) {
        if !(0..WORLD_H).contains(&y) {
            return;
        }
        self.sections[y as usize / SECTION_H as usize]
            .set_sky_light(section_index(lx, (y as usize) % SECTION_H as usize, lz), v);
    }

    #[inline]
    pub fn set_block_light(&mut self, lx: usize, y: i32, lz: usize, v: u8) {
        if !(0..WORLD_H).contains(&y) {
            return;
        }
        self.sections[y as usize / SECTION_H as usize]
            .set_block_light(section_index(lx, (y as usize) % SECTION_H as usize, lz), v);
    }

    /// Mark a section for remesh.
    pub fn mark_dirty(&mut self, section: usize) {
        self.dirty_mask |= 1 << section;
    }

    /// Peek at the dirty mask without clearing it.
    pub fn dirty_sections(&self) -> u8 {
        self.dirty_mask
    }

    /// Clear one section's dirty bit (after a remesh has been scheduled).
    pub fn clear_dirty(&mut self, section: usize) {
        self.dirty_mask &= !(1 << section);
    }

    /// World-space block lookup helper (chunk-relative coordinates may
    /// address out-of-range positions, which resolve to air).
    pub fn get_block_relative(&self, x: i32, y: i32, z: i32) -> BlockId {
        if !(0..CHUNK_W).contains(&x) || !(0..CHUNK_W).contains(&z) {
            return BlockId::AIR;
        }
        self.get(x as usize, y, z as usize)
    }

    /// Light lookup at an arbitrary block position relative to this chunk.
    pub fn light_relative(&self, x: i32, y: i32, z: i32) -> (u8, u8) {
        if !(0..CHUNK_W).contains(&x) || !(0..CHUNK_W).contains(&z) {
            return (MAX_LIGHT, 0);
        }
        (
            self.sky_light(x as usize, y, z as usize),
            self.block_light(x as usize, y, z as usize),
        )
    }

    /// Highest sky-blocking y + 1 for a local column.
    #[inline]
    pub fn height(&self, lx: usize, lz: usize) -> u16 {
        self.heightmap[lz * CHUNK_W as usize + lx]
    }

    /// Set the heightmap entry for a local column.
    #[inline]
    pub fn set_height(&mut self, lx: usize, lz: usize, h: u16) {
        self.heightmap[lz * CHUNK_W as usize + lx] = h;
    }

    /// Whether the whole chunk contains only air (fast check).
    pub fn is_empty(&self) -> bool {
        self.sections
            .iter()
            .all(|s| s.as_uniform() == Some(BlockId::AIR))
    }

    /// Recompute the heightmap from block data (used after generation).
    pub fn rebuild_heightmap(&mut self) {
        for lz in 0..CHUNK_W as usize {
            for lx in 0..CHUNK_W as usize {
                let mut h = 0u16;
                for y in (0..WORLD_H).rev() {
                    if blocks().get(self.get(lx, y, lz)).blocks_light() {
                        h = (y + 1) as u16;
                        break;
                    }
                }
                self.set_height(lx, lz, h);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uniform_section_stays_cheap() {
        let mut c = Chunk::new(ChunkPos::new(0, 0));
        assert_eq!(c.get(0, 5, 0), BlockId::AIR);
        // Single write of the same value: no allocation.
        assert!(!c.set(0, 5, 0, BlockId::AIR));
        assert!(c.get(0, 5, 0) == BlockId::AIR);
        // Writing stone promotes the section to dense.
        assert!(c.set(0, 5, 0, BlockId::STONE));
        assert_eq!(c.get(0, 5, 0), BlockId::STONE);
        // Same value again: no change reported.
        assert!(!c.set(0, 5, 0, BlockId::STONE));
        // Other cells in the section keep the old uniform value.
        assert_eq!(c.get(1, 5, 0), BlockId::AIR);
    }

    #[test]
    fn out_of_range_y_is_air() {
        let c = Chunk::new(ChunkPos::new(0, 0));
        assert_eq!(c.get(0, -1, 0), BlockId::AIR);
        assert_eq!(c.get(0, WORLD_H, 0), BlockId::AIR);
    }

    #[test]
    fn light_defaults() {
        let c = Chunk::new(ChunkPos::new(0, 0));
        assert_eq!(c.sky_light(3, 40, 3), MAX_LIGHT);
        assert_eq!(c.block_light(3, 40, 3), 0);
        let mut c2 = c.clone();
        c2.set_sky_light(3, 40, 3, 7);
        // Allocation only for the touched cell; neighbor keeps uniform value.
        assert_eq!(c2.sky_light(4, 40, 3), MAX_LIGHT);
        assert_eq!(c2.sky_light(3, 40, 3), 7);
    }

    #[test]
    fn dirty_mask_roundtrip() {
        let mut c = Chunk::new(ChunkPos::new(3, -2));
        c.mark_dirty(2);
        c.mark_dirty(7);
        assert_eq!(c.dirty_sections(), 0b10000100);
        c.clear_dirty(2);
        assert_eq!(c.dirty_sections(), 0b10000000);
    }

    #[test]
    fn heightmap_rebuild() {
        let mut c = Chunk::new(ChunkPos::new(0, 0));
        c.set(5, 60, 5, BlockId::STONE);
        c.set(5, 61, 5, BlockId::STONE);
        c.set(5, 40, 5, BlockId::DIRT);
        c.rebuild_heightmap();
        assert_eq!(c.height(5, 5), 62);
        // A column without blocks keeps height 0.
        assert_eq!(c.height(0, 0), 0);
    }
}
