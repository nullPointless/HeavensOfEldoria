//! Chunk streaming: background generation and meshing on the rayon pool,
//! budgeted uploads, streaming out beyond the render distance.

use std::collections::HashSet;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

use eldoria_core::{BlockId, Chunk, ChunkPos};
use eldoria_mesh::{build_section_mesh, MeshInput, SectionMesh};
use eldoria_render::gpu_sections::SectionKey;
use eldoria_render::Renderer;
use eldoria_world::World;
use eldoria_worldgen::OverworldGenerator;

/// A finished mesh job.
struct MeshJob {
    key: SectionKey,
    origin: [f32; 3],
    mesh: SectionMesh,
}

/// Streaming budgets per frame (tuned for smoothness over throughput).
const GEN_REQUESTS_PER_FRAME: usize = 24;
const GEN_APPLY_PER_FRAME: usize = 8;
const MESH_DISPATCH_PER_FRAME: usize = 32;
const MESH_UPLOAD_PER_FRAME: usize = 12;

/// Owns the streaming state; drives the renderer's GPU section store.
pub struct ChunkManager {
    generator: Arc<OverworldGenerator>,
    gen_tx: Sender<Chunk>,
    gen_rx: Receiver<Chunk>,
    mesh_tx: Sender<MeshJob>,
    mesh_rx: Receiver<MeshJob>,
    gen_pending: HashSet<ChunkPos>,
    meshing: HashSet<SectionKey>,
    /// Sections present on the GPU.
    gpu_sections: HashSet<SectionKey>,
    /// Streaming radius in chunks.
    render_distance: i32,
}

impl ChunkManager {
    pub fn new(generator: OverworldGenerator, render_distance: i32) -> Self {
        let (gtx, grx) = channel();
        let (mtx, mrx) = channel();
        Self {
            generator: Arc::new(generator),
            gen_tx: gtx,
            gen_rx: grx,
            mesh_tx: mtx,
            mesh_rx: mrx,
            gen_pending: HashSet::new(),
            meshing: HashSet::new(),
            gpu_sections: HashSet::new(),
            render_distance,
        }
    }

    pub fn render_distance(&self) -> i32 {
        self.render_distance
    }

    pub fn set_render_distance(&mut self, rd: i32) {
        self.render_distance = rd.clamp(3, 20);
    }

    pub fn pending_count(&self) -> usize {
        self.gen_pending.len() + self.meshing.len()
    }

    pub fn mesh_in_flight(&self) -> usize {
        self.meshing.len()
    }

    /// Reset all state (new world).
    pub fn reset(&mut self, generator: OverworldGenerator, render_distance: i32) {
        self.generator = Arc::new(generator);
        self.gen_pending.clear();
        self.meshing.clear();
        self.gpu_sections.clear();
        self.render_distance = render_distance;
    }

    /// One streaming tick. Call once per frame with the player's chunk.
    pub fn update(&mut self, world: &mut World, renderer: &mut Renderer, center: ChunkPos) {
        self.stream_out(world, renderer, center);
        self.request_missing(world, center);
        self.apply_generated(world);
        self.dispatch_meshes(world, center);
        self.apply_meshes(renderer);
    }

    /// Drop chunks (and GPU meshes) beyond the radius.
    fn stream_out(&mut self, world: &mut World, renderer: &mut Renderer, center: ChunkPos) {
        let keep = self.render_distance + 2;
        let unload: Vec<ChunkPos> = world
            .chunk_positions()
            .filter(|p| (p.x - center.x).abs() > keep || (p.z - center.z).abs() > keep)
            .collect();
        for pos in unload {
            world.remove_chunk(pos);
            renderer.remove_chunk(&pos);
            self.gen_pending.remove(&pos);
            for section in 0..8u8 {
                self.gpu_sections.remove(&SectionKey {
                    chunk: pos,
                    section,
                });
            }
        }
    }

    /// Queue generation for missing chunks inside the radius.
    fn request_missing(&mut self, world: &World, center: ChunkPos) {
        if self.gen_pending.len() > 256 {
            return;
        }
        let rd = self.render_distance;
        let mut wanted: Vec<(i64, ChunkPos)> = Vec::new();
        for dx in -rd..=rd {
            for dz in -rd..=rd {
                let pos = ChunkPos::new(center.x + dx, center.z + dz);
                if world.contains_chunk(pos) || self.gen_pending.contains(&pos) {
                    continue;
                }
                wanted.push((pos.distance_squared(center), pos));
            }
        }
        wanted.sort_by_key(|w| w.0);
        let gen = self.generator.clone();
        let mut budget = GEN_REQUESTS_PER_FRAME;
        for (_, pos) in wanted {
            if budget == 0 {
                break;
            }
            if !self.gen_pending.insert(pos) {
                continue;
            }
            let tx = self.gen_tx.clone();
            let gen = gen.clone();
            rayon::spawn(move || {
                let chunk = gen.generate(pos);
                let _ = tx.send(chunk);
            });
            budget -= 1;
        }
    }

    /// Insert generated chunks and mark neighborhoods for (re)meshing.
    fn apply_generated(&mut self, world: &mut World) {
        for _ in 0..GEN_APPLY_PER_FRAME {
            let Ok(chunk) = self.gen_rx.try_recv() else {
                break;
            };
            let pos = chunk.pos;
            self.gen_pending.remove(&pos);
            world.insert_chunk(chunk);

            // The new chunk needs its own sections meshed; neighbors need
            // their border sections remeshed (they previously treated this
            // chunk as solid stone). Uniform-air sections never produce
            // geometry, so they are skipped.
            let mut marks: Vec<(ChunkPos, usize)> = Vec::new();
            let mark = |cp: ChunkPos, marks: &mut Vec<(ChunkPos, usize)>| {
                if let Some(c) = world.chunk(cp) {
                    for s in 0..8 {
                        if c.section(s).as_uniform() == Some(BlockId::AIR) {
                            continue;
                        }
                        marks.push((cp, s));
                    }
                }
            };
            mark(pos, &mut marks);
            for n in ChunkPos::NEIGHBORS {
                mark(ChunkPos::new(pos.x + n.x, pos.z + n.z), &mut marks);
            }
            for (cp, s) in marks {
                if let Some(c) = world.chunk_mut(cp) {
                    c.mark_dirty(s);
                }
            }
        }
    }

    /// Snapshot and dispatch dirty sections to the meshing pool.
    fn dispatch_meshes(&mut self, world: &mut World, center: ChunkPos) {
        // Collect dirty (chunk, section) pairs.
        let mut dirty: Vec<(i64, ChunkPos, usize)> = Vec::new();
        for pos in world.chunk_positions() {
            let Some(chunk) = world.chunk(pos) else {
                continue;
            };
            let mask = chunk.dirty_sections();
            if mask == 0 {
                continue;
            }
            for s in 0..8 {
                if mask & (1 << s) == 0 {
                    continue;
                }
                let key = SectionKey {
                    chunk: pos,
                    section: s as u8,
                };
                if self.meshing.contains(&key) {
                    continue;
                }
                if !neighbors_ready(world, pos) {
                    // Wait until the 4 lateral neighbors exist so border
                    // faces are culled correctly.
                    continue;
                }
                dirty.push((pos.distance_squared(center), pos, s));
            }
        }
        dirty.sort_by_key(|d| d.0);
        dirty.truncate(MESH_DISPATCH_PER_FRAME);

        for (_, pos, section) in dirty {
            let key = SectionKey {
                chunk: pos,
                section: section as u8,
            };
            // Snapshot the bundle on this thread.
            let input = MeshInput::from_view(world, pos, section);
            // Clear the dirty bit: edits during meshing set it again.
            if let Some(chunk) = world.chunk_mut(pos) {
                chunk.clear_dirty(section);
            }
            self.meshing.insert(key);
            let tx = self.mesh_tx.clone();
            let origin = [
                (pos.x * 16) as f32,
                (section * 16) as f32,
                (pos.z * 16) as f32,
            ];
            rayon::spawn(move || {
                let mesh = build_section_mesh(&input);
                let _ = tx.send(MeshJob { key, origin, mesh });
            });
        }
    }

    /// Upload finished meshes.
    fn apply_meshes(&mut self, renderer: &mut Renderer) {
        for _ in 0..MESH_UPLOAD_PER_FRAME {
            let Ok(job) = self.mesh_rx.try_recv() else {
                break;
            };
            self.meshing.remove(&job.key);
            if job.mesh.is_empty() {
                if self.gpu_sections.contains(&job.key) {
                    renderer.remove_section(&job.key);
                    self.gpu_sections.remove(&job.key);
                }
                continue;
            }
            renderer.upload_section(job.key, &job.mesh, job.origin);
            self.gpu_sections.insert(job.key);
        }
    }

    /// Fraction of chunks loaded inside the immediate spawn area.
    pub fn load_progress(&self, world: &World, center: ChunkPos) -> f32 {
        let mut total = 0;
        let mut have = 0;
        for dx in -1..=1 {
            for dz in -1..=1 {
                total += 1;
                if world.contains_chunk(ChunkPos::new(center.x + dx, center.z + dz)) {
                    have += 1;
                }
            }
        }
        have as f32 / total as f32
    }
}

fn neighbors_ready(world: &World, pos: ChunkPos) -> bool {
    ChunkPos::NEIGHBORS
        .iter()
        .all(|n| world.contains_chunk(ChunkPos::new(pos.x + n.x, pos.z + n.z)))
}
