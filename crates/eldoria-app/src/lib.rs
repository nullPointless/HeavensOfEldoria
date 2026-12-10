//! `eldoria-app` — the Heavens of Eldoria game client.
//!
//! Winit windowing, a fixed 60 Hz simulation loop, wgpu rendering via
//! `eldoria-render`, streaming world simulation and the egui interface.

pub mod app;
pub mod bobbing;
pub mod camera;
pub mod chunk_manager;
pub mod config;
pub mod daynight;
pub mod fluid;
pub mod input;
pub mod interaction;
pub mod player;
pub mod swim;
pub mod ui;

pub use app::{Eldoria, GameMode, Screen};
