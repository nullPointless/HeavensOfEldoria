# Contributing to Heavens of Eldoria

Thank you for wanting to help build an open voxel world!

## Getting started

1. Fork & clone, then `cargo run --release` to make sure everything works.
2. Pick an issue (or open one describing what you want to build).
3. Small, focused pull requests win.

## Ground rules

- **Style**: `cargo fmt` before committing; CI enforces it
  (see `docs/ci.workflow.example.yml` for the pipeline).
- **Lints**: `cargo clippy --workspace --all-targets -- -D warnings` must pass.
- **Tests**: new logic in `core`, `worldgen`, `world`, `mesh` and the app's
  pure modules comes with unit tests. Lighting changes especially benefit
  from convergence tests (incremental edits must equal a fresh relight).
- **Commits**: [conventional commits](https://www.conventionalcommits.org/)
  (`feat:`, `fix:`, `docs:`, `refactor:`, `test:`, `chore:`).
- **No unsafe** in the game crates.

## Architecture invariants

Before touching code, skim [ARCHITECTURE.md](ARCHITECTURE.md). The short
version:

- `core` and `worldgen` stay pure (no I/O, no globals beyond the registries).
- The mesher consumes `VoxelView` snapshots, never the live world.
- Block ids are append-only; never re-order or renumber existing ids.
- Recipes are ordered most-specific-first in the book.

## Adding content

- **Block**: add the definition in `eldoria-core/src/blocks.rs`, a tile
  painter in `eldoria-render/src/textures.rs`, and — if placeable — an entry
  in the creative palette follows automatically.
- **Biome**: implement the `Biome` trait in `eldoria-worldgen`.
- **Recipe**: append to `RecipeBook::build` (mind the ordering note).
