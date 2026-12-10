//! The player: movement, physics and look orientation.

use eldoria_core::aabb::{sweep_voxels, Aabb};
use eldoria_core::{BlockId, BlockPos};
use eldoria_world::World;
use glam::Vec3;

use crate::app::GameMode;
use crate::swim::{self, SwimInputs};

/// Player body constants (Minecraft-flavored).
pub const WIDTH: f32 = 0.6;
pub const HEIGHT: f32 = 1.8;
pub const EYE_HEIGHT: f32 = 1.62;
pub const WALK_SPEED: f32 = 4.317;
pub const SPRINT_SPEED: f32 = 5.612;
pub const FLY_SPEED: f32 = 10.9;
pub const FLY_SPRINT_SPEED: f32 = 21.8;
pub const SNEAK_SPEED: f32 = 1.31;
pub const JUMP_VELOCITY: f32 = 8.95;
pub const GRAVITY: f32 = 32.0;
pub const TERMINAL_VELOCITY: f32 = 78.4;
/// Body fraction submerged before swimming physics engage.
pub const SWIM_MIN_SUBMERSION: f32 = 0.55;
/// Visual height of a water surface within its cell (matches the mesher).
const WATER_CELL_SURFACE: f32 = 14.0 / 16.0;
/// Where feet below this means falling out of the world.
pub const RESPAWN_Y: f32 = -32.0;

/// Movement intent for one simulation step.
#[derive(Debug, Clone, Copy, Default)]
pub struct Intent {
    pub forward: f32,
    pub strafe: f32,
    pub jump: bool,
    pub sneak: bool,
    pub sprint: bool,
    /// Fly down (Shift while flying).
    pub descend: bool,
}

/// First-person player state.
#[derive(Debug, Clone)]
pub struct Player {
    /// Feet-center position.
    pub pos: Vec3,
    pub vel: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub flying: bool,
    pub on_ground: bool,
    /// Any water overlapping the body (splash feel, HUD, FX).
    pub in_liquid: bool,
    /// Fraction of the body height under water (0..1).
    pub submersion: f32,
    /// World-space y of the local water surface (NEG_INFINITY when dry).
    pub water_top: f32,
}

impl Player {
    pub fn new(pos: Vec3) -> Self {
        Self {
            pos,
            vel: Vec3::ZERO,
            yaw: 0.0,
            pitch: 0.0,
            flying: false,
            on_ground: false,
            in_liquid: false,
            submersion: 0.0,
            water_top: f32::NEG_INFINITY,
        }
    }

    pub fn eye(&self) -> Vec3 {
        self.pos + Vec3::new(0.0, EYE_HEIGHT, 0.0)
    }

    /// True when the eye is below the local water surface (smooth, unlike
    /// sampling the eye's block, so the underwater view fades in naturally).
    pub fn eye_underwater(&self) -> bool {
        self.pos.y + EYE_HEIGHT < self.water_top
    }

    /// Deep enough for swimming physics.
    pub fn swimming(&self) -> bool {
        !self.flying && self.submersion >= SWIM_MIN_SUBMERSION
    }

    pub fn body(&self) -> Aabb {
        Aabb::centered_xz(self.pos.x, self.pos.y, self.pos.z, WIDTH, HEIGHT)
    }

    /// Look direction (unit vector).
    pub fn forward(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        Vec3::new(sy * cp, sp, -cy * cp)
    }

    /// Right-hand horizontal basis vector.
    pub fn right(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        Vec3::new(cy, 0.0, sy)
    }

    /// Apply look input (mouse motion) in radians.
    pub fn look(&mut self, dx: f32, dy: f32) {
        self.yaw += dx;
        const MAX_PITCH: f32 = 89.9 * (std::f32::consts::PI / 180.0);
        self.pitch = (self.pitch + dy).clamp(-MAX_PITCH, MAX_PITCH);
        // Keep yaw bounded to avoid precision drift over long sessions.
        if self.yaw > std::f32::consts::PI {
            self.yaw -= std::f32::consts::TAU;
        } else if self.yaw < -std::f32::consts::PI {
            self.yaw += std::f32::consts::TAU;
        }
    }

    /// Advance one fixed timestep.
    pub fn step(&mut self, dt: f32, intent: Intent, mode: GameMode, world: &World) {
        // Horizontal wish direction in world space.
        let forward_flat = Vec3::new(self.yaw.sin(), 0.0, -self.yaw.cos());
        let right = self.right();
        let mut wish = forward_flat * intent.forward + right * intent.strafe;
        if wish.length_squared() > 1.0 {
            wish = wish.normalize();
        }

        // --- Water sampling --------------------------------------------------
        let body = self.body();
        self.water_top = water_surface(world, &body);
        self.submersion = ((self.water_top - self.pos.y) / HEIGHT).clamp(0.0, 1.0);
        self.in_liquid = self.submersion > 0.0;
        let swimming = self.swimming();

        if self.flying {
            let speed = if intent.sprint {
                FLY_SPRINT_SPEED
            } else {
                FLY_SPEED
            };
            let mut vel = wish * speed;
            vel.y = if intent.jump {
                speed
            } else if intent.descend || intent.sneak {
                -speed
            } else {
                0.0
            };
            self.vel = vel;
        } else if swimming {
            swim::update_velocity(
                &mut self.vel,
                &SwimInputs {
                    wish,
                    swim_up: intent.jump,
                    dive: intent.descend || intent.sneak,
                    sprint: intent.sprint,
                },
                dt,
            );
            // Cresting the surface while swimming up: rise gently so the
            // head bobs at the surface instead of launching out of it.
            if intent.jump && self.pos.y + EYE_HEIGHT > self.water_top + 0.15 {
                self.vel.y = self.vel.y.min(1.1);
            }
        } else {
            // Wading through shallow water slows the stride.
            let speed = if intent.sneak {
                SNEAK_SPEED
            } else if intent.sprint {
                SPRINT_SPEED
            } else {
                WALK_SPEED
            };
            let speed = speed * (1.0 - 0.45 * self.submersion);
            self.vel.x = wish.x * speed;
            self.vel.z = wish.z * speed;

            self.vel.y -= GRAVITY * dt;
            self.vel.y = self.vel.y.max(-TERMINAL_VELOCITY);
            if intent.jump && self.on_ground {
                self.vel.y = JUMP_VELOCITY;
                self.on_ground = false;
            }
        }

        let _ = mode;
        // Integrate with collision.
        let body = self.body();
        let want = self.vel * dt;
        let outcome = sweep_voxels(
            |p: BlockPos| world.collidable(p),
            |p: BlockPos| world.block(p) == eldoria_core::BlockId::WATER,
            &body,
            want,
        );
        self.pos += outcome.movement;

        // Clamber out of water: swimming against a wall with jump held
        // gives an upward impulse, Minecraft-style.
        if swimming && intent.jump {
            let blocked_x = want.x.abs() > 1e-6 && (outcome.movement.x - want.x).abs() > 1e-6;
            let blocked_z = want.z.abs() > 1e-6 && (outcome.movement.z - want.z).abs() > 1e-6;
            if blocked_x || blocked_z {
                self.vel.y = self.vel.y.max(swim::LEDGE_BOOST);
            }
        }

        self.on_ground =
            outcome.landed || (self.vel.y <= 0.0 && self.on_ground && !self.flying);
        if outcome.landed && !self.flying {
            self.vel.y = 0.0;
        }
        // Wall contact kills horizontal velocity for snappy control.
        if (outcome.movement.x - want.x).abs() > 1e-6 {
            self.vel.x = 0.0;
        }
        if (outcome.movement.z - want.z).abs() > 1e-6 {
            self.vel.z = 0.0;
        }
        // Head bump.
        if outcome.movement.y < want.y - 1e-6 {
            self.vel.y = 0.0;
        }

        // Standing on ground when gravity settles us onto a surface.
        if self.vel.y < 0.0 && outcome.landed {
            self.on_ground = true;
        }

        // Void respawn.
        if self.pos.y < RESPAWN_Y {
            self.pos.y = 200.0;
            self.vel = Vec3::ZERO;
        }
    }
}

/// Highest water surface across the body's columns (NEG_INFINITY when dry).
/// The topmost water cell of a column exposes its visual surface height
/// (14/16 up the cell); cells below add nothing new.
fn water_surface(world: &World, body: &Aabb) -> f32 {
    let mut top = f32::NEG_INFINITY;
    let y0 = body.min.y.floor() as i32;
    let y1 = body.max.y.ceil() as i32;
    let probe = |x: f32, z: f32| -> f32 {
        let bx = x.floor() as i32;
        let bz = z.floor() as i32;
        // Top-down: the first water cell is the surface cell.
        for y in (y0..=y1).rev() {
            if world.block(BlockPos::new(bx, y, bz)) == BlockId::WATER {
                return y as f32 + WATER_CELL_SURFACE;
            }
        }
        f32::NEG_INFINITY
    };
    for (fx, fz) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
        let x = body.min.x + (body.max.x - body.min.x) * fx;
        let z = body.min.z + (body.max.z - body.min.z) * fz;
        top = top.max(probe(x, z));
    }
    top
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat_world(ground: i32) -> World {
        use eldoria_core::{BlockId, Chunk, ChunkPos};
        let mut w = World::new();
        for cx in -1..=1 {
            for cz in -1..=1 {
                let mut c = Chunk::new(ChunkPos::new(cx, cz));
                for lz in 0..16 {
                    for lx in 0..16 {
                        for y in 0..=ground {
                            c.set(lx, y, lz, BlockId::STONE);
                        }
                    }
                }
                w.insert_chunk(c);
            }
        }
        w
    }

    #[test]
    fn gravity_lands_on_ground() {
        let world = flat_world(40);
        let mut p = Player::new(Vec3::new(0.5, 50.0, 0.5));
        let intent = Intent::default();
        for _ in 0..600 {
            p.step(1.0 / 60.0, intent, GameMode::Survival, &world);
        }
        assert!(p.on_ground, "should settle");
        assert!((p.pos.y - 41.0).abs() < 0.01, "feet at {}", p.pos.y);
    }

    #[test]
    fn walking_moves_across_flat_ground() {
        let world = flat_world(40);
        let mut p = Player::new(Vec3::new(0.5, 41.0, 0.5));
        for _ in 0..60 {
            p.step(
                1.0 / 60.0,
                Intent {
                    forward: 1.0,
                    ..Default::default()
                },
                GameMode::Survival,
                &world,
            );
        }
        assert!(p.pos.z < -2.0, "walked north: z={}", p.pos.z);
        assert!((p.pos.y - 41.0).abs() < 0.02);
    }

    #[test]
    fn forward_vector_points_north_at_zero_yaw() {
        let p = Player::new(Vec3::ZERO);
        let f = p.forward();
        assert!((f.x - 0.0).abs() < 1e-5 && f.z < -0.999);
        let r = p.right();
        assert!((r.x - 1.0).abs() < 1e-5 && r.z.abs() < 1e-5);
    }

    /// A stone floor with a `depth`-deep pool of water above it.
    fn pool_world(ground: i32, depth: i32) -> World {
        use eldoria_core::{BlockId, Chunk, ChunkPos};
        let mut w = World::new();
        for cx in -1..=1 {
            for cz in -1..=1 {
                let mut c = Chunk::new(ChunkPos::new(cx, cz));
                for lz in 0..16 {
                    for lx in 0..16 {
                        for y in 0..=ground {
                            c.set(lx, y, lz, BlockId::STONE);
                        }
                        for y in (ground + 1)..=(ground + depth) {
                            c.set(lx, y, lz, BlockId::WATER);
                        }
                    }
                }
                w.insert_chunk(c);
            }
        }
        w
    }

    #[test]
    fn swimmer_rises_while_holding_jump() {
        let world = pool_world(40, 3);
        let mut p = Player::new(Vec3::new(0.5, 41.0, 0.5));
        let start = p.pos.y;
        for _ in 0..240 {
            p.step(
                1.0 / 60.0,
                Intent {
                    jump: true,
                    ..Default::default()
                },
                GameMode::Survival,
                &world,
            );
        }
        assert!(p.pos.y > start + 0.5, "swam up: {} -> {}", start, p.pos.y);
        assert!(p.swimming(), "still in water");
    }

    #[test]
    fn swimmer_sinks_slowly_when_idle() {
        let world = pool_world(40, 3);
        let mut p = Player::new(Vec3::new(0.5, 42.5, 0.5));
        let start = p.pos.y;
        for _ in 0..120 {
            p.step(1.0 / 60.0, Intent::default(), GameMode::Survival, &world);
        }
        // Two seconds: gentle sink, no fast fall.
        assert!(
            start - 1.6 < p.pos.y,
            "sank too fast: {} -> {}",
            start,
            p.pos.y
        );
        assert!(p.pos.y < start + 0.1, "did not sink at all");
    }

    #[test]
    fn eye_underwater_tracks_water_surface() {
        let world = pool_world(40, 3);
        let mut p = Player::new(Vec3::new(0.5, 41.0, 0.5));
        p.step(1.0 / 60.0, Intent::default(), GameMode::Survival, &world);
        assert!(p.eye_underwater(), "eye starts submerged");
        assert!(p.submersion > 0.9);

        let dry = flat_world(40);
        let mut p2 = Player::new(Vec3::new(0.5, 41.0, 0.5));
        p2.step(1.0 / 60.0, Intent::default(), GameMode::Survival, &dry);
        assert!(!p2.eye_underwater());
        assert_eq!(p2.submersion, 0.0);
    }
}
