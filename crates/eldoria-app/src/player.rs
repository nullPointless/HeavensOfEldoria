//! The player: movement, physics and look orientation.

use eldoria_core::aabb::{sweep_voxels, Aabb};
use eldoria_core::BlockPos;
use eldoria_world::World;
use glam::Vec3;

use crate::app::GameMode;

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
/// Swimming dynamics.
pub const WATER_GRAVITY: f32 = 14.0;
pub const WATER_TERMINAL: f32 = 3.5;
pub const SWIM_UP_VELOCITY: f32 = 4.5;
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
    pub in_liquid: bool,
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
        }
    }

    pub fn eye(&self) -> Vec3 {
        self.pos + Vec3::new(0.0, EYE_HEIGHT, 0.0)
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
        } else {
            let speed = if intent.sneak {
                SNEAK_SPEED
            } else if intent.sprint {
                SPRINT_SPEED
            } else {
                WALK_SPEED
            };
            self.vel.x = wish.x * speed;
            self.vel.z = wish.z * speed;

            if self.in_liquid {
                // Swimming.
                self.vel.y -= WATER_GRAVITY * dt;
                self.vel.y = self.vel.y.max(-WATER_TERMINAL);
                if intent.jump {
                    self.vel.y = SWIM_UP_VELOCITY;
                }
                // Horizontal drag in water.
                self.vel.x *= 0.7;
                self.vel.z *= 0.7;
            } else {
                self.vel.y -= GRAVITY * dt;
                self.vel.y = self.vel.y.max(-TERMINAL_VELOCITY);
                if intent.jump && self.on_ground {
                    self.vel.y = JUMP_VELOCITY;
                    self.on_ground = false;
                }
            }
        }

        let _ = mode;
        // Integrate with collision.
        let body = self.body();
        let outcome = sweep_voxels(
            |p: BlockPos| world.collidable(p),
            |p: BlockPos| world.block(p) == eldoria_core::BlockId::WATER,
            &body,
            self.vel * dt,
        );
        self.pos += outcome.movement;
        self.on_ground =
            outcome.landed || (self.vel.y <= 0.0 && self.on_ground && !self.flying);
        if outcome.landed && !self.flying {
            self.vel.y = 0.0;
        }
        // Wall contact kills horizontal velocity for snappy control.
        if (outcome.movement.x - self.vel.x * dt).abs() > 1e-6 {
            self.vel.x = 0.0;
        }
        if (outcome.movement.z - self.vel.z * dt).abs() > 1e-6 {
            self.vel.z = 0.0;
        }
        // Head bump.
        if outcome.movement.y < self.vel.y * dt - 1e-6 {
            self.vel.y = 0.0;
        }
        self.in_liquid = outcome.in_liquid;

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
}
