//! The global uniform block shared by every shader.
//!
//! Layout must match the `Globals` struct in `common.wgsl` exactly
//! (validated by the shader manager's naga tests).

/// Global shader uniform (WGSL-friendly: all fields are vec4/mat4 rows).
#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Globals {
    pub view_proj: [[f32; 4]; 4],
    /// xyz = camera position.
    pub cam_pos: [f32; 4],
    /// xyz = normalized sun direction (towards the sun).
    pub sun_dir: [f32; 4],
    /// rgb = sun color, w = daylight intensity (0..1).
    pub sun_color: [f32; 4],
    /// rgb = fog color, w = fog start distance.
    pub fog_color: [f32; 4],
    /// x = fog end, y = time (seconds), z = underwater flag, w = day factor.
    pub fog_params: [f32; 4],
    pub cam_right: [f32; 4],
    pub cam_up: [f32; 4],
    pub cam_forward: [f32; 4],
    /// x = tan(fov/2), y = aspect, z = star visibility, w = wind strength.
    pub sky_params: [f32; 4],
    pub sky_horizon: [f32; 4],
    pub sky_zenith: [f32; 4],
    /// Light-space view-projection of the sun shadow cascade.
    pub shadow_view_proj: [[f32; 4]; 4],
    /// x = 1/shadow_map_size, y = shadow strength, z = fade start distance,
    /// w = sun elevation (for dawn/dusk effects).
    pub shadow_params: [f32; 4],
    /// x = exposure, y = saturation, z = vignette, w = cloud coverage.
    pub post_params: [f32; 4],
}

impl Globals {
    pub const WGSL_SIZE: u64 = 336;

    pub fn is_valid_size(&self) -> bool {
        std::mem::size_of::<Globals>() as u64 == Self::WGSL_SIZE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globals_size_matches_wgsl() {
        assert_eq!(std::mem::size_of::<Globals>(), 336);
        let g = Globals {
            view_proj: [[0.0; 4]; 4],
            cam_pos: [0.0; 4],
            sun_dir: [0.0; 4],
            sun_color: [0.0; 4],
            fog_color: [0.0; 4],
            fog_params: [0.0; 4],
            cam_right: [0.0; 4],
            cam_up: [0.0; 4],
            cam_forward: [0.0; 4],
            sky_params: [0.0; 4],
            sky_horizon: [0.0; 4],
            sky_zenith: [0.0; 4],
            shadow_view_proj: [[0.0; 4]; 4],
            shadow_params: [0.0; 4],
            post_params: [0.0; 4],
        };
        assert!(g.is_valid_size());
    }
}
