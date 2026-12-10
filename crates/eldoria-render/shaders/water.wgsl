// Water rendering: animated surface waves, procedural ripple normals,
// fresnel sky reflection, a shadowed sun specular and a refraction-style
// distortion of its own tile texture.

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
};

@vertex
fn vs_main(in: VsIn) -> VsOut {
    var world = in.pos + section_origin.xyz;
    // Wave only surface vertices (the mesher places them at 14/16 height).
    let frac = world.y - floor(world.y);
    if (frac > 0.5) {
        let t = globals.fog_params.y;
        let swell = sin(t * 1.7 + world.x * 0.9 + world.z * 0.7);
        let chop = sin(t * 2.6 + world.x * 1.9 - world.z * 1.3) * 0.35;
        world.y = world.y + (swell + chop) * 0.04;
    }
    var out: VsOut;
    out.position = globals.view_proj * vec4<f32>(world, 1.0);
    out.uv = in.uv;
    out.layer = in.layer;
    out.world_pos = world;
    out.sky_block = vec2<f32>(unpack_sky(in.light_packed), unpack_block_light(in.light_packed));
    out.shade = unpack_shade(in.light_packed);
    return out;
}

/// Two scrolling noise octaves perturbed into a ripple normal.
fn water_normal(world_pos: vec3<f32>, t: f32) -> vec3<f32> {
    let p = world_pos.xz;
    let n1 = fbm2(p * 1.4 + vec2<f32>(t * 0.35, t * 0.21));
    let n2 = fbm2(p * 3.1 - vec2<f32>(t * 0.52, t * 0.34));
    let dx = (n1 - 0.5) * 0.35 + (n2 - 0.5) * 0.18;
    let dz = (n1 - 0.5) * 0.18 + (n2 - 0.5) * 0.35;
    return normalize(vec3<f32>(-dx, 1.0, -dz));
}

/// PCF sun shadow (mirrors terrain.wgsl; water only needs the lit factor).
fn sun_shadow_lerp(world_pos: vec3<f32>) -> f32 {
    let strength = globals.shadow_params.y;
    if (strength <= 0.001) {
        return 1.0;
    }
    let dist = distance(globals.cam_pos.xyz, world_pos);
    let fade_start = globals.shadow_params.z;
    if (dist > fade_start + 28.0) {
        return 1.0;
    }
    let fade = smoothstep(fade_start, fade_start + 28.0, dist);
    let sc = globals.shadow_view_proj * vec4<f32>(world_pos, 1.0);
    let ndc = vec2<f32>(sc.x / sc.w, sc.y / sc.w);
    if (abs(ndc.x) > 1.0 || abs(ndc.y) > 1.0) {
        return 1.0;
    }
    let uv = ndc * 0.5 + vec2<f32>(0.5);
    let depth_ref = sc.z / sc.w * 0.5 + 0.5 - 0.0015;
    let texel = globals.shadow_params.x;
    var s = 0.0;
    s += textureSampleCompare(shadow_map, shadow_cmp, uv + vec2<f32>(-0.5, -0.5) * texel, depth_ref);
    s += textureSampleCompare(shadow_map, shadow_cmp, uv + vec2<f32>( 0.5, -0.5) * texel, depth_ref);
    s += textureSampleCompare(shadow_map, shadow_cmp, uv + vec2<f32>(-0.5,  0.5) * texel, depth_ref);
    s += textureSampleCompare(shadow_map, shadow_cmp, uv + vec2<f32>( 0.5,  0.5) * texel, depth_ref);
    return mix(0.32, 1.0, s * 0.25) * (1.0 - fade) + fade;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let t = globals.fog_params.y;
    let day = globals.sun_color.w;
    let n = water_normal(in.world_pos, t);
    let v = normalize(globals.cam_pos.xyz - in.world_pos);

    // Refraction-ish: the water texture swims with the ripples.
    let drift = vec2<f32>(n.x, n.z) * 0.055;
    let albedo = textureSample(tiles, tiles_sampler, in.uv + drift, in.layer).rgb;

    let sky_l = pow(in.sky_block.x, 1.45) * day * sun_shadow_lerp(in.world_pos);
    let block_l = in.sky_block.y;
    let torch_tint = vec3<f32>(1.0, 0.85, 0.62);
    let light = min(vec3<f32>(1.3), vec3<f32>(sky_l) + block_l * block_l * torch_tint);
    var body = albedo * light * in.shade;

    // Fresnel blend toward the sky color at grazing angles.
    let f = 0.035 + 0.96 * pow(1.0 - max(dot(v, n), 0.0), 4.0);
    let sky_reflect = mix(globals.sky_horizon.rgb, globals.sky_zenith.rgb, 0.55) * day;
    body = mix(body, sky_reflect * in.shade, clamp(f * 0.9, 0.0, 0.85));

    // Shadowed sun specular: a tight glitter that follows the swell.
    let l = normalize(globals.sun_dir.xyz);
    let h = normalize(v + l);
    let spec = pow(max(dot(n, h), 0.0), 180.0);
    let sparkle = spec * sun_shadow_lerp(in.world_pos) * globals.sun_color.rgb * day * 2.6;

    var color = body + sparkle;

    let dist = distance(in.world_pos, globals.cam_pos.xyz);
    let ff = smoothstep(globals.fog_color.w, globals.fog_params.x, dist);
    color = mix(color, globals.fog_color.rgb, ff);

    // Opaque straight down, glassy at grazing angles.
    let alpha = clamp(0.62 + f * 0.3, 0.0, 0.92);
    return vec4<f32>(color, alpha);
}
