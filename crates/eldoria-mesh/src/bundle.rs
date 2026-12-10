//! The 18³ voxel bundle a section is meshed from.
//!
//! A bundle is a *snapshot* copied on the calling thread (usually the game
//! thread) and then meshed on a worker, so workers never touch live world
//! data. Cells outside loaded chunks are filled with stone so the streaming
//! edge renders closed; cells below the world read as stone, above the
//! world as air.

use eldoria_core::{BlockId, BlockPos, ChunkPos, VoxelView, WORLD_H};

/// Bundle width per axis (section 16 + 1-cell apron on both sides).
pub const SECTION_BUNDLE_DIM: usize = 18;
/// Cells in a bundle.
pub const SECTION_BUNDLE_VOLUME: usize =
    SECTION_BUNDLE_DIM * SECTION_BUNDLE_DIM * SECTION_BUNDLE_DIM;

#[inline]
fn bundle_index(bx: usize, by: usize, bz: usize) -> usize {
    (by * SECTION_BUNDLE_DIM + bz) * SECTION_BUNDLE_DIM + bx
}

/// Copied voxel data for one section plus its 1-block apron.
#[derive(Debug, Clone)]
pub struct MeshInput {
    blocks: Vec<BlockId>,
    sky: Vec<u8>,
    block_light: Vec<u8>,
}

impl MeshInput {
    /// Copy the bundle around section `section` of chunk `chunk` from `view`.
    pub fn from_view(view: &dyn VoxelView, chunk: ChunkPos, section: usize) -> Self {
        let base_x = chunk.x * 16 - 1;
        let base_y = section as i32 * 16 - 1;
        let base_z = chunk.z * 16 - 1;

        let mut blocks = vec![BlockId::AIR; SECTION_BUNDLE_VOLUME];
        let mut sky = vec![0u8; SECTION_BUNDLE_VOLUME];
        let mut block_light = vec![0u8; SECTION_BUNDLE_VOLUME];

        for dy in 0..SECTION_BUNDLE_DIM as i32 {
            let wy = base_y + dy;
            for dz in 0..SECTION_BUNDLE_DIM as i32 {
                let wz = base_z + dz;
                for dx in 0..SECTION_BUNDLE_DIM as i32 {
                    let wx = base_x + dx;
                    let i = bundle_index(dx as usize, dy as usize, dz as usize);

                    if wy < 0 {
                        // Below the world: closed.
                        blocks[i] = BlockId::STONE;
                        continue;
                    }
                    if wy >= WORLD_H {
                        // Above the world: open sky.
                        blocks[i] = BlockId::AIR;
                        sky[i] = 15;
                        continue;
                    }

                    let pos = BlockPos::new(wx, wy, wz);
                    let b = view.block(pos);
                    if b == BlockId::AIR && !view.is_loaded(pos.chunk()) {
                        // Streaming edge: treat as closed.
                        blocks[i] = BlockId::STONE;
                    } else {
                        blocks[i] = b;
                        sky[i] = view.sky_light(pos);
                        block_light[i] = view.block_light(pos);
                    }
                }
            }
        }

        Self {
            blocks,
            sky,
            block_light,
        }
    }

    /// Block at section-local coordinates (0..16).
    #[inline]
    pub fn block(&self, x: usize, y: usize, z: usize) -> BlockId {
        self.blocks[bundle_index(x + 1, y + 1, z + 1)]
    }

    /// Sky and block light at section-local coordinates (0..16).
    #[inline]
    pub fn light(&self, x: usize, y: usize, z: usize) -> (u8, u8) {
        self.light_bundle(x + 1, y + 1, z + 1)
    }

    /// Block at bundle coordinates (0..18, apron included).
    #[inline]
    pub fn block_bundle(&self, bx: usize, by: usize, bz: usize) -> BlockId {
        self.blocks[bundle_index(bx, by, bz)]
    }

    /// Light at bundle coordinates (0..18, apron included).
    #[inline]
    pub fn light_bundle(&self, bx: usize, by: usize, bz: usize) -> (u8, u8) {
        let i = bundle_index(bx, by, bz);
        (self.sky[i], self.block_light[i])
    }
}
