//! Swept AABB collision against the voxel grid.
//!
//! Movement is resolved axis-by-axis (X, then Y, then Z). For each axis the
//! full swept region between the current and target box is scanned, so
//! fast-moving bodies cannot tunnel through thin geometry. Clamping against
//! the nearest obstructing cell face gives natural wall-sliding for free.

use glam::Vec3;

use crate::coords::BlockPos;

/// An axis-aligned bounding box. `min` is inclusive, `max` exclusive.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aabb {
    pub min: Vec3,
    pub max: Vec3,
}

impl Aabb {
    pub fn from_min_size(min: Vec3, size: Vec3) -> Self {
        Self {
            min,
            max: min + size,
        }
    }

    /// Player-style box centered on (x, z), with `feet_y` as its bottom.
    pub fn centered_xz(x: f32, feet_y: f32, z: f32, width: f32, height: f32) -> Self {
        let half = width / 2.0;
        Self::from_min_size(
            Vec3::new(x - half, feet_y, z - half),
            Vec3::new(width, height, width),
        )
    }

    pub fn offset(self, delta: Vec3) -> Self {
        Self {
            min: self.min + delta,
            max: self.max + delta,
        }
    }

    pub fn intersects(&self, other: &Aabb) -> bool {
        self.min.x < other.max.x
            && self.max.x > other.min.x
            && self.min.y < other.max.y
            && self.max.y > other.min.y
            && self.min.z < other.max.z
            && self.max.z > other.min.z
    }
}

/// Result of one swept move.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MoveOutcome {
    /// The movement actually applied (axis-clamped).
    pub movement: Vec3,
    /// True if downward motion was blocked (i.e. the body landed).
    pub landed: bool,
    /// True if the box overlaps a liquid cell after the move.
    pub in_liquid: bool,
}

/// Tiny separation epsilon so boxes never mathematically touch a boundary.
const EPS: f32 = 1e-4;

/// Move `aabb` by `delta` through a world where solidity is given by
/// `is_solid` and liquidity by `is_liquid`.
pub fn sweep_voxels(
    is_solid: impl Fn(BlockPos) -> bool,
    is_liquid: impl Fn(BlockPos) -> bool,
    aabb: &Aabb,
    delta: Vec3,
) -> MoveOutcome {
    let mut movement = Vec3::ZERO;

    movement.x = sweep_axis(&is_solid, aabb, delta.x, Axis::X);
    let after_x = aabb.offset(Vec3::new(movement.x, 0.0, 0.0));

    movement.y = sweep_axis(&is_solid, &after_x, delta.y, Axis::Y);
    let landed = delta.y < 0.0 && movement.y > delta.y + 1e-9;
    let after_y = after_x.offset(Vec3::new(0.0, movement.y, 0.0));

    movement.z = sweep_axis(&is_solid, &after_y, delta.z, Axis::Z);

    let final_box = aabb.offset(movement);
    let in_liquid = box_overlaps(&is_liquid, &final_box);

    MoveOutcome {
        movement,
        landed,
        in_liquid,
    }
}

#[derive(Clone, Copy)]
enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    fn bounds(self, b: &Aabb) -> (f32, f32) {
        match self {
            Axis::X => (b.min.x, b.max.x),
            Axis::Y => (b.min.y, b.max.y),
            Axis::Z => (b.min.z, b.max.z),
        }
    }
}

/// Clamp a single-axis movement against solid cells in the swept region.
fn sweep_axis(is_solid: &impl Fn(BlockPos) -> bool, cur: &Aabb, delta: f32, axis: Axis) -> f32 {
    if delta == 0.0 {
        return 0.0;
    }

    // Swept region: current box extended along the movement axis.
    let (lo, hi) = {
        let (a0, a1) = axis.bounds(cur);
        let (s0, s1) = if delta > 0.0 {
            (a0, a1 + delta)
        } else {
            (a0 + delta, a1)
        };
        let mut lo = cur.min;
        let mut hi = cur.max;
        match axis {
            Axis::X => {
                lo.x = lo.x.min(s0);
                hi.x = hi.x.max(s1);
            }
            Axis::Y => {
                lo.y = lo.y.min(s0);
                hi.y = hi.y.max(s1);
            }
            Axis::Z => {
                lo.z = lo.z.min(s0);
                hi.z = hi.z.max(s1);
            }
        }
        (lo, hi)
    };

    let (cur_lo, cur_hi) = axis.bounds(cur);
    let x0 = lo.x.floor() as i32;
    let x1 = (hi.x - f32::EPSILON).floor() as i32;
    let y0 = lo.y.floor() as i32;
    let y1 = (hi.y - f32::EPSILON).floor() as i32;
    let z0 = lo.z.floor() as i32;
    let z1 = (hi.z - f32::EPSILON).floor() as i32;

    let mut movement = delta;
    for y in y0..=y1 {
        for z in z0..=z1 {
            for x in x0..=x1 {
                if !is_solid(BlockPos::new(x, y, z)) {
                    continue;
                }
                let (cell_lo, cell_hi) = match axis {
                    Axis::X => (x as f32, x as f32 + 1.0),
                    Axis::Y => (y as f32, y as f32 + 1.0),
                    Axis::Z => (z as f32, z as f32 + 1.0),
                };
                if delta > 0.0 {
                    // Cell face ahead of the box's positive face blocks us.
                    let face = cell_lo - cur_hi;
                    if face >= 0.0 {
                        movement = movement.min(face - EPS);
                    }
                } else {
                    let face = cell_hi - cur_lo;
                    if face <= 0.0 {
                        movement = movement.max(face + EPS);
                    }
                }
            }
        }
    }
    movement
}

fn box_overlaps(is_liquid: &impl Fn(BlockPos) -> bool, box_aabb: &Aabb) -> bool {
    let min = box_aabb.min;
    let max = box_aabb.max;
    let x0 = min.x.floor() as i32;
    let x1 = (max.x - f32::EPSILON).floor() as i32;
    let y0 = min.y.floor() as i32;
    let y1 = (max.y - f32::EPSILON).floor() as i32;
    let z0 = min.z.floor() as i32;
    let z1 = (max.z - f32::EPSILON).floor() as i32;
    for y in y0..=y1 {
        for z in z0..=z1 {
            for x in x0..=x1 {
                if is_liquid(BlockPos::new(x, y, z)) {
                    return true;
                }
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn world(solids: &[(i32, i32, i32)]) -> impl Fn(BlockPos) -> bool + '_ {
        let set: HashSet<BlockPos> = solids
            .iter()
            .map(|&(x, y, z)| BlockPos::new(x, y, z))
            .collect();
        move |p| set.contains(&p)
    }

    const NEVER: fn(BlockPos) -> bool = |_| false;

    #[test]
    fn free_fall_lands_on_ground() {
        let player = Aabb::centered_xz(0.0, 10.0, 0.0, 0.6, 1.8);
        let outcome = sweep_voxels(
            world(&[(0, 5, 0)]),
            NEVER,
            &player,
            Vec3::new(0.0, -10.0, 0.0),
        );
        assert!(outcome.landed);
        // Feet start at y=10, ground top is y=6: move down ~4 units.
        assert!(
            (outcome.movement.y + 4.0).abs() < 1e-3,
            "y movement {}",
            outcome.movement.y
        );
        assert_eq!(outcome.movement.x, 0.0);
    }

    #[test]
    fn fast_fall_does_not_tunnel() {
        // A single floor block with a huge downward velocity.
        let player = Aabb::centered_xz(0.0, 100.0, 0.0, 0.6, 1.8);
        let outcome = sweep_voxels(
            world(&[(0, 50, 0)]),
            NEVER,
            &player,
            Vec3::new(0.0, -500.0, 0.0),
        );
        assert!(outcome.landed);
        // Feet at 100, floor top at 51.
        assert!(
            (outcome.movement.y + 49.0).abs() < 1e-3,
            "{}",
            outcome.movement.y
        );
    }

    #[test]
    fn wall_blocks_x_movement() {
        let player = Aabb::centered_xz(0.0, 0.0, 0.0, 0.6, 1.8);
        // Wall at x=1.
        let outcome = sweep_voxels(
            world(&[(1, 0, 0)]),
            NEVER,
            &player,
            Vec3::new(5.0, 0.0, 0.0),
        );
        // Player half-width 0.3 -> stops with face at x=1, movement ~0.7.
        assert!(
            (outcome.movement.x - 0.7).abs() < 1e-3,
            "{}",
            outcome.movement.x
        );
    }

    #[test]
    fn no_collision_moves_freely() {
        let player = Aabb::centered_xz(0.0, 0.0, 0.0, 0.6, 1.8);
        let outcome = sweep_voxels(world(&[]), NEVER, &player, Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(outcome.movement, Vec3::new(1.0, 2.0, 3.0));
        assert!(!outcome.landed);
    }

    #[test]
    fn sliding_along_wall() {
        let player = Aabb::centered_xz(0.0, 0.0, 0.0, 0.6, 1.8);
        // Wall along x at z=1; player tries to move diagonally.
        let solids: Vec<_> = (-2..10).map(|x| (x, 0, 1)).collect();
        let outcome = sweep_voxels(world(&solids), NEVER, &player, Vec3::new(0.5, 0.0, 2.0));
        assert!((outcome.movement.x - 0.5).abs() < 1e-6);
        assert!(
            (outcome.movement.z - 0.7).abs() < 1e-3,
            "z: {}",
            outcome.movement.z
        );
    }

    #[test]
    fn head_bump_climbs_nothing() {
        let player = Aabb::centered_xz(0.0, 0.0, 0.0, 0.6, 1.8);
        // Ceiling at y=2 (cells above the player).
        let solids: Vec<_> = (-1..=0)
            .flat_map(|x| (-1..=0).map(move |z| (x, 2, z)))
            .collect();
        let outcome = sweep_voxels(world(&solids), NEVER, &player, Vec3::new(0.0, 4.0, 0.0));
        assert!(!outcome.landed);
        assert!(outcome.movement.y < 0.25, "{}", outcome.movement.y);
    }

    #[test]
    fn liquid_detection() {
        let player = Aabb::centered_xz(0.0, 0.0, 0.0, 0.6, 1.8);
        let water = |p: BlockPos| p == BlockPos::new(0, 0, 0);
        let outcome = sweep_voxels(world(&[]), water, &player, Vec3::ZERO);
        assert!(outcome.in_liquid);
    }
}
