// Sun shadow pass: depth-only rendering of the terrain with alpha testing
// so leaves and grass cast perforated shadows, never solid slabs. The
// vertex stage mirrors terrain.wgsl exactly (same wind displacement) so
// shadows track the swaying foliage.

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
};

@vertex
fn vs_main(in: VsIn) -> VsOut {
    var world = in.pos + section_origin.xyz;
    let wind = unpack_wind(in.light_packed);
    if (wind > 0.0) {
        let t = globals.fog_params.y;
        let offset = wind_offset(world.xz, t, wind, globals.sky_params.w);
        world.x = world.x + offset.x;
        world.z = world.z + offset.y;
        world.y = world.y + sin(t * 2.3 + dot(world.xz, vec2<f32>(0.8, 1.3))) * 0.018 * wind;
    }
    var out: VsOut;
    out.position = globals.shadow_view_proj * vec4<f32>(world, 1.0);
    out.uv = in.uv;
    out.layer = in.layer;
    return out;
}

@fragment
fn fs_main(in: VsOut) {
    let albedo = textureSample(tiles, tiles_sampler, in.uv, in.layer);
    if (albedo.a < 0.5) {
        discard;
    }
}
