//! Frustum culling: plane extraction (Gribb & Hartmann) and AABB tests.

use glam::{Mat4, Vec3};

/// The six view-frustum planes in world space.
#[derive(Debug, Clone, Copy)]
pub struct Frustum {
    /// Each plane: (normal, d) with `normal · p + d >= 0` inside.
    planes: [(Vec3, f32); 6],
}

impl Frustum {
    /// Extract the frustum from a view-projection matrix (wgpu depth 0..1).
    pub fn from_view_proj(view_proj: &Mat4) -> Self {
        let m = view_proj.to_cols_array();
        // Rows of the matrix.
        let row = |r: usize| (m[r], m[4 + r], m[8 + r], m[12 + r]);
        let (r0, r1, r2, r3) = (row(0), row(1), row(2), row(3));

        // For a 0..1 depth clip volume:
        // left = r3 + r0, right = r3 - r0, bottom = r3 + r1, top = r3 - r1,
        // near = r2, far = r3 - r2.
        let mut planes = [
            add(&r3, &r0),
            sub(&r3, &r0),
            add(&r3, &r1),
            sub(&r3, &r1),
            (r2.0, r2.1, r2.2, r2.3),
            sub(&r3, &r2),
        ];

        for p in &mut planes {
            let len = Vec3::new(p.0, p.1, p.2).length();
            *p = (p.0 / len, p.1 / len, p.2 / len, p.3 / len);
        }

        Self {
            planes: planes.map(|p| (Vec3::new(p.0, p.1, p.2), p.3)),
        }
    }

    /// Axis-aligned box visibility test (positive vertex trick).
    pub fn intersects_aabb(&self, min: Vec3, max: Vec3) -> bool {
        for (n, d) in &self.planes {
            // Pick the AABB corner most in the plane direction.
            let px = if n.x >= 0.0 { max.x } else { min.x };
            let py = if n.y >= 0.0 { max.y } else { min.y };
            let pz = if n.z >= 0.0 { max.z } else { min.z };
            if n.x * px + n.y * py + n.z * pz + d < 0.0 {
                return false;
            }
        }
        true
    }
}

type Plane = (f32, f32, f32, f32);

fn add(a: &Plane, b: &Plane) -> Plane {
    (a.0 + b.0, a.1 + b.1, a.2 + b.2, a.3 + b.3)
}

fn sub(a: &Plane, b: &Plane) -> Plane {
    (a.0 - b.0, a.1 - b.1, a.2 - b.2, a.3 - b.3)
}

/// wgpu-style perspective: right-handed, depth remapped to 0..1.
/// Use this instead of raw `Mat4::perspective_rh` (OpenGL -1..1 depth).
pub fn perspective_wgpu(fov_y: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
    let rh = Mat4::perspective_rh(fov_y, aspect, near, far);
    // Remap z from [-1, 1] to [0, 1].
    let remap = Mat4::from_cols_array_2d(&[
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 0.5, 0.0],
        [0.0, 0.0, 0.5, 1.0],
    ]);
    remap * rh
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn box_in_front_of_camera_is_visible() {
        let proj = perspective_wgpu(90f32.to_radians(), 1.0, 0.1, 100.0);
        let view =
            Mat4::look_at_rh(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, -1.0), Vec3::Y);
        let vp = proj * view;
        let f = Frustum::from_view_proj(&vp);
        assert!(f.intersects_aabb(Vec3::new(-1.0, -1.0, -10.0), Vec3::new(1.0, 1.0, -8.0)));
    }

    #[test]
    fn box_behind_camera_is_culled() {
        let proj = perspective_wgpu(90f32.to_radians(), 1.0, 0.1, 100.0);
        let view = Mat4::look_at_rh(Vec3::ZERO, Vec3::new(0.0, 0.0, -1.0), Vec3::Y);
        let f = Frustum::from_view_proj(&(proj * view));
        assert!(!f.intersects_aabb(Vec3::new(-1.0, -1.0, 10.0), Vec3::new(1.0, 1.0, 20.0)));
    }

    #[test]
    fn box_far_beyond_far_plane_is_culled() {
        let proj = perspective_wgpu(90f32.to_radians(), 1.0, 0.1, 50.0);
        let view = Mat4::look_at_rh(Vec3::ZERO, Vec3::new(0.0, 0.0, -1.0), Vec3::Y);
        let f = Frustum::from_view_proj(&(proj * view));
        assert!(!f.intersects_aabb(Vec3::new(-1.0, -1.0, -500.0), Vec3::new(1.0, 1.0, -100.0)));
    }

    #[test]
    fn box_to_the_side_is_culled() {
        let proj = perspective_wgpu(45f32.to_radians(), 1.0, 0.1, 100.0);
        let view = Mat4::look_at_rh(Vec3::ZERO, Vec3::new(0.0, 0.0, -1.0), Vec3::Y);
        let f = Frustum::from_view_proj(&(proj * view));
        // A 90-degree fov shows |x| <= |z|; a box far to the right at the
        // same depth is outside.
        assert!(!f.intersects_aabb(Vec3::new(60.0, -1.0, -20.0), Vec3::new(64.0, 1.0, -20.0)));
    }
}
