//! Incremental flood-fill lighting (Minecraft-style, two channels).
//!
//! *Sky light* is seeded column-wise: full (15) from above, attenuated by
//! non-opaque blocks (water, leaves), zeroed by opaque ones, then spreads
//! laterally with -1 (or more, through attenuating blocks) per step.
//! Straight-down propagation of a full beam does not attenuate through
//! air — that is what makes sunlight columns look right.
//!
//! *Block light* radiates from emitters (torches) with the same rules.
//!
//! Every mutation funnels through add/remove BFS queues that both operate
//! across chunk borders and mark affected mesh sections dirty.

use eldoria_core::{blocks, BlockDef, BlockPos, ChunkPos, Face, MAX_LIGHT, WORLD_H};

use crate::World;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Channel {
    Sky,
    Block,
}

/// Light propagation queue: position + the level the source emits.
type Entry = (BlockPos, u8, Channel);

impl World {
    // -- Public entry points -------------------------------------------------

    /// Integrate a freshly inserted chunk into the light simulation.
    pub(crate) fn lighting_on_chunk_inserted(&mut self, pos: ChunkPos) {
        self.seed_sky_columns(pos);
        self.seed_emitters(pos);
        self.collapse_uniform_light(pos);

        let mut add: Vec<Entry> = Vec::new();
        self.collect_spread_candidates(pos, &mut add);
        self.propagate(&mut add);
    }

    /// Relight after a single block edit at `pos`.
    ///
    /// Removal sweeps are over-aggressive by design (any darker neighbor is
    /// considered fed by the removed light); the subsequent repair pass
    /// re-seeds from surviving borders and neighbors, which is cheap and
    /// converges to the correct field.
    pub(crate) fn relight_after_edit(
        &mut self,
        pos: BlockPos,
        old_def: &BlockDef,
        new_def: &BlockDef,
        old_sky: u8,
        old_block_light: u8,
    ) {
        let opacity_grew = new_def.opacity > old_def.opacity || new_def.blocks_light();
        let emission_dropped = new_def.light_emission < old_def.light_emission;

        // --- Removal passes -------------------------------------------------
        if opacity_grew {
            let mut remove = vec![
                (pos, old_sky, Channel::Sky),
                (pos, old_block_light, Channel::Block),
            ];
            self.unpropagate(&mut remove);
        } else if emission_dropped {
            let mut remove = vec![(pos, old_block_light, Channel::Block)];
            self.unpropagate(&mut remove);
        }

        // --- Repair pass (always) ------------------------------------------
        // Re-seed from the edited cell's neighbors and, when the cell can
        // hold light and sees the sky, from its column. Raise-only, so this
        // is idempotent and also covers light entering a newly opened cell.
        let mut add: Vec<Entry> = Vec::new();
        for dir in Face::ALL {
            let n = pos.offset(dir.normal());
            if let Some((s, b)) = self.opt_light(n) {
                if s > 1 {
                    add.push((n, s, Channel::Sky));
                }
                if b > 1 {
                    add.push((n, b, Channel::Block));
                }
            }
        }
        if !new_def.blocks_light() {
            if self.column_open_to_sky(pos) {
                let above = pos.offset(Face::Up.normal());
                let (s, _) = self.light(above);
                let level = self.attenuate_into(pos, s, true);
                if level > 1 {
                    add.push((pos, level, Channel::Sky));
                }
            }
            if new_def.light_emission > 0 {
                add.push((pos, new_def.light_emission, Channel::Block));
            }
        }

        self.propagate(&mut add);
    }

    // -- Seeding ------------------------------------------------------------------

    /// Fill the sky light columns of a fresh chunk.
    fn seed_sky_columns(&mut self, pos: ChunkPos) {
        let reg = blocks();
        let mut edits: Vec<(usize, i32, usize, u8)> = Vec::new();
        {
            let chunk = self.chunks.get(&pos).expect("chunk present");
            for lz in 0..16 {
                for lx in 0..16 {
                    let mut level = MAX_LIGHT;
                    for y in (0..WORLD_H).rev() {
                        let def = reg.get(chunk.get(lx, y, lz));
                        if def.blocks_light() {
                            level = 0;
                        } else {
                            level = level.saturating_sub(def.opacity);
                        }
                        if chunk.sky_light(lx, y, lz) != level {
                            edits.push((lx, y, lz, level));
                        }
                    }
                }
            }
        }
        let chunk = self.chunks.get_mut(&pos).expect("chunk present");
        for (lx, y, lz, level) in edits {
            chunk.set_sky_light(lx, y, lz, level);
        }
    }

    /// Seed block light from emitters in a fresh chunk.
    fn seed_emitters(&mut self, pos: ChunkPos) {
        let reg = blocks();
        let mut seeds: Vec<(usize, i32, usize, u8)> = Vec::new();
        {
            let chunk = self.chunks.get(&pos).expect("chunk present");
            for si in 0..8 {
                let section = chunk.section(si);
                if let Some(id) = section.as_uniform() {
                    let e = reg.get(id).light_emission;
                    if e > 0 {
                        for y in 0..16i32 {
                            for lz in 0..16usize {
                                for lx in 0..16usize {
                                    seeds.push((lx, si as i32 * 16 + y, lz, e));
                                }
                            }
                        }
                    }
                    continue;
                }
                for y in 0..16i32 {
                    for lz in 0..16usize {
                        for lx in 0..16usize {
                            let id = section.get((y as usize * 16 + lz) * 16 + lx);
                            let e = reg.get(id).light_emission;
                            if e > 0 {
                                seeds.push((lx, si as i32 * 16 + y, lz, e));
                            }
                        }
                    }
                }
            }
        }
        let chunk = self.chunks.get_mut(&pos).expect("chunk present");
        for (lx, y, lz, e) in seeds {
            if chunk.block_light(lx, y, lz) < e {
                chunk.set_block_light(lx, y, lz, e);
            }
        }
    }

    /// Collapse dense light arrays that became uniform back to the cheap
    /// representation (whole sections underground are all-zero).
    fn collapse_uniform_light(&mut self, pos: ChunkPos) {
        if let Some(chunk) = self.chunks.get_mut(&pos) {
            for si in 0..8 {
                chunk.section_mut(si).collapse_light();
            }
        }
    }

    // -- Gradient collection on insert --------------------------------------

    /// Queue every lit cell in and around the new chunk so light spreads
    /// into it (imports) and out of it (exports) across all borders.
    fn collect_spread_candidates(&mut self, pos: ChunkPos, add: &mut Vec<Entry>) {
        let base_x = pos.x * 16;
        let base_z = pos.z * 16;
        for y in 0..WORLD_H {
            for lz in -1..17 {
                for lx in -1..17 {
                    let p = BlockPos::new(base_x + lx, y, base_z + lz);
                    let Some((s, b)) = self.opt_light(p) else {
                        continue;
                    };
                    if s > 1 {
                        add.push((p, s, Channel::Sky));
                    }
                    if b > 1 {
                        add.push((p, b, Channel::Block));
                    }
                }
            }
        }
    }

    // -- Core BFS ------------------------------------------------------------------

    /// Propagate light from the queued sources (worklist BFS). Source cells
    /// are raised first so emitters themselves hold their emission level.
    fn propagate(&mut self, add: &mut Vec<Entry>) {
        let mut frontier: Vec<(BlockPos, u8)> = Vec::new();
        for (pos, level, channel) in add.drain(..) {
            if self.raise_light(pos, channel, level) {
                frontier.push((pos, level));
            } else if level > 1 {
                // Already at or above this level: still a valid source.
                frontier.push((pos, level));
            }
            while let Some((p, l)) = frontier.pop() {
                if l <= 1 {
                    // A level-1 cell cannot raise any neighbor past 0.
                    continue;
                }
                for dir in Face::ALL {
                    let n = p.offset(dir.normal());
                    let Some(level_in) = self.attenuate_opt(p, n, l, channel) else {
                        continue;
                    };
                    if self.raise_light(n, channel, level_in) {
                        frontier.push((n, level_in));
                    }
                }
                if frontier.len() > 1 << 20 {
                    log::warn!("light add frontier exceeded 1M entries; aborting");
                    return;
                }
            }
        }
    }

    /// Remove light that flowed through cells whose paths are now blocked,
    /// re-seeding from surviving borders.
    fn unpropagate(&mut self, remove: &mut Vec<Entry>) {
        let mut readd: Vec<Entry> = Vec::new();
        let mut frontier: Vec<(BlockPos, u8)> = Vec::new();

        for (pos, level, channel) in remove.drain(..) {
            self.set_light(pos, channel, 0);
            frontier.push((pos, level));
            while let Some((p, l)) = frontier.pop() {
                for dir in Face::ALL {
                    let n = p.offset(dir.normal());
                    let Some(nl) = self.opt_light_channel(n, channel) else {
                        continue;
                    };
                    if nl == 0 {
                        continue;
                    }
                    // Straight-down sky columns of full light fall together.
                    let down_beam = channel == Channel::Sky
                        && dir == Face::Down
                        && l == MAX_LIGHT
                        && nl == MAX_LIGHT;
                    if nl < l || down_beam {
                        self.set_light(n, channel, 0);
                        frontier.push((n, if down_beam { MAX_LIGHT } else { nl }));
                    } else {
                        // Brighter or equal neighbor: it will re-feed the
                        // darkened area once removal finishes.
                        readd.push((n, nl, channel));
                    }
                }
                if frontier.len() > 1 << 20 {
                    log::warn!("light remove frontier exceeded 1M entries; aborting");
                    return;
                }
            }
        }

        // Re-seed only from cells that still hold the recorded level:
        // snapshots go stale while the sweep continues.
        readd.retain(|(p, l, c)| self.opt_light_channel(*p, *c) == Some(*l));
        if !readd.is_empty() {
            self.propagate(&mut readd);
        }
    }

    // -- Small helpers --------------------------------------------------------

    /// Current light of a channel, or None if the cell is not loaded.
    fn opt_light_channel(&self, pos: BlockPos, channel: Channel) -> Option<u8> {
        if pos.y >= WORLD_H {
            return (channel == Channel::Sky).then_some(MAX_LIGHT);
        }
        if pos.y < 0 {
            return Some(0);
        }
        let chunk = self.chunks.get(&pos.chunk())?;
        let (lx, lz) = pos.local_xz();
        Some(match channel {
            Channel::Sky => chunk.sky_light(lx, pos.y, lz),
            Channel::Block => chunk.block_light(lx, pos.y, lz),
        })
    }

    /// Both channels, or None if not loaded.
    fn opt_light(&self, pos: BlockPos) -> Option<(u8, u8)> {
        if pos.y >= WORLD_H {
            return Some((MAX_LIGHT, 0));
        }
        if pos.y < 0 {
            return Some((0, 0));
        }
        let chunk = self.chunks.get(&pos.chunk())?;
        let (lx, lz) = pos.local_xz();
        Some((
            chunk.sky_light(lx, pos.y, lz),
            chunk.block_light(lx, pos.y, lz),
        ))
    }

    /// Light level `from_level` becomes when entering the cell at `target`.
    fn attenuate_into(&self, target: BlockPos, from_level: u8, straight_down: bool) -> u8 {
        let def = blocks().get(self.block(target));
        if def.blocks_light() {
            return 0;
        }
        if straight_down && from_level == MAX_LIGHT {
            from_level.saturating_sub(def.opacity)
        } else {
            from_level.saturating_sub(def.opacity.max(1))
        }
    }

    /// Attenuation toward a neighbor cell during propagation. Returns None
    /// when the neighbor is unloaded (light stops at the streaming edge).
    fn attenuate_opt(
        &self,
        from: BlockPos,
        to: BlockPos,
        level: u8,
        channel: Channel,
    ) -> Option<u8> {
        if to.y >= WORLD_H || to.y < 0 {
            return Some(0);
        }
        if !self.chunks.contains_key(&to.chunk()) {
            return None;
        }
        let straight_down = channel == Channel::Sky && to.y == from.y - 1;
        Some(self.attenuate_into(to, level, straight_down))
    }

    /// Raise a cell's channel to at least `level`. Returns true if it rose.
    fn raise_light(&mut self, pos: BlockPos, channel: Channel, level: u8) -> bool {
        if level == 0 {
            return false;
        }
        let Some(chunk) = self.chunks.get_mut(&pos.chunk()) else {
            return false;
        };
        let (lx, lz) = pos.local_xz();
        let cur = match channel {
            Channel::Sky => chunk.sky_light(lx, pos.y, lz),
            Channel::Block => chunk.block_light(lx, pos.y, lz),
        };
        if level <= cur {
            return false;
        }
        match channel {
            Channel::Sky => chunk.set_sky_light(lx, pos.y, lz, level),
            Channel::Block => chunk.set_block_light(lx, pos.y, lz, level),
        }
        self.mark_dirty_at(pos);
        true
    }

    /// Force-set a channel (used by removal).
    fn set_light(&mut self, pos: BlockPos, channel: Channel, level: u8) {
        let Some(chunk) = self.chunks.get_mut(&pos.chunk()) else {
            return;
        };
        let (lx, lz) = pos.local_xz();
        let cur = match channel {
            Channel::Sky => chunk.sky_light(lx, pos.y, lz),
            Channel::Block => chunk.block_light(lx, pos.y, lz),
        };
        if cur == level {
            return;
        }
        match channel {
            Channel::Sky => chunk.set_sky_light(lx, pos.y, lz, level),
            Channel::Block => chunk.set_block_light(lx, pos.y, lz, level),
        }
        self.mark_dirty_at(pos);
    }

    /// True when no block above `pos` (in its column) stops the sky.
    fn column_open_to_sky(&self, pos: BlockPos) -> bool {
        let Some(chunk) = self.chunks.get(&pos.chunk()) else {
            return false;
        };
        let (lx, lz) = pos.local_xz();
        chunk.height(lx, lz) as i32 <= pos.y
    }
}
