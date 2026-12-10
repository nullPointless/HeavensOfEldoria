//! First-person view bobbing.
//!
//! A physically-motivated model rather than a canned sine wave:
//!
//! * The walk **phase advances with distance travelled**, so footstep
//!   frequency follows actual speed (walk vs. sprint vs. slowed sneak)
//!   instead of wall-clock time.
//! * A smoothed **intensity** eases the bob in when the player starts
//!   moving and out when stopping or leaving the ground, so the camera
//!   never snaps.
//! * A damped spring absorbs **landings**: the camera dips proportionally
//!   to impact velocity and rebounds slightly — the subtle cue that makes
//!   first-person movement feel weighty.
//!
//! All state is updated at the fixed simulation rate and read back by the
//! renderer through [`BobState`] (pure data, no allocation).

use glam::Vec3;

/// Distance in meters per full walk cycle (two steps) at stride cadence.
const STRIDE_LENGTH: f32 = 2.2;
/// Peak lateral sway of the eye, meters.
const SWAY: f32 = 0.026;
/// Peak vertical dip of the eye across a footstep, meters.
const DIP: f32 = 0.042;
/// Peak camera roll, radians.
const ROLL: f32 = 0.014;
/// How fast bob intensity tracks movement (1/s).
const INTENSITY_RATE: f32 = 8.0;
/// Landing spring stiffness (1/s²) and damping ratio
/// (≈ 2·√180·0.55, written out because `sqrt` is not const).
const SPRING_STIFFNESS: f32 = 180.0;
const SPRING_DAMPING: f32 = 14.75;
/// Camera dip per m/s of impact velocity, meters.
const LAND_DIP: f32 = 0.011;
/// Largest landing dip considered, meters (impact velocities clamp).
const LAND_DIP_MAX: f32 = 0.14;

/// The camera-space output of one bob evaluation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BobState {
    /// Eye offset in world space (right * sway + up * dip).
    pub eye_offset: Vec3,
    /// Camera roll around the forward axis, radians.
    pub roll: f32,
}

impl Default for BobState {
    fn default() -> Self {
        Self {
            eye_offset: Vec3::ZERO,
            roll: 0.0,
        }
    }
}

/// Mutable bobbing state, advanced once per simulation tick.
#[derive(Debug, Clone)]
pub struct ViewBob {
    /// Walk-cycle phase in radians; one full cycle = two steps.
    phase: f32,
    /// Smoothed movement intensity, 0..1.
    intensity: f32,
    /// Landing spring displacement (negative = dipping down).
    land: f32,
    /// Landing spring velocity.
    land_vel: f32,
}

impl Default for ViewBob {
    fn default() -> Self {
        Self {
            phase: 0.0,
            intensity: 0.0,
            land: 0.0,
            land_vel: 0.0,
        }
    }
}

impl ViewBob {
    /// Advance the bobbing state.
    ///
    /// * `dt` — fixed timestep.
    /// * `ground_speed` — horizontal speed in m/s.
    /// * `on_ground` — whether the player is grounded (bobbing stops in air).
    /// * `landing_speed` — downward speed (m/s, >= 0) if the player just
    ///   landed this tick, else `None`.
    pub fn update(
        &mut self,
        dt: f32,
        ground_speed: f32,
        on_ground: bool,
        landing_speed: Option<f32>,
    ) {
        // Phase follows distance walked while actually striding.
        if on_ground && ground_speed > 0.1 {
            self.phase += ground_speed * dt * std::f32::consts::TAU / STRIDE_LENGTH;
        }
        if self.phase > std::f32::consts::TAU {
            self.phase -= std::f32::consts::TAU;
        }

        // Intensity eases toward the current stride strength.
        let target = if on_ground && ground_speed > 0.1 {
            (ground_speed / crate::player::SPRINT_SPEED).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let k = 1.0 - (-INTENSITY_RATE * dt).exp();
        self.intensity += (target - self.intensity) * k;

        // Landing impulse.
        if let Some(impact) = landing_speed {
            self.land_vel -= impact * LAND_DIP * SPRING_STIFFNESS * 0.05;
        }
        // Damped spring integration (semi-implicit Euler is stable here).
        let acc = -SPRING_STIFFNESS * self.land - SPRING_DAMPING * self.land_vel;
        self.land_vel += acc * dt;
        self.land += self.land_vel * dt;
        // Keep the spring from ever pushing the eye upward hard.
        self.land = self.land.clamp(-LAND_DIP_MAX, LAND_DIP_MAX * 0.4);
    }

    /// Evaluate the camera-space bob at the current state.
    pub fn state(&self, right: Vec3, up: Vec3) -> BobState {
        let s = smoothstep01(self.intensity);
        let (sin_p, cos_p) = self.phase.sin_cos();
        // Vertical: dips twice per cycle (once per footstep).
        let dip = DIP * s * (0.5 - 0.5 * (2.0 * self.phase).cos());
        // Lateral: one sway per cycle; a touch of extra lead while rolling.
        let sway = SWAY * s * sin_p;
        let roll = ROLL * s * cos_p + self.land * 0.35;
        BobState {
            eye_offset: right * sway + up * (dip + self.land),
            roll,
        }
    }

    /// Current smoothed intensity (0..1), exposed for the sprint FOV blend.
    pub fn intensity(&self) -> f32 {
        self.intensity
    }
}

fn smoothstep01(x: f32) -> f32 {
    let t = x.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;

    #[test]
    fn phase_follows_distance() {
        let mut b = ViewBob::default();
        b.update(DT, crate::player::WALK_SPEED, true, None);
        let d1 = b.phase;
        // Double speed → double phase advance.
        let mut b2 = ViewBob::default();
        b2.update(DT, 2.0 * crate::player::WALK_SPEED, true, None);
        assert!((b2.phase - 2.0 * d1).abs() < 1e-5);
    }

    #[test]
    fn intensity_eases_in_and_out() {
        let mut b = ViewBob::default();
        for _ in 0..240 {
            b.update(DT, crate::player::SPRINT_SPEED, true, None);
        }
        assert!(b.intensity() > 0.98, "reaches 1 while sprinting");
        for _ in 0..240 {
            b.update(DT, 0.0, true, None);
        }
        assert!(b.intensity() < 0.02, "decays when stopped");
    }

    #[test]
    fn bob_vanishes_when_idle_or_airborne() {
        let b = ViewBob::default();
        let s = b.state(Vec3::X, Vec3::Y);
        assert_eq!(s.eye_offset, Vec3::ZERO);
        assert_eq!(s.roll, 0.0);

        // Airborne: intensity target is zero.
        let mut b = ViewBob::default();
        b.update(DT, 8.0, false, None);
        assert!(b.intensity() < 0.2, "airborne suppresses bob");
    }

    #[test]
    fn offsets_are_bounded() {
        let mut b = ViewBob::default();
        for i in 0..600 {
            let speed = if i % 120 < 60 {
                crate::player::SPRINT_SPEED
            } else {
                0.0
            };
            b.update(DT, speed, true, None);
            let s = b.state(Vec3::X, Vec3::Y);
            assert!(s.eye_offset.x.abs() <= SWAY * 1.5);
            assert!(s.eye_offset.y >= -(DIP + LAND_DIP_MAX) * 1.1);
            assert!(s.eye_offset.y <= LAND_DIP_MAX * 0.5);
            assert!(s.roll.abs() <= ROLL + 0.1);
        }
    }

    #[test]
    fn landing_dips_then_recovers() {
        let mut b = ViewBob::default();
        b.update(DT, 0.0, false, Some(12.0));
        let dip = b.state(Vec3::X, Vec3::Y).eye_offset.y;
        assert!(dip < 0.0, "impact dips the camera down");
        // The spring settles back near zero.
        for _ in 0..600 {
            b.update(DT, 0.0, true, None);
        }
        let settled = b.state(Vec3::X, Vec3::Y).eye_offset.y;
        assert!(settled.abs() < 0.001, "spring settles (got {settled})");
    }

    #[test]
    fn harder_landings_dip_deeper() {
        let mut soft = ViewBob::default();
        soft.update(DT, 0.0, false, Some(4.0));
        let mut hard = ViewBob::default();
        hard.update(DT, 0.0, false, Some(16.0));
        let s = soft.state(Vec3::X, Vec3::Y).eye_offset.y;
        let h = hard.state(Vec3::X, Vec3::Y).eye_offset.y;
        assert!(h < s, "hard landing ({h}) must dip more than soft ({s})");
    }
}
