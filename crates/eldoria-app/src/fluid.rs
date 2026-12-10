//! Flowing water: Minecraft-style spread with per-block levels.
//!
//! Water sources (`BlockId::WATER`, level 8) never decay. Every other water
//! cell is *flowing* (`WATER_FLOW_1..=8`) and recomputes itself each tick
//! from its neighborhood:
//!
//! * water above ⇒ this is a falling column (level 8);
//! * otherwise the level is the strongest horizontal inflow minus one, where
//!   a neighboring source feeds level 7 and a falling column feeds 7 too;
//! * no inflow ⇒ the flow dries up.
//!
//! A wet cell then spreads: down into a replaceable cell first (a falling
//! column, and no sideways spread that tick), else sideways at `level - 1`.
//! Edits schedule the edited cell and its six neighbors; every change
//! reschedules its own neighborhood, so waves of updates ripple outward
//! until the water settles (no timers, no infinite loops — a cell only
//! reschedules when its value actually changes).
//!
//! World generation writes only sources and never schedules updates, so
//! oceans stay exactly as generated until the player disturbs them.

use eldoria_core::blocks;
use eldoria_core::{flow_block, is_water, water_level, BlockId, BlockPos};
use eldoria_world::World;

/// Fluid ticks per second.
const TICK_HZ: f32 = 5.0;
/// Hard cap on cell updates per tick (frame-time guard for big floods).
const MAX_UPDATES_PER_TICK: usize = 4096;

/// The scheduled-water simulation state.
#[derive(Debug, Default)]
pub struct FluidSim {
    pending: Vec<BlockPos>,
    accumulator: f32,
}

impl FluidSim {
    /// Queue a cell and its six neighbors for the next fluid tick.
    pub fn schedule_around(&mut self, pos: BlockPos) {
        const OFFSETS: [[i32; 3]; 7] = [
            [0, 0, 0],
            [1, 0, 0],
            [-1, 0, 0],
            [0, 1, 0],
            [0, -1, 0],
            [0, 0, 1],
            [0, 0, -1],
        ];
        for o in OFFSETS {
            self.pending
                .push(pos.offset(glam::IVec3::new(o[0], o[1], o[2])));
        }
    }

    /// Queue a single cell.
    pub fn schedule(&mut self, pos: BlockPos) {
        self.pending.push(pos);
    }

    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }

    /// Advance the simulation at the fixed fluid tick rate.
    pub fn update(&mut self, dt: f32, world: &mut World) {
        self.accumulator += dt;
        while self.accumulator >= 1.0 / TICK_HZ {
            self.accumulator -= 1.0 / TICK_HZ;
            if self.pending.is_empty() {
                continue;
            }
            let mut batch = std::mem::take(&mut self.pending);
            let take = batch.len().min(MAX_UPDATES_PER_TICK);
            let capped = take == MAX_UPDATES_PER_TICK;
            for pos in batch.drain(..take) {
                self.step(world, pos);
            }
            if capped {
                // Carry the overflow into the next tick instead of dropping.
                self.pending.extend(batch);
            }
        }
    }

    /// Apply the fluid rules to one scheduled cell.
    fn step(&mut self, world: &mut World, pos: BlockPos) {
        let reg = blocks();
        let id = world.block(pos);
        let Some(level) = water_level(id) else {
            return; // dry cells have nothing to do
        };

        // A flow cell recomputes its own support first. Sources are stable.
        let mut level = level;
        if id != BlockId::WATER {
            let falling = is_water(world.block(pos.offset(glam::IVec3::new(0, 1, 0))));
            let inflow = Self::inflow(world, pos);
            let new = if falling {
                flow_block(8)
            } else if inflow >= 1 {
                flow_block(inflow)
            } else {
                BlockId::AIR
            };
            if new != id {
                if !self.set(world, pos, new) {
                    return; // unloaded/unwritable cell: nothing more to do
                }
                if new == BlockId::AIR {
                    return; // this flow dried up
                }
                level = 8.min(water_level(new).unwrap_or(1));
            } else if falling {
                level = 8;
            }
        }

        // Spread: pour down into replaceable cells first; when falling, do
        // not also spread sideways that tick (Minecraft's water-fall rule).
        let below = pos.offset(glam::IVec3::new(0, -1, 0));
        let below_id = world.block(below);
        if reg.get(below_id).replaceable
            && !is_water(below_id)
            && self.set(world, below, flow_block(8))
        {
            return;
        }

        if level > 1 {
            for o in [[1, 0], [-1, 0], [0, 1], [0, -1]] {
                let n = pos.offset(glam::IVec3::new(o[0], 0, o[1]));
                let n_id = world.block(n);
                // Only fill dry replaceable cells — wet cells recompute
                // themselves when their neighborhood changes, which keeps
                // the sim monotonic (never downgrades a neighbor directly).
                if reg.get(n_id).replaceable && !is_water(n_id) {
                    self.set(world, n, flow_block(level - 1));
                }
            }
        }
    }

    /// The strongest level this cell would receive from its horizontal
    /// neighbors: a source or falling column feeds 7, a flow feeds
    /// `level - 1`. 0 means no inflow.
    fn inflow(world: &World, pos: BlockPos) -> u8 {
        let mut best = 0u8;
        for o in [[1, 0], [-1, 0], [0, 1], [0, -1]] {
            let n = pos.offset(glam::IVec3::new(o[0], 0, o[1]));
            match water_level(world.block(n)) {
                Some(8) => best = best.max(7),
                Some(l) if l >= 2 => best = best.max(l - 1),
                _ => {}
            }
        }
        best
    }

    /// Write a cell and schedule its neighborhood for the next tick.
    /// Returns false when the write was rejected (unloaded chunk / no-op).
    fn set(&mut self, world: &mut World, pos: BlockPos, id: BlockId) -> bool {
        if world.set_block(pos, id) {
            self.schedule_around(pos);
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eldoria_core::{Chunk, ChunkPos};

    /// A flat stone platform at y=40 spanning 3x3 chunks.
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

    fn settle(sim: &mut FluidSim, world: &mut World, seconds: f32) {
        // Drive at a fine dt so the accumulator behaves like the game loop.
        let mut left = seconds;
        while left > 0.0 {
            let dt = left.min(0.1);
            left -= dt;
            sim.update(dt, world);
        }
    }

    #[test]
    fn source_spreads_seven_blocks_and_stops() {
        let mut world = flat_world(40);
        let mut sim = FluidSim::default();
        sim.schedule(BlockPos::new(0, 41, 0));
        world.set_block(BlockPos::new(0, 41, 0), BlockId::WATER);

        settle(&mut sim, &mut world, 6.0);

        for d in 0i32..=8 {
            let b = world.block(BlockPos::new(d, 41, 0));
            if d <= 7 {
                assert!(water_level(b).is_some(), "water missing at distance {d}");
            } else {
                assert_eq!(b, BlockId::AIR, "water leaked past 7 blocks");
            }
        }
        // The far end is a trickle.
        let far = water_level(world.block(BlockPos::new(7, 41, 0))).unwrap();
        assert_eq!(far, 1, "outermost ring must be level 1, got {far}");
        assert!(sim.pending_count() < 10, "sim must quiesce");
    }

    #[test]
    fn removing_the_source_dries_the_stream() {
        let mut world = flat_world(40);
        let mut sim = FluidSim::default();
        world.set_block(BlockPos::new(0, 41, 0), BlockId::WATER);
        sim.schedule(BlockPos::new(0, 41, 0));
        settle(&mut sim, &mut world, 6.0);
        assert!(water_level(world.block(BlockPos::new(5, 41, 0))).is_some());

        // Remove the source (as `break_block` would).
        world.set_block(BlockPos::new(0, 41, 0), BlockId::AIR);
        sim.schedule_around(BlockPos::new(0, 41, 0));
        settle(&mut sim, &mut world, 12.0);

        for d in 0i32..=7 {
            assert_eq!(
                world.block(BlockPos::new(d, 41, 0)),
                BlockId::AIR,
                "stream must dry up at distance {d}"
            );
        }
    }

    #[test]
    fn water_pours_down_before_spreading_along_the_floor() {
        let mut world = flat_world(40);
        // A one-deep pit next to the source: the surface drops to 39 at
        // x=1..=3 (ground still fills 0..=40 everywhere else).
        for x in 1..=3 {
            world.set_block(BlockPos::new(x, 40, 0), BlockId::AIR);
        }
        world.set_block(BlockPos::new(0, 41, 0), BlockId::WATER);
        let mut sim = FluidSim::default();
        sim.schedule(BlockPos::new(0, 41, 0));
        settle(&mut sim, &mut world, 6.0);

        // The source poured a falling column into the pit...
        assert!(is_water(world.block(BlockPos::new(1, 40, 0))));
        // ...which then spread along the pit floor, and the source stays.
        assert!(is_water(world.block(BlockPos::new(2, 40, 0))));
        assert_eq!(world.block(BlockPos::new(0, 41, 0)), BlockId::WATER);
    }

    #[test]
    fn ocean_sources_never_decay() {
        let mut world = flat_world(40);
        let mut sim = FluidSim::default();
        // Two adjacent sources quiesce without erasing each other.
        world.set_block(BlockPos::new(8, 41, 8), BlockId::WATER);
        world.set_block(BlockPos::new(9, 41, 8), BlockId::WATER);
        sim.schedule_around(BlockPos::new(8, 41, 8));
        settle(&mut sim, &mut world, 6.0);
        assert_eq!(world.block(BlockPos::new(8, 41, 8)), BlockId::WATER);
        assert_eq!(world.block(BlockPos::new(9, 41, 8)), BlockId::WATER);
    }
}
