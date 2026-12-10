//! `eldoria-worldgen` — deterministic procedural terrain.
//!
//! Pure function of `(seed, chunk position) -> Chunk block data`. No
//! lighting, no meshing, no I/O: those live in `eldoria-world` and
//! `eldoria-mesh`. Safe to call from any thread.

#![forbid(unsafe_code)]

pub mod biome;
pub mod generator;
pub mod noise;
pub mod terrain;

pub use biome::{Biome, Plains};
pub use generator::{OverworldGenerator, TreeSpec};
pub use terrain::{Terrain, SEA_LEVEL};
