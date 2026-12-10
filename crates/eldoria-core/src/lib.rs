//! `eldoria-core` — the shared data model of HeavensOfEldoria.
//!
//! This crate is deliberately free of I/O and rendering concerns. It defines
//! blocks, chunks, items, inventories, crafting, and the physics primitives
//! (voxel raycasting, swept AABB collision) that every other crate builds on.
//!
//! The registries ([`blocks`], [`items`], [`recipes`]) are process-wide
//! singletons because voxel ids are stable by construction and every
//! subsystem — including world-generation worker threads — needs read-only
//! access without passing handles around.

#![forbid(unsafe_code)]

pub mod aabb;
pub mod blocks;
pub mod chunk;
pub mod coords;
pub mod crafting;
pub mod error;
pub mod item;
pub mod raycast;
pub mod voxel;

pub use aabb::{sweep_voxels, Aabb};
pub use blocks::{
    blocks, flow_block, is_water, water_level, water_surface, BlockDef, BlockId, BlockRegistry,
    Interaction, RenderType, Tile, ToolKind, ToolUse,
};
pub use chunk::{Chunk, Section};
pub use coords::{
    block_hash, BlockPos, ChunkPos, Face, CHUNK_W, MAX_LIGHT, SECTION_COUNT, SECTION_H,
    SECTION_VOLUME, WORLD_H,
};
pub use crafting::{find_recipe, recipes, Recipe, RecipeKind};
pub use error::CoreError;
pub use item::{item_tool, items, Inventory, ItemDef, ItemId, ItemStack, ToolDef};
pub use raycast::{raycast_voxels, VoxelRayHit};
pub use voxel::VoxelView;
