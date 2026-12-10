//! Shaped and shapeless crafting recipes with translation-invariant and
//! mirrored matching, exactly like the classic crafting grid.

use std::sync::OnceLock;

use crate::blocks::BlockId;
use crate::item::{ItemId, ItemStack};

/// One crafting recipe.
#[derive(Debug, Clone)]
pub struct Recipe {
    pub output: ItemStack,
    pub kind: RecipeKind,
}

#[derive(Debug, Clone)]
pub enum RecipeKind {
    /// Fixed pattern; cells are row-major, `None` = empty. Matched at any
    /// translation (and mirrored horizontally) within the grid.
    Shaped {
        width: usize,
        height: usize,
        cells: Vec<Option<ItemId>>,
    },
    /// Multiset of ingredients; positions do not matter.
    Shapeless { items: Vec<ItemId> },
}

impl Recipe {
    fn shaped(output: ItemStack, pattern: &[&[Option<ItemId>]]) -> Self {
        let height = pattern.len();
        let width = pattern.first().map_or(0, |r| r.len());
        let mut cells = Vec::with_capacity(width * height);
        for row in pattern {
            assert_eq!(row.len(), width, "shaped pattern rows must be rectangular");
            cells.extend_from_slice(row);
        }
        Self {
            output,
            kind: RecipeKind::Shaped {
                width,
                height,
                cells,
            },
        }
    }

    fn shapeless(output: ItemStack, items: &[ItemId]) -> Self {
        let mut items = items.to_vec();
        items.sort_unstable();
        Self {
            output,
            kind: RecipeKind::Shapeless { items },
        }
    }
}

/// The global recipe book.
#[derive(Debug)]
pub struct RecipeBook {
    recipes: Vec<Recipe>,
}

impl RecipeBook {
    fn build() -> Self {
        let log = ItemId::from_block(BlockId::OAK_LOG).expect("placeable");
        let planks = ItemId::from_block(BlockId::OAK_PLANKS).expect("placeable");
        let table = ItemId::from_block(BlockId::CRAFTING_TABLE).expect("placeable");
        let torch = ItemId::from_block(BlockId::TORCH).expect("placeable");
        let cobble = ItemId::from_block(BlockId::COBBLESTONE).expect("placeable");

        // NOTE: order matters. More specific (multi-item) recipes are
        // registered first so e.g. the mirrored wooden axe — which contains
        // a vertical planks pair — is not shadowed by the sticks recipe.
        let recipes = vec![
            // Pickaxes: XXX / .S. / .S.
            Recipe::shaped(
                ItemStack::new(ItemId::WOODEN_PICKAXE, 1),
                &[
                    &[Some(planks), Some(planks), Some(planks)],
                    &[None, Some(ItemId::STICK), None],
                    &[None, Some(ItemId::STICK), None],
                ],
            ),
            Recipe::shaped(
                ItemStack::new(ItemId::STONE_PICKAXE, 1),
                &[
                    &[Some(cobble), Some(cobble), Some(cobble)],
                    &[None, Some(ItemId::STICK), None],
                    &[None, Some(ItemId::STICK), None],
                ],
            ),
            // Axes: XX / XS / .S   (mirrored variant matches too)
            Recipe::shaped(
                ItemStack::new(ItemId::WOODEN_AXE, 1),
                &[
                    &[Some(planks), Some(planks)],
                    &[Some(planks), Some(ItemId::STICK)],
                    &[None, Some(ItemId::STICK)],
                ],
            ),
            Recipe::shaped(
                ItemStack::new(ItemId::STONE_AXE, 1),
                &[
                    &[Some(cobble), Some(cobble)],
                    &[Some(cobble), Some(ItemId::STICK)],
                    &[None, Some(ItemId::STICK)],
                ],
            ),
            // Shovels: X / S / S
            Recipe::shaped(
                ItemStack::new(ItemId::WOODEN_SHOVEL, 1),
                &[
                    &[Some(planks)],
                    &[Some(ItemId::STICK)],
                    &[Some(ItemId::STICK)],
                ],
            ),
            Recipe::shaped(
                ItemStack::new(ItemId::STONE_SHOVEL, 1),
                &[
                    &[Some(cobble)],
                    &[Some(ItemId::STICK)],
                    &[Some(ItemId::STICK)],
                ],
            ),
            // 2x2 planks -> crafting table.
            Recipe::shaped(
                ItemStack::new(table, 1),
                &[&[Some(planks), Some(planks)], &[Some(planks), Some(planks)]],
            ),
            // Coal over stick -> torches.
            Recipe::shaped(
                ItemStack::new(torch, 4),
                &[&[Some(ItemId::COAL)], &[Some(ItemId::STICK)]],
            ),
            // Two planks stacked vertically -> sticks.
            Recipe::shaped(
                ItemStack::new(ItemId::STICK, 4),
                &[&[Some(planks)], &[Some(planks)]],
            ),
            // Logs -> planks (shapeless).
            Recipe::shapeless(ItemStack::new(planks, 4), &[log]),
        ];

        Self { recipes }
    }

    pub fn recipes(&self) -> &[Recipe] {
        &self.recipes
    }

    /// Find the recipe matching the contents of a `w x h` grid of slots
    /// (row-major). Empty grids match nothing.
    pub fn find(
        &self,
        grid: &[Option<ItemId>],
        width: usize,
        height: usize,
    ) -> Option<&Recipe> {
        if grid.is_empty() || grid.iter().all(|c| c.is_none()) {
            return None;
        }
        assert_eq!(grid.len(), width * height, "grid size mismatch");
        self.recipes
            .iter()
            .find(|r| matches(r, grid, width, height))
    }
}

fn matches(recipe: &Recipe, grid: &[Option<ItemId>], width: usize, height: usize) -> bool {
    match &recipe.kind {
        RecipeKind::Shapeless { items } => {
            let mut present: Vec<ItemId> = grid.iter().filter_map(|c| *c).collect();
            present.sort_unstable();
            // Count comparison via sorted vectors (duplicates preserved).
            let mut want = items.clone();
            want.sort_unstable();
            present == want
        }
        RecipeKind::Shaped {
            width: rw,
            height: rh,
            cells,
        } => {
            if *rw > width || *rh > height {
                return false;
            }
            // Try every translation of the recipe inside the grid.
            for oy in 0..=(height - rh) {
                for ox in 0..=(width - rw) {
                    if shaped_at(cells, *rw, *rh, grid, width, ox, oy, /*mirror:*/ false)
                        || shaped_at(
                            cells, *rw, *rh, grid, width, ox, oy, /*mirror:*/ true,
                        )
                    {
                        return true;
                    }
                }
            }
            false
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn shaped_at(
    cells: &[Option<ItemId>],
    rw: usize,
    rh: usize,
    grid: &[Option<ItemId>],
    gw: usize,
    ox: usize,
    oy: usize,
    mirror: bool,
) -> bool {
    for y in 0..rh {
        for x in 0..rw {
            let rx = if mirror { rw - 1 - x } else { x };
            let want = cells[y * rw + rx];
            let got = grid[(y + oy) * gw + (x + ox)];
            if want != got {
                return false;
            }
        }
    }
    true
}

/// Access the global recipe book (built once, on first use).
pub fn recipes() -> &'static RecipeBook {
    static BOOK: OnceLock<RecipeBook> = OnceLock::new();
    BOOK.get_or_init(RecipeBook::build)
}

/// Convenience wrapper around [`RecipeBook::find`].
pub fn find_recipe(
    grid: &[Option<ItemId>],
    width: usize,
    height: usize,
) -> Option<&'static Recipe> {
    recipes().find(grid, width, height)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::BlockId;

    fn item(b: BlockId) -> ItemId {
        ItemId::from_block(b).unwrap()
    }

    #[test]
    fn shapeless_log_to_planks() {
        let log = item(BlockId::OAK_LOG);
        let grid = [Some(log)];
        assert!(recipes().find(&grid, 1, 1).is_some());

        // Two logs must NOT match (recipe wants exactly one).
        let grid2 = [Some(log), Some(log), None, None];
        assert!(recipes().find(&grid2, 2, 2).is_none());
    }

    #[test]
    fn shaped_translation_invariance() {
        let planks = item(BlockId::OAK_PLANKS);
        let stick = ItemId::STICK;

        // Pickaxe pattern placed in the top-left of a 3x3 grid.
        let mut grid = vec![None; 9];
        grid[0] = Some(planks);
        grid[1] = Some(planks);
        grid[2] = Some(planks);
        grid[4] = Some(stick);
        grid[7] = Some(stick);
        let r = recipes().find(&grid, 3, 3).expect("pickaxe should match");
        assert_eq!(r.output.item, ItemId::WOODEN_PICKAXE);

        // Same pattern translated right by one column in a 2x2 grid.
        let grid = [None, Some(planks), None, Some(planks)];
        let r = recipes()
            .find(&grid, 2, 2)
            .expect("translated sticks pattern");
        assert_eq!(r.output.item, ItemId::STICK);
    }

    #[test]
    fn mirrored_axe_matches() {
        let planks = item(BlockId::OAK_PLANKS);
        let stick = ItemId::STICK;
        let cobble = item(BlockId::COBBLESTONE);

        // Mirrored wooden axe: XX / SX / S.
        let grid = vec![
            Some(planks),
            Some(planks),
            None,
            Some(stick),
            Some(planks),
            None,
            Some(stick),
            None,
            None,
        ];
        let r = recipes()
            .find(&grid, 3, 3)
            .expect("mirrored axe should match");
        assert_eq!(r.output.item, ItemId::WOODEN_AXE);

        // Stone axe, mirrored and placed one column right.
        let grid = vec![
            None,
            Some(cobble),
            Some(cobble),
            None,
            Some(stick),
            Some(cobble),
            None,
            Some(stick),
            None,
        ];
        let r = recipes().find(&grid, 3, 3).expect("stone axe should match");
        assert_eq!(r.output.item, ItemId::STONE_AXE);
    }

    #[test]
    fn sticks_pattern_is_vertical() {
        let planks = item(BlockId::OAK_PLANKS);
        // Horizontal pair must not match the vertical stick recipe.
        let grid = [Some(planks), Some(planks), None, None];
        assert!(recipes().find(&grid, 2, 2).is_none());
        // Vertical pair must.
        let grid = [Some(planks), None, Some(planks), None];
        let r = recipes()
            .find(&grid, 2, 2)
            .expect("vertical planks -> sticks");
        assert_eq!(r.output.item, ItemId::STICK);
        assert_eq!(r.output.count, 4);
    }

    #[test]
    fn torch_recipe() {
        let torch = item(BlockId::TORCH);
        let grid = vec![
            Some(ItemId::COAL),
            None,
            None,
            Some(ItemId::STICK),
            None,
            None,
            None,
            None,
            None,
        ];
        let r = recipes().find(&grid, 3, 3).expect("coal over stick");
        assert_eq!(r.output.item, torch);
        assert_eq!(r.output.count, 4);
    }

    #[test]
    fn empty_grid_matches_nothing() {
        let grid = [None::<ItemId>; 9];
        assert!(recipes().find(&grid, 3, 3).is_none());
    }
}
