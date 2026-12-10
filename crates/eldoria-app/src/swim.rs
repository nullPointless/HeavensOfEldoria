//! Swimming physics: buoyancy, drag and surface behaviour.
//!
//! The model treats the player in water as a body under exponential drag
//! pulling its velocity toward a target that depends on intent:
//!
//! * Idle — sink at a gentle terminal speed (treading water feel).
//! * Jump held — swim up; sneak/descend held — kick down faster.
//! * Horizontal — accelerate toward the wish velocity; sprinting swims
//!   visibly faster.
//! * All transitions use `1 - exp(-rate·dt)` smoothing, which is stable at
//!   any timestep and never overshoots (unlike explicit springs).
//!
//! High fall speeds are killed quickly on entry (water entry drag), which
//! naturally produces the "splash deceleration" of Minecraft.
//!
//! The velocity model is pure math and unit-tested; the caller
//! (`player::Player::step`) supplies the world-dependent parts: water
//! surface height, submersion depth and the ledge-clamber boost.

use glam::Vec3;

/// Comfortable swim speed, m/s.
pub const SWIM_SPEED: f32 = 2.2;
/// Sprint swim speed, m/s.
pub const SWIM_SPRINT_SPEED: f32 = 3.6;
/// Terminal sink speed while idle in water, m/s.
pub const SINK_SPEED: f32 = 1.4;
/// Kick-down speed while holding sneak, m/s.
pub const DIVE_SPEED: f32 = 3.2;
/// Swim-up speed while holding jump, m/s.
pub const SWIM_UP_SPEED: f32 = 3.0;
/// Horizontal drag: how quickly velocity chases the wish velocity (1/s).
pub const H_DRAG_RATE: f32 = 5.0;
/// Vertical drag: how quickly vertical velocity chases its target (1/s).
/// Higher than horizontal so hard water entries stop fast.
pub const V_DRAG_RATE: f32 = 6.5;

/// Intent for one simulation step in water.
#[derive(Debug, Clone, Copy, Default)]
pub struct SwimInputs {
    /// Normalized horizontal wish direction (world space).
    pub wish: Vec3,
    /// Jump held: swim up.
    pub swim_up: bool,
    /// Sneak/descend held: kick down.
    pub dive: bool,
    /// Sprint held.
    pub sprint: bool,
}

/// Exponential approach: move `v` toward `target` at rate `rate` per second.
/// Frame-rate independent and asymptotic — never overshoots.
#[inline]
fn approach(v: f32, target: f32, rate: f32, dt: f32) -> f32 {
    target + (v - target) * (-rate * dt).exp()
}

/// Advance one fixed timestep of the water velocity model.
///
/// `vel` is updated in place. The horizontal components chase
/// `wish · speed`; the vertical component chases the intent target
/// (surface bobbing handled by the caller via `surface_boost`).
pub fn update_velocity(vel: &mut Vec3, inputs: &SwimInputs, dt: f32) {
    let speed = if inputs.sprint {
        SWIM_SPRINT_SPEED
    } else {
        SWIM_SPEED
    };
    let target_h = Vec3::new(inputs.wish.x, 0.0, inputs.wish.z) * speed;
    vel.x = approach(vel.x, target_h.x, H_DRAG_RATE, dt);
    vel.z = approach(vel.z, target_h.z, H_DRAG_RATE, dt);

    let target_vy = if inputs.swim_up {
        SWIM_UP_SPEED
    } else if inputs.dive {
        -DIVE_SPEED
    } else {
        -SINK_SPEED
    };
    vel.y = approach(vel.y, target_vy, V_DRAG_RATE, dt);
}

/// Vertical speed for pushing out of the water onto a shore block, m/s.
/// Mirrors Minecraft's "clamber out" impulse when swimming against a wall.
pub const LEDGE_BOOST: f32 = 5.4;

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;

    fn settle(mut vel: Vec3, inputs: &SwimInputs, steps: usize) -> Vec3 {
        for _ in 0..steps {
            update_velocity(&mut vel, inputs, DT);
        }
        vel
    }

    #[test]
    fn idle_sinks_gently() {
        let v = settle(Vec3::new(0.0, -20.0, 0.0), &SwimInputs::default(), 240);
        assert!(
            v.y > -SINK_SPEED * 1.02,
            "approaches sink speed, got {}",
            v.y
        );
        assert!(v.y < -SINK_SPEED * 0.9, "keeps sinking, got {}", v.y);
    }

    #[test]
    fn holding_jump_swims_up() {
        let v = settle(
            Vec3::ZERO,
            &SwimInputs {
                swim_up: true,
                ..Default::default()
            },
            240,
        );
        assert!((v.y - SWIM_UP_SPEED).abs() < 0.05, "got {}", v.y);
    }

    #[test]
    fn sneak_dives_faster_than_idle_sink() {
        let idle = settle(Vec3::ZERO, &SwimInputs::default(), 240).y;
        let diving = settle(
            Vec3::ZERO,
            &SwimInputs {
                dive: true,
                ..Default::default()
            },
            240,
        )
        .y;
        assert!(diving < idle, "dive {diving} must beat idle sink {idle}");
    }

    #[test]
    fn horizontal_reaches_swim_speed() {
        let wish = Vec3::new(1.0, 0.0, 0.0);
        let v = settle(
            Vec3::ZERO,
            &SwimInputs {
                wish,
                ..Default::default()
            },
            600,
        );
        assert!((v.x - SWIM_SPEED).abs() < 0.05, "got {}", v.x);
        assert!(v.z.abs() < 1e-4);
    }

    #[test]
    fn sprint_swims_faster() {
        let wish = Vec3::new(0.0, 0.0, -1.0);
        let calm = settle(
            Vec3::ZERO,
            &SwimInputs {
                wish,
                ..Default::default()
            },
            600,
        );
        let fast = settle(
            Vec3::ZERO,
            &SwimInputs {
                wish,
                sprint: true,
                ..Default::default()
            },
            600,
        );
        assert!(fast.z < calm.z - 1.0, "sprint must be clearly faster");
    }

    #[test]
    fn water_entry_kills_fall_speed_quickly() {
        // Entering water at terminal fall velocity.
        let mut v = Vec3::new(0.0, -60.0, 0.0);
        for _ in 0..30 {
            update_velocity(&mut v, &SwimInputs::default(), DT);
        }
        assert!(
            v.y > -12.0,
            "half a second must bleed most speed, got {}",
            v.y
        );
    }

    #[test]
    fn approach_never_overshoots() {
        let mut v = -100.0;
        let target = SINK_SPEED;
        for _ in 0..1000 {
            v = approach(v, -target, V_DRAG_RATE, DT);
        }
        assert!(v <= 0.0 && (v + target).abs() < 0.01);
    }
}
