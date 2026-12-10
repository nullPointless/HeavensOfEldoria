//! Face geometry tables: corners, UVs, neighbor lookups, per-vertex ambient
//! occlusion and smooth lighting.

use eldoria_core::{blocks, Face, Tile};

use crate::bundle::MeshInput;
use crate::{TerrainVertex, AO_CURVE};

/// One face's static geometry.
struct FaceDef {
    /// Outward normal.
    normal: [i32; 3],
    /// Cube corner coordinates (0/1) in emission order.
    corners: [[u8; 3]; 4],
    /// UVs matching the corners.
    uvs: [[f32; 2]; 4],
    /// The two tangent axes (indices into x/y/z) used for AO sampling.
    u_axis: usize,
    v_axis: usize,
}

/// Precomputed face tables (all six directions).
pub struct FaceTables {
    faces: [FaceDef; 6],
}

impl FaceTables {
    pub fn new() -> Self {
        // Order matches `face_index`: West, East, Down, Up, North, South.
        let faces = [
            // West (-x): v follows +y, u follows +z.
            FaceDef {
                normal: [-1, 0, 0],
                corners: [[0, 0, 0], [0, 1, 0], [0, 1, 1], [0, 0, 1]],
                uvs: [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]],
                u_axis: 2,
                v_axis: 1,
            },
            // East (+x).
            FaceDef {
                normal: [1, 0, 0],
                corners: [[1, 0, 1], [1, 1, 1], [1, 1, 0], [1, 0, 0]],
                uvs: [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]],
                u_axis: 2,
                v_axis: 1,
            },
            // Down (-y).
            FaceDef {
                normal: [0, -1, 0],
                corners: [[0, 0, 0], [0, 0, 1], [1, 0, 1], [1, 0, 0]],
                uvs: [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]],
                u_axis: 0,
                v_axis: 2,
            },
            // Up (+y).
            FaceDef {
                normal: [0, 1, 0],
                corners: [[0, 1, 0], [0, 1, 1], [1, 1, 1], [1, 1, 0]],
                uvs: [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]],
                u_axis: 0,
                v_axis: 2,
            },
            // North (-z).
            FaceDef {
                normal: [0, 0, -1],
                corners: [[1, 0, 0], [1, 1, 0], [0, 1, 0], [0, 0, 0]],
                uvs: [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]],
                u_axis: 0,
                v_axis: 1,
            },
            // South (+z).
            FaceDef {
                normal: [0, 0, 1],
                corners: [[0, 0, 1], [0, 1, 1], [1, 1, 1], [1, 0, 1]],
                uvs: [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]],
                u_axis: 0,
                v_axis: 1,
            },
        ];
        Self { faces }
    }

    /// Bundle coordinates of the neighbor cell in `face` direction from a
    /// section-local cell.
    #[inline]
    pub fn neighbor(&self, x: usize, y: usize, z: usize, face: Face) -> [usize; 3] {
        let def = &self.faces[face_index(face)];
        [
            (x as i32 + 1 + def.normal[0]) as usize,
            (y as i32 + 1 + def.normal[1]) as usize,
            (z as i32 + 1 + def.normal[2]) as usize,
        ]
    }

    /// Build the lit quad for one face. `height` compresses the top of the
    /// cell (used for liquid surfaces); `wind` is the quantized sway weight
    /// packed into the top byte of `light`.
    #[allow(clippy::too_many_arguments)]
    pub fn quad(
        &self,
        input: &MeshInput,
        x: usize,
        y: usize,
        z: usize,
        face: Face,
        tile: Tile,
        shade_base: f32,
        height: f32,
        wind: u8,
    ) -> [TerrainVertex; 4] {
        self.quad_corners(
            input,
            x,
            y,
            z,
            face,
            tile,
            shade_base,
            [[height, height], [height, height]],
            wind,
        )
    }

    /// Like [`quad`], but with one height per top-face lattice corner
    /// (`heights[cx][cz]`, the corner at cell offset `cx`/`cz`). Sloped
    /// liquid surfaces pass the averaged neighbor heights so streams
    /// visibly flow downhill; shared corners compute identically across
    /// section borders, keeping the surface watertight.
    #[allow(clippy::too_many_arguments)]
    pub fn quad_corners(
        &self,
        input: &MeshInput,
        x: usize,
        y: usize,
        z: usize,
        face: Face,
        tile: Tile,
        shade_base: f32,
        heights: [[f32; 2]; 2],
        wind: u8,
    ) -> [TerrainVertex; 4] {
        let def = &self.faces[face_index(face)];
        let [nx, ny, nz] = self.neighbor(x, y, z, face);
        let layer = tile.layer();
        let mut out = [TerrainVertex {
            pos: [0.0; 3],
            uv: [0.0; 2],
            layer,
            light: 0,
        }; 4];

        for (k, corner) in def.corners.iter().enumerate() {
            // Vertex position, with the top optionally compressed.
            let mut pos = [
                x as f32 + corner[0] as f32,
                y as f32 + corner[1] as f32,
                z as f32 + corner[2] as f32,
            ];
            if corner[1] == 1 {
                pos[1] = y as f32 + heights[corner[0] as usize][corner[2] as usize];
            }

            // AO + smooth light samples on the neighbor plane.
            let su = corner[def.u_axis] as i32 * 2 - 1;
            let sv = corner[def.v_axis] as i32 * 2 - 1;
            let (s1, s2, dg) = sample_offsets(def.u_axis, def.v_axis, su, sv);

            let c1 = [nx as i32 + s1[0], ny as i32 + s1[1], nz as i32 + s1[2]];
            let c2 = [nx as i32 + s2[0], ny as i32 + s2[1], nz as i32 + s2[2]];
            let c3 = [nx as i32 + dg[0], ny as i32 + dg[1], nz as i32 + dg[2]];

            let o1 = opaque_at(input, c1);
            let o2 = opaque_at(input, c2);
            let o3 = opaque_at(input, c3);

            let ao = if o1 && o2 {
                0
            } else {
                3 - (o1 as u8 + o2 as u8 + o3 as u8)
            };

            // Smooth light: average of non-opaque sample cells; fall back to
            // the face neighbor when everything is occluded.
            let center = light_at(input, nx as i32, ny as i32, nz as i32);
            let (sky, block_l, count) = sample_light(input, c1, c2, c3, center);

            let shade = (AO_CURVE[ao as usize] * shade_base * 255.0).round() as u8;
            out[k] = TerrainVertex {
                pos,
                uv: def.uvs[k],
                layer,
                light: TerrainVertex::pack_light(
                    ((sky / count).min(15)) as u8,
                    ((block_l / count).min(15)) as u8,
                    shade,
                    wind,
                ),
            };
        }
        out
    }
}

impl Default for FaceTables {
    fn default() -> Self {
        Self::new()
    }
}

#[inline]
fn face_index(face: Face) -> usize {
    match face {
        Face::West => 0,
        Face::East => 1,
        Face::Down => 2,
        Face::Up => 3,
        Face::North => 4,
        Face::South => 5,
    }
}

/// Axis offsets for the AO samples around a corner.
#[inline]
fn sample_offsets(
    u_axis: usize,
    v_axis: usize,
    su: i32,
    sv: i32,
) -> ([i32; 3], [i32; 3], [i32; 3]) {
    let mut s1 = [0i32; 3];
    let mut s2 = [0i32; 3];
    let mut dg = [0i32; 3];
    s1[u_axis] = su;
    s2[v_axis] = sv;
    dg[u_axis] = su;
    dg[v_axis] = sv;
    (s1, s2, dg)
}

#[inline]
fn opaque_at(input: &MeshInput, bundle_pos: [i32; 3]) -> bool {
    if bundle_pos[0] < 0
        || bundle_pos[1] < 0
        || bundle_pos[2] < 0
        || bundle_pos[0] >= 18
        || bundle_pos[1] >= 18
        || bundle_pos[2] >= 18
    {
        return false;
    }
    blocks()
        .get(input.block_bundle(
            bundle_pos[0] as usize,
            bundle_pos[1] as usize,
            bundle_pos[2] as usize,
        ))
        .opaque
}

#[inline]
fn light_at(input: &MeshInput, bx: i32, by: i32, bz: i32) -> (u32, u32) {
    let (s, b) = input.light_bundle(bx as usize, by as usize, bz as usize);
    (s as u32, b as u32)
}

/// Average the light of the corner cells, ignoring opaque ones.
#[inline]
fn sample_light(
    input: &MeshInput,
    c1: [i32; 3],
    c2: [i32; 3],
    c3: [i32; 3],
    center: (u32, u32),
) -> (u32, u32, u32) {
    let mut sky = center.0;
    let mut block_l = center.1;
    let mut count = 1u32;
    for c in [c1, c2, c3] {
        if !opaque_at(input, c) {
            let (s, b) = light_at(input, c[0], c[1], c[2]);
            sky += s;
            block_l += b;
            count += 1;
        }
    }
    (sky, block_l, count)
}
