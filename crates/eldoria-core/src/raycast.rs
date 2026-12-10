//! Voxel-space raycasting (Amanatides & Woo DDA traversal).

use glam::Vec3;

use crate::coords::{BlockPos, Face};

/// A hit reported by [`raycast_voxels`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VoxelRayHit {
    /// The cell that was hit.
    pub pos: BlockPos,
    /// Face of the cell the ray entered through (usable as placement normal).
    pub face: Face,
    /// Distance from the ray origin to the hit point.
    pub distance: f32,
}

/// March a ray through the voxel grid, returning the first cell for which
/// `is_target` returns true. `dir` must be normalized.
pub fn raycast_voxels(
    origin: Vec3,
    dir: Vec3,
    max_dist: f32,
    is_target: impl Fn(BlockPos) -> bool,
) -> Option<VoxelRayHit> {
    debug_assert!(
        (dir.length() - 1.0).abs() < 1e-4,
        "ray direction must be normalized"
    );

    let start = BlockPos::new(
        origin.x.floor() as i32,
        origin.y.floor() as i32,
        origin.z.floor() as i32,
    );

    // The cell the ray starts in (checked first; face is arbitrary).
    if is_target(start) {
        return Some(VoxelRayHit {
            pos: start,
            face: Face::Up,
            distance: 0.0,
        });
    }

    let step = glam::IVec3::new(
        if dir.x > 0.0 { 1 } else { -1 },
        if dir.y > 0.0 { 1 } else { -1 },
        if dir.z > 0.0 { 1 } else { -1 },
    );

    // Guard zero components: t_delta becomes infinite, axis never chosen.
    let inv = Vec3::new(
        if dir.x.abs() < f32::EPSILON {
            f32::INFINITY
        } else {
            1.0 / dir.x.abs()
        },
        if dir.y.abs() < f32::EPSILON {
            f32::INFINITY
        } else {
            1.0 / dir.y.abs()
        },
        if dir.z.abs() < f32::EPSILON {
            f32::INFINITY
        } else {
            1.0 / dir.z.abs()
        },
    );

    let frac = origin - Vec3::new(origin.x.floor(), origin.y.floor(), origin.z.floor());
    let next_boundary = |f: f32, s: i32| {
        if s > 0 {
            1.0 - f
        } else {
            f
        }
    };
    // Distance to the next boundary on each axis, following the step
    // direction. A zero direction component yields +inf (axis never chosen);
    // the explicit guard avoids 0 * inf = NaN poisoning axis selection.
    let axis_t = |f: f32, inv: f32, s: i32| {
        if inv.is_infinite() {
            f32::INFINITY
        } else {
            next_boundary(f, s) * inv
        }
    };
    let mut t_max = Vec3::new(
        axis_t(frac.x, inv.x, step.x),
        axis_t(frac.y, inv.y, step.y),
        axis_t(frac.z, inv.z, step.z),
    );

    let mut cell = start;
    loop {
        // Advance to the nearest boundary.
        let (axis, t) = if t_max.x < t_max.y {
            if t_max.x < t_max.z {
                (0, t_max.x)
            } else {
                (2, t_max.z)
            }
        } else if t_max.y < t_max.z {
            (1, t_max.y)
        } else {
            (2, t_max.z)
        };

        if t > max_dist {
            return None;
        }

        match axis {
            0 => {
                cell.x += step.x;
                t_max.x += inv.x;
            }
            1 => {
                cell.y += step.y;
                t_max.y += inv.y;
            }
            _ => {
                cell.z += step.z;
                t_max.z += inv.z;
            }
        }

        let face = match axis {
            0 => {
                if step.x > 0 {
                    Face::West
                } else {
                    Face::East
                }
            }
            1 => {
                if step.y > 0 {
                    Face::Down
                } else {
                    Face::Up
                }
            }
            _ => {
                if step.z > 0 {
                    Face::North
                } else {
                    Face::South
                }
            }
        };

        if is_target(cell) {
            return Some(VoxelRayHit {
                pos: cell,
                face,
                distance: t,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn solid_at(list: &[(i32, i32, i32)]) -> impl Fn(BlockPos) -> bool + '_ {
        let set: HashSet<BlockPos> = list
            .iter()
            .map(|&(x, y, z)| BlockPos::new(x, y, z))
            .collect();
        move |p| set.contains(&p)
    }

    #[test]
    fn ray_hits_block_on_x_axis() {
        let hit = raycast_voxels(
            Vec3::new(-3.0, 10.0, 0.5),
            Vec3::new(1.0, 0.0, 0.0),
            16.0,
            solid_at(&[(5, 10, 0)]),
        )
        .expect("should hit");
        assert_eq!(hit.pos, BlockPos::new(5, 10, 0));
        assert_eq!(hit.face, Face::West); // entered through the west face
        assert!((hit.distance - 8.0).abs() < 1e-4);
    }

    #[test]
    fn ray_reports_correct_face_and_distance() {
        // Ray going down hits the top of the block below.
        let hit = raycast_voxels(
            Vec3::new(0.5, 8.3, 0.5),
            Vec3::new(0.0, -1.0, 0.0),
            10.0,
            solid_at(&[(0, 5, 0)]),
        )
        .expect("should hit");
        assert_eq!(hit.pos, BlockPos::new(0, 5, 0));
        assert_eq!(hit.face, Face::Up);
        // Enters the cell (y in 5..6) at y = 6.0.
        assert!((hit.distance - 2.3).abs() < 1e-4);
    }

    #[test]
    fn diagonal_ray_traversal() {
        let hit = raycast_voxels(
            Vec3::new(0.5, 0.5, 0.5),
            Vec3::new(1.0, 1.0, 1.0).normalize(),
            32.0,
            solid_at(&[(4, 4, 4)]),
        )
        .expect("should hit");
        assert_eq!(hit.pos, BlockPos::new(4, 4, 4));
    }

    #[test]
    fn ray_respects_max_distance() {
        let hit = raycast_voxels(
            Vec3::new(0.5, 0.5, 0.5),
            Vec3::new(1.0, 0.0, 0.0),
            4.0,
            solid_at(&[(9, 0, 0)]),
        );
        assert!(hit.is_none());
    }

    #[test]
    fn starting_inside_targetable_cell() {
        let hit = raycast_voxels(
            Vec3::new(2.5, 2.5, 2.5),
            Vec3::new(0.0, 1.0, 0.0),
            8.0,
            solid_at(&[(2, 2, 2)]),
        )
        .expect("starting cell is targetable");
        assert_eq!(hit.distance, 0.0);
    }

    #[test]
    fn negative_direction_with_fractional_origin() {
        // Origin at x=2.7 shooting -x: crosses into cell 1 at t=0.7,
        // cell 0 at t=1.7, cell -1 at t=2.7.
        let hit = raycast_voxels(
            Vec3::new(2.7, 0.5, 0.5),
            Vec3::new(-1.0, 0.0, 0.0),
            16.0,
            solid_at(&[(-1, 0, 0)]),
        )
        .expect("should hit");
        assert_eq!(hit.pos, BlockPos::new(-1, 0, 0));
        assert_eq!(hit.face, Face::East);
        assert!((hit.distance - 2.7).abs() < 1e-4);
    }
}
