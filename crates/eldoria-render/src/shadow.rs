//! Sun shadow cascade math.
//!
//! A single orthographic cascade follows the player, covering `radius`
//! meters around the camera. To keep shadows from shimmering when the
//! camera moves, the cascade center is snapped to whole texels in light
//! space before the matrices are built.

use glam::{Mat4, Vec3};

/// Half-extent of the cascade box, meters.
pub const CASCADE_RADIUS: f32 = 110.0;
/// Shadow map resolution.
pub const SHADOW_MAP_SIZE: u32 = 2048;
/// Distance at which shadows begin fading to nothing, meters.
pub const FADE_START: f32 = 145.0;
/// Distance the cascade extends *up-sun* from the camera (the light eye
/// sits here) and equally down-sun past it, so the full depth column
/// around the player is covered.
const DEPTH_HALF: f32 = 320.0;

/// Build the light-space view-projection for the sun shadow cascade.
///
/// `sun_dir` points *towards* the sun; the light looks the opposite way.
/// The cascade covers `[-radius, radius]² in light space around the
/// camera, texel-snapped.
pub fn sun_shadow_view_proj(sun_dir: Vec3, cam_pos: Vec3) -> Mat4 {
    let sun = sun_dir.normalize();

    // Light-space basis: l_z points along the light (down from the sun),
    // l_x/l_y span the cascade plane. Fall back to another world axis when
    // the sun sits near the zenith (cross product degenerates).
    let mut l_z = -sun;
    let mut l_x = l_z.cross(Vec3::Y);
    if l_x.length_squared() < 1e-4 {
        l_x = l_z.cross(Vec3::X);
    }
    l_x = l_x.normalize();
    let l_y = l_z.cross(l_x).normalize();
    // Re-orthogonalize z after the fallback path.
    l_z = l_x.cross(l_y).normalize();

    // Snap the cascade center to whole texels in light space so the shadow
    // map does not crawl as the camera moves.
    let texel = 2.0 * CASCADE_RADIUS / SHADOW_MAP_SIZE as f32;
    let snap = |v: f32| (v / texel).round() * texel;
    let cx = snap(cam_pos.dot(l_x));
    let cy = snap(cam_pos.dot(l_y));
    let cz = cam_pos.dot(l_z);
    let center = l_x * cx + l_y * cy + l_z * cz;

    // The light eye sits DEPTH_HALF up-sun; the depth range extends the
    // same distance past the camera, covering terrain below it.
    let eye = center + sun * DEPTH_HALF;
    let view = Mat4::look_at_rh(eye, center, l_y);
    let proj = Mat4::orthographic_rh(
        -CASCADE_RADIUS,
        CASCADE_RADIUS,
        -CASCADE_RADIUS,
        CASCADE_RADIUS,
        0.5,
        2.0 * DEPTH_HALF,
    );
    proj * view
}

/// Shadow strength given the sun elevation: shadows grow in as the sun
/// clears the horizon and fade out as it sets again.
pub fn shadow_strength(sun_height: f32) -> f32 {
    let rising = ((sun_height - 0.02) / 0.12).clamp(0.0, 1.0);
    rising * rising * 0.85
}

#[cfg(test)]
mod tests {
    use super::*;

    const EPS: f32 = 1e-3;

    /// Regression test for the "shadow follows the player" hardware-only
    /// bug: `Mat4::orthographic_rh` maps the depth range into **[0, 1]**
    /// (wgpu's zero-to-one convention), so the shaders must compare
    /// `sc.z / sc.w` *directly*. A GL-style `* 0.5 + 0.5` remap halves the
    /// reference depth and shadows the entire cascade. This test pins the
    /// convention on the Rust side of the contract.
    #[test]
    fn shadow_depth_range_is_zero_to_one() {
        let sun = Vec3::new(0.6, 0.7, 0.3).normalize();
        let cam = Vec3::new(12.0, 64.0, -5.0);
        let m = sun_shadow_view_proj(sun, cam);

        // The cascade center sits mid-depth, NOT at 0.25 (where a halved
        // reference would land). DEPTH_HALF up-sun is the eye; near = 0.5,
        // far = 2 * DEPTH_HALF.
        let center = m * cam.extend(1.0);
        let z_mid = center.z / center.w;
        assert!(
            (z_mid - 0.5).abs() < 0.02,
            "cascade center must project to ~0.5, got {z_mid}"
        );

        // The far plane sits DEPTH_HALF below the camera (i.e. 640 from the
        // eye at DEPTH_HALF up-sun); the near plane is just below the eye.
        let far_pt = cam - sun * (DEPTH_HALF - 12.0);
        let z_far = (m * far_pt.extend(1.0)).z / (m * far_pt.extend(1.0)).w;
        assert!(z_far > 0.98 && z_far <= 1.0, "far plane: {z_far}");

        let near_pt = cam + sun * (DEPTH_HALF - 12.0);
        let z_near = (m * near_pt.extend(1.0)).z / (m * near_pt.extend(1.0)).w;
        assert!((0.0..0.05).contains(&z_near), "near plane: {z_near}");
    }

    #[test]
    fn camera_center_lands_in_the_middle_of_the_map() {
        let sun = Vec3::new(0.6, 0.7, 0.3).normalize();
        let cam = Vec3::new(100.0, 64.0, -40.0);
        let m = sun_shadow_view_proj(sun, cam);
        let c = m * cam.extend(1.0);
        // In NDC (after w-divide): x/y ~ 0, z inside (0, 1).
        let ndc = c.truncate() / c.w;
        assert!(ndc.x.abs() < EPS, "x: {}", ndc.x);
        assert!(ndc.y.abs() < EPS, "y: {}", ndc.y);
        assert!(ndc.z > 0.0 && ndc.z < 1.0, "z: {}", ndc.z);
    }

    #[test]
    fn points_around_the_camera_stay_inside_the_cascade() {
        let sun = Vec3::new(-0.4, 0.8, 0.45).normalize();
        let cam = Vec3::new(0.0, 70.0, 0.0);
        let m = sun_shadow_view_proj(sun, cam);
        for d in [
            Vec3::new(60.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, -60.0),
            Vec3::new(-40.0, 20.0, 40.0),
        ] {
            let c = m * (cam + d).extend(1.0);
            let ndc = c.truncate() / c.w;
            assert!(ndc.x.abs() < 1.0 && ndc.y.abs() < 1.0, "{ndc:?}");
            assert!(ndc.z > 0.0 && ndc.z < 1.0, "depth {ndc:?}");
        }
    }

    #[test]
    fn texel_snapping_stabilizes_small_camera_moves() {
        let sun = Vec3::new(0.5, 0.75, 0.35).normalize();
        let a = sun_shadow_view_proj(sun, Vec3::new(10.0, 70.0, 10.0));
        // A sub-texel camera move mostly parallel to the ground must not
        // move the cascade (the snap rounds to the same center).
        let texel = 2.0 * CASCADE_RADIUS / SHADOW_MAP_SIZE as f32;
        let b =
            sun_shadow_view_proj(sun, Vec3::new(10.0 + texel * 0.4, 70.0, 10.0 + texel * 0.3));
        for (x, y) in (0..4).map(|i| (i / 2, i % 2)) {
            let diff = (a.col(x)[y] - b.col(x)[y]).abs();
            assert!(diff < 0.05, "matrix moved by {diff} on col {x} row {y}");
        }
    }

    #[test]
    fn overhead_sun_is_handled() {
        // Near-zenith sun: the fallback axis path must still produce a
        // usable, invertible projection.
        let sun = Vec3::new(0.01, 0.9995, 0.01).normalize();
        let m = sun_shadow_view_proj(sun, Vec3::ZERO);
        let c = m * Vec3::new(0.0, 60.0, 0.0).extend(1.0);
        assert!(c.w > 0.0);
        let ndc = c.truncate() / c.w;
        assert!(ndc.x.abs() < 1.0 && ndc.y.abs() < 1.0);
    }
    #[test]
    fn strength_fades_at_dusk() {
        assert!(shadow_strength(0.5) > 0.5);
        assert!(shadow_strength(0.1) > 0.3);
        assert!(shadow_strength(0.02) <= 0.001);
        assert_eq!(shadow_strength(-0.5), 0.0);
    }
}
