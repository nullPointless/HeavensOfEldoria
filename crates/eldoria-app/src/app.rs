//! The game application: windowing, fixed-timestep simulation, streaming
//! orchestration and the egui overlay.

use std::sync::Arc;
use std::time::Instant;

use eldoria_core::{ChunkPos, Inventory, ItemStack};
use eldoria_world::World;
use eldoria_worldgen::OverworldGenerator;
use glam::Vec3;
use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, ElementState, MouseButton, WindowEvent};
use winit::event_loop::ControlFlow;
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, Window};

use crate::bobbing::ViewBob;
use crate::camera::Camera;
use crate::chunk_manager::ChunkManager;
use crate::config::Config;
use crate::daynight::DayNight;
use crate::fluid;
use crate::input::InputState;
use crate::interaction;
use crate::player::{Intent, Player};
use crate::ui::{self, UiState};

pub use eldoria_render::FrameStats;
use eldoria_render::{EguiFrame, Renderer};

/// Which screen the game is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    /// Waiting for the spawn area to stream in.
    Loading,
    Playing,
    Paused,
}

/// Game modes: creative by default, survival-lite mining/crafting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameMode {
    Creative,
    Survival,
}

/// Simulation tick rate.
pub const TICK: f32 = 1.0 / 60.0;
/// Maximum catch-up ticks per frame (prevents death spirals).
pub const MAX_TICKS_PER_FRAME: u32 = 8;

/// Everything the game owns.
pub struct Eldoria {
    pub config: Config,
    window: Option<Arc<Window>>,
    pub renderer: Option<Renderer>,
    pub egui_ctx: egui::Context,
    pub egui_state: Option<egui_winit::State>,
    pub world: World,
    pub chunk_mgr: ChunkManager,
    pub player: Player,
    /// Flowing-water simulation (spreading, falling, drying up).
    pub fluid: fluid::FluidSim,
    pub daynight: DayNight,
    pub input: InputState,
    pub ui: UiState,
    pub inventory: Inventory,
    /// Mouse-held stack in UI screens.
    pub cursor_stack: Option<ItemStack>,
    /// Selected hotbar slot (0..9).
    pub hotbar: usize,
    pub mode: GameMode,
    pub screen: Screen,
    mining: Option<interaction::Mining>,
    /// View-bobbing state (walk sway + landing spring).
    pub bob: ViewBob,
    /// Sprint engaged this tick (forward + sprint key).
    sprint_active: bool,
    /// Smoothed 0..1 blend toward sprint FOV.
    fov_blend: f32,
    /// Wall-clock seconds since launch (shader time).
    pub time_seconds: f32,
    last_frame: Instant,
    sim_accum: f32,
    /// Rolling FPS estimate.
    pub fps: f32,
    pub(crate) frame_ema: f32,
    pub last_frame_stats: Option<eldoria_render::FrameStats>,
    pub(crate) seed_at_spawn: u64,
    /// Text typed into the pause menu's new-seed field.
    pub new_seed_text: String,
    /// Set by the UI; the frame loop exits the event loop.
    pub quit_requested: bool,
}

impl Eldoria {
    pub fn new(config: Config) -> Self {
        let generator = OverworldGenerator::new(config.seed);
        // Find a dry spawn column near the origin.
        let (sx, sz, sy) = find_spawn(&generator);
        let player = Player::new(Vec3::new(sx as f32 + 0.5, sy as f32 + 1.0, sz as f32 + 0.5));
        log::info!("spawning at ({sx}, {sy}, {sz}) with seed {}", config.seed);

        let day_length = config.day_length;
        Self {
            config: config.clone(),
            window: None,
            renderer: None,
            egui_ctx: egui::Context::default(),
            egui_state: None,
            world: World::new(),
            chunk_mgr: ChunkManager::new(generator, config.render_distance),
            player,
            daynight: DayNight::new(day_length),
            input: InputState::default(),
            ui: UiState::default(),
            inventory: Inventory::new(36),
            cursor_stack: None,
            hotbar: 0,
            mode: GameMode::Creative,
            screen: Screen::Loading,
            mining: None,
            fluid: fluid::FluidSim::default(),
            bob: ViewBob::default(),
            sprint_active: false,
            fov_blend: 0.0,
            time_seconds: 0.0,
            last_frame: Instant::now(),
            sim_accum: 0.0,
            fps: 0.0,
            frame_ema: 16.0,
            last_frame_stats: None,
            seed_at_spawn: config.seed,
            new_seed_text: String::new(),
            quit_requested: false,
        }
    }

    fn window(&self) -> Option<&Arc<Window>> {
        self.window.as_ref()
    }

    /// Create or re-create the world.
    pub fn regenerate(&mut self, seed: u64) {
        self.config.seed = seed;
        let generator = OverworldGenerator::new(seed);
        let (sx, sz, sy) = find_spawn(&generator);
        self.player = Player::new(Vec3::new(sx as f32 + 0.5, sy as f32 + 1.0, sz as f32 + 0.5));
        self.world = World::new();
        self.chunk_mgr.reset(generator, self.config.render_distance);
        if let Some(r) = &mut self.renderer {
            r.sections.clear();
        }
        self.mining = None;
        self.seed_at_spawn = seed;
        self.screen = Screen::Loading;
        self.ui = UiState::default();
        log::info!("new world with seed {seed}");
    }

    /// Create the window and GPU resources (called on resume).
    fn open_window(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        let window = event_loop
            .create_window(
                winit::window::Window::default_attributes()
                    .with_title("Heavens of Eldoria")
                    .with_inner_size(winit::dpi::LogicalSize::new(1280.0, 720.0)),
            )
            .expect("window creation");
        let window = Arc::new(window);
        let renderer =
            pollster::block_on(Renderer::new(window.clone())).expect("renderer init");
        let egui_state = egui_winit::State::new(
            self.egui_ctx.clone(),
            egui::ViewportId::ROOT,
            window.as_ref(),
            Some(window.scale_factor() as f32),
            None,
            None,
        );
        self.window = Some(window);
        self.renderer = Some(renderer);
        self.egui_state = Some(egui_state);
        self.last_frame = Instant::now();
    }

    // -- Simulation --------------------------------------------------------

    /// One fixed simulation step.
    fn tick(&mut self, dt: f32) {
        if self.screen != Screen::Playing {
            return;
        }
        self.daynight.advance(dt);
        self.fluid.update(dt, &mut self.world);

        let intent = if self.ui.any_open() {
            Intent::default()
        } else {
            Intent {
                forward: self.input.move_forward(),
                strafe: self.input.move_strafe(),
                jump: self.input.key_down(KeyCode::Space),
                sneak: self.input.key_down(KeyCode::ShiftLeft),
                sprint: self.input.key_down(KeyCode::ControlLeft),
                descend: self.input.key_down(KeyCode::ShiftLeft),
            }
        };

        // Sprint requires actually moving forward (Minecraft-style).
        self.sprint_active = intent.sprint && intent.forward > 0.1 && !intent.sneak;

        // Landing detection happens across the physics step.
        let was_on_ground = self.player.on_ground;
        let fall_speed = if was_on_ground {
            0.0
        } else {
            (-self.player.vel.y).max(0.0)
        };
        self.player.step(dt, intent, self.mode, &self.world);
        let landing = if !was_on_ground && self.player.on_ground && fall_speed > 0.5 {
            Some(fall_speed)
        } else {
            None
        };

        // View bobbing: track the actual stride, not the input.
        let ground_speed = (self.player.vel.x * self.player.vel.x
            + self.player.vel.z * self.player.vel.z)
            .sqrt();
        self.bob
            .update(dt, ground_speed, self.player.on_ground, landing);

        // Mining.
        if self.input.mouse_down(MouseButton::Left) && !self.ui.any_open() {
            let held = self.inventory.get(self.hotbar);
            let target =
                interaction::target(&self.world, self.player.eye(), self.player.forward());
            if let Some(pos) = interaction::tick_mining(
                &self.world,
                &mut self.mining,
                target,
                held,
                dt,
                self.mode,
            ) {
                let held = self.inventory.get(self.hotbar);
                for item in interaction::break_block(&mut self.world, pos, held, self.mode) {
                    let leftover = self.inventory.add(ItemStack::new(item, 1));
                    if leftover > 0 {
                        log::debug!("inventory full; {leftover} lost");
                    }
                }
                // Breaking a wall lets neighbors flow/fall into the hole.
                self.fluid.schedule_around(pos);
                self.mining = None;
            }
        } else {
            self.mining = None;
        }
    }

    // -- Input -------------------------------------------------------------

    fn handle_key(&mut self, code: KeyCode, state: ElementState) {
        let pressed = state == ElementState::Pressed;
        self.input.set_key(code, state);
        if !pressed {
            return;
        }
        match code {
            KeyCode::Escape => {
                if pressed {
                    self.toggle_pause();
                }
            }
            KeyCode::KeyE => {
                if pressed && self.screen == Screen::Playing {
                    if self.ui.any_open() {
                        self.close_ui();
                    } else {
                        self.ui.open_inventory(self.mode == GameMode::Creative);
                    }
                    self.refresh_pointer_lock();
                }
            }
            KeyCode::KeyF => {
                if pressed && self.screen == Screen::Playing {
                    self.player.flying = !self.player.flying;
                    self.player.vel.y = 0.0;
                }
            }
            KeyCode::KeyG => {
                if pressed && self.screen == Screen::Playing {
                    self.mode = match self.mode {
                        GameMode::Creative => GameMode::Survival,
                        GameMode::Survival => GameMode::Creative,
                    };
                    log::info!("mode: {:?}", self.mode);
                }
            }
            KeyCode::F3 => {
                if pressed {
                    self.ui.debug = !self.ui.debug;
                }
            }
            KeyCode::F5 => {
                if pressed {
                    if let Some(r) = &mut self.renderer {
                        let _ = r.reload_shaders();
                    }
                }
            }
            KeyCode::F11 => {
                if pressed {
                    if let Some(w) = &self.window {
                        let fullscreen = w.fullscreen().is_some();
                        w.set_fullscreen(if fullscreen {
                            None
                        } else {
                            Some(winit::window::Fullscreen::Borderless(None))
                        });
                    }
                }
            }
            KeyCode::Digit1
            | KeyCode::Digit2
            | KeyCode::Digit3
            | KeyCode::Digit4
            | KeyCode::Digit5
            | KeyCode::Digit6
            | KeyCode::Digit7
            | KeyCode::Digit8
            | KeyCode::Digit9
            | KeyCode::Digit0
                if self.screen == Screen::Playing =>
            {
                if let Some(d) = crate::input::digit_of(code) {
                    self.hotbar = d;
                }
            }
            _ => {}
        }
    }

    fn toggle_pause(&mut self) {
        match self.screen {
            Screen::Playing => {
                if self.ui.any_open() {
                    self.close_ui();
                } else {
                    self.screen = Screen::Paused;
                }
            }
            Screen::Paused => {
                self.screen = Screen::Playing;
            }
            Screen::Loading => {}
        }
        self.refresh_pointer_lock();
    }

    pub fn close_ui(&mut self) {
        self.ui.close_all();
        self.refresh_pointer_lock();
    }

    /// Lock or free the mouse depending on the current state.
    pub fn refresh_pointer_lock(&mut self) {
        let Some(window) = self.window() else {
            return;
        };
        let want_lock = self.screen == Screen::Playing && !self.ui.any_open();
        if want_lock {
            let _ = window.set_cursor_grab(CursorGrabMode::Locked);
            window.set_cursor_visible(false);
        } else {
            let _ = window.set_cursor_grab(CursorGrabMode::None);
            window.set_cursor_visible(true);
        }
    }

    // -- Frame -------------------------------------------------------------

    fn on_frame(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        if self.quit_requested {
            event_loop.exit();
            return;
        }
        let frame_start = Instant::now();
        let dt = frame_start
            .duration_since(self.last_frame)
            .as_secs_f32()
            .clamp(0.0, 0.25);
        self.last_frame = frame_start;
        self.time_seconds += dt;

        // FPS estimate (exponential moving average).
        let ms = dt * 1000.0;
        self.frame_ema = self.frame_ema * 0.9 + ms * 0.1;
        self.fps = 1000.0 / self.frame_ema.max(0.01);

        let Some(window) = self.window.clone() else {
            return;
        };
        if self.renderer.is_none() {
            return;
        }

        // Hot-reload shaders when they change on disk.
        if let Some(renderer) = self.renderer.as_mut() {
            if renderer.shaders_dirty() {
                let _ = renderer.reload_shaders();
            }
        }

        // Streaming.
        let center = ChunkPos::new(
            self.player.pos.x.div_euclid(16.0) as i32,
            self.player.pos.z.div_euclid(16.0) as i32,
        );
        self.chunk_mgr.update(
            &mut self.world,
            self.renderer.as_mut().expect("renderer"),
            center,
        );

        // Transition from loading once the spawn area is ready.
        if self.screen == Screen::Loading {
            let progress = self.chunk_mgr.load_progress(&self.world, center);
            if progress >= 1.0 {
                self.screen = Screen::Playing;
                self.refresh_pointer_lock();
            }
        }

        // Fixed-timestep simulation.
        self.sim_accum += dt;
        let mut steps = 0;
        while self.sim_accum >= TICK && steps < MAX_TICKS_PER_FRAME {
            self.tick(TICK);
            self.sim_accum -= TICK;
            steps += 1;
        }
        if steps == MAX_TICKS_PER_FRAME {
            self.sim_accum = 0.0; // dropped time: keep up with reality
        }

        // Camera + globals.
        let size = window.inner_size();
        let aspect = size.width as f32 / size.height.max(1) as f32;
        // Sprint FOV kick: eased zoom-out that reads as acceleration.
        let sprint_target =
            (self.sprint_active && self.screen == Screen::Playing) as i32 as f32;
        self.fov_blend += (sprint_target - self.fov_blend) * (1.0 - (-12.0 * dt).exp());
        let fov_kick = 1.0 + 0.085 * self.fov_blend * self.fov_blend;
        let bob_state = self.bob.state(self.player.right(), glam::Vec3::Y);
        let camera = Camera::from_player(
            &self.player,
            aspect,
            self.config.fov * fov_kick,
            self.chunk_mgr.render_distance(),
            &bob_state,
        );
        let underwater = self.player.eye_underwater();
        let sky = self.daynight.state();
        let globals = camera.globals(&sky, self.time_seconds, underwater, sky.star_visibility);

        // egui frame.
        let ppp = window.scale_factor() as f32;
        let raw = self.egui_state.as_mut().map(|s| s.take_egui_input(&window));
        let full_output = {
            let ctx = self.egui_ctx.clone();
            ctx.begin_pass(raw.unwrap_or_default());
            self.ui_frame();
            ctx.end_pass()
        };

        let screen_descriptor = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [size.width, size.height],
            pixels_per_point: ppp,
        };

        let egui_frame = EguiFrame {
            ctx: &self.egui_ctx,
            full_output: &full_output,
            screen_descriptor,
        };
        let stats = self
            .renderer
            .as_mut()
            .expect("renderer")
            .render(&globals, Some(&egui_frame));
        self.last_frame_stats = Some(stats);

        if let Some(state) = self.egui_state.as_mut() {
            state.handle_platform_output(&window, full_output.platform_output);
        }

        window.request_redraw();
    }

    /// Build the egui UI for this frame.
    fn ui_frame(&mut self) {
        let ctx = self.egui_ctx.clone();
        match self.screen {
            Screen::Loading => ui::loading_screen(&ctx, &self.chunk_mgr, &self.world),
            Screen::Playing => {
                ui::hud(&ctx, self);
                if self.ui.any_open() {
                    ui::overlay_screens(&ctx, self);
                }
            }
            Screen::Paused => {
                ui::pause_menu(&ctx, self);
            }
        }
    }
}

impl ApplicationHandler for Eldoria {
    fn resumed(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        if self.window.is_none() {
            self.open_window(event_loop);
            event_loop.set_control_flow(ControlFlow::Poll);
        }
    }

    fn suspended(&mut self, _event_loop: &winit::event_loop::ActiveEventLoop) {
        self.window = None;
        self.renderer = None;
        self.egui_state = None;
    }

    fn window_event(
        &mut self,
        event_loop: &winit::event_loop::ActiveEventLoop,
        window: winit::window::WindowId,
        event: WindowEvent,
    ) {
        if self.window().map(|w| w.id()) != Some(window) {
            return;
        }
        let Some(win) = self.window.clone() else {
            return;
        };

        // egui gets events only while a UI is open (pointer is free).
        if self.ui.any_open() || self.screen != Screen::Playing {
            if let Some(state) = self.egui_state.as_mut() {
                let response = state.on_window_event(&win, &event);
                if response.consumed {
                    return;
                }
            }
        }

        match &event {
            WindowEvent::CloseRequested => {
                event_loop.exit();
            }
            WindowEvent::Resized(size) => {
                if let Some(r) = self.renderer.as_mut() {
                    r.resize(size.width, size.height);
                }
            }
            WindowEvent::Focused(focused) => {
                if !*focused && self.screen == Screen::Playing && !self.ui.any_open() {
                    self.screen = Screen::Paused;
                    self.refresh_pointer_lock();
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    self.handle_key(code, event.state);
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                self.input.set_mouse(*button, *state);
                if *state == ElementState::Pressed
                    && self.screen == Screen::Playing
                    && !self.ui.any_open()
                    && *button == MouseButton::Right
                {
                    self.use_action();
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let dy = match delta {
                    winit::event::MouseScrollDelta::LineDelta(_, y) => *y,
                    winit::event::MouseScrollDelta::PixelDelta(p) => p.y as f32 / 40.0,
                };
                if dy != 0.0 && self.screen == Screen::Playing && !self.ui.any_open() {
                    self.hotbar =
                        (self.hotbar as i32 - dy.signum() as i32).rem_euclid(10) as usize;
                }
            }
            WindowEvent::CursorMoved { .. } => {
                // Look is driven by locked-pointer deltas in device_event.
            }
            _ => {}
        }
    }

    fn device_event(
        &mut self,
        _event_loop: &winit::event_loop::ActiveEventLoop,
        _device_id: winit::event::DeviceId,
        event: DeviceEvent,
    ) {
        if let DeviceEvent::MouseMotion { delta } = event {
            if self.screen == Screen::Playing && !self.ui.any_open() {
                let (dx, dy) = delta;
                self.player.look(
                    dx as f32 * self.config.sensitivity,
                    dy as f32 * self.config.sensitivity,
                );
            }
        }
    }

    fn about_to_wait(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        self.on_frame(event_loop);
    }
}

impl Eldoria {
    /// Right-click behavior: interact or place.
    fn use_action(&mut self) {
        let target = interaction::target(&self.world, self.player.eye(), self.player.forward());
        match interaction::use_target(&self.world, target) {
            interaction::UseAction::OpenCraftingTable => {
                self.ui.open_crafting_table();
                self.refresh_pointer_lock();
                return;
            }
            interaction::UseAction::None => {}
        }
        if let Some(held) = self.inventory.get(self.hotbar) {
            let item = held.item;
            // Placement rays pass through replaceable blocks (grass tufts,
            // water) so blocks fill the tuft's cell instead of stacking on
            // top of it.
            let target = interaction::target_placement(
                &self.world,
                self.player.eye(),
                self.player.forward(),
            );
            let placed =
                interaction::place_block(&mut self.world, target, item, &self.player.body());
            if placed {
                // Water sources start flowing; solid blocks dam a stream.
                let cell = target
                    .map(|hit| hit.pos.offset(hit.face.normal()))
                    .unwrap_or_default();
                self.fluid.schedule_around(cell);
                if self.mode == GameMode::Survival {
                    self.inventory.take_one(self.hotbar);
                }
            }
        }
    }
}

/// Find a dry, tree-free-ish spawn column near the origin.
fn find_spawn(gen: &OverworldGenerator) -> (i32, i32, i32) {
    for r in 0..64i32 {
        for dz in -r..=r {
            for dx in -r..=r {
                if dx.abs() != r && dz.abs() != r {
                    continue; // ring iteration
                }
                let (x, z) = (dx * 8, dz * 8);
                let h = gen.terrain.surface(x, z);
                if h > eldoria_worldgen::SEA_LEVEL + 1 && h < 90 && gen.tree_at(x, z).is_none()
                {
                    return (x, z, h);
                }
            }
        }
    }
    (0, 0, gen.terrain.surface(0, 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spawn_finder_locates_land() {
        let gen = OverworldGenerator::new(7);
        let (x, z, y) = find_spawn(&gen);
        assert!(y > eldoria_worldgen::SEA_LEVEL, "spawn must be above water");
        assert_eq!(gen.terrain.surface(x, z), y);
    }
}
