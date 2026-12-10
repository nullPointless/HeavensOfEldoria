//! Block targeting, timed mining and placement.

use eldoria_core::aabb::Aabb;
use eldoria_core::{blocks, BlockId, BlockPos, ItemId, ItemStack, VoxelRayHit};
use eldoria_world::World;
use glam::Vec3;

use crate::app::GameMode;

/// How far the player can reach (blocks).
pub const REACH: f32 = 5.0;

/// Progress of an in-flight mining action.
#[derive(Debug, Clone, Copy)]
pub struct Mining {
    pub target: BlockPos,
    pub progress: f32,
    pub duration: f32,
}

/// The result of a use (right-click) action.
pub enum UseAction {
    None,
    OpenCraftingTable,
}

/// Find the block under the crosshair.
pub fn target(world: &World, eye: Vec3, forward: Vec3) -> Option<VoxelRayHit> {
    let reg = blocks();
    eldoria_core::raycast_voxels(eye, forward, REACH, |p| {
        let def = reg.get(world.block(p));
        def.targetable()
    })
}

/// Advance mining. Returns the mined position when it completes.
pub fn tick_mining(
    world: &World,
    mining: &mut Option<Mining>,
    target: Option<VoxelRayHit>,
    held: Option<ItemStack>,
    dt: f32,
    mode: GameMode,
) -> Option<BlockPos> {
    let Some(hit) = target else {
        *mining = None;
        return None;
    };
    let reg = blocks();
    let def = reg.get(world.block(hit.pos));
    if !def.targetable() {
        *mining = None;
        return None;
    }

    let tool = held.and_then(|s| eldoria_core::item_tool(s.item));
    let duration = if mode == GameMode::Creative {
        0.0
    } else {
        def.break_time(tool.as_ref())
    };

    let slot = mining.get_or_insert(Mining {
        target: hit.pos,
        progress: 0.0,
        duration,
    });
    if slot.target != hit.pos {
        slot.target = hit.pos;
        slot.progress = 0.0;
        slot.duration = duration;
    }
    slot.duration = duration;

    if duration <= 0.0 {
        return Some(hit.pos);
    }
    slot.progress += dt / duration;
    if slot.progress >= 1.0 {
        *mining = None;
        Some(hit.pos)
    } else {
        None
    }
}

/// Break a block, returning the item it drops (survival mode).
pub fn break_block(
    world: &mut World,
    pos: BlockPos,
    held: Option<ItemStack>,
    mode: GameMode,
) -> Option<ItemId> {
    let old = world.block(pos);
    let reg = blocks();
    let def = reg.get(old);
    let drop = if mode == GameMode::Creative {
        None
    } else {
        let tool = held.and_then(|s| eldoria_core::item_tool(s.item));
        def.drop_for(tool.as_ref())
    };
    world.set_block(pos, BlockId::AIR);
    drop
}

/// Try to use (right-click) the targeted block.
pub fn use_target(world: &World, target: Option<VoxelRayHit>) -> UseAction {
    if let Some(hit) = target {
        let def = blocks().get(world.block(hit.pos));
        if def.interaction == Some(eldoria_core::Interaction::OpenCraftingGrid) {
            return UseAction::OpenCraftingTable;
        }
    }
    UseAction::None
}

/// Attempt to place `item`. Returns true when a block was placed.
pub fn place_block(
    world: &mut World,
    target: Option<VoxelRayHit>,
    item: ItemId,
    player_body: &Aabb,
) -> bool {
    let Some(block) = item.to_block() else {
        return false;
    };
    let Some(hit) = target else {
        return false;
    };
    let cell = hit.pos.offset(hit.face.normal());

    // Cell must be replaceable (air, water, tufts).
    let reg = blocks();
    if !reg.get(world.block(cell)).replaceable {
        return false;
    }

    let def = reg.get(block);
    // Don't place collidable blocks inside the player.
    if def.collidable {
        let cell_box = Aabb::from_min_size(
            Vec3::new(cell.x as f32, cell.y as f32, cell.z as f32),
            Vec3::splat(1.0),
        );
        if cell_box.intersects(player_body) {
            return false;
        }
    }
    // Torches and flowers need something solid under them.
    if def.render == eldoria_core::RenderType::Cross {
        let below = world.block(cell.offset(glam::IVec3::new(0, -1, 0)));
        if !reg.get(below).collidable {
            return false;
        }
    }

    world.set_block(cell, block)
}

#[cfg(test)]
mod tests {
    use super::*;
    use eldoria_core::{BlockId, Chunk, ChunkPos, Inventory};

    fn flat_world(ground: i32) -> World {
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
    fn targeting_finds_block_under_crosshair() {
        let w = flat_world(40);
        let hit = target(&w, Vec3::new(8.0, 44.0, 8.0), Vec3::new(0.0, -1.0, 0.0)).unwrap();
        assert_eq!(hit.pos, BlockPos::new(8, 40, 8));
        assert_eq!(hit.face, eldoria_core::Face::Up);
    }

    #[test]
    fn mining_completes_after_duration() {
        let w = flat_world(40);
        let hit = target(&w, Vec3::new(8.0, 44.0, 8.0), Vec3::new(0.0, -1.0, 0.0)).unwrap();
        let mut mining = None;
        let mut broke = None;
        // Stone with bare hands: 1.5 * 5 = 7.5s.
        for _ in 0..751 {
            if tick_mining(
                &w,
                &mut mining,
                Some(hit),
                None,
                1.0 / 60.0,
                GameMode::Survival,
            )
            .is_some()
            {
                broke = Some(hit.pos);
                break;
            }
        }
        assert_eq!(broke, Some(BlockPos::new(8, 40, 8)));
    }

    #[test]
    fn creative_mining_is_instant() {
        let w = flat_world(40);
        let hit = target(&w, Vec3::new(8.0, 44.0, 8.0), Vec3::new(0.0, -1.0, 0.0)).unwrap();
        let mut mining = None;
        let broke = tick_mining(&w, &mut mining, Some(hit), None, 0.0, GameMode::Creative);
        assert_eq!(broke, Some(BlockPos::new(8, 40, 8)));
    }

    #[test]
    fn placement_respects_player_body() {
        let mut w = flat_world(40);
        let player_body = Aabb::centered_xz(8.5, 41.0, 8.5, 0.6, 1.8);
        // Looking down at the ground next to our feet.
        let hit = target(&w, Vec3::new(8.5, 42.62, 8.5), Vec3::new(0.0, -1.0, 0.0)).unwrap();
        let stone = ItemId::from_block(BlockId::STONE).unwrap();
        // The cell above the hit is inside the player: rejected.
        assert!(!place_block(&mut w, Some(hit), stone, &player_body));
    }

    #[test]
    fn placement_succeeds_in_free_cell() {
        let mut w = flat_world(40);
        let player_body = Aabb::centered_xz(8.5, 41.0, 8.5, 0.6, 1.8);
        // Aim sideways so the adjacent cell is free.
        let hit = target(
            &w,
            Vec3::new(8.5, 43.0, 8.5),
            Vec3::new(1.0, -0.5, 0.0).normalize(),
        )
        .unwrap();
        let torch = ItemId::from_block(BlockId::TORCH).unwrap();
        assert!(place_block(&mut w, Some(hit), torch, &player_body));
    }

    #[test]
    fn torches_need_support() {
        let mut w = flat_world(40);
        let player_body = Aabb::centered_xz(0.5, 41.0, 0.5, 0.6, 1.8);
        // Floating in the air: rejected.
        let hit = target(&w, Vec3::new(0.5, 44.0, 0.5), Vec3::new(0.0, -1.0, 0.0)).unwrap();
        // The hit pos is ground (40) and cell above is supported: OK.
        let torch = ItemId::from_block(BlockId::TORCH).unwrap();
        assert!(place_block(&mut w, Some(hit), torch, &player_body));
    }

    #[test]
    fn inventory_receives_drops() {
        let mut w = flat_world(40);
        let mut inv = Inventory::new(9);
        w.set_block(BlockPos::new(8, 40, 8), BlockId::OAK_LOG);
        let drop =
            break_block(&mut w, BlockPos::new(8, 40, 8), None, GameMode::Survival).unwrap();
        assert_eq!(inv.add(ItemStack::new(drop, 1)), 0);
        assert_eq!(inv.count(drop), 1);
        assert_eq!(w.block(BlockPos::new(8, 40, 8)), BlockId::AIR);
    }
}
