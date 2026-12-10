//! The egui interface: HUD (crosshair, hotbar, debug), inventory & crafting
//! screens, the creative palette and the pause menu.

use std::collections::HashMap;

use eldoria_core::{
    blocks, find_recipe, BlockId, Inventory, ItemId, ItemStack, Tile, MAX_LIGHT,
};

use crate::app::{Eldoria, GameMode, Screen};

/// Which overlay screen is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Overlay {
    None,
    Inventory,
    CraftingTable,
}

/// The crafting grid state shared by the 2x2 and 3x3 variants.
#[derive(Debug, Clone)]
pub struct CraftingGrid {
    /// 9 cells; a 2x2 grid uses indices [0,1,3,4] of a 3x3 layout for
    /// simple uniformity with the recipe matcher.
    pub cells: Vec<Option<ItemStack>>,
    pub size: usize,
}

impl CraftingGrid {
    pub fn new(size: usize) -> Self {
        Self {
            cells: vec![None; size * size],
            size,
        }
    }

    /// Current recipe result, if any.
    pub fn result(&self) -> Option<&'static eldoria_core::Recipe> {
        let ids: Vec<Option<ItemId>> = self.cells.iter().map(|c| c.map(|s| s.item)).collect();
        find_recipe(&ids, self.size, self.size)
    }

    /// Consume one ingredient per cell.
    pub fn consume(&mut self) {
        for c in self.cells.iter_mut() {
            if let Some(s) = c {
                s.count -= 1;
                if s.count == 0 {
                    *c = None;
                }
            }
        }
    }

    pub fn clear_into(&mut self, inv: &mut Inventory) {
        for c in self.cells.iter_mut() {
            if let Some(s) = c.take() {
                inv.add(s);
            }
        }
    }
}

/// UI state.
pub struct UiState {
    pub overlay: Overlay,
    pub debug: bool,
    pub grid: CraftingGrid,
    /// egui textures for item icons, created lazily.
    pub icons: Option<HashMap<Tile, egui::TextureHandle>>,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            overlay: Overlay::None,
            debug: false,
            grid: CraftingGrid::new(2),
            icons: None,
        }
    }
}

impl UiState {
    pub fn any_open(&self) -> bool {
        self.overlay != Overlay::None
    }

    pub fn open_inventory(&mut self, creative: bool) {
        self.overlay = Overlay::Inventory;
        self.grid = CraftingGrid::new(2);
        let _ = creative;
    }

    pub fn open_crafting_table(&mut self) {
        self.overlay = Overlay::CraftingTable;
        self.grid = CraftingGrid::new(3);
    }

    pub fn close_all(&mut self) {
        self.overlay = Overlay::None;
    }
}

/// Build the icon atlas once the egui context exists.
fn ensure_icons(app: &mut Eldoria) {
    if app.ui.icons.is_some() {
        return;
    }
    let tiles = eldoria_render::textures::generate_all_tiles();
    let mut map = HashMap::new();
    for (i, px) in tiles.iter().enumerate() {
        let tile = Tile::ALL[i];
        let image = egui::ColorImage {
            size: [16, 16],
            pixels: px
                .iter()
                .map(|p| egui::Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3]))
                .collect(),
        };
        let handle = app.egui_ctx.load_texture(
            format!("tile-{i}"),
            image,
            egui::TextureOptions::NEAREST,
        );
        map.insert(tile, handle);
    }
    app.ui.icons = Some(map);
}

// ---------------------------------------------------------------------------
// Loading
// ---------------------------------------------------------------------------

pub fn loading_screen(
    ctx: &egui::Context,
    mgr: &crate::chunk_manager::ChunkManager,
    world: &eldoria_world::World,
) {
    egui::CentralPanel::default()
        .frame(egui::Frame::none().fill(egui::Color32::from_rgb(10, 12, 20)))
        .show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.35);
                ui.heading("Heavens of Eldoria");
                ui.label("Summoning the world…");
                let center = eldoria_core::ChunkPos::new(0, 0);
                let progress = mgr.load_progress(world, center);
                let size = egui::vec2(320.0, 6.0);
                let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                let stroke_rect = rect.expand(1.5_f32);
                ui.painter().rect_stroke(
                    stroke_rect,
                    3.0,
                    egui::Stroke::new(1.0_f32, egui::Color32::from_gray(90)),
                );
                let mut fill = rect;
                fill.set_width(rect.width() * progress);
                ui.painter()
                    .rect_filled(fill, 3.0, egui::Color32::from_rgb(120, 180, 255));
            });
        });
}

// ---------------------------------------------------------------------------
// HUD
// ---------------------------------------------------------------------------

pub fn hud(ctx: &egui::Context, app: &mut Eldoria) {
    ensure_icons(app);
    let icons = app.ui.icons.as_ref().unwrap().clone();

    egui::CentralPanel::default()
        .frame(egui::Frame::none())
        .show(ctx, |ui| {
            // Crosshair.
            let rect = ui.available_rect_before_wrap();
            let c = rect.center();
            let stroke = egui::Stroke::new(2.0_f32, egui::Color32::from_gray(235));
            ui.painter()
                .line_segment([c - egui::vec2(9.0, 0.0), c + egui::vec2(9.0, 0.0)], stroke);
            ui.painter()
                .line_segment([c - egui::vec2(0.0, 9.0), c + egui::vec2(0.0, 9.0)], stroke);

            // Hotbar.
            let slot = 44.0;
            let total = slot * 9.0 + 8.0;
            let origin = egui::pos2(rect.center().x - total / 2.0, rect.bottom() - slot - 14.0);
            for i in 0..9 {
                let r = egui::Rect::from_min_size(
                    egui::pos2(origin.x + i as f32 * (slot + 1.0), origin.y),
                    egui::vec2(slot, slot),
                );
                let bg = if i == app.hotbar {
                    egui::Color32::from_black_alpha(190)
                } else {
                    egui::Color32::from_black_alpha(120)
                };
                ui.painter().rect_filled(r, 4.0, bg);
                ui.painter().rect_stroke(
                    r,
                    4.0,
                    egui::Stroke::new(1.5_f32, egui::Color32::from_gray(60)),
                );
                if let Some(s) = app.inventory.get(i) {
                    draw_item(ui, &icons, r, s);
                }
            }

            // Debug overlay.
            if app.ui.debug {
                debug_overlay(ctx, app);
            }
        });

    // Held item name above the hotbar on selection change.
    if let Some(s) = app.inventory.get(app.hotbar) {
        let ctx2 = ctx.clone();
        egui::Area::new(egui::Id::new("held-name"))
            .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -66.0))
            .show(&ctx2, |ui| {
                ui.colored_label(egui::Color32::from_gray(230), item_name(s.item));
            });
    }
}

fn debug_overlay(ctx: &egui::Context, app: &Eldoria) {
    egui::SidePanel::left("debug")
        .frame(egui::Frame::none().fill(egui::Color32::from_black_alpha(130)))
        .show(ctx, |ui| {
            ui.style_mut().override_text_style = Some(egui::TextStyle::Monospace);
            ui.set_max_width(360.0);
            let p = app.player.pos;
            let facing = facing_name(app.player.yaw);
            let (sky, block_l) = app.world.light(eldoria_core::BlockPos::new(
                p.x.floor() as i32,
                (p.y + 1.0).floor() as i32,
                p.z.floor() as i32,
            ));
            let target =
                crate::interaction::target(&app.world, app.player.eye(), app.player.forward());
            let day = app.daynight.time;
            let stats = app.last_frame_stats;
            let (sec, ms) = if let Some(s) = stats {
                (s.sections_drawn, s.triangles)
            } else {
                (0, 0)
            };
            ui.monospace(format!(
                "Eldoria v{} — {:.0} fps ({:.1} ms)",
                env!("CARGO_PKG_VERSION"),
                app.fps,
                app.frame_ema
            ));
            ui.monospace(format!("xyz: {:.2} / {:.2} / {:.2}", p.x, p.y, p.z));
            ui.monospace(format!(
                "chunk: {} facing: {}",
                p.x.div_euclid(16.0) as i32,
                facing
            ));
            ui.monospace(format!("seed: {} mode: {:?}", app.seed_at_spawn, app.mode));
            ui.monospace(format!(
                "chunks: {} meshing: {} gpu sections: {}",
                app.world.chunk_count(),
                app.chunk_mgr.mesh_in_flight(),
                sec
            ));
            ui.monospace(format!("draw: {} sections, {} tris", sec, ms));
            ui.monospace(format!(
                "light: sky {sky} block {block_l} (max {MAX_LIGHT})"
            ));
            if let Some(t) = target {
                let def = blocks().get(app.world.block(t.pos));
                ui.monospace(format!("target: {} ({})", def.name, t.pos.x));
            }
            ui.monospace(format!(
                "day: {:.2} ({})",
                day,
                if day < 0.5 { "day" } else { "night" }
            ));
            if let Some(r) = &app.renderer {
                ui.monospace(format!("gpu: {}", r.adapter_name));
            }
        });
}

fn facing_name(yaw: f32) -> &'static str {
    // 0 = north (-z); 90° = east (+x).
    let deg = yaw.to_degrees().rem_euclid(360.0);
    match deg {
        d if d < 45.0 || d >= 315.0 => "north (-z)",
        d if d < 135.0 => "east (+x)",
        d if d < 225.0 => "south (+z)",
        _ => "west (-x)",
    }
}

// ---------------------------------------------------------------------------
// Overlay screens
// ---------------------------------------------------------------------------

pub fn overlay_screens(ctx: &egui::Context, app: &mut Eldoria) {
    match app.ui.overlay {
        Overlay::Inventory => {
            let creative = app.mode == GameMode::Creative;
            inventory_screen(ctx, app, creative);
        }
        Overlay::CraftingTable => {
            crafting_table_screen(ctx, app);
        }
        Overlay::None => {}
    }
}

fn dim_background(ui: &mut egui::Ui) {
    let rect = ui.available_rect_before_wrap();
    ui.painter()
        .rect_filled(rect, 0.0, egui::Color32::from_black_alpha(140));
}

fn inventory_screen(ctx: &egui::Context, app: &mut Eldoria, creative: bool) {
    ensure_icons(app);
    let icons = app.ui.icons.as_ref().unwrap().clone();

    egui::CentralPanel::default()
        .frame(egui::Frame::none())
        .show(ctx, |ui| {
            dim_background(ui);
            let window = egui::Window::new(if creative { "Creative" } else { "Inventory" })
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .collapsible(false)
                .resizable(false)
                .title_bar(true);
            window.show(ui.ctx(), |ui| {
                if creative {
                    creative_palette(ui, app, &icons);
                }
                // 2x2 crafting (survival inventory screen only).
                if !creative {
                    crafting_area(ui, app, &icons, 2);
                    ui.add_space(6.0);
                }
                inventory_grid(ui, app, &icons);
                draw_cursor_stack(ui, app, &icons);
            });
        });
}

fn crafting_table_screen(ctx: &egui::Context, app: &mut Eldoria) {
    ensure_icons(app);
    let icons = app.ui.icons.as_ref().unwrap().clone();

    egui::CentralPanel::default()
        .frame(egui::Frame::none())
        .show(ctx, |ui| {
            dim_background(ui);
            egui::Window::new("Crafting")
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .collapsible(false)
                .resizable(false)
                .show(ui.ctx(), |ui| {
                    crafting_area(ui, app, &icons, 3);
                    inventory_grid(ui, app, &icons);
                    draw_cursor_stack(ui, app, &icons);
                });
        });
}

/// The 27 storage slots + 9 hotbar slots.
fn inventory_grid(
    ui: &mut egui::Ui,
    app: &mut Eldoria,
    icons: &HashMap<Tile, egui::TextureHandle>,
) {
    let slot = 38.0;
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            for row in 0..3 {
                ui.horizontal(|ui| {
                    for col in 0..9 {
                        let idx = 9 + row * 9 + col;
                        slot_button(ui, app, idx, slot, icons, false);
                    }
                });
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                for idx in 0..9 {
                    let selected = idx == app.hotbar;
                    slot_button(ui, app, idx, slot, icons, selected);
                }
            });
        });
    });
}

fn creative_palette(
    ui: &mut egui::Ui,
    app: &mut Eldoria,
    icons: &HashMap<Tile, egui::TextureHandle>,
) {
    let slot = 38.0;
    // All placeable blocks (water included — placing a source makes it
    // flow), then the pure items (tools, sticks, coal...). Flowing water
    // never appears: `from_block` rejects it.
    let mut entries: Vec<ItemId> = Vec::new();
    for def in blocks().iter() {
        if def.id == BlockId::AIR {
            continue;
        }
        if let Some(item) = ItemId::from_block(def.id) {
            entries.push(item);
        }
    }
    let pure_count = eldoria_core::items().pure_items().len() as u16;
    for i in 0..pure_count {
        if let Some(item) = ItemId::from_index(i) {
            entries.push(item);
        }
    }

    egui::ScrollArea::vertical()
        .max_height(320.0)
        .id_salt("creative-palette")
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for item in entries {
                    let (r, mut resp) =
                        ui.allocate_exact_size(egui::vec2(slot, slot), egui::Sense::click());
                    paint_slot_frame(ui, r, false);
                    let stack = ItemStack::new(item, 1);
                    draw_item(ui, icons, r, stack);
                    if resp.hovered() {
                        resp = resp.on_hover_text(item_name(item));
                    }
                    if resp.clicked() {
                        let count = eldoria_core::items().stack_size(item);
                        app.cursor_stack = Some(ItemStack::new(item, count));
                    } else if resp.secondary_clicked() {
                        app.cursor_stack = Some(ItemStack::new(item, 1));
                    }
                }
            });
        });
}

/// The crafting grid + result slot for the active screen.
fn crafting_area(
    ui: &mut egui::Ui,
    app: &mut Eldoria,
    icons: &HashMap<Tile, egui::TextureHandle>,
    size: usize,
) {
    ui.horizontal(|ui| {
        ui.label(if size == 3 { "Crafting" } else { "Craft" });
        ui.vertical(|ui| {
            for row in 0..size {
                ui.horizontal(|ui| {
                    for col in 0..size {
                        let idx = row * size + col;
                        grid_slot(ui, app, idx, 36.0, icons);
                    }
                });
            }
        });
        ui.add_space(14.0);
        ui.label("→");
        ui.add_space(6.0);
        // Result slot.
        let (r, resp) = ui.allocate_exact_size(egui::vec2(36.0, 36.0), egui::Sense::click());
        paint_slot_frame(ui, r, false);
        let result = app.ui.grid.result();
        if let Some(recipe) = result {
            let out = recipe.output;
            if let Some(tile) = icon_tile(out.item) {
                if let Some(h) = icons.get(&tile) {
                    let rect = r.shrink(5.0);
                    ui.put(
                        rect,
                        egui::Image::new(egui::load::SizedTexture::new(h.id(), rect.size())),
                    );
                }
            }
            if resp.clicked() {
                take_craft_result(app);
            }
            let count_label = out.count.to_string();
            ui.painter().text(
                r.right_bottom() + egui::vec2(-4.0, -6.0),
                egui::Align2::RIGHT_BOTTOM,
                count_label,
                egui::FontId::monospace(12.0),
                egui::Color32::WHITE,
            );
        }
    });
}

fn take_craft_result(app: &mut Eldoria) {
    let Some(recipe) = app.ui.grid.result() else {
        return;
    };
    let out = recipe.output;
    // Merge into the cursor stack if possible.
    let max = eldoria_core::items().stack_size(out.item);
    match app.cursor_stack {
        Some(ref mut c) if c.item == out.item && c.count + out.count <= max => {
            c.count += out.count;
            app.ui.grid.consume();
        }
        None => {
            app.cursor_stack = Some(out);
            app.ui.grid.consume();
        }
        _ => {}
    }
}

/// One inventory slot (index into `app.inventory`).
fn slot_button(
    ui: &mut egui::Ui,
    app: &mut Eldoria,
    idx: usize,
    size: f32,
    icons: &HashMap<Tile, egui::TextureHandle>,
    selected: bool,
) {
    let (r, mut resp) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::click());
    paint_slot_frame(ui, r, selected);
    if let Some(s) = app.inventory.get(idx) {
        draw_item(ui, icons, r, s);
        if resp.hovered() {
            resp = resp.on_hover_text(item_name(s.item));
        }
    }
    if resp.clicked() || resp.secondary_clicked() {
        let primary = resp.clicked();
        slot_click(
            &mut app.inventory.slots[idx],
            &mut app.cursor_stack,
            primary,
        );
    }
}

fn grid_slot(
    ui: &mut egui::Ui,
    app: &mut Eldoria,
    idx: usize,
    size: f32,
    icons: &HashMap<Tile, egui::TextureHandle>,
) {
    let (r, mut resp) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::click());
    paint_slot_frame(ui, r, false);
    if let Some(s) = app.ui.grid.cells[idx] {
        draw_item(ui, icons, r, s);
        if resp.hovered() {
            resp = resp.on_hover_text(item_name(s.item));
        }
    }
    if resp.clicked() || resp.secondary_clicked() {
        let primary = resp.clicked();
        slot_click(&mut app.ui.grid.cells[idx], &mut app.cursor_stack, primary);
    }
}

/// Minecraft-style slot click semantics.
fn slot_click(slot: &mut Option<ItemStack>, cursor: &mut Option<ItemStack>, primary: bool) {
    let reg = eldoria_core::items();
    match (slot.as_mut(), cursor.as_mut()) {
        (None, None) => {}
        (None, Some(c)) => {
            if primary {
                *slot = Some(*c);
                *cursor = None;
            } else {
                let one = ItemStack::new(c.item, 1);
                *slot = Some(one);
                c.count -= 1;
                if c.count == 0 {
                    *cursor = None;
                }
            }
        }
        (Some(s), None) => {
            if primary {
                *cursor = Some(*s);
                *slot = None;
            } else {
                let half = s.count.div_ceil(2);
                *cursor = Some(ItemStack::new(s.item, half));
                s.count -= half;
                if s.count == 0 {
                    *slot = None;
                }
            }
        }
        (Some(s), Some(c)) => {
            if s.item == c.item {
                let max = reg.stack_size(s.item);
                if primary {
                    let moved = (max - c.count).min(s.count);
                    c.count += moved;
                    s.count -= moved;
                    if s.count == 0 {
                        *slot = None;
                    }
                } else if c.count < max {
                    c.count += 1;
                    s.count -= 1;
                    if s.count == 0 {
                        *slot = None;
                    }
                }
            } else if primary {
                std::mem::swap(s, c);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Pause menu
// ---------------------------------------------------------------------------

pub fn pause_menu(ctx: &egui::Context, app: &mut Eldoria) {
    ensure_icons(app);
    egui::CentralPanel::default()
        .frame(egui::Frame::none().fill(egui::Color32::from_black_alpha(96)))
        .show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.22);
                ui.heading(egui::RichText::new("Paused").size(30.0));
                ui.add_space(18.0);
                let btn = egui::Button::new("Resume").min_size(egui::vec2(220.0, 32.0));
                if ui.add(btn).clicked() {
                    app.screen = Screen::Playing;
                    app.refresh_pointer_lock();
                }
                let mode_label = match app.mode {
                    GameMode::Creative => "Mode: Creative  (G to switch)",
                    GameMode::Survival => "Mode: Survival  (G to switch)",
                };
                if ui
                    .add(egui::Button::new(mode_label).min_size(egui::vec2(220.0, 28.0)))
                    .clicked()
                {
                    app.mode = match app.mode {
                        GameMode::Creative => GameMode::Survival,
                        GameMode::Survival => GameMode::Creative,
                    };
                }
                ui.add_space(6.0);
                egui::Grid::new("settings").num_columns(2).show(ui, |ui| {
                    let mut rd = app.chunk_mgr.render_distance();
                    ui.label("Render distance");
                    if ui.add(egui::Slider::new(&mut rd, 3..=16).text("chunks")).changed() {
                        app.chunk_mgr.set_render_distance(rd);
                    }
                    ui.end_row();
                    ui.label("Field of view");
                    ui.add(egui::Slider::new(&mut app.config.fov, 55.0..=100.0).text("°"));
                    ui.end_row();
                    ui.label("Sensitivity");
                    ui.add(egui::Slider::new(&mut app.config.sensitivity, 0.0005..=0.006).text(""));
                    ui.end_row();
                });
                ui.add_space(10.0);
                ui.vertical_centered(|ui| {
                    ui.label(egui::RichText::new("New world").weak());
                    let seed_input = egui::TextEdit::singleline(&mut app.new_seed_text)
                        .hint_text("seed (blank = random)")
                        .desired_width(180.0);
                    ui.add(seed_input);
                });
                if ui
                    .add(egui::Button::new("Create world").min_size(egui::vec2(220.0, 28.0)))
                    .clicked()
                {
                    let seed = app
                        .new_seed_text
                        .trim()
                        .parse::<u64>()
                        .ok()
                        .or_else(|| {
                            let t = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .ok()?;
                            Some(t.as_nanos() as u64)
                        })
                        .unwrap_or_default();
                    app.regenerate(seed);
                    app.refresh_pointer_lock();
                }
                ui.add_space(16.0);
                ui.label(egui::RichText::new(
                    "WASD move · Space jump · Ctrl sprint · F fly · G mode\nE inventory · LMB mine · RMB place/use · F3 debug · F11 fullscreen · Esc pause",
                ).weak());
                ui.add_space(16.0);
                if ui
                    .add(egui::Button::new("Quit").min_size(egui::vec2(220.0, 28.0)))
                    .clicked()
                {
                    app.quit_requested = true;
                }
            });
        });
}

// ---------------------------------------------------------------------------
// Painting helpers
// ---------------------------------------------------------------------------

fn paint_slot_frame(ui: &egui::Ui, rect: egui::Rect, selected: bool) {
    ui.painter()
        .rect_filled(rect, 4.0, egui::Color32::from_gray(38));
    let stroke = if selected {
        egui::Stroke::new(2.5_f32, egui::Color32::from_rgb(255, 220, 90))
    } else {
        egui::Stroke::new(1.0_f32, egui::Color32::from_gray(75))
    };
    ui.painter().rect_stroke(rect, 4.0, stroke);
}

fn draw_item(
    ui: &egui::Ui,
    icons: &HashMap<Tile, egui::TextureHandle>,
    rect: egui::Rect,
    stack: ItemStack,
) {
    let Some(tile) = icon_tile(stack.item) else {
        return;
    };
    let Some(h) = icons.get(&tile) else { return };
    let inner = egui::vec2(rect.width() - 10.0, rect.height() - 10.0);
    let img_rect = egui::Rect::from_center_size(rect.center(), inner);
    ui.painter().image(
        h.id(),
        img_rect,
        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        egui::Color32::WHITE,
    );
    if stack.count > 1 {
        ui.painter().text(
            rect.right_bottom() + egui::vec2(-4.0, -5.0),
            egui::Align2::RIGHT_BOTTOM,
            stack.count.to_string(),
            egui::FontId::monospace(12.0),
            egui::Color32::WHITE,
        );
    }
}

/// Item icon lookup.
fn icon_tile(item: ItemId) -> Option<Tile> {
    Some(eldoria_core::items().icon(item))
}

fn item_name(item: ItemId) -> String {
    eldoria_core::items().display(item).to_owned()
}

/// Paint the stack held by the mouse at the cursor position.
fn draw_cursor_stack(ui: &egui::Ui, app: &Eldoria, icons: &HashMap<Tile, egui::TextureHandle>) {
    if let Some(s) = app.cursor_stack {
        if let Some(pos) = ui.input(|i| i.pointer.latest_pos()) {
            let rect = egui::Rect::from_center_size(pos, egui::vec2(32.0, 32.0));
            ui.painter().image(
                icons.get(&icon_tile(s.item).unwrap()).unwrap().id(),
                rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
            if s.count > 1 {
                ui.painter().text(
                    rect.right_bottom(),
                    egui::Align2::RIGHT_BOTTOM,
                    s.count.to_string(),
                    egui::FontId::monospace(12.0),
                    egui::Color32::WHITE,
                );
            }
        }
    }
}
