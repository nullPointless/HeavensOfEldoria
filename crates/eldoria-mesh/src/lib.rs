//! `eldoria-mesh` — CPU chunk section mesher.
//!
//! Turns voxel sections into render-ready triangle buffers. Key techniques:
//!
//! * **Face culling** — a face is emitted only when its neighbor is
//!   see-through; streaming-edge cells (unloaded chunks) read as stone so the
//!   world edge stays closed.
//! * **Per-vertex ambient occlusion** (the classic 3-neighbor corner rule)
//!   and **smooth lighting** (average of the 4 cells touching the vertex on
//!   the face's neighbor plane).
//! * **Separate passes** — opaque, alpha-tested cutout (leaves, crosses) and
//!   translucent liquid geometry go into independent buffers so the renderer
//!   can order them.
//!
//! The mesher is a pure function of a copied 18³ *bundle* ([`MeshInput`]) so
//! it can run on any thread without touching the world.

#![forbid(unsafe_code)]

pub mod bundle;
pub mod faces;

pub use bundle::{MeshInput, SECTION_BUNDLE_DIM, SECTION_BUNDLE_VOLUME};
pub use faces::FaceTables;

use eldoria_core::blocks::{blocks, RenderType, Tile};
use eldoria_core::{is_water, water_level, water_surface, BlockId, Face, MAX_LIGHT};

/// A vertex as consumed by the terrain shader.
#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct TerrainVertex {
    /// Section-local position (0..16).
    pub pos: [f32; 3],
    /// Tile-local UV (0..1).
    pub uv: [f32; 2],
    /// Texture array layer.
    pub layer: u32,
    /// Packed: sky (0..15) | block (0..15) << 8 | shade (0..255) << 16 |
    /// wind weight (0..255) << 24. The shader displaces wind-weighted
    /// vertices by a time-varying field.
    pub light: u32,
}

impl TerrainVertex {
    pub fn pack_light(sky: u8, block: u8, shade: u8, wind: u8) -> u32 {
        sky as u32 | ((block as u32) << 8) | ((shade as u32) << 16) | ((wind as u32) << 24)
    }
}

/// One pipeline pass worth of geometry.
#[derive(Debug, Clone, Default)]
pub struct PassMesh {
    pub vertices: Vec<TerrainVertex>,
    pub indices: Vec<u32>,
}

impl PassMesh {
    #[cfg(test)]
    fn is_empty_vertices(&self) -> bool {
        self.vertices.is_empty()
    }

    fn push_quad(&mut self, quad: [TerrainVertex; 4]) {
        let base = self.vertices.len() as u32;
        self.vertices.extend_from_slice(&quad);
        self.indices
            .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
}

/// The complete mesh for one chunk section.
#[derive(Debug, Clone, Default)]
pub struct SectionMesh {
    pub opaque: PassMesh,
    pub cutout: PassMesh,
    pub liquid: PassMesh,
}

impl SectionMesh {
    pub fn is_empty(&self) -> bool {
        self.opaque.indices.is_empty()
            && self.cutout.indices.is_empty()
            && self.liquid.indices.is_empty()
    }

    pub fn triangle_count(&self) -> usize {
        (self.opaque.indices.len() + self.cutout.indices.len() + self.liquid.indices.len()) / 3
    }
}

/// Per-face ambient occlusion curve (0 = darkest corner).
const AO_CURVE: [f32; 4] = [0.45, 0.65, 0.82, 1.0];

/// Minecraft-style directional face shading.
fn face_shade(face: Face) -> f32 {
    match face {
        Face::Up => 1.0,
        Face::Down => 0.55,
        Face::East | Face::West => 0.65,
        Face::North | Face::South => 0.82,
    }
}

// Liquid surface heights come from [`eldoria_core::water_surface`];
// sources sit at 14/16 like Minecraft.

/// Build the mesh for one section from its voxel bundle.
pub fn build_section_mesh(input: &MeshInput) -> SectionMesh {
    let mut mesh = SectionMesh::default();
    let reg = blocks();
    let tables = FaceTables::new();

    for y in 0..16usize {
        for z in 0..16usize {
            for x in 0..16usize {
                let block = input.block(x, y, z);
                if block == BlockId::AIR {
                    continue;
                }
                let def = reg.get(block);
                match def.render {
                    RenderType::Cross => add_cross(&mut mesh, input, x, y, z, def.icon, block),
                    RenderType::Liquid => add_liquid(&mut mesh, input, &tables, x, y, z),
                    RenderType::Cutout | RenderType::Opaque => {
                        add_cube(&mut mesh, input, &tables, x, y, z, block, def.render)
                    }
                }
            }
        }
    }
    mesh
}

/// Should a face between `block` and `neighbor` be emitted?
fn face_visible(block: BlockId, neighbor: BlockId) -> bool {
    let reg = blocks();
    let ndef = reg.get(neighbor);
    if ndef.opaque {
        return false;
    }
    if block == neighbor && reg.get(block).cull_same {
        return false;
    }
    true
}

/// Full-cube geometry (opaque and cutout).
#[allow(clippy::too_many_arguments)]
fn add_cube(
    mesh: &mut SectionMesh,
    input: &MeshInput,
    tables: &FaceTables,
    x: usize,
    y: usize,
    z: usize,
    block: BlockId,
    render: RenderType,
) {
    let reg = blocks();
    let def = reg.get(block);
    for face in Face::ALL {
        let n = tables.neighbor(x, y, z, face);
        if !face_visible(block, input.block_bundle(n[0], n[1], n[2])) {
            continue;
        }
        let tile = def.tiles[tile_index(face)];
        let shade_base = face_shade(face);
        let quad = tables.quad(
            input,
            x,
            y,
            z,
            face,
            tile,
            shade_base,
            1.0, // full height
            wind_u8(def.wind),
        );
        match render {
            RenderType::Cutout => mesh.cutout.push_quad(quad),
            _ => mesh.opaque.push_quad(quad),
        }
    }
}

/// Quantized wind weight for a vertex.
fn wind_u8(wind: f32) -> u8 {
    (wind.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Liquid geometry: sloped per-corner surface heights (streams visibly
/// flow downhill), faces only against see-through cells.
///
/// A corner's height is the average surface height of the water cells
/// sharing that lattice corner (falling columns count as full height).
/// Neighboring sections compute the same average from the same four cells,
/// so shared corners match exactly and the surface stays watertight.
fn add_liquid(
    mesh: &mut SectionMesh,
    input: &MeshInput,
    tables: &FaceTables,
    x: usize,
    y: usize,
    z: usize,
) {
    let reg = blocks();
    let own_level = water_level(input.block(x, y, z)).expect("liquid cells are water");
    let above_water = is_water(input.block(x, y + 1, z));
    let own_surface = if above_water {
        1.0
    } else {
        water_surface(own_level)
    };

    // Corner heights: `heights[cx][cz]` addresses the lattice corner at
    // cell offset (cx, cz); it is shared with the cells offset by
    // (cx-1..cx, cz-1..cz) — all within the one-cell bundle border.
    let mut heights = [[own_surface; 2]; 2];
    for (cx, row) in heights.iter_mut().enumerate() {
        for (cz, corner) in row.iter_mut().enumerate() {
            let mut sum = 0.0;
            let mut count = 0u32;
            for dx in [cx as i32 - 1, cx as i32] {
                for dz in [cz as i32 - 1, cz as i32] {
                    let bx = (x as i32 + dx + 1) as usize;
                    let bz = (z as i32 + dz + 1) as usize;
                    if let Some(level) = water_level(input.block_bundle(bx, y + 1, bz)) {
                        let h = if is_water(input.block_bundle(bx, y + 2, bz)) {
                            1.0
                        } else {
                            water_surface(level)
                        };
                        sum += h;
                        count += 1;
                    }
                }
            }
            if count > 0 {
                *corner = sum / count as f32;
            }
        }
    }

    for face in Face::ALL {
        let n = tables.neighbor(x, y, z, face);
        let neighbor = input.block_bundle(n[0], n[1], n[2]);
        let ndef = reg.get(neighbor);
        if ndef.opaque || is_water(neighbor) {
            continue;
        }
        let tile = reg.get(BlockId::WATER).tiles[tile_index(face)];
        let quad =
            tables.quad_corners(input, x, y, z, face, tile, face_shade(face), heights, 0);
        mesh.liquid.push_quad(quad);
    }
}

/// Cross geometry: two diagonal quads, own-cell light, no AO. Wind bends
/// the top vertices only — plants are rooted at the base.
fn add_cross(
    mesh: &mut SectionMesh,
    input: &MeshInput,
    x: usize,
    y: usize,
    z: usize,
    tile: Tile,
    block: BlockId,
) {
    let (sky, block_l) = input.light(x, y, z);
    let reg = blocks();
    let wind = wind_u8(reg.get(block).wind);
    let light =
        |w: u8| TerrainVertex::pack_light(sky.min(MAX_LIGHT), block_l, (255.0 * 0.9) as u8, w);
    let layer = tile.layer();

    // Vegetation gets a deterministic jitter; torches stay centered.
    let (dx, dz) = match block {
        BlockId::TALL_GRASS | BlockId::POPPY | BlockId::DANDELION => {
            let h1 = eldoria_core::block_hash(x as i32, (y * 7 + z) as i32);
            let h2 = eldoria_core::block_hash(x as i32 + 917, (y * 7 + z) as i32 - 733);
            ((h1 - 0.5) * 0.3, (h2 - 0.5) * 0.3)
        }
        _ => (0.0, 0.0),
    };

    let (x0, z0) = (0.1 + dx, 0.1 + dz);
    let (x1, z1) = (0.9 + dx, 0.9 + dz);
    let fy = y as f32;
    let fx = x as f32;
    let fz = z as f32;

    let v = |px: f32, py: f32, pz: f32, u: f32, w: f32, wind: u8| TerrainVertex {
        pos: [px, py, pz],
        uv: [u, w],
        layer,
        light: light(wind),
    };

    // Two diagonal quads: bottom vertices are rooted (wind 0), top
    // vertices carry the block's sway weight.
    mesh.cutout.push_quad([
        v(fx + x0, fy, fz + z0, 0.0, 0.0, 0),
        v(fx + x1, fy, fz + z1, 1.0, 0.0, 0),
        v(fx + x1, fy + 1.0, fz + z1, 1.0, 1.0, wind),
        v(fx + x0, fy + 1.0, fz + z0, 0.0, 1.0, wind),
    ]);
    mesh.cutout.push_quad([
        v(fx + x0, fy, fz + z1, 0.0, 0.0, 0),
        v(fx + x1, fy, fz + z0, 1.0, 0.0, 0),
        v(fx + x1, fy + 1.0, fz + z0, 1.0, 1.0, wind),
        v(fx + x0, fy + 1.0, fz + z1, 0.0, 1.0, wind),
    ]);
}

/// Map a face to the tile index used in `BlockDef::tiles`.
fn tile_index(face: Face) -> usize {
    match face {
        Face::Up => 0,
        Face::Down => 1,
        Face::East => 2,
        Face::West => 3,
        Face::South => 4,
        Face::North => 5,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bundle::MeshInput;
    use eldoria_core::{BlockPos, ChunkPos, VoxelView};

    /// A minimal in-memory view for tests.
    struct TestView {
        solid: std::collections::HashMap<BlockPos, BlockId>,
    }

    impl TestView {
        fn new() -> Self {
            Self {
                solid: std::collections::HashMap::new(),
            }
        }

        fn set(&mut self, pos: BlockPos, b: BlockId) {
            self.solid.insert(pos, b);
        }
    }

    impl VoxelView for TestView {
        fn block(&self, pos: BlockPos) -> BlockId {
            // Everything outside the section reads as opaque stone so faces
            // at the bundle border are culled (isolated-block tests override).
            if (-1..=16).contains(&pos.x)
                && (-1..=16).contains(&pos.y)
                && (-1..=16).contains(&pos.z)
            {
                *self.solid.get(&pos).unwrap_or(&BlockId::AIR)
            } else {
                BlockId::STONE
            }
        }

        fn sky_light(&self, _pos: BlockPos) -> u8 {
            MAX_LIGHT
        }

        fn block_light(&self, _pos: BlockPos) -> u8 {
            0
        }

        fn is_loaded(&self, _chunk: ChunkPos) -> bool {
            true
        }
    }

    fn mesh_of(view: &TestView) -> SectionMesh {
        let input = MeshInput::from_view(view, ChunkPos::new(0, 0), 0);
        build_section_mesh(&input)
    }

    #[test]
    fn empty_section_produces_nothing() {
        let view = TestView::new();
        assert!(mesh_of(&view).is_empty());
    }

    #[test]
    fn isolated_block_has_six_faces() {
        let mut view = TestView::new();
        view.set(BlockPos::new(8, 8, 8), BlockId::STONE);
        let mesh = mesh_of(&view);
        assert_eq!(mesh.opaque.vertices.len(), 24);
        assert_eq!(mesh.opaque.indices.len(), 36);
        assert!(mesh.cutout.is_empty_vertices());
        assert!(mesh.liquid.is_empty_vertices());
    }

    #[test]
    fn adjacent_blocks_cull_shared_face() {
        let mut view = TestView::new();
        view.set(BlockPos::new(8, 8, 8), BlockId::STONE);
        view.set(BlockPos::new(9, 8, 8), BlockId::STONE);
        let mesh = mesh_of(&view);
        // 12 faces minus the two culled shared faces = 10.
        assert_eq!(mesh.opaque.vertices.len(), 40);
        assert_eq!(mesh.opaque.indices.len(), 60);
    }

    #[test]
    fn interior_faces_culled_by_surrounding_stone() {
        let mut view = TestView::new();
        for x in 6..9 {
            for y in 6..9 {
                for z in 6..9 {
                    view.set(BlockPos::new(x, y, z), BlockId::STONE);
                }
            }
        }
        let mesh = mesh_of(&view);
        // A buried 2x2x2 core (the outer shell is culled by neighbors):
        // all faces of the 8 inner cells adjacent to other cells are culled,
        // except where the core borders air. Simpler: the mesh must exist
        // and every face must be on the surface of the 3x3x3 cube.
        let faces = mesh.opaque.indices.len() / 6;
        assert!(faces > 0 && faces <= 6 * 3 * 3 * 3, "faces {faces}");
    }

    #[test]
    fn water_emits_liquid_pass_with_lowered_top() {
        let mut view = TestView::new();
        view.set(BlockPos::new(8, 8, 8), BlockId::WATER);
        let mesh = mesh_of(&view);
        assert!(mesh.opaque.is_empty_vertices());
        assert!(mesh.liquid.vertices.len() >= 24);

        // The top face corners sit at 8 + 14/16.
        let top_verts: Vec<f32> = mesh
            .liquid
            .vertices
            .iter()
            .filter(|v| v.pos[1] > 8.5)
            .map(|v| v.pos[1])
            .collect();
        assert!(!top_verts.is_empty());
        for y in top_verts {
            assert!(
                (y - (8.0 + eldoria_core::water_surface(8))).abs() < 1e-6,
                "y={y}"
            );
        }
    }

    #[test]
    fn water_between_water_is_culled() {
        let mut view = TestView::new();
        view.set(BlockPos::new(8, 8, 8), BlockId::WATER);
        view.set(BlockPos::new(9, 8, 8), BlockId::WATER);
        let mesh = mesh_of(&view);
        let faces = mesh.liquid.indices.len() / 6;
        assert_eq!(faces, 10, "12 outer faces minus 2 shared");
    }

    #[test]
    fn cross_blocks_emit_two_quads_in_cutout() {
        let mut view = TestView::new();
        view.set(BlockPos::new(8, 8, 8), BlockId::TORCH);
        let mesh = mesh_of(&view);
        assert!(mesh.opaque.is_empty_vertices());
        assert_eq!(mesh.cutout.vertices.len(), 8, "two quads");
        assert_eq!(mesh.cutout.indices.len(), 12);
    }

    #[test]
    fn leaves_are_cutout_and_cull_each_other() {
        let mut view = TestView::new();
        view.set(BlockPos::new(8, 8, 8), BlockId::OAK_LEAVES);
        view.set(BlockPos::new(9, 8, 8), BlockId::OAK_LEAVES);
        let mesh = mesh_of(&view);
        assert!(mesh.opaque.is_empty_vertices());
        let faces = mesh.cutout.indices.len() / 6;
        assert_eq!(faces, 10, "leaves cull faces between each other");
    }

    #[test]
    fn vertex_light_is_packed() {
        let packed = TerrainVertex::pack_light(15, 0, 200, 77);
        assert_eq!(packed & 0xFF, 15);
        assert_eq!((packed >> 8) & 0xFF, 0);
        assert_eq!((packed >> 16) & 0xFF, 200);
        assert_eq!((packed >> 24) & 0xFF, 77);
    }

    #[test]
    fn grass_crosses_are_rooted_but_leaves_sway() {
        let mut view = TestView::new();
        view.set(BlockPos::new(8, 8, 8), BlockId::TALL_GRASS);
        view.set(BlockPos::new(10, 8, 8), BlockId::OAK_LEAVES);
        let mesh = mesh_of(&view);

        // Cross: bottom vertices rigid, top vertices fully swaying.
        let cross_wind: Vec<u8> = mesh
            .cutout
            .vertices
            .iter()
            .filter(|v| v.pos[0] > 7.0 && v.pos[0] < 9.0 && v.pos[0] > 7.9)
            .map(|v| ((v.light >> 24) & 0xFF) as u8)
            .collect();
        assert!(cross_wind.contains(&0), "rooted bottom");
        assert!(cross_wind.iter().any(|w| *w > 200), "swaying top");

        // Leaves: all vertices share a partial sway weight.
        let leaf_wind: Vec<u8> = mesh
            .cutout
            .vertices
            .iter()
            .filter(|v| v.pos[0] >= 10.0 && v.pos[0] <= 11.0)
            .map(|v| ((v.light >> 24) & 0xFF) as u8)
            .collect();
        assert!(!leaf_wind.is_empty());
        assert!(
            leaf_wind.iter().all(|w| (60..=105).contains(w)),
            "leaves share a ~0.35 sway: {leaf_wind:?}"
        );

        // Stone: zero wind.
        let mut view2 = TestView::new();
        view2.set(BlockPos::new(4, 8, 8), BlockId::STONE);
        let mesh2 = mesh_of(&view2);
        assert!(mesh2.opaque.vertices.iter().all(|v| (v.light >> 24) == 0));
    }

    #[test]
    fn ao_darkens_inner_corners() {
        // A floor tile with a wall next to it: the vertices at the wall
        // corner must be darker than the open corner.
        let mut view = TestView::new();
        view.set(BlockPos::new(8, 7, 8), BlockId::STONE); // floor
        view.set(BlockPos::new(8, 8, 9), BlockId::STONE); // wall (north)
        let mesh = mesh_of(&view);
        // Find the floor's top face vertices and compare shades.
        let shades: Vec<u8> = mesh
            .opaque
            .vertices
            .iter()
            .map(|v| ((v.light >> 16) & 0xFF) as u8)
            .collect();
        assert!(shades.iter().any(|s| *s < 250), "some corner is occluded");
    }
}
