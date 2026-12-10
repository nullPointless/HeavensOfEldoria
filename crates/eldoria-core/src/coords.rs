//! World geometry constants and coordinate types.
//!
//! The world is an infinite XZ plane of 16×[`SECTION_H`]×16 columns split
//! into vertical [`SECTION_COUNT`] sections (chunks own a full column).
//! Y grows upward; y=0 is the bottom of the world.

/// Horizontal size of a chunk in blocks.
pub const CHUNK_W: i32 = 16;
/// Vertical size of a single chunk section in blocks.
pub const SECTION_H: i32 = 16;
/// Number of sections stacked in one chunk column.
pub const SECTION_COUNT: usize = 8;
/// Total world height in blocks.
pub const WORLD_H: i32 = (SECTION_COUNT as i32) * SECTION_H;
/// Number of blocks in one section (16³).
pub const SECTION_VOLUME: usize =
    (CHUNK_W as usize) * (SECTION_H as usize) * (CHUNK_W as usize);
/// Maximum light level (Minecraft-style 0..=15).
pub const MAX_LIGHT: u8 = 15;

/// Chunk column coordinates (16×[`WORLD_H`]×16 region).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct ChunkPos {
    pub x: i32,
    pub z: i32,
}

impl ChunkPos {
    pub const fn new(x: i32, z: i32) -> Self {
        Self { x, z }
    }

    /// Squared chunk-space distance used for streaming priorities.
    pub fn distance_squared(self, other: ChunkPos) -> i64 {
        let dx = (self.x - other.x) as i64;
        let dz = (self.z - other.z) as i64;
        dx * dx + dz * dz
    }

    /// The four horizontally adjacent chunk columns.
    pub const NEIGHBORS: [ChunkPos; 4] = [
        ChunkPos::new(1, 0),
        ChunkPos::new(-1, 0),
        ChunkPos::new(0, 1),
        ChunkPos::new(0, -1),
    ];
}

/// A block position in world space.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct BlockPos {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl BlockPos {
    pub const fn new(x: i32, y: i32, z: i32) -> Self {
        Self { x, y, z }
    }

    /// Chunk column containing this position.
    pub fn chunk(self) -> ChunkPos {
        ChunkPos::new(self.x.div_euclid(CHUNK_W), self.z.div_euclid(CHUNK_W))
    }

    /// In-chunk horizontal coordinates (0..16).
    pub fn local_xz(self) -> (usize, usize) {
        (
            self.x.rem_euclid(CHUNK_W) as usize,
            self.z.rem_euclid(CHUNK_W) as usize,
        )
    }

    pub fn offset(self, d: glam::IVec3) -> Self {
        Self::new(self.x + d.x, self.y + d.y, self.z + d.z)
    }

    /// Index of this position inside its section (0..4096).
    pub fn section_index(self) -> usize {
        let (lx, lz) = self.local_xz();
        let ly = (self.y.rem_euclid(SECTION_H)) as usize;
        (ly * CHUNK_W as usize + lz) * CHUNK_W as usize + lx
    }
}

impl From<glam::IVec3> for BlockPos {
    fn from(v: glam::IVec3) -> Self {
        Self::new(v.x, v.y, v.z)
    }
}

/// Index of a local position inside a section: `(y * 16 + z) * 16 + x`.
#[inline]
pub const fn section_index(lx: usize, ly: usize, lz: usize) -> usize {
    (ly * CHUNK_W as usize + lz) * CHUNK_W as usize + lx
}

/// One of the six axis-aligned face directions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Face {
    East,
    West,
    Up,
    Down,
    South,
    North,
}

impl Face {
    pub const ALL: [Face; 6] = [
        Face::East,
        Face::West,
        Face::Up,
        Face::Down,
        Face::South,
        Face::North,
    ];

    /// Outward unit normal.
    pub const fn normal(self) -> glam::IVec3 {
        match self {
            Face::East => glam::IVec3::new(1, 0, 0),
            Face::West => glam::IVec3::new(-1, 0, 0),
            Face::Up => glam::IVec3::new(0, 1, 0),
            Face::Down => glam::IVec3::new(0, -1, 0),
            Face::South => glam::IVec3::new(0, 0, 1),
            Face::North => glam::IVec3::new(0, 0, -1),
        }
    }

    /// The face on the opposite side of a block.
    pub const fn opposite(self) -> Face {
        match self {
            Face::East => Face::West,
            Face::West => Face::East,
            Face::Up => Face::Down,
            Face::Down => Face::Up,
            Face::South => Face::North,
            Face::North => Face::South,
        }
    }
}

/// Deterministic per-position hash in [0, 1) used for decorative variation
/// (vegetation jitter, block tinting). No seed: purely ornamental.
pub fn block_hash(x: i32, z: i32) -> f32 {
    let mut h = (x as u32 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (z as u32 as u64).rotate_left(32);
    h = h.wrapping_add(0x632B_E599_3D0F_9AC5);
    h ^= h >> 29;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^= h >> 32;
    (h >> 40) as f32 / (1u64 << 24) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunk_wraparound() {
        assert_eq!(BlockPos::new(-1, 0, 0).chunk(), ChunkPos::new(-1, 0));
        assert_eq!(BlockPos::new(-16, 0, 0).chunk(), ChunkPos::new(-1, 0));
        assert_eq!(BlockPos::new(-17, 0, 0).chunk(), ChunkPos::new(-2, 0));
        assert_eq!(BlockPos::new(15, 0, 15).chunk(), ChunkPos::new(0, 0));
        assert_eq!(BlockPos::new(16, 0, 16).chunk(), ChunkPos::new(1, 1));
    }

    #[test]
    fn local_coords() {
        let p = BlockPos::new(-1, 40, 33);
        assert_eq!(p.local_xz(), (15, 1));
        assert_eq!(p.section_index(), section_index(15, 8, 1));
    }

    #[test]
    fn world_height_is_section_multiple() {
        assert_eq!(WORLD_H as usize, SECTION_COUNT * SECTION_H as usize);
    }
}
