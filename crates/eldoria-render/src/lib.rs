//! `eldoria-render` — the wgpu renderer.
//!
//! Owns the surface, pipelines, shader modules, texture array and uploaded
//! section geometry. One [`Renderer`] lives for the window's lifetime.
//!
//! Frame structure: **shadow pass** (sun cascade, depth-only, alpha-tested)
//! → **sky** (fullscreen analytic gradient, clouds; clears the HDR scene
//! target) → **opaque terrain** → **alpha-tested cutout** → **translucent
//! water** (back-to-front per section) → **post** (ACES tonemap, sun bloom,
//! underwater refraction) → **egui** overlay.

// `deny` (not `forbid`) is kept for future platform-specific needs; the
// crate itself contains no unsafe code.
#![forbid(unsafe_code)]

pub mod frustum;
pub mod globals;
pub mod gpu_sections;
pub mod shader_manager;
pub mod shadow;
pub mod textures;

use std::sync::Arc;

use eldoria_mesh::{SectionMesh, TerrainVertex};
use glam::Vec3;
use wgpu::util::DeviceExt;
use winit::window::Window;

use frustum::Frustum;
use globals::Globals;
use gpu_sections::{GpuSectionStore, SectionKey};
use shader_manager::ShaderSources;
use shadow::{FADE_START, SHADOW_MAP_SIZE};

/// Errors the renderer can produce.
#[derive(Debug, thiserror::Error)]
pub enum RenderError {
    #[error("no suitable GPU adapter found")]
    NoAdapter,
    #[error("device request failed: {0}")]
    Device(String),
    #[error("surface configuration failed: {0}")]
    Surface(String),
}

/// Per-frame statistics for the debug overlay.
#[derive(Debug, Clone, Copy, Default)]
pub struct FrameStats {
    pub sections_drawn: usize,
    pub triangles: u32,
}

/// Everything needed to composite one egui frame.
pub struct EguiFrame<'a> {
    pub ctx: &'a egui::Context,
    pub full_output: &'a egui::FullOutput,
    pub screen_descriptor: egui_wgpu::ScreenDescriptor,
}

/// Size of the per-section push constant: one `vec4<f32>` world origin fed
/// to the vertex stage (see `terrain.wgsl` / `water.wgsl` / `shadow.wgsl`).
///
/// wgpu gates push constants behind **two** separate opt-ins: the
/// [`wgpu::Features::PUSH_CONSTANTS`] device feature *and* a non-zero
/// [`wgpu::Limits::max_push_constant_size`] (which defaults to 0).
/// Requesting only the feature lets device creation succeed, then pipeline
/// layout creation fails with "push constant ... exceeds device push
/// constant size limit 0..0" — seen on first run on Metal. Both are
/// requested together in [`Renderer::new`], and a unit test cross-checks
/// this constant against the shaders' push constant block.
const SECTION_PUSH_CONST_BYTES: u32 = std::mem::size_of::<[f32; 4]>() as u32;

/// The renderer.
pub struct Renderer {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    pub adapter_name: String,

    globals_buffer: wgpu::Buffer,
    bind_group_layout: wgpu::BindGroupLayout,
    bind_group: wgpu::BindGroup,

    /// HDR scene color target (linear light, post-processed to the surface).
    scene_texture: wgpu::Texture,
    scene_view: wgpu::TextureView,
    post_bind_group_layout: wgpu::BindGroupLayout,
    post_sampler: wgpu::Sampler,
    post_pipeline: wgpu::RenderPipeline,
    post_bind_group: wgpu::BindGroup,

    /// Sun shadow cascade (depth-only).
    shadow_view: wgpu::TextureView,
    shadow_pipeline: wgpu::RenderPipeline,
    shadow_pipeline_layout: wgpu::PipelineLayout,
    /// Bind group without the shadow map — see `shadow_bind_group_entries`.
    shadow_bind_group: wgpu::BindGroup,

    pipeline_terrain: wgpu::RenderPipeline,
    pipeline_cutout: wgpu::RenderPipeline,
    pipeline_water: wgpu::RenderPipeline,
    pipeline_sky: wgpu::RenderPipeline,

    depth_view: wgpu::TextureView,
    depth_format: wgpu::TextureFormat,

    pub shaders: ShaderSources,
    pub sections: GpuSectionStore,
    pub egui_renderer: egui_wgpu::Renderer,
}

/// Begin a render pass with the 'static lifetime egui-wgpu requires.
/// wgpu's `forget_lifetime` is sound here: the pass is finished before
/// the encoder is submitted and nothing outlives this frame.
fn begin_static_pass<'e>(
    encoder: &'e mut wgpu::CommandEncoder,
    descriptor: &wgpu::RenderPassDescriptor<'e>,
) -> wgpu::RenderPass<'static> {
    encoder.begin_render_pass(descriptor).forget_lifetime()
}

impl Renderer {
    /// Create the renderer for `window`. Async (adapter/device requests).
    pub async fn new(window: Arc<Window>) -> Result<Self, RenderError> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::default());
        let surface = instance
            .create_surface(window.clone())
            .map_err(|e| RenderError::Surface(e.to_string()))?;

        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                force_fallback_adapter: false,
            })
            .await
            .ok_or(RenderError::NoAdapter)?;

        let adapter_name = adapter.get_info().name;

        // Every native wgpu backend (Metal, Vulkan, DX12, OpenGL) provides
        // push constants, but check anyway so an exotic adapter fails with a
        // clear message instead of an opaque validation panic mid-init.
        if !adapter.features().contains(wgpu::Features::PUSH_CONSTANTS) {
            return Err(RenderError::Device(
                "adapter does not support push constants; try another GPU or \
                 force a backend via the WGPU_BACKEND environment variable"
                    .into(),
            ));
        }

        let (device, queue) = adapter
            .request_device(
                &wgpu::DeviceDescriptor {
                    label: Some("eldoria-device"),
                    // Per-section origins ride in push constants. wgpu needs
                    // the feature flag AND a matching limit requested up
                    // front; the limit defaults to 0, which device creation
                    // accepts only to fail later at pipeline layout creation
                    // (the first-run Metal crash).
                    required_features: wgpu::Features::PUSH_CONSTANTS,
                    required_limits: wgpu::Limits {
                        max_push_constant_size: SECTION_PUSH_CONST_BYTES,
                        ..Default::default()
                    },
                    memory_hints: wgpu::MemoryHints::Performance,
                },
                None,
            )
            .await
            .map_err(|e| RenderError::Device(e.to_string()))?;

        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| f.is_srgb())
            .or_else(|| caps.formats.first().copied())
            .ok_or_else(|| RenderError::Surface("no surface formats".into()))?;
        let size = window.inner_size();
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);

        // --- Globals --------------------------------------------------------
        let globals_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("globals"),
            contents: bytemuck::bytes_of(&[Globals {
                view_proj: [[0.0; 4]; 4],
                cam_pos: [0.0; 4],
                sun_dir: [0.0, 1.0, 0.0, 0.0],
                sun_color: [1.0, 1.0, 1.0, 1.0],
                fog_color: [0.6, 0.75, 0.95, 100.0],
                fog_params: [200.0, 0.0, 0.0, 1.0],
                cam_right: [1.0, 0.0, 0.0, 0.0],
                cam_up: [0.0, 1.0, 0.0, 0.0],
                cam_forward: [0.0, 0.0, -1.0, 0.0],
                sky_params: [0.5, 1.0, 0.0, 0.0],
                sky_horizon: [0.7, 0.8, 0.95, 1.0],
                sky_zenith: [0.3, 0.5, 0.9, 1.0],
                shadow_view_proj: [[0.0; 4]; 4],
                shadow_params: [0.0, 0.0, FADE_START, 0.0],
                post_params: [1.0, 1.0, 1.0, 0.0],
            }]),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        // --- Tile texture array + sampler -------------------------------------
        let (tile_texture, _tile_view) = Self::create_tile_array(&device, &queue);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("tiles-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });

        // --- Shadow cascade resources -----------------------------------------
        let shadow_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("shadow-map"),
            size: wgpu::Extent3d {
                width: SHADOW_MAP_SIZE,
                height: SHADOW_MAP_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let shadow_view = shadow_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadow-cmp"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Nearest,
            compare: Some(wgpu::CompareFunction::Less),
            ..Default::default()
        });

        // --- Bind group layout (scene) ----------------------------------------
        let bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("scene-layout"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: wgpu::BufferSize::new(Globals::WGSL_SIZE),
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2Array,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 3,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Depth,
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 4,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                        count: None,
                    },
                ],
            });

        // --- Shadow pass bind group ------------------------------------------
        // The shadow pass must NOT reuse the scene bind group: it writes the
        // shadow map as its depth-stencil attachment, and a texture cannot be
        // a sampled RESOURCE and a DEPTH_STENCIL_WRITE attachment within one
        // render pass (usage scope) — wgpu rejects the pass with
        // "conflicting usages". shadow.wgsl only needs globals and the tile
        // array (foliage alpha tests), so it gets its own bind group without
        // the shadow map. Entries live in `shadow_bind_group_entries()`.
        let shadow_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("shadow-layout"),
                entries: &shadow_bind_group_entries(),
            });
        let shadow_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shadow-bind"),
            layout: &shadow_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: globals_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&tile_texture),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        let shadow_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("shadow-pipeline-layout"),
                bind_group_layouts: &[&shadow_bind_group_layout],
                push_constant_ranges: &[wgpu::PushConstantRange {
                    stages: wgpu::ShaderStages::VERTEX,
                    range: 0..SECTION_PUSH_CONST_BYTES,
                }],
            });

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scene-bind"),
            layout: &bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: globals_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&tile_texture),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&shadow_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(&shadow_sampler),
                },
            ],
        });

        // --- HDR scene target + post pass -------------------------------------
        let (scene_texture, scene_view) =
            Self::create_scene_texture(&device, config.width, config.height);
        let post_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("post-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let post_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("post-layout"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: wgpu::BufferSize::new(Globals::WGSL_SIZE),
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            });
        let post_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("post-bind"),
            layout: &post_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: globals_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&scene_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&post_sampler),
                },
            ],
        });

        let depth_format = wgpu::TextureFormat::Depth24Plus;
        let depth_view =
            Self::create_depth_view(&device, config.width, config.height, depth_format);

        // --- Pipelines ---------------------------------------------------------
        let shaders = ShaderSources::load();
        let (pipeline_terrain, pipeline_cutout, pipeline_water, _terrain_layout) =
            Self::create_terrain_pipelines(
                &device,
                SCENE_FORMAT,
                depth_format,
                &bind_group_layout,
                &shaders,
            );
        let (pipeline_sky, _sky_layout) =
            Self::create_sky_pipeline(&device, SCENE_FORMAT, &bind_group_layout, &shaders);
        let shadow_pipeline =
            Self::create_shadow_pipeline(&device, &shadow_pipeline_layout, &shaders);
        let post_pipeline = Self::create_post_pipeline(
            &device,
            config.format,
            &post_bind_group_layout,
            &shaders,
        );

        let egui_renderer = egui_wgpu::Renderer::new(&device, config.format, None, 1, false);

        Ok(Self {
            device,
            queue,
            surface,
            config,
            adapter_name,
            globals_buffer,
            bind_group_layout,
            bind_group,
            scene_texture,
            scene_view,
            post_bind_group_layout,
            post_sampler,
            post_pipeline,
            post_bind_group,
            shadow_view,
            shadow_pipeline,
            shadow_pipeline_layout,
            shadow_bind_group,
            pipeline_terrain,
            pipeline_cutout,
            pipeline_water,
            pipeline_sky,
            depth_view,
            depth_format,
            shaders,
            sections: GpuSectionStore::default(),
            egui_renderer,
        })
    }

    /// HDR scene target: linear rgba16float.
    fn create_scene_texture(
        device: &wgpu::Device,
        width: u32,
        height: u32,
    ) -> (wgpu::Texture, wgpu::TextureView) {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("scene-hdr"),
            size: wgpu::Extent3d {
                width: width.max(1),
                height: height.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: SCENE_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        (texture, view)
    }

    fn create_depth_view(
        device: &wgpu::Device,
        width: u32,
        height: u32,
        format: wgpu::TextureFormat,
    ) -> wgpu::TextureView {
        device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("depth"),
                size: wgpu::Extent3d {
                    width: width.max(1),
                    height: height.max(1),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
            .create_view(&wgpu::TextureViewDescriptor::default())
    }

    /// The 29+ tile texture array with a CPU mip chain.
    fn create_tile_array(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> (wgpu::TextureView, wgpu::Texture) {
        let tiles = textures::generate_all_tiles();
        let mips = textures::generate_mips(&tiles);
        let layers = tiles.len() as u32;
        let mip_count = mips.len() as u32;

        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("tiles"),
            size: wgpu::Extent3d {
                width: textures::TILE_SIZE as u32,
                height: textures::TILE_SIZE as u32,
                depth_or_array_layers: layers,
            },
            mip_level_count: mip_count,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });

        for (level, data) in mips.iter().enumerate() {
            let (layout, extent) = tile_mip_copy(level as u32, layers);
            queue.write_texture(
                wgpu::ImageCopyTexture {
                    texture: &texture,
                    mip_level: level as u32,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                bytemuck::cast_slice(data),
                layout,
                extent,
            );
        }

        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        (view, texture)
    }

    fn create_terrain_pipelines(
        device: &wgpu::Device,
        color_format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
        layout: &wgpu::BindGroupLayout,
        shaders: &ShaderSources,
    ) -> (
        wgpu::RenderPipeline,
        wgpu::RenderPipeline,
        wgpu::RenderPipeline,
        wgpu::PipelineLayout,
    ) {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("terrain"),
            source: wgpu::ShaderSource::Wgsl(shaders.terrain.as_str().into()),
        });

        let terrain_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("terrain-layout"),
            bind_group_layouts: &[layout],
            push_constant_ranges: &[wgpu::PushConstantRange {
                stages: wgpu::ShaderStages::VERTEX,
                range: 0..SECTION_PUSH_CONST_BYTES,
            }],
        });

        let vertex_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<TerrainVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &[
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x3,
                    offset: 0,
                    shader_location: 0,
                },
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x2,
                    offset: 12,
                    shader_location: 1,
                },
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Uint32,
                    offset: 20,
                    shader_location: 2,
                },
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Uint32,
                    offset: 24,
                    shader_location: 3,
                },
            ],
        };

        let make = |entry: &str, blend: Option<wgpu::BlendState>, depth_write: bool| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(&format!("terrain-{entry}")),
                layout: Some(&terrain_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: "vs_main",
                    buffers: std::slice::from_ref(&vertex_layout),
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: entry,
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color_format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode: None, // neighbor culling leaves no backfaces worth rejecting
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: depth_format,
                    depth_write_enabled: depth_write,
                    depth_compare: wgpu::CompareFunction::Less,
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                multiview: None,
                cache: None,
            })
        };

        let opaque = make("fs_main", None, true);
        let cutout = make("fs_cutout", None, true);
        let water = make("fs_main", Some(wgpu::BlendState::ALPHA_BLENDING), false);
        (opaque, cutout, water, terrain_layout)
    }

    /// Depth-only sun pass with alpha testing so foliage casts honest
    /// shadows. Uses the dedicated shadow bind group (globals + tiles, never
    /// the shadow map itself) and the same push-constant layout as terrain.
    fn create_shadow_pipeline(
        device: &wgpu::Device,
        pipeline_layout: &wgpu::PipelineLayout,
        shaders: &ShaderSources,
    ) -> wgpu::RenderPipeline {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("shadow"),
            source: wgpu::ShaderSource::Wgsl(shaders.shadow.as_str().into()),
        });
        let vertex_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<TerrainVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &[
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x3,
                    offset: 0,
                    shader_location: 0,
                },
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x2,
                    offset: 12,
                    shader_location: 1,
                },
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Uint32,
                    offset: 20,
                    shader_location: 2,
                },
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Uint32,
                    offset: 24,
                    shader_location: 3,
                },
            ],
        };
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("shadow"),
            layout: Some(pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: "vs_main",
                buffers: std::slice::from_ref(&vertex_layout),
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: "fs_main",
                compilation_options: Default::default(),
                targets: &[],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::Less,
                stencil: Default::default(),
                // Slope-scaled bias keeps block faces off their own shadow.
                bias: wgpu::DepthBiasState {
                    constant: 1,
                    slope_scale: 1.5,
                    clamp: 2.0,
                },
            }),
            multisample: Default::default(),
            multiview: None,
            cache: None,
        })
    }

    fn create_post_pipeline(
        device: &wgpu::Device,
        target_format: wgpu::TextureFormat,
        layout: &wgpu::BindGroupLayout,
        shaders: &ShaderSources,
    ) -> wgpu::RenderPipeline {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("post"),
            source: wgpu::ShaderSource::Wgsl(shaders.post.as_str().into()),
        });
        let post_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("post-pipeline-layout"),
            bind_group_layouts: &[layout],
            push_constant_ranges: &[],
        });
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("post"),
            layout: Some(&post_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: "vs_main",
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: "fs_main",
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            multiview: None,
            cache: None,
        })
    }

    fn create_sky_pipeline(
        device: &wgpu::Device,
        color_format: wgpu::TextureFormat,
        layout: &wgpu::BindGroupLayout,
        shaders: &ShaderSources,
    ) -> (wgpu::RenderPipeline, wgpu::PipelineLayout) {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sky"),
            source: wgpu::ShaderSource::Wgsl(shaders.sky.as_str().into()),
        });
        let sky_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sky-layout"),
            bind_group_layouts: &[layout],
            push_constant_ranges: &[],
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("sky"),
            layout: Some(&sky_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: "vs_main",
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: "fs_main",
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth24Plus,
                depth_write_enabled: false,
                depth_compare: wgpu::CompareFunction::Always,
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            multiview: None,
            cache: None,
        });
        (pipeline, sky_layout)
    }

    /// Re-read shaders from disk and rebuild all pipelines (F5 / hot reload).
    pub fn reload_shaders(&mut self) -> Result<(), RenderError> {
        self.shaders = ShaderSources::load();
        for (name, src) in [
            ("terrain", self.shaders.terrain.as_str()),
            ("water", self.shaders.water.as_str()),
            ("sky", self.shaders.sky.as_str()),
            ("shadow", self.shaders.shadow.as_str()),
            ("post", self.shaders.post.as_str()),
        ] {
            shader_manager::validate_wgsl(src)
                .map_err(|e| RenderError::Surface(format!("{name}.wgsl: {e}")))?;
        }
        let (t, c, w, _terrain_layout) = Self::create_terrain_pipelines(
            &self.device,
            SCENE_FORMAT,
            self.depth_format,
            &self.bind_group_layout,
            &self.shaders,
        );
        self.pipeline_terrain = t;
        self.pipeline_cutout = c;
        self.pipeline_water = w;
        let (sky, _sky_layout) = Self::create_sky_pipeline(
            &self.device,
            SCENE_FORMAT,
            &self.bind_group_layout,
            &self.shaders,
        );
        self.pipeline_sky = sky;
        self.shadow_pipeline = Self::create_shadow_pipeline(
            &self.device,
            &self.shadow_pipeline_layout,
            &self.shaders,
        );
        self.post_pipeline = Self::create_post_pipeline(
            &self.device,
            self.config.format,
            &self.post_bind_group_layout,
            &self.shaders,
        );
        log::info!("shaders reloaded");
        Ok(())
    }

    /// True when any shader file changed on disk (cheap mtime check).
    pub fn shaders_dirty(&self) -> bool {
        self.shaders.sources_changed()
    }

    /// Resize the surface, HDR scene target and depth buffer.
    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
        self.depth_view =
            Self::create_depth_view(&self.device, width, height, self.depth_format);
        let (scene_texture, scene_view) =
            Self::create_scene_texture(&self.device, width, height);
        self.scene_texture = scene_texture;
        self.scene_view = scene_view;
        // Rebind the post pass to the fresh scene texture.
        let post_bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("post-bind"),
            layout: &self.post_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.globals_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&self.scene_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.post_sampler),
                },
            ],
        });
        self.post_bind_group = post_bind_group;
    }

    /// Upload (or replace) a section's geometry.
    pub fn upload_section(&mut self, key: SectionKey, mesh: &SectionMesh, origin: [f32; 3]) {
        self.sections.upload(&self.device, key, mesh, origin);
    }

    /// Drop a section's GPU buffers (streamed-out chunk).
    pub fn remove_section(&mut self, key: &SectionKey) {
        self.sections.remove(key);
    }

    pub fn remove_chunk(&mut self, chunk: &eldoria_core::ChunkPos) {
        let keys: Vec<SectionKey> = self
            .sections
            .iter()
            .filter(|(k, _)| k.chunk == *chunk)
            .map(|(k, _)| *k)
            .collect();
        for k in keys {
            self.sections.remove(&k);
        }
    }

    pub fn section_count(&self) -> usize {
        self.sections.len()
    }

    /// Render one frame. Returns draw statistics.
    pub fn render(&mut self, globals: &Globals, egui: Option<&EguiFrame>) -> FrameStats {
        self.queue
            .write_buffer(&self.globals_buffer, 0, bytemuck::bytes_of(&[*globals]));

        let frame = match self.surface.get_current_texture() {
            Ok(f) => f,
            Err(_) => {
                // Outdated/lost surface: reconfigure and skip this frame.
                self.surface.configure(&self.device, &self.config);
                return FrameStats::default();
            }
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame"),
            });

        let fog = globals.fog_color;
        let frustum =
            Frustum::from_view_proj(&glam::Mat4::from_cols_array_2d(&globals.view_proj));

        // Visible sections, front-to-back for opaque (better early-z).
        let mut visible: Vec<(&SectionKey, &gpu_sections::GpuSection)> = Vec::new();
        for (key, section) in self.sections.iter() {
            let o = section.origin;
            let min = Vec3::new(o[0], o[1], o[2]);
            let max = min + Vec3::splat(16.0);
            if frustum.intersects_aabb(min, max) {
                visible.push((key, section));
            }
        }
        let cam = Vec3::new(globals.cam_pos[0], globals.cam_pos[1], globals.cam_pos[2]);
        visible.sort_by_key(|(_, s)| {
            let o = s.origin;
            -((o[0] - cam.x).mul_add(
                o[0] - cam.x,
                (o[1] - cam.y).mul_add(o[1] - cam.y, (o[2] - cam.z) * (o[2] - cam.z)),
            ) as i64)
        });

        let mut stats = FrameStats {
            sections_drawn: visible.len(),
            triangles: 0,
        };

        // Shadows are worth a full extra geometry pass only while the sun
        // contributes meaningfully.
        let shadows_on = globals.shadow_params[1] > 0.02;

        {
            // --- Pass 0: sun shadow cascade (depth only) -----------------------
            if shadows_on {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("shadow"),
                    color_attachments: &[],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &self.shadow_view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(1.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
                pass.set_pipeline(&self.shadow_pipeline);
                for (_, section) in &visible {
                    for b in [&section.opaque, &section.cutout].into_iter().flatten() {
                        let origin = [
                            section.origin[0],
                            section.origin[1],
                            section.origin[2],
                            0.0f32,
                        ];
                        pass.set_push_constants(
                            wgpu::ShaderStages::VERTEX,
                            0,
                            bytemuck::bytes_of(&origin),
                        );
                        pass.set_bind_group(0, &self.shadow_bind_group, &[]);
                        pass.set_vertex_buffer(0, b.vertex.slice(..));
                        pass.set_index_buffer(b.index.slice(..), wgpu::IndexFormat::Uint32);
                        pass.draw_indexed(0..b.index_count, 0, 0..1);
                    }
                }
            }

            // --- Pass 1: sky (clears the HDR target + depth) --------------------
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("sky"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.scene_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: fog[0] as f64,
                            g: fog[1] as f64,
                            b: fog[2] as f64,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.pipeline_sky);
            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.draw(0..3, 0..1);
        }

        {
            // --- Pass 2: terrain (opaque, cutout, water) -----------------------
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("terrain"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.scene_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });

            let draw_set =
                |pass: &mut wgpu::RenderPass,
                 pipeline: &wgpu::RenderPipeline,
                 section: &gpu_sections::GpuSection,
                 buffers: &Option<gpu_sections::BufferSet>| {
                    let Some(b) = buffers else { return };
                    pass.set_pipeline(pipeline);
                    let origin = [
                        section.origin[0],
                        section.origin[1],
                        section.origin[2],
                        0.0f32,
                    ];
                    pass.set_push_constants(
                        wgpu::ShaderStages::VERTEX,
                        0,
                        bytemuck::bytes_of(&origin),
                    );
                    pass.set_bind_group(0, &self.bind_group, &[]);
                    pass.set_vertex_buffer(0, b.vertex.slice(..));
                    pass.set_index_buffer(b.index.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..b.index_count, 0, 0..1);
                };

            // Opaque and cutout, front to back.
            for (_, section) in &visible {
                draw_set(&mut pass, &self.pipeline_terrain, section, &section.opaque);
                draw_set(&mut pass, &self.pipeline_cutout, section, &section.cutout);
            }
            // Water, back to front for correct blending.
            for (_, section) in visible.iter().rev() {
                draw_set(&mut pass, &self.pipeline_water, section, &section.liquid);
            }
        }

        for (_, s) in &visible {
            for b in [&s.opaque, &s.cutout, &s.liquid].into_iter().flatten() {
                stats.triangles += b.index_count / 3;
            }
        }

        {
            // --- Pass 3: post (HDR scene -> swapchain) ---------------------------
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("post"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.post_pipeline);
            pass.set_bind_group(0, &self.post_bind_group, &[]);
            pass.draw(0..3, 0..1);
        }

        // --- Pass 4: egui --------------------------------------------------
        let mut extra_buffers: Vec<wgpu::CommandBuffer> = Vec::new();
        if let Some(frame_data) = egui {
            for (id, delta) in &frame_data.full_output.textures_delta.set {
                self.egui_renderer
                    .update_texture(&self.device, &self.queue, *id, delta);
            }
            let paint_jobs = frame_data.ctx.tessellate(
                frame_data.full_output.shapes.clone(),
                frame_data.screen_descriptor.pixels_per_point,
            );
            extra_buffers = self.egui_renderer.update_buffers(
                &self.device,
                &self.queue,
                &mut encoder,
                &paint_jobs,
                &frame_data.screen_descriptor,
            );

            {
                let pass_descriptor = wgpu::RenderPassDescriptor {
                    label: Some("egui"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                };
                // SAFETY: `forget_lifetime` extends the pass lifetime to
                // satisfy egui-wgpu's 'static signature. The pass is finished
                // before the encoder is submitted and nothing outlives this
                // block.
                let mut pass = begin_static_pass(&mut encoder, &pass_descriptor);
                self.egui_renderer.render(
                    &mut pass,
                    &paint_jobs,
                    &frame_data.screen_descriptor,
                );
            }

            for id in &frame_data.full_output.textures_delta.free {
                self.egui_renderer.free_texture(id);
            }
        }

        self.queue
            .submit(std::iter::once(encoder.finish()).chain(extra_buffers));
        frame.present();

        stats
    }
}

/// The linear HDR format used for the offscreen scene target.
const SCENE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// Upload layout for one mip level of the tile array: every mip level's data
/// is the layer-major concatenation of all tiles, so a row spans exactly one
/// layer (`bytes_per_row = w * 4`) and layers are separated by
/// `bytes_per_row * rows_per_image`. Multiplying the pitch by the layer count
/// here once made wgpu demand a `layers`-times larger source buffer — a
/// validation error only reachable on real hardware, kept in check by the
/// regression test below.
fn tile_mip_copy(level: u32, layers: u32) -> (wgpu::ImageDataLayout, wgpu::Extent3d) {
    let w = (textures::TILE_SIZE >> level) as u32;
    (
        wgpu::ImageDataLayout {
            offset: 0,
            bytes_per_row: Some(w * 4),
            rows_per_image: Some(w),
        },
        wgpu::Extent3d {
            width: w,
            height: w,
            depth_or_array_layers: layers,
        },
    )
}

/// Bind group entries for the shadow pass — exactly the scene bindings the
/// depth-only pass needs (globals, tile array, sampler) and deliberately
/// WITHOUT the shadow map: that texture is the pass's depth-stencil
/// attachment, and wgpu forbids a texture from being a sampled RESOURCE and
/// a DEPTH_STENCIL_WRITE attachment in the same render pass (usage scope).
/// Kept as a pure function so the regression test can assert the entries.
fn shadow_bind_group_entries() -> [wgpu::BindGroupLayoutEntry; 3] {
    [
        wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: wgpu::BufferSize::new(Globals::WGSL_SIZE),
            },
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: 1,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2Array,
                multisampled: false,
            },
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: 2,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Regression test for the first-run Metal crash: wgpu gates push
    /// constants behind BOTH a device feature and a non-zero
    /// `max_push_constant_size` limit, and the WGSL push constant block must
    /// fit inside that limit. Parses the shaders with naga and cross-checks
    /// the actual `var<push_constant>` block size against the Rust-side
    /// constant, so neither side can drift silently.
    #[test]
    fn shader_push_constant_block_fits_requested_limit() {
        let sources = ShaderSources::load();
        for (name, src) in [
            ("terrain", sources.terrain.as_str()),
            ("water", sources.water.as_str()),
            ("shadow", sources.shadow.as_str()),
        ] {
            let module = naga::front::wgsl::parse_str(src)
                .unwrap_or_else(|e| panic!("{name}.wgsl failed to parse: {e}"));
            let push_sizes: Vec<u32> = module
                .global_variables
                .iter()
                .filter(|(_, var)| var.space == naga::AddressSpace::PushConstant)
                .map(|(_, var)| module.types[var.ty].inner.size(module.to_ctx()))
                .collect();
            assert_eq!(
                push_sizes,
                [SECTION_PUSH_CONST_BYTES],
                "{name}.wgsl: push constant block must match SECTION_PUSH_CONST_BYTES \
                 (the device limit requested in Renderer::new)"
            );
        }
    }

    /// Shadow strength at high noon must be strong enough to see.
    #[test]
    fn shadow_strength_is_meaningful() {
        use super::shadow::shadow_strength as s;
        assert!(s(0.8) > 0.6, "noon shadows: {}", s(0.8));
        assert_eq!(s(-0.3), 0.0, "no shadows from a sun below the horizon");
    }

    /// Regression test for the second first-run Metal crash: the tile-array
    /// upload once multiplied the row pitch by the layer count, so wgpu
    /// demanded 1,113,088 bytes from a 33,792-byte source buffer. Replicates
    /// wgpu-core's `validate_linear_texture_data` size formula against the
    /// exact layout `create_tile_array` passes (`Queue::write_texture` skips
    /// the 256-byte row alignment, so only pitch/rows/data-size must hold) —
    /// no GPU required, which is the only place this can be checked in CI.
    #[test]
    fn tile_array_upload_layout_satisfies_wgpu_validation() {
        let tiles = textures::generate_all_tiles();
        let mips = textures::generate_mips(&tiles);
        let layers = tiles.len() as u64;
        assert!(
            layers > 1,
            "array upload path only exists when several tiles share the texture"
        );

        for (level, data) in mips.iter().enumerate() {
            let (layout, extent) = tile_mip_copy(level as u32, layers as u32);
            let w = extent.width as u64;
            let h = extent.height as u64;
            let depth = extent.depth_or_array_layers as u64;

            // Layout sanity from wgpu's own checks.
            let bytes_per_row = layout.bytes_per_row.unwrap() as u64;
            let rows_per_image = layout.rows_per_image.unwrap() as u64;
            assert!(bytes_per_row >= w * 4, "mip {level}: pitch too small");
            assert!(rows_per_image >= h, "mip {level}: rows per image too small");

            // The mip data must be exactly the layer-major concatenation
            // (`data` holds `[u8; 4]` elements, so 4 bytes each).
            assert_eq!(
                data.len() as u64 * 4,
                layers * w * h * 4,
                "mip {level} data must cover every layer"
            );

            // wgpu's required source size for this layout:
            // bytes_per_image * (depth - 1) + bytes_per_row * (h - 1) + w * 4.
            let required =
                bytes_per_row * rows_per_image * (depth - 1) + bytes_per_row * (h - 1) + w * 4;
            let available = data.len() as u64 * 4;
            assert!(
                required <= available,
                "mip {level}: wgpu requires {required} source bytes but only {available} exist"
            );
        }
    }

    /// Regression test for the third first-run Metal crash: the shadow pass
    /// reused the scene bind group, which binds the shadow map as a sampled
    /// resource — while the pass wrote that same texture as its depth
    /// attachment. wgpu forbids a texture from being RESOURCE and
    /// DEPTH_STENCIL_WRITE within one render pass ("conflicting usages" at
    /// `RenderPass::end`, hardware-only since CI has no adapter). The shadow
    /// pipeline now has its own bind group; these two checks pin both sides:
    /// the Rust layout must contain no depth-sampled texture or comparison
    /// sampler, and shadow.wgsl must not declare any either.
    #[test]
    fn shadow_bind_group_never_binds_the_shadow_map() {
        for entry in shadow_bind_group_entries() {
            match entry.ty {
                wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    ..
                } => panic!("binding {} must not sample a depth texture", entry.binding),
                wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison) => {
                    panic!("binding {} must not be a comparison sampler", entry.binding)
                }
                _ => {}
            }
        }
    }

    #[test]
    fn shadow_shader_never_declares_the_shadow_map() {
        let module = naga::front::wgsl::parse_str(ShaderSources::load().shadow.as_str())
            .expect("shadow.wgsl parses");
        for (_, var) in module.global_variables.iter() {
            match module.types[var.ty].inner {
                naga::TypeInner::Image {
                    class: naga::ImageClass::Depth { .. },
                    ..
                } => panic!(
                    "shadow.wgsl must not sample a depth texture — the pass \
                     writes the shadow map as its depth attachment"
                ),
                naga::TypeInner::Sampler { comparison: true } => panic!(
                    "shadow.wgsl must not use a comparison sampler — the pass \
                     writes the shadow map as its depth attachment"
                ),
                _ => {}
            }
        }
    }
}
