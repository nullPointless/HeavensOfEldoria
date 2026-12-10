//! Block definitions and the process-wide block registry.
//!
//! Block ids are assigned once and never re-ordered: terrain data in saves
//! refers to them numerically. Adding a block means appending one entry in
//! [`BlockRegistry::build`]; everything downstream (meshing, physics,
//! lighting, worldgen) reads properties from the registry.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::item::{ItemId, ToolDef};

/// A stable handle to a block type. `0` is always air.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct BlockId(pub u16);

impl BlockId {
    pub const AIR: BlockId = BlockId(0);
    pub const STONE: BlockId = BlockId(1);
    pub const GRASS_BLOCK: BlockId = BlockId(2);
    pub const DIRT: BlockId = BlockId(3);
    pub const SAND: BlockId = BlockId(4);
    pub const COBBLESTONE: BlockId = BlockId(5);
    pub const BEDROCK: BlockId = BlockId(6);
    pub const WATER: BlockId = BlockId(7);
    pub const OAK_LOG: BlockId = BlockId(8);
    pub const OAK_LEAVES: BlockId = BlockId(9);
    pub const OAK_PLANKS: BlockId = BlockId(10);
    pub const CRAFTING_TABLE: BlockId = BlockId(11);
    pub const COAL_ORE: BlockId = BlockId(12);
    pub const IRON_ORE: BlockId = BlockId(13);
    pub const TORCH: BlockId = BlockId(14);
    pub const TALL_GRASS: BlockId = BlockId(15);
    pub const POPPY: BlockId = BlockId(16);
    pub const DANDELION: BlockId = BlockId(17);
    pub const FERN: BlockId = BlockId(18);
    pub const AZURE_BLUET: BlockId = BlockId(19);
    pub const CORNFLOWER: BlockId = BlockId(20);
    pub const OXEYE_DAISY: BlockId = BlockId(21);
    // Flowing water: level 1 (trickle) .. level 8 (falling column).
    // `WATER` (id 7) is the infinite source; these decay without support.
    // Keep the ids contiguous — `water_level` relies on the range.
    pub const WATER_FLOW_1: BlockId = BlockId(22);
    pub const WATER_FLOW_2: BlockId = BlockId(23);
    pub const WATER_FLOW_3: BlockId = BlockId(24);
    pub const WATER_FLOW_4: BlockId = BlockId(25);
    pub const WATER_FLOW_5: BlockId = BlockId(26);
    pub const WATER_FLOW_6: BlockId = BlockId(27);
    pub const WATER_FLOW_7: BlockId = BlockId(28);
    pub const WATER_FLOW_8: BlockId = BlockId(29);
}

/// The flow level of a water block: `WATER` (the source) is level 8,
/// `WATER_FLOW_1..=8` carry their own level. `None` for dry blocks.
pub fn water_level(id: BlockId) -> Option<u8> {
    match id {
        BlockId::WATER => Some(8),
        BlockId(b) if (22..=29).contains(&b) => Some(b as u8 - 21),
        _ => None,
    }
}

/// Whether `id` is any water (source or flow).
pub fn is_water(id: BlockId) -> bool {
    water_level(id).is_some()
}

/// The flow block for `level` (1..=8). Level 8 is the falling column;
/// the infinite source is always `WATER`.
pub fn flow_block(level: u8) -> BlockId {
    BlockId(21 + level.clamp(1, 8) as u16)
}

/// Visual surface height (0..1) of a water cell of `level` when no water
/// sits above it. Sources and falling columns reach 14/16 like Minecraft;
/// the level scales down to a shallow trickle.
pub fn water_surface(level: u8) -> f32 {
    if level >= 8 {
        14.0 / 16.0
    } else {
        (0.125 + 0.75 * (level as f32 / 8.0)).max(0.125)
    }
}

/// How a block is rendered by the mesher.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderType {
    /// Full opaque cube.
    Opaque,
    /// Cube with alpha-tested texels (leaves).
    Cutout,
    /// Translucent liquid surface.
    Liquid,
    /// Two crossed quads (torch, vegetation).
    Cross,
}

/// Tool classes used for mining speed and drop requirements.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolKind {
    Pickaxe,
    Axe,
    Shovel,
}

/// What a tool must satisfy for the block to drop anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolUse {
    pub kind: ToolKind,
    /// Minimum tool tier required for the block to drop (0 = any tool).
    pub min_tier: u8,
}

/// Interaction triggered by using (right-click) a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interaction {
    OpenCraftingGrid,
}

/// A texture tile. Rendered procedurally by `eldoria-render`; the enum is
/// defined here so the core data model can reference it without a render
/// dependency.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u16)]
pub enum Tile {
    GrassTop,
    GrassSide,
    Dirt,
    Stone,
    Cobblestone,
    Sand,
    Bedrock,
    OakLogSide,
    OakLogTop,
    OakLeaves,
    OakPlanks,
    CraftingTableTop,
    CraftingTableSide,
    CoalOre,
    IronOre,
    Water,
    Torch,
    TallGrass,
    Poppy,
    Dandelion,
    Fern,
    AzureBluet,
    Cornflower,
    OxeyeDaisy,
    // Item icons (not used on block faces).
    Stick,
    CoalIcon,
    RawIronIcon,
    WoodenPickaxe,
    StonePickaxe,
    WoodenAxe,
    StoneAxe,
    WoodenShovel,
    StoneShovel,
}

impl Tile {
    pub const ALL: [Tile; 33] = [
        Tile::GrassTop,
        Tile::GrassSide,
        Tile::Dirt,
        Tile::Stone,
        Tile::Cobblestone,
        Tile::Sand,
        Tile::Bedrock,
        Tile::OakLogSide,
        Tile::OakLogTop,
        Tile::OakLeaves,
        Tile::OakPlanks,
        Tile::CraftingTableTop,
        Tile::CraftingTableSide,
        Tile::CoalOre,
        Tile::IronOre,
        Tile::Water,
        Tile::Torch,
        Tile::TallGrass,
        Tile::Poppy,
        Tile::Dandelion,
        Tile::Fern,
        Tile::AzureBluet,
        Tile::Cornflower,
        Tile::OxeyeDaisy,
        Tile::Stick,
        Tile::CoalIcon,
        Tile::RawIronIcon,
        Tile::WoodenPickaxe,
        Tile::StonePickaxe,
        Tile::WoodenAxe,
        Tile::StoneAxe,
        Tile::WoodenShovel,
        Tile::StoneShovel,
    ];

    /// Index into the texture array (must match the `ALL` ordering).
    pub fn layer(self) -> u32 {
        self as u32
    }
}

/// Static description of one block type.
#[derive(Debug, Clone)]
pub struct BlockDef {
    pub id: BlockId,
    pub name: &'static str,
    pub render: RenderType,
    /// Participates in collision.
    pub collidable: bool,
    /// Full opaque cube: hides neighboring faces and fully stops light.
    pub opaque: bool,
    /// Faces against the same block type are hidden (leaves, water).
    pub cull_same: bool,
    /// Additional light attenuation when light passes through (water).
    pub opacity: u8,
    /// Emitted light level 0..=15.
    pub light_emission: u8,
    /// Base break time in seconds (scaled by tool). Negative = unbreakable.
    pub hardness: f32,
    /// Tool requirement for the block to drop its item.
    pub tool: Option<ToolUse>,
    /// Item dropped when broken (after tool checks).
    pub drop: Option<ItemId>,
    /// Can be replaced when placing a block into it (air, water, grass tufts).
    pub replaceable: bool,
    /// Behavior when "used" (right-click).
    pub interaction: Option<Interaction>,
    /// Face tiles in the order [Top, Bottom, East, West, South, North].
    pub tiles: [Tile; 6],
    /// Tile used for inventory icons.
    pub icon: Tile,
    /// How much the wind sways this block's vertices (0 = rigid, 1 = full
    /// sway). Grass and flowers sway from their base; leaves rustle as a
    /// whole block. Consumed by the mesher as a per-vertex weight.
    pub wind: f32,
}

impl BlockDef {
    /// True if the block can be targeted by the mining raycast.
    pub fn targetable(&self) -> bool {
        self.hardness >= 0.0 && self.id != BlockId::AIR
    }

    /// True if light from the sun is fully blocked by this block.
    pub fn blocks_light(&self) -> bool {
        self.opaque
    }

    /// Item produced when broken with the given tool (if any). A tool
    /// requirement with `min_tier == 0` only affects speed, not drops.
    pub fn drop_for(&self, tool: Option<&ToolDef>) -> Option<ItemId> {
        let drop = self.drop?;
        match &self.tool {
            None | Some(ToolUse { min_tier: 0, .. }) => Some(drop),
            Some(req) => {
                let held = tool?;
                if held.kind == req.kind && held.tier >= req.min_tier {
                    Some(drop)
                } else {
                    None
                }
            }
        }
    }

    /// Time in seconds to break this block with the held tool.
    pub fn break_time(&self, tool: Option<&ToolDef>) -> f32 {
        debug_assert!(self.targetable());
        if self.hardness <= 0.0 {
            return 0.0;
        }
        let mut speed = 1.0;
        if let Some(t) = tool {
            if Some(t.kind) == self.tool.map(|u| u.kind) {
                speed = t.speed;
            }
        }
        // Wrong tool class on a tool-gated block is punished, Minecraft-style.
        let gated = self.tool.map(|u| u.min_tier > 0).unwrap_or(false);
        let correct = tool.is_some_and(|t| Some(t.kind) == self.tool.map(|u| u.kind));
        if gated && !correct {
            self.hardness * 5.0
        } else {
            self.hardness * 1.5 / speed
        }
    }
}

/// Builder for [`BlockDef`] with sane defaults for a solid opaque cube.
#[must_use = "block builders do nothing until registered"]
pub struct BlockBuilder(BlockDef);

impl BlockBuilder {
    fn new(id: BlockId, name: &'static str) -> Self {
        let tile = Tile::Stone;
        Self(BlockDef {
            id,
            name,
            render: RenderType::Opaque,
            collidable: true,
            opaque: true,
            cull_same: false,
            opacity: 0,
            light_emission: 0,
            hardness: 1.0,
            tool: None,
            drop: None,
            replaceable: false,
            interaction: None,
            tiles: [tile; 6],
            icon: tile,
            wind: 0.0,
        })
    }

    fn render(mut self, r: RenderType) -> Self {
        self.0.render = r;
        self
    }

    fn no_collide(mut self) -> Self {
        self.0.collidable = false;
        self
    }

    fn transparent(mut self) -> Self {
        self.0.opaque = false;
        self
    }

    fn cull_same(mut self) -> Self {
        self.0.cull_same = true;
        self
    }

    fn opacity(mut self, o: u8) -> Self {
        self.0.opacity = o;
        self
    }

    fn light(mut self, l: u8) -> Self {
        self.0.light_emission = l;
        self
    }

    fn hardness(mut self, h: f32) -> Self {
        self.0.hardness = h;
        self
    }

    fn tool(mut self, kind: ToolKind, min_tier: u8) -> Self {
        self.0.tool = Some(ToolUse { kind, min_tier });
        self
    }

    fn replaceable(mut self) -> Self {
        self.0.replaceable = true;
        self
    }

    fn interact(mut self, i: Interaction) -> Self {
        self.0.interaction = Some(i);
        self
    }

    /// Wind sway weight (0 = rigid, 1 = full sway).
    fn wind(mut self, w: f32) -> Self {
        self.0.wind = w.clamp(0.0, 1.0);
        self
    }

    /// Same tile on all faces.
    fn tile(mut self, t: Tile) -> Self {
        self.0.tiles = [t; 6];
        self.0.icon = t;
        self
    }

    /// Top / bottom / side tiles.
    fn tile_tbs(mut self, top: Tile, bottom: Tile, side: Tile) -> Self {
        self.0.tiles = [top, bottom, side, side, side, side];
        self.0.icon = side;
        self
    }

    /// Top / bottom / east-west / north-south tiles.
    fn tile_tbewns(mut self, top: Tile, bottom: Tile, ew: Tile, ns: Tile) -> Self {
        self.0.tiles = [top, bottom, ew, ew, ns, ns];
        self.0.icon = ns;
        self
    }

    fn icon(mut self, t: Tile) -> Self {
        self.0.icon = t;
        self
    }
}

/// Immutable, thread-safe registry of all block types.
#[derive(Debug)]
pub struct BlockRegistry {
    defs: Vec<BlockDef>,
    by_name: HashMap<&'static str, BlockId>,
}

impl BlockRegistry {
    fn build() -> Self {
        let mut defs = build_defs();
        finalize_drops(&mut defs);
        debug_assert_eq!(
            defs.len(),
            defs.iter()
                .map(|d| d.id.0 as usize)
                .max()
                .map_or(0, |m| m + 1)
        );
        let by_name = defs
            .iter()
            .map(|d| (d.name, d.id))
            .collect::<HashMap<_, _>>();
        Self { defs, by_name }
    }

    pub fn get(&self, id: BlockId) -> &BlockDef {
        &self.defs[id.0 as usize]
    }

    pub fn try_get(&self, id: BlockId) -> Option<&BlockDef> {
        self.defs.get(id.0 as usize)
    }

    pub fn by_name(&self, name: &str) -> Option<BlockId> {
        self.by_name.get(name).copied()
    }

    pub fn len(&self) -> usize {
        self.defs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.defs.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &BlockDef> {
        self.defs.iter()
    }
}

/// Access the global block registry (built once, on first use).
pub fn blocks() -> &'static BlockRegistry {
    static REGISTRY: OnceLock<BlockRegistry> = OnceLock::new();
    REGISTRY.get_or_init(BlockRegistry::build)
}

// ---------------------------------------------------------------------------
// The full v1 block table.
// ---------------------------------------------------------------------------

fn build_defs() -> Vec<BlockDef> {
    let mut defs: Vec<BlockDef> = Vec::with_capacity(18);
    let mut push = |b: BlockBuilder| {
        defs.push(b.0);
    };

    use Tile::*;
    push(
        BlockBuilder::new(BlockId::AIR, "air")
            .render(RenderType::Cross)
            .no_collide()
            .transparent()
            .replaceable()
            .hardness(0.0),
    );
    push(
        BlockBuilder::new(BlockId::STONE, "stone")
            .hardness(1.5)
            .tool(ToolKind::Pickaxe, 1)
            .tile(Stone),
    );
    push(
        BlockBuilder::new(BlockId::GRASS_BLOCK, "grass_block")
            .hardness(0.6)
            .tool(ToolKind::Shovel, 0)
            .tile_tbs(GrassTop, Dirt, GrassSide)
            .icon(GrassSide),
    );
    push(
        BlockBuilder::new(BlockId::DIRT, "dirt")
            .hardness(0.5)
            .tool(ToolKind::Shovel, 0)
            .tile(Dirt),
    );
    push(
        BlockBuilder::new(BlockId::SAND, "sand")
            .hardness(0.5)
            .tool(ToolKind::Shovel, 0)
            .tile(Sand),
    );
    push(
        BlockBuilder::new(BlockId::COBBLESTONE, "cobblestone")
            .hardness(2.0)
            .tool(ToolKind::Pickaxe, 1)
            .tile(Cobblestone),
    );
    push(
        BlockBuilder::new(BlockId::BEDROCK, "bedrock")
            .hardness(-1.0)
            .tile(Bedrock),
    );
    push(
        BlockBuilder::new(BlockId::WATER, "water")
            .render(RenderType::Liquid)
            .no_collide()
            .transparent()
            .cull_same()
            .opacity(2)
            .hardness(-1.0)
            .replaceable()
            .tile(Water),
    );
    push(
        BlockBuilder::new(BlockId::OAK_LOG, "oak_log")
            .hardness(2.0)
            .tool(ToolKind::Axe, 0)
            .tile_tbs(OakLogTop, OakLogTop, OakLogSide),
    );
    push(
        BlockBuilder::new(BlockId::OAK_LEAVES, "oak_leaves")
            .render(RenderType::Cutout)
            .transparent()
            .cull_same()
            .opacity(1)
            .hardness(0.2)
            .wind(0.35)
            .tile(OakLeaves),
    );
    push(
        BlockBuilder::new(BlockId::OAK_PLANKS, "oak_planks")
            .hardness(2.0)
            .tool(ToolKind::Axe, 0)
            .tile(OakPlanks),
    );
    push(
        BlockBuilder::new(BlockId::CRAFTING_TABLE, "crafting_table")
            .hardness(2.5)
            .tool(ToolKind::Axe, 0)
            .interact(Interaction::OpenCraftingGrid)
            .tile_tbewns(
                CraftingTableTop,
                OakPlanks,
                CraftingTableSide,
                CraftingTableSide,
            ),
    );
    push(
        BlockBuilder::new(BlockId::COAL_ORE, "coal_ore")
            .hardness(3.0)
            .tool(ToolKind::Pickaxe, 1)
            .tile(CoalOre),
    );
    push(
        BlockBuilder::new(BlockId::IRON_ORE, "iron_ore")
            .hardness(3.0)
            .tool(ToolKind::Pickaxe, 2)
            .tile(IronOre),
    );
    push(
        BlockBuilder::new(BlockId::TORCH, "torch")
            .render(RenderType::Cross)
            .no_collide()
            .transparent()
            .light(14)
            .hardness(0.0)
            .tile(Torch),
    );
    push(
        BlockBuilder::new(BlockId::TALL_GRASS, "tall_grass")
            .render(RenderType::Cross)
            .no_collide()
            .transparent()
            .replaceable()
            .hardness(0.0)
            .wind(1.0)
            .tile(TallGrass),
    );
    push(
        BlockBuilder::new(BlockId::POPPY, "poppy")
            .render(RenderType::Cross)
            .no_collide()
            .transparent()
            .hardness(0.0)
            .wind(0.6)
            .tile(Poppy),
    );
    push(
        BlockBuilder::new(BlockId::DANDELION, "dandelion")
            .render(RenderType::Cross)
            .no_collide()
            .transparent()
            .hardness(0.0)
            .wind(0.6)
            .tile(Dandelion),
    );
    push(
        BlockBuilder::new(BlockId::FERN, "fern")
            .render(RenderType::Cross)
            .no_collide()
            .transparent()
            .replaceable()
            .hardness(0.0)
            .wind(0.9)
            .tile(Fern),
    );
    push(
        BlockBuilder::new(BlockId::AZURE_BLUET, "azure_bluet")
            .render(RenderType::Cross)
            .no_collide()
            .transparent()
            .hardness(0.0)
            .wind(0.6)
            .tile(AzureBluet),
    );
    push(
        BlockBuilder::new(BlockId::CORNFLOWER, "cornflower")
            .render(RenderType::Cross)
            .no_collide()
            .transparent()
            .hardness(0.0)
            .wind(0.6)
            .tile(Cornflower),
    );
    push(
        BlockBuilder::new(BlockId::OXEYE_DAISY, "oxeye_daisy")
            .render(RenderType::Cross)
            .no_collide()
            .transparent()
            .hardness(0.0)
            .wind(0.6)
            .tile(OxeyeDaisy),
    );
    // Flowing water shares every property of the source; only the level
    // (and the decay rules in the fluid sim) differs. They use the same
    // tile, so the surface reads as one body of water.
    // IMPORTANT: push order must match id order — `BlockRegistry::get`
    // indexes by id, so these (ids 22..29) belong at the END of the list,
    // after every previously assigned id.
    const FLOW_NAMES: [&str; 8] = [
        "water_flow_1",
        "water_flow_2",
        "water_flow_3",
        "water_flow_4",
        "water_flow_5",
        "water_flow_6",
        "water_flow_7",
        "water_flow_8",
    ];
    for level in 1u8..=8 {
        push(
            BlockBuilder::new(flow_block(level), FLOW_NAMES[(level - 1) as usize])
                .render(RenderType::Liquid)
                .no_collide()
                .transparent()
                .cull_same()
                .opacity(2)
                .hardness(-1.0)
                .replaceable()
                .tile(Water),
        );
    }
    defs
}

/// Second pass: assign drop items once item ids are expressible.
fn finalize_drops(defs: &mut [BlockDef]) {
    for d in defs.iter_mut() {
        if d.id == BlockId::AIR || water_level(d.id).is_some() {
            continue; // air/water drop nothing and are already set
        }
        d.drop = default_drop(d.id);
    }
}

fn default_drop(id: BlockId) -> Option<ItemId> {
    match id {
        BlockId::STONE => Some(ItemId::from_block_unchecked(BlockId::COBBLESTONE)),
        BlockId::GRASS_BLOCK => Some(ItemId::from_block_unchecked(BlockId::DIRT)),
        BlockId::COAL_ORE => Some(ItemId::COAL),
        BlockId::IRON_ORE => Some(ItemId::RAW_IRON),
        BlockId::OAK_LEAVES => None,
        BlockId::TALL_GRASS | BlockId::FERN => None,
        other => Some(ItemId::from_block_unchecked(other)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_contiguous_and_match_constants() {
        let r = blocks();
        assert_eq!(r.len(), 30);
        for (i, def) in r.iter().enumerate() {
            assert_eq!(def.id.0 as usize, i, "registry order must match id");
        }
        assert_eq!(r.get(BlockId::AIR).name, "air");
        assert_eq!(r.get(BlockId::DANDELION).name, "dandelion");
        assert_eq!(r.get(BlockId::OXEYE_DAISY).name, "oxeye_daisy");
        assert_eq!(r.get(BlockId::WATER_FLOW_1).name, "water_flow_1");
        assert_eq!(r.get(BlockId::WATER_FLOW_8).name, "water_flow_8");
        for level in 1u8..=8 {
            assert_eq!(water_level(flow_block(level)), Some(level));
        }
        assert_eq!(water_level(BlockId::WATER), Some(8));
        assert_eq!(water_level(BlockId::STONE), None);
    }

    #[test]
    fn wind_weights_match_render_intents() {
        let r = blocks();
        // Only foliage sways; everything structural is rigid.
        assert_eq!(r.get(BlockId::TALL_GRASS).wind, 1.0);
        assert_eq!(r.get(BlockId::OAK_LEAVES).wind, 0.35);
        assert!(r.get(BlockId::FERN).wind > 0.0);
        for def in r.iter() {
            if def.render == RenderType::Opaque || def.render == RenderType::Liquid {
                assert_eq!(def.wind, 0.0, "{} must not sway", def.name);
            }
        }
        // Flowers sway less than grass.
        assert!(r.get(BlockId::POPPY).wind < r.get(BlockId::TALL_GRASS).wind);
    }

    #[test]
    fn names_are_unique() {
        let r = blocks();
        let mut names: Vec<_> = r.iter().map(|d| d.name).collect();
        names.sort_unstable();
        let n = names.len();
        names.dedup();
        assert_eq!(names.len(), n, "duplicate block names");
    }

    #[test]
    fn drops_respect_tool_tier() {
        let r = blocks();
        let wood_pick = ToolDef {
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

        let iron = r.get(BlockId::IRON_ORE);
        assert_eq!(iron.drop_for(None), None);
        assert_eq!(iron.drop_for(Some(&wood_pick)), None);
        assert_eq!(iron.drop_for(Some(&stone_pick)), Some(ItemId::RAW_IRON));
        assert_eq!(iron.drop_for(Some(&axe)), None);

        // Dirt drops with bare hands (tier-0 shovel requirement).
        let dirt = r.get(BlockId::DIRT);
        assert_eq!(
            dirt.drop_for(None),
            Some(ItemId::from_block_unchecked(BlockId::DIRT))
        );
    }

    #[test]
    fn break_times_are_sane() {
        let r = blocks();
        let stone = r.get(BlockId::STONE);
        let wood_pick = ToolDef {
            kind: ToolKind::Pickaxe,
            tier: 1,
            speed: 2.0,
        };
        assert!((stone.break_time(None) - 7.5).abs() < 1e-6); // gated: 1.5 * 5
        assert!((stone.break_time(Some(&wood_pick)) - 1.125).abs() < 1e-6);
        assert_eq!(r.get(BlockId::TORCH).break_time(None), 0.0);
    }

    #[test]
    fn tile_layers_are_unique_indices() {
        for t in Tile::ALL {
            assert_eq!(t.layer() as usize, t as usize);
        }
    }
}
