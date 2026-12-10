//! Tests for world storage and the lighting engine.

use eldoria_core::{BlockId, BlockPos, Chunk, ChunkPos, MAX_LIGHT, WORLD_H};

use crate::World;

/// A synthetic chunk: stone slab up to `ground` (inclusive), air above.
fn flat_chunk(pos: ChunkPos, ground: i32) -> Chunk {
    let mut c = Chunk::new(pos);
    for lz in 0..16 {
        for lx in 0..16 {
            for y in 0..=ground {
                c.set(lx, y, lz, BlockId::STONE);
            }
        }
    }
    c.rebuild_heightmap();
    c
}

/// World with a 3x3 grid of flat chunks around the origin.
fn flat_world(ground: i32) -> World {
    let mut w = World::new();
    for cx in -1..=1 {
        for cz in -1..=1 {
            w.insert_chunk(flat_chunk(ChunkPos::new(cx, cz), ground));
        }
    }
    w
}

fn p(x: i32, y: i32, z: i32) -> BlockPos {
    BlockPos::new(x, y, z)
}

#[test]
fn sky_light_above_ground_is_full_and_below_is_dark() {
    let w = flat_world(20);
    assert_eq!(w.light(p(3, 30, 3)).0, MAX_LIGHT);
    assert_eq!(w.light(p(3, 21, 3)).0, MAX_LIGHT);
    assert_eq!(w.light(p(3, 20, 3)).0, 0, "stone blocks the sky");
    assert_eq!(w.light(p(3, 5, 3)).0, 0);
}

#[test]
fn sky_light_bends_under_overhangs() {
    // Build a floating platform at y=40 leaving a gap under it.
    let mut w = flat_world(20);
    for z in -2..=2 {
        for x in -2..=2 {
            w.set_block(p(x, 40, z), BlockId::STONE);
        }
    }
    // Directly below the platform: no direct sky, only lateral spread.
    // The platform is 5x5, so the center 1 block below is lit only from the
    // sides after BFS: level 15 - 1 (side step) = 14 at the platform edge
    // neighbors, decreasing inward.
    let under = w.light(p(0, 39, 0)).0;
    assert!(under < MAX_LIGHT, "no direct sky under platform");
    assert!(
        under > 8,
        "light should bend under a 5-wide overhang: {under}"
    );
    // Far below the platform it is still open from the sides.
    assert!(w.light(p(0, 25, 0)).0 > 8);
}

#[test]
fn torch_emits_block_light_and_falloff() {
    let mut w = flat_world(20);
    w.set_block(p(8, 25, 8), BlockId::TORCH);
    assert_eq!(w.light(p(8, 25, 8)).1, 14, "torch cell emission");
    assert_eq!(w.light(p(9, 25, 8)).1, 13, "one block away");
    assert_eq!(w.light(p(10, 25, 8)).1, 12, "two blocks away");
    assert_eq!(w.light(p(8 + 15, 25, 8)).1, 0, "fifteen blocks away: dark");
}

#[test]
fn removing_a_torch_extinguishes_its_light() {
    let mut w = flat_world(20);
    w.set_block(p(8, 25, 8), BlockId::TORCH);
    assert!(w.light(p(8 + 5, 25, 8)).1 > 0);
    w.set_block(p(8, 25, 8), BlockId::AIR);
    for d in 0..10 {
        assert_eq!(w.light(p(8 + d, 25, 8)).1, 0, "light lingers at {d}");
    }
}

#[test]
fn placing_a_block_cuts_sky_column() {
    let mut w = flat_world(20);
    // Dig a two-deep hole: both cells fill with direct sky light.
    w.set_block(p(4, 20, 4), BlockId::AIR);
    w.set_block(p(4, 19, 4), BlockId::AIR);
    assert_eq!(w.light(p(4, 20, 4)).0, MAX_LIGHT);
    assert_eq!(w.light(p(4, 19, 4)).0, MAX_LIGHT, "beam continues down");
    // Seal the top: the pocket goes dark (walls are stone).
    w.set_block(p(4, 20, 4), BlockId::STONE);
    assert_eq!(w.light(p(4, 20, 4)).0, 0);
    assert_eq!(w.light(p(4, 19, 4)).0, 0, "sealed pocket");
}

#[test]
fn light_flows_across_chunk_borders() {
    // A torch placed at a chunk border must light the neighboring chunk.
    let mut w = flat_world(20);
    // (15, 30, 0) sits on the +x border of chunk (0,0).
    w.set_block(p(15, 30, 0), BlockId::TORCH);
    // The neighbor chunk (1,0) cell at (16,30,0) is adjacent.
    assert_eq!(w.light(p(16, 30, 0)).1, 13);
    assert_eq!(w.light(p(17, 30, 0)).1, 12);
}

#[test]
fn chunk_insert_imports_light_from_neighbors() {
    // Insert a chunk AFTER a torch exists in its neighbor: light must
    // propagate into the late chunk during insert.
    let mut w = World::new();
    w.insert_chunk(flat_chunk(ChunkPos::new(0, 0), 20));
    w.insert_chunk(flat_chunk(ChunkPos::new(-1, 0), 20));
    w.insert_chunk(flat_chunk(ChunkPos::new(0, -1), 20));
    w.insert_chunk(flat_chunk(ChunkPos::new(0, 1), 20));
    // Torch right at the border to the not-yet-loaded +x chunk.
    w.set_block(p(15, 30, 1), BlockId::TORCH);
    assert!(w.light(p(14, 30, 1)).1 > 0, "inside loaded neighbor");

    // Now load the missing +x chunk: light must flow into it on insert.
    w.insert_chunk(flat_chunk(ChunkPos::new(1, 0), 20));
    assert_eq!(
        w.light(p(16, 30, 1)).1,
        13,
        "imported across the new border"
    );
    assert!(w.light(p(20, 30, 1)).1 > 0);
}

#[test]
fn sky_column_through_water_attenuates() {
    let mut w = flat_world(20);
    // Water lake above the ground.
    for z in 2..6 {
        for x in 2..6 {
            for y in 21..24 {
                w.set_block(p(x, y, z), BlockId::WATER);
            }
        }
    }
    // The top water cell loses 2 to the water it sits in.
    assert_eq!(w.light(p(3, 23, 3)).0, 15 - 2, "top water cell");
    // Interior cells are strictly dimmer than the one above them
    // (lateral light through the shallow lake edge may exceed the column
    // value, but attenuation always applies).
    assert!(w.light(p(3, 22, 3)).0 < 13);
    assert!(w.light(p(3, 21, 3)).0 <= w.light(p(3, 22, 3)).0);
    assert!(w.light(p(3, 21, 3)).0 < 13);
    assert_eq!(w.light(p(3, 20, 3)).0, 0, "ground still blocks");
}

/// The incremental update algorithm must converge to exactly the same
/// light field as seeding from scratch. World A applies edits one by one;
/// world B has the same blocks baked in before the chunks are inserted (and
/// therefore lights from scratch).
#[test]
fn incremental_edits_converge_to_fresh_light() {
    let cells: Vec<(i32, i32, i32)> = (2..6)
        .flat_map(|x| (2..6).flat_map(move |z| (21..24).map(move |y| (x, y, z))))
        .collect();

    // World A: sequential edits.
    let mut a = flat_world(20);
    for &(x, y, z) in &cells {
        a.set_block(p(x, y, z), BlockId::WATER);
    }

    // World B: pre-baked chunks (all lake cells fall inside chunk 0,0).
    let mut b = World::new();
    for cx in -1..=1 {
        for cz in -1..=1 {
            let mut c = flat_chunk(ChunkPos::new(cx, cz), 20);
            if cx == 0 && cz == 0 {
                for &(x, y, z) in &cells {
                    c.set(x as usize, y, z as usize, BlockId::WATER);
                }
                c.rebuild_heightmap();
            }
            b.insert_chunk(c);
        }
    }

    let mut mismatches = 0;
    for x in -2..10 {
        for z in -2..10 {
            for y in 16..32 {
                let la = a.light(p(x, y, z));
                let lb = b.light(p(x, y, z));
                if la != lb {
                    mismatches += 1;
                    if mismatches <= 5 {
                        eprintln!(
                            "mismatch at {x},{y},{z}: incremental {la:?} vs fresh {lb:?}"
                        );
                    }
                }
            }
        }
    }
    assert_eq!(
        mismatches, 0,
        "{mismatches} cells diverged from a fresh relight"
    );
}

#[test]
fn block_light_attenuates_extra_through_water() {
    let mut w = flat_world(20);
    // Wall of water next to a torch.
    for y in 30..34 {
        w.set_block(p(9, y, 4), BlockId::WATER);
    }
    w.set_block(p(7, 31, 4), BlockId::TORCH);
    // (8,31,4) is air: 14 - 1 = 13. Entering water costs max(1, 2) = 2,
    // so (9,31,4) = 13 - 2 = 11 and (10,31,4) = 10.
    assert_eq!(w.light(p(8, 31, 4)).1, 13);
    assert_eq!(w.light(p(9, 31, 4)).1, 11);
    assert_eq!(w.light(p(10, 31, 4)).1, 10);
}

#[test]
fn set_block_updates_heightmap() {
    let mut w = flat_world(20);
    let cp = p(8, 60, 8).chunk();
    assert_eq!(w.chunk(cp).unwrap().height(8, 8), 21);
    w.set_block(p(8, 60, 8), BlockId::STONE);
    assert_eq!(w.chunk(cp).unwrap().height(8, 8), 61);
    w.set_block(p(8, 60, 8), BlockId::AIR);
    assert_eq!(w.chunk(cp).unwrap().height(8, 8), 21, "heightmap restored");
}

#[test]
fn edits_mark_sections_dirty() {
    let mut w = flat_world(20);
    let cp = p(8, 40, 8).chunk();
    w.set_block(p(8, 40, 8), BlockId::TORCH);
    assert_ne!(
        w.chunk(cp).unwrap().dirty_sections(),
        0,
        "torch section dirty"
    );
    // Light wrote into neighboring cells -> their sections dirty too.
    let before = w.chunk(cp).unwrap().dirty_sections();
    w.set_block(p(8, 40, 8), BlockId::AIR);
    let after = w.chunk(cp).unwrap().dirty_sections();
    assert_ne!(after, 0);
    assert_ne!(before, 0);
}

#[test]
fn border_edits_mark_neighbor_chunks() {
    let mut w = flat_world(20);
    let a = ChunkPos::new(0, 0);
    let b = ChunkPos::new(1, 0);
    // Clear dirty flags first.
    w.clear_dirty(a);
    w.clear_dirty(b);
    w.set_block(p(15, 30, 5), BlockId::STONE);
    let b_dirty = w.chunk(b).unwrap().dirty_sections();
    assert_ne!(b_dirty, 0, "neighbor chunk marked for remesh");
}

#[test]
fn worldgen_chunks_light_correctly() {
    use eldoria_worldgen::OverworldGenerator;
    let gen = OverworldGenerator::new(2024);
    let mut w = World::new();
    for cx in -2..=2 {
        for cz in -2..=2 {
            w.insert_chunk(gen.generate(ChunkPos::new(cx, cz)));
        }
    }
    // Every air cell with a clear sky above must be fully lit.
    let mut checked = 0;
    for x in -20..20 {
        for z in -20..20 {
            let h = gen.terrain.surface(x, z);
            'cells: for y in [h + 1, h + 5] {
                if y >= WORLD_H {
                    continue;
                }
                let pos = p(x, y, z);
                if w.block(pos) != BlockId::AIR {
                    continue;
                }
                // Skip cells under overhanging leaves or other attenuators.
                for yy in (y + 1)..WORLD_H {
                    let above = w.block(p(x, yy, z));
                    if above != BlockId::AIR {
                        continue 'cells;
                    }
                }
                assert_eq!(
                    w.light(pos).0,
                    MAX_LIGHT,
                    "open sky cell should be fully lit at {x},{y},{z}"
                );
                checked += 1;
            }
        }
    }
    assert!(checked > 50, "sampled enough cells: {checked}");
}
