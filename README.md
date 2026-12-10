<div align="center">

# Heavens of Eldoria

**An open-source voxel world, crafted in pure Rust.**

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

*A love letter to the blocky worlds we grew up in — built by the community, for the community, free from corporate ownership.*

</div>

---

Heavens of Eldoria is a Minecraft-inspired voxel game engine and client written
entirely in Rust, on a custom [wgpu](https://wgpu.rs) renderer. It is designed
from first principles for **long-term maintainability**: a six-crate
architecture with strict dependency direction, deterministic world generation,
an incremental flood-fill lighting engine, and WGSL shaders with hot-reload.

## Status — v0.1 "First Light"

- [x] Professional 6-crate architecture (see [ARCHITECTURE.md](ARCHITECTURE.md))
- [x] Infinite procedural terrain: continents, hills, ridged mountains, erosion, domain warping
- [x] Spaghetti caves and coal/iron ore veins
- [x] Deterministic, seamless trees and vegetation (no chunk-border artifacts)
- [x] Minecraft-style flood-fill lighting: sky + block channels, torch light, per-vertex smooth lighting & ambient occlusion
- [x] Day/night cycle with sun disc, dusk gradients and stars
- [x] Water with waves, translucency and underwater fog
- [x] Timed mining with tool tiers, block drops, inventory and crafting (2×2 and 3×3)
- [x] Creative mode (default) and survival-lite mode
- [x] Chunk streaming on background threads, frustum culling, budgeted GPU uploads
- [x] WGSL shader pipeline with naga validation in CI and hot-reload (F5)
- [x] 107 unit tests, clippy-clean, zero unsafe in game code

## Quick start

```bash
git clone https://github.com/nullPointless/HeavensOfEldoria.git
cd HeavensOfEldoria

# Run (release is strongly recommended for gameplay)
cargo run --release

# Custom seed and render distance
cargo run --release -- --seed 12345 --render-distance 12
```

**Requirements:** a desktop GPU with Vulkan / Metal / DirectX 12 support and a
Rust toolchain (1.82+).

## Controls

| Input | Action |
| --- | --- |
| `W A S D` | Move |
| `Space` | Jump / swim / fly up |
| `Shift` | Sneak / fly down |
| `Ctrl` | Sprint |
| `F` | Toggle flight |
| `G` | Toggle Creative / Survival |
| `E` | Inventory / creative palette |
| Left mouse | Mine (hold) |
| Right mouse | Place block / use crafting table |
| `1`–`9`, `0`, wheel | Hotbar |
| `F3` | Debug overlay |
| `F5` | Reload shaders |
| `F11` | Fullscreen |
| `Esc` | Pause / close screens |

## Gameplay

The default mode is **Creative**: instant mining, flight, and a full palette
of blocks and tools (press `E`). Switch to **Survival** with `G` for timed
mining with tool tiers, block drops and crafting:

- Punch a tree → craft **planks** → craft **sticks** and a **crafting table**
- Mine stone with a **wooden pickaxe** for cobblestone
- Find **coal**, craft **torches** (they light up caves — the lighting engine
  propagates their glow)
- Stone tools mine faster and unlock iron ore

## Project layout

```
crates/
├── eldoria-core       # Data model: blocks, chunks, items, crafting, physics
├── eldoria-worldgen   # Deterministic terrain, caves, ores, trees, biomes
├── eldoria-world      # Chunk storage + incremental flood-fill lighting
├── eldoria-mesh       # CPU meshing: culling, AO, smooth light, water
├── eldoria-render     # wgpu renderer, WGSL shaders, procedural textures
└── eldoria-app        # Game client: window, input, streaming, UI
```

Full design docs: [ARCHITECTURE.md](ARCHITECTURE.md)

## Contributing

Issues and pull requests are very welcome! The project follows
[conventional commits](https://www.conventionalcommits.org/), `rustfmt` and
`clippy -D warnings`. The ready-made CI pipeline lives at
[`docs/ci.workflow.example.yml`](docs/ci.workflow.example.yml) — copy it to
`.github/workflows/ci.yml` to enable it on your fork (or grant the push
token the `workflow` scope). See [CONTRIBUTING.md](CONTRIBUTING.md).

## Roadmap

- More biomes (the `Biome` trait is the extension point)
- Furnace, smelting and item entities
- Persistence (world saves) and multiplayer-friendly command layer
- Greedy meshing and GPU-driven chunk uploads
- Mobs, health and full survival mode
- Modding API over the registries

## License

[MIT](LICENSE) — free forever. This project exists to prove that open,
community-owned voxel worlds can be just as magical.
