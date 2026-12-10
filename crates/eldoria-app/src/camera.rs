//! Camera math: view-projection and the per-frame global uniform.

use eldoria_render::frustum::perspective_wgpu;
use eldoria_render::globals::Globals;
use eldoria_render::shadow;
use glam::{Mat4, Quat, Vec3};

use crate::bobbing::BobState;
use crate::daynight::SkyState;
use crate::player::Player;

/// Builds the per-frame rendering inputs.
#[derive(Debug, Clone)]
pub struct Camera {
    pub eye: Vec3,
    pub forward: Vec3,
    pub right: Vec3,
    /// Camera up after view-bob roll (the sky shader tilts with it).
    pub up: Vec3,
    pub view_proj: Mat4,
    pub near: f32,
    pub far: f32,
    fov_y: f32,
    aspect: f32,
}

impl Camera {
    /// Assemble the camera from the player state and the current bobbing.
    ///
    /// The bob offsets the eye and rolls the camera around its forward axis;
    /// the rolled basis is also exported so the sky shader tilts with it.
    #[allow(clippy::too_many_arguments)]
    pub fn from_player(
        player: &Player,
        aspect: f32,
        fov_y: f32,
        render_distance: i32,
        bob: &BobState,
    ) -> Self {
        let eye = player.eye() + bob.eye_offset;
        let forward = player.forward();

        // Orthonormal basis around the (possibly pitched) view direction.
        let right = forward.cross(Vec3::Y).normalize();
        let up = right.cross(forward).normalize();

        // Roll the camera around its forward axis.
        let roll = Quat::from_axis_angle(forward, bob.roll);
        let up_rolled = roll * up;

        let view = Mat4::look_at_rh(eye, eye + forward, up_rolled);
        let far = (render_distance as f32 * 16.0 * 1.5).clamp(200.0, 900.0);
        let proj = perspective_wgpu(fov_y.to_radians(), aspect, 0.1, far);
        Self {
            eye,
            forward,
            right,
            up: up_rolled,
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
        let up = self.up;

        // Sun shadow cascade: strength follows the sun's elevation.
        let light_vp = shadow::sun_shadow_view_proj(sky.sun_dir, self.eye);
        let strength = shadow::shadow_strength(sky.sun_dir.y);

        // Wind strength breathes slowly so gusts come and go.
        let wind = 0.62 + 0.38 * (time_seconds * 0.11).sin();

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
                wind,
            ],
            sky_horizon: [sky.horizon[0], sky.horizon[1], sky.horizon[2], 1.0],
            sky_zenith: [sky.zenith[0], sky.zenith[1], sky.zenith[2], 1.0],
            shadow_view_proj: light_vp.to_cols_array_2d(),
            shadow_params: [
                1.0 / shadow::SHADOW_MAP_SIZE as f32,
                strength,
                shadow::FADE_START,
                sky.sun_dir.y,
            ],
            post_params: [1.10, 1.14, 0.28, 0.55],
        }
    }
}
