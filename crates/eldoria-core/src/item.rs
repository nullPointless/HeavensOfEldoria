//! Items, tools, stacks and the player inventory.
//!
//! Items are either pure items (`stick`, `coal`, tools, ...) or *block
//! items* which place a specific block. Block items use the tagged range
//! `0x8000..` of the id space so the mapping is trivial and allocation-free:
//! [`ItemId::from_block`] / [`ItemId::to_block`].

use std::sync::OnceLock;

use crate::blocks::{blocks, BlockId, Tile, ToolKind};

const BLOCK_ITEM_FLAG: u16 = 0x8000;

/// A stable handle to an item type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ItemId(u16);

impl ItemId {
    pub const STICK: ItemId = ItemId(0);
    pub const COAL: ItemId = ItemId(1);
    pub const RAW_IRON: ItemId = ItemId(2);
    pub const WOODEN_PICKAXE: ItemId = ItemId(3);
    pub const STONE_PICKAXE: ItemId = ItemId(4);
    pub const WOODEN_AXE: ItemId = ItemId(5);
    pub const STONE_AXE: ItemId = ItemId(6);
    pub const WOODEN_SHOVEL: ItemId = ItemId(7);
    pub const STONE_SHOVEL: ItemId = ItemId(8);

    /// Item id that places `block`. Returns `None` for non-placeable blocks
    /// (air and flowing water; the `WATER` source is placeable in creative).
    pub fn from_block(block: BlockId) -> Option<ItemId> {
        match block {
            BlockId::AIR => None,
            other if crate::blocks::water_level(other).is_some() && other != BlockId::WATER => {
                None
            }
            other => Some(ItemId(BLOCK_ITEM_FLAG | other.0)),
        }
    }

    /// Unchecked variant used inside registry construction.
    pub(crate) fn from_block_unchecked(block: BlockId) -> ItemId {
        debug_assert!(ItemId::from_block(block).is_some());
        ItemId(BLOCK_ITEM_FLAG | block.0)
    }

    /// The block this item places, if any.
    pub fn to_block(self) -> Option<BlockId> {
        if self.0 & BLOCK_ITEM_FLAG != 0 {
            Some(BlockId(self.0 & !BLOCK_ITEM_FLAG))
        } else {
            None
        }
    }

    /// Pure-item id by registry index (used by the creative palette).
    pub fn from_index(index: u16) -> Option<ItemId> {
        (index <= Self::STONE_SHOVEL.0).then_some(ItemId(index))
    }
}

/// A tool's behavioral profile.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToolDef {
    pub kind: ToolKind,
    /// 1 = wood, 2 = stone. Gates which blocks drop.
    pub tier: u8,
    /// Mining speed multiplier when applied to the matching block class.
    pub speed: f32,
}

/// Static description of an item type.
#[derive(Debug, Clone)]
pub struct ItemDef {
    pub name: String,
    /// Human-readable label for tooltips.
    pub display: String,
    pub stack_size: u8,
    pub tool: Option<ToolDef>,
    pub block: Option<BlockId>,
    pub icon: Tile,
}

impl ItemDef {
    fn new(name: &str, display: &str, icon: Tile) -> Self {
        Self {
            name: name.to_owned(),
            display: display.to_owned(),
            stack_size: 64,
            tool: None,
            block: None,
            icon,
        }
    }

    fn tool(name: &str, display: &str, icon: Tile, tool: ToolDef) -> Self {
        let mut d = Self::new(name, display, icon);
        d.tool = Some(tool);
        d.stack_size = 1;
        d
    }

    /// Lazily build the human label of a block item from its block name.
    fn from_block(block: BlockId) -> Self {
        let bdef = blocks().get(block);
        let mut d = Self::new(bdef.name, &title_case(bdef.name), bdef.icon);
        d.block = Some(block);
        d
    }
}

fn title_case(snake: &str) -> String {
    snake
        .split('_')
        .map(|word| {
            let mut c = word.chars();
            match c.next() {
                Some(first) => first.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Immutable registry of all items (pure items plus block items).
#[derive(Debug)]
pub struct ItemRegistry {
    pure: Vec<ItemDef>,
    /// Lazily materialized defs for block items (index = block id).
    block_items: Vec<Option<ItemDef>>,
}

impl ItemRegistry {
    fn build() -> Self {
        let pick = ToolDef {
            kind: ToolKind::Pickaxe,
            tier: 1,
            speed: 2.0,
        };
        let stone_pick = ToolDef {
            kind: ToolKind::Pickaxe,
            tier: 2,
            speed: 4.0,
        };
        let axe = ToolDef {
            kind: ToolKind::Axe,
            tier: 1,
            speed: 2.0,
        };
        let stone_axe = ToolDef {
            kind: ToolKind::Axe,
            tier: 2,
            speed: 4.0,
        };
        let shovel = ToolDef {
            kind: ToolKind::Shovel,
            tier: 1,
            speed: 2.0,
        };
        let stone_shovel = ToolDef {
            kind: ToolKind::Shovel,
            tier: 2,
            speed: 4.0,
        };

        let pure = vec![
            ItemDef::new("stick", "Stick", Tile::Stick),
            ItemDef::new("coal", "Coal", Tile::CoalIcon),
            ItemDef::new("raw_iron", "Raw Iron", Tile::RawIronIcon),
            ItemDef::tool(
                "wooden_pickaxe",
                "Wooden Pickaxe",
                Tile::WoodenPickaxe,
                pick,
            ),
            ItemDef::tool(
                "stone_pickaxe",
                "Stone Pickaxe",
                Tile::StonePickaxe,
                stone_pick,
            ),
            ItemDef::tool("wooden_axe", "Wooden Axe", Tile::WoodenAxe, axe),
            ItemDef::tool("stone_axe", "Stone Axe", Tile::StoneAxe, stone_axe),
            ItemDef::tool("wooden_shovel", "Wooden Shovel", Tile::WoodenShovel, shovel),
            ItemDef::tool(
                "stone_shovel",
                "Stone Shovel",
                Tile::StoneShovel,
                stone_shovel,
            ),
        ];

        let block_items = (0..blocks().len() as u16)
            .map(|id| {
                let block = BlockId(id);
                ItemId::from_block(block)
                    .map(|item| ItemDef::from_block(item.to_block().expect("tagged item")))
            })
            .collect();

        Self { pure, block_items }
    }

    pub fn def(&self, id: ItemId) -> Option<&ItemDef> {
        match id.to_block() {
            Some(block) => self.block_items.get(block.0 as usize)?.as_ref(),
            None => self.pure.get(id.0 as usize),
        }
    }

    pub fn display(&self, id: ItemId) -> &str {
        self.def(id).map(|d| d.display.as_str()).unwrap_or("???")
    }

    pub fn icon(&self, id: ItemId) -> Tile {
        self.def(id).map(|d| d.icon).unwrap_or(Tile::Stone)
    }

    pub fn stack_size(&self, id: ItemId) -> u8 {
        self.def(id).map(|d| d.stack_size).unwrap_or(64)
    }

    pub fn tool(&self, id: ItemId) -> Option<ToolDef> {
        self.def(id).and_then(|d| d.tool)
    }

    /// All pure (non-block) items, in registry order.
    pub fn pure_items(&self) -> &[ItemDef] {
        &self.pure
    }
}

/// Access the global item registry (built once, on first use).
pub fn items() -> &'static ItemRegistry {
    static REGISTRY: OnceLock<ItemRegistry> = OnceLock::new();
    REGISTRY.get_or_init(ItemRegistry::build)
}

/// A stack of one item type. `count` is always 1..=255.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ItemStack {
    pub item: ItemId,
    pub count: u8,
}

impl ItemStack {
    pub fn new(item: ItemId, count: u8) -> Self {
        debug_assert!(count >= 1);
        Self { item, count }
    }

    pub fn one(item: ItemId) -> Self {
        Self::new(item, 1)
    }
}

/// Tool data an item carries, if any (convenience lookup).
pub fn item_tool(item: ItemId) -> Option<ToolDef> {
    items().tool(item)
}

/// A fixed-size inventory of item slots (index 0..8 is the hotbar).
#[derive(Debug, Clone)]
pub struct Inventory {
    pub slots: Vec<Option<ItemStack>>,
}

impl Inventory {
    pub fn new(size: usize) -> Self {
        Self {
            slots: vec![None; size],
        }
    }

    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.iter().all(|s| s.is_none())
    }

    pub fn get(&self, index: usize) -> Option<ItemStack> {
        self.slots[index]
    }

    pub fn set(&mut self, index: usize, stack: Option<ItemStack>) {
        self.slots[index] = stack;
    }

    /// Total number of `item` across all slots.
    pub fn count(&self, item: ItemId) -> u32 {
        self.slots
            .iter()
            .filter_map(|s| *s)
            .filter(|s| s.item == item)
            .map(|s| s.count as u32)
            .sum()
    }

    /// Add a stack, merging into partial stacks first. Returns the leftover
    /// count that did not fit (0 = everything stored).
    pub fn add(&mut self, stack: ItemStack) -> u8 {
        let max = items().stack_size(stack.item);
        let mut remaining = stack.count;

        // Pass 1: top up existing partial stacks.
        for slot in self.slots.iter_mut() {
            if remaining == 0 {
                break;
            }
            if let Some(s) = slot {
                if s.item == stack.item && s.count < max {
                    let room = max - s.count;
                    let moved = room.min(remaining);
                    s.count += moved;
                    remaining -= moved;
                }
            }
        }

        // Pass 2: fill empty slots.
        for slot in self.slots.iter_mut() {
            if remaining == 0 {
                break;
            }
            if slot.is_none() {
                let moved = max.min(remaining);
                *slot = Some(ItemStack::new(stack.item, moved));
                remaining -= moved;
            }
        }

        remaining
    }

    /// Remove one item from a specific slot, if present.
    pub fn take_one(&mut self, index: usize) -> Option<ItemId> {
        let slot = self.slots.get_mut(index)?;
        match slot {
            Some(s) => {
                let item = s.item;
                s.count -= 1;
                if s.count == 0 {
                    *slot = None;
                }
                Some(item)
            }
            None => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::BlockId;

    #[test]
    fn block_item_roundtrip() {
        assert_eq!(
            ItemId::from_block(BlockId::STONE).unwrap().to_block(),
            Some(BlockId::STONE)
        );
        assert_eq!(ItemId::from_block(BlockId::AIR), None);
        assert_eq!(ItemId::from_block(BlockId::WATER_FLOW_3), None);
        assert_eq!(ItemId::from_block(BlockId::WATER_FLOW_8), None);
        // The water source is placeable (creative palette).
        assert!(ItemId::from_block(BlockId::WATER).is_some());
        assert_eq!(ItemId::STICK.to_block(), None);
    }

    #[test]
    fn registry_has_defs_for_all_items() {
        let r = items();
        for id in [
            ItemId::STICK,
            ItemId::COAL,
            ItemId::RAW_IRON,
            ItemId::STONE_SHOVEL,
        ] {
            assert!(r.def(id).is_some(), "missing def for pure item {id:?}");
        }
        for block in [BlockId::STONE, BlockId::TORCH, BlockId::POPPY] {
            if let Some(item) = ItemId::from_block(block) {
                assert!(
                    r.def(item).is_some(),
                    "missing def for block item {block:?}"
                );
            }
        }
    }

    #[test]
    fn inventory_merge_and_overflow() {
        let mut inv = Inventory::new(4);
        let stone = ItemId::from_block(BlockId::STONE).unwrap();
        assert_eq!(inv.add(ItemStack::new(stone, 64)), 0);
        assert_eq!(inv.add(ItemStack::new(stone, 64)), 0);
        assert_eq!(inv.add(ItemStack::new(stone, 64)), 0);
        assert_eq!(inv.add(ItemStack::new(stone, 64)), 0);
        // Full: next stack does not fit at all.
        assert_eq!(inv.add(ItemStack::new(stone, 1)), 1);
        assert_eq!(inv.count(stone), 256);
    }

    #[test]
    fn inventory_respects_stack_size() {
        let mut inv = Inventory::new(9);
        let pick = ItemId::STONE_PICKAXE;
        // Tools stack to 1 per slot, but more tools get their own slots.
        assert_eq!(inv.add(ItemStack::new(pick, 3)), 0);
        assert_eq!(inv.count(pick), 3);
        assert_eq!(inv.get(0).unwrap().count, 1);
        // Fill the remaining slots.
        assert_eq!(inv.add(ItemStack::new(pick, 6)), 0);
        // Inventory full: the last tool does not fit.
        assert_eq!(inv.add(ItemStack::new(pick, 1)), 1);
        assert_eq!(inv.count(pick), 9);
    }

    #[test]
    fn take_one_empties_slot() {
        let mut inv = Inventory::new(2);
        let stone = ItemId::from_block(BlockId::STONE).unwrap();
        inv.set(0, Some(ItemStack::new(stone, 1)));
        assert_eq!(inv.take_one(0), Some(stone));
        assert_eq!(inv.take_one(0), None);
        assert_eq!(inv.get(0), None);
    }
}
