// Terrain (opaque + cutout) rendering.
//
// Vertex inputs carry section-local positions; the section's world origin is
// provided per-draw as a push constant. Light is packed per vertex:
//   sky (0..15) | block (0..15) << 8 | shade (0..255) << 16 | wind << 24
// Foliage vertices sway in the wind (common.wgsl); everything else is rigid.
// The fragment shader combines sky/block light with a PCF sun shadow.

@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(1) var tiles: texture_2d_array<f32>;
@group(0) @binding(2) var tiles_sampler: sampler;
@group(0) @binding(3) var shadow_map: texture_depth_2d;
@group(0) @binding(4) var shadow_cmp: sampler_comparison;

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
    @location(5) normal: vec3<f32>,
};

fn face_normal(local: vec3<f32>) -> vec3<f32> {
    // Unit-cube vertices: the coordinate at 0 or 1 furthest from 0.5 marks
    // the face (works for our face tables where exactly one axis sits on
    // the hull of the cell).
    let d = abs(local - vec3<f32>(0.5));
    if (d.x > d.y && d.x > d.z) {
        return vec3<f32>(sign(local.x - 0.5), 0.0, 0.0);
    } else if (d.y > d.z) {
        return vec3<f32>(0.0, sign(local.y - 0.5), 0.0);
    }
    return vec3<f32>(0.0, 0.0, sign(local.z - 0.5));
}

@vertex
fn vs_main(in: VsIn) -> VsOut {
    var world = in.pos + section_origin.xyz;
    let wind = unpack_wind(in.light_packed);
    if (wind > 0.0) {
        let t = globals.fog_params.y;
        let offset = wind_offset(world.xz, t, wind, globals.sky_params.w);
        world.x = world.x + offset.x;
        world.z = world.z + offset.y;
        // Leaves flutter vertically a touch as well.
        world.y = world.y + sin(t * 2.3 + dot(world.xz, vec2<f32>(0.8, 1.3))) * 0.018 * wind;
    }
    var out: VsOut;
    out.position = globals.view_proj * vec4<f32>(world, 1.0);
    out.uv = in.uv;
    out.layer = in.layer;
    out.world_pos = world;
    out.sky_block = vec2<f32>(unpack_sky(in.light_packed), unpack_block_light(in.light_packed));
    out.shade = unpack_shade(in.light_packed);
    out.normal = face_normal(in.pos - floor(in.pos + 0.5) + vec3<f32>(0.5));
    return out;
}

/// 9-tap percentage-closer filtered sun shadow with a per-pixel rotated
/// kernel (soft penumbra) and a distance fade where the cascade ends.
///
/// Everything is computed unconditionally — `textureSampleCompare` must stay
/// in uniform control flow — so edge/distance/strength conditions fold into
/// masks instead of early returns.
fn sun_shadow(world_pos: vec3<f32>) -> f32 {
    let strength = globals.shadow_params.y;
    let fade_start = globals.shadow_params.z;
    let dist = distance(globals.cam_pos.xyz, world_pos);
    let fade = smoothstep(fade_start, fade_start + 32.0, dist);

    let sc = globals.shadow_view_proj * vec4<f32>(world_pos, 1.0);
    let ndc = vec2<f32>(sc.x / sc.w, sc.y / sc.w);
    let uv = ndc * 0.5 + vec2<f32>(0.5);
    // glam's orthographic_rh already maps depth into [0,1] (wgpu's
    // convention). Do NOT remap with GL's *0.5+0.5 here — that halved the
    // reference and read as "the shadow follows the player".
    let depth_ref = sc.z / sc.w - 0.0009;

    let texel = globals.shadow_params.x;
    // Per-pixel kernel rotation turns the 3x3 grid's banding into a soft,
    // noise-free penumbra.
    let rot = hash12(world_pos.xz + vec2<f32>(world_pos.y * 17.0, world_pos.y * 31.0)) * 6.28318;
    let c = cos(rot);
    let s = sin(rot);
    var acc = 0.0;
    for (var j = -1; j <= 1; j++) {
        for (var i = -1; i <= 1; i++) {
            let o = vec2<f32>(f32(i), f32(j)) * texel;
            let rotated = vec2<f32>(o.x * c - o.y * s, o.x * s + o.y * c);
            acc += textureSampleCompare(shadow_map, shadow_cmp, uv + rotated, depth_ref);
        }
    }
    let lit = acc / 9.0;
    // Outside the cascade (and past the fade) reads as fully lit.
    let inside = 1.0 - step(1.0, max(abs(ndc.x), abs(ndc.y)));
    let lit_masked = max(lit * inside, 1.0 - inside);
    // Shadow depth follows the sun's elevation: crisp at noon, shallow at
    // dawn/dusk, none at night.
    let floor = 1.0 - strength * 0.66;
    let shadowed = mix(floor, 1.0, lit_masked);
    let sun_up = step(0.001, strength);
    return mix(shadowed, 1.0, fade) * sun_up + (1.0 - sun_up);
}

fn apply_lighting(albedo: vec3<f32>, in: VsOut) -> vec3<f32> {
    let day = globals.sun_color.w;
    // Gamma-ish falloff: caves get properly darker instead of linear gray.
    let sky_l = pow(in.sky_block.x, 1.45);
    let block_l = in.sky_block.y;
    let shadow = sun_shadow(in.world_pos);

    // Warm key / cool fill: the sun tints faces it strikes while the rest
    // drops into a cool sky ambient — the directional contrast that makes
    // pack shaders read as "real" light instead of flat ambient.
    let n = normalize(in.normal);
    let ndl = max(dot(n, globals.sun_dir.xyz), 0.0);
    let direct = ndl * shadow * day;
    let sun_col = globals.sun_color.rgb * 1.30;
    let sky_fill = vec3<f32>(0.58, 0.70, 0.94) * (0.30 + 0.18 * ndl);
    let torch_tint = vec3<f32>(1.0, 0.82, 0.58);
    // A whisper of night ambient so the world never goes pitch black.
    let ambient = vec3<f32>(0.012, 0.016, 0.028);
    var light = sun_col * direct * sky_l
        + sky_fill * sky_l * day
        + vec3<f32>(block_l * block_l) * torch_tint
        + ambient;
    light = min(light, vec3<f32>(1.45));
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
