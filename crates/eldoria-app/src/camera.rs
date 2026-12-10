//! Camera math: view-projection and the per-frame global uniform.

use eldoria_render::frustum::perspective_wgpu;
use eldoria_render::globals::Globals;
use glam::{Mat4, Vec3};

use crate::daynight::SkyState;
use crate::player::Player;

/// Builds the per-frame rendering inputs.
#[derive(Debug, Clone)]
pub struct Camera {
    pub eye: Vec3,
    pub forward: Vec3,
    pub right: Vec3,
    pub view_proj: Mat4,
    pub near: f32,
    pub far: f32,
    fov_y: f32,
    aspect: f32,
}

impl Camera {
    pub fn from_player(player: &Player, aspect: f32, fov_y: f32, render_distance: i32) -> Self {
        let eye = player.eye();
        let forward = player.forward();
        let view = Mat4::look_at_rh(eye, eye + forward, Vec3::Y);
        let far = (render_distance as f32 * 16.0 * 1.5).clamp(200.0, 900.0);
        let proj = perspective_wgpu(fov_y.to_radians(), aspect, 0.1, far);
        Self {
            eye,
            forward,
            right: player.right(),
            view_proj: proj * view,
            near: 0.1,
            far,
            fov_y,
            aspect,
        }
    }

    /// Assemble the global uniform block.
    #[allow(clippy::too_many_arguments)]
    pub fn globals(
        &self,
        sky: &SkyState,
        time_seconds: f32,
        underwater: bool,
        star_visibility: f32,
    ) -> Globals {
        let fog_start = if underwater { 0.0 } else { self.far * 0.55 };
        let fog_end = if underwater { 14.0 } else { self.far * 0.98 };
        let fog_color = if underwater {
            [0.05, 0.18, 0.35]
        } else {
            sky.fog
        };
        let up = self.forward.cross(self.right).normalize() * -1.0;

        Globals {
            view_proj: self.view_proj.to_cols_array_2d(),
            cam_pos: [self.eye.x, self.eye.y, self.eye.z, 0.0],
            sun_dir: [sky.sun_dir.x, sky.sun_dir.y, sky.sun_dir.z, 0.0],
            sun_color: [
                sky.sun_color[0],
                sky.sun_color[1],
                sky.sun_color[2],
                sky.daylight,
            ],
            fog_color: [fog_color[0], fog_color[1], fog_color[2], fog_start],
            fog_params: [
                fog_end,
                time_seconds,
                underwater as u32 as f32,
                sky.daylight,
            ],
            cam_right: [self.right.x, self.right.y, self.right.z, 0.0],
            cam_up: [up.x, up.y, up.z, 0.0],
            cam_forward: [self.forward.x, self.forward.y, self.forward.z, 0.0],
            sky_params: [
                (self.fov_y.to_radians() * 0.5).tan(),
                self.aspect,
                star_visibility,
                0.0,
            ],
            sky_horizon: [sky.horizon[0], sky.horizon[1], sky.horizon[2], 1.0],
            sky_zenith: [sky.zenith[0], sky.zenith[1], sky.zenith[2], 1.0],
        }
    }
}
