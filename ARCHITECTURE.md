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

### World generation (`eldoria-worldgen`)

- Terrain shape: domain-warped continents + erosion + hills + ridged
  mountains, calibrated to the statistical range of the value-noise FBM.
- Vegetation is **clumped**: a low-frequency density channel shapes meadows
  from sparse tufts (~5 %) to thick patches (~57 %) with ferns in the lushest
  spots and a five-flower bouquet; the biome trait receives a `DecorSample`
  (pick / clump / variety hashes) instead of a single uniform sample.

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

- Frame chain: **shadow pass** (2048² depth-only sun cascade, alpha
  tested so leaves cast perforated shadows) → **sky** (fullscreen analytic
  gradient, drifting fbm cloud sheet, sun disc + glow, stars; clears the HDR
  target) → **opaque** → **cutout** → **water** (back-to-front per section)
  → **post** (ACES tonemap, saturation, vignette, screen-space sun bloom,
  underwater tint + refraction wobble) → **egui**.
- The scene renders into an **HDR `rgba16float` target**; the post pass
  resolves it to the sRGB swapchain. Grade parameters live in
  `Globals::post_params`.
- **Sun shadows**: one orthographic cascade (±110 m, texel-snapped in light
  space against shimmer) around the camera, 4-tap PCF in the fragment
  shaders, constant + slope-scaled bias, distance fade, strength rising
  with the sun and vanishing at dusk. Shadowed areas keep 32 % sky light
  as ambient fill.
- Blocks use a **texture array** (one 16×16 layer per tile) — no atlas
  bleeding, trivially extensible. Tiles are generated procedurally at
  startup (`textures.rs`) with clustered palette shading (low-frequency
  value noise + dither, the classic pixel-art look) and a CPU mip chain.
- Per-section world origin is a **push constant** (16 bytes) — no per-chunk
  uniform buffers. wgpu requires opting in twice: the `PUSH_CONSTANTS`
  device feature *and* a non-zero `Limits::max_push_constant_size`
  (default 0). All native backends (Metal, Vulkan, DX12, OpenGL) provide
  them; a unit test cross-checks the WGSL block size against the requested
  limit.
- **Render pass usage scopes** (hardware-only validation): a texture may not
  be a sampled resource and a `DEPTH_STENCIL_WRITE` attachment in the *same*
  render pass. The shadow pass therefore has its own bind group
  (globals + tiles only, never the shadow map) — two unit tests pin both
  the Rust layout and `shadow.wgsl` against ever binding the shadow map.
  Likewise, texture uploads through `Queue::write_texture` must follow
  `validate_linear_texture_data` semantics (row pitch spans *one* array
  layer); a regression test replicates the formula against the generated
  mip data. CI has no adapter, so these checks are the only guard.
- **Wind**: blocks carry a sway weight (`BlockDef::wind`); the mesher packs
  it into the light word's top byte (bottom vertices of plants are rooted,
  tops sway; leaves rustle as whole blocks). The vertex shaders displace
  weighted vertices with a gusting wind field; the shadow pass applies the
  identical displacement so shadows track the foliage.
- WGSL modules are assembled from a shared prelude (`common.wgsl`: Globals,
  light unpacking, wind, noise, tonemap) so the six shaders cannot drift;
  `ShaderSources` embeds them at compile time and hot-reloads from
  `crates/eldoria-render/shaders/` (mtime polling; F5 forces a rebuild).
  The naga validator runs in unit tests, so shader errors are caught in CI
  without a GPU, and the uniform block size is asserted against the Rust
  struct.
- Frustum culling (Gribb–Hartmann planes, positive-vertex AABB test) before
  draw submission.
- **Shadow depth is zero-to-one**: `Mat4::orthographic_rh` already matches
  wgpu's clip convention, so the WGSL compares `sc.z / sc.w` directly. A
  GL-style `*0.5 + 0.5` remap once halved the reference and shadowed the
  whole cascade — a unit test pins the convention. PCF is 9-tap with a
  per-pixel rotated kernel and branch-free (comparison sampling must stay
  in uniform control flow); the cascade follows the camera with texel
  snapping and fades with distance.
- **Directional sun**: terrain/water lighting is a warm key (sun · N,
  shadow-modulated) over a cool sky fill — the contrast that reads as
  "shader pack" instead of flat ambient. Water reflects an analytic sky
  (the same gradient + sun glow the sky shader draws) with Schlick
  fresnel and a tight sun glitter.

### Fluids (`eldoria-app::fluid` + core water levels)

- `BlockId::WATER` is the infinite source (level 8); `WATER_FLOW_1..=8`
  are decaying flows (8 = a falling column). All are replaceable,
  non-collidable liquids sharing the water tile; only the source is an
  item (creative palette).
- The sim runs at 5 Hz on an edit-driven schedule queue: edits schedule a
  cell and its six neighbors, every actual change reschedules its own
  neighborhood, so update waves ripple outward and quiesce (a cell only
  reschedules when its value changes — no timers, no loops). Flow cells
  recompute their level from the strongest horizontal inflow; water pours
  down before spreading sideways at `level - 1` (7-block spread, like
  Minecraft). Worldgen never schedules, so generated oceans stay static.
- The mesher renders sloped surfaces: each liquid corner averages the
  surface heights of the water cells sharing that lattice corner
  (sections compute identical values from their overlapping bundles, so
  shared corners match and the surface is watertight).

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
- **Water physics** (`swim.rs`): exponential-drag velocity model (frame-rate
  stable, never overshoots) — gentle idle sink, jump swims up, sneak kicks
  down, sprint swims faster, hard entries bleed fall speed in half a
  second. Submersion is measured against the real water surface (14/16
  cell height, sampled across the body columns), shallow water just slows
  the stride, and swimming against a wall with jump held clambers out onto
  the shore.
- **View bobbing** (`bobbing.rs`): the walk phase advances with distance
  travelled (footstep frequency follows actual speed), a smoothed
  intensity eases in/out, and a damped spring absorbs landings — camera
  dip proportional to impact velocity. Sprint adds an eased FOV kick.
- Interaction uses a DDA voxel raycast (Amanatides & Woo) with a 5-block
  reach. Placement rays pass *through* replaceable blocks (grass tufts,
  water) so blocks replace the tuft instead of stacking on it; breaking
  a support block pops unsupported plants (cascade, drops included).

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
