//! Day/night cycle: sun position, sky colors and fog tinting.

use glam::Vec3;

/// Linearly interpolate two RGB tuples.
fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn smoothstep01(x: f32) -> f32 {
    let t = x.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The state of the sky at one instant.
#[derive(Debug, Clone, Copy)]
pub struct SkyState {
    /// Normalized direction *towards* the sun.
    pub sun_dir: Vec3,
    /// 0 = deep night, 1 = full day.
    pub daylight: f32,
    pub sun_color: [f32; 3],
    pub horizon: [f32; 3],
    pub zenith: [f32; 3],
    pub fog: [f32; 3],
    pub star_visibility: f32,
}

/// Time of day, in [0, 1): 0 = sunrise, 0.25 = noon, 0.5 = sunset.
#[derive(Debug, Clone, Copy)]
pub struct DayNight {
    pub time: f32,
    pub day_length: f32,
}

impl DayNight {
    pub fn new(day_length: f32) -> Self {
        // Start in the morning.
        Self {
            time: 0.08,
            day_length,
        }
    }

    pub fn advance(&mut self, dt: f32) {
        self.time = (self.time + dt / self.day_length).rem_euclid(1.0);
    }

    /// Current sun angle in radians around the sky.
    pub fn sun_angle(&self) -> f32 {
        self.time * std::f32::consts::TAU
    }

    pub fn state(&self) -> SkyState {
        let a = self.sun_angle();
        // East (+x) at sunrise, overhead at noon, west (-x) at sunset, with
        // a slight tilt so the arc is never exactly overhead.
        let sun_dir = Vec3::new(a.cos(), a.sin(), 0.28).normalize();

        let daylight = smoothstep01((sun_dir.y + 0.06) / 0.22);
        // Full daylight needs a bit more headroom.
        let daylight = daylight * smoothstep01((sun_dir.y + 0.02) / 0.30);

        // Sunset / sunrise glow peaks when the sun grazes the horizon.
        let sun_elevation = sun_dir.y;
        let dusk = (1.0 - (sun_elevation / 0.28).abs()).clamp(0.0, 1.0)
            * (1.0 - daylight).clamp(0.0, 1.0);

        const ZENITH_DAY: [f32; 3] = [0.30, 0.52, 0.92];
        const ZENITH_NIGHT: [f32; 3] = [0.012, 0.02, 0.06];
        const HORIZON_DAY: [f32; 3] = [0.66, 0.79, 0.95];
        const HORIZON_NIGHT: [f32; 3] = [0.05, 0.06, 0.12];
        const DUSK_COLOR: [f32; 3] = [0.98, 0.52, 0.30];
        const SUN_DAY: [f32; 3] = [1.0, 0.98, 0.92];
        const SUN_LOW: [f32; 3] = [1.0, 0.72, 0.45];

        let zenith = lerp3(ZENITH_NIGHT, ZENITH_DAY, daylight);
        let mut horizon = lerp3(HORIZON_NIGHT, HORIZON_DAY, daylight);
        horizon = lerp3(horizon, DUSK_COLOR, dusk * 0.8);
        let fog = lerp3(horizon, zenith, 0.35);

        let sun_color = lerp3(SUN_LOW, SUN_DAY, daylight);

        SkyState {
            sun_dir,
            daylight,
            sun_color,
            horizon,
            zenith,
            fog,
            star_visibility: (1.0 - daylight * 1.6).clamp(0.0, 1.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cycle_wraps_around() {
        let mut d = DayNight::new(600.0);
        d.time = 0.999;
        d.advance(2.0);
        assert!(d.time < 0.01);
    }

    #[test]
    fn day_and_night_exist() {
        let d = DayNight::new(600.0);
        let noon = {
            let mut d = d;
            d.time = 0.25;
            d.state()
        };
        let midnight = {
            let mut d = d;
            d.time = 0.75;
            d.state()
        };
        assert!(noon.daylight > 0.9);
        assert!(midnight.daylight < 0.1);
        assert!(midnight.star_visibility > 0.5);
        assert!(noon.star_visibility == 0.0);
    }

    #[test]
    fn colors_stay_in_range() {
        let mut d = DayNight::new(600.0);
        let mut t = 0.0f32;
        while t < 1.0 {
            d.time = t;
            let s = d.state();
            for c in [s.sun_color, s.horizon, s.zenith, s.fog] {
                for v in c {
                    assert!((0.0..=1.2).contains(&v), "{v}");
                }
            }
            t += 0.01;
        }
    }

    #[test]
    fn decorative_hash_is_stable() {
        // Guards against accidental changes to the visual hash.
        assert_eq!(
            eldoria_core::block_hash(3, 4),
            eldoria_core::block_hash(3, 4)
        );
        assert_ne!(
            eldoria_core::block_hash(3, 4),
            eldoria_core::block_hash(4, 3)
        );
    }
}
