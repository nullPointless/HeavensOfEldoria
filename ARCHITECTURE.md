# Architecture

Heavens of Eldoria is organized as a Cargo workspace of six crates with a
strict, acyclic dependency direction:

```
core  ←  worldgen
  ↑  ↖       ↑
  │    world  (dev-dep on worldgen for tests)
  │   ↗   ↑
mesh      world
  ↑         ↑
render ──── ↑ (mesh types only)
  ↑         │
  └──  app ─┘
```

| Crate | Responsibility | Depends on |
| --- | --- | --- |
| `eldoria-core` | Blocks, chunk storage, items, crafting, DDA raycast, swept-AABB physics | – |
| `eldoria-worldgen` | Noise stack, terrain shape, caves, ores, trees, biome trait | core |
| `eldoria-world` | Loaded chunk map + incremental lighting engine | core |
| `eldoria-mesh` | Section meshing: face culling, AO, smooth lighting, cutout/liquid geometry | core |
| `eldoria-render` | wgpu device, pipelines, shaders, procedural texture array, egui pass, frustum culling | core, mesh |
| `eldoria-app` | winit window, fixed-timestep loop, player, streaming, interaction, UI | all of the above |

## Core principles

1. **Purity at the bottom.** `core` and `worldgen` are deterministic,
   side-effect-free functions of their inputs. `worldgen` is `(seed, chunk
   pos) → blocks` — safe to call from any thread, trivially testable, and the
   foundation for future network play or server-side simulation.
2. **No cyclic knowledge.** The mesher never imports the world: it consumes a
   copied 18³ *bundle* (`mesh::MeshInput`) through the `VoxelView` trait.
   This lets the game thread snapshot and workers mesh without locks.
3. **Registries are process-wide singletons.** Voxel ids are stable by
   construction; every subsystem (including generation worker threads) reads
   `core::blocks()` / `core::items()` without plumbing.
4. **No unsafe in game code.** All crates are `#![forbid(unsafe_code)]`.

## World data flow

```
         rayon pool                          main thread              GPU
  ┌─────────────────────┐          ┌──────────────────────────┐   ┌─────────┐
  │ OverworldGenerator   │ ─chunk→  │ World::insert_chunk      │   │         │
  │  (pure noise)        │          │  ├ seed sky columns     │   │         │
  └─────────────────────┘          │  ├ seed emitters         │   │         │
                                   │  └ import/export light   │   │         │
  ┌─────────────────────┐          │        ↓ mark dirty      │   │         │
  │ build_section_mesh   │ ←bundle─ │ MeshInput::from_view     │   │         │
  │  (pure CPU)          │ ─mesh──→ │ upload (budgeted)       │ → │ vb/ib   │
  └─────────────────────┘          └──────────────────────────┘   └─────────┘
```

### Lighting engine (`eldoria-world::lighting`)

Two channels (sky, block), values 0..=15, stored per section with a uniform
fast-path. Semantics follow Minecraft:

- Sky light is seeded column-wise: 15 from above, −1 per attenuating block
  (water −2, leaves −1), 0 under opaque blocks. A full beam propagates
  straight down through air without loss.
- Lateral propagation costs `max(1, opacity)`.
- Edits run the classic add/remove BFS: an over-aggressive removal sweep
  followed by a repair pass seeded from the edited cell's neighbors and
  surviving borders. Re-add sources are re-validated after the sweep to
  avoid resurrecting stale levels.
- A regression test proves **incremental edits converge to exactly the same
  light field as seeding from scratch**.

### Meshing (`eldoria-mesh`)

- A face is emitted only when its neighbor is see-through; streaming-edge
  cells read as stone so the world edge stays closed.
- Per-vertex **ambient occlusion** (3-neighbor corner rule) and **smooth
  lighting** (average of the 4 cells touching the vertex).
- Three passes: opaque, alpha-tested cutout (leaves, crosses, torches) and
  translucent liquid (lowered surface at 14/16).
- Vertex format: section-local position + uv + texture-array layer +
  packed light = 28 bytes.

### Renderer (`eldoria-render`)

- One wgpu surface; per-frame: **sky** (fullscreen analytic gradient, sun
  disc, stars; also clears depth) → **opaque** → **cutout** → **water**
  (back-to-front per section) → **egui**.
- Blocks use a **texture array** (one 16×16 layer per tile) — no atlas
  bleeding, trivially extensible. Tiles are generated procedurally at
  startup (`textures.rs`) with a CPU mip chain.
- Per-section world origin is a **push constant** (16 bytes) — no per-chunk
  uniform buffers. wgpu requires opting in twice: the `PUSH_CONSTANTS`
  device feature *and* a non-zero `Limits::max_push_constant_size`
  (default 0). All native backends (Metal, Vulkan, DX12, OpenGL) provide
  them; a unit test cross-checks the WGSL block size against the requested
  limit.
- `ShaderSources` embeds WGSL at compile time and hot-reloads from
  `crates/eldoria-render/shaders/` (mtime polling; F5 forces a rebuild).
  The naga validator runs in unit tests, so shader errors are caught in CI
  without a GPU.
- Frustum culling (Gribb–Hartmann planes, positive-vertex AABB test) before
  draw submission.

### Streaming (`eldoria-app::chunk_manager`)

- Generation and meshing run on the **rayon** pool; the main thread only
  copies bundles and uploads results (budgeted per frame: 24 gen requests,
  8 inserts, 32 mesh dispatches, 12 uploads).
- Chunks beyond `render_distance + 2` are evicted.
- Dirty tracking is per section (bitmask). Meshing waits until the 4 lateral
  neighbor chunks exist, so border faces are culled correctly; when a chunk
  arrives, its neighbors' border sections are re-marked.

### Simulation (`eldoria-app`)

- Fixed timestep at 60 Hz with a catch-up cap (no death spirals), rendering
  at the display's pace.
- Player physics is swept-AABB per axis against the voxel grid (no tunneling,
  wall-sliding for free), with Minecraft-flavored constants.
- Interaction uses a DDA voxel raycast (Amanatides & Woo) with a 5-block reach.

## Performance notes

- Section storage keeps fully-uniform sections at 2 bytes; light arrays use
  the same trick. Most of the world above ground never allocates.
- Uniform-air sections skip meshing entirely.
- Opaque geometry is drawn front-to-back (early-z friendly), water back-to-front.
- `CullMode::None`: nearly all hidden faces are already eliminated by
  neighbor culling, so backface culling would save little.
- Future work: greedy meshing, per-section buffer reuse, occlusion culling,
  and moving generation/meshing entirely off the main thread's dirty scan.

## Extension points

- **New biome** — implement `worldgen::Biome`, register in
  `Terrain::biome_at`.
- **New block** — append an entry to `core::blocks::build_defs`; add a tile
  painter in `render::textures`.
- **New item / recipe** — `core::item::ItemRegistry::build` and
  `core::crafting::RecipeBook::build` (mind the "specific recipes first"
  ordering rule).
- **Shaders** — edit `crates/eldoria-render/shaders/*.wgsl`; the running
  game picks changes up (F5 or automatic mtime poll).
