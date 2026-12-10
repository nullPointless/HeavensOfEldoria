// Terrain (opaque + cutout) rendering.
//
// Vertex inputs carry section-local positions; the section's world origin is
// provided per-draw as a push constant. Light is packed per vertex:
//   sky (0..15) | block (0..15) << 8 | shade (0..255) << 16

struct Globals {
    view_proj: mat4x4<f32>,
    cam_pos: vec4<f32>,
    sun_dir: vec4<f32>,
    sun_color: vec4<f32>,      // rgb + day_light in w
    fog_color: vec4<f32>,      // rgb + fog_start in w
    fog_params: vec4<f32>,     // fog_end, time, underwater, day_factor
    cam_right: vec4<f32>,
    cam_up: vec4<f32>,
    cam_forward: vec4<f32>,
    sky_params: vec4<f32>,     // tan_half_fov, aspect, star_visibility, _
    sky_horizon: vec4<f32>,
    sky_zenith: vec4<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(1) var tiles: texture_2d_array<f32>;
@group(0) @binding(2) var tiles_sampler: sampler;

var<push_constant> section_origin: vec4<f32>;

struct VsIn {
    @location(0) pos: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) layer: u32,
    @location(3) light_packed: u32,
};

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) layer: u32,
    @location(2) world_pos: vec3<f32>,
    @location(3) sky_block: vec2<f32>,
    @location(4) shade: f32,
};

@vertex
fn vs_main(in: VsIn) -> VsOut {
    let world = in.pos + section_origin.xyz;
    var out: VsOut;
    out.position = globals.view_proj * vec4<f32>(world, 1.0);
    out.uv = in.uv;
    out.layer = in.layer;
    out.world_pos = world;
    out.sky_block = vec2<f32>(
        f32(in.light_packed & 0xFFu),
        f32((in.light_packed >> 8u) & 0xFFu),
    ) / 15.0;
    out.shade = f32((in.light_packed >> 16u) & 0xFFu) / 255.0;
    return out;
}

fn apply_lighting(albedo: vec3<f32>, in: VsOut) -> vec3<f32> {
    let day = globals.sun_color.w;
    let sky_l = in.sky_block.x * day;
    let block_l = in.sky_block.y;
    // Torch light is warm; sky light is neutral.
    let torch_tint = vec3<f32>(1.0, 0.85, 0.62);
    let light = min(vec3<f32>(1.0), vec3<f32>(sky_l) + block_l * torch_tint);
    return albedo * light * in.shade;
}

fn apply_fog(color: vec3<f32>, world_pos: vec3<f32>) -> vec3<f32> {
    let dist = distance(world_pos, globals.cam_pos.xyz);
    let start = globals.fog_color.w;
    let end = globals.fog_params.x;
    let f = smoothstep(start, end, dist);
    return mix(color, globals.fog_color.rgb, f);
}

// Opaque pass: full alpha.
@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let albedo = textureSample(tiles, tiles_sampler, in.uv, in.layer);
    var color = apply_lighting(albedo.rgb, in);
    color = apply_fog(color, in.world_pos);
    return vec4<f32>(color, 1.0);
}

// Cutout pass: hard alpha test (leaves, crosses).
@fragment
fn fs_cutout(in: VsOut) -> @location(0) vec4<f32> {
    let albedo = textureSample(tiles, tiles_sampler, in.uv, in.layer);
    if (albedo.a < 0.5) {
        discard;
    }
    var color = apply_lighting(albedo.rgb, in);
    color = apply_fog(color, in.world_pos);
    return vec4<f32>(color, 1.0);
}
