//! Launch configuration (CLI flags).

use std::time::{SystemTime, UNIX_EPOCH};

/// Runtime-configurable options.
#[derive(Debug, Clone)]
pub struct Config {
    /// World seed. Derived from the clock unless given.
    pub seed: u64,
    /// Chunk streaming radius.
    pub render_distance: i32,
    /// Vertical field of view in degrees.
    pub fov: f32,
    /// Mouse look sensitivity.
    pub sensitivity: f32,
    /// Day length in seconds.
    pub day_length: f32,
}

impl Default for Config {
    fn default() -> Self {
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x5EED);
        Self {
            seed,
            render_distance: 8,
            fov: 75.0,
            sensitivity: 0.0022,
            day_length: 600.0,
        }
    }
}

impl Config {
    /// Parse `--key value` pairs from the command line.
    pub fn from_env() -> Self {
        let mut cfg = Config::default();
        let args: Vec<String> = std::env::args().skip(1).collect();
        let mut i = 0;
        while i < args.len() {
            let key = args[i].as_str();
            let value = args.get(i + 1);
            match key {
                "--seed" => {
                    if let Some(v) = value.and_then(|v| v.parse().ok()) {
                        cfg.seed = v;
                    }
                }
                "--render-distance" | "--rd" => {
                    if let Some(v) = value.and_then(|v| v.parse::<i32>().ok()) {
                        cfg.render_distance = v.clamp(3, 20);
                    }
                }
                "--fov" => {
                    if let Some(v) = value.and_then(|v| v.parse::<f32>().ok()) {
                        cfg.fov = v.clamp(50.0, 110.0);
                    }
                }
                _ => {}
            }
            i += 2;
        }
        cfg
    }
}
